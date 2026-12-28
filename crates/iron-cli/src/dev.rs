//! `iron dev`: rebuild and restart the application when Rust changes.
//!
//! Rails' development server reloads application code between requests; Rust
//! is compiled ahead of time, so the nearest honest thing is a watcher that
//! rebuilds and restarts the process. Templates keep the framework's own hot
//! reloading: a change under `views/` is noticed and reported, but it does not
//! restart the server.
//!
//! ## What is watched
//!
//! * `src/**/*.rs` — a restart.
//! * `routes.iron` — not a restart: the route data file is parsed and swapped
//!   into the live route table without compiling. A bad file is rejected and
//!   the previous routes keep serving.
//! * `Cargo.toml` — a restart, because a dependency or feature changed.
//! * `config/**` — a restart, because settings are read at boot.
//! * `.env` — a restart. Its values are loaded into the child's environment,
//!   so a changed `IRON_DATABASE` reaches `Config::from_env` after the restart.
//!   A variable already set in the parent environment wins over the file, as
//!   it does with a conventional dotenv loader. Laravel Rust watches its
//!   environment file for the same reason.
//! * `views/**` — not a restart: `iron::view::ViewEngine` re-reads a template
//!   when it changes. With `--refresh`, a view change is sent as a markup
//!   notice scoped to the URL paths whose GET route renders that view; a view
//!   plus stylesheet change in one scan is one `markup-style` generation.
//! * `public/**` — not a restart. A stylesheet change is sent as a style
//!   refresh, so an open page swaps styles in place; any other file is served
//!   from disk and a page reload shows it. The proxy sends `no-store` for HTML
//!   and public files, so a reload never runs stale code.
//! * `core/**` — a core sync (see [`crate::core`]). `core/app.up` wins over a
//!   changed view; one changed view is used as the input. The sync rewrites
//!   `src/generated_core.rs` and `src/routes.rs` only when the tree changed, and
//!   the normal Rust restart below then rebuilds the app. A comment-only edit
//!   changes the revision but not the runtime, so the child keeps serving.
//!
//! ## Browser refresh
//!
//! `iron dev --refresh` starts the loopback proxy in [`refresh`]. It forwards
//! each request to the child and adds the same live-refresh client as
//! `hotreload-axum::LiveReload`: a template edit patches changed markup in place
//! (keeping script state) and unaffected pages skip the HTML fetch, a stylesheet
//! edit swaps styles in place, a template plus stylesheet edit swaps links and
//! patches markup in one generation, a public asset edit reloads the page, and
//! a Rust edit reloads it after the new child is running. A full reload reports
//! its reason code to the host and the watcher logs it. The old child keeps serving while the new one builds and starts
//! on a fresh loopback port; the proxy moves new requests only after the new
//! child answers. A failed build leaves the old child serving and shows the
//! compiler error in the overlay instead.
//!
//! The app is started with `HOST=127.0.0.1` and a private `PORT`; the proxy
//! listens on the app's normal public address. Only the proxy injects HTML.
//! Without `--refresh`, `iron dev` starts no proxy and changes no response. The
//! application itself never imports a live-reload hook, so production keeps
//! the exact response path it had before. Plain `iron dev` still builds before
//! stopping the old child and keeps it on a failed build, but a successful swap
//! must stop the old child before the new one can bind the same port; the
//! zero-gap old-generation promise belongs to the `--refresh` proxy path.
//!
//! ## Read-only MCP bridge
//!
//! Every `iron dev` run also starts a loopback-only MCP bridge on `127.0.0.1`
//! (see [`mcp`] and `DEV_MCP.md`). It reads live reload status, build and
//! runtime errors, the core state, the request trace ring, routes and route
//! checks. It never
//! uses the application's public bind address and has no write tools.
//! `IRON_MCP_PORT` overrides its port; the default is the application port + 1.
//!
//! ## Process handling
//!
//! The application is built with `cargo build` and then run as the *direct*
//! child, not through `cargo run`. Stopping it therefore kills the application
//! itself instead of the cargo wrapper, which would otherwise leave the app
//! listening on its port with no parent. The standard library has no signal
//! handler: on Ctrl+C the child shares the console (and, on Unix, the process
//! group), so it receives the same signal, and the parent exits on the default
//! disposition. A child that ignores SIGINT, and grandchildren the application
//! spawns itself, are outside what `std` can reap; use a process-group wrapper
//! or a supervisor when that matters.
//!
//! The binary is looked up at `$CARGO_TARGET_DIR/debug/<package>` when that
//! variable is set, and at `target/debug/<package>` otherwise. A target
//! directory configured only in `.cargo/config.toml` is not read; generated
//! applications do not use one.
//!
//! ## Change classification
//!
//! The decision after each scan (restart with a reason and whether to replay
//! captured rustc calls, reload the page, swap styles, or do nothing) lives in
//! the pure `iron-dev-plan` crate; bounded Kani harnesses live in
//! `verification/kani`.

mod build;
#[cfg(windows)]
#[allow(dead_code)]
mod hot_mapper;
mod hot_object;
mod hot_preflight;
mod hot_slice;
mod mcp;
#[cfg(windows)]
#[allow(dead_code)]
mod pe_loader;
mod process;
mod refresh;
mod replay;
mod rustc_worker;
#[cfg(all(windows, target_arch = "x86_64"))]
mod rustc_worker_pe;
mod thin;
#[cfg(windows)]
#[allow(dead_code)]
mod thin_host;
mod watch;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::core::{self, CoreChange, CoreState, SyncReport};
use iron_dev_plan::{classify, Action, ChangeSet};

/// How often the watched tree is re-read. The reload budget allows 40 ms to
/// detect a save, so the scan must run at least that often.
const POLL: Duration = Duration::from_millis(40);

/// How long a freshly spawned child may take to answer its first HTTP probe.
const READY_TIMEOUT: Duration = Duration::from_secs(30);

/// The route data file at the application root, watched for a data-only reload.
const ROUTES_DATA_FILE: &str = "routes.iron";

/// Whether cargo started this executable as the `iron dev` rustc wrapper.
pub fn is_rustc_wrapper_requested() -> bool {
    std::env::var_os(replay::WRAPPER_ENV).is_some()
}

/// Forward one cargo compiler call and record the application's units.
pub fn run_rustc_wrapper() -> ! {
    replay::run_wrapper()
}

/// Whether this executable was started as the persistent hot-slice rustc
/// worker.
pub fn is_rustc_worker_requested() -> bool {
    rustc_worker::is_requested()
}

/// Run the persistent hot-slice rustc worker loop.
pub fn run_rustc_worker() -> ! {
    rustc_worker::run_worker()
}

/// Run `iron dev` in the current application.
///
/// This function does not return a successful status: the watcher runs until
/// the process is interrupted, or it returns an error it cannot recover from
/// (no `Cargo.toml`, no `src/main.rs`, an application that cannot be spawned).
pub fn run(refresh: bool, trace_file: Option<&str>) -> Result<u8, String> {
    let root = Path::new(".");
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).map_err(|error| {
        format!("could not read Cargo.toml ({error}); run `iron dev` inside an application")
    })?;
    if !root.join("src/main.rs").is_file() {
        return Err("no src/main.rs here; run `iron dev` inside an application".to_string());
    }
    let package = package_name(&manifest)
        .ok_or_else(|| "Cargo.toml has no [package] name; cannot find the binary".to_string())?;
    let mut status = hotreload_axum::LiveReload::new();
    if let Some(path) = trace_file {
        status = status.with_trace_file(path);
    }
    let app_port = refresh::configured_port(root).unwrap_or(3000);
    let trace_port = Arc::new(AtomicU16::new(0));

    let proxy = if refresh {
        let public = refresh::proxy_bind(root)?;
        let proxy =
            refresh::start_proxy_with_status(&public, status.clone(), Some(root.join("public")))?;
        println!(
            "Browser auto-refresh: {} (templates patch markup in place; styles swap in place)",
            proxy.url()
        );
        Some(proxy)
    } else {
        None
    };

    println!("iron dev — watching src/, views/, public/, config/, core/, .env and Cargo.toml");
    println!("templates patch markup without a restart; Rust, config, .env and Cargo.toml changes restart the app");
    let core_state = Arc::new(Mutex::new(CoreState::new(root)));
    let mut core_snapshot = startup_core(root, &core_state);
    let _mcp = start_dev_mcp(
        root,
        status.clone(),
        Arc::clone(&trace_port),
        Arc::clone(&core_state),
        mcp::preferred_port(app_port),
    )?;

    let mut stamp = ChangeStamp::scan(root);
    println!("Watching {} Rust file(s)", stamp.rust.files());
    let mut child: Option<Running> = None;
    let generation = status.generation();
    build_and_start(
        root,
        &package,
        proxy.as_ref(),
        &status,
        &trace_port,
        &mut child,
        false,
    );
    mark_serving_if_built(&status, &core_state, generation);
    let mut watch = watch::WindowsWatch::new(root);
    let mut last_reported_reload: Option<(String, u64)> = None;

    loop {
        if let Some(report) = status.last_reload() {
            let key = (report.reason.clone(), report.generation);
            if last_reported_reload.as_ref() != Some(&key) {
                println!(
                    "Browser reload: {} (generation {}) [{}]",
                    report.reason, report.generation, report.tag
                );
                last_reported_reload = Some(key);
            }
        }
        if let Some(running) = child.as_mut() {
            running.expire_idle_workers();
            if let Some(exit) = running.try_wait()? {
                report_exit(exit);
                trace_port.store(0, Ordering::Release);
                child = None;
            }
        }

        let watch_ok = if let Some(watch) = watch.as_mut() {
            watch.wait(POLL)
        } else {
            std::thread::sleep(POLL);
            true
        };
        if !watch_ok {
            watch = None;
        }
        // Core edits come first: a sync can rewrite src/generated_core.rs and
        // src/routes.rs, and the Rust scan below must see those writes.
        let mut next_core = core::snapshot(root);
        let mut synced: Option<SyncReport> = None;
        if next_core != core_snapshot {
            // A watched write can be mid-flight (truncate then write). Wait for
            // the core/ files to settle so we do not parse a partial file.
            next_core = settle_core_snapshot(
                next_core,
                || core::snapshot(root),
                || std::thread::sleep(BURST_STEP),
            );
        }
        if next_core != core_snapshot {
            let change = core::apply_change(root, &core_snapshot, &next_core);
            // Consume the sync's own writes so the next scan does not treat
            // regenerated views as user edits.
            core_snapshot = core::snapshot(root);
            match change {
                CoreChange::Noop => {}
                CoreChange::Refused(refusal) => {
                    println!("Core edit refused: {}", refusal.display());
                    core_state
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .record_refused(&refusal);
                }
                CoreChange::Synced(report) => {
                    println!(
                        "Core synced from {} (revision {})",
                        report.source, report.revision
                    );
                    if !report.superseded_views.is_empty() {
                        println!(
                            "Core: core/app.up won over view edits ({}); views rebuilt from core/app.up",
                            report.superseded_views.join(", ")
                        );
                    }
                    synced = Some(*report);
                }
            }
        }
        let next = ChangeStamp::scan(root);
        let next = if next != stamp
            && !restart_needed(&stamp, &next)
            && !stamp.routes_data_only_changed(&next)
        {
            // Editors often save several files in a burst. Wait for a quiet
            // window before choosing a lane, so a template plus stylesheet
            // edit becomes one `markup-style` generation instead of two scans.
            settle_save_burst(
                next,
                || ChangeStamp::scan(root),
                || std::thread::sleep(BURST_STEP),
            )
        } else {
            next
        };
        let next_changes = changes(&stamp, &next);
        let next_action = classify(&next_changes);
        let rebuild_pending = matches!(next_action, Action::Restart { .. });
        if let Some(report) = synced {
            // Adopt the running child as serving the new revision only when
            // the sync left the runtime alone and no rebuild is pending (for
            // example generated files rewritten by a separate `iron core
            // sync`). `record_synced` also requires a child that served the
            // previous good revision, so a failed build or rebuild never
            // adopts anything.
            core_state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .record_synced(&report, !rebuild_pending);
            if report.runtime_changed || rebuild_pending {
                println!("Core runtime changed; rebuilding the app");
            } else {
                println!("Core runtime unchanged; the running app stays");
            }
        }

        match next_action {
            Action::Restart { reason, replay } => {
                println!("Restarting: {}", reason.message());
                stamp = next;
                let generation = status.generation();
                build_and_start(
                    root,
                    &package,
                    proxy.as_ref(),
                    &status,
                    &trace_port,
                    &mut child,
                    replay,
                );
                mark_serving_if_built(&status, &core_state, generation);
                continue;
            }
            Action::RoutesData => {
                println!("Restarting: route data changed");
                let reload_started = Instant::now();
                let path = root.join(ROUTES_DATA_FILE);
                let mut handled = false;
                match std::fs::read_to_string(&path) {
                    Ok(source) => {
                        if let Some(running) = child.as_mut() {
                            if let Some(host) = running.thin.as_mut() {
                                handled = true;
                                match thin::activate_routes_data(host, &source) {
                                    Ok(_routes) => {
                                        let elapsed = reload_started.elapsed();
                                        println!("Routes loaded in {:.1} ms", millis(elapsed));
                                        status.success(elapsed);
                                    }
                                    Err(error) => {
                                        status.failure(error.clone());
                                        eprintln!("{error}");
                                    }
                                }
                            }
                        }
                    }
                    Err(error) => {
                        handled = true;
                        let message = format!("could not read {}: {error}", path.display());
                        status.failure(message.clone());
                        eprintln!("{message}");
                    }
                }
                if !handled {
                    // No live thin host: restart the child so it reads the new
                    // data file at boot. The old child keeps serving on failure.
                    let generation = status.generation();
                    build_and_start(
                        root,
                        &package,
                        proxy.as_ref(),
                        &status,
                        &trace_port,
                        &mut child,
                        false,
                    );
                    mark_serving_if_built(&status, &core_state, generation);
                }
                stamp = next;
                continue;
            }
            Action::Reload => {
                // A non-CSS asset has no markup patch and can change anything the
                // page runs, so a full reload is the safe lane even when a view or
                // stylesheet changed in the same scan.
                status.bump();
                let tag = status.last_trace_tag().unwrap_or_default();
                if proxy.is_some() {
                    println!("[{tag}] Public asset changed; the page reloads.");
                } else {
                    println!("[{tag}] Public asset changed; reload the page to see it.");
                }
            }
            Action::MarkupStyles => {
                let view_paths = changed_view_paths(root, &stamp, &next);
                // One generation swaps stylesheet links first and then patches
                // markup, so a template plus stylesheet edit keeps page state.
                status.markup_styles_paths(view_paths);
                let tag = status.last_trace_tag().unwrap_or_default();
                if proxy.is_some() {
                    println!(
                        "[{tag}] Template and stylesheet changed; the page swaps styles and patches changed markup in place."
                    );
                } else {
                    println!(
                        "[{tag}] Template and stylesheet changed; reload the page to see them."
                    );
                }
            }
            Action::Markup => {
                let view_paths = changed_view_paths(root, &stamp, &next);
                status.markup_paths(view_paths);
                let tag = status.last_trace_tag().unwrap_or_default();
                if proxy.is_some() {
                    println!("[{tag}] Template changed; the page patches changed markup in place.");
                } else {
                    println!("[{tag}] Template changed; reload the page to see it.");
                }
            }
            Action::Styles => {
                status.styles();
                let tag = status.last_trace_tag().unwrap_or_default();
                if proxy.is_some() {
                    println!(
                        "[{tag}] Stylesheet changed; the page updates its styles without a reload."
                    );
                } else {
                    println!("[{tag}] Stylesheet changed; reload the page to see it.");
                }
            }
            Action::Idle => {}
        }
        stamp = next;
    }
}

/// Start the read-only MCP bridge used by every `iron dev` session.
///
/// The bridge binds `127.0.0.1` only. It shares the reload status, the current
/// loopback child port and the core state with the dev loop, and it stays
/// alive until `iron dev` exits (dropping it stops the bridge thread).
fn start_dev_mcp(
    root: &Path,
    status: hotreload_axum::LiveReload,
    trace_port: Arc<AtomicU16>,
    core: Arc<Mutex<CoreState>>,
    preferred_port: u16,
) -> Result<mcp::McpServer, String> {
    let server =
        mcp::McpServer::start(root.to_path_buf(), status, trace_port, core, preferred_port)
            .map_err(|error| format!("could not start the read-only dev MCP bridge: {error}"))?;
    println!("MCP (read-only): {}", server.url());
    Ok(server)
}

/// Run the startup core sync and record its result. Returns the `core/`
/// snapshot that later scans compare with.
fn startup_core(root: &Path, core_state: &Arc<Mutex<CoreState>>) -> core::Snapshot {
    let mut state = core_state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match core::startup(root) {
        None => {}
        Some(Ok(report)) => {
            if report.runtime_changed {
                println!(
                    "Core: refreshed generated files from core/app.up (revision {})",
                    report.revision
                );
            }
            state.record_synced(&report, true);
        }
        Some(Err(refusal)) => {
            eprintln!("Core refused: {}", refusal.display());
            state.record_refused(&refusal);
        }
    }
    drop(state);
    core::snapshot(root)
}

/// Record the new generation as serving when a build produced one. A failed
/// build leaves the previous serving revision in place.
fn mark_serving_if_built(
    status: &hotreload_axum::LiveReload,
    core_state: &Arc<Mutex<CoreState>>,
    before: u64,
) {
    let after = status.generation();
    if after > before {
        core_state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .mark_serving(after);
    }
}

/// Build the app and make the new child current.
///
/// The old child stays alive while cargo builds. With the refresh proxy, the
/// new child starts on a fresh loopback port and the proxy switches to it only
/// after it answers its first HTTP probe. A failed build or a child that never
/// answers leaves the old child running.
///
/// Source-only edits replay the rustc invocations captured on the last cargo
/// build. Manifest, config and `.env` changes, and any missing or unusable
/// snapshot, run cargo and capture a fresh snapshot for later edits.
fn build_and_start(
    root: &Path,
    package: &str,
    proxy: Option<&refresh::Proxy>,
    status: &hotreload_axum::LiveReload,
    trace_port: &Arc<AtomicU16>,
    child: &mut Option<Running>,
    rust_only: bool,
) {
    status.begin();
    let started = Instant::now();
    // A live thin host replaces its plugin in place for source-only edits.
    // The old host keeps serving during compile, link and activation.
    if rust_only {
        if let (Some(_proxy), Some(running)) = (proxy, child.as_mut()) {
            if let Some(host) = running.thin.as_mut() {
                match host.rebuild() {
                    thin::BuildOutcome::Built(dll) => {
                        let mut build_elapsed = started.elapsed();
                        println!("Built in {:.1} ms", millis(build_elapsed));
                        let ready_started = Instant::now();
                        let mut activation = thin::activate(host, &dll);
                        // The host can reject a hot payload after the CLI
                        // preflight (for example when the object cannot be
                        // mapped near the host). Retry that edit through the
                        // full plugin once and keep the hot path disabled for
                        // this session; the old generation serves until then.
                        let hot_rejected = matches!(
                            &activation,
                            Err(error) if error.contains("thin activation failed")
                        ) && host.last_activation_was_hot();
                        if hot_rejected {
                            if let Err(error) = &activation {
                                eprintln!("{error}");
                            }
                            eprintln!("hot activation failed; rebuilding the full plugin");
                            match host.rebuild_full_after_hot_failure() {
                                thin::BuildOutcome::Built(full_dll) => {
                                    build_elapsed = started.elapsed();
                                    activation = thin::activate(host, &full_dll);
                                }
                                thin::BuildOutcome::Failed(error) => {
                                    status.failure(error.clone());
                                    eprintln!("{error}");
                                    return;
                                }
                                thin::BuildOutcome::Unavailable | thin::BuildOutcome::Unchanged => {
                                }
                            }
                        }
                        match activation {
                            Ok(()) => {
                                println!("Ready in {:.1} ms", millis(ready_started.elapsed()));
                                status.success(build_elapsed);
                            }
                            Err(error) => {
                                status.failure(error.clone());
                                eprintln!("{error}");
                            }
                        }
                        return;
                    }
                    thin::BuildOutcome::Failed(error) => {
                        status.failure(error.clone());
                        eprintln!("{error}");
                        return;
                    }
                    thin::BuildOutcome::Unchanged => {
                        status.success(std::time::Duration::ZERO);
                        return;
                    }
                    thin::BuildOutcome::Unavailable => {}
                }
            }
        }
    }
    println!("Building…");
    let outcome = if rust_only {
        match replay::try_replay(root, package) {
            replay::Outcome::Built => Ok(()),
            replay::Outcome::Failed(error) => Err(error),
            replay::Outcome::Unavailable => build::build_capturing(root, package),
        }
    } else {
        build::build_capturing(root, package)
    };
    match outcome {
        Ok(()) => {
            let build_elapsed = started.elapsed();
            // Harness contract: benchmarks/reload/measure.mjs reads the
            // `Built in <n> ms` and `Ready in <n> ms` lines as stage boundaries.
            println!("Built in {:.1} ms", millis(build_elapsed));
            if let Some(proxy) = proxy {
                let can_start_thin = child.as_ref().is_none_or(|running| running.thin.is_none())
                    && (rust_only || child.is_none());
                if can_start_thin {
                    if let Some(host) = thin::setup(root, package).unwrap_or(None) {
                        match activate_thin(root, package, proxy, host, status, trace_port) {
                            Ok((running, ready)) => {
                                println!("Running {}", running.child.id());
                                println!("Ready in {:.1} ms", millis(ready));
                                status.success(build_elapsed);
                                let previous = child.take();
                                *child = Some(running);
                                if let Some(mut previous) = previous {
                                    previous.stop();
                                }
                                return;
                            }
                            Err(error) => {
                                if timing_enabled() {
                                    eprintln!("[iron dev timing] thin host start failed: {error}");
                                }
                            }
                        }
                    }
                }
            }
            match activate(root, package, proxy, child, status, trace_port) {
                Ok((running, ready, previous)) => {
                    println!("Running {}", running.child.id());
                    if let Some(ready) = ready {
                        println!("Ready in {:.1} ms", millis(ready));
                    }
                    status.success(build_elapsed);
                    // The proxy already points at the new child, so the old
                    // child can stop after the new generation is published.
                    if let Some(mut previous) = previous {
                        let stop_started = Instant::now();
                        previous.stop();
                        if timing_enabled() {
                            eprintln!(
                                "[iron dev timing] stop old {:.1} ms",
                                millis(stop_started.elapsed())
                            );
                        }
                    }
                    *child = Some(running);
                }
                Err(error) => {
                    status.failure(error.clone());
                    eprintln!("{error}");
                }
            }
        }
        Err(error) => {
            status.failure(error.clone());
            eprintln!("{error}");
        }
    }
}

/// Start the freshly built binary and make it the active child.
///
/// `old` is taken only after the new child answers, so a spawn or readiness
/// failure leaves the old child in place. With the proxy the taken old child
/// is returned so the caller can stop it after the new generation is published.
/// Without the proxy both children would bind the same application port, so
/// the old one stops first.
fn activate(
    root: &Path,
    package: &str,
    proxy: Option<&refresh::Proxy>,
    old: &mut Option<Running>,
    status: &hotreload_axum::LiveReload,
    trace_port: &Arc<AtomicU16>,
) -> Result<(Running, Option<Duration>, Option<Running>), String> {
    if let Some(proxy) = proxy {
        let ready_started = Instant::now();
        let port = proxy.reserve_child_port()?;
        let reserved = ready_started.elapsed();
        let mut new_child = spawn(root, package, Some(port), Some((*status).clone()))?;
        let spawned = ready_started.elapsed();
        let readiness =
            process::wait_until_ready(port, READY_TIMEOUT, || child_exited(new_child.try_wait()));
        match readiness {
            process::Readiness::Ready => {}
            process::Readiness::Exited => {
                new_child.stop();
                return Err(
                    "the new application exited before it was ready; keeping the old generation"
                        .to_string(),
                );
            }
            process::Readiness::TimedOut => {
                new_child.stop();
                return Err(format!(
                    "the new application did not answer on port {port} within {} ms; keeping the old generation",
                    READY_TIMEOUT.as_millis()
                ));
            }
        }
        let ready = ready_started.elapsed();
        proxy.set_child_port(port);
        trace_port.store(port, Ordering::Release);
        let previous = old.take();
        if timing_enabled() {
            eprintln!(
                "[iron dev timing] reserve {:.1} ms, spawn {:.1} ms, probe {:.1} ms, ready {:.1} ms",
                millis(reserved),
                millis(spawned - reserved),
                millis(ready - spawned),
                millis(ready)
            );
        }
        Ok((new_child, Some(ready), previous))
    } else {
        if let Some(mut running) = old.take() {
            running.stop();
        }
        let child = spawn(root, package, None, Some((*status).clone()))?;
        let port = refresh::configured_port(root).unwrap_or(3000);
        trace_port.store(port, Ordering::Release);
        Ok((child, None, None))
    }
}

/// Start a thin host process, wait for its first HTTP answer, and point the
/// proxy at it. This runs once at startup or after a fallback restart; later
/// source edits activate plugin DLLs in the same process.
fn activate_thin(
    root: &Path,
    package: &str,
    proxy: &refresh::Proxy,
    mut host: thin::Host,
    status: &hotreload_axum::LiveReload,
    trace_port: &Arc<AtomicU16>,
) -> Result<(Running, Duration), String> {
    let ready_started = Instant::now();
    let port = proxy.reserve_child_port()?;
    host.port = port;
    let mut new_child = spawn_thin_host(root, package, host, port, Some((*status).clone()))?;
    let readiness =
        process::wait_until_ready(port, READY_TIMEOUT, || child_exited(new_child.try_wait()));
    match readiness {
        process::Readiness::Ready => {}
        process::Readiness::Exited => {
            new_child.stop();
            return Err(
                "the thin host exited before it was ready; using the normal path".to_string(),
            );
        }
        process::Readiness::TimedOut => {
            new_child.stop();
            return Err(format!(
                "the thin host did not answer on port {port} within {} ms; using the normal path",
                READY_TIMEOUT.as_millis()
            ));
        }
    }
    let ready = ready_started.elapsed();
    proxy.set_child_port(port);
    trace_port.store(port, Ordering::Release);
    Ok((new_child, ready))
}

/// Whether `try_wait` reported that the child exited.
///
/// A status-check error is treated as "still running" so one transient error
/// does not fail the swap; the readiness timeout still bounds the wait.
fn child_exited(result: Result<Option<ExitStatus>, String>) -> bool {
    result.map(|status| status.is_some()).unwrap_or(false)
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// Whether the opt-in `IRON_DEV_TIMING=1` stage diagnostics are enabled.
pub(super) fn timing_enabled() -> bool {
    std::env::var_os("IRON_DEV_TIMING").is_some_and(|value| !value.is_empty() && value != "0")
}

/// The `[package] name` from a manifest, without a TOML dependency.
///
/// Generated manifests put the key on its own line inside `[package]`; this
/// reads exactly that shape and returns `None` for anything else, so a
/// workspace manifest cannot silently name the wrong binary.
fn package_name(manifest: &str) -> Option<String> {
    let mut in_package = false;
    for line in manifest.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some(rest) = line.strip_prefix("name") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .unwrap_or(value);
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

/// A panic header read from the child's stderr.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PanicHeader {
    thread: String,
    location: String,
    message: Option<String>,
}

/// Read panic blocks from the child's stderr and turn them into overlay text.
///
/// The default Rust panic hook writes `thread '<name>' (<tid>) panicked at
/// <file>:<line>:<col>:` with the message on the next line (Rust 1.73+), or
/// `thread '<name>' panicked at '<message>', <file>:<line>:<col>` in older
/// toolchains. Only the header carries the source location, so it is reported
/// at once; the message is appended when the following line arrives.
struct PanicWatcher {
    pending: Option<(String, String)>,
}

impl PanicWatcher {
    fn new() -> PanicWatcher {
        PanicWatcher { pending: None }
    }

    /// Consume one stderr line and return the runtime error to show, if any.
    fn line(&mut self, line: &str) -> Option<String> {
        if let Some(header) = parse_panic_header(line) {
            return Some(match &header.message {
                Some(message) => format!(
                    "Panic in thread '{}' at {}: {}",
                    header.thread, header.location, message
                ),
                None => {
                    self.pending = Some((header.thread.clone(), header.location.clone()));
                    format!("Panic in thread '{}' at {}", header.thread, header.location)
                }
            });
        }
        let (thread, location) = self.pending.take()?;
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("stack backtrace:")
            || trimmed.starts_with("note:")
            || trimmed.starts_with("thread caused non-unwinding panic")
        {
            return None;
        }
        Some(format!(
            "Panic in thread '{thread}' at {location}: {trimmed}"
        ))
    }
}

/// Parse one line of the default Rust panic hook format.
///
/// Returns `None` for backtraces, notes and ordinary log lines, so the watcher
/// ignores everything that is not a panic header.
fn parse_panic_header(line: &str) -> Option<PanicHeader> {
    let start = line.find("thread '")?;
    let rest = &line[start + "thread '".len()..];
    let (thread, rest) = rest.split_once('\'')?;
    let rest = rest.split_once("panicked at ")?.1.trim_end();
    if let Some(rest) = rest.strip_prefix('\'') {
        // Legacy hook: 'message', file:line:col
        let (message, location) = rest.rsplit_once("', ")?;
        let (_, location) = split_location(location)?;
        return Some(PanicHeader {
            thread: thread.to_string(),
            location: location.to_string(),
            message: Some(message.to_string()),
        });
    }
    let (_, location) = split_location(rest)?;
    Some(PanicHeader {
        thread: thread.to_string(),
        location: location.to_string(),
        message: None,
    })
}

/// Split `<file>:<line>:<col>` with an optional trailing colon.
///
/// The file may contain colons (`C:\\src\\main.rs`), so the two numeric fields
/// are read from the right.
fn split_location(text: &str) -> Option<(&str, &str)> {
    let trimmed = text.trim().trim_end_matches(':').trim_end();
    let (before_col, col) = trimmed.rsplit_once(':')?;
    let (file, line) = before_col.rsplit_once(':')?;
    if file.is_empty() || !is_number(line) || !is_number(col) {
        return None;
    }
    Some((file, trimmed))
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Start the built binary for `package`.
///
/// With a refresh status handle the child's stderr is piped through a reader
/// thread that echoes each line and reports panic headers to the overlay.
fn spawn(
    root: &Path,
    package: &str,
    child_port: Option<u16>,
    status: Option<hotreload_axum::LiveReload>,
) -> Result<Running, String> {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let binary = target
        .join("debug")
        .join(format!("{package}{}", std::env::consts::EXE_SUFFIX));
    if !binary.is_file() {
        return Err(format!(
            "cargo build succeeded but {} does not exist; \
             a custom [[bin]] name needs `cargo run` instead",
            binary.display()
        ));
    }
    spawn_executable(root, package, &binary, child_port, &[], status, None)
}

/// Start a persistent thin host for `package`, passing the first plugin path.
fn spawn_thin_host(
    root: &Path,
    package: &str,
    host: thin::Host,
    port: u16,
    status: Option<hotreload_axum::LiveReload>,
) -> Result<Running, String> {
    let binary = host.host_exe.clone();
    if !binary.is_file() {
        return Err(format!("thin host {} does not exist", binary.display()));
    }
    let plugin = host.initial_plugin().to_string_lossy().into_owned();
    spawn_executable(
        root,
        package,
        &binary,
        Some(port),
        &[("IRON_THIN_PLUGIN", plugin)],
        status,
        Some(host),
    )
}

/// Spawn one executable with staging, dotenv, private port and stderr capture.
fn spawn_executable(
    root: &Path,
    package: &str,
    binary: &Path,
    child_port: Option<u16>,
    extra_env: &[(&str, String)],
    status: Option<hotreload_axum::LiveReload>,
    thin: Option<thin::Host>,
) -> Result<Running, String> {
    // On Windows the running image locks its file, so cargo cannot replace
    // `target/debug/<package>.exe` while the old child is alive. Each child
    // runs from its own staged link; the old link stays locked, not the build
    // output, and is removed when that child stops.
    let staged = process::stage_binary(binary, package)?;
    let executable = staged.as_deref().unwrap_or(binary);
    let mut command = Command::new(executable);
    if status.is_some() {
        // The overlay needs panic output; the reader thread forwards every
        // line to this terminal unchanged.
        command.stderr(Stdio::piped());
    }
    command.current_dir(root);
    apply_environment(&mut command, root);
    if let Some(port) = child_port {
        // The proxy owns the public address. The child is reachable only on
        // loopback, so a second request cannot reach the un-injected app.
        command
            .env("HOST", "127.0.0.1")
            .env("PORT", port.to_string())
            // Static files must not sit behind a cache window while the
            // watcher is swapping them. This is a dev server even when the
            // host application set IRON_ENV=production.
            .env("IRON_DEV", "1");
    }
    for (key, value) in extra_env {
        command.env(key, value);
    }
    let mut child = command.spawn().map_err(|error| {
        if let Some(staged) = &staged {
            let _ = std::fs::remove_file(staged);
        }
        format!("could not start {}: {error}", binary.display())
    })?;
    if let Some(status) = status {
        if let Some(stderr) = child.stderr.take() {
            let reader_name = format!("iron-dev-stderr-{package}");
            let _ = std::thread::Builder::new()
                .name(reader_name)
                .spawn(move || {
                    use std::io::{BufRead as _, BufReader, Write as _};
                    let mut reader = BufReader::new(stderr);
                    let mut watcher = PanicWatcher::new();
                    let mut buffer = Vec::new();
                    loop {
                        buffer.clear();
                        match reader.read_until(b'\n', &mut buffer) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                        // Forward the raw bytes, so non-UTF-8 output still
                        // reaches the terminal unchanged.
                        let _ = std::io::stderr().write_all(&buffer);
                        let text = String::from_utf8_lossy(&buffer);
                        let line = text.trim_end_matches(['\r', '\n']);
                        if let Some(message) = watcher.line(line) {
                            status.runtime_error(message);
                        }
                    }
                });
        }
    }
    Ok(Running {
        child,
        staged,
        thin,
    })
}

/// Put `.env` values into a command's environment.
///
/// Only variables that are not already in this process's environment are set,
/// so an explicit `PORT=4000 iron dev` keeps its value. The parser is
/// deliberately small: one `KEY=value` per line, optional `export`, comments,
/// single or double quotes and the common backslash escapes. It does not
/// interpolate `${OTHER}` or span multiple lines.
fn apply_environment(command: &mut Command, root: &Path) {
    let Ok(contents) = std::fs::read_to_string(root.join(".env")) else {
        return;
    };
    for (key, value) in parse_env(&contents) {
        if std::env::var_os(&key).is_none() {
            command.env(key, value);
        }
    }
}

/// Parse a small dotenv file into `(key, value)` pairs.
fn parse_env(contents: &str) -> Vec<(String, String)> {
    let mut variables = Vec::new();
    for raw in contents.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line
            .strip_prefix("export ")
            .map(str::trim_start)
            .unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !valid_env_key(key) {
            continue;
        }
        variables.push((key.to_string(), parse_env_value(value.trim())));
    }
    variables
}

fn valid_env_key(key: &str) -> bool {
    let mut characters = key.chars();
    match characters.next() {
        Some(first) if first == '_' || first.is_ascii_alphabetic() => {}
        _ => return false,
    }
    characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
}

fn parse_env_value(value: &str) -> String {
    if let Some(rest) = value.strip_prefix('"') {
        let mut value = String::new();
        let mut characters = rest.chars();
        while let Some(character) = characters.next() {
            match character {
                '"' => break,
                '\\' => match characters.next() {
                    Some('n') => value.push('\n'),
                    Some('r') => value.push('\r'),
                    Some('t') => value.push('\t'),
                    Some(other) => {
                        value.push('\\');
                        value.push(other);
                    }
                    None => value.push('\\'),
                },
                other => value.push(other),
            }
        }
        value
    } else if let Some(rest) = value.strip_prefix('\'') {
        rest.split_once('\'')
            .map(|(value, _)| value.to_string())
            .unwrap_or_else(|| rest.to_string())
    } else {
        let mut end = value.len();
        for marker in [" #", "\t#"] {
            if let Some(index) = value.find(marker) {
                end = end.min(index);
            }
        }
        value[..end].trim_end().to_string()
    }
}

/// The application process, killed and reaped when it is dropped.
struct Running {
    child: Child,
    /// The staged executable this child runs from, when staging is needed.
    staged: Option<PathBuf>,
    /// Thin host state when this child is a persistent plugin host.
    thin: Option<thin::Host>,
}

impl Running {
    fn expire_idle_workers(&mut self) {
        if let Some(host) = self.thin.as_mut() {
            host.expire_idle_workers();
        }
    }

    fn try_wait(&mut self) -> Result<Option<ExitStatus>, String> {
        self.child
            .try_wait()
            .map_err(|error| format!("could not check the application: {error}"))
    }

    fn stop(&mut self) {
        // The process may have exited between the check and the kill; that is
        // not an error, and `wait` below still reaps it.
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(staged) = self.staged.take() {
            let _ = std::fs::remove_file(staged);
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

fn report_exit(status: ExitStatus) {
    match status.code() {
        Some(code) => println!("Application exited with status {code}; waiting for a change."),
        None => println!("Application exited; waiting for a change."),
    }
}

/// A content fingerprint of every file under a watched directory.
///
/// Hashing contents rather than comparing modification times makes a change
/// observable even on a filesystem whose timestamps are coarse, and makes the
/// tests deterministic. The tree is small (`src`, `views`, `config`), and the
/// cost is a few reads every [`POLL`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    hash: u64,
    files: usize,
    /// Per-file content hashes by relative path, for view-to-route scoping.
    hashes: BTreeMap<String, u64>,
}

impl Fingerprint {
    /// How many files were hashed.
    pub fn files(&self) -> usize {
        self.files
    }

    fn empty() -> Fingerprint {
        Fingerprint {
            hash: 0xcbf2_9ce4_8422_2325,
            files: 0,
            hashes: BTreeMap::new(),
        }
    }
}

/// One snapshot of everything `iron dev` watches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeStamp {
    rust: Fingerprint,
    manifest: Fingerprint,
    config: Fingerprint,
    env: Fingerprint,
    routes_data: Fingerprint,
    views: Fingerprint,
    styles: Fingerprint,
    assets: Fingerprint,
}

impl ChangeStamp {
    /// Read the watched tree under `root` (usually `.`).
    ///
    /// A missing directory is an empty fingerprint, not an error: an
    /// application without `config/` or `views/` is still watchable.
    pub fn scan(root: &Path) -> ChangeStamp {
        // Stylesheets get their own lane: the refresh client can replace them
        // without a page reload. Everything else under public/ is served from
        // disk, so a page reload shows it. This is the part of Laravel's
        // frontend loop that iron can copy without a Vite dependency. One walk
        // produces both fingerprints, so a large public/ tree is read once.
        let (styles, assets) = fingerprint_public(&root.join("public"));
        ChangeStamp {
            rust: fingerprint_dir(&root.join("src"), Some("rs")),
            manifest: fingerprint_file(&root.join("Cargo.toml")),
            config: fingerprint_dir(&root.join("config"), None),
            env: fingerprint_file(&root.join(".env")),
            routes_data: fingerprint_file(&root.join(ROUTES_DATA_FILE)),
            views: fingerprint_views(&root.join("views")),
            styles,
            assets,
        }
    }
}

/// Fingerprint `views/` with keys relative to the views root, so a changed
/// file can be mapped to the route that renders it.
fn fingerprint_views(root: &Path) -> Fingerprint {
    let mut fingerprint = Fingerprint::empty();
    let mut pending = vec![root.to_path_buf()];
    let mut buffer = Vec::new();
    while let Some(directory) = pending.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            if file_type.is_dir() {
                pending.push(path);
            } else if file_type.is_file() {
                let key = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                fingerprint.mix_keyed(&key, &path, &mut buffer);
            }
        }
    }
    fingerprint
}

/// Fingerprint `public/` in one walk, splitting stylesheets from other assets.
fn fingerprint_public(root: &Path) -> (Fingerprint, Fingerprint) {
    let mut styles = Fingerprint::empty();
    let mut assets = Fingerprint::empty();
    let mut pending = vec![root.to_path_buf()];
    let mut buffer = Vec::new();
    while let Some(directory) = pending.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            if file_type.is_dir() {
                pending.push(path);
            } else if file_type.is_file() {
                if path.extension().and_then(|value| value.to_str()) == Some("css") {
                    styles.mix(&path, &mut buffer);
                } else {
                    assets.mix(&path, &mut buffer);
                }
            }
        }
    }
    (styles, assets)
}

/// Which watched lanes differ between two snapshots.
///
/// The decision order, replay rule and messages live in `iron-dev-plan`;
/// this adapter only compares the fingerprinted lanes.
fn changes(old: &ChangeStamp, new: &ChangeStamp) -> ChangeSet {
    ChangeSet {
        rust: old.rust != new.rust,
        manifest: old.manifest != new.manifest,
        config: old.config != new.config,
        env: old.env != new.env,
        views: views_changed(old, new),
        styles: styles_changed(old, new),
        assets: assets_changed(old, new),
        routes_data: routes_data_changed(old, new),
    }
}

/// Why the application must restart, or `None` when it can keep running.
///
/// The decision order, replay rule and messages live in `iron-dev-plan`.
pub fn restart_reason(old: &ChangeStamp, new: &ChangeStamp) -> Option<&'static str> {
    match classify(&changes(old, new)) {
        Action::Restart { reason, .. } => Some(reason.message()),
        _ => None,
    }
}

/// Whether the application must restart.
pub fn restart_needed(old: &ChangeStamp, new: &ChangeStamp) -> bool {
    restart_reason(old, new).is_some()
}

const BURST_STEP: Duration = Duration::from_millis(10);
const BURST_QUIET_STEPS: u32 = 2;
const BURST_MAX_STEPS: u32 = 12;

/// Hold a non-restart change until the saved files stop moving: two quiet
/// rescans of 10 ms (20 ms stable), capped at 12 rescans (120 ms) while
/// files keep changing. This keeps a template and stylesheet saved in one
/// burst in the same generation and keeps a single template or stylesheet
/// update inside the 50 ms template/CSS target.
fn settle_save_burst(
    first: ChangeStamp,
    mut scan: impl FnMut() -> ChangeStamp,
    mut pause: impl FnMut(),
) -> ChangeStamp {
    let mut current = first;
    let mut quiet = 0;
    for _ in 0..BURST_MAX_STEPS {
        pause();
        let settled = scan();
        if settled == current {
            quiet += 1;
            if quiet >= BURST_QUIET_STEPS {
                break;
            }
        } else {
            current = settled;
            quiet = 0;
        }
    }
    current
}

/// Hold a core change until the `core/` files stop moving. Editors and
/// `std::fs::write` can expose a mid-write window (truncate then write); on
/// Windows the watcher can wake the loop inside that window and the snapshot
/// would read an empty or partial file. The same quiet/cap policy as
/// template bursts keeps a real edit responsive while avoiding a spurious
/// refusal.
fn settle_core_snapshot(
    first: core::Snapshot,
    mut scan: impl FnMut() -> core::Snapshot,
    mut pause: impl FnMut(),
) -> core::Snapshot {
    let mut current = first;
    let mut quiet = 0;
    for _ in 0..BURST_MAX_STEPS {
        pause();
        let settled = scan();
        if settled == current {
            quiet += 1;
            if quiet >= BURST_QUIET_STEPS {
                break;
            }
        } else {
            current = settled;
            quiet = 0;
        }
    }
    current
}

/// Whether only `src/**/*.rs` changed, so the captured rustc calls can be
/// replayed instead of starting cargo again.
impl ChangeStamp {
    #[cfg(test)]
    pub fn rust_only_changed(&self, new: &ChangeStamp) -> bool {
        matches!(
            classify(&changes(self, new)),
            Action::Restart { replay: true, .. }
        )
    }

    /// Whether only `routes.iron` changed, so the data load skips the
    /// markup/style save-burst wait and swaps immediately.
    pub fn routes_data_only_changed(&self, new: &ChangeStamp) -> bool {
        self.routes_data != new.routes_data
            && self.rust == new.rust
            && self.manifest == new.manifest
            && self.config == new.config
            && self.env == new.env
            && self.views == new.views
            && self.styles == new.styles
            && self.assets == new.assets
    }
}

/// Whether the route data file changed, for a reload without a compile.
pub fn routes_data_changed(old: &ChangeStamp, new: &ChangeStamp) -> bool {
    old.routes_data != new.routes_data
}

/// Whether a template changed under `views/`.
pub fn views_changed(old: &ChangeStamp, new: &ChangeStamp) -> bool {
    old.views != new.views
}

/// Whether a non-CSS public static file changed under `public/`.
pub fn assets_changed(old: &ChangeStamp, new: &ChangeStamp) -> bool {
    old.assets != new.assets
}

/// Whether a stylesheet changed under `public/`.
pub fn styles_changed(old: &ChangeStamp, new: &ChangeStamp) -> bool {
    old.styles != new.styles
}

/// Map every changed view file to the URL pathnames whose GET route renders
/// it, using the conventional `views/<controller>/<action>` layout and a
/// static scan of `src/routes.rs`.
///
/// An empty result means "may affect any page": layouts, partials, files that
/// do not follow the convention, routes built with a construct this scan does
/// not understand, or a view with no matching GET route all fall back to an
/// unscoped notice, so an affected page is never skipped.
fn changed_view_paths(root: &Path, old: &ChangeStamp, new: &ChangeStamp) -> Vec<String> {
    let mut changed: Vec<&str> = Vec::new();
    for (key, hash) in &new.views.hashes {
        if old.views.hashes.get(key) != Some(hash) {
            changed.push(key.as_str());
        }
    }
    for key in old.views.hashes.keys() {
        if !new.views.hashes.contains_key(key) {
            changed.push(key.as_str());
        }
    }
    if changed.is_empty() {
        return Vec::new();
    }
    // Compiled constructs this scan does not model fall back to all pages,
    // so a data route file can never narrow a scope on its own when the
    // compiled route file uses unmodelled constructs.
    let mut routes = match std::fs::read_to_string(root.join("src/routes.rs")) {
        Ok(source) => match view_routes(&source) {
            Some(routes) => routes,
            None => return Vec::new(),
        },
        Err(_) => Vec::new(),
    };
    if let Ok(source) = std::fs::read_to_string(root.join(ROUTES_DATA_FILE)) {
        let Some(data) = data_view_routes(&source) else {
            return Vec::new();
        };
        routes.extend(data);
    }
    if routes.is_empty() {
        return Vec::new();
    }
    let mut paths: Vec<String> = Vec::new();
    for key in changed {
        let Some((controller, action)) = view_route_key(key) else {
            return Vec::new();
        };
        let mut matched = false;
        for route in &routes {
            if route.controller == controller && route.action == action {
                matched = true;
                if !paths.iter().any(|path| path == &route.path) {
                    paths.push(route.path.clone());
                }
            }
        }
        if !matched {
            return Vec::new();
        }
    }
    if paths.is_empty() || paths.len() >= 64 {
        return Vec::new();
    }
    paths
}

/// Turn `home/about.html.erb` into `("home", "about")`. Layouts, partials and
/// files outside the convention are unscoped.
fn view_route_key(key: &str) -> Option<(String, String)> {
    let key = key.replace('\\', "/");
    let (controller, file) = key.rsplit_once('/')?;
    if controller.is_empty() || controller == "layouts" || file.starts_with('_') {
        return None;
    }
    let action = file.split('.').next().unwrap_or_default();
    if action.is_empty() || !file.contains('.') {
        return None;
    }
    Some((controller.to_string(), action.to_string()))
}

/// One GET route that renders a conventional view.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ViewRoute {
    controller: String,
    action: String,
    path: String,
}

/// Static route scan for view scoping. Returns `None` when the source uses a
/// route construct this scan does not model, so the caller falls back to an
/// unscoped notice instead of naming the wrong path.
fn view_routes(source: &str) -> Option<Vec<ViewRoute>> {
    let mut routes = Vec::new();
    for raw in source.lines() {
        let line = raw.trim();
        if line.starts_with("//") || line.is_empty() {
            continue;
        }
        if line.contains("namespace(")
            || line.contains("scope(")
            || line.contains("nested")
            || line.contains("_with_defaults")
            || line.contains("shallow")
        {
            return None;
        }
        let mut rest = line;
        while let Some(generic) = rest.find("::<") {
            let before = &rest[..generic];
            let method_start = before
                .rfind(|ch: char| !ch.is_alphanumeric() && ch != '_')
                .map_or(0, |index| index + 1);
            let method = &before[method_start..];
            let after_generic = &rest[generic + 3..];
            let Some(generic_end) = after_generic.find('>') else {
                break;
            };
            let controller_type = &after_generic[..generic_end];
            let after = &after_generic[generic_end + 1..];
            let Some(open_relative) = after.find('(') else {
                break;
            };
            let open = generic + 3 + generic_end + 1 + open_relative;
            let Some(close) = route_closing_paren(rest, open) else {
                break;
            };
            let args = quoted_args(&rest[open + 1..close]);
            rest = &rest[close + 1..];
            // Views live under the controller's own directory, which can
            // differ from the URL resource name (BlogPostsController with
            // `resources("posts")` renders `views/blog_posts/`).
            let view_controller = controller_view_name(controller_type);
            match method {
                "root" => {
                    if let Some(action) = args.first() {
                        routes.push(ViewRoute {
                            controller: view_controller.clone(),
                            action: action.clone(),
                            path: "/".to_string(),
                        });
                    }
                }
                "get" | "get_named" => {
                    if let (Some(path), Some(action)) = (args.first(), args.get(1)) {
                        routes.push(ViewRoute {
                            controller: view_controller.clone(),
                            action: action.clone(),
                            path: path.clone(),
                        });
                    }
                }
                "resources" | "resources_only" | "resources_except" => {
                    let Some(resource) = args.first() else {
                        continue;
                    };
                    let name = resource.trim_matches('/').to_string();
                    let includes = |action: &str| match method {
                        "resources" => true,
                        "resources_only" => args[1..].iter().any(|only| only == action),
                        _ => !args[1..].iter().any(|except| except == action),
                    };
                    for (action, suffix) in [
                        ("index", ""),
                        ("new", "/new"),
                        ("show", "/:id"),
                        ("edit", "/:id/edit"),
                    ] {
                        if includes(action) {
                            routes.push(ViewRoute {
                                controller: view_controller.clone(),
                                action: action.to_string(),
                                path: format!("/{name}{suffix}"),
                            });
                        }
                    }
                }
                "member" | "member_route" => {
                    if args.len() >= 3 {
                        let resource = args[0].trim_matches('/');
                        routes.push(ViewRoute {
                            controller: view_controller.clone(),
                            action: args[2].clone(),
                            path: format!("/{resource}/:id/{}", args[1].trim_matches('/')),
                        });
                    }
                }
                "collection" | "collection_route" => {
                    if args.len() >= 3 {
                        let resource = args[0].trim_matches('/');
                        routes.push(ViewRoute {
                            controller: view_controller.clone(),
                            action: args[2].clone(),
                            path: format!("/{resource}/{}", args[1].trim_matches('/')),
                        });
                    }
                }
                // A controller registration adds no route; the data file does.
                "register_controller" => {}
                // POST/PUT/PATCH/DELETE routes do not render a browser page.
                "post" | "put" | "patch" | "delete" => {}
                _ => return None,
            }
        }
    }
    Some(routes)
}

/// Scan `routes.iron` data for GET routes that render a conventional view.
///
/// Mirrors the data grammar in `iron::route_data`: `root`, `get` and
/// `resources` map to view-scoped paths; other verbs and `redirect` do not
/// render a conventional view. Returns `None` for a source this scan cannot
/// model, so the caller falls back to an unscoped notice instead of naming
/// the wrong path.
fn data_view_routes(source: &str) -> Option<Vec<ViewRoute>> {
    let mut routes = Vec::new();
    for raw in source.lines() {
        let line = strip_data_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let verb = tokens.first()?.to_ascii_lowercase();
        match verb.as_str() {
            "root" => {
                if tokens.len() != 3 {
                    return None;
                }
                routes.push(ViewRoute {
                    controller: controller_view_name(tokens[1]),
                    action: tokens[2].to_string(),
                    path: "/".to_string(),
                });
            }
            "get" => {
                let valid = tokens.len() == 4
                    || (tokens.len() == 6 && tokens[4].eq_ignore_ascii_case("as"));
                if !valid {
                    return None;
                }
                routes.push(ViewRoute {
                    controller: controller_view_name(tokens[2]),
                    action: tokens[3].to_string(),
                    path: normalize_data_path(tokens[1])?,
                });
            }
            "resources" => {
                if tokens.len() != 3 {
                    return None;
                }
                let name = tokens[1].trim_matches('/');
                if name.is_empty() {
                    return None;
                }
                let controller = controller_view_name(tokens[2]);
                for (action, suffix) in [
                    ("index", ""),
                    ("new", "/new"),
                    ("show", "/:id"),
                    ("edit", "/:id/edit"),
                ] {
                    routes.push(ViewRoute {
                        controller: controller.clone(),
                        action: action.to_string(),
                        path: format!("/{name}{suffix}"),
                    });
                }
            }
            "post" | "put" | "patch" | "delete" | "head" | "options" => {
                let valid = tokens.len() == 4
                    || (tokens.len() == 6 && tokens[4].eq_ignore_ascii_case("as"));
                if !valid {
                    return None;
                }
            }
            "redirect" => {
                if tokens.len() != 3 {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(routes)
}

fn strip_data_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'#' && (index == 0 || bytes[index - 1].is_ascii_whitespace()) {
            return &line[..index];
        }
    }
    line
}

/// A data route path with one leading slash and no trailing slash, matching
/// `iron::route_data`.
fn normalize_data_path(path: &str) -> Option<String> {
    let mut normalized = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    if normalized.len() > 1 && normalized.ends_with('/') {
        normalized.pop();
    }
    let segments: Vec<&str> = normalized.split('/').collect();
    if let Some(index) = segments.iter().position(|segment| segment.starts_with('*')) {
        if index + 1 != segments.len() {
            return None;
        }
    }
    Some(normalized)
}

/// `HomeController` or `crate::controllers::AdminPostsController` to the view
/// directory name (`home`, `admin_posts`).
fn controller_view_name(type_name: &str) -> String {
    let base = type_name.rsplit("::").next().unwrap_or(type_name);
    let base = base.split('<').next().unwrap_or(base).trim();
    let chars: Vec<char> = base.chars().collect();
    let mut snake = String::new();
    for (index, ch) in chars.iter().enumerate() {
        if ch.is_uppercase() {
            let previous_lower_or_digit =
                index > 0 && (chars[index - 1].is_lowercase() || chars[index - 1].is_ascii_digit());
            let next_lower = index + 1 < chars.len() && chars[index + 1].is_lowercase();
            if index > 0
                && (previous_lower_or_digit || (chars[index - 1].is_uppercase() && next_lower))
            {
                snake.push('_');
            }
            snake.extend(ch.to_lowercase());
        } else {
            snake.push(*ch);
        }
    }
    snake
        .strip_suffix("_controller")
        .unwrap_or(&snake)
        .to_string()
}

fn route_closing_paren(input: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in input.char_indices() {
        if index < open {
            continue;
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn quoted_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '"' {
            continue;
        }
        let mut value = String::new();
        let mut escaped = false;
        for inner in chars.by_ref() {
            if escaped {
                value.push(inner);
                escaped = false;
            } else if inner == '\\' {
                escaped = true;
            } else if inner == '"' {
                break;
            } else {
                value.push(inner);
            }
        }
        args.push(value);
    }
    args
}

fn fingerprint_dir(root: &Path, extension: Option<&str>) -> Fingerprint {
    let mut fingerprint = Fingerprint::empty();
    let mut pending = vec![root.to_path_buf()];
    let mut buffer = Vec::new();
    while let Some(directory) = pending.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            if file_type.is_dir() {
                pending.push(path);
            } else if file_type.is_file() {
                let file_extension = path.extension().and_then(|value| value.to_str());
                if extension.is_none_or(|only| file_extension == Some(only)) {
                    fingerprint.mix(&path, &mut buffer);
                }
            }
        }
    }
    fingerprint
}

fn fingerprint_file(path: &Path) -> Fingerprint {
    if path.is_file() {
        let mut fingerprint = Fingerprint::empty();
        let mut buffer = Vec::new();
        fingerprint.mix(path, &mut buffer);
        fingerprint
    } else {
        Fingerprint::empty()
    }
}

/// Mixing constant. Keep in sync with the block mix in `hotreload::watch`.
const HASH_PRIME: u64 = 0x0000_0100_0000_01b3;

impl Fingerprint {
    fn mix(&mut self, path: &Path, buffer: &mut Vec<u8>) {
        let key = path.to_string_lossy().into_owned();
        self.mix_keyed(&key, path, buffer);
    }

    fn mix_keyed(&mut self, key: &str, path: &Path, buffer: &mut Vec<u8>) {
        // The mix is fixed in this source, so a fingerprint does not drift
        // between compiler versions, and it is not a security token.
        let mut hash = self.hash;
        feed(&mut hash, key.as_bytes());
        feed(&mut hash, b"\0");
        buffer.clear();
        let readable = std::fs::File::open(path)
            .and_then(|mut file| file.read_to_end(buffer))
            .is_ok();
        let mut file_hash = 0xcbf2_9ce4_8422_2325u64;
        if readable {
            feed(&mut hash, buffer);
            feed(&mut file_hash, buffer);
        } else {
            // An unreadable file still changes when it is replaced by a
            // readable one; mixing its name and a marker is enough.
            feed(&mut hash, b"<unreadable>");
            feed(&mut file_hash, b"<unreadable>");
        }
        self.hash = hash;
        self.files += 1;
        self.hashes.insert(key.to_string(), file_hash);
    }
}

/// Mix bytes in 32-byte blocks made of four independent 8-byte lanes, the
/// same mix as `hotreload::watch`.
fn feed(hash: &mut u64, bytes: &[u8]) {
    let (blocks, tail) = bytes.as_chunks::<32>();
    let mut lanes = [
        *hash,
        hash.rotate_left(17) ^ 0x9e37_79b9_7f4a_7c15,
        hash.rotate_left(33) ^ 0xbf58_476d_1ce4_e5b9,
        hash.rotate_left(49) ^ 0x94d0_49bb_1331_11eb,
    ];
    for block in blocks {
        let words = block.as_chunks::<8>().0;
        for (lane, word) in lanes.iter_mut().zip(words) {
            *lane = (lane.rotate_left(5) ^ u64::from_le_bytes(*word)).wrapping_mul(HASH_PRIME);
        }
    }
    let mut value = lanes[0]
        .rotate_left(1)
        .wrapping_add(lanes[1].rotate_left(11))
        .wrapping_add(lanes[2].rotate_left(21))
        .wrapping_add(lanes[3].rotate_left(31));
    mix8(&mut value, tail);
    *hash = value;
}

/// Finish with the original 8-byte step so a tail or a short path stays cheap.
fn mix8(hash: &mut u64, bytes: &[u8]) {
    let mut value = *hash;
    let (chunks, tail) = bytes.as_chunks::<8>();
    for chunk in chunks {
        let word = u64::from_le_bytes(*chunk);
        value = (value.rotate_left(5) ^ word).wrapping_mul(HASH_PRIME);
    }
    if !tail.is_empty() {
        let mut word = 0u64;
        for (index, byte) in tail.iter().enumerate() {
            word |= u64::from(*byte) << (index * 8);
        }
        value = (value.rotate_left(5) ^ word ^ (tail.len() as u64)).wrapping_mul(HASH_PRIME);
    }
    *hash = value;
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_dev_plan::RestartReason;

    struct Temp(PathBuf);

    impl Temp {
        fn new(label: &str) -> Temp {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "iron-cli-dev-{}-{label}-{:x}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_nanos() as u64)
                    .unwrap_or(0),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&root).unwrap();
            Temp(root)
        }

        fn write(&self, relative: &str, contents: &str) {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, contents).unwrap();
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_rust_edit_needs_a_restart() {
        let temp = Temp::new("rust");
        temp.write("src/main.rs", "fn main() {}");
        let before = ChangeStamp::scan(&temp.0);

        temp.write("src/main.rs", "fn main() { println!(\"hi\"); }");
        let after = ChangeStamp::scan(&temp.0);

        let changes = changes(&before, &after);
        assert_eq!(
            classify(&changes),
            Action::Restart {
                reason: RestartReason::Rust,
                replay: true
            }
        );
        assert!(!changes.views);
    }

    #[test]
    fn a_nested_rust_file_counts_and_views_do_not_restart() {
        let temp = Temp::new("nested");
        temp.write("src/main.rs", "fn main() {}");
        temp.write("src/controllers/posts.rs", "pub fn index() {}");
        temp.write("views/posts/index.html.erb", "<p>one</p>");
        let before = ChangeStamp::scan(&temp.0);

        temp.write("views/posts/index.html.erb", "<p>two</p>");
        let after_view = ChangeStamp::scan(&temp.0);
        let view_changes = changes(&before, &after_view);
        assert_eq!(classify(&view_changes), Action::Markup);
        assert!(view_changes.views);

        temp.write("src/controllers/posts.rs", "pub fn index() { }\n");
        let after_rust = ChangeStamp::scan(&temp.0);
        assert_eq!(
            classify(&changes(&after_view, &after_rust)),
            Action::Restart {
                reason: RestartReason::Rust,
                replay: true
            }
        );
    }

    #[test]
    fn a_manifest_config_or_env_edit_needs_a_restart() {
        let temp = Temp::new("manifest");
        temp.write("Cargo.toml", "[package]\nname = \"blog\"\n");
        temp.write("src/main.rs", "fn main() {}");
        temp.write(".env", "IRON_DATABASE=sqlite:one.db\n");
        let before = ChangeStamp::scan(&temp.0);

        temp.write("config/app.toml", "port = 3000\n");
        let config = ChangeStamp::scan(&temp.0);
        assert_eq!(
            classify(&changes(&before, &config)),
            Action::Restart {
                reason: RestartReason::Config,
                replay: false
            },
            "a new config file is a change"
        );

        temp.write(".env", "IRON_DATABASE=sqlite:two.db\n");
        let environment = ChangeStamp::scan(&temp.0);
        assert_eq!(
            classify(&changes(&config, &environment)),
            Action::Restart {
                reason: RestartReason::Env,
                replay: false
            },
            "a database URL change must restart the app"
        );
        assert!(!changes(&config, &environment).views);

        temp.write(
            "Cargo.toml",
            "[package]\nname = \"blog\"\nversion = \"0.2.0\"\n",
        );
        let manifest = ChangeStamp::scan(&temp.0);
        assert_eq!(
            classify(&changes(&environment, &manifest)),
            Action::Restart {
                reason: RestartReason::Manifest,
                replay: false
            }
        );

        let dotenv = Temp::new("dotenv");
        dotenv.write(
            ".env",
            "# a comment\nexport IRON_DEV_DOTENV_QUOTED=\"hello world\"\n\
             IRON_DEV_DOTENV_SINGLE='literal $value'\n\
             IRON_DEV_DOTENV_PLAIN=value # trailing comment\n\
             not a pair\n",
        );
        let mut command = Command::new("noop");
        apply_environment(&mut command, &dotenv.0);
        let loaded: std::collections::HashMap<_, _> = command
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(
            loaded.get("IRON_DEV_DOTENV_QUOTED").cloned().flatten(),
            Some("hello world".to_string())
        );
        assert_eq!(
            loaded.get("IRON_DEV_DOTENV_SINGLE").cloned().flatten(),
            Some("literal $value".to_string())
        );
        assert_eq!(
            loaded.get("IRON_DEV_DOTENV_PLAIN").cloned().flatten(),
            Some("value".to_string())
        );
    }

    #[test]
    fn a_same_size_rewrite_is_still_a_change() {
        let temp = Temp::new("same-size");
        temp.write("src/main.rs", "aa");
        let before = ChangeStamp::scan(&temp.0);
        temp.write("src/main.rs", "bb");
        let after = ChangeStamp::scan(&temp.0);
        assert_ne!(before, after);
        assert!(matches!(
            classify(&changes(&before, &after)),
            Action::Restart { .. }
        ));
    }

    #[test]
    fn a_missing_directory_is_an_empty_fingerprint() {
        let temp = Temp::new("missing");
        let stamp = ChangeStamp::scan(&temp.0);
        assert_eq!(stamp.rust.files(), 0);
        assert_eq!(stamp.config.files(), 0);
        assert_eq!(stamp.env.files(), 0);
        assert_eq!(stamp.views.files(), 0);
        assert_eq!(stamp.styles.files(), 0);
        assert_eq!(stamp.assets.files(), 0);
        assert_eq!(classify(&changes(&stamp, &stamp)), Action::Idle);
    }

    #[test]
    fn a_public_asset_change_refreshes_without_a_restart() {
        let temp = Temp::new("assets");
        temp.write("src/main.rs", "fn main() {}");
        temp.write("public/assets/app.js", "console.log('one');");
        let before = ChangeStamp::scan(&temp.0);

        temp.write("public/assets/app.js", "console.log('two');");
        let after = ChangeStamp::scan(&temp.0);

        let changes = changes(&before, &after);
        assert_eq!(classify(&changes), Action::Reload);
        assert!(!changes.views);
        assert!(changes.assets);
        assert!(!changes.styles);
    }

    #[test]
    fn a_stylesheet_change_is_a_style_refresh() {
        let temp = Temp::new("styles");
        temp.write("src/main.rs", "fn main() {}");
        temp.write("public/assets/app.css", "body { color: red; }");
        let before = ChangeStamp::scan(&temp.0);

        temp.write("public/assets/app.css", "body { color: blue; }");
        let after = ChangeStamp::scan(&temp.0);

        let changes = changes(&before, &after);
        assert_eq!(classify(&changes), Action::Styles);
        assert!(!changes.views);
        assert!(!changes.assets);
        assert!(changes.styles);
    }

    #[test]
    fn a_css_and_script_change_reloads_the_page() {
        let temp = Temp::new("styles-and-assets");
        temp.write("src/main.rs", "fn main() {}");
        temp.write("public/assets/app.css", "body { color: red; }");
        temp.write("public/assets/app.js", "console.log('one');");
        let before = ChangeStamp::scan(&temp.0);

        temp.write("public/assets/app.css", "body { color: blue; }");
        let style_only = ChangeStamp::scan(&temp.0);
        assert_eq!(classify(&changes(&before, &style_only)), Action::Styles);
        assert!(!changes(&before, &style_only).assets);

        temp.write("public/assets/app.js", "console.log('two');");
        let mixed = ChangeStamp::scan(&temp.0);
        assert_eq!(classify(&changes(&before, &mixed)), Action::Reload);
        assert!(changes(&before, &mixed).assets, "the caller must reload");
    }

    #[test]
    fn a_view_change_is_scoped_to_the_routes_that_render_it() {
        let temp = Temp::new("view-scope");
        temp.write("src/main.rs", "fn main() {}");
        temp.write(
            "src/routes.rs",
            "use crate::controllers::{HomeController, PostsController};\npub fn draw(app: &mut Application) {\n    app.root::<HomeController>(\"index\");\n    app.get::<HomeController>(\"/about\", \"about\");\n    app.get_named::<HomeController>(\"/contact\", \"contact\", \"contact\");\n    app.resources::<PostsController>(\"posts\");\n}\n",
        );
        temp.write("views/home/index.html.erb", "<h1>one</h1>");
        temp.write("views/home/about.html.erb", "<p>about</p>");
        temp.write("views/home/contact.html.erb", "<p>contact</p>");
        temp.write("views/layouts/application.html.erb", "<html></html>");
        temp.write("views/home/_form.html.erb", "<form></form>");
        temp.write("views/posts/page.html.erb", "<div>unrouted</div>");
        temp.write("views/posts/index.html.erb", "<ul></ul>");
        temp.write("views/posts/show.html.erb", "<article></article>");
        let base = ChangeStamp::scan(&temp.0);

        temp.write("views/home/about.html.erb", "<p>about two</p>");
        let about = ChangeStamp::scan(&temp.0);
        assert!(views_changed(&base, &about) && !restart_needed(&base, &about));
        assert_eq!(changed_view_paths(&temp.0, &base, &about), ["/about"]);

        temp.write("views/home/index.html.erb", "<h1>two</h1>");
        let both = ChangeStamp::scan(&temp.0);
        assert_eq!(changed_view_paths(&temp.0, &about, &both), ["/"]);
        assert_eq!(changed_view_paths(&temp.0, &base, &both), ["/about", "/"]);

        temp.write(
            "views/layouts/application.html.erb",
            "<html lang=\"en\"></html>",
        );
        let layout = ChangeStamp::scan(&temp.0);
        assert_eq!(
            changed_view_paths(&temp.0, &both, &layout),
            Vec::<String>::new(),
            "a layout affects every page"
        );

        temp.write("views/home/_form.html.erb", "<form><p></p></form>");
        let partial = ChangeStamp::scan(&temp.0);
        assert_eq!(
            changed_view_paths(&temp.0, &layout, &partial),
            Vec::<String>::new(),
            "a partial is not scoped"
        );

        temp.write("views/posts/page.html.erb", "<div>two</div>");
        let unrouted = ChangeStamp::scan(&temp.0);
        assert_eq!(
            changed_view_paths(&temp.0, &partial, &unrouted),
            Vec::<String>::new(),
            "a view with no GET route is not scoped"
        );

        temp.write("views/posts/show.html.erb", "<article>two</article>");
        let show = ChangeStamp::scan(&temp.0);
        assert_eq!(
            changed_view_paths(&temp.0, &unrouted, &show),
            ["/posts/:id"],
            "a resource show page keeps its URL pattern"
        );

        temp.write("views/posts/index.html.erb", "<ul><li></li></ul>");
        let posts_index = ChangeStamp::scan(&temp.0);
        assert_eq!(changed_view_paths(&temp.0, &show, &posts_index), ["/posts"]);
    }

    #[test]
    fn resource_routes_map_views_by_controller_directory_not_resource_name() {
        let temp = Temp::new("resource-view-scope");
        temp.write("src/main.rs", "fn main() {}");
        temp.write(
            "src/routes.rs",
            "use crate::controllers::BlogPostsController;\npub fn draw(app: &mut Application) {\n    app.resources::<BlogPostsController>(\"posts\");\n    app.member::<BlogPostsController>(\"posts\", \"preview\", \"preview\");\n    app.collection::<BlogPostsController>(\"posts\", \"archive\", \"archive\");\n}\n",
        );
        temp.write("views/blog_posts/index.html.erb", "<ul></ul>");
        temp.write("views/blog_posts/show.html.erb", "<article></article>");
        temp.write("views/blog_posts/preview.html.erb", "<p>preview</p>");
        temp.write("views/blog_posts/archive.html.erb", "<p>archive</p>");
        temp.write("views/posts/index.html.erb", "<ul>wrong dir</ul>");
        let base = ChangeStamp::scan(&temp.0);

        temp.write("views/blog_posts/show.html.erb", "<article>two</article>");
        let show = ChangeStamp::scan(&temp.0);
        assert_eq!(changed_view_paths(&temp.0, &base, &show), ["/posts/:id"]);

        temp.write("views/blog_posts/preview.html.erb", "<p>preview two</p>");
        let preview = ChangeStamp::scan(&temp.0);
        assert_eq!(
            changed_view_paths(&temp.0, &show, &preview),
            ["/posts/:id/preview"]
        );

        temp.write("views/blog_posts/archive.html.erb", "<p>archive two</p>");
        let archive = ChangeStamp::scan(&temp.0);
        assert_eq!(
            changed_view_paths(&temp.0, &preview, &archive),
            ["/posts/archive"]
        );

        temp.write("views/posts/index.html.erb", "<ul>wrong dir two</ul>");
        let wrong = ChangeStamp::scan(&temp.0);
        assert_eq!(
            changed_view_paths(&temp.0, &archive, &wrong),
            Vec::<String>::new(),
            "the resource name is not the controller's view directory"
        );
    }

    #[test]
    fn unsupported_route_constructs_fall_back_to_an_unscoped_view_notice() {
        let temp = Temp::new("view-scope-fallback");
        temp.write("src/main.rs", "fn main() {}");
        temp.write(
            "src/routes.rs",
            "pub fn draw(app: &mut Application) {\n    app.scope(\"/admin\", |app| {\n        app.get::<AdminController>(\"/users\", \"index\");\n    });\n}\n",
        );
        temp.write("views/admin/users/index.html.erb", "one");
        let before = ChangeStamp::scan(&temp.0);
        temp.write("views/admin/users/index.html.erb", "two");
        let after = ChangeStamp::scan(&temp.0);
        assert_eq!(
            changed_view_paths(&temp.0, &before, &after),
            Vec::<String>::new(),
            "an unmodelled scope must not name the wrong path"
        );

        std::fs::remove_file(temp.0.join("src/routes.rs")).unwrap();
        assert_eq!(
            changed_view_paths(&temp.0, &before, &after),
            Vec::<String>::new(),
            "a missing route table falls back to all pages"
        );
    }

    #[test]
    fn route_data_views_are_scoped_like_compiled_routes() {
        let temp = Temp::new("data-scope");
        temp.write("src/main.rs", "fn main() {}");
        temp.write(
            "src/routes.rs",
            "pub fn draw(app: &mut Application) {\n    app.register_controller::<HomeController>();\n    app.apply_routes_data(include_str!(\"../routes.iron\"));\n}\n",
        );
        temp.write(
            "routes.iron",
            "# data routes\nroot HomeController index\nget /about HomeController index\nget /contact HomeController contact as contact\nresources posts PostsController\npost /notes NotesController create\nredirect /old /new\n",
        );
        temp.write("views/home/index.html.erb", "<h1>one</h1>");
        temp.write("views/home/contact.html.erb", "<p>contact</p>");
        temp.write("views/posts/index.html.erb", "<ul></ul>");
        temp.write("views/posts/show.html.erb", "<article></article>");
        temp.write("views/layouts/application.html.erb", "<html></html>");
        let base = ChangeStamp::scan(&temp.0);

        temp.write("views/home/index.html.erb", "<h1>two</h1>");
        let index = ChangeStamp::scan(&temp.0);
        assert_eq!(changed_view_paths(&temp.0, &base, &index), ["/", "/about"]);

        temp.write("views/home/contact.html.erb", "<p>contact two</p>");
        let contact = ChangeStamp::scan(&temp.0);
        assert_eq!(changed_view_paths(&temp.0, &index, &contact), ["/contact"]);

        temp.write("views/posts/show.html.erb", "<article>two</article>");
        let show = ChangeStamp::scan(&temp.0);
        assert_eq!(changed_view_paths(&temp.0, &contact, &show), ["/posts/:id"]);

        temp.write("views/posts/index.html.erb", "<ul><li></li></ul>");
        let posts_index = ChangeStamp::scan(&temp.0);
        assert_eq!(changed_view_paths(&temp.0, &show, &posts_index), ["/posts"]);

        temp.write(
            "views/layouts/application.html.erb",
            "<html lang=\"en\"></html>",
        );
        let layout = ChangeStamp::scan(&temp.0);
        assert_eq!(
            changed_view_paths(&temp.0, &posts_index, &layout),
            Vec::<String>::new(),
            "a layout affects every page"
        );
    }

    #[test]
    fn route_data_scoping_falls_back_when_data_is_unmodelled() {
        assert_eq!(
            data_view_routes("post /notes NotesController create\nredirect /old /new\n"),
            Some(Vec::new()),
            "non-GET routes render no conventional view"
        );
        assert_eq!(
            data_view_routes("GET /about/ HomeController index\n").expect("get")[0].path,
            "/about"
        );
        assert_eq!(data_view_routes("root HomeController\n"), None);
        assert_eq!(data_view_routes("nonsense HomeController index\n"), None);

        let temp = Temp::new("data-scope-bad");
        temp.write("src/main.rs", "fn main() {}");
        temp.write("routes.iron", "root HomeController index\n");
        temp.write("views/home/index.html.erb", "one");
        let base = ChangeStamp::scan(&temp.0);
        temp.write("views/home/index.html.erb", "two");
        let changed = ChangeStamp::scan(&temp.0);
        assert_eq!(changed_view_paths(&temp.0, &base, &changed), ["/"]);

        temp.write(
            "routes.iron",
            "root HomeController index\nnonsense command here\n",
        );
        assert_eq!(
            changed_view_paths(&temp.0, &base, &changed),
            Vec::<String>::new(),
            "an unknown data command must not scope narrowly"
        );
    }

    #[test]
    fn controller_type_names_map_to_view_directories() {
        assert_eq!(controller_view_name("HomeController"), "home");
        assert_eq!(
            controller_view_name("crate::controllers::PostsController"),
            "posts"
        );
        assert_eq!(controller_view_name("AdminUsersController"), "admin_users");
        assert_eq!(
            controller_view_name("crate::admin::HTTPServerController"),
            "http_server"
        );
    }

    #[test]
    fn a_template_and_stylesheet_edit_is_one_combined_generation() {
        let temp = Temp::new("markup-style");
        temp.write("src/main.rs", "fn main() {}");
        temp.write(
            "src/routes.rs",
            "pub fn draw(app: &mut Application) {\n    app.root::<HomeController>(\"index\");\n}\n",
        );
        temp.write("views/home/index.html.erb", "one");
        temp.write("public/app.css", "body { color: red; }");
        let before = ChangeStamp::scan(&temp.0);
        temp.write("views/home/index.html.erb", "two");
        temp.write("public/app.css", "body { color: blue; }");
        let after = ChangeStamp::scan(&temp.0);
        assert!(views_changed(&before, &after));
        assert!(styles_changed(&before, &after));
        assert!(!assets_changed(&before, &after));
        assert!(!restart_needed(&before, &after));

        let status = hotreload_axum::LiveReload::new();
        status.markup_styles_paths(changed_view_paths(&temp.0, &before, &after));
        let value: serde_json::Value = serde_json::from_str(&status.status_json()).unwrap();
        assert_eq!(value["change"], "markup-style");
        assert_eq!(value["generation"], 1);
        assert_eq!(value["mode"], "reload");
        assert_eq!(value["paths"], serde_json::json!(["/"]));

        temp.write("public/gate-asset.txt", "asset");
        let with_asset = ChangeStamp::scan(&temp.0);
        assert!(assets_changed(&after, &with_asset));
        status.bump();
        let value: serde_json::Value = serde_json::from_str(&status.status_json()).unwrap();
        assert_eq!(value["change"], "asset");
        assert_eq!(value["paths"], serde_json::json!([]));
    }

    #[test]
    fn a_late_second_save_in_a_burst_joins_the_first_generation() {
        let temp = Temp::new("burst");
        temp.write("views/home/index.html.erb", "one");
        temp.write("public/app.css", "body { color: red; }");
        let before = ChangeStamp::scan(&temp.0);
        temp.write("views/home/index.html.erb", "two");
        let view_only = ChangeStamp::scan(&temp.0);
        temp.write("public/app.css", "body { color: blue; }");
        let both = ChangeStamp::scan(&temp.0);
        let mut scans = 0;
        let settled = settle_save_burst(
            view_only.clone(),
            || {
                scans += 1;
                if scans == 1 {
                    view_only.clone()
                } else {
                    both.clone()
                }
            },
            || {},
        );
        assert_eq!(scans, 2 + BURST_QUIET_STEPS);
        assert!(views_changed(&before, &settled));
        assert!(styles_changed(&before, &settled));
    }

    #[test]
    fn a_mid_write_core_snapshot_settles_to_the_final_state() {
        let temp = Temp::new("core-burst");
        temp.write("core/app.up", "version \"0\"\n");
        let before = core::snapshot(&temp.0);
        temp.write("core/app.up", "");
        let mid_write = core::snapshot(&temp.0);
        temp.write("core/app.up", "version \"0\"\n\n# changed\n");
        let final_state = core::snapshot(&temp.0);
        let mut scans = 0;
        let settled = settle_core_snapshot(
            mid_write.clone(),
            || {
                scans += 1;
                if scans == 1 {
                    mid_write.clone()
                } else {
                    final_state.clone()
                }
            },
            || {},
        );
        assert_eq!(scans, 2 + BURST_QUIET_STEPS);
        assert_ne!(settled, before);
        assert_eq!(settled, final_state);
    }

    #[test]
    fn only_rust_changes_use_the_replay_path() {
        let temp = Temp::new("rust-only");
        temp.write(
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        );
        temp.write("src/main.rs", "fn main() {}");
        let before = ChangeStamp::scan(&temp.0);
        temp.write("src/main.rs", "fn main() { println!(\"hi\"); }");
        let after_rust = ChangeStamp::scan(&temp.0);
        assert_eq!(
            classify(&changes(&before, &after_rust)),
            Action::Restart {
                reason: RestartReason::Rust,
                replay: true
            }
        );
        temp.write(
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.2.0\"\n",
        );
        let after_manifest = ChangeStamp::scan(&temp.0);
        assert!(
            matches!(
                classify(&changes(&after_rust, &after_manifest)),
                Action::Restart {
                    reason: RestartReason::Manifest,
                    replay: false
                }
            ),
            "manifest edits must run cargo"
        );
        temp.write("config/app.toml", "x = 1");
        let after_config = ChangeStamp::scan(&temp.0);
        assert_eq!(
            classify(&changes(&after_manifest, &after_config)),
            Action::Restart {
                reason: RestartReason::Config,
                replay: false
            }
        );
    }

    #[test]
    fn route_data_changes_load_without_a_restart() {
        let temp = Temp::new("route-data");
        temp.write("src/main.rs", "fn main() {}");
        temp.write("routes.iron", "root HomeController index\n");
        let before = ChangeStamp::scan(&temp.0);
        temp.write(
            "routes.iron",
            "root HomeController index\nget /about HomeController index\n",
        );
        let after = ChangeStamp::scan(&temp.0);
        assert!(routes_data_changed(&before, &after));
        assert!(!restart_needed(&before, &after));
        assert!(!before.rust_only_changed(&after));
    }

    #[test]
    fn only_rust_files_under_src_restart() {
        let temp = Temp::new("non-rust");
        temp.write("src/main.rs", "fn main() {}");
        temp.write("src/notes.txt", "one");
        let before = ChangeStamp::scan(&temp.0);
        temp.write("src/notes.txt", "two");
        let after = ChangeStamp::scan(&temp.0);
        let changes = changes(&before, &after);
        assert!(!changes.rust);
        assert_eq!(classify(&changes), Action::Idle);
    }

    #[test]
    fn the_package_name_is_read_from_the_package_section() {
        assert_eq!(
            package_name("[package]\nname = \"blog\"\nversion = \"0.1.0\"\n").as_deref(),
            Some("blog")
        );
        assert_eq!(
            package_name("[workspace]\nmembers = [\"blog\"]\n").as_deref(),
            None
        );
        assert_eq!(
            package_name("[dependencies]\nname = \"iron\"\n").as_deref(),
            None
        );
    }

    #[test]
    fn the_poll_interval_stays_within_the_reload_budget() {
        assert!(
            POLL <= Duration::from_millis(40),
            "iron dev polls every {POLL:?}; the reload budget allows 40 ms to detect a save"
        );
        assert!(POLL > Duration::ZERO);
    }

    #[test]
    fn a_saved_rust_file_is_detected_promptly() {
        // This mirrors one watcher tick: save, sleep one poll interval,
        // rescan. Saving just before the sleep is the worst phase of the
        // interval, so this median is an upper bound on the average
        // save-to-detect time.
        let temp = Temp::new("poll");
        temp.write("src/main.rs", "fn main() { let version = 0; }");
        let mut latencies = Vec::new();
        for version in 1..=12 {
            let before = ChangeStamp::scan(&temp.0);
            let saved = Instant::now();
            temp.write(
                "src/main.rs",
                &format!("fn main() {{ let version = {version}; }}"),
            );
            loop {
                std::thread::sleep(POLL);
                let after = ChangeStamp::scan(&temp.0);
                if matches!(classify(&changes(&before, &after)), Action::Restart { .. }) {
                    latencies.push(saved.elapsed());
                    break;
                }
                assert!(
                    saved.elapsed() < Duration::from_secs(2),
                    "a saved Rust file was not detected"
                );
            }
        }
        latencies.sort();
        let p50 = latencies[latencies.len() / 2];
        println!("save-to-detect p50: {:.1} ms", p50.as_secs_f64() * 1000.0);
        // Four times the 40 ms budget leaves room for slow CI machines. The
        // old 250 ms poll sat well above this bound.
        assert!(
            p50 <= Duration::from_millis(120),
            "save-to-detect p50 is {:.1} ms",
            p50.as_secs_f64() * 1000.0
        );
    }

    #[test]
    fn panic_headers_are_parsed_with_their_source_location() {
        let header = parse_panic_header(
            "thread 'tokio-runtime-worker' (48213) panicked at src/controllers/home.rs:34:9:",
        )
        .unwrap();
        assert_eq!(header.thread, "tokio-runtime-worker");
        assert_eq!(header.location, "src/controllers/home.rs:34:9");
        assert_eq!(header.message, None);

        let older = parse_panic_header("thread 'main' panicked at C:\\src\\home.rs:12:5:").unwrap();
        assert_eq!(older.thread, "main");
        assert_eq!(older.location, "C:\\src\\home.rs:12:5");
        assert_eq!(older.message, None);

        let legacy =
            parse_panic_header("thread 'main' panicked at 'boom', src/lib.rs:7:1").unwrap();
        assert_eq!(legacy.location, "src/lib.rs:7:1");
        assert_eq!(legacy.message.as_deref(), Some("boom"));

        assert!(parse_panic_header("   1: std::panicking::begin_panic").is_none());
        assert!(parse_panic_header("not a panic").is_none());
        assert!(parse_panic_header("thread 'main' panicked at somewhere").is_none());
    }

    #[test]
    fn the_panic_watcher_reports_the_header_and_then_the_message() {
        let mut watcher = PanicWatcher::new();
        assert_eq!(
            watcher
                .line("thread 'main' (7) panicked at src/controllers/home.rs:34:9:")
                .as_deref(),
            Some("Panic in thread 'main' at src/controllers/home.rs:34:9")
        );
        assert_eq!(
            watcher
                .line("called `Option::unwrap()` on a `None` value")
                .as_deref(),
            Some(
                "Panic in thread 'main' at src/controllers/home.rs:34:9: called `Option::unwrap()` on a `None` value"
            )
        );
        assert_eq!(watcher.line("stack backtrace:"), None);
        assert_eq!(watcher.line("   0: std::panicking::begin_panic"), None);

        // A backtrace right after the header must not become the message.
        assert!(watcher
            .line("thread 'worker' panicked at src/jobs.rs:3:1:")
            .is_some());
        assert_eq!(watcher.line("stack backtrace:"), None);
        assert_eq!(watcher.line("   0: start_thread"), None);
        assert_eq!(watcher.line("   at src/jobs.rs:9:4"), None);

        // Legacy format carries the message on the header line.
        assert_eq!(
            watcher
                .line("thread 'main' panicked at 'boom', src/lib.rs:7:1")
                .as_deref(),
            Some("Panic in thread 'main' at src/lib.rs:7:1: boom")
        );
    }

    #[test]
    fn only_an_exit_status_counts_as_the_child_exiting() {
        assert!(!child_exited(Ok(None)));
        assert!(!child_exited(Err("status check failed".to_string())));
        #[cfg(windows)]
        let status = std::process::Command::new("cmd")
            .args(["/C", "exit 0"])
            .status()
            .unwrap();
        #[cfg(not(windows))]
        let status = std::process::Command::new("sh")
            .args(["-c", "exit 0"])
            .status()
            .unwrap();
        assert!(child_exited(Ok(Some(status))));
    }
}
