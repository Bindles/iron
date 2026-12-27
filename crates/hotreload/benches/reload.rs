//! Reload phase benchmark: build, stage, load, warm and the first request.
//!
//! ```text
//! cargo bench -p hotreload-cabi --bench reload [-- --smoke] [--no-build] [--edit] [--unchanged]
//! ```
//!
//! By default the worker is built once and then measured, so the run reports
//! the post-build phases. `--edit` appends a comment to the demo worker between
//! samples and restores the file afterwards, so the split includes cargo's work.
//! The file is restored even on panic or early exit. `--unchanged` runs the
//! E4 lane: each sample appends a comment (the artifact bytes stay identical),
//! rebuilds, reloads through `Reloader`, and asserts zero swaps with the
//! first-request latency before and after the save.
//!
//! Phases are reported separately because a total tells you nothing about what
//! to fix. `stage` and `load` include the warm hook, because the loader runs
//! warm before it publishes a generation.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hotreload::guest::{Buffer, STATUS_OK};
use hotreload::platform::LibraryHandle;
use hotreload::protocol;
use hotreload::staging::artifact_signature;
use hotreload::{CargoBuilder, Generation, Reloaded, Reloader, Request, Watcher};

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
    if options.unchanged {
        return run_unchanged(&options, &source, &mut restore, &builder);
    }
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
        // The before-warm lane loads a fresh copy of the same cdylib and
        // dispatches its first request without calling `hot_reload_warm`.
        // That is the pre-E5 lazy runtime and router construction path.
        let cold_first = cold_first_request(&dylib, sample)?;
        rows.push(Row {
            detect,
            build,
            load,
            first,
            cold_first,
            signature,
        });
    }

    println!();
    for (index, row) in rows.iter().enumerate() {
        println!(
            "sample {index}: detect {:.1} ms | cargo+build {:.1} ms | stage+load+warm {:.1} ms | first before warm {:.2} ms | after warm {:.2} ms | {} bytes",
            millis(row.detect),
            millis(row.build),
            millis(row.load),
            millis(row.cold_first),
            millis(row.first),
            row.signature.1
        );
    }
    if rows.len() > 1 {
        let mut loads: Vec<f64> = rows.iter().map(|row| millis(row.load)).collect();
        let mut colds: Vec<f64> = rows.iter().map(|row| millis(row.cold_first)).collect();
        let mut firsts: Vec<f64> = rows.iter().map(|row| millis(row.first)).collect();
        loads.sort_by(f64::total_cmp);
        colds.sort_by(f64::total_cmp);
        firsts.sort_by(f64::total_cmp);
        println!();
        println!(
            "p50: stage+load+warm {:.1} ms | first request before warm {:.2} ms | after warm {:.2} ms",
            loads[loads.len() / 2],
            colds[colds.len() / 2],
            firsts[firsts.len() / 2]
        );
    }
    if rows.iter().all(|row| row.first < Duration::from_millis(10)) {
        println!("ok: every first request after warm was under 10 ms");
    }
    Ok(())
}

type DispatchFn = unsafe extern "C" fn(*const u8, usize) -> Buffer;
type FreeFn = unsafe extern "C" fn(Buffer);
type ShutdownFn = unsafe extern "C" fn() -> usize;

/// First request after load with the lazy path (no `hot_reload_warm` call).
///
/// The copy is a separate directory entry so the dynamic loader creates a
/// fresh image and fresh statics. The worker is shut down and the copy is
/// removed before return.
fn cold_first_request(dylib: &Path, sample: usize) -> Result<Duration, Box<dyn std::error::Error>> {
    let suffix = dylib
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("dll");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let cold = std::env::temp_dir().join(format!(
        "hotreload-reload-cold-{}-{sample}-{nanos}.{suffix}",
        std::process::id()
    ));
    std::fs::copy(dylib, &cold)?;
    let outcome = (|| -> Result<Duration, Box<dyn std::error::Error>> {
        // SAFETY: the fixture is a trusted cdylib built by this benchmark.
        let library = unsafe { LibraryHandle::open(&cold)? };
        // SAFETY: the symbol types match the hotreload C ABI.
        let dispatch = unsafe { library.get::<DispatchFn>(b"hot_reload_dispatch\0")? };
        let free = unsafe { library.get::<FreeFn>(b"hot_reload_free\0")? };
        let shutdown = unsafe { library.get::<ShutdownFn>(b"hot_reload_shutdown\0") }.ok();
        let request = protocol::encode_request(&Request::new("GET", "/")).map_err(|error| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string())
        })?;
        let started = Instant::now();
        // SAFETY: the request bytes stay live across the call, and the returned
        // buffer is freed once with the worker's own free function.
        let buffer = unsafe { (*dispatch)(request.as_ptr(), request.len()) };
        let elapsed = started.elapsed();
        let status = buffer.status();
        // SAFETY: `buffer` came from this worker's dispatch and is passed once.
        unsafe { (*free)(buffer) };
        if let Some(shutdown) = shutdown {
            // SAFETY: optional zero-argument hook exported by the worker.
            let released = unsafe { (*shutdown)() };
            let _ = released;
        }
        if status != STATUS_OK {
            return Err(format!("cold worker returned status {status}").into());
        }
        Ok(elapsed)
    })();
    let _ = std::fs::remove_file(&cold);
    outcome
}

/// E4 lane: comment-only edits build the same artifact bytes, so the loader
/// skips the load and keeps the generation. `full load` is the reference path
/// that a changed artifact still takes.
fn run_unchanged(
    options: &Options,
    source: &Path,
    restore: &mut Restore,
    builder: &CargoBuilder,
) -> Result<(), Box<dyn std::error::Error>> {
    restore.keep_original();
    let samples = options.samples;
    let dylib = builder.build()?;
    let baseline = artifact_signature(&dylib)?;
    let reloader = Reloader::open(&dylib)?;
    let initial = reloader.journal();
    let current = reloader.current();
    let mut rows = Vec::with_capacity(options.samples);
    for sample in 0..options.samples {
        let started = Instant::now();
        let before = reloader.handle(Request::new("GET", "/"))?;
        let first_before = started.elapsed();
        if before.status != 200 {
            return Err(format!("worker returned HTTP {} before the edit", before.status).into());
        }

        // A comment-only edit: cargo rebuilds the worker, but the cdylib bytes
        // must stay identical to the loaded generation.
        let original = restore.original.clone();
        std::fs::write(
            source,
            format!("{original}\n// e4 comment-only edit {sample}\n"),
        )?;
        let build_started = Instant::now();
        let rebuilt = builder.build()?;
        let build = build_started.elapsed();
        restore.keep_original();
        let signature = artifact_signature(&rebuilt)?;
        if signature != baseline {
            return Err(format!(
                "comment-only edit changed the artifact bytes: {baseline:?} -> {signature:?}"
            )
            .into());
        }

        let skip_started = Instant::now();
        let outcome = reloader.reload_from_outcome(&rebuilt)?;
        let skip = skip_started.elapsed();
        if !matches!(outcome, Reloaded::Unchanged) {
            return Err("the reloader did not skip an unchanged artifact".into());
        }
        let journal = reloader.journal();
        if journal.generation != initial.generation || journal.reloads != initial.reloads {
            return Err(format!(
                "unchanged save swapped: generation {} -> {}, reloads {} -> {}",
                initial.generation, journal.generation, initial.reloads, journal.reloads
            )
            .into());
        }
        if !Arc::ptr_eq(&current, &reloader.current()) {
            return Err("unchanged save replaced the current generation".into());
        }

        let started = Instant::now();
        let after = reloader.handle(Request::new("GET", "/"))?;
        let first_after = started.elapsed();
        if after.status != 200 {
            return Err(format!("worker returned HTTP {} after the edit", after.status).into());
        }

        // Reference lane: what a changed artifact still pays (stage, load,
        // warm). It loads the same bytes into a fresh generation and drops it.
        let full_started = Instant::now();
        let full = Generation::load_staged(&rebuilt)?;
        let full_load = full_started.elapsed();
        let full_response = full.handle(Request::new("GET", "/"))?;
        if full_response.status != 200 {
            return Err(format!("full load returned HTTP {}", full_response.status).into());
        }
        drop(full);

        rows.push(UnchangedRow {
            build,
            skip,
            full_load,
            first_before,
            first_after,
            bytes: signature.1,
        });
    }

    println!();
    for (index, row) in rows.iter().enumerate() {
        println!(
            "sample {index}: comment-only cargo+build {:.1} ms | unchanged skip {:.2} ms | full load (if not skipped) {:.2} ms | first request before {:.3} ms | after {:.3} ms | {} bytes | swaps 0",
            millis(row.build),
            millis(row.skip),
            millis(row.full_load),
            millis(row.first_before),
            millis(row.first_after),
            row.bytes
        );
    }
    let builds = p50(&rows, |row| millis(row.build));
    let skips = p50(&rows, |row| millis(row.skip));
    let fulls = p50(&rows, |row| millis(row.full_load));
    let befores = p50(&rows, |row| millis(row.first_before));
    let afters = p50(&rows, |row| millis(row.first_after));
    println!();
    println!(
        "p50: comment-only cargo+build {builds:.1} ms | unchanged skip {skips:.2} ms | full load (if not skipped) {fulls:.2} ms | first request before {befores:.3} ms | after {afters:.3} ms"
    );
    // Changed artifact lane: one real swap through the same Reloader, to show
    // the changed path still loads in line with the full-load reference.
    let original = restore.original.clone();
    std::fs::write(
        source,
        format!(
            "{original}\n#[no_mangle]\npub extern \"C\" fn e4_changed_marker() -> u32 {{ 1 }}\n"
        ),
    )?;
    let changed_build_started = Instant::now();
    let changed = builder.build()?;
    let changed_build = changed_build_started.elapsed();
    restore.keep_original();
    let changed_signature = artifact_signature(&changed)?;
    if changed_signature == baseline {
        return Err("the changed edit produced identical artifact bytes".into());
    }
    let swap_started = Instant::now();
    let outcome = reloader.reload_from_outcome(&changed)?;
    let swap_load = swap_started.elapsed();
    if !matches!(outcome, Reloaded::Swapped(_)) {
        return Err("the reloader did not load a changed artifact".into());
    }
    let final_journal = reloader.journal();
    if final_journal.generation != initial.generation + 1
        || final_journal.reloads != initial.reloads + 1
    {
        return Err(format!(
            "changed edit did not swap once: generation {} -> {}, reloads {} -> {}",
            initial.generation, final_journal.generation, initial.reloads, final_journal.reloads
        )
        .into());
    }
    let changed_response = reloader.handle(Request::new("GET", "/"))?;
    if changed_response.status != 200 {
        return Err(format!("changed worker returned HTTP {}", changed_response.status).into());
    }
    println!(
        "changed edit: cargo+build {:.1} ms | reload (stage+load+warm) {:.2} ms | full load (if not skipped) p50 {:.2} ms | generation {} -> {} | reloads {} -> {} | {} bytes",
        millis(changed_build),
        millis(swap_load),
        fulls,
        initial.generation,
        final_journal.generation,
        initial.reloads,
        final_journal.reloads,
        changed_signature.1
    );
    println!();
    println!(
        "assert: swaps 0 over {samples} comment-only saves | generation {} -> {} | reloads {} -> {} | skip is {:.1}x cheaper than a full load | changed reload is {:.1}x the full load p50",
        initial.generation,
        initial.generation + 1,
        initial.reloads,
        initial.reloads + 1,
        fulls / skips,
        millis(swap_load) / fulls
    );
    Ok(())
}

struct UnchangedRow {
    build: Duration,
    skip: Duration,
    full_load: Duration,
    first_before: Duration,
    first_after: Duration,
    bytes: u64,
}

fn p50(rows: &[UnchangedRow], value: impl Fn(&UnchangedRow) -> f64) -> f64 {
    let mut values: Vec<f64> = rows.iter().map(value).collect();
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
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
    cold_first: Duration,
    signature: (u64, u64),
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

struct Options {
    samples: usize,
    build: bool,
    edit: bool,
    unchanged: bool,
}

impl Options {
    fn parse() -> Result<Options, Box<dyn std::error::Error>> {
        let mut options = Options {
            samples: 3,
            build: true,
            edit: false,
            unchanged: false,
        };
        let mut arguments = std::env::args().skip(1);
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--bench" => {}
                "--smoke" => options.samples = 1,
                "--no-build" => options.build = false,
                "--edit" => options.edit = true,
                "--unchanged" => options.unchanged = true,
                "--samples" => {
                    let value = arguments.next().ok_or("--samples needs a count")?;
                    options.samples = value
                        .parse()
                        .map_err(|_| format!("--samples needs a count, got {value}"))?;
                }
                "-h" | "--help" => {
                    println!(
                        "Usage: reload [--smoke] [--no-build] [--edit] [--unchanged] [--samples N]"
                    );
                    std::process::exit(0);
                }
                other => return Err(format!("unknown argument {other}").into()),
            }
        }
        if options.samples == 0 {
            return Err("--samples must be at least 1".into());
        }
        if options.unchanged && !options.build {
            return Err("--unchanged needs a build; drop --no-build".into());
        }
        if options.unchanged && options.edit {
            return Err("--unchanged and --edit do the same edit; pass one".into());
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
