//! Content-based watching for a development reload loop.
//!
//! A timestamp alone is not enough: filesystems can have coarse clocks, and a
//! same-size rewrite can keep the mtime. This watcher hashes names and bytes
//! under the paths it was given. It is polling rather than an OS event API,
//! which keeps it dependency-free and deterministic in tests.
//!
//! # The stamp cache
//!
//! Reading and hashing every file on every tick is the old cost: O(source
//! bytes) per interval. A [`Watcher`] keeps one `Stamp` and one content hash
//! per path, and re-reads a file only when its stamp moved.
//!
//! A stamp is the length, the modification time and, on Unix, the inode change
//! time (`ctime`, which a user cannot set back). On Windows, where `std` has no
//! change time, the stamp also carries the creation time that `std` already
//! reads for free. A replaced file gets a new creation time even when its mtime
//! is restored, so that case is caught. A file whose mtime is inside
//! [`RECENT_WINDOW`] is hashed again too. That window is the guard for a
//! same-size rewrite inside one filesystem clock tick: a save is seen whether or
//! not the clock moved. The cost is bounded — only files touched in the last
//! two seconds are read again, not the tree. A Windows file older than the
//! window whose mtime and creation time are both restored after a same-size
//! rewrite can still be missed; Unix does not have that hole because `ctime`
//! cannot be restored.
//!
//! The listing buffer, the stamp map and the scan buffers are reused between
//! scans. A [`Watcher`] clone starts with an empty cache, so two threads never
//! contend on one scan. Ignore patterns skip extra files and folders by name or
//! relative path, in addition to the built-in build/tool directories.
//!
//! # Determinism
//!
//! Each file gets an independent hash, and the file hashes are combined in
//! sorted path order. The result does not depend on directory order or on
//! which worker hashed which file.

use std::collections::HashMap;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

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
/// At most this many warm requests wait for the single warm worker. When the
/// queue is full, a new best-effort warm request is dropped without blocking.
const WARM_QUEUE_LIMIT: usize = 16;

#[cfg(test)]
static WARM_REQUESTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
static WARM_THREAD_SPAWNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// A file modified this recently is hashed again even when its stamp matches.
///
/// This covers a same-size rewrite inside one filesystem clock tick, and it is
/// the only guard on a platform without a change time. Two seconds is above
/// the usual 1 s FAT and 2 s SMB granularity and well below a human's next
/// save.
pub const RECENT_WINDOW: Duration = Duration::from_secs(2);

/// Directory names that are never watched.
///
/// Build output, version control and tool caches are the common sources of a
/// self-triggered reload loop.
const SKIPPED: [&str; 9] = [
    "target",
    ".git",
    "node_modules",
    ".hotreload",
    "dist",
    "tmp",
    "coverage",
    ".next",
    ".cache",
];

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

/// Everything about a file that a cheap `stat` reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
    /// Inode change time in nanoseconds on Unix; `None` where `std` cannot
    /// read one. It is part of the stamp comparison, so a matched stamp means
    /// a matched change time too.
    changed: Option<i128>,
    /// Creation time on Windows, where `std` exposes it for free. It is part
    /// of the stamp comparison, so an atomic replacement with a restored mtime
    /// still changes the stamp. `None` on other targets.
    #[cfg(windows)]
    created: Option<SystemTime>,
}

impl Stamp {
    fn of(metadata: &std::fs::Metadata) -> Stamp {
        let modified = metadata.modified().ok();
        Stamp {
            len: metadata.len(),
            modified,
            changed: crate::platform::change_time(metadata),
            #[cfg(windows)]
            created: metadata.created().ok(),
        }
    }

    /// A recently modified file is re-read even when the stamp is unchanged.
    fn is_recent(&self, now: SystemTime) -> bool {
        match self.modified {
            Some(modified) => now
                .duration_since(modified)
                .map_or(true, |age| age < RECENT_WINDOW),
            None => true,
        }
    }
}

/// One cached file: its stamp, its content hash and the scan that saw it.
#[derive(Clone, Copy, Debug)]
struct Entry {
    stamp: Stamp,
    hash: u64,
    seen: u64,
}

/// The state behind the mutex. Every buffer is reused between scans.
#[derive(Default)]
struct Cache {
    entries: HashMap<PathBuf, Entry>,
    listing: Vec<(PathBuf, Option<Stamp>)>,
    /// Path buffers from the previous scan. A warm scan clears and refills
    /// them, so it does not allocate one `PathBuf` per file every time.
    pool: Vec<PathBuf>,
    selected: Vec<usize>,
    hashes: Vec<u64>,
    computed: Vec<u64>,
    sweep: u64,
    last_hashed: usize,
    warmed: HashMap<PathBuf, (Stamp, u64)>,
}

/// Start a best-effort background read of a dynamic library.
///
/// The watcher calls this when a watched DLL changes. The caller returns at
/// once: one shared worker thread opens the file with read/write/delete
/// sharing, reads it once, and drops the handle. The request queue is bounded;
/// when it is full the warm request is dropped instead of blocking. Errors are
/// ignored because this only warms the OS cache and filter scan; the reload
/// path still reads and verifies the bytes it loads.
pub fn warm_artifact(path: impl AsRef<Path>) {
    let sender = warm_queue();
    if sender.try_send(path.as_ref().to_path_buf()).is_ok() {
        #[cfg(test)]
        WARM_REQUESTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

fn warm_queue() -> &'static SyncSender<PathBuf> {
    static QUEUE: OnceLock<SyncSender<PathBuf>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel::<PathBuf>(WARM_QUEUE_LIMIT);
        let _ = std::thread::Builder::new()
            .name("hotreload-warm".into())
            .spawn(move || {
                #[cfg(test)]
                WARM_THREAD_SPAWNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                while let Ok(path) = receiver.recv() {
                    warm_file(&path);
                }
            });
        sender
    })
}

fn open_warm(path: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        const FILE_SHARE_WRITE: u32 = 0x2;
        const FILE_SHARE_DELETE: u32 = 0x4;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(path)
    }
    #[cfg(not(windows))]
    {
        std::fs::File::open(path)
    }
}

fn warm_file(path: &Path) {
    let Ok(mut file) = open_warm(path) else {
        return;
    };
    let mut buffer = vec![0u8; READ_CHUNK];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    drop(file);
}

fn is_dynamic_library(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("dll")
                || extension.eq_ignore_ascii_case("so")
                || extension.eq_ignore_ascii_case("dylib")
        })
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

/// Hash only the selected paths, in parallel when the selection is large
/// enough. The result is written in selection order, not path order.
fn hash_selected(files: &[(PathBuf, Option<Stamp>)], selected: &[usize], hashes: &mut Vec<u64>) {
    hashes.clear();
    hashes.resize(selected.len(), 0);
    if selected.is_empty() {
        return;
    }
    let parallelism = std::thread::available_parallelism()
        .map(|workers| workers.get())
        .unwrap_or(1);
    let workers = parallelism
        .min(selected.len() / FILES_PER_WORKER)
        .clamp(1, MAX_WORKERS);
    if workers == 1 {
        let mut buffer = vec![0u8; READ_CHUNK];
        for (slot, index) in hashes.iter_mut().zip(selected) {
            *slot = hash_file(&files[*index].0, &mut buffer);
        }
        return;
    }

    let chunk = selected.len().div_ceil(workers);
    let mut chunks = hashes.chunks_mut(chunk).zip(selected.chunks(chunk));
    // Keep the calling thread busy with one chunk. This saves a spawn and a
    // context switch without changing the amount of work in parallel.
    let (last_hash_chunk, last_selected_chunk) = chunks.next_back().expect("at least one chunk");
    std::thread::scope(|scope| {
        for (hash_chunk, selected_chunk) in chunks {
            scope.spawn(move || hash_chunk_selected(hash_chunk, files, selected_chunk));
        }
        hash_chunk_selected(last_hash_chunk, files, last_selected_chunk);
    });
}

fn hash_chunk_selected(slots: &mut [u64], files: &[(PathBuf, Option<Stamp>)], selected: &[usize]) {
    let mut buffer = vec![0u8; READ_CHUNK];
    for (slot, index) in slots.iter_mut().zip(selected) {
        *slot = hash_file(&files[*index].0, &mut buffer);
    }
}

/// Name of the fixed artifact content hash. It is recorded in status and the
/// reload journal so consumers can tell which algorithm produced an identity.
pub const CONTENT_HASH_ALGORITHM: &str = "hotreload-content-hash-v1";

/// Streaming content hash for one artifact.
///
/// This uses the same fixed `feed`, seed, prime and 128 KiB block boundary as
/// the watcher. Input chunk boundaries do not matter: bytes are buffered until
/// one full block is available, so the result depends only on the byte content.
/// The algorithm is written in this source and does not use `std`'s hasher, so
/// the same bytes get the same value across Rust versions and platforms.
///
/// It is a change detector, not a security token. Two files with different
/// lengths already have different identities; the length is reported next to
/// the hash and compared together with it.
#[derive(Clone)]
pub struct ContentHasher {
    hash: u64,
    buffer: Vec<u8>,
    filled: usize,
}

impl Default for ContentHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl ContentHasher {
    /// Start a new content hash from the fixed initial seed.
    pub fn new() -> ContentHasher {
        ContentHasher {
            hash: SEED,
            buffer: vec![0u8; READ_CHUNK],
            filled: 0,
        }
    }

    /// Add bytes to the running hash.
    pub fn update(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let space = self.buffer.len() - self.filled;
            let take = space.min(bytes.len());
            self.buffer[self.filled..self.filled + take].copy_from_slice(&bytes[..take]);
            self.filled += take;
            bytes = &bytes[take..];
            if self.filled == self.buffer.len() {
                feed(&mut self.hash, &self.buffer);
                self.filled = 0;
            }
        }
    }

    /// Finish the hash and return its 64-bit value.
    pub fn finish(mut self) -> u64 {
        if self.filled > 0 {
            feed(&mut self.hash, &self.buffer[..self.filled]);
        }
        self.hash
    }
}

/// Hash bytes with the same fixed block primitive without creating a reader.
///
pub fn content_hash(bytes: &[u8]) -> u64 {
    let mut hasher = ContentHasher::new();
    hasher.update(bytes);
    hasher.finish()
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
/// Directories are read recursively. Build-output, version control and tool
/// caches are skipped everywhere: `target`, `.git`, `node_modules`,
/// `.hotreload`, `dist`, `tmp`, `coverage`, `.next` and `.cache`. Extra ignore
/// globs are added with [`Watcher::with_ignores`].
///
/// A scan reads a file only when its stamp moved, or when it was modified in
/// the last [`RECENT_WINDOW`]. A clone starts with an empty cache.
pub struct Watcher {
    paths: Vec<PathBuf>,
    ignores: Vec<String>,
    last: Fingerprint,
    cache: Mutex<Cache>,
}

impl Clone for Watcher {
    fn clone(&self) -> Watcher {
        Watcher {
            paths: self.paths.clone(),
            ignores: self.ignores.clone(),
            last: self.last,
            // A clone gets its own cache: two threads must never hash one
            // tree through one lock. Its first scan re-reads every file.
            cache: Mutex::new(Cache::default()),
        }
    }
}

impl std::fmt::Debug for Watcher {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Watcher")
            .field("paths", &self.paths)
            .field("ignores", &self.ignores)
            .field("last", &self.last)
            .finish_non_exhaustive()
    }
}

impl Watcher {
    /// Create a watcher and take its first fingerprint.
    pub fn new(paths: impl IntoIterator<Item = impl Into<PathBuf>>) -> Watcher {
        Watcher::with_ignores(paths, std::iter::empty::<&str>())
    }

    /// Create a watcher with extra ignore globs and take its first fingerprint.
    ///
    /// A pattern without `/` matches a file or folder name at any depth. A
    /// pattern with `/` matches a slash-separated path relative to the watched
    /// root; `*` stays in one path segment, `**` crosses segments and `?`
    /// matches one character. `generated/**` also skips the `generated` folder
    /// itself.
    pub fn with_ignores(
        paths: impl IntoIterator<Item = impl Into<PathBuf>>,
        ignores: impl IntoIterator<Item = impl Into<String>>,
    ) -> Watcher {
        let paths: Vec<PathBuf> = paths.into_iter().map(Into::into).collect();
        let ignores: Vec<String> = ignores.into_iter().map(Into::into).collect();
        let mut watcher = Watcher {
            paths,
            ignores,
            last: Fingerprint::empty(),
            cache: Mutex::new(Cache::default()),
        };
        watcher.last = watcher.scan();
        watcher
    }

    /// The paths this watcher scans.
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// How many files the most recent [`Watcher::scan`] read.
    ///
    /// A stat-only scan reports zero. This is a diagnostic for the watcher
    /// bench and for a test that proves the cache is used; it is not a
    /// contract about how the next scan behaves.
    pub fn last_hashed(&self) -> usize {
        self.lock_cache().last_hashed
    }

    fn lock_cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Take a fresh fingerprint without waiting.
    pub fn scan(&self) -> Fingerprint {
        let mut cache = self.lock_cache();
        let Cache {
            entries,
            listing,
            pool,
            selected,
            hashes,
            computed,
            sweep,
            last_hashed,
            warmed,
        } = &mut *cache;
        *sweep = sweep.wrapping_add(1);
        let sweep_now = *sweep;

        // Keep the buffers instead of dropping them: the next walk clears and
        // refills each one, so a steady tree stops allocating paths.
        for (path, _) in listing.drain(..) {
            pool.push(path);
        }
        for path in &self.paths {
            collect(path, listing, pool, &self.ignores);
        }
        // A vector plus one sort is cheaper than inserting into a tree, and
        // sorting is what makes the combined hash independent of directory
        // order. Sort the OS string, not `Path`: `Path` compares component by
        // component, which is seven times slower for a flat source tree.
        // Overlapping roots can add the same path twice; `dedup_by` restores
        // the set semantics.
        listing.sort_unstable_by(|left, right| left.0.as_os_str().cmp(right.0.as_os_str()));
        if self.paths.len() > 1 {
            listing.dedup_by(|left, right| left.0 == right.0);
        }

        let now = SystemTime::now();
        hashes.clear();
        hashes.resize(listing.len(), 0);
        selected.clear();
        let mut matched = 0;
        let mut warm_paths = Vec::new();
        for (index, (path, stamp)) in listing.iter().enumerate() {
            if let Some(stamp) = stamp {
                if is_dynamic_library(path) {
                    let changed = entries.get(path).map(|entry| entry.stamp) != Some(*stamp);
                    if changed
                        && warmed.get(path).map(|(warmed_stamp, _)| *warmed_stamp) != Some(*stamp)
                    {
                        warmed.insert(path.clone(), (*stamp, sweep_now));
                        warm_paths.push(path.clone());
                    } else if let Some((_, seen)) = warmed.get_mut(path) {
                        *seen = sweep_now;
                    }
                }
            }
            let reusable = match (stamp, entries.get_mut(path)) {
                (Some(stamp), Some(entry)) if entry.stamp == *stamp && !stamp.is_recent(now) => {
                    entry.seen = sweep_now;
                    Some(entry.hash)
                }
                _ => None,
            };
            match reusable {
                Some(hash) => {
                    hashes[index] = hash;
                    matched += 1;
                }
                None => selected.push(index),
            }
        }

        for path in warm_paths {
            warm_artifact(path);
        }
        hash_selected(listing, selected, computed);
        for (slot, index) in selected.iter().enumerate() {
            let hash = computed[slot];
            hashes[*index] = hash;
            if let Some(stamp) = listing[*index].1 {
                entries.insert(
                    listing[*index].0.clone(),
                    Entry {
                        stamp,
                        hash,
                        seen: sweep_now,
                    },
                );
            }
        }
        *last_hashed = selected.len();
        // A file that is gone, or that lost its stamp, leaves the cache here.
        // When every listed file reused its entry and the counts agree, no
        // entry can be unseen, so the steady state skips the whole-map sweep.
        if matched != listing.len() || entries.len() != listing.len() {
            entries.retain(|_, entry| entry.seen == sweep_now);
        }
        warmed.retain(|_, (_, seen)| *seen == sweep_now);
        // A tree that shrinks should not pin the old tree's path buffers for
        // the rest of the session. Keep a bounded spare set and release the
        // rest; the next scan allocates only what the new tree needs.
        if pool.len() > MAX_POOL {
            pool.truncate(MAX_POOL);
            pool.shrink_to(MAX_POOL);
        }

        let mut hash = SEED;
        for file_hash in &*hashes {
            hash = (hash.rotate_left(7) ^ file_hash).wrapping_mul(PRIME);
        }
        Fingerprint {
            hash,
            files: listing.len(),
        }
    }

    /// Block until the tree has stopped changing.
    ///
    /// The first difference is returned only after `quiet` passes with no
    /// further change, so a save burst that writes several files becomes one
    /// wake-up. `poll` is the scan interval; `quiet` is the settling window.
    pub fn wait_settled(&mut self, poll: Duration, quiet: Duration) -> Fingerprint {
        let poll = poll.max(Duration::from_millis(1));
        let mut changed = loop {
            std::thread::sleep(poll);
            let next = self.scan();
            if next != self.last {
                break next;
            }
        };
        loop {
            std::thread::sleep(quiet);
            let next = self.scan();
            if next == changed {
                self.last = next;
                return next;
            }
            changed = next;
        }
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

/// Read the type that `read_dir` already carries and the metadata that the
/// directory entry may already have.
///
/// The old walk asked for each entry's `symlink_metadata` by path, which is an
/// extra syscall per file. `DirEntry::metadata` uses the directory handle, and
/// on Windows the find data, so the stamp comes with the listing.
///
/// Sibling directories are independent, so they are walked on a bounded set of
/// threads. The first level is found on the calling thread; each round then
/// splits the frontier into one group per worker. A directory with no siblings
/// stays on the calling thread, which is the common case for a tiny tree.
fn collect(
    path: &Path,
    files: &mut Vec<(PathBuf, Option<Stamp>)>,
    pool: &mut Vec<PathBuf>,
    ignores: &[String],
) {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if metadata.is_file() {
        if !ignores.is_empty() {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if ignored(ignores, Path::new(&name), &name) {
                return;
            }
        }
        files.push((path.to_path_buf(), Some(Stamp::of(&metadata))));
        return;
    }
    if !metadata.is_dir() {
        return;
    }

    let mut frontier = vec![(path.to_path_buf(), PathBuf::new())];
    while !frontier.is_empty() {
        if frontier.len() < MIN_PARALLEL_DIRECTORIES {
            let mut next = Vec::new();
            for (directory, relative) in frontier.drain(..) {
                walk_directory(&directory, &relative, files, &mut next, pool, ignores);
            }
            frontier = next;
            continue;
        }

        // A walk spends most of its time in `read_dir`, so eight workers
        // saturate the disk without paying for twelve thread starts per scan.
        let workers = frontier.len().min(WALK_WORKERS);
        let chunk = frontier.len().div_ceil(workers);
        // Give each worker its own share of the recycled path buffers. The
        // buffers are moved, not copied; a walk clears and refills each one.
        let mut pools = split_pool(pool, workers);
        let mut next = Vec::new();
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for (group, worker_pool) in frontier.chunks(chunk).zip(pools.iter_mut()) {
                handles.push(scope.spawn(move || {
                    let mut local_files = Vec::new();
                    let mut local_directories = Vec::new();
                    for (directory, relative) in group {
                        walk_directory(
                            directory,
                            relative,
                            &mut local_files,
                            &mut local_directories,
                            worker_pool,
                            ignores,
                        );
                    }
                    (local_files, local_directories)
                }));
            }
            for handle in handles {
                let (local_files, local_directories) =
                    handle.join().expect("a directory walk does not panic");
                files.extend(local_files);
                next.extend(local_directories);
            }
        });
        for worker_pool in pools {
            pool.extend(worker_pool);
        }
        frontier = next;
    }
}

/// Whether a relative path or base name matches one of the ignore globs.
///
/// A pattern with a slash matches the relative path; a pattern without one
/// matches the base name at any depth. `generated/**` also matches the folder
/// `generated` itself, so the walk does not enter it.
fn ignored(ignores: &[String], relative: &Path, name: &str) -> bool {
    if ignores.is_empty() {
        return false;
    }
    let relative = relative.to_string_lossy().replace('\\', "/");
    for ignore in ignores {
        let pattern = ignore.replace('\\', "/");
        let pattern = pattern.trim_end_matches('/');
        if pattern.is_empty() {
            continue;
        }
        if pattern.contains('/') {
            if glob_match(pattern, &relative) {
                return true;
            }
            if let Some(prefix) = pattern.strip_suffix("/**") {
                if glob_match(prefix, &relative) {
                    return true;
                }
            }
        } else if glob_match(pattern, name) {
            return true;
        }
    }
    false
}

/// Match one slash-separated glob against a slash-separated text.
fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    glob_walk(&pattern, &text)
}

fn glob_walk(pattern: &[char], text: &[char]) -> bool {
    let Some((&head, rest)) = pattern.split_first() else {
        return text.is_empty();
    };
    match head {
        '*' => {
            let double = rest.first() == Some(&'*');
            let mut rest = rest;
            while rest.first() == Some(&'*') {
                rest = &rest[1..];
            }
            // `**/` can match zero directory segments.
            if double && rest.first() == Some(&'/') && glob_walk(&rest[1..], text) {
                return true;
            }
            for end in 0..=text.len() {
                if !double && end > 0 && text[end - 1] == '/' {
                    break;
                }
                if glob_walk(rest, &text[end..]) {
                    return true;
                }
            }
            false
        }
        '?' => !text.is_empty() && text[0] != '/' && glob_walk(rest, &text[1..]),
        literal => !text.is_empty() && text[0] == literal && glob_walk(rest, &text[1..]),
    }
}

/// Fewer sibling directories than this are cheaper on the calling thread than
/// on a spawned one.
const MIN_PARALLEL_DIRECTORIES: usize = 4;
/// Threads for one directory-walk round. Thread starts are part of the scan,
/// so this is lower than the hashing cap.
const WALK_WORKERS: usize = 8;
/// Spare path buffers kept after a scan. A large tree that shrinks must not
/// hold one allocation per old file for the rest of the session.
const MAX_POOL: usize = 65_536;

/// Split the recycled path buffers into one share per walker.
///
/// `split_off` takes from the end, so the cost is the number of buffers moved
/// and not the square of the worker count.
fn split_pool(pool: &mut Vec<PathBuf>, workers: usize) -> Vec<Vec<PathBuf>> {
    let mut pools = Vec::with_capacity(workers);
    for worker in 0..workers {
        let remaining = workers - worker;
        let take = pool.len().div_ceil(remaining);
        let start = pool.len() - take;
        pools.push(pool.split_off(start));
    }
    pools
}

fn walk_directory(
    directory: &Path,
    relative: &Path,
    files: &mut Vec<(PathBuf, Option<Stamp>)>,
    directories: &mut Vec<(PathBuf, PathBuf)>,
    pool: &mut Vec<PathBuf>,
    ignores: &[String],
) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if matches!(name.to_str(), Some(name) if SKIPPED.contains(&name)) {
            continue;
        }
        let entry_relative = if ignores.is_empty() {
            PathBuf::new()
        } else if relative.as_os_str().is_empty() {
            PathBuf::from(&name)
        } else {
            relative.join(&name)
        };
        if !ignores.is_empty() && ignored(ignores, &entry_relative, &name.to_string_lossy()) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            directories.push((entry.path(), entry_relative));
        } else if file_type.is_file() {
            let stamp = entry.metadata().ok().map(|metadata| Stamp::of(&metadata));
            // Reuse a buffer from an earlier scan. Clearing keeps its
            // capacity, so a path of a similar length does not allocate.
            let mut entry_path = pool.pop().unwrap_or_default();
            entry_path.clear();
            entry_path.push(directory);
            entry_path.push(&name);
            files.push((entry_path, stamp));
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

    fn set_modified(path: &Path, time: SystemTime) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    #[cfg(windows)]
    fn set_created(path: &Path, time: SystemTime) {
        use std::os::windows::io::AsRawHandle;
        #[repr(C)]
        struct FileTime {
            dw_low_date_time: u32,
            dw_high_date_time: u32,
        }
        extern "system" {
            fn SetFileTime(
                h_file: *mut std::ffi::c_void,
                lp_creation_time: *const FileTime,
                lp_last_access_time: *const FileTime,
                lp_last_write_time: *const FileTime,
            ) -> i32;
        }
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        const EPOCH_DIFF_100NS: u64 = 116444736000000000;
        let duration = time
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let intervals = duration.as_secs() * 10_000_000
            + u64::from(duration.subsec_nanos()) / 100
            + EPOCH_DIFF_100NS;
        let filetime = FileTime {
            dw_low_date_time: (intervals & 0xFFFFFFFF) as u32,
            dw_high_date_time: (intervals >> 32) as u32,
        };
        unsafe {
            SetFileTime(
                file.as_raw_handle() as _,
                &filetime,
                std::ptr::null(),
                std::ptr::null(),
            );
        }
    }

    #[test]
    fn a_restored_mtime_same_size_rewrite_changes_the_fingerprint_in_the_window() {
        let temp = Temp::new("restored-mtime-recent");
        let file = temp.write("src/main.rs", "aa");
        let original = std::fs::metadata(&file).unwrap().modified().unwrap();
        let watcher = Watcher::new([file.clone()]);
        let before = watcher.scan();
        std::fs::write(&file, "bb").unwrap();
        set_modified(&file, original);
        let after = watcher.scan();
        assert_ne!(
            before, after,
            "a recent restored-mtime rewrite is re-hashed"
        );
        assert_eq!(after.files(), 1);
        assert!(watcher.last_hashed() >= 1, "the recent file is read again");
    }

    #[cfg(unix)]
    #[test]
    fn an_old_restored_mtime_same_size_rewrite_is_caught_by_ctime_on_unix() {
        let temp = Temp::new("restored-mtime-old");
        let file = temp.write("src/main.rs", "aa");
        let old = SystemTime::now() - Duration::from_secs(60);
        set_modified(&file, old);
        let restored = std::fs::metadata(&file).unwrap().modified().unwrap();
        let watcher = Watcher::new([file.clone()]);
        let before = watcher.scan();
        assert_eq!(
            watcher.scan(),
            before,
            "the unchanged old file is stat-only"
        );
        assert_eq!(watcher.last_hashed(), 0);
        std::fs::write(&file, "bb").unwrap();
        set_modified(&file, restored);
        let after = watcher.scan();
        assert_ne!(
            before, after,
            "Unix ctime changes even when the old mtime is restored"
        );
        assert!(watcher.last_hashed() >= 1, "ctime forces a re-read");
    }

    #[test]
    fn identical_bytes_are_not_read_again() {
        let temp = Temp::new("reuse");
        for index in 0..16 {
            temp.write(&format!("src/f{index:02}.rs"), "pub fn same() {}\n");
        }
        let watcher = Watcher::new([temp.0.join("src")]);
        // Let the recent-mtime window pass, so the next scan is the steady
        // state a poll actually sees.
        std::thread::sleep(RECENT_WINDOW + Duration::from_millis(100));
        let first = watcher.scan();
        assert_eq!(watcher.last_hashed(), 0, "an unchanged tree is stat-only");
        assert_eq!(first, watcher.scan());
        assert_eq!(first.files(), 16);
    }

    #[test]
    fn a_deleted_file_changes_the_fingerprint_and_leaves_the_cache() {
        let temp = Temp::new("deleted");
        let first = temp.write("src/a.rs", "a");
        temp.write("src/b.rs", "b");
        let watcher = Watcher::new([temp.0.join("src")]);
        let before = watcher.scan();
        assert_eq!(before.files(), 2);

        std::fs::remove_file(&first).unwrap();
        let after = watcher.scan();
        assert_eq!(after.files(), 1, "the deleted path is gone from the scan");
        assert_ne!(before, after);

        temp.write("src/a.rs", "a");
        let restored = watcher.scan();
        assert_eq!(restored.files(), 2, "a new path is picked up again");
        assert_ne!(after, restored);
    }

    #[test]
    fn a_changed_file_is_read_again_after_the_window() {
        let temp = Temp::new("read-again");
        let file = temp.write("src/main.rs", "short");
        let watcher = Watcher::new([file.clone()]);
        std::thread::sleep(RECENT_WINDOW + Duration::from_millis(100));
        let before = watcher.scan();
        assert_eq!(watcher.last_hashed(), 0);
        // A different length moves the stamp even when the clock is coarse.
        std::fs::write(&file, "a longer body").unwrap();
        let after = watcher.scan();
        assert_ne!(before, after);
        assert!(watcher.last_hashed() >= 1, "the changed file is re-read");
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
    fn build_and_tool_directories_are_skipped() {
        let temp = Temp::new("skip");
        temp.write("src/main.rs", "fn main() {}");
        for skipped in [
            "target",
            ".git",
            "node_modules",
            ".hotreload",
            "dist",
            "tmp",
            "coverage",
            ".next",
            ".cache",
        ] {
            temp.write(&format!("{skipped}/generated.rs"), "generated");
        }
        let fingerprint = Watcher::new([temp.0.clone()]).scan();
        assert_eq!(fingerprint.files(), 1);
    }

    #[test]
    fn ignore_globs_skip_named_files_and_folders_but_not_identical_bytes() {
        let temp = Temp::new("ignore");
        temp.write("src/main.rs", "source");
        temp.write("src/debug.log", "log");
        temp.write("src/nested/debug.log", "log");
        temp.write("src/generated.rs", "generated");
        temp.write("src/nested/generated/out.rs", "generated");
        temp.write("src/vendor/lib.rs", "vendor");
        temp.write("src/keep/vendor.txt", "kept");
        let watcher =
            Watcher::with_ignores([temp.0.join("src")], ["*.log", "generated", "vendor/**"]);
        let fingerprint = watcher.scan();
        assert_eq!(
            fingerprint.files(),
            3,
            "main.rs, generated.rs and vendor.txt"
        );
        assert_eq!(watcher.last_hashed(), 3);
    }

    #[test]
    fn sibling_directories_are_walked_and_agree() {
        let temp = Temp::new("siblings");
        // Eight sibling directories take the parallel walk; the two watchers
        // must still produce one deterministic fingerprint.
        for directory in 0..8 {
            for file in 0..8 {
                temp.write(
                    &format!("src/d{directory}/f{file}.rs"),
                    &format!("d{directory} f{file}"),
                );
            }
        }
        let first = Watcher::new([temp.0.join("src")]).scan();
        let second = Watcher::new([temp.0.join("src")]).scan();
        assert_eq!(first.files(), 64);
        assert_eq!(first, second);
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

    #[test]
    fn wait_settled_returns_after_the_tree_is_quiet() {
        let temp = Temp::new("settled");
        let file = temp.write("src/main.rs", "one");
        let mut watcher = Watcher::new([file.clone()]);
        let before = watcher.scan();
        let writer = std::thread::spawn(move || {
            for step in 0..3 {
                std::thread::sleep(Duration::from_millis(20));
                std::fs::write(&file, format!("step {step}")).unwrap();
            }
        });
        let started = std::time::Instant::now();
        let settled = watcher.wait_settled(Duration::from_millis(10), Duration::from_millis(60));
        let elapsed = started.elapsed();
        assert_ne!(before, settled, "the settled fingerprint sees the edits");
        assert!(
            elapsed >= Duration::from_millis(60),
            "a quiet window is observed, took {elapsed:?}"
        );
        writer.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn an_atomic_replace_with_an_old_mtime_is_not_caught_on_windows() {
        let temp = Temp::new("atomic-replace");
        let file = temp.write("src/main.rs", "aa");
        let old = SystemTime::now() - Duration::from_secs(60);
        set_modified(&file, old);
        let original = std::fs::metadata(&file).unwrap().modified().unwrap();
        #[cfg(windows)]
        let created_original = std::fs::metadata(&file).unwrap().created().unwrap();
        let watcher = Watcher::new([file.clone()]);
        let before = watcher.scan();
        assert_eq!(watcher.last_hashed(), 0);

        let replacement = temp.0.join("replacement.rs");
        std::fs::write(&replacement, "bb").unwrap();
        std::fs::rename(&replacement, &file).unwrap();
        set_modified(&file, original);
        #[cfg(windows)]
        set_created(&file, created_original);

        let after = watcher.scan();
        assert_eq!(
            before, after,
            "an atomic replace preserves creation time, so an old restored mtime stays missed"
        );
        assert_eq!(watcher.last_hashed(), 0, "the replaced file is not re-read");
    }

    #[cfg(windows)]
    #[test]
    fn an_in_place_write_with_a_restored_mtime_stays_missed_on_windows() {
        let temp = Temp::new("in-place-miss");
        let file = temp.write("src/main.rs", "aa");
        let old = SystemTime::now() - Duration::from_secs(60);
        set_modified(&file, old);
        let restored = std::fs::metadata(&file).unwrap().modified().unwrap();
        let watcher = Watcher::new([file.clone()]);
        let before = watcher.scan();
        assert_eq!(watcher.last_hashed(), 0);

        std::fs::write(&file, "bb").unwrap();
        set_modified(&file, restored);

        let after = watcher.scan();
        assert_eq!(
            before, after,
            "an in-place write with restored mtime and creation time stays missed"
        );
        assert_eq!(watcher.last_hashed(), 0, "the old file is not re-read");
    }

    #[cfg(windows)]
    #[test]
    fn a_normal_write_rename_and_move_still_behave_on_windows() {
        let temp = Temp::new("normal-write");
        let file = temp.write("src/main.rs", "aa");
        let watcher = Watcher::new([file.clone()]);
        let before = watcher.scan();
        std::fs::write(&file, "bb").unwrap();
        let after = watcher.scan();
        assert_ne!(before, after, "a normal write changes the fingerprint");

        // Rename within the tree changes the path set.
        let temp2 = Temp::new("rename-move");
        let dir = temp2.0.join("src");
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.rs");
        let b = dir.join("b.rs");
        std::fs::write(&a, "x").unwrap();
        let watcher = Watcher::new([dir.clone()]);
        let before = watcher.scan();
        std::fs::rename(&a, &b).unwrap();
        let after = watcher.scan();
        assert_ne!(before, after, "a rename changes the path set");

        // Move across directories in the tree changes the path set.
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let c = other.join("c.rs");
        std::fs::rename(&b, &c).unwrap();
        let after2 = watcher.scan();
        assert_ne!(after, after2, "a move changes the path set");
    }

    static WARM_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(feature = "loader")]
    fn compile_warm_worker(
        temp: &hotreload_testkit::TempProject,
        name: &str,
        body_b64: &str,
    ) -> PathBuf {
        let source = format!(
            r##"
#[repr(C)]
pub struct Buffer {{
    ptr: *mut u8,
    len: usize,
    cap: usize,
    status: i32,
}}

#[no_mangle]
pub extern "C" fn hot_reload_abi() -> u64 {{
    {abi:#x}u64
}}

#[no_mangle]
pub extern "C" fn hot_reload_protocol() -> u32 {{
    1
}}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(_request: *const u8, _len: usize) -> Buffer {{
    let mut bytes = br#"{{"status":200,"headers":[],"body":"{body_b64}"}}"#.to_vec();
    let ptr = bytes.as_mut_ptr();
    let len = bytes.len();
    let cap = bytes.capacity();
    std::mem::forget(bytes);
    Buffer {{ ptr, len, cap, status: 0 }}
}}

#[no_mangle]
pub unsafe extern "C" fn hot_reload_free(buffer: Buffer) {{
    if !buffer.ptr.is_null() {{
        let _ = Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap);
    }}
}}
"##,
            abi = crate::ABI_FINGERPRINT
        );
        temp.compile_cdylib(name, &source)
            .unwrap_or_else(|error| panic!("fixture `{name}` did not compile:\n{error}"))
    }

    #[cfg(feature = "loader")]
    fn warm_test_body(reloader: &crate::Reloader) -> Vec<u8> {
        reloader
            .handle(crate::Request::new("GET", "/"))
            .expect("request succeeds")
            .body
    }

    #[cfg(feature = "loader")]
    #[test]
    fn warm_handle_allows_overwrite_and_delete_then_reloads_new_bytes() {
        let temp = hotreload_testkit::TempProject::new("warm-share");
        let v1 = compile_warm_worker(&temp, "warm_share_v1", "djE=");
        let v2 = compile_warm_worker(&temp, "warm_share_v2", "djI=");
        let suffix = std::env::consts::DLL_SUFFIX;
        let current = temp.path().join(format!("current{suffix}"));
        let cold = temp.path().join(format!("cold{suffix}"));
        std::fs::copy(&v1, &current).expect("current copy");
        std::fs::copy(&v1, &cold).expect("cold copy");
        let reloader = crate::Reloader::open(&current).expect("current generation loads");
        assert_eq!(warm_test_body(&reloader), b"v1");

        let warm_handle = open_warm(&cold).expect("warm opens the cold library");
        let v2_bytes = std::fs::read(&v2).expect("read v2");
        std::fs::write(&cold, &v2_bytes)
            .expect("a build can overwrite while the warm handle is open");
        std::fs::remove_file(&cold).expect("a build can delete while the warm handle is open");
        drop(warm_handle);

        std::fs::write(&cold, &v2_bytes).expect("write the new library");
        let outcome = reloader
            .reload_from_outcome(&cold)
            .expect("reload after overwrite succeeds");
        assert!(matches!(outcome, crate::Reloaded::Swapped(_)));
        assert_eq!(warm_test_body(&reloader), b"v2");
        drop(reloader);
    }

    #[test]
    fn repeated_scans_do_not_start_more_than_one_warm_thread() {
        use std::sync::atomic::Ordering;
        let _guard = WARM_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        WARM_REQUESTS.store(0, Ordering::Relaxed);

        let temp = Temp::new("warm-repeated");
        let file = temp.write("libworker.dll", "version one");
        let watcher = Watcher::new([file.clone()]);
        for _ in 0..10 {
            watcher.scan();
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while WARM_THREAD_SPAWNS.load(Ordering::Relaxed) == 0
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            WARM_REQUESTS.load(Ordering::Relaxed),
            1,
            "repeated scans of one changed path queue one warm request"
        );
        assert_eq!(
            WARM_THREAD_SPAWNS.load(Ordering::Relaxed),
            1,
            "only one warm worker thread starts"
        );

        std::fs::write(&file, "a longer version two").unwrap();
        watcher.scan();
        assert_eq!(
            WARM_REQUESTS.load(Ordering::Relaxed),
            2,
            "a new change queues one new warm request"
        );
        assert_eq!(
            WARM_THREAD_SPAWNS.load(Ordering::Relaxed),
            1,
            "the worker thread is reused"
        );
    }

    #[test]
    fn many_changed_dlls_share_one_bounded_warm_worker() {
        use std::sync::atomic::Ordering;
        let _guard = WARM_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        WARM_REQUESTS.store(0, Ordering::Relaxed);

        let temp = Temp::new("warm-many");
        for index in 0..24 {
            temp.write(&format!("lib{index:02}.dll"), &format!("bytes {index}"));
        }
        let watcher = Watcher::new([temp.0.clone()]);
        for _ in 0..5 {
            watcher.scan();
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while WARM_THREAD_SPAWNS.load(Ordering::Relaxed) == 0
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            WARM_THREAD_SPAWNS.load(Ordering::Relaxed),
            1,
            "many changed DLLs still start only one warm worker thread"
        );
        assert!(
            WARM_REQUESTS.load(Ordering::Relaxed) <= 24,
            "each changed DLL queues at most one warm request"
        );
    }
}
