//! Production load benchmark: several connections with request logging on.
//!
//! The single-connection target (`benches/socket.rs`) times one exchange at a
//! time. This target measures the server under the load an operator sees:
//! several keep-alive HTTP/1.1 connections, each sending one request after the
//! other, with Rails-style request logging enabled. It answers the question
//! before an optimisation: how many requests per second does the whole
//! pipeline serve, what are p50 and p99, and what do the server's CPU and
//! memory cost?
//!
//! The server runs in a child process. Its CPU time and working set therefore
//! belong to the server alone; the client threads in the parent cannot be
//! mistaken for server work. The child is this same binary started with
//! `--server`; it serves the router with either `axum::serve` (`--accept axum`)
//! or the production `iron::server` hyper-util loop (`--accept iron`), writes
//! its listening address to a ready file, and sends request log lines to a
//! file, as a container sends stdout to its log collector.
//!
//! Each phase is a fresh server process, so phases share no warmed route table
//! or session store. Every connection warms up, mints one session and keeps
//! it, then sends a fixed number of requests after a shared start barrier.
//! Latency is measured per request on the client and includes the request
//! write, the response read and the header parse. The report prints p50, p99,
//! mean and max, throughput, the child's CPU seconds and cores busy, its
//! working set and peak, and the request log's lines and bytes.
//!
//! `--rate N` schedules the whole load at N requests per second instead of
//! letting each connection run as fast as it can. The parent gives every
//! worker a shared start instant and request index; workers wait until their
//! request is due, so the rate is aggregate across connections. The wait
//! sleeps for long gaps and spins for the final scheduling window, because a
//! plain sleep overshoots sub-millisecond spacing on Windows and bunches
//! requests into bursts. This is a fixed-rate load, not a closed-loop
//! throughput run.
//!
//! `--json PATH` writes the same numbers as machine-readable JSON. The budget
//! script reads this shape and the text output of the request and allocation
//! benches.
//!
//! The default run sends 8 connections × 5,000 requests = 40,000 requests, the
//! doctrine's floor of 10,000. Three phases repeat the load: the production
//! terse log (one line per request), the verbose Rails log (three lines), and
//! logging off. The differences are what each log mode costs on this machine.
//! A terse phase exists because production defaults to one line; a verbose
//! phase keeps the old three-line comparison.
//! `--smoke` runs a tiny workload so CI can prove the binary executes.
//!
//! Every number is machine-dependent. The client and the server share one
//! machine, so throughput is a lower bound, not a server capacity rating.
//! The log sink is a local file, which is faster than a container's stdout
//! pipe; a slower sink makes logging cost more. A run shorter than the OS CPU
//! clock granularity can report zero CPU (`--smoke`), so quote the full run.
//! The report is meant to compare phases of one run, not periods or machines.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, OnceLock};
use std::time::{Duration, Instant};

use iron::prelude::*;

#[cfg(all(feature = "bench-jemalloc", feature = "bench-mimalloc"))]
compile_error!("enable at most one benchmark allocator");

#[cfg(feature = "bench-jemalloc")]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[cfg(feature = "bench-mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const fn allocator_name() -> &'static str {
    #[cfg(feature = "bench-jemalloc")]
    {
        "jemalloc"
    }
    #[cfg(feature = "bench-mimalloc")]
    {
        "mimalloc"
    }
    #[cfg(not(any(feature = "bench-jemalloc", feature = "bench-mimalloc")))]
    {
        "system"
    }
}

const BODY: &[u8] = b"<h1>ok</h1>";

struct LoadController {
    ctx: Context,
}

#[iron::async_trait]
impl Controller for LoadController {
    iron::controller_context!();

    async fn index(&mut self) -> Result<Response> {
        // The load keeps one session cookie per connection, as a signed-in
        // browser would. Reading the id marks the new session as used, so the
        // framework sends its cookie during warmup and keeps the store entry.
        let _ = self.ctx.session().id();
        Ok(Response::html("<h1>ok</h1>"))
    }
}

// ----- command line --------------------------------------------------------

/// The HTTP accept loop under test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Accept {
    /// The `axum::serve` baseline.
    Axum,
    /// The production `iron::server` hyper-util loop.
    Iron,
}

impl Accept {
    fn parse(value: &str) -> Option<Accept> {
        match value {
            "axum" => Some(Accept::Axum),
            "iron" => Some(Accept::Iron),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Accept::Axum => "axum",
            Accept::Iron => "iron",
        }
    }
}

struct Options {
    connections: usize,
    requests: usize,
    warmup: usize,
    threads: usize,
    rate: Option<f64>,
    accept: Accept,
    json: Option<PathBuf>,
}

impl Options {
    fn parse(args: &[String]) -> Options {
        let cores = std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(4);
        let threads = cores.min(8);
        let mut options = Options {
            connections: threads,
            requests: 5_000,
            warmup: 100,
            threads,
            rate: None,
            accept: Accept::Iron,
            json: None,
        };

        let mut index = 0;
        while index < args.len() {
            match args[index].as_str() {
                "--smoke" => {
                    options.connections = threads.min(2);
                    options.requests = 20;
                    options.warmup = 3;
                }
                "--connections" => options.connections = number(args, &mut index, "--connections"),
                "--requests" => options.requests = number(args, &mut index, "--requests"),
                "--warmup" => options.warmup = number(args, &mut index, "--warmup"),
                "--threads" => options.threads = number(args, &mut index, "--threads"),
                "--rate" => {
                    let value = value(args, &mut index, "--rate");
                    let rate = value.parse::<f64>().unwrap_or_else(|_| {
                        eprintln!("--rate expects a number of requests per second, got {value:?}");
                        std::process::exit(2);
                    });
                    if !rate.is_finite() || rate <= 0.0 {
                        eprintln!("--rate must be a finite number greater than zero");
                        std::process::exit(2);
                    }
                    options.rate = Some(rate);
                }
                "--accept" => {
                    let value = value(args, &mut index, "--accept");
                    options.accept = Accept::parse(value).unwrap_or_else(|| {
                        eprintln!("--accept expects axum or iron, got {value:?}");
                        std::process::exit(2);
                    });
                }
                "--json" => {
                    let value = value(args, &mut index, "--json");
                    options.json = Some(PathBuf::from(value));
                }
                "--help" | "-h" => {
                    print_help();
                    std::process::exit(0);
                }
                // Cargo gives the binary a few harness flags; they do not
                // change this benchmark.
                other if other.starts_with("--bench") || other.starts_with("--test") => {}
                other => {
                    eprintln!("unknown argument {other:?}");
                    print_help();
                    std::process::exit(2);
                }
            }
            index += 1;
        }

        if options.connections == 0 || options.requests == 0 || options.threads == 0 {
            eprintln!("--connections, --requests and --threads must be at least 1");
            std::process::exit(2);
        }
        options
    }
}

fn value<'a>(args: &'a [String], index: &mut usize, flag: &str) -> &'a str {
    *index += 1;
    args.get(*index).map(String::as_str).unwrap_or_else(|| {
        eprintln!("{flag} needs a value");
        std::process::exit(2);
    })
}

fn number(args: &[String], index: &mut usize, flag: &str) -> usize {
    let value = value(args, index, flag);
    value.parse().unwrap_or_else(|_| {
        eprintln!("{flag} expects a number, got {value:?}");
        std::process::exit(2);
    })
}

fn print_help() {
    println!("iron production load benchmark");
    println!();
    println!("usage: cargo bench -p iron-framework --bench load -- [options]");
    println!();
    println!("options:");
    println!("  --connections N   concurrent keep-alive connections (default 8)");
    println!("  --requests N      requests per connection (default 5000)");
    println!("  --warmup N        warmup requests per connection (default 100)");
    println!("  --threads N       server worker threads (default: up to 8)");
    println!(
        "  --rate N          fixed aggregate requests per second (default: as fast as possible)"
    );
    println!("  --accept LOOP     axum (baseline) or iron (production hyper-util loop)");
    println!("  --json PATH       write machine-readable results to PATH");
    println!("  --smoke           tiny workload for CI");
    println!("  --help            show this text");
}

// ----- client --------------------------------------------------------------

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--server") {
        let (ready, threads, logging, verbose, accept) = server_options(&args[1..]);
        server_main(ready, threads, logging, verbose, accept);
        return;
    }

    let options = Options::parse(&args);
    run_report(&options);
}

fn server_options(args: &[String]) -> (PathBuf, usize, bool, bool, Accept) {
    let mut ready = None;
    let mut threads = 8;
    let mut logging = true;
    let mut verbose = false;
    let mut accept = Accept::Iron;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--ready" => {
                index += 1;
                ready = args.get(index).map(PathBuf::from);
            }
            "--threads" => {
                index += 1;
                threads = args
                    .get(index)
                    .and_then(|value| value.parse().ok())
                    .unwrap_or_else(|| {
                        eprintln!("--threads expects a number");
                        std::process::exit(2);
                    });
            }
            "--log-requests" => {
                index += 1;
                logging = match args.get(index).map(String::as_str) {
                    Some("on") => true,
                    Some("off") => false,
                    _ => {
                        eprintln!("--log-requests expects on or off");
                        std::process::exit(2);
                    }
                };
            }
            "--log-verbose" => {
                index += 1;
                verbose = match args.get(index).map(String::as_str) {
                    Some("on") => true,
                    Some("off") => false,
                    _ => {
                        eprintln!("--log-verbose expects on or off");
                        std::process::exit(2);
                    }
                };
            }
            "--accept" => {
                index += 1;
                accept = args
                    .get(index)
                    .and_then(|value| Accept::parse(value))
                    .unwrap_or_else(|| {
                        eprintln!("--accept expects axum or iron");
                        std::process::exit(2);
                    });
            }
            other => {
                eprintln!("unknown server argument {other:?}");
                std::process::exit(2);
            }
        }
        index += 1;
    }
    let ready = ready.unwrap_or_else(|| {
        eprintln!("--ready is required");
        std::process::exit(2);
    });
    (ready, threads, logging, verbose, accept)
}

fn run_report(options: &Options) {
    let cores = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(0);
    let total = options.connections * options.requests;

    println!("iron production load benchmark");
    println!(
        "{} {} with {cores} logical cores; {} server worker threads, {} keep-alive connections",
        std::env::consts::OS,
        std::env::consts::ARCH,
        options.threads,
        options.connections
    );
    println!(
        "{total} requests per phase, {} per connection after {} warmup requests on each",
        options.requests, options.warmup
    );
    println!(
        "GET / with an HTML response; one session per connection; release build; accept loop: {}; allocator: {}",
        options.accept.as_str(),
        allocator_name()
    );
    println!("machine-dependent numbers; run with `--smoke` for a fast CI check\n");

    let verbose = run_phase(options, true, true);
    let terse = run_phase(options, true, false);
    let without_logging = run_phase(options, false, false);

    println!(
        "\n{:<22} {:>9} {:>7} {:>11} {:>9} {:>9} {:>9} {:>9}",
        "workload", "requests", "errors", "req/s", "p50", "p99", "mean", "max"
    );
    print_latency_row(&verbose);
    print_latency_row(&terse);
    print_latency_row(&without_logging);
    println!("latency in microseconds, measured on the client per request");

    println!("\nserver process (CPU delta over the load, memory after it)");
    println!(
        "{:<22} {:>9} {:>8} {:>9} {:>13} {:>12}",
        "workload", "cpu s", "cores", "cpu/req", "working MiB", "peak MiB"
    );
    print_resource_row(&verbose);
    print_resource_row(&terse);
    print_resource_row(&without_logging);

    println!("\nrequest log");
    println!(
        "{:<22} {:>10} {:>12} {:>12}",
        "workload", "lines", "bytes", "lines/req"
    );
    print_log_row(&verbose);
    print_log_row(&terse);
    print_log_row(&without_logging);

    if !terse.log_sample.is_empty() {
        println!("\nlog sample");
        for line in &terse.log_sample {
            println!("  {line}");
        }
    }

    report_logging_cost(&verbose, &without_logging);
    report_logging_cost(&terse, &without_logging);
    report_errors(&verbose);
    report_errors(&terse);
    report_errors(&without_logging);

    if let Some(path) = &options.json {
        write_json(path, options, &[&verbose, &terse, &without_logging]);
    }

    if verbose.errors > 0 || terse.errors > 0 || without_logging.errors > 0 {
        std::process::exit(1);
    }
}

/// Write the same measurements as JSON, without a crate dependency in this
/// target. Every latency is microseconds; memory is MiB.
fn write_json(path: &Path, options: &Options, runs: &[&Run]) {
    let workloads: Vec<String> = runs
        .iter()
        .map(|run| {
            let (p50, p99, mean, max) = run.stats();
            format!(
                concat!(
                    "{{\"label\":\"{}\",\"requests\":{},\"errors\":{},",
                    "\"throughput_rps\":{:.1},\"p50_us\":{:.1},\"p99_us\":{:.1},",
                    "\"mean_us\":{:.1},\"max_us\":{:.1},",
                    "\"cpu_seconds\":{},\"cores_busy\":{},",
                    "\"working_mib\":{},\"peak_mib\":{},",
                    "\"log_lines\":{},\"log_bytes\":{}}}"
                ),
                run.label,
                run.completed,
                run.errors,
                run.throughput(),
                micros(p50),
                micros(p99),
                micros(mean),
                micros(max),
                optional_json(run.cpu_seconds, 3),
                optional_json(run.cores_busy, 3),
                optional_json(run.memory.map(|(working, _)| mib(working)), 1),
                optional_json(run.memory.map(|(_, peak)| mib(peak)), 1),
                run.log_lines,
                run.log_bytes
            )
        })
        .collect();
    let json = format!(
        concat!(
            "{{\"machine\":{{\"os\":\"{}\",\"arch\":\"{}\"}},",
            "\"accept_loop\":\"{}\",\"allocator\":\"{}\",",
            "\"connections\":{},\"requests_per_connection\":{},",
            "\"total_requests\":{},\"target_rate_rps\":{},",
            "\"workloads\":[{}]}}\n"
        ),
        std::env::consts::OS,
        std::env::consts::ARCH,
        options.accept.as_str(),
        allocator_name(),
        options.connections,
        options.requests,
        options.connections * options.requests,
        options
            .rate
            .map(|rate| format!("{rate:.1}"))
            .unwrap_or_else(|| "null".to_string()),
        workloads.join(",")
    );
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    if let Err(error) = std::fs::write(path, json) {
        eprintln!("could not write {}: {error}", path.display());
        std::process::exit(1);
    }
}

fn optional_json(value: Option<f64>, decimals: usize) -> String {
    value
        .map(|value| format!("{value:.decimals$}"))
        .unwrap_or_else(|| "null".to_string())
}

fn print_latency_row(run: &Run) {
    let (p50, p99, mean, max) = run.stats();
    println!(
        "{:<22} {:>9} {:>7} {:>11.0} {:>9.1} {:>9.1} {:>9.1} {:>9.1}",
        run.label,
        run.completed,
        run.errors,
        run.throughput(),
        micros(p50),
        micros(p99),
        micros(mean),
        micros(max)
    );
}

fn print_resource_row(run: &Run) {
    println!(
        "{:<22} {:>9} {:>8} {:>9} {:>13} {:>12}",
        run.label,
        optional(run.cpu_seconds, 3),
        optional(run.cores_busy(), 3),
        optional(run.cpu_per_request(), 1),
        optional(run.memory.map(|(working, _)| mib(working)), 1),
        optional(run.memory.map(|(_, peak)| mib(peak)), 1)
    );
}

fn print_log_row(run: &Run) {
    let per_request = if run.completed == 0 {
        0.0
    } else {
        run.log_lines as f64 / run.completed as f64
    };
    println!(
        "{:<22} {:>10} {:>12} {:>12.2}",
        run.label, run.log_lines, run.log_bytes, per_request
    );
}

fn report_logging_cost(with_logging: &Run, without_logging: &Run) {
    let (on_p50, _, _, _) = with_logging.stats();
    let (off_p50, _, _, _) = without_logging.stats();
    if without_logging.completed == 0 || off_p50 == 0 || without_logging.throughput() == 0.0 {
        return;
    }
    let delta = micros(on_p50) - micros(off_p50);
    let relative = delta / micros(off_p50) * 100.0;
    let throughput = (with_logging.throughput() / without_logging.throughput() - 1.0) * 100.0;
    println!(
        "\nlogging cost ({} - off): p50 {delta:+.1} µs ({relative:+.1}%), throughput {throughput:+.1}%",
        with_logging.label
    );
}

fn report_errors(run: &Run) {
    if run.errors == 0 {
        return;
    }
    let message = run.first_error.as_deref().unwrap_or("unknown error");
    eprintln!("{}: {} error(s); first: {message}", run.label, run.errors);
}

fn optional(value: Option<f64>, decimals: usize) -> String {
    match value {
        Some(value) => format!("{value:.decimals$}"),
        None => "n/a".to_string(),
    }
}

fn micros(nanos: u64) -> f64 {
    nanos as f64 / 1_000.0
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// One server process, one load phase, and everything measured on it.
struct Run {
    label: &'static str,
    completed: usize,
    errors: usize,
    first_error: Option<String>,
    sorted: Vec<u64>,
    wall: Duration,
    cpu_seconds: Option<f64>,
    cores_busy: Option<f64>,
    cpu_per_request: Option<f64>,
    memory: Option<(u64, u64)>,
    log_bytes: u64,
    log_lines: u64,
    log_sample: Vec<String>,
}

impl Run {
    fn throughput(&self) -> f64 {
        self.completed as f64 / self.wall.as_secs_f64()
    }

    fn cores_busy(&self) -> Option<f64> {
        self.cores_busy
    }

    fn cpu_per_request(&self) -> Option<f64> {
        self.cpu_per_request
    }

    fn stats(&self) -> (u64, u64, u64, u64) {
        if self.sorted.is_empty() {
            return (0, 0, 0, 0);
        }
        let mean = self.sorted.iter().sum::<u64>() / self.sorted.len() as u64;
        (
            percentile(&self.sorted, 50.0),
            percentile(&self.sorted, 99.0),
            mean,
            *self.sorted.last().expect("a non-empty list has a last"),
        )
    }
}

/// Nearest-rank percentile on an ascending list, in nanoseconds.
fn percentile(sorted: &[u64], percent: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let rank = (percent / 100.0 * (sorted.len() - 1) as f64).round() as usize;
    sorted[rank.min(sorted.len() - 1)]
}

fn run_phase(options: &Options, logging: bool, verbose: bool) -> Run {
    let label = match (logging, verbose) {
        (true, true) => "logging on (verbose)",
        (true, false) => "logging on (terse)",
        (false, _) => "logging off (control)",
    };
    println!("running {label}: starting a server process ...");

    let mode = match (logging, verbose) {
        (true, true) => "verbose",
        (true, false) => "terse",
        (false, _) => "off",
    };
    let dir = std::env::temp_dir().join(format!("iron-load-bench-{}-{mode}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("load benchmark directory");
    let ready = dir.join("ready");
    let log = dir.join("requests.log");
    let log_file = std::fs::File::create(&log).expect("request log file");

    let mut child = Command::new(std::env::current_exe().expect("benchmark binary path"))
        .arg("--server")
        .arg("--ready")
        .arg(&ready)
        .arg("--threads")
        .arg(options.threads.to_string())
        .arg("--log-requests")
        .arg(if logging { "on" } else { "off" })
        .arg("--log-verbose")
        .arg(if verbose { "on" } else { "off" })
        .arg("--accept")
        .arg(options.accept.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the benchmark server");

    let address = wait_for_ready(&mut child, &ready);

    let barrier = Barrier::new(options.connections + 1);
    let barrier_ref = &barrier;
    let start = Arc::new(OnceLock::<Instant>::new());
    let next = Arc::new(AtomicUsize::new(0));
    let (reports, wall, cpu_before, log_offset) = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..options.connections)
            .map(|_| {
                let start = Arc::clone(&start);
                let next = Arc::clone(&next);
                scope.spawn(move || {
                    worker(
                        address,
                        options.requests,
                        options.warmup,
                        barrier_ref,
                        start,
                        next,
                        options.rate,
                    )
                })
            })
            .collect();

        // Every worker is connected, warm and holds its session. The CPU
        // baseline and the log offset are taken here, so neither the warmup
        // requests nor the session mint are measured as load.
        barrier.wait();
        let cpu_before = proc_stats::cpu(&child);
        let log_offset = std::fs::metadata(&log)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        let started = Instant::now();
        let _ = start.set(started);
        barrier.wait();

        let reports: Vec<WorkerReport> = handles
            .into_iter()
            .map(|handle| handle.join().expect("load client thread"))
            .collect();
        (reports, started.elapsed(), cpu_before, log_offset)
    });

    let cpu_after = proc_stats::cpu(&child);
    let memory = proc_stats::memory(&child);

    child.kill().ok();
    child.wait().ok();
    let stderr = read_stderr(&mut child);

    let (log_bytes, log_lines, log_sample) = read_log(&log, log_offset);
    std::fs::remove_dir_all(&dir).ok();

    let mut completed = 0;
    let mut errors = 0;
    let mut first_error = None;
    let mut latencies = Vec::with_capacity(options.connections * options.requests);
    for report in &reports {
        completed += report.latencies.len();
        errors += report.errors;
        if first_error.is_none() {
            first_error.clone_from(&report.first_error);
        }
        latencies.extend_from_slice(&report.latencies);
    }
    latencies.sort_unstable();

    let cpu = match (cpu_before, cpu_after) {
        (Some(before), Some(after)) if after >= before => Some(after - before),
        _ => None,
    };
    let cpu_seconds = cpu.map(|cpu| cpu.as_secs_f64());
    let cores_busy = cpu_seconds.map(|cpu| cpu / wall.as_secs_f64());
    let cpu_per_request =
        cpu_seconds.and_then(|cpu| (completed > 0).then(|| cpu * 1_000_000.0 / completed as f64));

    if !stderr.trim().is_empty() {
        eprintln!("{label}: server stderr\n{}", stderr.trim());
    }

    Run {
        label,
        completed,
        errors,
        first_error,
        sorted: latencies,
        wall,
        cpu_seconds,
        cores_busy,
        cpu_per_request,
        memory,
        log_bytes,
        log_lines,
        log_sample,
    }
}

fn wait_for_ready(child: &mut Child, ready: &Path) -> SocketAddr {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(text) = std::fs::read_to_string(ready) {
            if let Ok(address) = text.trim().parse::<SocketAddr>() {
                return address;
            }
        }
        if let Some(status) = child.try_wait().expect("poll the benchmark server") {
            let stderr = read_stderr(child);
            panic!("the benchmark server exited before it was ready ({status})\n{stderr}");
        }
        if Instant::now() >= deadline {
            child.kill().ok();
            child.wait().ok();
            let stderr = read_stderr(child);
            panic!("the benchmark server was not ready within 30 s\n{stderr}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn read_stderr(child: &mut Child) -> String {
    let mut text = String::new();
    if let Some(mut handle) = child.stderr.take() {
        handle.read_to_string(&mut text).ok();
    }
    text
}

fn read_log(path: &Path, offset: u64) -> (u64, u64, Vec<String>) {
    let bytes = std::fs::read(path).unwrap_or_default();
    let start = usize::try_from(offset).unwrap_or(0).min(bytes.len());
    let tail = &bytes[start..];
    let lines = tail.iter().filter(|byte| **byte == b'\n').count() as u64;
    let head = &bytes[..bytes.len().min(8 * 1024)];
    let sample = String::from_utf8_lossy(head)
        .lines()
        .take(3)
        .map(str::to_string)
        .collect();
    (tail.len() as u64, lines, sample)
}

// ----- one client connection ----------------------------------------------

struct WorkerReport {
    latencies: Vec<u64>,
    errors: usize,
    first_error: Option<String>,
}

fn worker(
    address: SocketAddr,
    requests: usize,
    warmup: usize,
    barrier: &Barrier,
    start: Arc<OnceLock<Instant>>,
    next: Arc<AtomicUsize>,
    rate: Option<f64>,
) -> WorkerReport {
    let mut report = WorkerReport {
        latencies: Vec::with_capacity(requests),
        errors: 0,
        first_error: None,
    };

    let mut client = match Client::connect(address) {
        Ok(client) => client,
        Err(error) => {
            report.errors = 1;
            report.first_error = Some(format!("connect: {error}"));
            // The other workers and the parent wait at the barrier; a failed
            // connection must still pass through it.
            barrier.wait();
            barrier.wait();
            return report;
        }
    };

    // One warmup exchange mints the session; the rest reuse its cookie, so
    // the timed requests take the production path for an existing session.
    let mut request = request_bytes(None);
    let mut cookie: Option<String> = None;
    for _ in 0..warmup.max(1) {
        match client.exchange(&request) {
            Ok(reply) => {
                if reply.status != 200 {
                    report.errors += 1;
                    report.first_error = Some(format_response("warmup", &reply));
                }
                if let Some(value) = reply.cookie {
                    if cookie.is_none() {
                        cookie = Some(value);
                        request = request_bytes(cookie.as_deref());
                    }
                }
            }
            Err(error) => {
                report.errors += 1;
                report.first_error = Some(format!("warmup: {error}"));
                break;
            }
        }
    }

    if cookie.is_none() && report.errors == 0 {
        report.errors += 1;
        report.first_error = Some("warmup: the server did not mint a session cookie".to_string());
    }

    barrier.wait();
    barrier.wait();

    if report.errors > 0 {
        return report;
    }

    let scheduled_start = start.get().copied();
    for _ in 0..requests {
        if let (Some(rate), Some(scheduled_start)) = (rate, scheduled_start) {
            let position = next.fetch_add(1, Ordering::Relaxed);
            // The first request is due one interval after the start, so the
            // whole run spans the intended number of intervals instead of
            // bursting at time zero.
            let due = scheduled_start + Duration::from_secs_f64((position + 1) as f64 / rate);
            wait_until(due);
        }
        let started = Instant::now();
        match client.exchange(&request) {
            Ok(reply) => {
                report.latencies.push(started.elapsed().as_nanos() as u64);
                if reply.status != 200 || reply.body != BODY {
                    report.errors += 1;
                    if report.first_error.is_none() {
                        report.first_error = Some(format_response("request", &reply));
                    }
                }
                if reply.cookie.is_some() {
                    report.errors += 1;
                    if report.first_error.is_none() {
                        report.first_error = Some(
                            "request: the server minted a new session instead of reusing one"
                                .to_string(),
                        );
                    }
                }
            }
            Err(error) => {
                report.errors += 1;
                if report.first_error.is_none() {
                    report.first_error = Some(format!("request: {error}"));
                }
                break;
            }
        }
    }

    report
}

/// Wait until `due`, sleeping for the bulk of a long wait and spinning for
/// the final scheduling window.
///
/// The fixed-rate workload needs sub-millisecond spacing (50 us between
/// requests at 20,000/s, 400 us per connection with eight connections). A
/// plain `thread::sleep` overshoots that window by about 0.5 ms on Windows,
/// so workers woke late and sent their overdue requests in a burst. The
/// burst inflated client-measured p50 with queueing that was not part of a
/// steady fixed-rate load. Unix timers are finer, so their spin window stays
/// small and the client does not burn a core per connection.
fn wait_until(due: Instant) {
    #[cfg(windows)]
    const SPIN_WINDOW: Duration = Duration::from_millis(1);
    #[cfg(not(windows))]
    const SPIN_WINDOW: Duration = Duration::from_micros(100);

    if let Some(wait) = due.checked_duration_since(Instant::now()) {
        if wait > SPIN_WINDOW {
            std::thread::sleep(wait - SPIN_WINDOW);
        }
    }
    while Instant::now() < due {
        std::hint::spin_loop();
    }
}

fn format_response(stage: &str, reply: &Reply<'_>) -> String {
    format!(
        "{stage}: status {} with a {} byte body",
        reply.status,
        reply.body.len()
    )
}

fn request_bytes(cookie: Option<&str>) -> Vec<u8> {
    let mut request =
        String::from("GET / HTTP/1.1\r\nHost: localhost\r\nConnection: keep-alive\r\n");
    if let Some(cookie) = cookie {
        request.push_str("Cookie: ");
        request.push_str(cookie);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");
    request.into_bytes()
}

/// A blocking HTTP/1.1 client on one keep-alive connection.
struct Client {
    stream: TcpStream,
    raw: Vec<u8>,
    buffer: [u8; 16 * 1024],
}

struct Reply<'a> {
    status: u16,
    body: &'a [u8],
    cookie: Option<String>,
}

impl Client {
    fn connect(address: SocketAddr) -> io::Result<Client> {
        let stream = TcpStream::connect(address)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        stream.set_write_timeout(Some(Duration::from_secs(30)))?;
        Ok(Client {
            stream,
            raw: Vec::with_capacity(16 * 1024),
            buffer: [0; 16 * 1024],
        })
    }

    fn exchange<'a>(&'a mut self, request: &[u8]) -> io::Result<Reply<'a>> {
        self.stream.write_all(request)?;
        self.raw.clear();

        let mut head: Option<Head> = None;
        let mut body_start = 0;
        loop {
            if head.is_none() {
                if let Some(position) = find(&self.raw, b"\r\n\r\n") {
                    body_start = position + 4;
                    head = Some(parse_head(&self.raw[..position])?);
                }
            }
            if let Some(parsed) = &head {
                if self.raw.len() >= body_start + parsed.length {
                    let body = &self.raw[body_start..body_start + parsed.length];
                    return Ok(Reply {
                        status: parsed.status,
                        body,
                        cookie: parsed.cookie.clone(),
                    });
                }
            }

            let read = self.stream.read(&mut self.buffer)?;
            if read == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the server closed the connection before the response was complete",
                ));
            }
            self.raw.extend_from_slice(&self.buffer[..read]);
        }
    }
}

struct Head {
    status: u16,
    length: usize,
    cookie: Option<String>,
}

fn parse_head(head: &[u8]) -> io::Result<Head> {
    let text = std::str::from_utf8(head)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let mut status = None;
    let mut length = None;
    let mut cookie = None;

    for line in text.split("\r\n") {
        if let Some(rest) = line.strip_prefix("HTTP/1.1 ") {
            status = rest
                .split_whitespace()
                .next()
                .and_then(|code| code.parse::<u16>().ok());
        } else if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().ok();
            } else if name.eq_ignore_ascii_case("set-cookie") {
                let value = value.trim();
                let value = value.split(';').next().unwrap_or(value).trim();
                cookie = Some(value.to_string());
            } else if name.eq_ignore_ascii_case("transfer-encoding") {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the benchmark route answered with a streamed body",
                ));
            }
        }
    }

    Ok(Head {
        status: status.ok_or_else(|| bad_head("a status line"))?,
        length: length.ok_or_else(|| bad_head("a content-length"))?,
        cookie,
    })
}

fn bad_head(missing: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the benchmark response has no {missing}"),
    )
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

// ----- server child --------------------------------------------------------

fn server_main(ready: PathBuf, threads: usize, logging: bool, verbose: bool, accept: Accept) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads)
        .enable_all()
        .thread_name("iron-load-server")
        .build()
        .expect("server runtime");

    runtime.block_on(async move {
        let mut config = Config::new("load-bench")
            .with_environment(Environment::Production)
            .without_csrf();
        config.log_requests = logging;
        config.log_verbose_requests = verbose;
        let server_config = config.clone();
        let mut app = Application::with_config(config).expect("benchmark application");
        app.routes().root::<LoadController>("index");
        let router = app.build_router();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind the benchmark server");
        let address = listener.local_addr().expect("benchmark server address");
        std::fs::write(&ready, address.to_string()).unwrap_or_else(|error| {
            eprintln!("could not write {}: {error}", ready.display());
            std::process::exit(1);
        });

        match accept {
            Accept::Axum => {
                axum::serve(
                    listener,
                    router.into_make_service_with_connect_info::<SocketAddr>(),
                )
                .await
                .expect("serve the benchmark router with axum::serve");
            }
            Accept::Iron => {
                iron::server::serve_with_shutdown(
                    router,
                    listener,
                    &server_config,
                    std::future::pending(),
                )
                .await
                .expect("serve the benchmark router with the iron accept loop");
            }
        }
    });
}

// ----- server process statistics ------------------------------------------

#[cfg(windows)]
mod proc_stats {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::time::Duration;

    // The fields follow the Win32 layout; the kernel writes them through a
    // pointer, so several are never read by Rust directly.
    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    impl FileTime {
        fn nanos(&self) -> u64 {
            let ticks = (u64::from(self.high) << 32) | u64::from(self.low);
            ticks * 100
        }
    }

    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)]
    struct MemoryCounters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        quota_peak_paged_pool: usize,
        quota_paged_pool: usize,
        quota_peak_non_paged_pool: usize,
        quota_non_paged_pool: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetProcessTimes(
            process: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn K32GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut MemoryCounters,
            size: u32,
        ) -> i32;
    }

    pub fn cpu(child: &Child) -> Option<Duration> {
        let handle = child.as_raw_handle();
        let (mut creation, mut exit, mut kernel, mut user) = (
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
        );
        let ok =
            unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
        (ok != 0).then(|| Duration::from_nanos(kernel.nanos() + user.nanos()))
    }

    pub fn memory(child: &Child) -> Option<(u64, u64)> {
        let handle = child.as_raw_handle();
        let mut counters = MemoryCounters {
            cb: size_of::<MemoryCounters>() as u32,
            ..MemoryCounters::default()
        };
        let ok = unsafe { K32GetProcessMemoryInfo(handle, &mut counters, counters.cb) };
        (ok != 0).then_some((
            counters.working_set as u64,
            counters.peak_working_set as u64,
        ))
    }
}

#[cfg(target_os = "linux")]
mod proc_stats {
    use std::process::Child;
    use std::time::Duration;

    // `sysconf(_SC_CLK_TCK)`: the number of `/proc/<pid>/stat` clock ticks per
    // second. The value is 2 in glibc and musl on Linux.
    extern "C" {
        fn sysconf(name: i32) -> i64;
    }
    const SC_CLK_TCK: i32 = 2;

    pub fn cpu(child: &Child) -> Option<Duration> {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", child.id())).ok()?;
        let close = stat.rfind(')')?;
        let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        let utime: i64 = fields.get(11)?.parse().ok()?;
        let stime: i64 = fields.get(12)?.parse().ok()?;
        let hz = unsafe { sysconf(SC_CLK_TCK) };
        if hz <= 0 {
            return None;
        }
        Some(Duration::from_secs_f64((utime + stime) as f64 / hz as f64))
    }

    pub fn memory(child: &Child) -> Option<(u64, u64)> {
        let status = std::fs::read_to_string(format!("/proc/{}/status", child.id())).ok()?;
        let mut working = None;
        let mut peak = None;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                if let Some(kilobytes) = rest.split_whitespace().next() {
                    working = kilobytes.parse::<u64>().ok().map(|value| value * 1024);
                }
            } else if let Some(rest) = line.strip_prefix("VmHWM:") {
                if let Some(kilobytes) = rest.split_whitespace().next() {
                    peak = kilobytes.parse::<u64>().ok().map(|value| value * 1024);
                }
            }
        }
        Some((working?, peak?))
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod proc_stats {
    use std::process::Child;
    use std::time::Duration;

    pub fn cpu(_child: &Child) -> Option<Duration> {
        None
    }

    pub fn memory(_child: &Child) -> Option<(u64, u64)> {
        None
    }
}
