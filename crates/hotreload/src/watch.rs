//! Content-based watching for a development reload loop.
//!
//! A timestamp is not enough: filesystems can have coarse clocks, and a
//! same-size rewrite can keep the mtime. This watcher hashes names and bytes
//! under the paths it was given. It is polling rather than an OS event API,
//! which keeps it dependency-free and deterministic in tests; the cost is a
//! few file reads every interval over source trees, not a production database.
//!
//! A tree with enough files is hashed on a bounded worker set: each file gets
//! an independent hash, and the file hashes are combined in sorted path order.
//! The result is deterministic and independent of thread scheduling.

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Initial state for FNV-style mixing; it is a seed, not a persisted contract.
const SEED: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0000_0100_0000_01b3;
/// Each worker gets at least this many files; a scan with fewer than twice
/// this stays on the calling thread.
const FILES_PER_WORKER: usize = 8;
/// Spawning more workers than this costs more than the reads they share.
const MAX_WORKERS: usize = 12;
/// Read and hash in cache-sized blocks. Whole-file reads write the file into
/// memory once and then read it back to hash it; a 128 KiB block stays in L2.
/// The boundary is fixed, so the fingerprint does not depend on partial reads.
const READ_CHUNK: usize = 128 * 1024;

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

    /// A combined 64-bit hash of every path and its contents.
    ///
    /// It is a change detector, not a security token. The exact value is an
    /// implementation detail and can change between versions; compare values
    /// from the same build, not persisted ones.
    pub fn hash(&self) -> u64 {
        self.hash
    }

    fn empty() -> Fingerprint {
        Fingerprint {
            hash: SEED,
            files: 0,
        }
    }
}

/// Hash one path and its bytes with a fixed seed.
fn hash_file(path: &Path, buffer: &mut [u8]) -> u64 {
    let mut hash = SEED;
    feed(&mut hash, path.to_string_lossy().as_bytes());
    feed(&mut hash, b"\0");
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(_) => {
            // An unreadable file still changes when it is replaced by a
            // readable one; the marker keeps that transition visible.
            feed(&mut hash, b"<unreadable>");
            return hash;
        }
    };
    let mut filled = 0;
    loop {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => {
                filled += read;
                if filled == buffer.len() {
                    feed(&mut hash, buffer);
                    filled = 0;
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => {
                feed(&mut hash, b"<unreadable>");
                return hash;
            }
        }
    }
    if filled > 0 {
        feed(&mut hash, &buffer[..filled]);
    }
    hash
}

/// Hash every file, in parallel when the tree is large enough.
fn hash_files(files: &[PathBuf]) -> Vec<u64> {
    let parallelism = std::thread::available_parallelism()
        .map(|workers| workers.get())
        .unwrap_or(1);
    let workers = parallelism
        .min(files.len() / FILES_PER_WORKER)
        .clamp(1, MAX_WORKERS);
    if workers == 1 {
        let mut buffer = vec![0u8; READ_CHUNK];
        return files
            .iter()
            .map(|path| hash_file(path, &mut buffer))
            .collect();
    }

    let chunk = files.len().div_ceil(workers);
    let mut hashes = vec![0; files.len()];
    let mut chunks = hashes.chunks_mut(chunk).zip(files.chunks(chunk));
    // Keep the calling thread busy with one chunk. This saves a spawn and a
    // context switch without changing the amount of work in parallel.
    let (last_hash_chunk, last_file_chunk) = chunks.next_back().unwrap();
    std::thread::scope(|scope| {
        for (hash_chunk, file_chunk) in chunks {
            scope.spawn(move || hash_chunk_of(hash_chunk, file_chunk));
        }
        hash_chunk_of(last_hash_chunk, last_file_chunk);
    });
    hashes
}

fn hash_chunk_of(hashes: &mut [u64], files: &[PathBuf]) {
    let mut buffer = vec![0u8; READ_CHUNK];
    for (slot, path) in hashes.iter_mut().zip(files) {
        *slot = hash_file(path, &mut buffer);
    }
}

/// Mix bytes in 32-byte blocks made of four independent 8-byte lanes. Four
/// dependency chains hide the multiply latency that one lane exposes. The
/// function is fixed in this source, so a fingerprint is stable across
/// compiler versions.
fn feed(hash: &mut u64, bytes: &[u8]) {
    let (blocks, tail) = bytes.as_chunks::<32>();
    let mut lanes = [
        *hash,
        hash.rotate_left(17) ^ 0x9e37_79b9_7f4a_7c15,
        hash.rotate_left(33) ^ 0xbf58_476d_1ce4_e5b9,
        hash.rotate_left(49) ^ 0x94d0_49bb_1331_11eb,
    ];
    for block in blocks {
        let words = block.as_chunks::<8>().0;
        for (lane, word) in lanes.iter_mut().zip(words) {
            *lane = (lane.rotate_left(5) ^ u64::from_le_bytes(*word)).wrapping_mul(PRIME);
        }
    }
    let mut value = lanes[0]
        .rotate_left(1)
        .wrapping_add(lanes[1].rotate_left(11))
        .wrapping_add(lanes[2].rotate_left(21))
        .wrapping_add(lanes[3].rotate_left(31));
    mix8(&mut value, tail);
    *hash = value;
}

/// Finish a block with the original 8-byte step, so a short path or a tail
/// stays cheap and every byte still contributes.
fn mix8(hash: &mut u64, bytes: &[u8]) {
    let mut value = *hash;
    let (chunks, tail) = bytes.as_chunks::<8>();
    for chunk in chunks {
        let word = u64::from_le_bytes(*chunk);
        value = (value.rotate_left(5) ^ word).wrapping_mul(PRIME);
    }
    if !tail.is_empty() {
        let mut word = 0u64;
        for (index, byte) in tail.iter().enumerate() {
            word |= u64::from(*byte) << (index * 8);
        }
        value = (value.rotate_left(5) ^ word ^ (tail.len() as u64)).wrapping_mul(PRIME);
    }
    *hash = value;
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
        let mut files = Vec::new();
        for path in &self.paths {
            collect(path, &mut files);
        }
        // A vector plus one sort is several times cheaper than inserting into
        // a tree for a flat source tree. Overlapping roots can add the same
        // path twice; `dedup` restores the set semantics.
        files.sort_unstable();
        files.dedup();
        let count = files.len();
        let mut hash = SEED;
        for file_hash in hash_files(&files) {
            hash = (hash.rotate_left(7) ^ file_hash).wrapping_mul(PRIME);
        }
        Fingerprint { hash, files: count }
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

fn collect(path: &Path, files: &mut Vec<PathBuf>) {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if metadata.is_file() {
        files.push(path.to_path_buf());
        return;
    }
    if !metadata.is_dir() {
        return;
    }

    // Walk iteratively and use the type that `read_dir` already carries. The
    // old recursive form asked for each entry's metadata again, which is an
    // extra syscall per file on Windows.
    let mut pending = vec![path.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if matches!(name.to_str(), Some("target" | ".git" | "node_modules")) {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let entry_path = entry.path();
            if file_type.is_dir() {
                pending.push(entry_path);
            } else if file_type.is_file() {
                files.push(entry_path);
            }
        }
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
    fn a_parallel_scan_is_deterministic() {
        let temp = Temp::new("parallel");
        for index in 0..40 {
            temp.write(
                &format!("src/file{index:02}.rs"),
                &format!("pub fn f{index}() {{}}"),
            );
        }
        let watcher = Watcher::new([temp.0.join("src")]);
        let first = watcher.scan();
        assert_eq!(first.files(), 40);
        assert_eq!(first, watcher.scan());
    }

    #[test]
    fn concurrent_watchers_agree_on_a_parallel_tree() {
        let temp = Temp::new("concurrent");
        for index in 0..40 {
            temp.write(
                &format!("src/file{index:02}.rs"),
                &format!("pub fn f{index}() {{}}"),
            );
        }
        let watcher = Watcher::new([temp.0.join("src")]);
        let other = watcher.clone();
        let first = std::thread::spawn(move || watcher.scan());
        let second = std::thread::spawn(move || other.scan());
        let first = first.join().unwrap();
        let second = second.join().unwrap();
        assert_eq!(first, second);
        assert_eq!(first.files(), 40);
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
