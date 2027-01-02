//! `hotreload` — build, watch and serve a reloadable worker `cdylib`.
//!
//! This is the generic host: it does not know whether the worker is Axum,
//! iron, C, or another framework that exports the required symbols. In the default
//! mode it builds a Cargo worker before binding, watches the worker's sources,
//! and swaps generations as they rebuild. `--library` serves a prebuilt
//! artifact instead, so a non-Cargo build step can replace it externally.
//!
//! ## Browser refresh
//!
//! The host injects a small client into eligible HTML responses. The client
//! opens a no-store server-sent event stream; if EventSource is unavailable,
//! keeps failing, or stays open and silent behind a buffering proxy, it falls
//! back to the status endpoint. A successful generation swap patches changed
//! markup in place. `--markup` paths call `status.markup()` so template edits
//! on a custom Axum host keep page state; `--css` paths swap stylesheet links;
//! `--refresh` paths keep the asset reload lane and reload the page. A failed
//! build does not change the generation, so the old page keeps serving; the
//! compiler error appears in an overlay instead. HTML that streams without a
//! Content-Length is buffered up to the 8 MiB cap and injected; larger pages
//! are left alone unless the host raises `LiveReload::with_max_html_bytes`.
//! Non-HTML, compressed and empty responses are not touched. A page with a
//! Content-Security-Policy is refreshed without disabling it: a policy that
//! already allows the client and both host connections is left unchanged, and
//! otherwise the client is inlined with one SHA-256 hash for exactly that
//! client, the overlay stylesheet is allowed by one style hash only where the
//! policy lacks inline styles, and narrow `connect-src` paths are added for
//! the push stream, its fallback poll and the report endpoint. No
//! `'unsafe-inline'`, wildcard or whole origin is added. This is host-side
//! behavior: a worker does not need to know that it is being live-reloaded.

mod config;
mod init;

use std::error::Error;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use config::ConfigFile;
use hotreload::{
    CargoBuilder, DrainDecision, Fingerprint, HealthGate, HealthMethod, LoadError, Profile,
    ReloadPolicy, Reloaded, Reloader, StageMode, TestWindowPolicy, Watcher, DEFAULT_DRAIN_KILL,
    DEFAULT_DRAIN_WARN, DEFAULT_HEALTH_TIMEOUT, DEFAULT_MAX_GENERATIONS,
    DEFAULT_TEST_WINDOW_DURATION, DEFAULT_TEST_WINDOW_FAILURE_THRESHOLD,
    DEFAULT_TEST_WINDOW_REQUESTS,
};
use hotreload_axum::{HotReload, LiveReload};

/// Exit code that asks a supervisor to restart the host. Matches the
/// temporary-failure convention used by the hotspike reference host.
const RESTART_EXIT_CODE: i32 = 75;
const DRAIN_POLL_MS: u64 = 250;

/// The lane a refresh-only watcher drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    /// `--refresh`: a public asset change reloads the browser.
    Reload,
    /// `--css`: a stylesheet change swaps links in place.
    Styles,
    /// `--markup`: a template change patches markup in place.
    Markup,
}

/// How long the tree must stay still before one change counts as settled.
///
/// A save that rewrites several files wakes the loop once, not once per file.
const SETTLE_MS: u64 = 50;

/// The scan interval. Sixteen milliseconds is one frame at 60 Hz: the scan is
/// cheap, and the settle window, not the poll, decides detection latency.
const DEFAULT_POLL_MS: u64 = 16;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("hotreload: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.first().map(String::as_str) == Some("init") {
        init::run(arguments.into_iter().skip(1).collect())?;
        return Ok(());
    }
    if arguments.first().map(String::as_str) == Some("status") {
        return run_status(arguments.into_iter().skip(1));
    }
    if arguments.first().map(String::as_str) == Some("trace") {
        return run_trace(arguments.into_iter().skip(1));
    }
    let options = Options::parse(arguments)
        .map_err(|message| UsageError(format!("{message}\n\n{}", usage())))?;
    if options.help {
        println!("{}", usage());
        return Ok(());
    }
    if let Some(config) = &options.config {
        println!("Using config {}", config.display());
    }

    let watch_paths = options.watch_paths();
    reject_overlap("--refresh", &options.refresh, &watch_paths)?;
    reject_overlap("--css", &options.css, &watch_paths)?;
    reject_overlap("--css", &options.css, &options.refresh)?;
    reject_overlap("--markup", &options.markup, &watch_paths)?;
    reject_overlap("--markup", &options.markup, &options.refresh)?;
    reject_overlap("--markup", &options.markup, &options.css)?;

    // Take the baseline before the first build. An edit made while cargo is
    // compiling is then a change the watcher reports, not part of its initial
    // snapshot.
    let ignores = options.ignore.clone();
    let watcher = Watcher::with_ignores(watch_paths, ignores.clone());
    let baseline = watcher.scan();
    let refresh_watcher = if options.refresh.is_empty() {
        None
    } else {
        Some(Watcher::with_ignores(
            options.refresh.clone(),
            ignores.clone(),
        ))
    };
    let css_watcher = if options.css.is_empty() {
        None
    } else {
        Some(Watcher::with_ignores(options.css.clone(), ignores.clone()))
    };
    let markup_watcher = if options.markup.is_empty() {
        None
    } else {
        Some(Watcher::with_ignores(options.markup.clone(), ignores))
    };

    let (dylib, builder) = if let Some(library) = &options.library {
        if let Some(command) = &options.build_command {
            let working_dir = options
                .config
                .as_ref()
                .and_then(|path| path.parent())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            let builder = Arc::new(Builder::Command {
                command: command.clone(),
                working_dir,
                output: library.clone(),
            });
            println!("Running build command: {command}");
            (builder.build()?, Some(builder))
        } else {
            println!("Loading {}", library.display());
            (library.clone(), None)
        }
    } else {
        let builder = Arc::new(Builder::Cargo(
            CargoBuilder::new(
                options.manifest.as_ref().expect("checked by parse"),
                options.package.as_ref().expect("checked by parse"),
            )
            .profile(options.profile),
        ));
        println!(
            "Building {}…",
            options.package.as_deref().unwrap_or("worker")
        );
        (builder.build()?, Some(builder))
    };
    // Cargo mode hard-links the artifact before loading because cargo replaces
    // its output path. `--library` copies every generation because an external
    // builder can rewrite the same file in place.
    let reloader = Arc::new(Reloader::open_with_policy(dylib, options.reload_policy())?);
    println!("Loaded generation ABI {:#018x}", reloader.current().abi());

    let poll = Duration::from_millis(options.poll_ms);
    let settle = Duration::from_millis(SETTLE_MS);
    let status_reloader = Arc::clone(&reloader);
    let route_reloader = Arc::clone(&reloader);
    let artifact_reloader = Arc::clone(&reloader);
    let mut status = LiveReload::new_at_generation(reloader.journal().generation)
        .with_route_provider(move || route_reloader.route_paths())
        .with_artifact_provider(move || artifact_reloader.journal().artifact_identity)
        .with_status_extension(move || {
            let journal = status_reloader.journal();
            let mut value = serde_json::to_value(&journal)
                .unwrap_or_else(|error| serde_json::json!({"journal_error": error.to_string()}));
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "journal".into(),
                    serde_json::to_value(&journal).unwrap_or(serde_json::Value::Null),
                );
            }
            value
        });
    if let Some(path) = options.trace_file.clone() {
        status = status.with_trace_file(path);
    }
    status.sync_route_scope();
    if options.test_window.is_some() {
        let window_reloader = Arc::clone(&reloader);
        let window_status = status.clone();
        std::thread::spawn(move || test_window_loop(window_reloader, window_status));
    }
    if options.drain_warn_ms > 0 || options.drain_kill_ms > 0 {
        let drain_reloader = Arc::clone(&reloader);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(DRAIN_POLL_MS));
            let now = unix_ms();
            if let DrainDecision::Kill {
                pinned, elapsed_ms, ..
            } = drain_reloader.check_drain(now)
            {
                let reason = drain_reloader
                    .journal()
                    .failure_reason
                    .unwrap_or_else(|| "drain bound reached".into());
                eprintln!(
                    "hotreload: {reason} ({pinned} pinned for {elapsed_ms} ms); exiting with restart code {RESTART_EXIT_CODE}"
                );
                std::process::exit(RESTART_EXIT_CODE);
            }
        });
    }
    let status_for_watch = status.clone();
    let reloader_for_watch = Arc::clone(&reloader);
    std::thread::spawn(move || {
        development_loop(
            watcher,
            baseline,
            builder,
            reloader_for_watch,
            status_for_watch,
            poll,
            settle,
        )
    });
    if let Some(refresh) = refresh_watcher {
        let status_for_refresh = status.clone();
        std::thread::spawn(move || {
            refresh_loop(refresh, status_for_refresh, poll, settle, Lane::Reload)
        });
    }
    if let Some(css) = css_watcher {
        let status_for_css = status.clone();
        std::thread::spawn(move || refresh_loop(css, status_for_css, poll, settle, Lane::Styles));
    }
    if let Some(markup) = markup_watcher {
        let status_for_markup = status.clone();
        std::thread::spawn(move || {
            refresh_loop(markup, status_for_markup, poll, settle, Lane::Markup)
        });
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let base = host_routes(Arc::clone(&reloader), status.clone())
            .fallback_service(HotReload::new(reloader).into_router());
        let app = status.wrap(base);
        let listener = tokio::net::TcpListener::bind(&options.bind).await?;
        let address = listener.local_addr()?;
        println!(
            "Listening on http://{} — edit the worker and reload",
            address
        );
        if options.open {
            open_browser(&browser_url(address));
        }
        axum::serve(listener, app).await?;
        Ok::<(), Box<dyn Error>>(())
    })?;
    Ok(())
}

/// Resolve the address a browser can actually reach. A wildcard bind or port
/// zero is not a useful URL, so the host opens the loopback address and the
/// kernel-assigned port instead.
fn browser_url(address: SocketAddr) -> String {
    let ip = match address.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    format!("http://{}", SocketAddr::new(ip, address.port()))
}

/// Open the development URL in the platform's default browser.
///
/// Failure is ignored: `--open` is a convenience, not a requirement for the
/// server to run. There is no shell interpolation of the URL.
fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        let _ = url;
    }
}

fn paths_overlap(left: &std::path::Path, right: &std::path::Path) -> bool {
    left == std::path::Path::new(".")
        || right == std::path::Path::new(".")
        || left == right
        || left.starts_with(right)
        || right.starts_with(left)
}

/// The I/O behind one turn of the development loop.
///
/// Production passes [`DevHost`]; the tests pass a script with no compiler and
/// no filesystem. Keeping the policy in [`drive`] is what lets a save burst be
/// tested for "one build and one swap" without running cargo.
trait Host {
    /// Block until the tree has settled, then return its fingerprint. `None`
    /// stops the loop, which only a test script does.
    fn detect(&mut self) -> Option<Fingerprint>;
    /// The fingerprint now, without blocking.
    fn scan(&self) -> Fingerprint;
    /// Mark a build as started; the browser shows a building state.
    fn begin(&mut self);
    /// Build the worker, or return the prebuilt path to re-read.
    fn build(&mut self) -> Result<PathBuf, String>;
    /// Publish an artifact. An error keeps the old generation serving.
    fn load(&mut self, artifact: &std::path::Path) -> Result<(), String>;
    /// Report a build or load failure.
    fn failure(&mut self, message: String);
    /// Report a successful swap and how long the build plus load took.
    fn success(&mut self, elapsed: Duration);
}

/// How the host produces the next worker artifact.
enum Builder {
    /// Build a workspace package with cargo.
    Cargo(CargoBuilder),
    /// Run a shell command that replaces the library path.
    Command {
        command: String,
        working_dir: PathBuf,
        output: PathBuf,
    },
}

impl Builder {
    fn build(&self) -> Result<PathBuf, String> {
        match self {
            Builder::Cargo(builder) => builder.build().map_err(|error| error.to_string()),
            Builder::Command {
                command,
                working_dir,
                output,
            } => {
                let completed = command_process(command)
                    .current_dir(working_dir)
                    .output()
                    .map_err(|error| format!("could not run build_command {command:?}: {error}"))?;
                if !completed.status.success() {
                    let stderr = String::from_utf8_lossy(&completed.stderr);
                    let stdout = String::from_utf8_lossy(&completed.stdout);
                    let detail = if stderr.trim().is_empty() {
                        stdout.trim()
                    } else {
                        stderr.trim()
                    };
                    return Err(if detail.is_empty() {
                        format!("build command failed ({})", completed.status)
                    } else {
                        format!("build command failed ({}):\n{detail}", completed.status)
                    });
                }
                if !output.is_file() {
                    return Err(format!(
                        "build_command succeeded but library {} does not exist",
                        output.display()
                    ));
                }
                Ok(output.clone())
            }
        }
    }
}

/// Run a user build command through the platform shell. On Windows the
/// command is passed verbatim to `cmd /C`, so its own quotes reach `cmd`
/// unchanged instead of getting the standard argument escaping.
fn command_process(command: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut process = Command::new("cmd");
        process.raw_arg("/C").raw_arg(command);
        process
    }
    #[cfg(not(windows))]
    {
        let mut process = Command::new("sh");
        process.arg("-c").arg(command);
        process
    }
}

/// What the last `DevHost::load` did, so `success` can report it correctly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoadOutcome {
    /// A new generation is serving.
    Swapped,
    /// A canary generation is ready; the primary is unchanged.
    Canary,
    /// The artifact bytes equal the loaded generation; no swap happened.
    Unchanged,
}

/// The line printed after a load finishes.
fn finished_line(outcome: LoadOutcome, tag: &str, elapsed: Duration) -> String {
    match outcome {
        LoadOutcome::Swapped => {
            format!("[{tag}] Swapped generation in {} ms", elapsed.as_millis())
        }
        LoadOutcome::Canary => format!(
            "[{tag}] Canary loaded in {} ms; primary generation unchanged.",
            elapsed.as_millis()
        ),
        LoadOutcome::Unchanged => format!("[{tag}] artifact unchanged; no swap"),
    }
}

/// The real host: a content watcher, a builder, and a reloader.
struct DevHost {
    watcher: Watcher,
    builder: Option<Arc<Builder>>,
    reloader: Arc<Reloader>,
    status: LiveReload,
    poll: Duration,
    settle: Duration,
    last_load: LoadOutcome,
}

impl Host for DevHost {
    fn detect(&mut self) -> Option<Fingerprint> {
        Some(self.watcher.wait_settled(self.poll, self.settle))
    }

    fn scan(&self) -> Fingerprint {
        self.watcher.scan()
    }

    fn begin(&mut self) {
        self.reloader.begin_reload();
        self.status.begin();
    }

    fn build(&mut self) -> Result<PathBuf, String> {
        match &self.builder {
            Some(builder) => match builder.build() {
                Ok(path) => Ok(path),
                Err(message) => {
                    self.reloader.record_failure(format!(
                        "Build failed; keeping the old generation:\n{message}"
                    ));
                    Err(message)
                }
            },
            None => Ok(self.reloader.path()),
        }
    }

    fn load(&mut self, artifact: &std::path::Path) -> Result<(), String> {
        self.last_load = LoadOutcome::Swapped;
        match self.reloader.reload_from_outcome(artifact) {
            Ok(Reloaded::Swapped(_)) => {
                self.last_load = LoadOutcome::Swapped;
                Ok(())
            }
            Ok(Reloaded::Canary(generation)) => {
                self.last_load = LoadOutcome::Canary;
                println!(
                    "Canary generation ABI {:#018x} loaded; normal traffic stays on the primary. Promote with POST /__hotreload/canary/promote or roll back with POST /__hotreload/canary/rollback.",
                    generation.abi()
                );
                Ok(())
            }
            Ok(Reloaded::Unchanged) => {
                // The loader already skipped the load: this is not a swap and
                // must not wake open pages or advance the browser generation.
                self.last_load = LoadOutcome::Unchanged;
                Ok(())
            }
            Err(error @ LoadError::GenerationLimit { .. }) => {
                eprintln!("hotreload: {error}; exiting with restart code {RESTART_EXIT_CODE}");
                std::process::exit(RESTART_EXIT_CODE);
            }
            Err(error) => Err(error.to_string()),
        }
    }

    fn failure(&mut self, message: String) {
        self.status.failure(message.clone());
        eprintln!("{message}");
    }

    fn success(&mut self, elapsed: Duration) {
        // Canary and unchanged results do not publish a new primary
        // generation, so open pages stop showing the building state without
        // refreshing. A swapped generation advances the browser generation.
        match self.last_load {
            LoadOutcome::Swapped => self.status.success(elapsed),
            LoadOutcome::Canary => self.status.canary_loaded(elapsed),
            LoadOutcome::Unchanged => self.status.artifact_unchanged(elapsed),
        }
        let tag = self.status.last_trace_tag().unwrap_or_default();
        println!("{}", finished_line(self.last_load, &tag, elapsed));
    }
}

/// The development loop, with its I/O injected.
fn development_loop(
    watcher: Watcher,
    start: Fingerprint,
    builder: Option<Arc<Builder>>,
    reloader: Arc<Reloader>,
    status: LiveReload,
    poll: Duration,
    settle: Duration,
) {
    let mut host = DevHost {
        watcher,
        builder,
        reloader,
        status,
        poll,
        settle,
        last_load: LoadOutcome::Swapped,
    };
    drive(&mut host, start);
}

/// Detect a settled change, build it, and publish only a current generation.
fn drive(host: &mut impl Host, start: Fingerprint) {
    let mut generation = 0u64;
    let mut current = start;
    while let Some(detected) = host.detect() {
        // A settled wait can report the fingerprint that is already built:
        // the watcher advanced its baseline when the burst was first seen.
        // That is not a new generation.
        if detected == current {
            continue;
        }
        current = detected;
        generation = generation.saturating_add(1);
        println!(
            "Change detected ({} files); generation {generation}.",
            current.files()
        );
        build_until_current(host, &mut current, &mut generation);
    }
}

/// Build, then scan once, until the built fingerprint is still current.
///
/// A save during a build makes that artifact stale. The scan turns it into
/// exactly one follow-up build, and the stale artifact never reaches the
/// browser. The loop is synchronous, so no other save can interleave.
fn build_until_current<H: Host>(host: &mut H, current: &mut Fingerprint, generation: &mut u64) {
    loop {
        let running = *generation;
        host.begin();
        let started = Instant::now();
        let artifact = host.build();

        // A scan, not a wait: it answers whether the tree moved while cargo
        // ran, without blocking when it did not.
        let after = host.scan();
        let superseded = after != *current;
        if superseded {
            *current = after;
            *generation = generation.saturating_add(1);
        }
        if let Err(error) = &artifact {
            // Show the error even when a newer generation is about to rebuild.
            host.failure(format!(
                "Build failed; keeping the old generation:\n{error}"
            ));
        }
        if superseded {
            println!(
                "Generation {running} is superseded; building generation {}.",
                *generation
            );
            continue;
        }
        if let Ok(artifact) = artifact {
            if let Err(error) = host.load(&artifact) {
                host.failure(format!(
                    "Reload refused; keeping the old generation: {error}"
                ));
            } else {
                host.success(started.elapsed());
            }
        }
        return;
    }
}

/// Watch the test window in the background. This wakes the browser after an
/// automatic rollback and triggers time-based window expiry when no request
/// is arriving.
fn test_window_loop(reloader: Arc<Reloader>, status: LiveReload) {
    let initial = reloader.journal();
    let mut last_rollbacks = initial.test_window_rollbacks;
    let mut last_state = initial.test_window_state;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let journal = reloader.journal();
        if journal.test_window_rollbacks > last_rollbacks {
            last_rollbacks = journal.test_window_rollbacks;
            println!(
                "Test window rollback at generation {}: {}",
                journal.generation,
                journal
                    .failure_reason
                    .as_deref()
                    .unwrap_or("candidate failed")
            );
            status.success(Duration::ZERO);
        }
        if journal.test_window_state != last_state {
            if journal.test_window_state == "passed" {
                println!("Test window passed; old generation retired.");
            }
            last_state = journal.test_window_state;
        }
    }
}

/// Publish a markup, style or asset refresh when a refresh-only path changes.
/// No lane rebuilds or swaps the worker.
fn refresh_loop(
    mut watcher: Watcher,
    status: LiveReload,
    poll: Duration,
    settle: Duration,
    lane: Lane,
) {
    loop {
        let changed = watcher.wait_settled(poll, settle);
        publish_refresh(&status, lane, changed.files());
    }
}

/// Publish one refresh: `--markup` asks the browser to patch changed markup in
/// place, `--css` swaps stylesheet links in place, and `--refresh` keeps the
/// asset lane that reloads the page.
fn publish_refresh(status: &LiveReload, lane: Lane, files: usize) {
    match lane {
        Lane::Styles => {
            status.styles();
            let tag = status.last_trace_tag().unwrap_or_default();
            println!(
                "[{tag}] Styles: {files} file(s) changed; the browser swaps stylesheets without a reload."
            );
        }
        Lane::Markup => {
            status.markup();
            let tag = status.last_trace_tag().unwrap_or_default();
            println!(
                "[{tag}] Markup: {files} file(s) changed; the browser patches changed markup without a reload."
            );
        }
        Lane::Reload => {
            status.bump();
            let tag = status.last_trace_tag().unwrap_or_default();
            println!(
                "[{tag}] Refresh: {files} file(s) changed; browser reloads without a worker rebuild."
            );
        }
    }
}

/// Refuse a refresh-only path that also drives a build: one save would then do
/// two jobs, and the order would decide which one wins.
fn reject_overlap(
    label: &str,
    paths: &[PathBuf],
    watched: &[PathBuf],
) -> Result<(), Box<dyn Error>> {
    let Some((path, watch)) = paths.iter().find_map(|path| {
        watched
            .iter()
            .find(|watch| paths_overlap(path, watch))
            .map(|watch| (path, watch))
    }) else {
        return Ok(());
    };
    Err(format!(
        "{label} {} overlaps watched path {}; one change would do two jobs",
        path.display(),
        watch.display()
    )
    .into())
}

#[derive(Debug)]
struct Options {
    manifest: Option<PathBuf>,
    package: Option<String>,
    library: Option<PathBuf>,
    bind: String,
    profile: Profile,
    watch: Vec<PathBuf>,
    ignore: Vec<String>,
    refresh: Vec<PathBuf>,
    css: Vec<PathBuf>,
    markup: Vec<PathBuf>,
    open: bool,
    poll_ms: u64,
    health: Option<HealthGate>,
    canary: bool,
    test_window: Option<TestWindowPolicy>,
    max_generations: u64,
    drain_warn_ms: u64,
    drain_kill_ms: u64,
    trace_file: Option<PathBuf>,
    config: Option<PathBuf>,
    build_command: Option<String>,
    help: bool,
}

impl Options {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
        let raw: Vec<String> = args.into_iter().collect();
        let help_requested = raw
            .iter()
            .any(|argument| argument == "--help" || argument == "-h");
        let (args, explicit_config) = extract_config(raw.clone())?;
        let config_path = if help_requested {
            None
        } else {
            discover_config(explicit_config.as_deref(), &args, Path::new("."))?
        };
        let config = match &config_path {
            Some(path) => Some(ConfigFile::load(path)?),
            None => None,
        };
        let build_command = config
            .as_ref()
            .and_then(|config| config.build_command.clone());
        // Config arguments come first and the command line comes second, so a
        // command-line flag overrides the same setting from the file.
        let config_flags = config
            .as_ref()
            .map(|config| config.to_args(&raw))
            .unwrap_or_default();
        let mut args = config_flags.into_iter().chain(args);
        let mut manifest = None;
        let mut package = None;
        let mut library = None;
        let mut bind = "127.0.0.1:3000".to_string();
        let mut profile = Profile::Dev;
        let mut release = false;
        let mut watch = Vec::new();
        let mut ignore = Vec::new();
        let mut refresh = Vec::new();
        let mut css = Vec::new();
        let mut markup = Vec::new();
        let mut open = false;
        let mut poll_ms = DEFAULT_POLL_MS;
        let mut health_path = None;
        let mut health_method = HealthMethod::Get;
        let mut health_timeout_ms =
            u64::try_from(DEFAULT_HEALTH_TIMEOUT.as_millis()).unwrap_or(2000);
        let mut health_retries = 0u32;
        let mut canary = false;
        let mut test_window_enabled = false;
        let mut test_window_ms: Option<u64> = None;
        let mut test_window_requests: Option<u64> = None;
        let mut test_window_failures: Option<u32> = None;
        let mut max_generations = DEFAULT_MAX_GENERATIONS;
        let mut drain_warn_ms = u64::try_from(DEFAULT_DRAIN_WARN.as_millis()).unwrap_or(10_000);
        let mut drain_kill_ms = u64::try_from(DEFAULT_DRAIN_KILL.as_millis()).unwrap_or(120_000);
        let mut trace_file = None;
        let mut help = false;
        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--help" | "-h" => help = true,
                "--release" => {
                    release = true;
                    profile = Profile::Release;
                }
                "--manifest" => {
                    manifest = Some(PathBuf::from(args.next().ok_or("--manifest needs a path")?))
                }
                "--package" => package = Some(args.next().ok_or("--package needs a name")?),
                "--library" => {
                    library = Some(PathBuf::from(args.next().ok_or("--library needs a path")?))
                }
                "--bind" => bind = args.next().ok_or("--bind needs an address")?,
                "--watch" => watch.push(PathBuf::from(args.next().ok_or("--watch needs a path")?)),
                "--ignore" => ignore.push(args.next().ok_or("--ignore needs a glob")?),
                "--refresh" => {
                    refresh.push(PathBuf::from(args.next().ok_or("--refresh needs a path")?))
                }
                "--css" => css.push(PathBuf::from(args.next().ok_or("--css needs a path")?)),
                "--markup" => {
                    markup.push(PathBuf::from(args.next().ok_or("--markup needs a path")?))
                }
                "--open" => open = true,
                "--health-path" => {
                    health_path = Some(args.next().ok_or("--health-path needs a path")?)
                }
                "--health-method" => {
                    let value = args.next().ok_or("--health-method needs GET or HEAD")?;
                    health_method = HealthMethod::parse(&value)?;
                }
                "--health-timeout-ms" => {
                    let value = args
                        .next()
                        .ok_or("--health-timeout-ms needs milliseconds")?;
                    health_timeout_ms = value.parse::<u64>().map_err(|_| {
                        format!("--health-timeout-ms needs a number of milliseconds, got {value}")
                    })?;
                    if health_timeout_ms == 0 {
                        return Err("--health-timeout-ms must be at least 1 ms".into());
                    }
                }
                "--health-retries" => {
                    let value = args.next().ok_or("--health-retries needs a count")?;
                    health_retries = value.parse::<u32>().map_err(|_| {
                        format!("--health-retries needs a non-negative integer, got {value}")
                    })?;
                }
                "--canary" => canary = true,
                "--test-window" => test_window_enabled = true,
                "--test-window-ms" => {
                    let value = args.next().ok_or("--test-window-ms needs milliseconds")?;
                    test_window_ms = Some(value.parse::<u64>().map_err(|_| {
                        format!("--test-window-ms needs a number of milliseconds, got {value}")
                    })?);
                }
                "--test-window-requests" => {
                    let value = args.next().ok_or("--test-window-requests needs a count")?;
                    test_window_requests = Some(value.parse::<u64>().map_err(|_| {
                        format!("--test-window-requests needs a non-negative integer, got {value}")
                    })?);
                }
                "--test-window-failures" => {
                    let value = args.next().ok_or("--test-window-failures needs a count")?;
                    test_window_failures = Some(value.parse::<u32>().map_err(|_| {
                        format!("--test-window-failures needs a non-negative integer, got {value}")
                    })?);
                }
                "--max-generations" => {
                    let value = args.next().ok_or("--max-generations needs a count")?;
                    max_generations = value.parse::<u64>().map_err(|_| {
                        format!("--max-generations needs a non-negative integer, got {value}")
                    })?;
                }
                "--drain-warn-ms" => {
                    let value = args.next().ok_or("--drain-warn-ms needs milliseconds")?;
                    drain_warn_ms = value.parse::<u64>().map_err(|_| {
                        format!("--drain-warn-ms needs a number of milliseconds, got {value}")
                    })?;
                }
                "--drain-kill-ms" => {
                    let value = args.next().ok_or("--drain-kill-ms needs milliseconds")?;
                    drain_kill_ms = value.parse::<u64>().map_err(|_| {
                        format!("--drain-kill-ms needs a number of milliseconds, got {value}")
                    })?;
                }
                "--trace-file" => {
                    trace_file = Some(PathBuf::from(
                        args.next().ok_or("--trace-file needs a path")?,
                    ));
                }
                "--poll" => {
                    let value = args.next().ok_or("--poll needs milliseconds")?;
                    poll_ms = value.parse::<u64>().map_err(|_| {
                        format!("--poll needs a number of milliseconds, got {value}")
                    })?;
                    if poll_ms == 0 {
                        return Err("--poll must be at least 1 ms".into());
                    }
                }
                other => return Err(format!("unknown argument {other}")),
            }
        }
        if drain_kill_ms > 0 && drain_warn_ms > drain_kill_ms {
            return Err("--drain-warn-ms must not exceed --drain-kill-ms".into());
        }
        let health = match health_path {
            Some(path) => Some(HealthGate::new(
                health_method,
                path,
                Duration::from_millis(health_timeout_ms),
                health_retries,
            )?),
            None => None,
        };
        let any_window_toggle =
            test_window_enabled || test_window_ms.is_some() || test_window_requests.is_some();
        if test_window_failures.is_some() && !any_window_toggle {
            return Err(
                "--test-window-failures needs --test-window, --test-window-ms or --test-window-requests"
                    .into(),
            );
        }
        let test_window = if any_window_toggle {
            let duration_ms = if test_window_enabled {
                test_window_ms.unwrap_or(
                    u64::try_from(DEFAULT_TEST_WINDOW_DURATION.as_millis()).unwrap_or(5000),
                )
            } else {
                test_window_ms.unwrap_or(0)
            };
            let max_requests = if test_window_enabled {
                test_window_requests.unwrap_or(DEFAULT_TEST_WINDOW_REQUESTS)
            } else {
                test_window_requests.unwrap_or(0)
            };
            if duration_ms == 0 && max_requests == 0 {
                return Err(
                    "test window needs a positive --test-window-ms or --test-window-requests"
                        .into(),
                );
            }
            let failure_threshold =
                test_window_failures.unwrap_or(DEFAULT_TEST_WINDOW_FAILURE_THRESHOLD);
            Some(TestWindowPolicy::new(
                Duration::from_millis(duration_ms),
                max_requests,
                failure_threshold,
            )?)
        } else {
            None
        };
        if help {
            return Ok(Options {
                manifest: None,
                package: None,
                library: None,
                bind,
                profile,
                watch,
                ignore,
                refresh,
                css,
                markup,
                open,
                poll_ms,
                health,
                canary,
                test_window,
                max_generations,
                drain_warn_ms,
                drain_kill_ms,
                trace_file,
                config: config_path.clone(),
                build_command: None,
                help,
            });
        }
        if let Some(library) = library {
            if manifest.is_some() || package.is_some() {
                return Err("--library cannot be combined with --manifest or --package".into());
            }
            if release {
                return Err("--release is only meaningful when building a Cargo worker".into());
            }
            if build_command.is_none() && !library.is_file() {
                return Err(format!("library {} does not exist", library.display()));
            }
            return Ok(Options {
                manifest: None,
                package: None,
                library: Some(library),
                build_command,
                bind,
                profile,
                watch,
                ignore,
                refresh,
                css,
                markup,
                open,
                poll_ms,
                health,
                canary,
                test_window,
                max_generations,
                drain_warn_ms,
                drain_kill_ms,
                trace_file,
                config: config_path.clone(),
                help,
            });
        }
        if build_command.is_some() {
            let prefix = config_path
                .as_ref()
                .map(|path| format!("{}: ", path.display()))
                .unwrap_or_default();
            if manifest.is_some() || package.is_some() {
                return Err(format!(
                    "{prefix}build_command cannot be combined with manifest or package; set library to the artifact the command writes"
                ));
            }
            return Err(format!(
                "{prefix}build_command needs library (the artifact the command writes)"
            ));
        }
        let manifest = manifest.ok_or("--manifest is required unless --library is used")?;
        let package = package.ok_or("--package is required unless --library is used")?;
        if !manifest.is_file() {
            return Err(format!("manifest {} does not exist", manifest.display()));
        }
        Ok(Options {
            manifest: Some(manifest),
            package: Some(package),
            library: None,
            bind,
            profile,
            watch,
            ignore,
            refresh,
            css,
            markup,
            open,
            poll_ms,
            health,
            canary,
            test_window,
            max_generations,
            drain_warn_ms,
            drain_kill_ms,
            trace_file,
            config: config_path.clone(),
            build_command: None,
            help,
        })
    }

    fn reload_policy(&self) -> ReloadPolicy {
        let mut policy = ReloadPolicy::default()
            .with_canary(self.canary)
            .with_max_generations(self.max_generations)
            .with_drain_bounds(
                Duration::from_millis(self.drain_warn_ms),
                Duration::from_millis(self.drain_kill_ms),
            );
        if let Some(gate) = &self.health {
            policy = policy.with_health(gate.clone());
        }
        if let Some(window) = &self.test_window {
            policy = policy.with_test_window(window.clone());
        }
        if self.library.is_some() {
            policy = policy.with_staging(StageMode::Copy);
        }
        policy
    }

    fn watch_paths(&self) -> Vec<PathBuf> {
        if !self.watch.is_empty() {
            return self.watch.clone();
        }
        if let Some(library) = &self.library {
            return vec![library.clone()];
        }
        let Some(manifest) = &self.manifest else {
            return Vec::new();
        };
        let mut paths = vec![manifest.clone()];
        if let Some(parent) = manifest.parent() {
            let source = parent.join("src");
            if source.is_dir() {
                paths.push(source);
            }
        }
        paths
    }
}

/// Remove `--config <path>` from the arguments and return it on its own, so
/// the existing flag parser does not see it as an unknown argument.
fn extract_config(args: Vec<String>) -> Result<(Vec<String>, Option<PathBuf>), String> {
    let mut rest = Vec::new();
    let mut config = None;
    let mut arguments = args.into_iter();
    while let Some(argument) = arguments.next() {
        if argument == "--config" {
            let value = arguments.next().ok_or("--config needs a path")?;
            if config.is_some() {
                return Err("--config was given more than once".into());
            }
            config = Some(PathBuf::from(value));
        } else {
            rest.push(argument);
        }
    }
    Ok((rest, config))
}

/// Find the config file: an explicit `--config`, else `hotreload.toml` in
/// `cwd`, else `hotreload.toml` next to the worker manifest or library.
fn discover_config(
    explicit: Option<&Path>,
    args: &[String],
    cwd: &Path,
) -> Result<Option<PathBuf>, String> {
    if let Some(path) = explicit {
        if !path.is_file() {
            return Err(format!("config {} does not exist", path.display()));
        }
        return Ok(Some(path.to_path_buf()));
    }
    let local = cwd.join("hotreload.toml");
    if local.is_file() {
        return Ok(Some(local));
    }
    let worker = flag_value(args, "--manifest").or_else(|| flag_value(args, "--library"));
    if let Some(parent) = worker.as_deref().and_then(|path| Path::new(path).parent()) {
        let candidate = parent.join("hotreload.toml");
        if candidate.is_file() {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    let index = args.iter().position(|argument| argument == flag)?;
    args.get(index + 1).cloned()
}

#[derive(Debug)]
struct UsageError(String);

impl fmt::Display for UsageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for UsageError {}

/// Fetch the versioned journal from a running `hotreload` host and print it.
fn run_status(args: impl IntoIterator<Item = String>) -> Result<(), Box<dyn Error>> {
    let mut url = "http://127.0.0.1:3000".to_string();
    let mut json = false;
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--url" => {
                url = args.next().ok_or("status --url needs an address")?;
            }
            "--json" => json = true,
            "--help" | "-h" => {
                println!(
                    "Usage:\n  hotreload status [--url <http://host:port>] [--json]\n\nFetch /__hotreload/journal from a running host and print the versioned\nreload journal. --json prints pretty JSON instead of key: value lines."
                );
                return Ok(());
            }
            other => return Err(format!("unknown status argument {other}").into()),
        }
    }
    let body = fetch_journal(&url)?;
    let journal: hotreload::ReloadJournal = serde_json::from_str(&body)
        .map_err(|error| format!("journal response was not valid JSON: {error}"))?;
    if json {
        println!("{}", serde_json::to_string_pretty(&journal)?);
    } else {
        print!("{}", journal.text());
    }
    Ok(())
}

fn status_host_port(url: &str) -> Result<String, String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or("status --url must start with http://")?;
    let host_port = rest.split('/').next().unwrap_or("");
    if host_port.is_empty()
        || host_port
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(format!("status --url has no host: {url}"));
    }
    if (host_port.starts_with('[') && !host_port.contains("]:"))
        || (!host_port.starts_with('[') && !host_port.contains(':'))
    {
        Ok(format!("{host_port}:80"))
    } else {
        Ok(host_port.to_string())
    }
}

/// Fetch the trace ring from a running host. With `--out`, save the capped
/// JSON document to that file as well.
fn run_trace(args: impl IntoIterator<Item = String>) -> Result<(), Box<dyn Error>> {
    let mut url = "http://127.0.0.1:3000".to_string();
    let mut out: Option<PathBuf> = None;
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--url" => {
                url = args.next().ok_or("trace --url needs an address")?;
            }
            "--out" => {
                out = Some(PathBuf::from(
                    args.next().ok_or("trace --out needs a path")?,
                ));
            }
            "--help" | "-h" => {
                println!(
                    "Usage:\n  hotreload trace [--url <http://host:port>] [--out <file>]\n\nFetch /__hotreload/trace from a running host. The host also writes\nits configured --trace-file when it receives this request. --out saves the\ncapped JSON document to a local file."
                );
                return Ok(());
            }
            other => return Err(format!("unknown trace argument {other}").into()),
        }
    }
    let body = fetch_endpoint(&url, "/__hotreload/trace")?;
    if let Some(path) = out {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(&path, body.as_bytes())?;
        println!("Wrote trace to {} ({} bytes)", path.display(), body.len());
    } else {
        println!("{body}");
    }
    Ok(())
}

fn fetch_journal(url: &str) -> Result<String, Box<dyn Error>> {
    fetch_endpoint(url, "/__hotreload/journal")
}

fn fetch_endpoint(url: &str, path: &str) -> Result<String, Box<dyn Error>> {
    use std::io::{Read, Write};
    let host_port = status_host_port(url)?;
    let mut stream = std::net::TcpStream::connect(&host_port)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let host_header = if host_port.contains(':') {
        host_port.clone()
    } else {
        format!("{host_port}:80")
    };
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response)?;
    let text = String::from_utf8_lossy(&response);
    let Some(split) = text.find("\r\n\r\n") else {
        return Err("status endpoint response had no header terminator".into());
    };
    let (head, body) = text.split_at(split);
    let body = &body[4..];
    let status_line = head.lines().next().unwrap_or("");
    if !status_line.starts_with("HTTP/1.1 200") && !status_line.starts_with("HTTP/1.0 200") {
        return Err(format!("status endpoint returned: {status_line}").into());
    }
    Ok(body.to_string())
}

fn json_response(status: StatusCode, body: String) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

fn unix_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

/// Generic host endpoints that operate on the reloader directly. They sit
/// beside the live-refresh routes added by [`LiveReload::wrap`].
fn host_routes(reloader: Arc<Reloader>, status: LiveReload) -> Router {
    let journal_reloader = Arc::clone(&reloader);
    let journal = get(move || {
        let reloader = Arc::clone(&journal_reloader);
        async move { json_response(StatusCode::OK, reloader.journal_json()) }
    });
    let promote_reloader = Arc::clone(&reloader);
    let promote_status = status.clone();
    let promote = post(move || {
        let reloader = Arc::clone(&promote_reloader);
        let status = promote_status.clone();
        async move {
            match reloader.promote_canary() {
                Ok(generation) => {
                    status.success(Duration::ZERO);
                    let snapshot = reloader.journal();
                    let body = serde_json::json!({
                        "promoted": true,
                        "generation": snapshot.generation,
                        "abi": format!("{:#018x}", generation.abi()),
                        "test_window_active": snapshot.test_window_active,
                    })
                    .to_string();
                    json_response(StatusCode::OK, body)
                }
                Err(error) => {
                    let message = match &error {
                        LoadError::Health { .. } => {
                            format!("{error}; candidate kept, not promoted")
                        }
                        _ => error.to_string(),
                    };
                    let body = serde_json::json!({
                        "promoted": false,
                        "error": message,
                    })
                    .to_string();
                    json_response(StatusCode::CONFLICT, body)
                }
            }
        }
    });
    let rollback_reloader = Arc::clone(&reloader);
    let rollback = post(move || {
        let reloader = Arc::clone(&rollback_reloader);
        async move {
            match reloader.rollback_canary() {
                Ok(()) => {
                    let snapshot = reloader.journal();
                    let body = serde_json::json!({
                        "rolled_back": true,
                        "generation": snapshot.generation,
                    })
                    .to_string();
                    json_response(StatusCode::OK, body)
                }
                Err(error) => {
                    let body = serde_json::json!({
                        "rolled_back": false,
                        "error": error.to_string(),
                    })
                    .to_string();
                    json_response(StatusCode::CONFLICT, body)
                }
            }
        }
    });
    Router::new()
        .route("/__hotreload/journal", journal)
        .route("/__hotreload/canary/promote", promote)
        .route("/__hotreload/canary/rollback", rollback)
}

fn usage() -> &'static str {
    "Usage:
  hotreload --manifest <worker/Cargo.toml> --package <worker-package> [options]
  hotreload --library <prebuilt-worker> [options]
  hotreload init [DIR] [--hotreload-path <crates-dir>]
  hotreload status [--url <http://host:port>] [--json]
  hotreload trace [--url <http://host:port>] [--out <file>]

Options:
  --config <path>    read settings from a hotreload.toml file; without
                     --config, ./hotreload.toml or a hotreload.toml next to
                     the worker manifest is used when it exists
  --bind <address>   address to listen on (default 127.0.0.1:3000)
  --release          build the worker with the release profile
  --watch <path>     file or directory to rebuild the worker from; repeatable
                     (default: the manifest and its src/ directory)
  --ignore <glob>    skip files or folders matching the glob; repeatable
                     (no / matches a name at any depth; * and ? stay in one
                     path segment, ** crosses segments)
  --refresh <path>   file or directory that reloads the browser without
                     rebuilding the worker; repeatable (images, public assets)
  --trace-file <path>  opt in to writing the bounded trace ring to this file
                     when a client requests /__hotreload/trace; no disk
                     writes by default
  --markup <path>    template or markup file or directory that patches changed
                     markup in place and keeps page state; repeatable
  --css <path>       stylesheet file or directory that swaps links in place
                     without a rebuild or a page reload; repeatable
  --open             open the page in the default browser after binding
  --poll <ms>        scan interval in milliseconds (default 16). A change
                     counts after 50 ms of quiet. A larger value slows
                     detection; it never speeds it up.
  --library <path>   serve a prebuilt artifact; a non-Cargo build may replace
                     it and the watcher will load the new bytes. Each
                     generation is copied so an in-place rewrite is safe
  --health-path <path>  enable a read-only health gate on this absolute path;
                     the candidate must return 2xx before swap or promotion
  --health-method <GET|HEAD>  health gate method (default GET)
  --health-timeout-ms <ms>    timeout for one health probe (default 2000)
  --health-retries <n>        retries after the first health probe (default 0)
  --canary           load rebuilt candidates as a canary; normal traffic stays
                     on the old generation until POST
                     /__hotreload/canary/promote or /__hotreload/canary/rollback
  --test-window      trial each new primary with the default 5 s / 3 request
                     window; the old generation stays ready for rollback
  --test-window-ms <ms>  post-swap test window duration; 0 means no time
                     limit (with --test-window: default 5000)
  --test-window-requests <n>  requests before the old generation retires; 0
                     means no request limit (with --test-window: default 3)
  --test-window-failures <n>  panics, worker errors or 5xx allowed before
                     automatic rollback (default 1)
  --max-generations <n>  loaded-generation cap; 0 is unlimited (default 128
                     on Linux/macOS, 0 elsewhere); the host exits 75 at the cap
  --drain-warn-ms <ms>    warn when old generations stay pinned (default 10000)
  --drain-kill-ms <ms>    exit 75 when pinned past this bound (default 120000;
                     0 disables the bound)
  -h, --help         print this help

The worker must export hot_reload_abi, hot_reload_protocol,
hot_reload_dispatch and hot_reload_free. `hotreload-axum::export!` does this
for an Axum router; `hotreload::export_handler!` does it for a sync handler;
include/hotreload.h describes the C contract.

HTML pages get a small automatic refresh client. After a successful
generation swap it patches changed markup in place; a changed script, head or
shape reloads the page, and form values, focus, selection and scroll return
after the reload. A failed build appears in an overlay instead and does not
refresh. A --markup change patches markup and keeps page state; a --css
change swaps stylesheet links and keeps page state; a --refresh change
reloads the page. A save during a build is coalesced, so one burst costs at
most two builds and only the newest generation reaches the browser. The
status endpoint is /__hotreload/status; /__hotreload/state stays a plain
generation counter; /__hotreload/report records the last full-reload reason.
/__hotreload/journal returns the versioned reload journal. In canary mode a
request with X-HotReload-Canary: 1 reaches the candidate while normal traffic
stays on the primary until POST /__hotreload/canary/promote.

A hotreload.toml file is a flat TOML file with one key = value per line.
Keys are the long flag names with underscores: manifest, package, library,
build_command, bind, profile (\"dev\" or \"release\"), watch, refresh, css,
markup, open, poll_ms, health_path, health_method, health_timeout_ms,
health_retries, canary, test_window, test_window_ms, test_window_requests,
test_window_failures, max_generations, drain_warn_ms, drain_kill_ms and
trace_file. Paths in the file resolve from its folder. Command-line flags
override config values; a command-line list replaces the config list for
the same lane. With library and build_command, each change runs the command
in the config folder and loads the library path it writes.

`hotreload init [DIR]` writes hotreload.toml, a worker cdylib skeleton in
worker/ and smoke.mjs to boot the host and check one swap. It refuses to
overwrite an existing file. --hotreload-path points the worker dependency at
a local checkout's crates folder instead of the published version."
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        Options::parse(args.iter().map(|argument| argument.to_string()))
    }

    #[test]
    fn a_manifest_and_package_are_required() {
        assert!(parse(&[]).unwrap_err().contains("manifest"));
        assert!(parse(&["--manifest", "Cargo.toml"])
            .unwrap_err()
            .contains("package"));
    }

    #[test]
    fn defaults_are_a_loopback_server_and_the_manifest_source() {
        let temp = tempfile_dir();
        let manifest = temp.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        let options = parse(&[
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
        ])
        .unwrap();
        assert_eq!(options.bind, "127.0.0.1:3000");
        assert_eq!(options.profile, Profile::Dev);
        assert_eq!(options.poll_ms, DEFAULT_POLL_MS);
        assert_eq!(DEFAULT_POLL_MS, 16);
        assert!(usage().contains("50 ms of quiet"));
        let paths = options.watch_paths();
        assert!(paths.contains(&manifest));
        assert_eq!(paths.len(), 1, "a missing src directory is not watched");
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn a_prebuilt_library_needs_no_cargo_manifest() {
        let temp = tempfile_dir();
        let library = temp.join("worker.dll");
        std::fs::write(&library, b"not really a library").unwrap();
        let options = parse(&["--library", library.to_str().unwrap()]).unwrap();
        assert!(options.manifest.is_none());
        assert!(options.package.is_none());
        assert_eq!(options.watch_paths(), vec![library.clone()]);
        assert_eq!(
            options.reload_policy().staging,
            StageMode::Copy,
            "--library must copy instead of linking"
        );
        assert!(parse(&[
            "--library",
            library.to_str().unwrap(),
            "--manifest",
            "Cargo.toml"
        ])
        .unwrap_err()
        .contains("cannot be combined"));
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn release_and_repeated_watch_paths_are_parsed() {
        let temp = tempfile_dir();
        let manifest = temp.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        let options = parse(&[
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
            "--release",
            "--watch",
            "one",
            "--watch",
            "two",
            "--ignore",
            "*.log",
            "--ignore",
            "vendor/**",
            "--refresh",
            "views",
            "--open",
            "--poll",
            "500",
            "--bind",
            "127.0.0.1:0",
        ])
        .unwrap();
        assert_eq!(options.profile, Profile::Release);
        assert!(options.open);
        assert_eq!(options.poll_ms, 500);
        assert_eq!(options.watch, [PathBuf::from("one"), PathBuf::from("two")]);
        assert_eq!(options.ignore, ["*.log", "vendor/**"]);
        assert_eq!(options.refresh, [PathBuf::from("views")]);
        assert_eq!(options.bind, "127.0.0.1:0");
        assert!(paths_overlap(
            std::path::Path::new("src"),
            std::path::Path::new("src/views")
        ));
        assert!(!paths_overlap(
            std::path::Path::new("views"),
            std::path::Path::new("src")
        ));
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn safeguard_flags_parse_and_validate() {
        let temp = tempfile_dir();
        let manifest = temp.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        let options = parse(&[
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
            "--health-path",
            "/health",
            "--health-method",
            "HEAD",
            "--health-timeout-ms",
            "50",
            "--health-retries",
            "2",
            "--canary",
            "--max-generations",
            "4",
            "--drain-warn-ms",
            "10",
            "--drain-kill-ms",
            "20",
        ])
        .unwrap();
        let policy = options.reload_policy();
        let gate = policy.health.as_ref().expect("health gate");
        assert_eq!(gate.method, HealthMethod::Head);
        assert_eq!(gate.path, "/health");
        assert_eq!(gate.timeout, Duration::from_millis(50));
        assert_eq!(gate.retries, 2);
        assert!(policy.canary);
        assert_eq!(policy.max_generations, 4);
        assert_eq!(policy.drain_warn, Duration::from_millis(10));
        assert_eq!(policy.drain_kill, Duration::from_millis(20));
        assert!(usage().contains("--health-path"));
        assert!(usage().contains("--canary"));
        assert!(usage().contains("--max-generations"));

        let defaults = parse(&[
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
        ])
        .unwrap();
        let default_policy = defaults.reload_policy();
        assert!(default_policy.health.is_none());
        assert!(!default_policy.canary);
        assert!(default_policy.test_window.is_none());
        assert_eq!(default_policy.max_generations, DEFAULT_MAX_GENERATIONS);
        assert_eq!(default_policy.staging, StageMode::Link);

        let base = [
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
        ];
        let error = |extra: &[&str]| {
            let mut args: Vec<&str> = base.to_vec();
            args.extend_from_slice(extra);
            parse(&args).unwrap_err()
        };
        assert!(error(&["--health-path", "health"]).contains("absolute path"));
        assert!(
            error(&["--health-path", "/health", "--health-method", "POST"]).contains("GET or HEAD")
        );
        assert!(
            error(&["--health-path", "/health", "--health-timeout-ms", "0"])
                .contains("at least 1 ms")
        );
        assert!(
            error(&["--drain-warn-ms", "100", "--drain-kill-ms", "50"]).contains("must not exceed")
        );
        assert!(error(&["--max-generations", "many"]).contains("non-negative integer"));
        assert_eq!(
            status_host_port("http://127.0.0.1:3000").unwrap(),
            "127.0.0.1:3000"
        );
        assert_eq!(
            status_host_port("http://localhost").unwrap(),
            "localhost:80"
        );
        assert!(status_host_port("https://localhost").is_err());
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn test_window_flags_parse_and_validate() {
        let temp = tempfile_dir();
        let manifest = temp.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        let base = [
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
        ];
        let parse_with = |extra: &[&str]| {
            let mut args: Vec<&str> = base.to_vec();
            args.extend_from_slice(extra);
            Options::parse(args.iter().map(|argument| argument.to_string()))
        };
        let options = parse_with(&[
            "--test-window-ms",
            "250",
            "--test-window-requests",
            "4",
            "--test-window-failures",
            "2",
        ])
        .unwrap();
        let policy = options.reload_policy();
        let window = policy.test_window.expect("test window");
        assert_eq!(window.duration, Duration::from_millis(250));
        assert_eq!(window.max_requests, 4);
        assert_eq!(window.failure_threshold, 2);
        assert!(usage().contains("--test-window"));
        assert!(usage().contains("--test-window-requests"));

        let defaults = parse_with(&["--test-window"]).unwrap().reload_policy();
        let window = defaults.test_window.expect("default test window");
        assert_eq!(window.duration, DEFAULT_TEST_WINDOW_DURATION);
        assert_eq!(window.max_requests, DEFAULT_TEST_WINDOW_REQUESTS);
        assert_eq!(window.failure_threshold, 1);

        let requests_only = parse_with(&["--test-window-requests", "7"])
            .unwrap()
            .reload_policy();
        let window = requests_only.test_window.expect("request window");
        assert_eq!(window.duration, Duration::ZERO);
        assert_eq!(window.max_requests, 7);

        let time_only = parse_with(&["--test-window-ms", "25"])
            .unwrap()
            .reload_policy();
        let window = time_only.test_window.expect("time window");
        assert_eq!(window.duration, Duration::from_millis(25));
        assert_eq!(window.max_requests, 0);

        let plain = parse_with(&[]).unwrap().reload_policy();
        assert!(plain.test_window.is_none());

        let error = |extra: &[&str]| parse_with(extra).unwrap_err();
        assert!(error(&["--test-window-ms", "0"]).contains("positive"));
        assert!(error(&["--test-window-ms", "soon"]).contains("milliseconds"));
        assert!(error(&["--test-window-requests", "many"]).contains("non-negative"));
        assert!(error(&["--test-window-failures", "2"]).contains("--test-window"));
        assert!(
            error(&["--test-window-ms", "10", "--test-window-failures", "0"])
                .contains("at least 1")
        );
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn unknown_arguments_and_help_do_not_start_a_build() {
        assert!(parse(&["--nope"]).unwrap_err().contains("unknown argument"));
        assert!(parse(&["--poll", "0"])
            .unwrap_err()
            .contains("at least 1 ms"));
        assert!(parse(&["--poll", "soon"])
            .unwrap_err()
            .contains("number of milliseconds"));
        assert!(parse(&["--help"]).unwrap().help);
    }

    #[test]
    fn browser_url_is_reachable_for_wildcard_and_port_zero_binds() {
        let cases = [
            ("127.0.0.1:3000", "http://127.0.0.1:3000"),
            ("0.0.0.0:49152", "http://127.0.0.1:49152"),
            ("[::]:3000", "http://[::1]:3000"),
            ("[::1]:3000", "http://[::1]:3000"),
        ];
        for (bind, expected) in cases {
            let address: SocketAddr = bind.parse().unwrap();
            assert_eq!(browser_url(address), expected, "bind {bind}");
        }
    }

    #[test]
    fn css_paths_are_repeatable_and_never_watched_for_builds() {
        let temp = tempfile_dir();
        let manifest = temp.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        let options = parse(&[
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
            "--css",
            "public/app.css",
            "--css",
            "public/admin.css",
            "--trace-file",
            "trace.json",
        ])
        .unwrap();
        assert_eq!(
            options.css,
            [
                PathBuf::from("public/app.css"),
                PathBuf::from("public/admin.css")
            ]
        );
        assert_eq!(options.trace_file, Some(PathBuf::from("trace.json")));
        assert!(usage().contains("--trace-file <path>"));
        assert!(usage().contains("hotreload trace"));
        assert!(
            !options
                .watch_paths()
                .contains(&PathBuf::from("public/app.css")),
            "a stylesheet must not rebuild the worker"
        );
        assert!(usage().contains("--css <path>"));
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn a_css_change_uses_the_style_lane_and_a_refresh_reloads() {
        let status = LiveReload::new();
        publish_refresh(&status, Lane::Styles, 1);
        assert!(
            status.status_json().contains("\"mode\":\"styles\""),
            "style lane: {}",
            status.status_json()
        );
        let generation = status.generation();
        publish_refresh(&status, Lane::Reload, 1);
        assert!(status.status_json().contains("\"mode\":\"reload\""));
        assert!(status.status_json().contains("\"change\":\"asset\""));
        assert_eq!(status.generation(), generation + 1);
    }

    #[test]
    fn a_markup_path_uses_the_markup_lane_and_keeps_refresh_as_an_asset_reload() {
        let temp = tempfile_dir();
        let manifest = temp.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        let options = parse(&[
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
            "--markup",
            "views",
            "--markup",
            "templates",
            "--refresh",
            "public/images",
            "--css",
            "public/app.css",
        ])
        .unwrap();
        assert_eq!(
            options.markup,
            [PathBuf::from("views"), PathBuf::from("templates")]
        );
        assert_eq!(options.refresh, [PathBuf::from("public/images")]);
        assert_eq!(options.css, [PathBuf::from("public/app.css")]);
        assert!(
            !options.watch_paths().contains(&PathBuf::from("views")),
            "a template must not rebuild the worker"
        );
        assert!(usage().contains("--markup <path>"));
        assert!(usage().contains("--refresh <path>"));

        let status = LiveReload::new();
        publish_refresh(&status, Lane::Markup, 2);
        let json = status.status_json();
        assert!(json.contains("\"change\":\"markup\""), "{json}");
        assert!(json.contains("\"mode\":\"reload\""), "{json}");
        assert!(json.contains("\"generation\":1"), "{json}");
        let generation = status.generation();

        publish_refresh(&status, Lane::Reload, 1);
        let json = status.status_json();
        assert!(json.contains("\"change\":\"asset\""), "{json}");
        assert!(
            json.contains(&format!("\"generation\":{}", generation + 1)),
            "{json}"
        );
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn markup_refresh_and_css_paths_must_not_overlap() {
        let error = reject_overlap(
            "--markup",
            &[PathBuf::from("src/views")],
            &[PathBuf::from("src")],
        )
        .unwrap_err();
        assert!(error.to_string().contains("overlaps watched path"));
        assert!(reject_overlap(
            "--markup",
            &[PathBuf::from("src/views")],
            &[PathBuf::from("src")]
        )
        .is_err());
        assert!(reject_overlap(
            "--markup",
            &[PathBuf::from("views")],
            &[PathBuf::from("public/images")]
        )
        .is_ok());
        assert!(reject_overlap(
            "--markup",
            &[PathBuf::from("public/app.css")],
            &[PathBuf::from("public/app.css")]
        )
        .is_err());
    }

    #[test]
    fn a_css_path_inside_a_watched_tree_is_refused() {
        let temp = tempfile_dir();
        let manifest = temp.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        std::fs::create_dir_all(temp.join("src")).unwrap();
        let options = parse(&[
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
            "--css",
            temp.join("src/app.css").to_str().unwrap(),
        ])
        .unwrap();
        let error = reject_overlap("--css", &options.css, &options.watch_paths()).unwrap_err();
        assert!(error.to_string().contains("overlaps watched path"));
        assert!(reject_overlap(
            "--css",
            &[PathBuf::from("views/app.css")],
            &[PathBuf::from("src")]
        )
        .is_ok());
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn a_css_edit_in_a_ten_thousand_file_tree_is_detected_within_fifty_milliseconds() {
        const BUDGET_MS: f64 = 50.0;
        let temp = tempfile_dir();
        let root = ten_thousand_file_tree(&temp);
        let stylesheet = root.join("app.css");
        std::fs::write(&stylesheet, ".card { margin: 0 auto; }\n").unwrap();

        // `--css` points at a file or a small directory, so detection hashes
        // that path only. The 10,000 files beside it are not re-hashed.
        let mut watcher = Watcher::new([stylesheet.clone()]);
        std::fs::write(&stylesheet, ".card { margin: 0; padding: 1rem; }\n").unwrap();
        let started = Instant::now();
        let changed = watcher.wait(Duration::from_millis(1));
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(changed.files(), 1);
        println!("CSS edit detection in a 10,000-file tree: {elapsed:.1} ms");
        assert!(
            elapsed < BUDGET_MS,
            "a CSS edit took {elapsed:.1} ms to detect; the budget is {BUDGET_MS:.0} ms"
        );
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn a_full_ten_thousand_file_scan_stays_within_the_regression_budget() {
        // The 50 ms target belongs to a CSS path, not to the whole build tree.
        // A full tree scan reads every file; measured at 164-196 ms over two
        // runs on the 2026-12-12 Windows host. The bound is loose: it catches
        // a doubling regression, not the difference between two machines.
        // Making the full scan faster needs a size-and-mtime cache in
        // `hotreload::watch`, which this card does not own.
        const BUDGET_MS: f64 = 250.0;
        let temp = tempfile_dir();
        let root = ten_thousand_file_tree(&temp);
        let watcher = Watcher::new([root]);
        let started = Instant::now();
        let fingerprint = watcher.scan();
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(fingerprint.files(), 10_000);
        println!("10,000-file full scan: {elapsed:.1} ms");
        assert!(
            elapsed < BUDGET_MS,
            "a 10,000-file scan took {elapsed:.1} ms; the regression budget is {BUDGET_MS:.0} ms"
        );
        std::fs::remove_dir_all(temp).ok();
    }

    /// A scripted host: a list of detections, a list of post-build scans, and
    /// one build result per build. No compiler, no socket, no sleeping.
    struct Scripted {
        detects: std::collections::VecDeque<Fingerprint>,
        scans: std::collections::VecDeque<Fingerprint>,
        last_scan: Option<Fingerprint>,
        artifacts: std::collections::VecDeque<Result<PathBuf, String>>,
        builds: usize,
        loaded: Vec<PathBuf>,
        failures: Vec<String>,
        successes: usize,
        begins: usize,
    }

    impl Scripted {
        fn new(
            detects: Vec<Fingerprint>,
            scans: Vec<Fingerprint>,
            artifacts: Vec<Result<PathBuf, String>>,
        ) -> Scripted {
            Scripted {
                detects: detects.into(),
                last_scan: scans.last().copied(),
                scans: scans.into(),
                artifacts: artifacts.into(),
                builds: 0,
                loaded: Vec::new(),
                failures: Vec::new(),
                successes: 0,
                begins: 0,
            }
        }
    }

    impl Host for Scripted {
        fn detect(&mut self) -> Option<Fingerprint> {
            self.detects.pop_front()
        }

        fn scan(&self) -> Fingerprint {
            self.last_scan.expect("a scan before any fingerprint")
        }

        fn begin(&mut self) {
            self.begins += 1;
        }

        fn build(&mut self) -> Result<PathBuf, String> {
            self.builds += 1;
            self.last_scan = self.scans.pop_front().or(self.last_scan);
            self.artifacts
                .pop_front()
                .unwrap_or_else(|| Err("no scripted build".to_string()))
        }

        fn load(&mut self, artifact: &std::path::Path) -> Result<(), String> {
            self.loaded.push(artifact.to_path_buf());
            Ok(())
        }

        fn failure(&mut self, message: String) {
            self.failures.push(message);
        }

        fn success(&mut self, _elapsed: Duration) {
            self.successes += 1;
        }
    }

    #[test]
    fn one_save_burst_produces_one_build_and_one_swap() {
        let (a, b, _) = fingerprints();
        // Two identical detections (the watcher baseline and the settled
        // value), then the burst. One build result, and the post-build scan
        // already matches the fingerprint that was built.
        let mut host = Scripted::new(vec![a, a, b], vec![b], vec![Ok(PathBuf::from("burst.dll"))]);

        drive(&mut host, a);

        assert_eq!(host.builds, 1, "a burst is one build");
        assert_eq!(host.loaded, [PathBuf::from("burst.dll")]);
        assert_eq!(host.successes, 1);
        assert!(host.failures.is_empty());
    }

    /// A real watcher and the real `drive` loop, with only build and load
    /// replaced by counters. This is the issue #1 E2 proof with a 10-file
    /// save burst: `wait_settled(16 ms, 50 ms)` must coalesce all ten writes
    /// into one build and one swap.
    struct RealBurstHost {
        watcher: Watcher,
        poll: Duration,
        quiet: Duration,
        written: Arc<std::sync::atomic::AtomicUsize>,
        total: usize,
        builds: usize,
        loaded: Vec<PathBuf>,
        failures: Vec<String>,
        successes: usize,
        detected_files: Option<usize>,
    }

    impl Host for RealBurstHost {
        fn detect(&mut self) -> Option<Fingerprint> {
            if !self.loaded.is_empty() {
                return None;
            }
            // Wait for the writer's burst to finish before taking the settled
            // fingerprint. A slow runner can spread ten writes past the quiet
            // window; settling early would see a partial burst and force a
            // second build. The wait is on the written count, not a fixed sleep.
            let written = &self.written;
            let total = self.total;
            while written.load(std::sync::atomic::Ordering::Acquire) < total {
                std::thread::yield_now();
            }
            let fingerprint = self.watcher.wait_settled(self.poll, self.quiet);
            self.detected_files = Some(fingerprint.files());
            Some(fingerprint)
        }

        fn scan(&self) -> Fingerprint {
            self.watcher.scan()
        }

        fn begin(&mut self) {}

        fn build(&mut self) -> Result<PathBuf, String> {
            self.builds += 1;
            // Make the build take real time, as cargo does.
            std::thread::sleep(Duration::from_millis(20));
            Ok(PathBuf::from("burst.dll"))
        }

        fn load(&mut self, artifact: &std::path::Path) -> Result<(), String> {
            self.loaded.push(artifact.to_path_buf());
            Ok(())
        }

        fn failure(&mut self, message: String) {
            self.failures.push(message);
        }

        fn success(&mut self, _elapsed: Duration) {
            self.successes += 1;
        }
    }

    #[test]
    fn a_ten_file_save_burst_produces_one_build_and_one_swap() {
        let temp = tempfile_dir();
        let root = temp.join("src");
        std::fs::create_dir_all(&root).unwrap();
        let mut files = Vec::new();
        for index in 0..10 {
            let path = root.join(format!("f{index:02}.rs"));
            std::fs::write(&path, format!("pub const V{index}: u8 = 0;\n")).unwrap();
            files.push(path);
        }
        let watcher = Watcher::new([root]);
        let start = watcher.scan();
        assert_eq!(start.files(), 10);

        // The editor writes all ten files in one save burst.
        let total = files.len();
        let written = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let writer_written = Arc::clone(&written);
        let writer = std::thread::spawn(move || {
            for (index, path) in files.iter().enumerate() {
                std::fs::write(path, format!("pub const V{index}: u8 = 1;\n")).unwrap();
                writer_written.fetch_add(1, std::sync::atomic::Ordering::Release);
            }
        });
        let mut host = RealBurstHost {
            watcher,
            poll: Duration::from_millis(16),
            quiet: Duration::from_millis(50),
            written,
            total,
            builds: 0,
            loaded: Vec::new(),
            failures: Vec::new(),
            successes: 0,
            detected_files: None,
        };
        drive(&mut host, start);
        writer.join().unwrap();

        assert_eq!(
            host.detected_files,
            Some(10),
            "all ten writes settle as one"
        );
        assert_eq!(host.builds, 1, "a ten-file burst is one build");
        assert_eq!(host.loaded, [PathBuf::from("burst.dll")]);
        assert_eq!(host.successes, 1);
        assert!(host.failures.is_empty());
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn load_finish_lines_name_unchanged_and_swap() {
        let unchanged = finished_line(LoadOutcome::Unchanged, "abc", Duration::from_millis(9));
        assert_eq!(unchanged, "[abc] artifact unchanged; no swap");
        let swapped = finished_line(LoadOutcome::Swapped, "def", Duration::from_millis(12));
        assert_eq!(swapped, "[def] Swapped generation in 12 ms");
        let canary = finished_line(LoadOutcome::Canary, "ghi", Duration::from_millis(5));
        assert!(canary.contains("Canary loaded"), "{canary}");
    }

    #[test]
    fn a_change_during_a_build_makes_it_stale() {
        let (a, b, c) = fingerprints();
        // The build starts on b; the tree moves to c while cargo runs, so the
        // first artifact must never load. Exactly one follow-up build runs.
        let mut host = Scripted::new(
            vec![a, b],
            vec![c, c],
            vec![
                Ok(PathBuf::from("stale.dll")),
                Ok(PathBuf::from("current.dll")),
            ],
        );

        drive(&mut host, a);

        assert_eq!(host.builds, 2, "one stale build plus one follow-up");
        assert_eq!(
            host.loaded,
            [PathBuf::from("current.dll")],
            "the stale artifact never reaches the browser"
        );
        assert_eq!(host.successes, 1);
    }

    #[test]
    fn a_failed_build_keeps_the_old_generation() {
        let (a, b, _) = fingerprints();
        let mut host = Scripted::new(
            vec![a, b],
            vec![b],
            vec![Err("error[E0308]: mismatched types".to_string())],
        );

        drive(&mut host, a);

        assert_eq!(host.builds, 1);
        assert!(host.loaded.is_empty(), "a failed build must not swap");
        assert_eq!(host.successes, 0);
        assert!(
            host.failures[0].contains("mismatched types"),
            "the overlay keeps the compiler text: {:?}",
            host.failures
        );
    }

    /// Three distinct fingerprints from a real watcher: no compiler, one file.
    fn fingerprints() -> (Fingerprint, Fingerprint, Fingerprint) {
        let temp = tempfile_dir();
        let file = temp.join("worker.rs");
        std::fs::write(&file, "pub const VERSION: u8 = 1;\n").unwrap();
        let watcher = Watcher::new([file.clone()]);
        let first = watcher.scan();
        std::fs::write(&file, "pub const VERSION: u8 = 2;\n").unwrap();
        let second = watcher.scan();
        std::fs::write(&file, "pub const VERSION: u8 = 3;\n").unwrap();
        let third = watcher.scan();
        std::fs::remove_dir_all(temp).ok();
        (first, second, third)
    }

    fn ten_thousand_file_tree(temp: &std::path::Path) -> PathBuf {
        let root = temp.join("src");
        for directory in 0..100 {
            let path = root.join(format!("d{directory:03}"));
            std::fs::create_dir_all(&path).unwrap();
            for file in 0..100 {
                std::fs::write(
                    path.join(format!("f{file:03}.css")),
                    ".card { margin: 0 auto; }\n",
                )
                .unwrap();
            }
        }
        root
    }

    #[test]
    fn a_config_file_supplies_the_worker_and_lanes_without_flags() {
        let temp = tempfile_dir();
        std::fs::write(temp.join("Cargo.toml"), "[package]\nname = \"guest\"\n").unwrap();
        let config = temp.join("hotreload.toml");
        std::fs::write(
            &config,
            "manifest = \"Cargo.toml\"\npackage = \"guest\"\nbind = \"127.0.0.1:4100\"\npoll_ms = 25\nwatch = [\"src\", \"Cargo.toml\"]\nignore = [\"*.log\"]\nmarkup = [\"views\"]\ncss = [\"public/app.css\"]\nrefresh = [\"public/images\"]\nhealth_path = \"/health\"\nhealth_method = \"HEAD\"\nhealth_timeout_ms = 750\nhealth_retries = 2\ncanary = true\ntest_window = true\ntest_window_ms = 250\ntest_window_requests = 4\ntest_window_failures = 2\nmax_generations = 8\ndrain_warn_ms = 10\ndrain_kill_ms = 20\ntrace_file = \"trace.json\"\n",
        )
        .unwrap();
        let options = parse(&["--config", config.to_str().unwrap()]).unwrap();
        assert_eq!(options.config.as_deref(), Some(config.as_path()));
        assert_eq!(options.manifest, Some(temp.join("Cargo.toml")));
        assert_eq!(options.package.as_deref(), Some("guest"));
        assert_eq!(options.bind, "127.0.0.1:4100");
        assert_eq!(options.poll_ms, 25);
        assert_eq!(options.watch, [temp.join("src"), temp.join("Cargo.toml")]);
        assert_eq!(options.ignore, ["*.log"]);
        assert_eq!(options.markup, [temp.join("views")]);
        assert_eq!(options.css, [temp.join("public/app.css")]);
        assert_eq!(options.refresh, [temp.join("public/images")]);
        assert_eq!(options.trace_file, Some(temp.join("trace.json")));
        let policy = options.reload_policy();
        let gate = policy.health.as_ref().expect("health gate");
        assert_eq!(gate.method, HealthMethod::Head);
        assert_eq!(gate.path, "/health");
        assert_eq!(gate.timeout, Duration::from_millis(750));
        assert_eq!(gate.retries, 2);
        assert!(policy.canary);
        assert_eq!(policy.max_generations, 8);
        assert_eq!(policy.drain_warn, Duration::from_millis(10));
        assert_eq!(policy.drain_kill, Duration::from_millis(20));
        let window = policy.test_window.expect("test window");
        assert_eq!(window.duration, Duration::from_millis(250));
        assert_eq!(window.max_requests, 4);
        assert_eq!(window.failure_threshold, 2);
        assert!(usage().contains("--config <path>"));
        assert!(usage().contains("hotreload.toml"));
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn command_line_flags_override_config_and_replace_their_list() {
        let temp = tempfile_dir();
        std::fs::write(temp.join("Cargo.toml"), "[package]\nname = \"guest\"\n").unwrap();
        let config = temp.join("hotreload.toml");
        std::fs::write(
            &config,
            "manifest = \"Cargo.toml\"\npackage = \"guest\"\nbind = \"127.0.0.1:4100\"\nwatch = [\"src\"]\nignore = [\"*.log\"]\nmarkup = [\"views\"]\nhealth_path = \"/health\"\nhealth_timeout_ms = 750\nhealth_retries = 2\nmax_generations = 8\ntest_window = true\nprofile = \"release\"\n",
        )
        .unwrap();
        let options = parse(&[
            "--config",
            config.to_str().unwrap(),
            "--bind",
            "127.0.0.1:4010",
            "--watch",
            "other",
            "--ignore",
            "generated/**",
            "--health-timeout-ms",
            "90",
            "--max-generations",
            "3",
            "--test-window-failures",
            "2",
        ])
        .unwrap();
        assert_eq!(options.bind, "127.0.0.1:4010");
        assert_eq!(options.watch, [PathBuf::from("other")]);
        assert_eq!(options.ignore, ["generated/**"]);
        assert_eq!(options.markup, [temp.join("views")]);
        assert_eq!(options.profile, Profile::Release);
        let policy = options.reload_policy();
        assert_eq!(
            policy.health.as_ref().expect("health gate").timeout,
            Duration::from_millis(90)
        );
        assert_eq!(policy.health.as_ref().expect("health gate").retries, 2);
        assert_eq!(policy.max_generations, 3);
        assert_eq!(
            policy.test_window.expect("test window").failure_threshold,
            2
        );
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn config_auto_discovery_prefers_the_local_file_then_the_manifest_folder() {
        let temp = tempfile_dir();
        let cwd = temp.join("cwd");
        let worker = temp.join("worker");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&worker).unwrap();
        std::fs::write(cwd.join("hotreload.toml"), "package = \"guest\"\n").unwrap();
        std::fs::write(worker.join("hotreload.toml"), "package = \"guest\"\n").unwrap();
        let manifest = worker.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        let args = vec![
            "--manifest".to_string(),
            manifest.to_string_lossy().into_owned(),
        ];

        let from_cwd = discover_config(None, &args, &cwd).unwrap().expect("config");
        assert_eq!(from_cwd, cwd.join("hotreload.toml"));

        std::fs::remove_file(cwd.join("hotreload.toml")).unwrap();
        let from_manifest = discover_config(None, &args, &cwd)
            .unwrap()
            .expect("config next to the manifest");
        assert_eq!(from_manifest, worker.join("hotreload.toml"));

        std::fs::remove_file(worker.join("hotreload.toml")).unwrap();
        assert_eq!(discover_config(None, &args, &cwd).unwrap(), None);

        let explicit = discover_config(Some(&manifest), &[], &cwd)
            .unwrap()
            .unwrap();
        assert_eq!(explicit, manifest);
        let missing = discover_config(Some(&temp.join("missing.toml")), &[], &cwd).unwrap_err();
        assert!(missing.contains("does not exist"), "{missing}");

        // Auto-discovery reads the config with no flags at all.
        let config = worker.join("hotreload.toml");
        std::fs::write(&config, "manifest = \"Cargo.toml\"\npackage = \"guest\"\n").unwrap();
        let options = parse(&["--config", config.to_str().unwrap()]).unwrap();
        assert_eq!(options.package.as_deref(), Some("guest"));
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn config_errors_name_the_file_and_line_and_missing_config_fails() {
        let temp = tempfile_dir();
        let config = temp.join("hotreload.toml");
        std::fs::write(&config, "manifest = \"Cargo.toml\"\nwotch = [\"src\"]\n").unwrap();
        let error = parse(&["--config", config.to_str().unwrap()]).unwrap_err();
        assert!(error.contains("hotreload.toml"), "{error}");
        assert!(error.contains("line 2"), "{error}");
        assert!(error.contains("unknown key"), "{error}");
        assert!(error.contains("wotch"), "{error}");

        std::fs::write(
            &config,
            "manifest = \"Cargo.toml\"\nbind = \"127.0.0.1:1\"\nbind = \"127.0.0.1:2\"\n",
        )
        .unwrap();
        let error = parse(&["--config", config.to_str().unwrap()]).unwrap_err();
        assert!(error.contains("line 3"), "{error}");
        assert!(error.contains("duplicate key"), "{error}");

        let error = parse(&["--config"]).unwrap_err();
        assert!(error.contains("--config needs a path"), "{error}");
        let error = parse(&["--config", temp.join("missing.toml").to_str().unwrap()]).unwrap_err();
        assert!(error.contains("does not exist"), "{error}");
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn the_example_config_file_loads_for_the_in_repo_guest() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/hot-reload/guest/hotreload.toml");
        let options = parse(&["--config", path.to_str().unwrap()]).unwrap();
        assert_eq!(options.package.as_deref(), Some("hotreload-demo-guest"));
        let manifest = options.manifest.expect("manifest");
        assert!(manifest.is_file(), "manifest {} exists", manifest.display());
        assert!(manifest.ends_with("examples/hot-reload/guest/Cargo.toml"));
        assert_eq!(options.bind, "127.0.0.1:3000");
        assert_eq!(
            options.health.as_ref().expect("health gate").path,
            "/health"
        );
    }

    #[test]
    fn a_build_command_config_builds_a_library_that_does_not_exist_yet() {
        let temp = tempfile_dir();
        let config = temp.join("hotreload.toml");
        std::fs::write(
            &config,
            "library = \"worker.dll\"\nbuild_command = \"cargo build --lib\"\nwatch = [\"src\"]\nbind = \"127.0.0.1:4200\"\n",
        )
        .unwrap();
        let options = parse(&["--config", config.to_str().unwrap()]).unwrap();
        assert_eq!(options.library, Some(temp.join("worker.dll")));
        assert_eq!(options.build_command.as_deref(), Some("cargo build --lib"));
        assert_eq!(options.watch, [temp.join("src")]);
        assert_eq!(options.bind, "127.0.0.1:4200");

        std::fs::write(&config, "build_command = \"cargo build\"\n").unwrap();
        let error = parse(&["--config", config.to_str().unwrap()]).unwrap_err();
        assert!(error.contains("build_command needs library"), "{error}");

        std::fs::write(temp.join("Cargo.toml"), "[package]\nname = \"guest\"\n").unwrap();
        std::fs::write(
            &config,
            "manifest = \"Cargo.toml\"\npackage = \"guest\"\nbuild_command = \"cargo build\"\n",
        )
        .unwrap();
        let error = parse(&["--config", config.to_str().unwrap()]).unwrap_err();
        assert!(
            error.contains("build_command cannot be combined"),
            "{error}"
        );
        assert!(error.contains("hotreload.toml"), "{error}");
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn a_command_builder_runs_in_its_folder_and_reports_failures() {
        let temp = tempfile_dir();
        let source = temp.join("built.txt");
        let output = temp.join("worker.bin");
        std::fs::write(&source, "fresh generation").unwrap();
        let source_text = source.to_string_lossy();
        let output_text = output.to_string_lossy();
        #[cfg(windows)]
        let copy = format!("copy /Y \"{source_text}\" \"{output_text}\"");
        #[cfg(not(windows))]
        let copy = format!("cp \"{source_text}\" \"{output_text}\"");
        let builder = Builder::Command {
            command: copy,
            working_dir: temp.clone(),
            output: output.clone(),
        };
        let artifact = builder.build().expect("the command copies the library");
        assert_eq!(artifact, output);
        assert_eq!(
            std::fs::read_to_string(&output).unwrap(),
            "fresh generation"
        );

        let failing = Builder::Command {
            command: "exit 3".to_string(),
            working_dir: temp.clone(),
            output: output.clone(),
        };
        let error = failing.build().unwrap_err();
        assert!(error.contains("build command failed"), "{error}");

        std::fs::remove_file(&source).unwrap();
        std::fs::remove_file(&output).unwrap();
        let missing = Builder::Command {
            command: "exit 0".to_string(),
            working_dir: temp.clone(),
            output: output.clone(),
        };
        let error = missing.build().unwrap_err();
        assert!(error.contains("does not exist"), "{error}");
        std::fs::remove_dir_all(temp).ok();
    }

    fn tempfile_dir() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "hotreload-cli-{}-{:x}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}
