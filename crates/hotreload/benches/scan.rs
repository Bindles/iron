//! Repeatable benchmark for the content watcher.
//!
//! ```text
//! cargo bench -p hotreload-cabi --bench scan
//! ```
//!
//! Two shapes matter for a development loop:
//!
//! * many small files, where the directory walk and per-file overhead dominate;
//! * fewer large files, where hashing the bytes dominates.
//!
//! The benchmark writes a temporary tree, runs one initial scan and two
//! warmups, then interleaves the previous sequential scanner and the current
//! `Watcher::scan` on the same tree. It reports p50/p95 latency, MiB/s,
//! files/s and the speedup ratio. The tree is synthetic and removed at the
//! end. Cargo is not involved.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hotreload::Watcher;

const MIB: f64 = 1024.0 * 1024.0;

fn main() {
    let scans = if std::env::args().any(|argument| argument == "--smoke") {
        3
    } else {
        12
    };
    if let Err(error) = run(scans) {
        eprintln!("scan benchmark failed: {error}");
        std::process::exit(1);
    }
}

fn run(scans: usize) -> Result<(), Box<dyn std::error::Error>> {
    println!("hotreload watcher-scan benchmark");
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("scans per case: {scans}");
    println!();

    case("many small files", 2_000, 2 * 1024, scans)?;
    case("large files", 64, 512 * 1024, scans)?;
    Ok(())
}

fn case(
    label: &str,
    files: usize,
    file_bytes: usize,
    scans: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let root = Temp::new(label);
    for index in 0..files {
        let contents: Vec<u8> = (0..file_bytes)
            .map(|offset| {
                (offset
                    .wrapping_mul(31)
                    .wrapping_add(index.wrapping_mul(97))
                    .wrapping_add(17)
                    & 0xff) as u8
            })
            .collect();
        std::fs::write(root.0.join(format!("file-{index:04}.bin")), contents)?;
    }

    let watcher = Watcher::new([root.0.clone()]);
    for _ in 0..2 {
        let (_, reference_files) = reference_scan(&root.0);
        assert_eq!(reference_files, files);
        let warm = watcher.scan();
        assert_eq!(warm.files(), files);
    }

    let mut reference_samples = Vec::with_capacity(scans);
    let mut optimized_samples = Vec::with_capacity(scans);
    for _ in 0..scans {
        let started = Instant::now();
        let reference = reference_scan(&root.0);
        reference_samples.push(started.elapsed());
        std::hint::black_box(reference);

        let started = Instant::now();
        let optimized = watcher.scan();
        optimized_samples.push(started.elapsed());
        assert_eq!(optimized.files(), files);
        std::hint::black_box(optimized);
    }

    let reference_p50 = percentile_duration(&reference_samples, 50);
    let optimized_p50 = percentile_duration(&optimized_samples, 50);
    let optimized_p95 = percentile_duration(&optimized_samples, 95);
    let bytes = (files * file_bytes) as f64;
    let ratio = reference_p50.as_secs_f64() / optimized_p50.as_secs_f64();
    println!(
        "{label}: {files} files, {:.1} MiB (synthetic tree)",
        bytes / MIB
    );
    println!(
        "  reference (previous scanner): p50 {:.1} ms | {:.1} MiB/s",
        reference_p50.as_secs_f64() * 1000.0,
        throughput(bytes, reference_p50)
    );
    println!(
        "  optimized: p50 {:.1} ms | p95 {:.1} ms | {:.1} MiB/s | {:.0} files/s",
        optimized_p50.as_secs_f64() * 1000.0,
        optimized_p95.as_secs_f64() * 1000.0,
        throughput(bytes, optimized_p50),
        files as f64 / optimized_p50.as_secs_f64()
    );
    println!("  speedup: {ratio:.1}x (interleaved, same tree, warm cache)");
    Ok(())
}

fn throughput(bytes: f64, duration: Duration) -> f64 {
    bytes / duration.as_secs_f64() / MIB
}

/// Nearest-rank percentile of a duration sample.
fn percentile_duration(samples: &[Duration], percent: usize) -> Duration {
    let mut sorted = samples.to_vec();
    sorted.sort();
    sorted[percentile(percent, sorted.len())]
}

/// Nearest-rank percentile index.
fn percentile(percent: usize, len: usize) -> usize {
    let rank = (len * percent).div_ceil(100).max(1);
    (rank - 1).min(len - 1)
}

/// The previous scanner, kept in the benchmark as the reference. It recurses
/// with a metadata call per entry, reads each file with `fs::read`, and mixes
/// one byte at a time.
fn reference_scan(root: &Path) -> (u64, usize) {
    let mut files = BTreeSet::new();
    reference_collect(root, &mut files);
    let mut hash = 0xcbf2_9ce4_8422_2325;
    for path in &files {
        reference_feed(&mut hash, path.to_string_lossy().as_bytes());
        reference_feed(&mut hash, b"\0");
        match std::fs::read(path) {
            Ok(bytes) => reference_feed(&mut hash, &bytes),
            Err(_) => reference_feed(&mut hash, b"<unreadable>"),
        }
    }
    (hash, files.len())
}

fn reference_collect(path: &Path, files: &mut BTreeSet<PathBuf>) {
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
        reference_collect(&entry.path(), files);
    }
}

fn reference_feed(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

struct Temp(PathBuf);

impl Temp {
    fn new(label: &str) -> Temp {
        let root = std::env::temp_dir().join(format!(
            "hotreload-scan-{}-{}-{:x}",
            std::process::id(),
            label.replace(' ', "-"),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).unwrap();
        Temp(root)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
