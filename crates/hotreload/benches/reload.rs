//! Reload phase benchmark: build, stage, load, warm and the first request.
//!
//! ```text
//! cargo bench -p hotreload-cabi --bench reload [-- --smoke] [--no-build] [--edit]
//! ```
//!
//! By default the worker is built once and then measured, so the run reports
//! the post-build phases. `--edit` appends a comment to the demo worker between
//! samples and restores the file afterwards, so the split includes cargo's work.
//! The file is restored even on panic or early exit.
//!
//! Phases are reported separately because a total tells you nothing about what
//! to fix. `stage` and `load` include the warm hook, because the loader runs
//! warm before it publishes a generation.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hotreload::staging::artifact_signature;
use hotreload::{CargoBuilder, Generation, Request, Watcher};

const PACKAGE: &str = "hotreload-demo-guest";

fn main() {
    if let Err(error) = run() {
        eprintln!("reload benchmark failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let options = Options::parse()?;
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hot-reload/guest/Cargo.toml");
    let source = manifest
        .parent()
        .expect("guest directory")
        .join("src/lib.rs");
    let mut restore = Restore::new(&source)?;

    println!("reload benchmark");
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("worker: examples/hot-reload/guest ({PACKAGE})");
    println!("samples: {}", options.samples);
    println!();

    let builder = CargoBuilder::new(&manifest, PACKAGE);
    let mut rows = Vec::with_capacity(options.samples);
    for sample in 0..options.samples {
        let mut detect = Duration::ZERO;
        if options.edit {
            // Append a comment so the source really changes, then wait for the
            // watcher to settle the way the CLI does.
            let original = std::fs::read_to_string(&source)?;
            std::fs::write(&source, format!("{original}\n// reload bench {sample}\n"))?;
            let mut watcher = Watcher::new([&source]);
            let started = Instant::now();
            watcher.wait_settled(Duration::from_millis(16), Duration::from_millis(50));
            detect = started.elapsed();
        }

        let build_started = Instant::now();
        let dylib = if options.build {
            builder.build()?
        } else {
            prebuilt(&manifest)?
        };
        let build = build_started.elapsed();
        let signature = artifact_signature(&dylib)?;

        let load_started = Instant::now();
        let generation = Generation::load_staged(&dylib)?;
        let load = load_started.elapsed();

        let first_started = Instant::now();
        let response = generation.handle(Request::new("GET", "/"))?;
        let first = first_started.elapsed();
        if response.status != 200 {
            return Err(format!("the worker returned HTTP {}", response.status).into());
        }
        drop(generation);
        restore.keep_original();
        rows.push(Row {
            detect,
            build,
            load,
            first,
            signature,
        });
    }

    println!();
    for (index, row) in rows.iter().enumerate() {
        println!(
            "sample {index}: detect {:.1} ms | cargo+build {:.1} ms | stage+load+warm {:.1} ms | first {:.2} ms | {} bytes",
            millis(row.detect),
            millis(row.build),
            millis(row.load),
            millis(row.first),
            row.signature.1
        );
    }
    if rows.len() > 1 {
        let mut loads: Vec<f64> = rows.iter().map(|row| millis(row.load)).collect();
        let mut firsts: Vec<f64> = rows.iter().map(|row| millis(row.first)).collect();
        loads.sort_by(f64::total_cmp);
        firsts.sort_by(f64::total_cmp);
        println!();
        println!(
            "p50: stage+load+warm {:.1} ms | first request {:.2} ms",
            loads[loads.len() / 2],
            firsts[firsts.len() / 2]
        );
    }
    if rows.iter().all(|row| row.first < Duration::from_millis(10)) {
        println!("ok: every first request after a load was under 10 ms");
    }
    Ok(())
}

fn prebuilt(manifest: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            manifest
                .ancestors()
                .nth(3)
                .expect("workspace root")
                .join("target")
        });
    let name = if cfg!(windows) {
        "hotreload_demo_guest.dll"
    } else if cfg!(target_os = "macos") {
        "libhotreload_demo_guest.dylib"
    } else {
        "libhotreload_demo_guest.so"
    };
    let path = target.join("debug").join(name);
    if !path.is_file() {
        return Err(format!(
            "{} does not exist; run once without --no-build",
            path.display()
        )
        .into());
    }
    Ok(path)
}

struct Row {
    detect: Duration,
    build: Duration,
    load: Duration,
    first: Duration,
    signature: (u64, u64),
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

struct Options {
    samples: usize,
    build: bool,
    edit: bool,
}

impl Options {
    fn parse() -> Result<Options, Box<dyn std::error::Error>> {
        let mut options = Options {
            samples: 3,
            build: true,
            edit: false,
        };
        let mut arguments = std::env::args().skip(1);
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--bench" => {}
                "--smoke" => options.samples = 1,
                "--no-build" => options.build = false,
                "--edit" => options.edit = true,
                "--samples" => {
                    let value = arguments.next().ok_or("--samples needs a count")?;
                    options.samples = value
                        .parse()
                        .map_err(|_| format!("--samples needs a count, got {value}"))?;
                }
                "-h" | "--help" => {
                    println!("Usage: reload [--smoke] [--no-build] [--edit] [--samples N]");
                    std::process::exit(0);
                }
                other => return Err(format!("unknown argument {other}").into()),
            }
        }
        if options.samples == 0 {
            return Err("--samples must be at least 1".into());
        }
        Ok(options)
    }
}

/// Put the worker source back, even if the benchmark fails.
struct Restore {
    path: PathBuf,
    original: String,
}

impl Restore {
    fn new(path: &Path) -> std::io::Result<Restore> {
        let original = std::fs::read_to_string(path)?;
        Ok(Restore {
            path: path.to_path_buf(),
            original,
        })
    }

    fn keep_original(&mut self) {
        if let Err(error) = std::fs::write(&self.path, &self.original) {
            eprintln!("could not restore {}: {error}", self.path.display());
        }
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.path, &self.original);
    }
}
