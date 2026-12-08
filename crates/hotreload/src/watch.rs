//! Content-based watching for a development reload loop.
//!
//! A timestamp is not enough: filesystems can have coarse clocks, and a
//! same-size rewrite can keep the mtime. This watcher hashes names and bytes
//! under the paths it was given. It is polling rather than an OS event API,
//! which keeps it dependency-free and deterministic in tests; the cost is a
//! few file reads every interval over source trees, not a production database.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A content fingerprint of the watched files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    hash: u64,
    files: usize,
}

impl Fingerprint {
    /// How many files were hashed.
    pub fn files(&self) -> usize {
        self.files
    }

    /// The FNV-1a value over every path and its contents.
    pub fn hash(&self) -> u64 {
        self.hash
    }

    fn empty() -> Fingerprint {
        Fingerprint {
            hash: 0xcbf2_9ce4_8422_2325,
            files: 0,
        }
    }

    fn mix(&mut self, path: &Path) {
        let mut hash = self.hash;
        feed(&mut hash, path.to_string_lossy().as_bytes());
        feed(&mut hash, b"\0");
        match std::fs::read(path) {
            Ok(bytes) => feed(&mut hash, &bytes),
            // An unreadable file still changes when it is replaced by a
            // readable one; the marker keeps that transition visible.
            Err(_) => feed(&mut hash, b"<unreadable>"),
        }
        self.hash = hash;
        self.files += 1;
    }
}

fn feed(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// Watch a set of files and directories for content changes.
///
/// Directories are read recursively. Build-output and repository directories
/// named `target`, `.git` and `node_modules` are skipped everywhere, so a
/// workspace root can be watched without a rebuild loop caused by its own
/// artifacts.
#[derive(Clone, Debug)]
pub struct Watcher {
    paths: Vec<PathBuf>,
    last: Fingerprint,
}

impl Watcher {
    /// Create a watcher and take its first fingerprint.
    pub fn new(paths: impl IntoIterator<Item = impl Into<PathBuf>>) -> Watcher {
        let paths: Vec<PathBuf> = paths.into_iter().map(Into::into).collect();
        let mut watcher = Watcher {
            paths,
            last: Fingerprint::empty(),
        };
        watcher.last = watcher.scan();
        watcher
    }

    /// The paths this watcher scans.
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// Take a fresh fingerprint without waiting.
    pub fn scan(&self) -> Fingerprint {
        let mut fingerprint = Fingerprint::empty();
        let mut files = BTreeSet::new();
        for path in &self.paths {
            collect(path, &mut files);
        }
        for path in files {
            fingerprint.mix(&path);
        }
        fingerprint
    }

    /// Block until the fingerprint changes, then return the new value.
    ///
    /// `poll` is the interval between scans. A zero interval is treated as one
    /// millisecond so the loop cannot spin.
    pub fn wait(&mut self, poll: Duration) -> Fingerprint {
        let poll = poll.max(Duration::from_millis(1));
        loop {
            std::thread::sleep(poll);
            let next = self.scan();
            if next != self.last {
                self.last = next;
                return next;
            }
        }
    }
}

fn collect(path: &Path, files: &mut BTreeSet<PathBuf>) {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if metadata.is_file() {
        files.insert(path.to_path_buf());
        return;
    }
    if !metadata.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if matches!(name.to_str(), Some("target" | ".git" | "node_modules")) {
            continue;
        }
        collect(&entry.path(), files);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(label: &str) -> Temp {
            let root = std::env::temp_dir().join(format!(
                "hotreload-watch-{}-{label}-{:x}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_nanos() as u64)
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(&root).unwrap();
            Temp(root)
        }

        fn write(&self, relative: &str, contents: &str) -> PathBuf {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&path, contents).unwrap();
            path
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_same_size_rewrite_changes_the_fingerprint() {
        let temp = Temp::new("same-size");
        let file = temp.write("src/main.rs", "aa");
        let watcher = Watcher::new([file.clone()]);
        let before = watcher.scan();
        std::fs::write(&file, "bb").unwrap();
        assert_ne!(before, watcher.scan());
        assert_eq!(before.files(), 1);
    }

    #[test]
    fn directory_order_does_not_change_the_fingerprint() {
        let temp = Temp::new("order");
        temp.write("src/b.rs", "b");
        temp.write("src/a.rs", "a");
        let first = Watcher::new([temp.0.join("src")]).scan();
        let second = Watcher::new([temp.0.join("src")]).scan();
        assert_eq!(first, second);
        assert_eq!(first.files(), 2);
    }

    #[test]
    fn build_directories_are_skipped() {
        let temp = Temp::new("skip");
        temp.write("src/main.rs", "fn main() {}");
        temp.write("target/debug/generated.rs", "generated");
        let fingerprint = Watcher::new([temp.0.clone()]).scan();
        assert_eq!(fingerprint.files(), 1);
    }

    #[test]
    fn wait_returns_after_a_change() {
        let temp = Temp::new("wait");
        let file = temp.write("src/main.rs", "one");
        let mut watcher = Watcher::new([file.clone()]);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            std::fs::write(file, "two").unwrap();
        });
        let changed = watcher.wait(Duration::from_millis(10));
        assert_eq!(changed.files(), 1);
        handle.join().unwrap();
    }
}
