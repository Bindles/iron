//! Repeatable benchmark for the worker-swap path.
//!
//! Run the full measurement:
//!
//! ```text
//! cargo bench -p hotreload-cabi --bench swap
//! ```
//!
//! The benchmark builds `examples/hot-reload/guest` once, warms up the loader,
//! then times `Reloader::reload_from`. One swap stages a copy of the `cdylib`,
//! loads it, checks the ABI and protocol, replaces the current
//! `Arc<Generation>`, and unloads the old generation. Cargo time is excluded:
//! the CLI reports that separately as `last_build_ms`.
//!
//! By default the swap is measured alone. The final request proves the last
//! generation serves, but its memory is not sampled. `--serve` also serves a
//! `GET /` after every swap; memory then includes the new generation's
//! lazily created handler and runtime. `--serve-only` serves requests on one
//! generation, to separate request-path memory from generation state.
//!
//! Resident memory is sampled after the warm-up, after every cycle, and at the
//! end. The numbers are machine-dependent; the value of the benchmark is a
//! repeatable command and a visible regression on the machine that runs it.
//!
//! `--smoke` runs 3 cycles. `--swaps N` and `--warmup N` change the counts.

use std::path::Path;
use std::time::{Duration, Instant};

use hotreload::{CargoBuilder, Reloader, Request};

#[path = "swap/memory.rs"]
mod memory;

use memory::resident_memory;

const PACKAGE: &str = "hotreload-demo-guest";
const MIB: f64 = 1024.0 * 1024.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    SwapOnly,
    SwapServe,
    ServeOnly,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("swap benchmark failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (swaps, warmup, mode) = options()?;
    println!("hotreload worker-swap benchmark");
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("worker: examples/hot-reload/guest ({PACKAGE}, dev profile)");
    println!("path: stage copy + load + ABI check + atomic swap; Cargo excluded");

    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hot-reload/guest/Cargo.toml");
    let build_started = Instant::now();
    let dylib = CargoBuilder::new(&manifest, PACKAGE).build()?;
    println!(
        "worker build check: {:.0} ms (Cargo; not in the swap latency; may be a no-op)",
        build_started.elapsed().as_secs_f64() * 1000.0
    );
    let artifact_bytes = std::fs::metadata(&dylib)?.len();
    println!(
        "worker artifact: {:.1} MiB (the staging copy is in the swap latency)",
        artifact_bytes as f64 / MIB
    );

    let reloader = Reloader::open(&dylib)?;
    match mode {
        Mode::SwapOnly => swap_run(&reloader, &dylib, swaps, warmup, false),
        Mode::SwapServe => swap_run(&reloader, &dylib, swaps, warmup, true),
        Mode::ServeOnly => serve_only_run(&reloader, swaps, warmup),
    }
}

fn swap_run(
    reloader: &Reloader,
    dylib: &Path,
    swaps: usize,
    warmup: usize,
    serve: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    println!(
        "mode: {}",
        if serve {
            "swap + one GET / per generation"
        } else {
            "swap only (one final request, after the memory sample)"
        }
    );
    for _ in 0..warmup {
        reloader.reload_from(dylib)?;
        if serve {
            serve_once(reloader)?;
        }
    }

    let mut samples = Vec::with_capacity(swaps);
    let before = resident_memory();
    let mut peak = before.map(|(resident, _)| resident).unwrap_or(0);
    for _ in 0..swaps {
        let started = Instant::now();
        reloader.reload_from(dylib)?;
        let elapsed = started.elapsed();
        // The request is outside the timed swap. In serve mode it also gives
        // the memory sample the worker's per-generation handler and runtime.
        if serve {
            serve_once(reloader)?;
        }
        samples.push(elapsed);
        if let Some((resident, _)) = resident_memory() {
            peak = peak.max(resident);
        }
    }
    let after = resident_memory();
    if !serve {
        serve_once(reloader)?;
    }

    println!();
    println!("swaps: {swaps} after {warmup} warm-up");
    print_latency(&samples, "swap");
    print_memory(before, after, peak, swaps, "swap");
    if serve {
        println!("each swap served GET /: HTTP 200");
    } else {
        println!("final request: HTTP 200 (after the memory sample)");
    }
    Ok(())
}

/// Serve requests on one generation. This is a diagnostic for request-path
/// memory, not a worker swap.
fn serve_only_run(
    reloader: &Reloader,
    requests: usize,
    warmup: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("mode: serve-only (one generation, no swap)");
    for _ in 0..warmup {
        serve_once(reloader)?;
    }

    let mut samples = Vec::with_capacity(requests);
    let before = resident_memory();
    let mut peak = before.map(|(resident, _)| resident).unwrap_or(0);
    for _ in 0..requests {
        let started = Instant::now();
        serve_once(reloader)?;
        samples.push(started.elapsed());
        if let Some((resident, _)) = resident_memory() {
            peak = peak.max(resident);
        }
    }
    let after = resident_memory();

    println!();
    println!("requests: {requests} after {warmup} warm-up");
    print_latency(&samples, "request");
    print_memory(before, after, peak, requests, "request");
    Ok(())
}

/// Prove that the current generation answers a request.
fn serve_once(reloader: &Reloader) -> Result<(), Box<dyn std::error::Error>> {
    let response = reloader.handle(Request::new("GET", "/"))?;
    if response.status != 200 {
        return Err(format!("the swapped worker returned HTTP {}", response.status).into());
    }
    Ok(())
}

fn options() -> Result<(usize, usize, Mode), Box<dyn std::error::Error>> {
    let mut swaps = 100;
    let mut warmup = 10;
    let mut mode = Mode::SwapOnly;
    let mut mode_selected = false;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            // Cargo passes this to a custom benchmark even with
            // `harness = false`; it has no meaning for this binary.
            "--bench" => {}
            "--smoke" => {
                swaps = 3;
                warmup = 1;
            }
            "--serve" => select_mode(&mut mode, &mut mode_selected, Mode::SwapServe)?,
            "--serve-only" => select_mode(&mut mode, &mut mode_selected, Mode::ServeOnly)?,
            "--swaps" => {
                let value = arguments.next().ok_or("--swaps needs a count")?;
                swaps = value
                    .parse()
                    .map_err(|_| format!("--swaps needs a count, got {value}"))?;
            }
            "--warmup" => {
                let value = arguments.next().ok_or("--warmup needs a count")?;
                warmup = value
                    .parse()
                    .map_err(|_| format!("--warmup needs a count, got {value}"))?;
            }
            "-h" | "--help" => {
                println!("Usage: swap [--smoke] [--swaps N] [--warmup N] [--serve | --serve-only]");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    if swaps == 0 {
        return Err("--swaps must be at least 1".into());
    }
    Ok((swaps, warmup, mode))
}

fn select_mode(
    mode: &mut Mode,
    selected: &mut bool,
    next: Mode,
) -> Result<(), Box<dyn std::error::Error>> {
    if *selected && *mode != next {
        return Err("choose one of --serve or --serve-only".into());
    }
    *mode = next;
    *selected = true;
    Ok(())
}

fn print_latency(samples: &[Duration], noun: &str) {
    let mut micros: Vec<f64> = samples
        .iter()
        .map(|duration| duration.as_secs_f64() * 1_000_000.0)
        .collect();
    micros.sort_by(|left, right| left.total_cmp(right));
    let mean = micros.iter().sum::<f64>() / micros.len() as f64;
    let p50 = micros[percentile(50, micros.len())];
    let p95 = micros[percentile(95, micros.len())];
    let max = *micros.last().expect("at least one sample");
    println!(
        "{noun} latency: p50 {p50:.1} us | p95 {p95:.1} us | max {max:.1} us | mean {mean:.1} us"
    );
}

/// Nearest-rank percentile in a sorted sample.
fn percentile(percent: usize, len: usize) -> usize {
    let rank = (len * percent).div_ceil(100).max(1);
    (rank - 1).min(len - 1)
}

fn print_memory(
    before: Option<(u64, Option<u64>)>,
    after: Option<(u64, Option<u64>)>,
    peak: u64,
    cycles: usize,
    unit: &str,
) {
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
    println!(
        "resident delta per {unit}: {:+.1} KiB",
        delta as f64 / 1024.0 / cycles as f64
    );
    if let (Some(before_private), Some(after_private)) = (before_private, after_private) {
        let private_delta = after_private as i64 - before_private as i64;
        println!(
            "private commit: before {:.1} MiB | after {:.1} MiB | delta {:+.2} MiB",
            before_private as f64 / MIB,
            after_private as f64 / MIB,
            private_delta as f64 / MIB
        );
    }
    if delta > 16 * 1024 * 1024 {
        println!("warning: resident memory grew by more than 16 MiB over {cycles} {unit}s");
    }
}
