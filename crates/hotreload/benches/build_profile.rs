//! E8 fast development profile benchmark: default vs fast on the example
//! worker, with the cargo+build phase, the link phase inside it and the
//! artifact bytes.
//!
//! ```text
//! cargo bench -p hotreload-cabi --bench build_profile [-- --smoke] [--samples N]
//! ```
//!
//! Both variants are warmed once, then the worker source gets a fresh comment
//! before each measured build so cargo recompiles the worker crate and links
//! the cdylib. The source is restored afterwards, including on panic.
//!
//! The link phase is measured by pointing Cargo's target linker config
//! (`CARGO_TARGET_<TRIPLE>_LINKER`) at a copy of this benchmark executable.
//! In linker mode it times the real linker (`gcc` on Windows GNU, `cc` on
//! Unix) and writes that duration to a log. For the fast variant on Windows
//! GNU the shim runs `gcc -fuse-ld=lld` with the toolchain's `rust-lld` beside
//! it, so both variants share one Cargo linker fingerprint and cached build
//! scripts stay valid. On MSVC hosts the default linker cannot be wrapped this
//! way, so the link column is reported as `n/a` and the build and byte columns
//! still run.

use std::env;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use hotreload::CargoBuilder;

const PACKAGE: &str = "hotreload-demo-guest";
const LINKER_MODE_ENV: &str = "HOTRELOAD_E8_LINKER_MODE";
const LINK_LOG_ENV: &str = "HOTRELOAD_E8_LINK_LOG";
const REAL_LINKER_ENV: &str = "HOTRELOAD_E8_REAL_LINKER";
const FAST_ENV: &str = "HOTRELOAD_E8_FAST";

fn main() {
    if env::var_os(LINKER_MODE_ENV).is_some() {
        std::process::exit(linker_child());
    }
    if let Err(error) = run() {
        eprintln!("build profile benchmark failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let samples = Options::parse()?.samples;
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hot-reload/guest/Cargo.toml");
    let source_path = manifest
        .parent()
        .expect("guest directory")
        .join("src/lib.rs");
    let source = Source::new(&source_path)?;
    let shim = LinkerShim::new()?;

    println!("E8 fast dev profile benchmark");
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("worker: examples/hot-reload/guest ({PACKAGE})");
    println!("samples: {samples}");
    match &shim {
        Some(shim) => {
            println!("linker shim: {}", shim.real.display());
            if let Some(fast_lld) = &shim.fast_lld {
                println!("fast linker: {}", fast_lld.display());
            }
        }
        None => println!("linker shim: none (link phase is reported as n/a)"),
    }
    println!();

    let default = CargoBuilder::new(&manifest, PACKAGE).fast_dev(false);
    let fast = CargoBuilder::new(&manifest, PACKAGE).fast_dev(true);

    if let Some(shim) = &shim {
        shim.select(false);
    }
    let default_artifact = default.build()?;
    let default_bytes = fs::metadata(&default_artifact)?.len();
    if let Some(shim) = &shim {
        let _ = shim.take_link_ms();
        shim.select(true);
    }
    let fast_artifact = fast.build()?;
    let fast_bytes = fs::metadata(&fast_artifact)?.len();
    if let Some(shim) = &shim {
        let _ = shim.take_link_ms();
    }

    let mut rows: Vec<Row> = Vec::with_capacity(samples * 2);
    for sample in 0..samples {
        let order: [(&str, &CargoBuilder); 2] = if sample % 2 == 0 {
            [("default", &default), ("fast", &fast)]
        } else {
            [("fast", &fast), ("default", &default)]
        };
        for (variant, builder) in order {
            source.write_variant(variant, sample)?;
            if let Some(shim) = &shim {
                shim.select(variant == "fast");
                let _ = shim.take_link_ms();
            }
            let started = Instant::now();
            let artifact = builder.build()?;
            let build = started.elapsed();
            let bytes = fs::metadata(&artifact)?.len();
            let link = shim
                .as_ref()
                .and_then(LinkerShim::take_link_ms)
                .map(|millis| Duration::from_secs_f64(millis / 1000.0));
            rows.push(Row {
                variant,
                build,
                link,
                bytes,
            });
        }
    }

    println!();
    for (index, row) in rows.iter().enumerate() {
        let link = row
            .link
            .map(|link| format!("{:.1} ms", millis(link)))
            .unwrap_or_else(|| "n/a".to_string());
        let compile = row
            .link
            .map(|link| format!("{:.1} ms", millis(row.build.saturating_sub(link))))
            .unwrap_or_else(|| "n/a".to_string());
        println!(
            "sample {index} {}: build {:.1} ms | link {link} | compile {compile} | {} bytes",
            row.variant,
            millis(row.build),
            row.bytes
        );
    }

    let default_build = p50(&rows, "default", |row| millis(row.build));
    let fast_build = p50(&rows, "fast", |row| millis(row.build));
    let default_link = p50_opt(&rows, "default", |row| row.link.map(millis));
    let fast_link = p50_opt(&rows, "fast", |row| row.link.map(millis));
    let default_compile = default_link.map(|link| default_build - link);
    let fast_compile = fast_link.map(|link| fast_build - link);

    println!();
    println!("p50 over {samples} incremental rebuilds:");
    println!("variant  artifact bytes  build p50 ms  link p50 ms  compile p50 ms");
    print_row(
        "default",
        default_bytes,
        default_build,
        default_link,
        default_compile,
    );
    print_row("fast", fast_bytes, fast_build, fast_link, fast_compile);
    println!();
    println!(
        "artifact: {} bytes default -> {} bytes fast ({:.1}% change)",
        default_bytes,
        fast_bytes,
        (fast_bytes as f64 / default_bytes as f64 - 1.0) * 100.0
    );
    println!(
        "build: fast is {:.2}x default; link: {}",
        default_build / fast_build,
        match (default_link, fast_link) {
            (Some(default_link), Some(fast_link)) => {
                format!("fast is {:.2}x default", default_link / fast_link)
            }
            _ => "not measured".to_string(),
        }
    );
    Ok(())
}

struct Row {
    variant: &'static str,
    build: Duration,
    link: Option<Duration>,
    bytes: u64,
}

fn p50(rows: &[Row], variant: &str, value: impl Fn(&Row) -> f64) -> f64 {
    p50_opt(rows, variant, |row| Some(value(row))).expect("samples exist")
}

fn p50_opt(rows: &[Row], variant: &str, value: impl Fn(&Row) -> Option<f64>) -> Option<f64> {
    let mut values: Vec<f64> = rows
        .iter()
        .filter(|row| row.variant == variant)
        .filter_map(&value)
        .collect();
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    Some(values[values.len() / 2])
}

fn print_row(variant: &str, bytes: u64, build: f64, link: Option<f64>, compile: Option<f64>) {
    let link = link
        .map(|value| format!("{value:.1}"))
        .unwrap_or_else(|| "n/a".to_string());
    let compile = compile
        .map(|value| format!("{value:.1}"))
        .unwrap_or_else(|| "n/a".to_string());
    println!("{variant:<7}  {bytes:>14}  {build:>12.1}  {link:>11}  {compile:>13}");
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// The source file restored when the benchmark ends.
struct Source {
    path: PathBuf,
    original: String,
}

impl Source {
    fn new(path: &Path) -> io::Result<Source> {
        Ok(Source {
            path: path.to_path_buf(),
            original: fs::read_to_string(path)?,
        })
    }

    fn write_variant(&self, variant: &str, sample: usize) -> io::Result<()> {
        fs::write(
            &self.path,
            format!(
                "{}\n// e8 build profile {variant} {sample}\n",
                self.original
            ),
        )
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = fs::write(&self.path, &self.original);
    }
}

/// Times the real linker when this executable is invoked as the linker.
fn linker_child() -> i32 {
    let real = env::var_os(REAL_LINKER_ENV).expect("real linker path");
    let log = env::var_os(LINK_LOG_ENV).expect("link log path");
    let fast = env::var(FAST_ENV).is_ok_and(|value| value == "1");
    let mut command = Command::new(&real);
    if fast {
        if let Some(dir) = Path::new(&log).parent() {
            if dir
                .join(format!("ld.lld{}", std::env::consts::EXE_SUFFIX))
                .is_file()
            {
                command.arg("-fuse-ld=lld");
                if let Some(path) = env::var_os("PATH") {
                    let mut paths = vec![dir.to_path_buf()];
                    paths.extend(env::split_paths(&path));
                    if let Ok(joined) = env::join_paths(paths) {
                        command.env("PATH", joined);
                    }
                }
            }
        }
    }
    let started = Instant::now();
    let status = command.args(env::args_os().skip(1)).status();
    let elapsed = started.elapsed();
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log) {
        let _ = writeln!(file, "{:.3}", millis(elapsed));
    }
    match status {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!(
                "e8 linker shim could not run {}: {error}",
                Path::new(&real).display()
            );
            1
        }
    }
}

/// A temporary Cargo target-linker override that runs this executable in
/// linker mode.
struct LinkerShim {
    dir: PathBuf,
    log: PathBuf,
    real: PathBuf,
    fast_lld: Option<PathBuf>,
    linker_env: String,
    old_linker: Option<OsString>,
}

impl LinkerShim {
    fn new() -> Result<Option<LinkerShim>, Box<dyn std::error::Error>> {
        let Some(real) = default_linker() else {
            return Ok(None);
        };
        let Some(triple) = host_triple() else {
            return Ok(None);
        };
        // A fixed path keeps Cargo's target-linker fingerprint stable across
        // runs, so dependencies compiled with the shim stay cached.
        let dir = env::temp_dir().join("hotreload-e8-linker");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        let shim = dir.join(if cfg!(windows) {
            "linker-shim.exe"
        } else {
            "linker-shim"
        });
        copy_shim(&env::current_exe()?, &shim)?;
        // On Windows GNU the fast linker is the toolchain's rust-lld, named
        // ld.lld so gcc's `-fuse-ld=lld` finds it beside the shim. Both
        // variants keep one Cargo target-linker value, so cached build scripts
        // and dependencies stay valid when the benchmark switches variants.
        let fast_lld = fast_linker(&triple);
        if let Some(lld) = &fast_lld {
            let beside = dir.join(format!("ld.lld{}", std::env::consts::EXE_SUFFIX));
            fs::copy(lld, beside)?;
        }
        let log = dir.join("link-times.log");
        fs::write(&log, "")?;
        let linker_env = format!(
            "CARGO_TARGET_{}_LINKER",
            triple.to_uppercase().replace(['-', '.'], "_")
        );
        let old_linker = env::var_os(&linker_env);
        env::set_var(&linker_env, &shim);
        env::set_var(LINKER_MODE_ENV, "1");
        env::set_var(LINK_LOG_ENV, &log);
        env::set_var(REAL_LINKER_ENV, &real);
        env::set_var(FAST_ENV, "0");
        Ok(Some(LinkerShim {
            dir,
            log,
            real,
            fast_lld,
            linker_env,
            old_linker,
        }))
    }

    /// Choose the default linker or the fast linker for the next build. The
    /// Cargo linker path stays fixed, so this does not invalidate caches.
    fn select(&self, fast: bool) {
        env::set_var(
            FAST_ENV,
            if fast && self.fast_lld.is_some() {
                "1"
            } else {
                "0"
            },
        );
    }

    /// Sum the linker durations logged since the previous call and clear the log.
    fn take_link_ms(&self) -> Option<f64> {
        let text = fs::read_to_string(&self.log).ok()?;
        let mut total = 0.0;
        let mut calls = 0;
        for line in text.lines() {
            if let Ok(value) = line.trim().parse::<f64>() {
                total += value;
                calls += 1;
            }
        }
        let _ = fs::write(&self.log, "");
        (calls > 0).then_some(total)
    }
}

impl Drop for LinkerShim {
    fn drop(&mut self) {
        match &self.old_linker {
            Some(linker) => env::set_var(&self.linker_env, linker),
            None => env::remove_var(&self.linker_env),
        }
        env::remove_var(LINKER_MODE_ENV);
        env::remove_var(LINK_LOG_ENV);
        env::remove_var(REAL_LINKER_ENV);
        env::remove_var(FAST_ENV);
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn copy_shim(from: &Path, to: &Path) -> io::Result<()> {
    fs::copy(from, to)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(to, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// The fast linker the builder probes on Windows GNU: rust-lld beside std.
fn fast_linker(triple: &str) -> Option<PathBuf> {
    if !cfg!(all(windows, not(target_env = "msvc"))) {
        return None;
    }
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .arg("--print")
        .arg("sysroot")
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let sysroot = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let candidate = Path::new(&sysroot)
        .join("lib")
        .join("rustlib")
        .join(triple)
        .join("bin")
        .join(format!("rust-lld{}", std::env::consts::EXE_SUFFIX));
    candidate.is_file().then_some(candidate)
}

fn host_triple() -> Option<String> {
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc).arg("-vV").output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .find_map(|line| line.strip_prefix("host: ").map(str::to_string))
}

/// The linker rustc uses by default when no fast linker is selected.
fn default_linker() -> Option<PathBuf> {
    let name = if cfg!(windows) && !cfg!(target_env = "msvc") {
        "gcc"
    } else if cfg!(unix) {
        "cc"
    } else {
        return None;
    };
    find_in_path(name)
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    let extensions: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    for directory in env::split_paths(&path) {
        for extension in extensions {
            let candidate = directory.join(format!("{name}{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

struct Options {
    samples: usize,
}

impl Options {
    fn parse() -> Result<Options, Box<dyn std::error::Error>> {
        let mut options = Options { samples: 5 };
        let mut args = env::args().skip(1);
        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--bench" => {}
                "--smoke" => options.samples = 1,
                "--samples" => {
                    let value = args.next().ok_or("--samples needs a value")?;
                    options.samples = value.parse()?;
                }
                "-h" | "--help" => {
                    println!("Usage: build_profile [--smoke] [--samples N]");
                    std::process::exit(0);
                }
                other => return Err(format!("unknown argument: {other}").into()),
            }
        }
        if options.samples == 0 {
            return Err("--samples must be at least 1".into());
        }
        Ok(options)
    }
}
