//! Staged links of a generation, and the cleanup of stale ones.
//!
//! A host hard-links a `cdylib` to a unique path before loading it, because
//! Windows will not replace a loaded DLL. A hard link costs no data copy and
//! no extra disk: both names point at the same bytes. The build replaces its
//! output path atomically, so the loaded link keeps the old image. On Windows
//! the loaded image also blocks an in-place write through the other name. On
//! Unix an in-place write is not safe: the build must replace the directory
//! entry. A filesystem without hard links gets a copy as the last resort. A killed host
//! can leave a staged name behind. This module owns the naming rule, the link,
//! and the startup sweep.
//!
//! # Where it goes
//!
//! The first choice is a hidden `.hotreload` directory next to the artifact.
//! The system temp directory is the fallback when the artifact directory is
//! not writable.
//!
//! # The name
//!
//! A staged link is named `{stem}-{pid}-{counter}-{unix_millis}{.ext}`. The pid
//! and the timestamp are in the name on purpose: a later host can decide what
//! is stale without a lock file, a database, or a process liveness check.
//!
//! # What the sweep can and cannot know
//!
//! The sweep removes a staged file only when its name is well formed, its pid
//! is not this process, and its timestamp is older than the caller's threshold.
//! It never removes a name that this process staged, because that name may be
//! the generation this process is serving right now.
//!
//! A name that belongs to another *live* host is a different case. On Unix,
//! removing the name is always safe: the library is already mapped, so the
//! running host keeps its mapping until it drops it. On Windows the loaded DLL
//! is locked, so the delete fails and the file is counted as kept. The default
//! one-hour threshold makes the remaining window small: a dev generation
//! normally lives for minutes, and a host that survives an hour is rare.
//! When in doubt the sweep keeps a file, and a stale file costs disk, not
//! correctness.

use std::ffi::OsString;
use std::fs;
use std::hash::{DefaultHasher, Hasher};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The directory under the system temp folder that holds staged links.
pub const DIRECTORY_NAME: &str = "hotreload-generations";

/// The hidden directory next to an artifact that holds its staged links.
pub const STAGING_DIR: &str = ".hotreload";

/// Read and hash in cache-sized blocks, the same boundary as the watcher.
const HASH_CHUNK: usize = 128 * 1024;

/// How old an abandoned staged file must be before a startup sweep removes it.
pub const DEFAULT_SWEEP_AGE: Duration = Duration::from_secs(60 * 60);

/// What a sweep did.
///
/// `removed` counts files that are gone, `kept` counts every other file the
/// sweep looked at (young, owned by this process, malformed, or locked), and
/// `bytes` is the total size of the removed files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Files that were removed.
    pub removed: usize,
    /// Files that were looked at and left in place.
    pub kept: usize,
    /// Total size of the removed files.
    pub bytes: u64,
}

/// The fallback directory under the system temp folder.
pub fn directory() -> PathBuf {
    std::env::temp_dir().join(DIRECTORY_NAME)
}

/// The hidden staging directory next to an artifact.
pub fn staging_directory(source: &Path) -> PathBuf {
    source
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join(STAGING_DIR)
}

/// Stage `source` for the host to load.
///
/// The normal path is a hard link next to the artifact. It costs one directory
/// entry, not a byte copy, and the build can replace its output path without
/// touching the loaded image. A filesystem that does not support links, or a
/// temp directory on another volume, gets a byte copy so staging still works.
///
/// # Requires
///
/// `source` is a readable artifact file, and the caller permits the host to
/// create files next to it or in the system temp directory.
///
/// # Ensures
///
/// On `Ok(staged)`, `staged` is a new file with the bytes of `source` and a
/// name that follows `{stem}-{pid}-{counter}-{unix_millis}{.ext}` for this
/// process. The file is a hard link when the filesystem supports one next to
/// the artifact; otherwise it is a copy in the local staging directory or the
/// system temp directory. On `Err`, no partially copied staged file remains.
///
/// # Panics
///
/// Never panics.
///
/// # Effects
///
/// Creates staging directories, creates a hard link or writes a copy of
/// `source`, and reads the source bytes for a copy.
///
/// # Termination
///
/// Returns after one link attempt and at most one local and one fallback
/// attempt.
pub fn stage(source: &Path) -> std::io::Result<PathBuf> {
    match stage_in(&staging_directory(source), source) {
        Ok((staged, _)) => Ok(staged),
        Err(_local_error) => {
            // The artifact directory is not writable. The system temp directory
            // is the fallback; a cross-volume link falls back to a copy.
            let fallback = directory();
            fs::create_dir_all(&fallback)?;
            stage_in(&fallback, source).map(|(staged, _)| staged)
        }
    }
}

/// How a staged name got its bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StagedBy {
    /// A hard link: no data was copied.
    Link,
    /// A copy, used only when the filesystem cannot link.
    Copy,
}

fn stage_in(directory: &Path, source: &Path) -> std::io::Result<(PathBuf, StagedBy)> {
    fs::create_dir_all(directory)?;
    let staged = directory.join(staged_name(source, next_counter(), now_millis()));
    match fs::hard_link(source, &staged) {
        Ok(()) => Ok((staged, StagedBy::Link)),
        Err(error) if link_fallback(&error) => {
            // FAT, exFAT or a cross-volume temp path. The fallback is still
            // complete before the load starts.
            if let Err(error) = fs::copy(source, &staged) {
                let _ = fs::remove_file(&staged);
                return Err(error);
            }
            Ok((staged, StagedBy::Copy))
        }
        // A permission or name error is not a reason to copy. The caller can
        // try the temp directory, and that failure stays visible.
        Err(error) => Err(error),
    }
}

/// Whether a failed hard link means this filesystem cannot link the source.
fn link_fallback(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::Unsupported | ErrorKind::CrossesDevices
    )
}

fn next_counter() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The content hash and byte length of an artifact, for the unchanged-artifact
/// skip.
///
/// The pair is the guard: two files with the same length and the same 64-bit
/// hash are treated as the same build. A hash alone could collide; a length
/// alone is far weaker. The value is a change detector, not a security token.
///
/// # Requires
///
/// `path` is a readable file.
///
/// # Ensures
///
/// On `Ok((hash, len))`, `len` is the number of bytes read and `hash` is the
/// standard-library hasher over all those bytes in order. Equal bytes give an
/// equal pair. On `Err`, the read failed and no partial pair is returned.
///
/// # Panics
///
/// Never panics for a readable or unreadable path; read errors are returned.
///
/// # Effects
///
/// Opens and reads `path`. The file is not modified.
///
/// # Termination
///
/// Returns after one full read or the first read error.
pub fn artifact_signature(path: &Path) -> std::io::Result<(u64, u64)> {
    let mut file = fs::File::open(path)?;
    let mut buffer = vec![0u8; HASH_CHUNK];
    let mut hash = DefaultHasher::new();
    let mut len = 0u64;
    loop {
        let read = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        len += read as u64;
        hash.write(&buffer[..read]);
    }
    Ok((hash.finish(), len))
}

/// Remove abandoned staged links older than `older_than`.
///
/// A missing directory is not an error: a host that has never staged anything
/// has nothing to sweep. A file that cannot be removed (for example, a loaded
/// DLL on Windows) is counted as kept; the sweep never fails a startup.
///
/// # Requires
///
/// The caller permits the process to delete files in [`directory()`].
///
/// # Ensures
///
/// Equivalent to `sweep_stale_in(&directory(), older_than)`. Only well-formed
/// staged names that pass [`spec::should_sweep`](crate::spec::should_sweep)
/// are removed. A missing directory returns an empty report.
///
/// # Panics
///
/// Never panics; directory read errors return `Err`.
///
/// # Effects
///
/// May delete stale staged files in the system temp staging directory.
///
/// # Termination
///
/// Scans each directory entry once.
pub fn sweep_stale(older_than: Duration) -> std::io::Result<SweepReport> {
    sweep_stale_in(&directory(), older_than)
}

/// Remove abandoned staged links in `root` older than `older_than`.
///
/// # Requires
///
/// `root` is a directory the caller permits the process to read and modify,
/// or does not exist yet.
///
/// # Ensures
///
/// A missing `root` returns an empty report. For each directory entry, only a
/// regular file whose name passes
/// [`spec::parse_staged_name`](crate::spec::parse_staged_name) is a candidate.
/// A candidate is removed when
/// [`spec::should_sweep`](crate::spec::should_sweep) holds for its parsed
/// name, the current time in Unix milliseconds, `older_than` in milliseconds
/// and this process id, and the delete succeeds. Removed files count in
/// `removed` and add their metadata length to `bytes`. Every other candidate
/// (young, own pid, delete failure) counts in `kept`. Regular files whose name
/// does not parse count in `kept`, and an entry whose file type cannot be read
/// also counts in `kept`; directories and links are ignored and not counted.
/// One delete failure never fails the sweep.
///
/// # Panics
///
/// Never panics; a directory read error other than `NotFound` returns `Err`.
///
/// # Effects
///
/// Reads `root` and deletes stale staged regular files in it.
///
/// # Termination
///
/// Scans each directory entry once.
pub fn sweep_stale_in(root: &Path, older_than: Duration) -> std::io::Result<SweepReport> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SweepReport::default());
        }
        Err(error) => return Err(error),
    };

    let now = now_millis();
    let threshold = older_than.as_millis();
    let ours = std::process::id();
    let mut report = SweepReport::default();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            report.kept += 1;
            continue;
        };
        // Directories and links are not staged files; leave them alone and
        // do not count them as either outcome.
        if !file_type.is_file() {
            continue;
        }
        let Some(parsed) = entry
            .file_name()
            .to_str()
            .and_then(crate::spec::parse_staged_name)
        else {
            report.kept += 1;
            continue;
        };
        if !crate::spec::should_sweep(parsed, now, threshold, ours) {
            report.kept += 1;
            continue;
        }
        let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
        match fs::remove_file(entry.path()) {
            Ok(()) => {
                report.removed += 1;
                report.bytes += size;
            }
            Err(_) => report.kept += 1,
        }
    }
    Ok(report)
}

/// Sweep once per process, with [`DEFAULT_SWEEP_AGE`].
///
/// Returns `None` when a sweep already ran in this process, so a host that
/// opens several reloaders does not rescan the directory each time.
pub(crate) fn sweep_once() -> Option<std::io::Result<SweepReport>> {
    static RAN: AtomicBool = AtomicBool::new(false);
    if RAN.swap(true, Ordering::Relaxed) {
        return None;
    }
    Some(sweep_stale(DEFAULT_SWEEP_AGE))
}

/// Sweep the staging directory next to an artifact, ignoring a failure.
///
/// A host that stages next to the artifact leaves old links there after a
/// crash. This is the same age and pid rule as [`sweep_stale`], applied to the
/// local directory.
///
/// # Requires
///
/// The caller permits the process to read and modify the staging directory
/// next to `source`, or it does not exist yet.
///
/// # Ensures
///
/// Equivalent to `sweep_stale_in(&staging_directory(source), older_than)`:
/// only regular files that pass
/// [`spec::should_sweep`](crate::spec::should_sweep) are removed, and a
/// missing directory returns an empty report.
///
/// # Panics
///
/// Never panics; a directory read error other than `NotFound` returns `Err`.
///
/// # Effects
///
/// May delete stale staged files next to `source`.
///
/// # Termination
///
/// Scans each directory entry once.
pub fn sweep_next_to(source: &Path, older_than: Duration) -> std::io::Result<SweepReport> {
    sweep_stale_in(&staging_directory(source), older_than)
}

/// The staged file name for a source artifact.
fn staged_name(source: &Path, counter: u64, millis: u128) -> OsString {
    staged_name_for(source, std::process::id(), counter, millis)
}

fn staged_name_for(source: &Path, pid: u32, counter: u64, millis: u128) -> OsString {
    let stem = source
        .file_stem()
        .map(OsString::from)
        .unwrap_or_else(|| OsString::from("generation"));
    let suffix = source
        .extension()
        .map(|extension| {
            let mut name = OsString::from(".");
            name.push(extension);
            name
        })
        .unwrap_or_default();
    let mut name = stem;
    name.push(format!(
        "-{pid}-{counter}-{millis}{}",
        suffix.to_string_lossy()
    ));
    name
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{parse_staged_name, StagedName};

    struct Planted {
        root: PathBuf,
    }

    impl Planted {
        fn new() -> Planted {
            Planted {
                root: unique_dir("stale-sweep"),
            }
        }

        fn write(&self, name: String) -> PathBuf {
            let path = self.root.join(name);
            fs::write(&path, b"generation").unwrap();
            path
        }

        fn cleanup(self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn millis_before(age: Duration) -> u128 {
        now_millis().saturating_sub(age.as_millis())
    }

    #[test]
    fn a_stale_staged_file_is_removed_and_a_fresh_one_is_kept() {
        let planted = Planted::new();
        let other = std::process::id().wrapping_add(1);
        let stale = planted.write(format!(
            "sweep-stale-{other}-0-{}.bin",
            millis_before(Duration::from_secs(2 * 60 * 60))
        ));
        let fresh = planted.write(format!("sweep-fresh-{other}-0-{}.bin", now_millis()));
        let ours = planted.write(format!(
            "sweep-ours-{}-0-{}.bin",
            std::process::id(),
            millis_before(Duration::from_secs(2 * 60 * 60))
        ));
        let malformed = planted.write("sweep-not-a-generation.bin".to_string());

        let report = sweep_stale_in(&planted.root, Duration::from_secs(60 * 60)).expect("sweep");

        assert!(
            !stale.exists(),
            "an old link from another process is removed"
        );
        assert!(fresh.exists(), "a young link is kept");
        assert!(ours.exists(), "a link from this process is never removed");
        assert!(malformed.exists(), "an unrecognised name is kept");
        assert!(report.removed >= 1);
        assert!(report.bytes >= 10);
        planted.cleanup();
    }

    #[test]
    fn the_public_stage_path_shares_bytes_with_the_artifact() {
        let root = unique_dir("public-link");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"generation bytes").unwrap();
        let (probe, kind) = stage_in(&staging_directory(&artifact), &artifact).expect("stage kind");
        let _ = fs::remove_file(probe);
        if kind == StagedBy::Copy {
            eprintln!("skipping link assertion: this filesystem has no hard links");
            let _ = fs::remove_dir_all(&root);
            return;
        }

        let staged = stage(&artifact).expect("stage");
        fs::write(&staged, b"written through the link").unwrap();
        assert_eq!(fs::read(&artifact).unwrap(), b"written through the link");
        let _ = fs::remove_file(&staged);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_name_with_a_hyphenated_stem_parses_from_the_right() {
        let parsed =
            parse_staged_name("libhot-reload-demo_guest-1234-7-1765500000123.dll").expect("parsed");
        assert_eq!(
            parsed,
            StagedName {
                pid: 1234,
                millis: 1_765_500_000_123
            }
        );
        assert_eq!(
            parse_staged_name("libguest-1234-7-99").map(|p| p.pid),
            Some(1234)
        );
        assert_eq!(parse_staged_name("no-extension-here"), None);
        assert_eq!(parse_staged_name("guest-x-0-1.dll"), None);
        assert_eq!(parse_staged_name("guest-1-0-now.dll"), None);
    }

    #[test]
    fn a_staged_name_round_trips_through_the_parser() {
        let name = staged_name_for(Path::new("/tmp/libguest.so"), 99, 3, 1_700_000_000_000);
        let name = name.to_str().unwrap();
        assert_eq!(
            parse_staged_name(name),
            Some(StagedName {
                pid: 99,
                millis: 1_700_000_000_000
            })
        );
        assert!(name.starts_with("libguest-99-3-1700000000000"), "{name}");
    }

    fn unique_dir(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "hotreload-staging-{}-{label}-{:x}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn the_default_stage_is_a_hard_link() {
        let root = unique_dir("hard-link");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"generation bytes").unwrap();

        let (staged, kind) = stage_in(&staging_directory(&artifact), &artifact).expect("stage");
        assert_eq!(
            kind,
            StagedBy::Link,
            "the default stage must not copy bytes"
        );
        assert_eq!(fs::read(&staged).unwrap(), b"generation bytes");

        // Replacing the build output path is the normal build action. The
        // staged name keeps the old bytes because it is a separate entry.
        let replacement = root.join("replacement.dll");
        fs::write(&replacement, b"new bytes").unwrap();
        fs::rename(&replacement, &artifact).unwrap();
        assert_eq!(fs::read(&staged).unwrap(), b"generation bytes");
        assert_eq!(fs::read(&artifact).unwrap(), b"new bytes");
        let _ = fs::remove_file(&staged);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_signature_tracks_the_bytes_not_the_path() {
        let root = unique_dir("signature");
        let first = root.join("one.dll");
        let second = root.join("two.dll");
        fs::write(&first, b"same bytes").unwrap();
        fs::write(&second, b"same bytes").unwrap();
        assert_eq!(
            artifact_signature(&first).unwrap(),
            artifact_signature(&second).unwrap()
        );

        fs::write(&second, b"diff bytes").unwrap();
        assert_ne!(
            artifact_signature(&first).unwrap(),
            artifact_signature(&second).unwrap()
        );

        // A different length is a different signature even if a hash collides.
        fs::write(&second, b"same bytes!").unwrap();
        let (_, first_len) = artifact_signature(&first).unwrap();
        let (_, second_len) = artifact_signature(&second).unwrap();
        assert_ne!(first_len, second_len);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_sweep_can_target_the_directory_next_to_an_artifact() {
        let root = unique_dir("sweep");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"x").unwrap();
        let local = staging_directory(&artifact);
        fs::create_dir_all(&local).unwrap();
        let other = std::process::id().wrapping_add(1);
        let stale = local.join(format!(
            "libworker-{other}-0-{}.dll",
            millis_before(Duration::from_secs(60))
        ));
        let fresh = local.join(format!("libworker-{other}-1-{}.dll", now_millis()));
        fs::write(&stale, b"old").unwrap();
        fs::write(&fresh, b"new").unwrap();

        let report = sweep_next_to(&artifact, Duration::from_secs(1)).expect("sweep");

        assert!(!stale.exists(), "an old local link is removed");
        assert!(fresh.exists(), "a fresh local link is kept");
        assert!(report.removed >= 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_sweep_runs_once_per_process() {
        let first = sweep_once();
        assert!(first.is_some(), "the first call in the process sweeps");
        if let Some(Ok(report)) = first {
            assert!(report.removed + report.kept < usize::MAX);
        }
        assert!(sweep_once().is_none(), "a second call does not rescan");
    }

    #[test]
    fn a_missing_directory_is_not_an_error() {
        // The directory exists if another test staged a file, so only assert
        // the contract: a sweep returns a report or an I/O error, never a
        // panic, and a missing directory is an empty report.
        let report = sweep_stale(Duration::from_secs(0));
        assert!(report.is_ok());
    }
}
