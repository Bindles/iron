//! Staging microbenchmark: a 100 MB hard link versus a whole-file copy.
//!
//! ```text
//! cargo bench -p hotreload-cabi --bench stage
//! ```
//!
//! The normal staging path is a hard link. It creates a directory entry and
//! copies no bytes. The copy here is the reference path for a filesystem that
//! cannot link, and the ratio shows what the link avoids.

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

    let mut link_samples = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let started = Instant::now();
        let staged = stage(&artifact)?;
        link_samples.push(started.elapsed());
        if std::fs::metadata(&staged)?.len() != SIZE {
            return Err("the staged file has the wrong length".into());
        }
        let _ = std::fs::remove_file(&staged);
    }

    let copy_target = root.join(if cfg!(windows) {
        "copy_worker.dll"
    } else {
        "copy_worker.so"
    });
    let mut copy_samples = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let started = Instant::now();
        std::fs::copy(&artifact, &copy_target)?;
        copy_samples.push(started.elapsed());
        if std::fs::metadata(&copy_target)?.len() != SIZE {
            return Err("the copied file has the wrong length".into());
        }
        let _ = std::fs::remove_file(&copy_target);
    }

    link_samples.sort();
    copy_samples.sort();
    let link_p50 = link_samples[link_samples.len() / 2];
    let copy_p50 = copy_samples[copy_samples.len() / 2];
    println!(
        "hard link p50 {:.1} us | min {:.1} us | max {:.1} us",
        micros(link_p50),
        micros(link_samples[0]),
        micros(link_samples[link_samples.len() - 1])
    );
    println!(
        "whole copy p50 {:.1} ms | min {:.1} ms | max {:.1} ms",
        micros(copy_p50) / 1000.0,
        micros(copy_samples[0]) / 1000.0,
        micros(copy_samples[copy_samples.len() - 1]) / 1000.0
    );
    if link_p50 > Duration::ZERO {
        println!(
            "link is {:.0}x faster than copy on this machine",
            copy_p50.as_secs_f64() / link_p50.as_secs_f64()
        );
    }
    Ok(())
}

fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000_000.0
}
