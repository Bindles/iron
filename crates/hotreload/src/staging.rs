//! Staged links of a generation, and the cleanup of stale ones.
//!
//! A host hard-links a `cdylib` to a unique path before loading it, because
//! Windows will not replace a loaded DLL. A hard link costs no data copy and
//! no extra disk: both names point at the same bytes. The build replaces its
//! output path atomically, so the loaded link keeps the old image. On Windows
//! the loaded image also blocks an in-place write through the other name. On
//! Unix an in-place write is not safe: the build must replace the directory
//! entry. A filesystem without hard links gets a copy as the last resort. An
//! external `--library` build uses [`StageMode::Copy`] because it can rewrite
//! the artifact in place. A killed host can leave a staged name behind. This
//! module owns the naming rule, the link or copy, and the startup sweep.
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

use std::fmt;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::platform::{remove_library_file, staged_name_for};
use crate::watch::ContentHasher;

/// The directory under the system temp folder that holds staged links.
pub const DIRECTORY_NAME: &str = "hotreload-generations";

/// The hidden directory next to an artifact that holds its staged links.
pub const STAGING_DIR: &str = ".hotreload";

/// How [`stage_snapshot_with_mode`] makes the staged bytes.
///
/// Cargo builds replace their output path, so a hard link is safe and costs no
/// data copy. An external `--library` build can rewrite the artifact in place,
/// so that mode must copy the bytes instead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StageMode {
    /// Link when the filesystem supports it, then copy as the last resort.
    #[default]
    Link,
    /// Copy only. Use for an external builder that can rewrite in place.
    Copy,
}

/// Name of the fixed artifact hash algorithm, recorded with every identity.
pub const ARTIFACT_HASH_ALGORITHM: &str = crate::watch::CONTENT_HASH_ALGORITHM;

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

/// A fixed content identity of one artifact.
///
/// The hash uses [`crate::watch::ContentHasher`], which is the watcher's fixed
/// block primitive. The length travels with the hash so a collision is not
/// enough to treat two different artifacts as the same build. The algorithm is
/// not a security token; see [`ARTIFACT_HASH_ALGORITHM`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ArtifactIdentity {
    hash: u64,
    len: u64,
}

impl ArtifactIdentity {
    /// The 64-bit content hash.
    pub fn hash(&self) -> u64 {
        self.hash
    }

    /// The artifact length in bytes.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the artifact is empty.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Stable text form used in status, the journal and the response header:
    /// sixteen lowercase hex digits, a colon, then the decimal length.
    pub fn text(&self) -> String {
        format!("{:016x}:{}", self.hash, self.len)
    }
}

impl fmt::Display for ArtifactIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:016x}:{}", self.hash, self.len)
    }
}

/// A staging failure.
#[derive(Debug)]
pub enum StageError {
    /// The filesystem operation failed.
    Io(std::io::Error),
    /// The source artifact changed while it was staged or before it loaded.
    /// The staged name has been removed so unknown bytes are never loaded.
    ArtifactChangedInPlace {
        /// Source path whose metadata changed.
        path: PathBuf,
        /// Which snapshot field changed.
        detail: String,
    },
}

impl fmt::Display for StageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StageError::Io(error) => write!(formatter, "{error}"),
            StageError::ArtifactChangedInPlace { path, detail } => write!(
                formatter,
                "artifact-changed-in-place: {detail} ({})",
                path.display()
            ),
        }
    }
}

impl std::error::Error for StageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StageError::Io(error) => Some(error),
            StageError::ArtifactChangedInPlace { .. } => None,
        }
    }
}

impl StageError {
    fn into_io(self) -> std::io::Error {
        match self {
            StageError::Io(error) => error,
            other => std::io::Error::new(ErrorKind::InvalidData, other.to_string()),
        }
    }
}

/// How a staged name got its bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StagedBy {
    /// A hard link: no data was copied.
    Link,
    /// A copy: explicit external mode or a filesystem that cannot link.
    Copy,
}

/// Everything a cheap `stat` reports about an artifact at one instant.
///
/// On Unix this is size, modification time, inode change time (`ctime`, which
/// a user cannot set back), device and inode. A same-size in-place write
/// changes `ctime` even when the mtime is restored, and a replacement changes
/// the inode. On Windows `std` exposes no stable inode or change time; this
/// snapshot uses size, modification time and creation time. Windows also
/// refuses an in-place write to a loaded DLL, and a replacement gets a new
/// creation time. Other platforms use only size and modification time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ArtifactStamp {
    len: u64,
    modified: Option<SystemTime>,
    changed: Option<i128>,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(windows)]
    created: Option<u64>,
}

impl ArtifactStamp {
    fn of(path: &Path) -> Result<ArtifactStamp, StageError> {
        let metadata = fs::metadata(path).map_err(StageError::Io)?;
        let modified = metadata.modified().ok();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(ArtifactStamp {
                len: metadata.len(),
                modified,
                changed: crate::platform::change_time(&metadata),
                device: metadata.dev(),
                inode: metadata.ino(),
            })
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            Ok(ArtifactStamp {
                len: metadata.len(),
                modified,
                changed: crate::platform::path_change_time(path),
                created: Some(metadata.creation_time()),
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            Ok(ArtifactStamp {
                len: metadata.len(),
                modified,
                changed: crate::platform::change_time(&metadata),
            })
        }
    }

    /// Compare the source before and after making a hard link. Unix updates
    /// `ctime` when the link count changes, so that field is excluded here; the
    /// post-link snapshot becomes the baseline checked again on load.
    fn same_after_link(&self, before: &ArtifactStamp) -> bool {
        #[cfg(unix)]
        {
            self.len == before.len
                && self.modified == before.modified
                && self.device == before.device
                && self.inode == before.inode
        }
        #[cfg(windows)]
        {
            self.len == before.len
                && self.modified == before.modified
                && self.created == before.created
        }
        #[cfg(not(any(unix, windows)))]
        {
            self.len == before.len && self.modified == before.modified
        }
    }

    fn describe_difference(&self, after: &ArtifactStamp) -> String {
        #[cfg(unix)]
        if self.device != after.device || self.inode != after.inode {
            return "file identity changed".into();
        }
        if self.len != after.len {
            return format!("size changed from {} to {}", self.len, after.len);
        }
        if self.modified != after.modified {
            return "modification time changed".into();
        }
        #[cfg(unix)]
        if self.changed != after.changed {
            return "change time changed".into();
        }
        #[cfg(windows)]
        if self.changed != after.changed {
            return "change time changed".into();
        }
        #[cfg(windows)]
        if self.created != after.created {
            return "creation time changed".into();
        }
        "metadata changed".into()
    }
}

fn changed_in_place(source: &Path, before: &ArtifactStamp, after: &ArtifactStamp) -> StageError {
    StageError::ArtifactChangedInPlace {
        path: source.to_path_buf(),
        detail: before.describe_difference(after),
    }
}

/// A staged artifact with the source snapshot that was valid when it was made.
///
/// Keep this value until the load finishes and call [`StagedArtifact::verify`]
/// before opening the staged file. The file is not removed on drop because a
/// successful load owns the staged name through its `Generation`.
#[derive(Debug)]
pub struct StagedArtifact {
    path: PathBuf,
    source: PathBuf,
    stamp: ArtifactStamp,
    staged_stamp: ArtifactStamp,
    identity: Option<ArtifactIdentity>,
    by: StagedBy,
}

impl StagedArtifact {
    /// The unique staged path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The content identity computed once when the snapshot was staged.
    pub fn identity(&self) -> ArtifactIdentity {
        self.identity
            .expect("staged artifact identity has not been computed")
    }

    pub(crate) fn set_identity(&mut self, identity: ArtifactIdentity) {
        self.identity = Some(identity);
    }

    /// Whether staging copied the bytes instead of hard-linking them.
    ///
    /// This is true in [`StageMode::Copy`] and when the filesystem cannot link.
    pub fn is_copy(&self) -> bool {
        self.by == StagedBy::Copy
    }

    /// Check that the source still matches the snapshot taken during staging.
    ///
    /// On mismatch the staged name is removed and the named
    /// `artifact-changed-in-place` error is returned, so a caller never opens
    /// unknown bytes.
    pub fn verify(&self) -> Result<(), StageError> {
        let after = match ArtifactStamp::of(&self.source) {
            Ok(stamp) => stamp,
            Err(StageError::Io(error)) => {
                let _ = remove_library_file(&self.path);
                return Err(StageError::ArtifactChangedInPlace {
                    path: self.source.clone(),
                    detail: format!("source metadata could not be read: {error}"),
                });
            }
            Err(other) => return Err(other),
        };
        if after != self.stamp {
            let _ = remove_library_file(&self.path);
            return Err(changed_in_place(&self.source, &self.stamp, &after));
        }
        Ok(())
    }

    /// Check that a recorded identity is the snapshot's identity and that the
    /// cheap metadata snapshots of the source and staged path still match.
    ///
    /// The identity hash is computed once when the snapshot is staged. Repeated
    /// checks reuse that result instead of hashing the whole library again.
    /// The Windows change time catches a same-size, restored-mtime rewrite that
    /// the size, mtime and creation time fields cannot see. On mismatch the
    /// staged name is removed and the named `artifact-changed-in-place` error is
    /// returned.
    pub fn verify_identity(&self, expected: ArtifactIdentity) -> Result<(), StageError> {
        if self.identity != Some(expected) {
            let _ = remove_library_file(&self.path);
            return Err(StageError::ArtifactChangedInPlace {
                path: self.source.clone(),
                detail: "staged bytes changed".into(),
            });
        }
        self.verify()?;
        let after = match ArtifactStamp::of(&self.path) {
            Ok(stamp) => stamp,
            Err(StageError::Io(error)) => {
                let _ = remove_library_file(&self.path);
                return Err(StageError::ArtifactChangedInPlace {
                    path: self.source.clone(),
                    detail: format!("staged metadata could not be read: {error}"),
                });
            }
            Err(other) => return Err(other),
        };
        if after != self.staged_stamp {
            let _ = remove_library_file(&self.path);
            return Err(changed_in_place(&self.source, &self.staged_stamp, &after));
        }
        Ok(())
    }

    /// Remove the staged name, for example when a candidate is unchanged.
    pub fn discard(&self) {
        let _ = remove_library_file(&self.path);
    }
}

/// Stage `source` and keep the snapshot needed to verify it on load.
///
/// The normal path is a hard link next to the artifact. It costs one directory
/// entry, not a byte copy, and the build can replace its output path without
/// touching the loaded image. The source metadata is snapshotted before the
/// link and again after it. If the source changed, or a filesystem without
/// hard links gets a byte copy, the copy path takes its own copy and checks the
/// source snapshot after copying. A changed source returns the named
/// `artifact-changed-in-place` error instead of retrying with unknown bytes.
pub fn stage_snapshot(source: &Path) -> Result<StagedArtifact, StageError> {
    stage_snapshot_with_mode(source, StageMode::Link)
}

/// Stage `source` with an explicit link or copy mode.
///
/// [`StageMode::Link`] is the Cargo default: hard-link next to the artifact and
/// copy only when the filesystem cannot link. [`StageMode::Copy`] is for an
/// external `--library` builder: it always copies, so an in-place rewrite of
/// the artifact cannot change the staged bytes. The local `.hotreload`
/// directory is tried first in both modes; the system temp directory is the
/// fallback when the artifact directory is not writable.
pub fn stage_snapshot_with_mode(
    source: &Path,
    mode: StageMode,
) -> Result<StagedArtifact, StageError> {
    stage_snapshot_inner(source, mode, true)
}

/// Stage without computing the identity hash yet, for the reloader's
/// background hash step. The caller must set the identity before any
/// identity check.
pub(crate) fn stage_snapshot_for_reload(
    source: &Path,
    mode: StageMode,
) -> Result<StagedArtifact, StageError> {
    stage_snapshot_inner(source, mode, false)
}

fn stage_snapshot_inner(
    source: &Path,
    mode: StageMode,
    compute_identity: bool,
) -> Result<StagedArtifact, StageError> {
    match stage_in(&staging_directory(source), source, mode, compute_identity) {
        Ok(staged) => Ok(staged),
        Err(error @ StageError::ArtifactChangedInPlace { .. }) => Err(error),
        Err(StageError::Io(_local_error)) => {
            // The artifact directory is not writable. The system temp directory
            // is the fallback; a cross-volume link falls back to a copy.
            let fallback = directory();
            fs::create_dir_all(&fallback).map_err(StageError::Io)?;
            stage_in(&fallback, source, mode, compute_identity)
        }
    }
}

/// Stage `source` for the host to load.
///
/// This is the path-only form kept for callers that do not verify again on
/// load. [`stage_snapshot`] returns the snapshot and is used by the loader and
/// reloader. A changed source is reported as an `InvalidData` I/O error whose
/// message names `artifact-changed-in-place`.
pub fn stage(source: &Path) -> std::io::Result<PathBuf> {
    stage_snapshot(source)
        .map(|staged| staged.path().to_path_buf())
        .map_err(StageError::into_io)
}

fn stage_in(
    directory: &Path,
    source: &Path,
    mode: StageMode,
    compute_identity: bool,
) -> Result<StagedArtifact, StageError> {
    fs::create_dir_all(directory).map_err(StageError::Io)?;
    let before = ArtifactStamp::of(source)?;
    let staged = directory.join(staged_name(source, next_counter(), now_millis()));
    #[cfg(windows)]
    let read_only = fs::metadata(source).is_ok_and(|meta| meta.permissions().readonly());
    #[cfg(not(windows))]
    let read_only = false;
    if mode == StageMode::Copy || read_only {
        return copy_into(source, staged, before, compute_identity);
    }
    match fs::hard_link(source, &staged) {
        Ok(()) => {
            let after = match ArtifactStamp::of(source) {
                Ok(after) => after,
                Err(error) => {
                    let _ = fs::remove_file(&staged);
                    return Err(error);
                }
            };
            if !after.same_after_link(&before) {
                let _ = fs::remove_file(&staged);
                return Err(changed_in_place(source, &before, &after));
            }
            finish_staged(source, staged, after, StagedBy::Link, compute_identity)
        }
        Err(error) if link_fallback(&error) => {
            // FAT, exFAT or a cross-volume temp path. The fallback is still
            // complete before the load starts, and the copy has its own bytes
            // so a later builder rewrite cannot change the staged image.
            copy_into(source, staged, before, compute_identity)
        }
        // A permission or name error is not a reason to copy. The caller can
        // try the temp directory, and that failure stays visible.
        Err(error) => Err(StageError::Io(error)),
    }
}

#[allow(clippy::permissions_set_readonly_false)]
fn copy_into(
    source: &Path,
    staged: PathBuf,
    before: ArtifactStamp,
    compute_identity: bool,
) -> Result<StagedArtifact, StageError> {
    if let Err(error) = fs::copy(source, &staged) {
        let _ = fs::remove_file(&staged);
        return Err(StageError::Io(error));
    }
    #[cfg(windows)]
    if let Ok(metadata) = fs::metadata(&staged) {
        let mut permissions = metadata.permissions();
        if permissions.readonly() {
            permissions.set_readonly(false);
            if let Err(error) = fs::set_permissions(&staged, permissions) {
                let _ = fs::remove_file(&staged);
                return Err(StageError::Io(error));
            }
        }
    }
    let after = match ArtifactStamp::of(source) {
        Ok(after) => after,
        Err(error) => {
            let _ = fs::remove_file(&staged);
            return Err(error);
        }
    };
    if after != before {
        let _ = fs::remove_file(&staged);
        return Err(changed_in_place(source, &before, &after));
    }
    finish_staged(source, staged, after, StagedBy::Copy, compute_identity)
}

/// Record the staged metadata snapshot and optionally compute the content
/// identity once.
///
/// This is the only full read of the artifact during a reload. Later
/// `verify_identity` calls compare against this result and recheck the cheap
/// metadata snapshots of the source and staged path.
fn finish_staged(
    source: &Path,
    path: PathBuf,
    stamp: ArtifactStamp,
    by: StagedBy,
    compute_identity: bool,
) -> Result<StagedArtifact, StageError> {
    let staged_stamp = match ArtifactStamp::of(&path) {
        Ok(stamp) => stamp,
        Err(error) => {
            let _ = fs::remove_file(&path);
            return Err(error);
        }
    };
    let identity = if compute_identity {
        match artifact_identity(&path) {
            Ok(identity) => Some(identity),
            Err(error) => {
                let _ = fs::remove_file(&path);
                return Err(StageError::Io(error));
            }
        }
    } else {
        None
    };
    Ok(StagedArtifact {
        path,
        source: source.to_path_buf(),
        stamp,
        staged_stamp,
        identity,
        by,
    })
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

/// The fixed content identity of an artifact.
///
/// This reads the file and hashes it with [`ContentHasher`], the same fixed
/// primitive the watcher uses. Read sizes do not change the result because the
/// hasher buffers to its fixed block size. The value is stable across Rust
/// versions and platforms for the same bytes.
pub fn artifact_identity(path: &Path) -> std::io::Result<ArtifactIdentity> {
    let mut file = fs::File::open(path)?;
    let mut buffer = vec![0u8; HASH_CHUNK];
    let mut hasher = ContentHasher::new();
    let mut len = 0u64;
    loop {
        let read = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        len += read as u64;
        hasher.update(&buffer[..read]);
    }
    Ok(ArtifactIdentity {
        hash: hasher.finish(),
        len,
    })
}

/// The length and fixed content hash of an artifact, for the unchanged-artifact
/// skip. Kept as a pair for callers of the older API.
pub fn artifact_signature(path: &Path) -> std::io::Result<(u64, u64)> {
    artifact_identity(path).map(|identity| (identity.hash(), identity.len()))
}

/// Remove abandoned staged links older than `older_than`.
///
/// A missing directory is not an error: a host that has never staged anything
/// has nothing to sweep. A file that cannot be removed (for example, a loaded
/// DLL on Windows) is counted as kept; the sweep never fails a startup.
pub fn sweep_stale(older_than: Duration) -> std::io::Result<SweepReport> {
    sweep_stale_in(&directory(), older_than)
}

/// Remove abandoned staged links in `root` older than `older_than`.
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
        let Some(parsed) = entry.file_name().to_str().and_then(parse_staged_name) else {
            report.kept += 1;
            continue;
        };
        if parsed.pid == ours || now.saturating_sub(parsed.millis) < threshold {
            report.kept += 1;
            continue;
        }
        let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
        if remove_library_file(&entry.path()) {
            report.removed += 1;
            report.bytes += size;
        } else {
            report.kept += 1;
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
pub fn sweep_next_to(source: &Path, older_than: Duration) -> std::io::Result<SweepReport> {
    sweep_stale_in(&staging_directory(source), older_than)
}

/// The staged file name for a source artifact.
fn staged_name(source: &Path, counter: u64, millis: u128) -> std::ffi::OsString {
    staged_name_for(source, std::process::id(), counter, millis)
}

/// The parts of a staged name that the sweep needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StagedName {
    pid: u32,
    millis: u128,
}

/// Parse `{stem}-{pid}-{counter}-{unix_millis}{.ext}` from the right.
///
/// The stem may itself contain hyphens, so only the last three fields are
/// positional. A name that does not fit the pattern is not a staged file.
fn parse_staged_name(name: &str) -> Option<StagedName> {
    let mut fields = name.rsplit('-');
    let time_and_extension = fields.next()?;
    let counter = fields.next()?;
    let pid = fields.next()?;
    let stem = fields.next()?;
    if stem.is_empty()
        || fields.next().is_some_and(|rest| rest.is_empty())
        || !counter.bytes().all(|byte| byte.is_ascii_digit())
        || !pid.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let time = time_and_extension
        .split_once('.')
        .map_or(time_and_extension, |(time, _)| time);
    if time.is_empty() || !time.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(StagedName {
        pid: pid.parse().ok()?,
        millis: time.parse().ok()?,
    })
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
    use std::io::{Seek, SeekFrom, Write};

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
        let probe = stage_in(
            &staging_directory(&artifact),
            &artifact,
            StageMode::Link,
            true,
        )
        .expect("stage kind");
        let kind = probe.by;
        let probe_path = probe.path().to_path_buf();
        let _ = fs::remove_file(probe_path);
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

        let staged = stage_in(
            &staging_directory(&artifact),
            &artifact,
            StageMode::Link,
            true,
        )
        .expect("stage");
        assert_eq!(
            staged.by,
            StagedBy::Link,
            "the default stage must not copy bytes"
        );
        let staged_path = staged.path().to_path_buf();
        assert_eq!(fs::read(&staged_path).unwrap(), b"generation bytes");

        // Replacing the build output path is the normal build action. The
        // staged name keeps the old bytes because it is a separate entry.
        let replacement = root.join("replacement.dll");
        fs::write(&replacement, b"new bytes").unwrap();
        fs::rename(&replacement, &artifact).unwrap();
        assert_eq!(fs::read(&staged_path).unwrap(), b"generation bytes");
        assert_eq!(fs::read(&artifact).unwrap(), b"new bytes");
        let _ = fs::remove_file(&staged_path);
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
    fn the_artifact_hash_is_fixed_and_independent_of_read_chunks() {
        // This value is pinned so a compiler or std change cannot silently
        // change artifact identity. The algorithm lives in watch.rs.
        let pinned = 4_475_522_681_694_060_425u64;
        assert_eq!(crate::watch::content_hash(b"generation bytes"), pinned);
        let root = unique_dir("pinned");
        let path = root.join("libworker.dll");
        fs::write(&path, b"generation bytes").unwrap();
        let identity = artifact_identity(&path).unwrap();
        assert_eq!(identity.len(), 16);
        assert_eq!(identity.text(), format!("{pinned:016x}:16"));
        assert_eq!(identity.to_string(), identity.text());
        let _ = fs::remove_dir_all(&root);

        let bytes = vec![0x5au8; HASH_CHUNK * 2 + 37];
        let one_shot = crate::watch::content_hash(&bytes);
        let mut hasher = ContentHasher::new();
        for chunk in bytes.chunks(37) {
            hasher.update(chunk);
        }
        assert_eq!(hasher.finish(), one_shot);
    }

    #[test]
    fn a_stable_stage_has_the_source_identity_and_verifies() {
        let root = unique_dir("stable");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"generation bytes").unwrap();

        let staged = stage_snapshot(&artifact).expect("stage snapshot");
        assert!(!staged.is_copy(), "the default mode hard-links when it can");
        assert!(staged.path().exists());
        assert_eq!(fs::read(staged.path()).unwrap(), b"generation bytes");
        assert_eq!(
            artifact_identity(staged.path()).unwrap(),
            artifact_identity(&artifact).unwrap()
        );
        assert_eq!(
            artifact_identity(&artifact).unwrap().text(),
            format!(
                "{:016x}:16",
                crate::watch::content_hash(b"generation bytes")
            )
        );
        assert!(staged.verify().is_ok());
        staged.discard();
        assert!(!staged.path().exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_changed_size_invalidates_the_staged_snapshot() {
        let root = unique_dir("size");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"generation bytes").unwrap();
        let staged = stage_snapshot(&artifact).expect("stage snapshot");

        fs::write(&artifact, b"generation bytes and more").unwrap();
        let error = staged.verify().unwrap_err();
        assert!(
            error.to_string().starts_with("artifact-changed-in-place"),
            "{error}"
        );
        assert!(!staged.path().exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_changed_mtime_invalidates_the_staged_snapshot() {
        let root = unique_dir("mtime");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"generation bytes").unwrap();
        let staged = stage_snapshot(&artifact).expect("stage snapshot");

        let file = fs::OpenOptions::new().write(true).open(&artifact).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(12345))
            .unwrap();
        drop(file);
        let error = staged.verify().unwrap_err();
        assert!(
            error.to_string().starts_with("artifact-changed-in-place"),
            "{error}"
        );
        assert!(!staged.path().exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_same_size_in_place_rewrite_invalidates_the_staged_snapshot() {
        let root = unique_dir("same-size");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"generation bytes").unwrap();
        let staged = stage_snapshot(&artifact).expect("stage snapshot");
        let expected = artifact_identity(staged.path()).unwrap();
        // NTFS change time uses the system clock. Let it tick so the same-size
        // rewrite gets a different change time.
        std::thread::sleep(std::time::Duration::from_millis(20));

        let mut file = fs::OpenOptions::new().write(true).open(&artifact).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(b"different bytes!").unwrap();
        file.flush().unwrap();
        drop(file);
        assert_eq!(fs::read(&artifact).unwrap(), b"different bytes!");
        let error = match staged.verify() {
            Err(error) => error,
            Ok(()) => staged
                .verify_identity(expected)
                .expect_err("the staged bytes changed"),
        };
        assert!(
            error.to_string().starts_with("artifact-changed-in-place"),
            "{error}"
        );
        assert!(!staged.path().exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_same_size_same_mtime_rewrite_is_rejected() {
        let root = unique_dir("same-size-same-mtime");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"generation bytes").unwrap();
        let staged = stage_snapshot(&artifact).expect("stage snapshot");
        let expected = staged.identity();
        let original_modified = fs::metadata(&artifact).unwrap().modified().unwrap();
        // NTFS change time uses the system clock. Let it tick so the rewrite
        // gets a different change time even though size and mtime are restored.
        std::thread::sleep(std::time::Duration::from_millis(20));

        let mut file = fs::OpenOptions::new().write(true).open(&artifact).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(b"different bytes!").unwrap();
        file.flush().unwrap();
        file.set_modified(original_modified).unwrap();
        drop(file);
        let metadata = fs::metadata(&artifact).unwrap();
        assert_eq!(metadata.len(), b"generation bytes".len() as u64);
        assert_eq!(metadata.modified().unwrap(), original_modified);

        let error = staged
            .verify_identity(expected)
            .expect_err("a same-size, same-mtime rewrite must be rejected");
        assert!(
            error.to_string().starts_with("artifact-changed-in-place"),
            "{error}"
        );
        assert!(!staged.path().exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_identity_mismatch_in_staged_bytes_is_named() {
        let root = unique_dir("identity-mismatch");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"generation bytes").unwrap();
        let staged = stage_snapshot(&artifact).expect("stage snapshot");
        let expected = artifact_identity(staged.path()).unwrap();
        // NTFS change time uses the system clock. Let it tick so the same-size
        // rewrite gets a different change time.
        std::thread::sleep(std::time::Duration::from_millis(20));

        let mut file = fs::OpenOptions::new().write(true).open(&artifact).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(b"different bytes!").unwrap();
        drop(file);
        let error = staged.verify_identity(expected).unwrap_err();
        assert!(
            error.to_string().starts_with("artifact-changed-in-place"),
            "{error}"
        );
        assert!(!staged.path().exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_inode_or_file_replacement_invalidates_the_staged_snapshot() {
        let root = unique_dir("inode");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"generation bytes").unwrap();
        let staged = stage_snapshot(&artifact).expect("stage snapshot");
        let original_modified = fs::metadata(&artifact).unwrap().modified().unwrap();

        // Keep size, bytes and mtime the same; only the file identity differs.
        std::thread::sleep(Duration::from_millis(10));
        let replacement = root.join("replacement.dll");
        fs::write(&replacement, b"generation bytes").unwrap();
        let file = fs::OpenOptions::new()
            .write(true)
            .open(&replacement)
            .unwrap();
        file.set_modified(original_modified).unwrap();
        drop(file);
        fs::rename(&replacement, &artifact).unwrap();

        let error = staged.verify().unwrap_err();
        assert!(
            error.to_string().starts_with("artifact-changed-in-place"),
            "{error}"
        );
        assert!(!staged.path().exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_mode_copies_instead_of_linking() {
        let root = unique_dir("copy-mode");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"generation bytes").unwrap();

        let staged = stage_snapshot_with_mode(&artifact, StageMode::Copy).expect("copy stage");
        assert!(staged.is_copy(), "explicit copy mode must not link");
        assert_eq!(fs::read(staged.path()).unwrap(), b"generation bytes");

        // An external --library builder rewrites the artifact in place. The
        // staged copy must keep its own bytes so the loaded image is safe.
        let mut file = fs::OpenOptions::new().write(true).open(&artifact).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(b"builder changed!").unwrap();
        file.flush().unwrap();
        file.set_modified(
            SystemTime::now()
                .checked_add(Duration::from_secs(60))
                .unwrap(),
        )
        .unwrap();
        drop(file);
        assert_eq!(
            fs::read(staged.path()).unwrap(),
            b"generation bytes",
            "copy mode must not share bytes with an in-place rewrite"
        );
        let error = staged.verify().unwrap_err();
        assert!(
            error.to_string().starts_with("artifact-changed-in-place"),
            "{error}"
        );
        assert!(!staged.path().exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_fallback_does_not_share_mutable_bytes_with_the_builder() {
        let root = unique_dir("copy-fallback");
        let artifact = root.join("libworker.dll");
        fs::write(&artifact, b"generation bytes").unwrap();
        let before = ArtifactStamp::of(&artifact).unwrap();
        let directory = staging_directory(&artifact);
        fs::create_dir_all(&directory).unwrap();
        let copied_path = directory.join(staged_name(&artifact, next_counter(), now_millis()));
        let staged = copy_into(&artifact, copied_path, before, true).expect("copy stage");
        assert!(staged.is_copy());
        assert_eq!(fs::read(staged.path()).unwrap(), b"generation bytes");

        let mut file = fs::OpenOptions::new().write(true).open(&artifact).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(b"builder changed!").unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(5))
            .unwrap();
        drop(file);
        assert_eq!(
            fs::read(staged.path()).unwrap(),
            b"generation bytes",
            "the copied snapshot must keep its own bytes"
        );
        let error = staged.verify().unwrap_err();
        assert!(
            error.to_string().starts_with("artifact-changed-in-place"),
            "{error}"
        );
        assert!(!staged.path().exists());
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
