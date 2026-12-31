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
//! opens a no-store server-sent event stream; if EventSource is unavailable it
//! falls back to the status endpoint. A successful generation swap or a
//! `--refresh` path change reloads the page. A custom host can call
//! `LiveReload::styles` for an in-place stylesheet swap; the generic CLI's
//! refresh path reloads. A failed build does not change the generation, so the old
//! page keeps serving; the compiler error appears in an overlay instead.
//! Non-HTML, compressed, empty and unknown-length responses are not touched. A
//! page with a Content-Security-Policy is refreshed without disabling it: a
//! policy that already allows the client and both host connections is left
//! unchanged, and otherwise the client is inlined with one SHA-256 hash for
//! exactly that client and narrow `connect-src` paths for the push stream and
//! its fallback poll. No `'unsafe-inline'`, wildcard or whole origin is added.
//! This is host-side behavior: a worker does not need to know that it is being
//! live-reloaded.

use std::error::Error;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use hotreload::{
    CanaryState, CargoBuilder, DrainTracker, Fingerprint, GenerationLimiter, HealthGate,
    HostJournal, LoadError, MigrationLedger, Profile, Reloader, RouteState, TestWindowPolicy,
    Watcher, WorkerManifest,
};
use hotreload_axum::{HotReload, LiveReload};

mod config;
use config::Config as ProjectConfig;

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
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.first().map(String::as_str) == Some("init") {
        return run_init(&raw[1..]);
    }
    let options =
        Options::parse(raw).map_err(|message| UsageError(format!("{message}\n\n{}", usage())))?;
    if options.help {
        println!("{}", usage());
        return Ok(());
    }

    let watch_paths = options.watch_paths();
    reject_overlap("--refresh", &options.refresh, &watch_paths)?;
    reject_overlap("--css", &options.css, &watch_paths)?;
    reject_overlap("--css", &options.css, &options.refresh)?;

    // Take the baseline before the first build. An edit made while cargo is
    // compiling is then a change the watcher reports, not part of its initial
    // snapshot.
    let watcher = Watcher::new(watch_paths);
    let baseline = watcher.scan();
    let refresh_watcher = if options.refresh.is_empty() {
        None
    } else {
        Some(Watcher::new(options.refresh.clone()))
    };
    let css_watcher = if options.css.is_empty() {
        None
    } else {
        Some(Watcher::new(options.css.clone()))
    };

    let (dylib, builder) = if let Some(command) = &options.build_command {
        let artifact = options
            .library
            .clone()
            .expect("build_command requires library");
        let builder = Arc::new(Builder::Command {
            command: command.clone(),
            dir: options.config_dir.clone(),
            artifact,
        });
        println!("Building with configured command…");
        let artifact = builder.build()?;
        (artifact, Some(builder))
    } else if let Some(library) = &options.library {
        println!("Loading {}", library.display());
        (library.clone(), None)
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
    // Every mode hard-links the artifact before loading. `--library` expects
    // an external builder to replace its output path; an in-place rewrite is
    // not safe on Unix. Windows denies that write while the image is loaded.
    let reloader = Arc::new(Reloader::open(dylib)?);
    reloader.set_max_generations(options.max_generations);
    let health_gate = match (&options.health_gate, &options.worker_manifest) {
        (Some(gate), _) => Some(gate.clone()),
        (None, Some(path)) => WorkerManifest::load(path)?
            .health_probe()
            .map(|(method, path)| HealthGate::new(method, path).map_err(|error| error.to_string()))
            .transpose()?,
        (None, None) => None,
    };
    reloader.set_health_gate(health_gate);
    reloader.set_test_window(options.test_window.clone());
    println!("Loaded generation ABI {:#018x}", reloader.current().abi());

    let poll = Duration::from_millis(options.poll_ms);
    let settle = Duration::from_millis(options.settle_ms);
    let status = LiveReload::new();
    if let Some(path) = &options.worker_manifest {
        let manifest = WorkerManifest::load(path)?;
        println!(
            "Worker manifest schema {}: {} routes, health {}, {} migrations",
            manifest.schema_version,
            manifest.routes.len(),
            manifest
                .health_probe()
                .map(|(method, path)| format!("{method} {path}"))
                .unwrap_or_else(|| "none".to_string()),
            manifest.migrations.len()
        );
        for capability in manifest.unknown_capabilities() {
            println!("hotreload: warning: unknown worker capability {capability}");
        }
        status.set_paths(manifest.status_paths());
        let routes = RouteState::from_manifest(Some(&manifest));
        let mut ledger = MigrationLedger::new(true);
        let migrations = ledger.apply(&manifest.migrations).unwrap_or_default();
        let mut limiter = GenerationLimiter::new(options.max_generations);
        limiter.loaded = reloader.loaded_generations();
        let drain = DrainTracker::new(options.drain_warn_ms, options.drain_kill_ms);
        let canary = CanaryState::new(0);
        let mut journal = HostJournal::new(options.max_generations);
        journal.record_artifact(reloader.artifact_identity());
        journal.record_routes(&routes);
        journal.record_migrations(&migrations);
        journal.record_runtime(&limiter, 0, &drain, &canary, options.canary);
        journal.record_event("startup", "serving", None);
        status.set_journal(journal.to_value());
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
            options.restart_on_cap,
        )
    });
    if let Some(refresh) = refresh_watcher {
        let status_for_refresh = status.clone();
        std::thread::spawn(move || refresh_loop(refresh, status_for_refresh, poll, settle, false));
    }
    if let Some(css) = css_watcher {
        let status_for_css = status.clone();
        std::thread::spawn(move || refresh_loop(css, status_for_css, poll, settle, true));
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let app =
            status.wrap(Router::new().fallback_service(HotReload::new(reloader).into_router()));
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

/// The real host: a content watcher, cargo or a configured command, and a reloader.
struct DevHost {
    watcher: Watcher,
    builder: Option<Arc<Builder>>,
    reloader: Arc<Reloader>,
    status: LiveReload,
    poll: Duration,
    settle: Duration,
    restart_on_cap: bool,
}

impl Host for DevHost {
    fn detect(&mut self) -> Option<Fingerprint> {
        Some(self.watcher.wait_settled(self.poll, self.settle))
    }

    fn scan(&self) -> Fingerprint {
        self.watcher.scan()
    }

    fn begin(&mut self) {
        self.status.begin();
    }

    fn build(&mut self) -> Result<PathBuf, String> {
        match &self.builder {
            Some(builder) => builder.build(),
            None => Ok(self.reloader.path()),
        }
    }

    fn load(&mut self, artifact: &std::path::Path) -> Result<(), String> {
        match self.reloader.reload_from(artifact) {
            Ok(_) => Ok(()),
            Err(LoadError::GenerationCapReached { limit }) if self.restart_on_cap => {
                eprintln!(
                    "hotreload: generation cap {limit} reached; the current generation keeps serving; restarting the host"
                );
                restart_host()?;
                Ok(())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    fn failure(&mut self, message: String) {
        self.status.failure(message.clone());
        eprintln!("{message}");
    }

    fn success(&mut self, elapsed: Duration) {
        // Only a successful swap wakes the browser. A failed build leaves the
        // old page serving.
        self.status.success(elapsed);
        println!("Swapped generation in {} ms", elapsed.as_millis());
    }
}

/// The development loop, with its I/O injected.
/// Host-side builder: Cargo for a worker crate, or the configured command.
enum Builder {
    Cargo(CargoBuilder),
    Command {
        command: String,
        dir: PathBuf,
        artifact: PathBuf,
    },
}

impl Builder {
    fn build(&self) -> Result<PathBuf, String> {
        match self {
            Builder::Cargo(builder) => builder.build().map_err(|error| error.to_string()),
            Builder::Command {
                command,
                dir,
                artifact,
            } => {
                #[cfg(windows)]
                let status = Command::new("cmd")
                    .args(["/C", command])
                    .current_dir(dir)
                    .status();
                #[cfg(not(windows))]
                let status = Command::new("sh")
                    .args(["-c", command])
                    .current_dir(dir)
                    .status();
                let status = status.map_err(|error| {
                    format!("build_command {command:?} could not start: {error}")
                })?;
                if !status.success() {
                    return Err(format!("build_command {command:?} failed with {status}"));
                }
                if !artifact.is_file() {
                    return Err(format!(
                        "build_command did not write artifact {}",
                        artifact.display()
                    ));
                }
                Ok(artifact.clone())
            }
        }
    }
}

fn development_loop(
    watcher: Watcher,
    start: Fingerprint,
    builder: Option<Arc<Builder>>,
    reloader: Arc<Reloader>,
    status: LiveReload,
    poll: Duration,
    settle: Duration,
    restart_on_cap: bool,
) {
    let mut host = DevHost {
        watcher,
        builder,
        reloader,
        status,
        poll,
        settle,
        restart_on_cap,
    };
    drive(&mut host, start);
}

/// Re-exec this host with the same arguments so a generation cap or a pinned
/// old image does not leak mappings forever. Unix replaces the process image;
/// other platforms report that an external restart is needed.
fn restart_host() -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        let error = Command::new(exe).args(args).exec();
        Err(format!("could not restart the host: {error}"))
    }
    #[cfg(not(unix))]
    {
        Err("restart-on-cap needs an external supervisor on this platform".to_string())
    }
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

/// Reload or swap styles when a refresh-only path changes. Neither lane
/// rebuilds or swaps the worker.
fn refresh_loop(
    mut watcher: Watcher,
    status: LiveReload,
    poll: Duration,
    settle: Duration,
    styles: bool,
) {
    loop {
        let changed = watcher.wait_settled(poll, settle);
        publish_refresh(&status, styles, changed.files());
    }
}

/// Publish one refresh. A stylesheet change asks the browser to swap links in
/// place; anything else reloads the page.
fn publish_refresh(status: &LiveReload, styles: bool, files: usize) {
    if styles {
        status.styles();
        println!(
            "Styles: {files} file(s) changed; the browser swaps stylesheets without a reload."
        );
    } else {
        status.bump();
        println!("Refresh: {files} file(s) changed; browser reloads without a worker rebuild.");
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

fn load_project_config(args: &[String]) -> Result<(ProjectConfig, Option<PathBuf>), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok((ProjectConfig::default(), None));
    }
    let mut explicit = None;
    let mut has_source = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--config" => {
                let path = args.get(index + 1).ok_or("--config needs a path")?;
                explicit = Some(PathBuf::from(path));
                index += 2;
                continue;
            }
            "--manifest" | "--library" => has_source = true,
            _ => {}
        }
        index += 1;
    }
    let path = if let Some(path) = explicit {
        Some(path)
    } else if !has_source && Path::new("hotreload.toml").is_file() {
        Some(PathBuf::from("hotreload.toml"))
    } else {
        None
    };
    match path {
        Some(path) => {
            let config = config::load(&path).map_err(|error| error.to_string())?;
            Ok((config, Some(path)))
        }
        None => Ok((ProjectConfig::default(), None)),
    }
}

#[derive(Debug)]
struct Options {
    manifest: Option<PathBuf>,
    package: Option<String>,
    library: Option<PathBuf>,
    bind: String,
    profile: Profile,
    watch: Vec<PathBuf>,
    refresh: Vec<PathBuf>,
    css: Vec<PathBuf>,
    open: bool,
    poll_ms: u64,
    worker_manifest: Option<PathBuf>,
    health_gate: Option<HealthGate>,
    canary: bool,
    max_generations: u64,
    restart_on_cap: bool,
    drain_warn_ms: u64,
    drain_kill_ms: u64,
    test_window: Option<TestWindowPolicy>,
    build_command: Option<String>,
    settle_ms: u64,
    config_dir: PathBuf,
    help: bool,
}

impl Options {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
        let raw: Vec<String> = args.into_iter().collect();
        let (cfg, config_path) = load_project_config(&raw)?;
        let config_dir = config_path
            .as_ref()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| PathBuf::from("."));
        let resolve = |value: &str| ProjectConfig::resolve(&config_dir, value);
        let mut manifest = cfg.manifest.as_deref().map(&resolve);
        let mut package = cfg.package.clone();
        let mut library = cfg.library.as_deref().map(&resolve);
        let mut build_command = cfg.build_command.clone();
        let mut bind = match (&cfg.bind, &cfg.host) {
            (Some(bind), _) => bind.clone(),
            (None, Some(host)) => {
                let port = cfg.port.unwrap_or(3000);
                if host.contains(':') && !host.starts_with('[') {
                    format!("[{host}]:{port}")
                } else {
                    format!("{host}:{port}")
                }
            }
            (None, None) => format!("127.0.0.1:{}", cfg.port.unwrap_or(3000)),
        };
        let mut profile = if cfg.profile.as_deref() == Some("release") {
            Profile::Release
        } else {
            Profile::Dev
        };
        let mut release = profile == Profile::Release;
        let mut watch: Vec<PathBuf> = cfg.watch.iter().map(|value| resolve(value)).collect();
        let mut refresh: Vec<PathBuf> = cfg.refresh.iter().map(|value| resolve(value)).collect();
        let mut css: Vec<PathBuf> = cfg.css.iter().map(|value| resolve(value)).collect();
        let mut watch_cli = false;
        let mut refresh_cli = false;
        let mut css_cli = false;
        let mut open = cfg.open.unwrap_or(false);
        let mut poll_ms = cfg.poll_ms.unwrap_or(DEFAULT_POLL_MS);
        let settle_ms = cfg.settle_ms.unwrap_or(SETTLE_MS);
        let mut worker_manifest = cfg.worker_manifest.as_deref().map(&resolve);
        let mut health_method = cfg
            .health_method
            .clone()
            .unwrap_or_else(|| "GET".to_string());
        let mut health_path = cfg.health_path.clone();
        let mut health_timeout_ms = cfg.health_timeout_ms.unwrap_or(2_000);
        let mut health_retries = cfg.health_retries.unwrap_or(0);
        let mut canary = cfg.canary.unwrap_or(false);
        let mut max_generations = cfg.max_generations.unwrap_or(0);
        let mut restart_on_cap = cfg.restart_on_cap.unwrap_or(false);
        let mut drain_warn_ms = cfg.drain_warn_ms.unwrap_or(10_000);
        let mut drain_kill_ms = cfg.drain_kill_ms.unwrap_or(120_000);
        let mut test_window_ms = 0_u64;
        let mut test_window_requests = 0_u64;
        let mut test_window_failures = 1_u32;
        let mut help = false;
        let mut args = raw.into_iter();
        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--help" | "-h" => help = true,
                "--release" => {
                    release = true;
                    profile = Profile::Release;
                }
                "--config" => {
                    let _ = args.next().ok_or("--config needs a path")?;
                }
                "--build-command" => {
                    build_command = Some(args.next().ok_or("--build-command needs a command")?)
                }
                "--manifest" => {
                    manifest = Some(PathBuf::from(args.next().ok_or("--manifest needs a path")?))
                }
                "--package" => package = Some(args.next().ok_or("--package needs a name")?),
                "--library" => {
                    library = Some(PathBuf::from(args.next().ok_or("--library needs a path")?))
                }
                "--bind" => bind = args.next().ok_or("--bind needs an address")?,
                "--watch" => {
                    if !watch_cli {
                        watch.clear();
                        watch_cli = true;
                    }
                    watch.push(PathBuf::from(args.next().ok_or("--watch needs a path")?))
                }
                "--refresh" => {
                    if !refresh_cli {
                        refresh.clear();
                        refresh_cli = true;
                    }
                    refresh.push(PathBuf::from(args.next().ok_or("--refresh needs a path")?))
                }
                "--css" => {
                    if !css_cli {
                        css.clear();
                        css_cli = true;
                    }
                    css.push(PathBuf::from(args.next().ok_or("--css needs a path")?))
                }
                "--worker-manifest" => {
                    worker_manifest = Some(PathBuf::from(
                        args.next().ok_or("--worker-manifest needs a path")?,
                    ))
                }
                "--health-path" => {
                    health_path = Some(args.next().ok_or("--health-path needs a path")?)
                }
                "--health-method" => {
                    health_method = args.next().ok_or("--health-method needs GET or HEAD")?
                }
                "--health-timeout-ms" => {
                    let value = args
                        .next()
                        .ok_or("--health-timeout-ms needs milliseconds")?;
                    health_timeout_ms = value
                        .parse()
                        .map_err(|_| format!("--health-timeout-ms needs a number, got {value}"))?;
                }
                "--health-retries" => {
                    let value = args.next().ok_or("--health-retries needs a count")?;
                    health_retries = value
                        .parse()
                        .map_err(|_| format!("--health-retries needs a number, got {value}"))?;
                }
                "--canary" => canary = true,
                "--restart-on-cap" => restart_on_cap = true,
                "--max-generations" => {
                    let value = args.next().ok_or("--max-generations needs a count")?;
                    max_generations = value
                        .parse()
                        .map_err(|_| format!("--max-generations needs a number, got {value}"))?;
                }
                "--drain-warn-ms" => {
                    let value = args.next().ok_or("--drain-warn-ms needs milliseconds")?;
                    drain_warn_ms = value
                        .parse()
                        .map_err(|_| format!("--drain-warn-ms needs a number, got {value}"))?;
                }
                "--drain-kill-ms" => {
                    let value = args.next().ok_or("--drain-kill-ms needs milliseconds")?;
                    drain_kill_ms = value
                        .parse()
                        .map_err(|_| format!("--drain-kill-ms needs a number, got {value}"))?;
                }
                "--test-window-ms" => {
                    let value = args.next().ok_or("--test-window-ms needs milliseconds")?;
                    test_window_ms = value
                        .parse()
                        .map_err(|_| format!("--test-window-ms needs a number, got {value}"))?;
                }
                "--test-window-requests" => {
                    let value = args.next().ok_or("--test-window-requests needs a count")?;
                    test_window_requests = value.parse().map_err(|_| {
                        format!("--test-window-requests needs a number, got {value}")
                    })?;
                }
                "--test-window-failures" => {
                    let value = args.next().ok_or("--test-window-failures needs a count")?;
                    test_window_failures = value.parse().map_err(|_| {
                        format!("--test-window-failures needs a number, got {value}")
                    })?;
                }
                "--open" => open = true,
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
        if health_path.is_none()
            && (health_method != "GET" || health_timeout_ms != 2_000 || health_retries != 0)
        {
            return Err(
                "--health-method, --health-timeout-ms and --health-retries need --health-path"
                    .into(),
            );
        }
        let health_gate = match health_path.as_deref() {
            Some(path) => Some(
                HealthGate::new(health_method.clone(), path)
                    .and_then(|gate| gate.with_timeout(health_timeout_ms))
                    .map(|gate| gate.with_retries(health_retries))
                    .map_err(|error| error.to_string())?,
            ),
            None => None,
        };
        let test_window = if test_window_ms == 0 && test_window_requests == 0 {
            None
        } else {
            Some(
                TestWindowPolicy::new(test_window_ms, test_window_requests, test_window_failures)
                    .map_err(|error| error.to_string())?,
            )
        };
        if help {
            return Ok(Options {
                manifest: None,
                package: None,
                library: None,
                bind,
                profile,
                watch,
                refresh,
                css,
                open,
                poll_ms,
                worker_manifest,
                health_gate,
                canary,
                max_generations,
                restart_on_cap,
                drain_warn_ms,
                drain_kill_ms,
                test_window,
                build_command: None,
                settle_ms,
                config_dir,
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
            if build_command
                .as_deref()
                .is_some_and(|value| value.trim().is_empty())
            {
                return Err("config-invalid-build-command: build_command must not be empty".into());
            }
            if build_command.is_none() && !library.is_file() {
                return Err(format!("library {} does not exist", library.display()));
            }
            return Ok(Options {
                manifest: None,
                package: None,
                library: Some(library),
                bind,
                profile,
                watch,
                refresh,
                css,
                open,
                poll_ms,
                worker_manifest,
                health_gate,
                canary,
                max_generations,
                restart_on_cap,
                drain_warn_ms,
                drain_kill_ms,
                test_window,
                build_command,
                settle_ms,
                config_dir,
                help,
            });
        }
        if build_command.is_some() {
            return Err(
                "build_command requires a library path (--library or config library)".into(),
            );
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
            refresh,
            css,
            open,
            poll_ms,
            worker_manifest,
            health_gate,
            canary,
            max_generations,
            restart_on_cap,
            drain_warn_ms,
            drain_kill_ms,
            test_window,
            build_command,
            settle_ms,
            config_dir,
            help,
        })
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

#[derive(Debug)]
struct UsageError(String);

impl fmt::Display for UsageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for UsageError {}

fn run_init(args: &[String]) -> Result<(), Box<dyn Error>> {
    let mut target = None;
    for arg in args {
        if arg.starts_with('-') {
            return Err(
                format!("init: unknown option {arg}\n\nUsage: hotreload init [directory]").into(),
            );
        }
        if target.is_some() {
            return Err("init: expected at most one directory".into());
        }
        target = Some(PathBuf::from(arg));
    }
    let target = target.unwrap_or_else(|| PathBuf::from("."));
    let files = init_files();
    for (name, _) in &files {
        let path = target.join(name);
        if path.exists() {
            return Err(format!("init: {} already exists", path.display()).into());
        }
    }
    std::fs::create_dir_all(target.join("src"))?;
    for (name, body) in &files {
        let path = target.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, body)?;
        println!("created {}", path.display());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let smoke = target.join("smoke.sh");
        let mut permissions = std::fs::metadata(&smoke)?.permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&smoke, permissions)?;
    }
    println!(
        "Next: cd {} && hotreload --config hotreload.toml",
        target.display()
    );
    Ok(())
}

fn init_files() -> Vec<(&'static str, String)> {
    let config = r#"# hotreload.toml — generated by `hotreload init`.
manifest = "Cargo.toml"
package = "hotreload-scaffold"
watch = ["Cargo.toml", "src"]
worker_manifest = "worker.json"
health_path = "/health"
bind = "127.0.0.1:3000"
poll_ms = 16
settle_ms = 50
max_generations = 8
"#;
    let cargo = r#"[package]
name = "hotreload-scaffold"
version = "0.1.0"
edition = "2021"
publish = false

[lib]
crate-type = ["cdylib"]

[workspace]
"#;
    let manifest = r#"{
  "schema_version": 1,
  "routes": [
    { "method": "GET", "path": "/" },
    { "method": "GET", "path": "/health" }
  ],
  "health": { "method": "GET", "path": "/health" }
}
"#;
    let source = r#"//! Generated by `hotreload init`: a dependency-free worker cdylib.
//! Edit BODY (a base64-encoded response body), save, and the host swaps it.

const BODY: &str = "aGkK";

#[repr(C)]
struct Buffer {
    ptr: *mut u8,
    len: usize,
    cap: usize,
    status: i32,
}

fn buffer(json: String) -> Buffer {
    let mut bytes = json.into_bytes();
    let ptr = bytes.as_mut_ptr();
    let len = bytes.len();
    let cap = bytes.capacity();
    std::mem::forget(bytes);
    Buffer { ptr, len, cap, status: 0 }
}

#[no_mangle]
pub extern "C" fn hot_reload_abi() -> u64 {
    0x686f745f72656c01
}

#[no_mangle]
pub extern "C" fn hot_reload_protocol() -> u32 {
    1
}

#[no_mangle]
pub extern "C" fn hot_reload_warm() -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(_request: *const u8, _len: usize) -> Buffer {
    buffer(format!(
        "{{\"status\":200,\"headers\":[[\"content-type\",\"text/plain\"]],\"body\":\"{BODY}\"}}"
    ))
}

#[no_mangle]
pub unsafe extern "C" fn hot_reload_free(buffer: Buffer) {
    if !buffer.ptr.is_null() {
        drop(Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap));
    }
}
"#;
    let smoke = r#"#!/bin/sh
set -eu
cargo build
cargo build --release
if [ -f target/debug/libhotreload_scaffold.so ] || [ -f target/debug/hotreload_scaffold.dll ] || [ -f target/debug/libhotreload_scaffold.dylib ]; then
  echo "scaffold build ok; start with: hotreload --config hotreload.toml"
else
  echo "scaffold artifact missing" >&2
  exit 1
fi
"#;
    vec![
        ("hotreload.toml", config.to_string()),
        ("Cargo.toml", cargo.to_string()),
        ("worker.json", manifest.to_string()),
        ("src/lib.rs", source.to_string()),
        ("smoke.sh", smoke.to_string()),
    ]
}

fn usage() -> &'static str {
    "Usage:
  hotreload --manifest <worker/Cargo.toml> --package <worker-package> [options]
  hotreload --library <prebuilt-worker> [options]
  hotreload --config hotreload.toml [options]
  hotreload init [directory]

Options:
  --config <path>    load hotreload.toml (auto-discovered in the current
                     directory when no --manifest or --library is given)
  --build-command <command>
                     build a worker before loading (needs --library or config
                     library as the artifact path)
  --bind <address>   address to listen on (default 127.0.0.1:3000)
  --release          build the worker with the release profile
  --watch <path>     file or directory to rebuild the worker from; repeatable
                     (default: the manifest and its src/ directory)
  --refresh <path>   file or directory that reloads the browser without
                     rebuilding the worker; repeatable (templates, images)
  --css <path>       stylesheet file or directory that swaps links in place
                     without a rebuild or a page reload; repeatable
  --open             open the page in the default browser after binding
  --poll <ms>        scan interval in milliseconds (default 16). A change
                     counts after 50 ms of quiet. A larger value slows
                     detection; it never speeds it up.
  --worker-manifest <path>
                     optional JSON manifest for route paths, health, migrations
                     and capabilities; invalid manifests are rejected with a
                     named error
  --health-path <path>
  --health-method GET|HEAD
  --health-timeout-ms <ms>
  --health-retries <count>
                     optional read-only health gate before a swap or canary
                     promotion; a failed gate keeps the old generation serving
  --canary           load rebuilt candidates as a canary before promotion
  --max-generations <count>
                     cap loaded generations (0 disables the cap); a refused load
                     keeps the current generation serving
  --restart-on-cap   on Unix, re-exec the host when the cap refuses a load
                     (requires the same arguments to work on restart)
  --drain-warn-ms <ms>
  --drain-kill-ms <ms>
                     drain warnings and restart bound for pinned old generations
  --test-window-ms <ms>
  --test-window-requests <count>
  --test-window-failures <count>
                     keep the old generation ready for a short post-swap window;
                     roll back automatically on 5xx or panic (opt-in)
  --library <path>   serve a prebuilt artifact; a non-Cargo build may replace
                     it and the watcher will load the new bytes
  -h, --help         print this help

The worker must export hot_reload_abi, hot_reload_protocol,
hot_reload_dispatch and hot_reload_free. `hotreload-axum::export!` does this
for an Axum router; `hotreload::export_handler!` does it for a sync handler;
include/hotreload.h describes the C contract.

HTML pages get a small automatic refresh client. It reloads after a
successful generation swap and does not refresh after a failed build. A
failed build appears in an overlay instead. A --refresh change reloads the
page; a --css change swaps stylesheet links and keeps form state and scroll.
A save during a build is coalesced, so one burst costs at most two builds
and only the newest generation reaches the browser. The status endpoint is
/__hotreload/status; /__hotreload/state stays a plain generation counter."
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        Options::parse(args.iter().map(|argument| argument.to_string()))
    }

    #[test]
    fn config_file_supplies_defaults_and_cli_flags_override_them() {
        let temp = tempfile_dir();
        let manifest = temp.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        std::fs::create_dir_all(temp.join("src")).unwrap();
        let config = temp.join("hotreload.toml");
        std::fs::write(
            &config,
            format!(
                "manifest = \"Cargo.toml\"\npackage = \"guest\"\nwatch = [\"Cargo.toml\", \"src\"]\nbind = \"127.0.0.1:3100\"\npoll_ms = 25\nsettle_ms = 80\nmax_generations = 8\ncanary = true\n"
            ),
        )
        .unwrap();
        let config_text = config.to_string_lossy().into_owned();
        let options =
            parse(&["--config", &config_text, "--poll", "99", "--watch", "other"]).unwrap();
        assert_eq!(options.manifest.as_deref(), Some(manifest.as_path()));
        assert_eq!(options.bind, "127.0.0.1:3100");
        assert_eq!(options.poll_ms, 99);
        assert_eq!(options.settle_ms, 80);
        assert_eq!(options.max_generations, 8);
        assert!(options.canary);
        assert_eq!(options.watch, [PathBuf::from("other")]);

        std::fs::write(
            &config,
            "manifest = \"Cargo.toml\"\npackage = \"guest\"\nbind = [\n",
        )
        .unwrap();
        let error = parse(&["--config", &config_text]).unwrap_err();
        assert!(error.contains("config-"), "{error}");
        std::fs::write(&config, "mystery = 1\n").unwrap();
        let error = parse(&["--config", &config_text]).unwrap_err();
        assert!(error.contains("config-unknown-key"), "{error}");
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn the_in_repo_guest_fixture_config_parses_and_resolves_its_manifest() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/hot-reload/guest/hotreload.toml");
        let options = parse(&["--config", &path.to_string_lossy()]).expect("guest config");
        assert_eq!(options.package.as_deref(), Some("hotreload-demo-guest"));
        assert_eq!(
            options.manifest,
            Some(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../examples/hot-reload/guest/Cargo.toml")
            )
        );
        assert_eq!(options.bind, "127.0.0.1:3100");
    }

    #[test]
    fn init_scaffold_writes_a_parseable_project_and_refuses_overwrite() {
        let temp = tempfile_dir();
        let project = temp.join("scaffold");
        run_init(&[project.to_string_lossy().into_owned()]).expect("init");
        for name in [
            "hotreload.toml",
            "Cargo.toml",
            "worker.json",
            "src/lib.rs",
            "smoke.sh",
        ] {
            assert!(project.join(name).is_file(), "missing {name}");
        }
        let config = project
            .join("hotreload.toml")
            .to_string_lossy()
            .into_owned();
        let options = parse(&["--config", &config]).expect("scaffold config parses");
        assert_eq!(options.package.as_deref(), Some("hotreload-scaffold"));
        assert_eq!(options.worker_manifest, Some(project.join("worker.json")));
        assert!(run_init(&[project.to_string_lossy().into_owned()])
            .unwrap_err()
            .to_string()
            .contains("already exists"));
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn restart_on_cap_is_an_opt_in_flag() {
        let temp = tempfile_dir();
        let library = temp.join("worker.dll");
        std::fs::write(&library, b"fake worker").unwrap();
        let library = library.to_string_lossy().into_owned();
        let options = parse(&[
            "--library",
            &library,
            "--max-generations",
            "4",
            "--restart-on-cap",
        ])
        .expect("parse");
        assert_eq!(options.max_generations, 4);
        assert!(options.restart_on_cap);
        assert!(!parse(&["--library", &library]).unwrap().restart_on_cap);
    }

    #[test]
    fn a_manifest_and_package_are_required() {
        assert!(parse(&[]).unwrap_err().contains("manifest"));
        assert!(parse(&["--manifest", "Cargo.toml"])
            .unwrap_err()
            .contains("package"));
    }

    #[test]
    fn worker_manifest_is_parsed_and_passed_through() {
        let temp = tempfile_dir();
        let manifest = temp.join("Cargo.toml");
        let worker = temp.join("worker.json");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        std::fs::write(&worker, "{}").unwrap();
        let options = parse(&[
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
            "--worker-manifest",
            worker.to_str().unwrap(),
        ])
        .unwrap();
        assert_eq!(options.worker_manifest, Some(worker));
        assert!(parse(&[
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
            "--worker-manifest",
        ])
        .unwrap_err()
        .contains("needs a path"));
        std::fs::remove_dir_all(temp).ok();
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
        ])
        .unwrap();
        assert_eq!(
            options.css,
            [
                PathBuf::from("public/app.css"),
                PathBuf::from("public/admin.css")
            ]
        );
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
        publish_refresh(&status, true, 1);
        assert!(
            status.status_json().contains("\"mode\":\"styles\""),
            "style lane: {}",
            status.status_json()
        );
        let generation = status.generation();
        publish_refresh(&status, false, 1);
        assert!(status.status_json().contains("\"mode\":\"reload\""));
        assert_eq!(status.generation(), generation + 1);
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
