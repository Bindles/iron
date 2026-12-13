//! Watcher scan benchmark: how long a poll costs at 1,000 and 10,000 files.
//!
//! ```text
//! cargo bench -p hotreload-cabi --bench watch_scan
//! cargo bench -p hotreload-cabi --bench watch_scan -- --smoke
//! cargo bench -p hotreload-cabi --bench watch_scan -- --phases 10000
//! ```
//!
//! The first scan reads and hashes every file (cold). Every later scan should
//! be stat-only: the stamp cache re-reads a file only when its length, mtime
//! or change time moved. `rehashed` is the count from the last scan; it must be
//! zero in the warm rows, or the cache is not doing its job.
//!
//! The tree is created under the system temp directory and removed at the end.
//! The 10,000-file case writes about 10 MiB, which takes a few seconds on
//! Windows; that time is outside the measurement.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hotreload::watch::{Watcher, RECENT_WINDOW};

const WARM_SCANS: usize = 20;

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    if let Some(index) = arguments.iter().position(|argument| argument == "--phases") {
        let files = arguments
            .get(index + 1)
            .and_then(|value| value.parse().ok())
            .unwrap_or(1_000);
        phases(files, 1024);
        return;
    }
    let smoke = arguments.iter().any(|argument| argument == "--smoke");
    println!("hotreload watcher scan benchmark");
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!(
        "recent window: {} ms; files touched inside it are re-read by design",
        RECENT_WINDOW.as_millis()
    );
    println!();
    println!(
        "{:<10} {:>10} {:>12} {:>10} {:>10} {:>9}",
        "files", "file size", "tree bytes", "cold p50", "scan p50", "scan p99"
    );

    let cases: &[(usize, usize)] = if smoke {
        &[(1_000, 1024)]
    } else {
        &[(1_000, 1024), (1_000, 10 * 1024), (10_000, 1024)]
    };
    for &(files, file_bytes) in cases {
        run_case(files, file_bytes, if smoke { 3 } else { WARM_SCANS });
    }
}

fn run_case(files: usize, file_bytes: usize, warm_scans: usize) {
    let root = temp_root(files, file_bytes);
    build_tree(&root, files, file_bytes);

    // Files touched now are inside the recent window; wait once so the warm
    // rows measure the steady state a poll sees between saves.
    std::thread::sleep(RECENT_WINDOW + Duration::from_millis(100));

    let mut cold = Vec::new();
    for _ in 0..3 {
        let started = Instant::now();
        let watcher = Watcher::new([root.clone()]);
        cold.push(started.elapsed());
        let fingerprint = watcher.scan();
        assert_eq!(fingerprint.files(), files, "every file is listed");
    }

    let watcher = Watcher::new([root.clone()]);
    let mut warm = Vec::with_capacity(warm_scans);
    let mut rehashed = 0;
    for _ in 0..warm_scans {
        let started = Instant::now();
        let fingerprint = watcher.scan();
        warm.push(started.elapsed());
        rehashed = watcher.last_hashed();
        assert_eq!(fingerprint.files(), files);
    }

    println!(
        "{:<10} {:>9} B {:>11} B {:>9} {:>9} {:>8}",
        files,
        file_bytes,
        files * file_bytes,
        millis(p50(&cold)),
        millis(p50(&warm)),
        millis(p99(&warm)),
    );
    println!(
        "           warm scans: {} | re-read on the last scan: {} | cold p99: {}",
        warm.len(),
        rehashed,
        millis(p99(&cold))
    );
    if rehashed != 0 {
        println!("           warning: a warm scan re-read files; the stamp cache missed");
    }

    std::fs::remove_dir_all(&root).ok();
}

/// Where a warm scan spends its time, one step at a time.
///
/// Each column adds one cost to the previous one: the directory walk, a path
/// allocation per file, the directory entry's metadata, the sort, and finally
/// a real [`Watcher::scan`]. The difference between two rows is the cost that
/// step adds, not the cost of the whole scan.
fn phases(files: usize, file_bytes: usize) {
    let root = temp_root(files, file_bytes);
    build_tree(&root, files, file_bytes);
    std::thread::sleep(RECENT_WINDOW + Duration::from_millis(100));
    println!("phase breakdown: {files} files of {file_bytes} B");
    println!("{:<28} {:>10}", "phase", "p50");

    measure("walk: names only", || {
        let mut count = 0usize;
        let mut pending = vec![root.clone()];
        while let Some(directory) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_dir() {
                    pending.push(entry.path());
                } else if file_type.is_file() {
                    count += 1;
                }
            }
        }
        std::hint::black_box(count);
    });

    measure("walk: + path buffer", || {
        let mut paths = Vec::with_capacity(files);
        let mut pending = vec![root.clone()];
        while let Some(directory) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if file_type.is_dir() {
                    pending.push(path);
                } else if file_type.is_file() {
                    paths.push(path);
                }
            }
        }
        std::hint::black_box(&paths);
    });

    measure("walk: + entry metadata", || {
        let mut stamps = Vec::with_capacity(files);
        let mut pending = vec![root.clone()];
        while let Some(directory) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if file_type.is_dir() {
                    pending.push(path);
                } else if file_type.is_file() {
                    let modified = entry.metadata().ok().and_then(|m| m.modified().ok());
                    stamps.push((path, modified));
                }
            }
        }
        std::hint::black_box(&stamps);
    });

    measure("walk: + sort", || {
        let mut paths = Vec::with_capacity(files);
        let mut pending = vec![root.clone()];
        while let Some(directory) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if file_type.is_dir() {
                    pending.push(path);
                } else if file_type.is_file() {
                    paths.push(path);
                }
            }
        }
        paths.sort_unstable_by(|left, right| left.as_os_str().cmp(right.as_os_str()));
        std::hint::black_box(&paths);
    });

    let watcher = Watcher::new([root.clone()]);
    measure("watcher: warm scan", || {
        std::hint::black_box(watcher.scan());
    });

    std::fs::remove_dir_all(&root).ok();
}

fn measure(label: &str, mut step: impl FnMut()) {
    for _ in 0..3 {
        step();
    }
    let mut samples = Vec::with_capacity(20);
    for _ in 0..20 {
        let started = Instant::now();
        step();
        samples.push(started.elapsed());
    }
    println!("{label:<28} {:>10}", millis(p50(&samples)));
}

fn build_tree(root: &Path, files: usize, file_bytes: usize) {
    let content = vec![b'x'; file_bytes];
    for index in 0..files {
        let directory = root.join(format!("d{:02}", index % 32));
        std::fs::create_dir_all(&directory).expect("create a tree directory");
        std::fs::write(directory.join(format!("f{index:05}.rs")), &content)
            .expect("write a tree file");
    }
}

fn temp_root(files: usize, file_bytes: usize) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "hotreload-watch-bench-{}-{files}-{file_bytes}",
        std::process::id()
    ));
    std::fs::remove_dir_all(&root).ok();
    std::fs::create_dir_all(&root).expect("create the tree root");
    root
}

fn millis(duration: Duration) -> String {
    format!("{:.2} ms", duration.as_secs_f64() * 1000.0)
}

fn p50(samples: &[Duration]) -> Duration {
    percentile(samples, 50)
}

fn p99(samples: &[Duration]) -> Duration {
    percentile(samples, 99)
}

/// Nearest-rank percentile on a sorted copy.
fn percentile(samples: &[Duration], percent: usize) -> Duration {
    let mut sorted = samples.to_vec();
    sorted.sort();
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted[rank.min(sorted.len()) - 1]
}
