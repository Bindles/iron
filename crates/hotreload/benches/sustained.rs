//! Sustained acceptance proof: requests every 10 ms across 20 swaps.
//!
//! ```text
//! cargo bench -p hotreload-cabi --bench sustained
//! ```
//!
//! One thread calls `Reloader::handle` every 10 ms. The main thread performs
//! 20 swaps. Every request must return HTTP 200 and the largest start-to-start
//! gap must stay within four intervals. The report counts how many swaps had a
//! request start inside; a swap shorter than the request interval can miss one
//! without starving the request stream. The benchmark records request latency,
//! the actual cadence, resident memory, and the growth of both staging
//! directories.
//!
//! `--swaps N` and `--interval-ms N` change the run. The defaults are the
//! acceptance values: 20 swaps and one request every 10 ms.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use hotreload::staging::{directory as temp_staging_directory, staging_directory};
use hotreload::{CargoBuilder, Reloader, Request};

#[path = "swap/memory.rs"]
mod memory;

use memory::resident_memory;

const PACKAGE: &str = "hotreload-demo-guest";
const MIB: f64 = 1024.0 * 1024.0;
const DEFAULT_SWAPS: usize = 20;
const DEFAULT_INTERVAL_MS: u64 = 10;
/// A request may arrive late because the OS timer or scheduler is busy. Four
/// intervals still proves a sustained stream, not a one-off request.
const MAX_GAP_INTERVALS: u32 = 4;

struct Options {
    swaps: usize,
    interval: Duration,
}

#[derive(Clone, Copy, Default)]
struct DirStats {
    files: u64,
    bytes: u64,
}

impl DirStats {
    fn delta(self, before: DirStats) -> DirDelta {
        DirDelta {
            files: self.files as i64 - before.files as i64,
            bytes: self.bytes as i64 - before.bytes as i64,
        }
    }
}

#[derive(Clone, Copy)]
struct DirDelta {
    files: i64,
    bytes: i64,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("sustained acceptance failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let options = options()?;
    println!("hotreload sustained acceptance");
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!(
        "plan: {} swaps | one request every {} ms",
        options.swaps,
        options.interval.as_millis()
    );

    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hot-reload/guest/Cargo.toml");
    let dylib = CargoBuilder::new(&manifest, PACKAGE).build()?;
    println!(
        "worker artifact: {:.1} MiB",
        std::fs::metadata(&dylib)?.len() as f64 / MIB
    );

    let reloader = Arc::new(Reloader::open(&dylib)?);
    // Warm the first handler and its runtime before the baseline sample.
    for _ in 0..5 {
        require_success(reloader.handle(Request::new("GET", "/"))?)?;
    }

    let local_staging = staging_directory(&dylib);
    let temp_staging = temp_staging_directory();
    let local_before = dir_stats(&local_staging)?;
    let temp_before = dir_stats(&temp_staging)?;
    let rss_before = resident_memory();
    let mut rss_peak = rss_before.map(|(resident, _)| resident).unwrap_or(0);

    let stop = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::channel();
    let request_reloader = Arc::clone(&reloader);
    let request_stop = Arc::clone(&stop);
    let interval = options.interval;
    let requests = thread::spawn(move || {
        let mut latency: Vec<Duration> = Vec::new();
        let mut starts: Vec<Instant> = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        let mut next = Instant::now();
        let mut first = true;
        while !request_stop.load(Ordering::Relaxed) {
            let started = Instant::now();
            starts.push(started);
            match request_reloader.handle(Request::new("GET", "/")) {
                Ok(response) if response.status == 200 => {}
                Ok(response) => errors.push(format!("HTTP {}", response.status)),
                Err(error) => errors.push(error.to_string()),
            }
            latency.push(started.elapsed());
            if first {
                let _ = started_tx.send(());
                first = false;
            }
            next += interval;
            let now = Instant::now();
            if next > now {
                thread::sleep(next - now);
            } else {
                // A slow request must not build an unbounded catch-up burst.
                next = now;
            }
        }
        (latency, starts, errors)
    });
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "the request thread did not start")?;

    let mut swaps = Vec::with_capacity(options.swaps);
    let mut swap_intervals = Vec::with_capacity(options.swaps);
    for _ in 0..options.swaps {
        let started = Instant::now();
        reloader.reload_from(&dylib)?;
        let ended = Instant::now();
        swaps.push(ended - started);
        swap_intervals.push((started, ended));
        if let Some((resident, _)) = resident_memory() {
            rss_peak = rss_peak.max(resident);
        }
    }

    thread::sleep(interval * 2);
    stop.store(true, Ordering::Relaxed);
    let (mut request_samples, request_starts, errors) =
        requests.join().map_err(|_| "request thread panicked")?;
    // Joining the request thread means no request is in flight. A generation
    // held by such a request cannot hide the final staging state.
    let rss_after = resident_memory();
    let local_after = dir_stats(&local_staging)?;
    let temp_after = dir_stats(&temp_staging)?;
    let local_delta = local_after.delta(local_before);
    let temp_delta = temp_after.delta(temp_before);

    request_samples.sort_unstable();
    let p50 = percentile(&request_samples, 50);
    let p95 = percentile(&request_samples, 95);
    let max = request_samples.last().copied().unwrap_or_default();
    let mean = if request_samples.is_empty() {
        Duration::ZERO
    } else {
        request_samples.iter().sum::<Duration>() / request_samples.len() as u32
    };
    let swap_mean = if swaps.is_empty() {
        Duration::ZERO
    } else {
        swaps.iter().sum::<Duration>() / swaps.len() as u32
    };
    let mut gaps: Vec<Duration> = request_starts
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .collect();
    gaps.sort_unstable();
    let gap_p50 = percentile(&gaps, 50);
    let gap_p95 = percentile(&gaps, 95);
    let gap_max = gaps.last().copied().unwrap_or_default();
    let mut swaps_without_request = 0;
    let mut short_misses = 0;
    let mut long_misses = 0;
    for (start, end) in &swap_intervals {
        if request_starts
            .iter()
            .any(|request| request >= start && request < end)
        {
            continue;
        }
        swaps_without_request += 1;
        if *end - *start < interval {
            short_misses += 1;
        } else {
            long_misses += 1;
        }
    }

    println!();
    println!("requests: {}", request_samples.len());
    println!(
        "request latency: p50 {:.1} us | p95 {:.1} us | max {:.1} us | mean {:.1} us",
        micros(p50),
        micros(p95),
        micros(max),
        micros(mean)
    );
    println!(
        "request cadence: p50 {:.1} ms | p95 {:.1} ms | max {:.1} ms",
        millis(gap_p50),
        millis(gap_p95),
        millis(gap_max)
    );
    println!(
        "swaps with a request: {}/{} ({} missing: {} shorter than the interval, {} at or over it)",
        swap_intervals.len() - swaps_without_request,
        swap_intervals.len(),
        swaps_without_request,
        short_misses,
        long_misses
    );
    println!(
        "swaps: {} | mean swap {:.1} ms | max {:.1} ms",
        swaps.len(),
        millis(swap_mean),
        swaps
            .iter()
            .copied()
            .max()
            .unwrap_or_default()
            .as_secs_f64()
            * 1000.0
    );
    println!("errors: {}", errors.len());
    for error in errors.iter().take(3) {
        println!("  {error}");
    }
    print_memory(rss_before, rss_after, rss_peak);
    print_staging("local .hotreload", local_before, local_after, local_delta);
    print_staging("temp generations", temp_before, temp_after, temp_delta);

    if !errors.is_empty() {
        return Err(format!("{} requests failed during the swaps", errors.len()).into());
    }
    if request_samples.is_empty() {
        return Err("no requests ran".into());
    }
    if swaps.len() != options.swaps {
        return Err(format!("expected {} swaps, ran {}", options.swaps, swaps.len()).into());
    }
    let cadence_ceiling = interval * MAX_GAP_INTERVALS;
    if gap_max > cadence_ceiling {
        return Err(format!(
            "largest request gap was {:.1} ms; the limit for a {:.0} ms interval is {:.0} ms",
            millis(gap_max),
            millis(interval),
            millis(cadence_ceiling)
        )
        .into());
    }
    let total_files = local_delta.files + temp_delta.files;
    let total_bytes = local_delta.bytes + temp_delta.bytes;
    if total_files > 0 || total_bytes > 0 {
        return Err(format!(
            "staging grew by {total_files} files and {total_bytes} bytes after quiescence"
        )
        .into());
    }
    println!(
        "ok: {} requests every {} ms across {} swaps, zero errors, no staging growth",
        request_samples.len(),
        options.interval.as_millis(),
        swaps.len()
    );
    Ok(())
}

fn require_success(response: hotreload::Response) -> Result<(), Box<dyn std::error::Error>> {
    if response.status == 200 {
        Ok(())
    } else {
        Err(format!("the worker returned HTTP {}", response.status).into())
    }
}

fn percentile(samples: &[Duration], percent: usize) -> Duration {
    if samples.is_empty() {
        return Duration::ZERO;
    }
    let rank = (samples.len() * percent).div_ceil(100).max(1);
    samples[(rank - 1).min(samples.len() - 1)]
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000_000.0
}

fn print_memory(before: Option<(u64, Option<u64>)>, after: Option<(u64, Option<u64>)>, peak: u64) {
    let (Some((before_resident, before_private)), Some((after_resident, after_private))) =
        (before, after)
    else {
        println!("resident memory: not available on this platform");
        return;
    };
    let delta = after_resident as i64 - before_resident as i64;
    println!(
        "resident memory: before {:.1} MiB | after {:.1} MiB | delta {:+.2} MiB | peak {:.1} MiB",
        before_resident as f64 / MIB,
        after_resident as f64 / MIB,
        delta as f64 / MIB,
        peak as f64 / MIB
    );
    if let (Some(before_private), Some(after_private)) = (before_private, after_private) {
        println!(
            "private commit: before {:.1} MiB | after {:.1} MiB | delta {:+.2} MiB",
            before_private as f64 / MIB,
            after_private as f64 / MIB,
            (after_private as i64 - before_private as i64) as f64 / MIB
        );
    }
}

fn print_staging(label: &str, before: DirStats, after: DirStats, delta: DirDelta) {
    println!(
        "{label}: before {} files / {:.1} MiB | after {} files / {:.1} MiB | delta {:+} files / {:+.1} MiB",
        before.files,
        before.bytes as f64 / MIB,
        after.files,
        after.bytes as f64 / MIB,
        delta.files,
        delta.bytes as f64 / MIB
    );
}

fn dir_stats(root: &Path) -> Result<DirStats, Box<dyn std::error::Error>> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(DirStats::default())
        }
        Err(error) => return Err(error.into()),
    };
    let mut stats = DirStats::default();
    for entry in entries {
        let entry = entry?;
        let metadata = entry.metadata()?;
        if metadata.is_dir() {
            return Err(format!(
                "unexpected subdirectory in staging: {}",
                entry.path().display()
            )
            .into());
        }
        stats.files += 1;
        stats.bytes += metadata.len();
    }
    Ok(stats)
}

fn options() -> Result<Options, Box<dyn std::error::Error>> {
    let mut swaps = DEFAULT_SWAPS;
    let mut interval = Duration::from_millis(DEFAULT_INTERVAL_MS);
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--bench" => {}
            "--swaps" => {
                let value = arguments.next().ok_or("--swaps needs a count")?;
                swaps = value
                    .parse()
                    .map_err(|_| format!("--swaps needs a count, got {value}"))?;
            }
            "--interval-ms" => {
                let value = arguments.next().ok_or("--interval-ms needs a count")?;
                let millis = value
                    .parse()
                    .map_err(|_| format!("--interval-ms needs a count, got {value}"))?;
                interval = Duration::from_millis(millis);
            }
            "-h" | "--help" => {
                println!("Usage: sustained [--swaps N] [--interval-ms N]");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    if swaps == 0 {
        return Err("--swaps must be at least 1".into());
    }
    if interval.is_zero() {
        return Err("--interval-ms must be at least 1".into());
    }
    Ok(Options { swaps, interval })
}
