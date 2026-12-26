//! Small filesystem helpers shared by the lease and state stores.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// Create the parent directory of `path`, unless `path` has no parent.
pub(crate) fn ensure_parent(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    Ok(())
}

/// Return `path` with `suffix` appended to its file name.
///
/// Using `OsString` keeps non-UTF-8 paths intact and works when the path has
/// no file name (the suffix is appended to the whole path).
pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// A unique temporary path in the same directory as `path`.
///
/// A rename is atomic only inside one filesystem, so the temporary file must
/// live beside the destination. The process id and an in-process counter keep
/// two writers from sharing a temporary name.
fn temp_path(path: &Path) -> PathBuf {
    let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    with_suffix(path, &format!(".{}.{}.tmp", process::id(), sequence))
}

/// Write `bytes` to `path` through a temporary file and an atomic rename.
///
/// A reader sees either the complete old file or the complete new file, never
/// a partial write. The temporary file is removed if writing or renaming
/// fails. The parent directory is created when it does not exist.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    ensure_parent(path)?;
    let temporary = temp_path(path);
    let write_result = (|| -> io::Result<()> {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "iron-schedule-util-{tag}-{}-{nanos}",
            process::id()
        ))
    }

    #[test]
    fn atomic_write_replaces_contents_and_creates_parents() {
        let dir = temp_dir("replace");
        let path = dir.join("nested").join("state.json");
        atomic_write(&path, b"first").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");
        atomic_write(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");

        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temporary file was left behind");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn with_suffix_preserves_the_original_path() {
        assert_eq!(
            with_suffix(Path::new("dir/leader.json"), ".guard"),
            PathBuf::from("dir/leader.json.guard")
        );
        assert_eq!(
            with_suffix(Path::new("leader"), ".guard"),
            PathBuf::from("leader.guard")
        );
    }
}
