//! Staging microbenchmark: a 100 MB whole-file copy.
//!
//! ```text
//! cargo bench -p hotreload-cabi --bench stage
//! ```
//!
//! The only staging path copies every byte. A link is not a snapshot, so the
//! host never uses one.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use hotreload::staging::stage;

const SIZE: u64 = 100 * 1024 * 1024;
const RUNS: usize = 7;

fn main() {
    let root = std::env::temp_dir().join(format!("hotreload-stage-bench-{}", std::process::id()));
    if let Err(error) = run(&root) {
        eprintln!("stage benchmark failed: {error}");
        std::process::exit(1);
    }
    let _ = std::fs::remove_dir_all(&root);
}

fn run(root: &PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(root)?;
    let artifact = root.join(if cfg!(windows) {
        "bench_worker.dll"
    } else {
        "bench_worker.so"
    });
    // A sparse file: the size is real for the copy path and costs no disk
    // until a copy writes it.
    let file = std::fs::File::create(&artifact)?;
    file.set_len(SIZE)?;
    drop(file);

    println!("stage benchmark");
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("artifact: {:.1} MiB", SIZE as f64 / (1024.0 * 1024.0));
    println!();

    let mut samples = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let started = Instant::now();
        let staged = stage(&artifact)?;
        samples.push(started.elapsed());
        if std::fs::metadata(&staged)?.len() != SIZE {
            return Err("the staged file has the wrong length".into());
        }
        let _ = std::fs::remove_file(&staged);
    }
    samples.sort();
    let p50 = samples[samples.len() / 2];
    println!(
        "whole copy p50 {:.1} ms | min {:.1} ms | max {:.1} ms",
        micros(p50) / 1000.0,
        micros(samples[0]) / 1000.0,
        micros(samples[samples.len() - 1]) / 1000.0
    );
    Ok(())
}

fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000_000.0
}
