//! Browser live refresh and build feedback for an Axum host.
//!
//! [`LiveReload`] adds five host routes (`/__hotreload/state`,
//! `/__hotreload/status`, `/__hotreload/events`, `/__hotreload.js` and
//! `POST /__hotreload/report`) and injects a small client into eligible HTML
//! responses. A host calls [`LiveReload::markup`] or
//! [`LiveReload::markup_paths`] after a template refresh,
//! [`LiveReload::markup_styles`] or [`LiveReload::markup_styles_paths`] for a
//! template and stylesheet edit together, [`LiveReload::bump`] after a generic
//! or asset refresh, [`LiveReload::styles`] after a stylesheet-only change, or
//! [`LiveReload::begin`], [`LiveReload::success`] and [`LiveReload::failure`]
//! around a rebuild. The client opens an EventSource on
//! `/__hotreload/events` with a 10 s heartbeat; a silent stream trips the 25 s
//! watchdog and falls back to the status poll. Status frames carry an opaque
//! session id for one server process; when a page sees a new session after a
//! restart, it reloads once into the new server instead of comparing a reset
//! generation. A markup or build generation
//! patches changed body text, attributes and `<template>` content in place,
//! and inline `<style>` text when the element count and attributes match, so
//! pages with application scripts keep their state; an asset change, a changed
//! script, a changed `<head>` or a different DOM shape reloads the page and
//! reports a reason code to the report endpoint. A full reload restores safe
//! form values, focus, selection and scroll. A stylesheet generation rewrites
//! the same-origin stylesheet links in place, a markup-style generation swaps
//! styles then patches markup, and a failed build shows the compiler error in
//! an overlay while the old page keeps serving.
//!
//! The layer is deliberately conservative. It does not touch non-HTML,
//! compressed, empty, `HEAD`, `1xx`, `204` or `304` responses; chunked HTML is
//! buffered up to the configurable cap (8 MiB by default,
//! [`LiveReload::with_max_html_bytes`]). A page with a Content-Security-Policy
//! is supported without disabling it. When its policy already allows the
//! client, the overlay style and the host connections, the policy is left
//! byte-for-byte unchanged. Otherwise the only additions are one SHA-256 hash
//! for exactly the refresh client, one hash for the overlay stylesheet
//! `<style>` element (only when inline styles are not already allowed), and
//! one `connect-src` path each for the push stream, status poll and report
//! endpoint, only where the existing policy lacks them. It never adds
//! `'unsafe-inline'` to a stricter policy, a host wildcard or a whole-origin
//! connection. A CSP that contains a comma (a policy list, or a URL with a
//! comma) and a sandbox without both `allow-scripts` and `allow-same-origin`
//! are left alone.

use std::convert::Infallible;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use std::path::{Path, PathBuf};

use axum::body::{to_bytes, Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{header, HeaderName, HeaderValue, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use futures_util::StreamExt as _;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use crate::decisions::{bound_report_generation, RELOAD_REASONS};
use crate::trace::{
    trace_file_with_reload_id, write_trace_file, TraceEvent, TraceRing, TRACE_FILE_CAP_BYTES,
};

const STATE_PATH: &str = "/__hotreload/state";
const STATUS_PATH: &str = "/__hotreload/status";
const EVENTS_PATH: &str = "/__hotreload/events";
const REPORT_PATH: &str = "/__hotreload/report";
const TRACE_PATH: &str = "/__hotreload/trace";
const SCRIPT_PATH: &str = "/__hotreload.js";
const MAX_HTML_BYTES: usize = 8 * 1024 * 1024;
const MAX_ERROR_BYTES: usize = 16 * 1024;
const MAX_REPORT_BYTES: usize = 1024;
const DEFAULT_HEARTBEAT: Duration = Duration::from_secs(10);

// Every reason code a browser client may report lives in
// `crate::decisions::RELOAD_REASONS`; the client and the server check the
// same set, and an unknown code is refused.
const LIVE_RELOAD_SCRIPT: &str = include_str!("live.js");
const LIVE_RELOAD_STYLE: &str = include_str!("live.css");

/// The client stylesheet with line endings normalized, so its CSP hash is the
/// same on every checkout.
fn client_style() -> &'static str {
    static STYLE: OnceLock<String> = OnceLock::new();
    STYLE.get_or_init(|| LIVE_RELOAD_STYLE.replace("\r\n", "\n"))
}

/// The refresh client with the style placeholder replaced by the JSON string
/// of live.css and line endings normalized, so its CSP hash is the same on
/// every checkout. HTML parsing normalizes CRLF before the script runs;
/// hashing the normalized text keeps the allowlist in step with it.
fn client_script() -> &'static str {
    static SCRIPT: OnceLock<String> = OnceLock::new();
    SCRIPT.get_or_init(|| {
        let style = serde_json::to_string(client_style()).unwrap_or_else(|_| "\"\"".to_string());
        LIVE_RELOAD_SCRIPT
            .replace("\r\n", "\n")
            .replace("\"__HOTRELOAD_STYLE__\"", &style)
    })
}

/// The CSP hash source for the exact inline client, without the quotes.
fn client_script_hash() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| {
        let digest = Sha256::digest(client_script().as_bytes());
        format!("sha256-{}", BASE64.encode(digest))
    })
}

/// The CSP hash source for the exact inline client stylesheet, without quotes.
fn client_style_hash() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| {
        let digest = Sha256::digest(client_style().as_bytes());
        format!("sha256-{}", BASE64.encode(digest))
    })
}

/// Why the generation changed: a full page reload or a stylesheet swap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Reload,
    Styles,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Reload => "reload",
            Mode::Styles => "styles",
        }
    }
}

/// What changed for a reload generation. `Markup` may patch in place;
/// `Asset` and `Build` replace the document and run its scripts again;
/// `Style` swaps stylesheet links.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Change {
    #[default]
    Build,
    Asset,
    Markup,
    MarkupStyle,
    Style,
}

impl Change {
    fn as_str(self) -> &'static str {
        match self {
            Change::Build => "build",
            Change::Asset => "asset",
            Change::Markup => "markup",
            Change::MarkupStyle => "markup-style",
            Change::Style => "style",
        }
    }
}

/// The last full-reload reason reported by a browser client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReloadReport {
    pub reason: String,
    pub generation: u64,
    pub reload_id: u64,
    pub tag: String,
}

/// A snapshot of the development host's build state.
#[derive(Clone, Debug, Default)]
struct Status {
    /// Opaque id of the server process that owns this status. Generations
    /// start again at zero in a new process, so a client compares generations
    /// only inside one session.
    session: String,
    generation: u64,
    building: bool,
    error: Option<String>,
    /// A panic or failed request from the serving generation. Unlike `error`
    /// this is not a build failure: the page stays loaded under the overlay.
    runtime_error: Option<String>,
    last_build_ms: Option<u64>,
    mode: Mode,
    change: Change,
    /// URL pathnames whose view changed for the latest markup generation. An
    /// empty list means every page may have changed.
    paths: Vec<String>,
    /// The last fallback reload reported through `/__hotreload/report`.
    last_reload: Option<ReloadReport>,
    /// Monotonic id shared by the status events of one reload generation.
    trace_reload_id: u64,
    /// Tag of the newest trace event; carried by every status stream frame.
    trace_tag: Option<String>,
}

#[derive(Clone)]
struct StatusExtension(Arc<dyn Fn() -> serde_json::Value + Send + Sync>);

impl StatusExtension {
    fn value(&self) -> serde_json::Value {
        (self.0)()
    }
}

impl fmt::Debug for StatusExtension {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("StatusExtension")
    }
}

#[derive(Clone)]
struct RouteProvider(Arc<dyn Fn() -> Vec<String> + Send + Sync>);

impl RouteProvider {
    fn paths(&self) -> Vec<String> {
        (self.0)()
    }
}

impl fmt::Debug for RouteProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("RouteProvider")
    }
}

#[derive(Clone)]
struct ArtifactProvider(Arc<dyn Fn() -> Option<String> + Send + Sync>);

impl ArtifactProvider {
    fn identity(&self) -> Option<String> {
        (self.0)()
    }
}

impl fmt::Debug for ArtifactProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactProvider")
    }
}

/// Response header carrying the fixed artifact identity of the primary
/// generation, when the host provides one.
pub const ARTIFACT_HEADER: &str = "x-hotreload-artifact";

/// A reusable live-refresh and build-feedback handle for an Axum host.
///
/// The handle is cheap to clone. The host keeps one clone for its watcher and
/// gives another to [`LiveReload::wrap`].
#[derive(Clone, Debug)]
pub struct LiveReload {
    status: Arc<Mutex<Status>>,
    subscribers: Arc<Mutex<Vec<mpsc::Sender<String>>>>,
    max_html_bytes: usize,
    heartbeat: Duration,
    status_extension: Option<StatusExtension>,
    route_provider: Option<RouteProvider>,
    artifact_provider: Option<ArtifactProvider>,
    trace: Arc<Mutex<TraceRing>>,
    trace_file: Option<PathBuf>,
}

impl Default for LiveReload {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveReload {
    /// Create a handle at generation zero with no build running.
    pub fn new() -> Self {
        let status = Status {
            session: new_session_id(),
            ..Status::default()
        };
        Self {
            status: Arc::new(Mutex::new(status)),
            subscribers: Arc::new(Mutex::new(Vec::new())),
            max_html_bytes: MAX_HTML_BYTES,
            heartbeat: DEFAULT_HEARTBEAT,
            status_extension: None,
            route_provider: None,
            artifact_provider: None,
            trace: Arc::new(Mutex::new(TraceRing::new())),
            trace_file: None,
        }
    }

    /// Merge a host-provided JSON object into every status snapshot.
    ///
    /// The generic CLI uses this to expose the reload journal, health result,
    /// route diff, generation counts and drain state on `/__hotreload/status`
    /// without making the Axum live-refresh layer depend on the reloader.
    pub fn with_status_extension<F>(mut self, extension: F) -> Self
    where
        F: Fn() -> serde_json::Value + Send + Sync + 'static,
    {
        self.status_extension = Some(StatusExtension(Arc::new(extension)));
        self
    }

    /// Set a dynamic source of the primary artifact identity, for example the
    /// `artifact_identity` field of the reload journal. The value is sent in
    /// the `ARTIFACT_HEADER` response header and should also be exposed in
    /// the host status extension.
    pub fn with_artifact_provider<F>(mut self, provider: F) -> Self
    where
        F: Fn() -> Option<String> + Send + Sync + 'static,
    {
        self.artifact_provider = Some(ArtifactProvider(Arc::new(provider)));
        self
    }

    /// Set a dynamic source of route pathnames from the serving worker
    /// manifest. A successful build fills `status.paths` with these paths, and
    /// an unscoped markup refresh uses them as its route scope so the client's
    /// `skipForRoute` check applies to every adapter.
    pub fn with_route_provider<F>(mut self, provider: F) -> Self
    where
        F: Fn() -> Vec<String> + Send + Sync + 'static,
    {
        self.route_provider = Some(RouteProvider(Arc::new(provider)));
        self
    }

    /// Create a handle whose generation counter starts at `generation`.
    ///
    /// The generic CLI starts at 1 to match the reloader's first published
    /// generation; a reload then advances both counters together.
    pub fn new_at_generation(generation: u64) -> Self {
        let live = Self::new();
        live.lock().generation = generation;
        live
    }

    /// Set the HTML injection cap in bytes. The default is 8 MiB.
    ///
    /// An HTML response above the cap is passed through untouched. A chunked
    /// response is buffered only up to the cap; past it the buffered bytes
    /// and the rest of the stream are forwarded unchanged.
    pub fn with_max_html_bytes(mut self, max_html_bytes: usize) -> Self {
        self.max_html_bytes = max_html_bytes;
        self
    }

    /// Set how often a quiet event stream repeats the current status. The
    /// default is 10 seconds. A client that hears nothing uses its own
    /// watchdog and falls back to polling.
    pub fn with_heartbeat_interval(mut self, heartbeat: Duration) -> Self {
        self.heartbeat = heartbeat;
        self
    }

    /// Opt into writing the bounded trace ring to `path` when a client asks
    /// for `/__hotreload/trace`. The ring stays in memory when this is not set.
    pub fn with_trace_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.trace_file = Some(path.into());
        self
    }

    /// The configured trace file, if any.
    pub fn trace_file_path(&self) -> Option<&Path> {
        self.trace_file.as_deref()
    }

    /// The bounded in-memory trace ring entries, oldest first.
    pub fn trace_events(&self) -> Vec<TraceEvent> {
        self.trace
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .events()
    }

    /// The capped trace document for this session.
    pub fn trace_json(&self) -> String {
        self.trace
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .snapshot_json()
    }

    /// The capped trace document and its newest reload id, read under one
    /// ring lock.
    pub fn trace_snapshot(&self) -> (String, u64) {
        let ring = self
            .trace
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (ring.snapshot_json(), ring.latest_reload_id())
    }

    /// The newest trace reload id, or zero when the ring is empty.
    pub fn latest_trace_reload_id(&self) -> u64 {
        self.trace
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .latest_reload_id()
    }

    /// Tag of the newest recorded trace event.
    pub fn last_trace_tag(&self) -> Option<String> {
        self.trace
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .last_tag()
    }

    /// Write the capped trace ring to an explicit path.
    pub fn write_trace(&self, path: &Path) -> std::io::Result<String> {
        let ring = self
            .trace
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        write_trace_file(&ring, path, TRACE_FILE_CAP_BYTES)
    }

    fn record_trace(
        &self,
        reload_id: u64,
        generation: u64,
        stage: &'static str,
        event: &'static str,
    ) -> TraceEvent {
        self.trace
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .record(reload_id, generation, stage, event)
    }

    /// Fill `status.paths` from the route provider without changing the
    /// generation or refresh change. The CLI calls this after opening the
    /// first worker so the initial status already carries the manifest routes.
    pub fn sync_route_scope(&self) {
        let Some(provider) = &self.route_provider else {
            return;
        };
        let paths = sanitize_paths(provider.paths());
        let mut status = self.lock();
        status.paths = paths;
        self.publish(&mut status, "sync", "status");
    }

    /// Mark a build as started and clear the previous error.
    pub fn begin(&self) {
        let mut status = self.lock();
        status.building = true;
        status.error = None;
        self.publish(&mut status, "begin", "status");
    }

    /// Mark a build as successful.
    ///
    /// The generation increments, the error clears and the elapsed build time
    /// is recorded in milliseconds. An open page refreshes.
    pub fn success(&self, duration: Duration) {
        let scoped_paths = self
            .route_provider
            .as_ref()
            .map(|provider| sanitize_paths(provider.paths()))
            .unwrap_or_default();
        let mut status = self.lock();
        status.building = false;
        status.error = None;
        status.runtime_error = None;
        status.mode = Mode::Reload;
        status.change = Change::Build;
        status.paths = scoped_paths;
        status.generation = status.generation.saturating_add(1);
        status.trace_reload_id = status.trace_reload_id.saturating_add(1);
        status.last_build_ms = Some(u64::try_from(duration.as_millis()).unwrap_or(u64::MAX));
        self.publish(&mut status, "success", "change");
    }

    /// Mark a candidate load as finished without changing the published
    /// generation. Canary mode uses this so the browser stops showing the
    /// building state while the primary page stays untouched.
    pub fn canary_loaded(&self, duration: Duration) {
        let mut status = self.lock();
        status.building = false;
        status.error = None;
        status.last_build_ms = Some(u64::try_from(duration.as_millis()).unwrap_or(u64::MAX));
        self.publish(&mut status, "canary-loaded", "status");
    }

    /// Mark a rebuild whose artifact bytes did not change as finished.
    ///
    /// The generation does not change and no swap happened, so an open page
    /// stops showing the building state without refreshing. The elapsed time
    /// is still recorded for the status view.
    pub fn artifact_unchanged(&self, duration: Duration) {
        let mut status = self.lock();
        status.building = false;
        status.error = None;
        status.last_build_ms = Some(u64::try_from(duration.as_millis()).unwrap_or(u64::MAX));
        self.publish(&mut status, "unchanged", "status");
    }

    /// Mark a build as failed.
    ///
    /// The generation does not change, so the browser keeps the old page. The
    /// error is pushed to the overlay.
    pub fn failure(&self, error: String) {
        let mut status = self.lock();
        status.building = false;
        status.error = Some(truncate_error(error));
        self.publish(&mut status, "failure", "status");
    }

    /// Record a runtime error from the serving application.
    ///
    /// The generation and the build `error` are left alone: the page stays
    /// loaded and the overlay shows the panic or failed request. An identical
    /// message is not pushed again, so a panic in a hot loop does not flood
    /// the stream. The next successful build clears it.
    pub fn runtime_error(&self, message: String) {
        let message = truncate_error(message);
        let mut status = self.lock();
        if status.runtime_error.as_deref() == Some(message.as_str()) {
            return;
        }
        status.runtime_error = Some(message);
        self.publish(&mut status, "runtime-error", "status");
    }

    /// Mark a generic refresh such as a non-CSS asset change.
    ///
    /// The generation increments with `change: asset`, so the browser reloads
    /// the page and runs its scripts again. A refresh during a build waits:
    /// the successful build increments the generation, so the page refreshes
    /// once, not twice.
    pub fn bump(&self) {
        let mut status = self.lock();
        if status.building {
            return;
        }
        status.mode = Mode::Reload;
        status.change = Change::Asset;
        status.paths.clear();
        status.generation = status.generation.saturating_add(1);
        status.trace_reload_id = status.trace_reload_id.saturating_add(1);
        self.publish(&mut status, "asset", "change");
    }

    /// Mark a template or markup refresh for every page.
    ///
    /// The generation increments with `mode: reload` and `change: markup`, so
    /// an open page fetches the new HTML and patches changed text and
    /// attributes in place, keeping page script state. A changed script, head
    /// or DOM shape falls back to a reload. Identical markup on a clean
    /// baseline is a no-op. A refresh during a build waits, as with
    /// [`LiveReload::bump`].
    pub fn markup(&self) {
        self.markup_paths(Vec::new());
    }

    /// Mark a template refresh that affects only `paths` (URL pathnames such
    /// as `/about`). An empty list means every page may have changed. A page
    /// outside the list skips the HTML fetch and stays alive.
    pub fn markup_paths(&self, paths: Vec<String>) {
        let paths = if paths.is_empty() {
            self.route_provider
                .as_ref()
                .map(|provider| provider.paths())
                .unwrap_or_default()
        } else {
            paths
        };
        let mut status = self.lock();
        if status.building {
            return;
        }
        status.mode = Mode::Reload;
        status.change = Change::Markup;
        status.paths = sanitize_paths(paths);
        status.generation = status.generation.saturating_add(1);
        status.trace_reload_id = status.trace_reload_id.saturating_add(1);
        self.publish(&mut status, "markup", "change");
    }

    /// Mark a view plus stylesheet refresh in one generation.
    ///
    /// The generation increments with `mode: reload` and `change:
    /// markup-style`: an open page swaps its same-origin stylesheet links in
    /// place and then patches changed markup, so a template and CSS edit made
    /// together keeps page state. If the style lane cannot apply, the page
    /// reloads. A refresh during a build waits, as with [`LiveReload::bump`].
    pub fn markup_styles(&self) {
        self.markup_styles_paths(Vec::new());
    }

    /// Like [`LiveReload::markup_styles`], with the view pathnames whose
    /// markup changed. Styles still apply to every page; only the markup
    /// fetch is scoped to `paths`.
    pub fn markup_styles_paths(&self, paths: Vec<String>) {
        let paths = if paths.is_empty() {
            self.route_provider
                .as_ref()
                .map(|provider| provider.paths())
                .unwrap_or_default()
        } else {
            paths
        };
        let mut status = self.lock();
        if status.building {
            return;
        }
        status.mode = Mode::Reload;
        status.change = Change::MarkupStyle;
        status.paths = sanitize_paths(paths);
        status.generation = status.generation.saturating_add(1);
        status.trace_reload_id = status.trace_reload_id.saturating_add(1);
        self.publish(&mut status, "markup-style", "change");
    }

    /// Mark a stylesheet-only refresh.
    ///
    /// The generation increments with `mode: styles`, so an open page
    /// rewrites its same-origin stylesheet links and keeps its form state and
    /// scroll. A refresh during a build waits, as with [`LiveReload::bump`].
    ///
    /// A style-only refresh does not clear a previous build error: the old
    /// child is still serving, so the overlay stays until the next successful
    /// build.
    pub fn styles(&self) {
        let mut status = self.lock();
        if status.building {
            return;
        }
        status.mode = Mode::Styles;
        status.change = Change::Style;
        status.paths.clear();
        status.generation = status.generation.saturating_add(1);
        status.trace_reload_id = status.trace_reload_id.saturating_add(1);
        self.publish(&mut status, "style", "style-change");
    }

    /// The current generation.
    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    /// The last full-reload reason reported by a browser client.
    pub fn last_reload(&self) -> Option<ReloadReport> {
        self.lock().last_reload.clone()
    }

    /// Register one client and snapshot the current status under the same
    /// status lock. A publish cannot land between those two steps, so a stream
    /// never sends a newer snapshot before an older queued event. Closed
    /// clients are pruned when the next one connects, not only on a publish.
    fn subscribe_with_status(&self, sender: mpsc::Sender<String>) -> String {
        let mut status = self.lock();
        let mut subscribers = self
            .subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        subscribers.retain(|sender| !sender.is_closed());
        subscribers.push(sender);
        let trace = self.record_trace(
            status.trace_reload_id,
            status.generation,
            "initial",
            "status",
        );
        status.trace_tag = Some(trace.tag);
        status_json_value(&status, self.status_extension.as_ref())
    }

    /// Record one server trace event, then push the status object to every
    /// open client and drop closed channels.
    ///
    /// Called while the status lock is held, so the order of trace entries and
    /// pushed snapshots is the order of the mutations. A full channel is
    /// skipped: the client is busy and the next status will arrive.
    fn publish(&self, status: &mut Status, stage: &'static str, event: &'static str) {
        let trace = self.record_trace(status.trace_reload_id, status.generation, stage, event);
        status.trace_tag = Some(trace.tag);
        self.broadcast(status);
    }

    fn broadcast(&self, status: &Status) {
        let payload = status_json_value(status, self.status_extension.as_ref());
        let mut subscribers = self
            .subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        subscribers.retain(|sender| !sender.is_closed());
        for sender in subscribers.iter() {
            let _ = sender.try_send(payload.clone());
        }
    }

    fn heartbeat_json(&self) -> String {
        let mut status = self.lock();
        let trace = self.record_trace(
            status.trace_reload_id,
            status.generation,
            "heartbeat",
            "status",
        );
        status.trace_tag = Some(trace.tag);
        status_json_value(&status, self.status_extension.as_ref())
    }

    /// Serve one EventSource stream: the current status, then every change.
    /// A quiet stream repeats the current status every `heartbeat`, so a
    /// client behind a buffering proxy can tell a live stream from a silent
    /// one and fall back to polling.
    async fn events(&self) -> Response {
        let (sender, receiver) = mpsc::channel::<String>(64);
        let cleanup = SubscriptionGuard {
            subscribers: Arc::clone(&self.subscribers),
            sender: sender.clone(),
        };
        let initial = self.subscribe_with_status(sender);
        let heartbeat = self.heartbeat;
        let live = self.clone();
        let interval = tokio::time::interval_at(tokio::time::Instant::now() + heartbeat, heartbeat);
        let updates = futures_util::stream::unfold(receiver, |mut receiver| async move {
            receiver.recv().await.map(|json| (json, receiver))
        });
        let ticks = futures_util::stream::unfold(interval, move |mut interval| {
            let live = live.clone();
            async move {
                interval.tick().await;
                Some((live.heartbeat_json(), interval))
            }
        });
        let merged = futures_util::stream::select(updates, ticks)
            .map(|json| Ok::<Event, Infallible>(Event::default().data(json)));
        let stream = futures_util::stream::once(async move {
            Ok::<Event, Infallible>(Event::default().data(initial))
        })
        .chain(merged)
        .map(move |event| {
            // Keep the guard in the stream so dropping the response body on a
            // closed browser connection removes this subscriber at once.
            let _cleanup = &cleanup;
            event
        });
        let mut response = Sse::new(stream)
            .keep_alive(KeepAlive::default())
            .into_response();
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        // Ask buffering reverse proxies to pass each event through.
        response.headers_mut().insert(
            HeaderName::from_static("x-accel-buffering"),
            HeaderValue::from_static("no"),
        );
        response
    }

    /// The build state as the JSON object the browser client reads.
    pub fn status_json(&self) -> String {
        status_json(&self.status, self.status_extension.as_ref())
    }

    /// Add the live-refresh routes and HTML injection to `router`.
    ///
    /// The six paths are reserved:
    ///
    /// * `GET /__hotreload/state` returns the counter with `no-store`.
    /// * `GET /__hotreload/status` returns JSON build state with `no-store`.
    /// * `GET /__hotreload/events` streams build state as Server-Sent Events.
    /// * `POST /__hotreload/report` records a capped full-reload reason.
    /// * `GET /__hotreload/trace` returns the capped in-memory trace ring and
    ///   writes the configured trace file, if any. With `?save=1` it returns an
    ///   attachment named with the reload id and writes `<stem>-r<id><ext>`
    ///   when a trace file is configured.
    /// * `GET /__hotreload.js` returns the client with `no-store`.
    ///
    /// Existing routes and the fallback are kept. A duplicate reserved route
    /// is a normal Axum route conflict.
    pub fn wrap(self, router: Router) -> Router {
        let state_status = Arc::clone(&self.status);
        let state = get(move || {
            let status = Arc::clone(&state_status);
            async move {
                let mut response = Response::new(Body::from(
                    status
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .generation
                        .to_string(),
                ));
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                response.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                );
                response
            }
        });
        let status_status = Arc::clone(&self.status);
        let status_extension = self.status_extension.clone();
        let status = get(move || {
            let status = Arc::clone(&status_status);
            let status_extension = status_extension.clone();
            async move {
                let mut response =
                    Response::new(Body::from(status_json(&status, status_extension.as_ref())));
                response.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json; charset=utf-8"),
                );
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                response
            }
        });
        let script = get(|| async {
            let mut response = Response::new(Body::from(client_script()));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/javascript; charset=utf-8"),
            );
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        });
        let events_live = self.clone();
        let events = get(move || {
            let live = events_live.clone();
            async move { live.events().await }
        });
        let report_live = self.clone();
        let report = post(move |request: Request| {
            let live = report_live.clone();
            async move { live.accept_report(request).await }
        });
        let trace_live = self.clone();
        let trace = get(move |uri: Uri| {
            let live = trace_live.clone();
            async move {
                let query = uri.query().unwrap_or("");
                let save = query
                    .split('&')
                    .any(|pair| pair == "save=1" || pair == "download=1");
                let (body, reload_id) = live.trace_snapshot();
                if save {
                    if let Some(path) = live.trace_file_path() {
                        let named = trace_file_with_reload_id(path, reload_id);
                        if live.write_trace(&named).is_err() {
                            return plain_status(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "trace file write failed",
                            );
                        }
                    }
                } else if let Some(path) = live.trace_file_path() {
                    if live.write_trace(path).is_err() {
                        return plain_status(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "trace file write failed",
                        );
                    }
                }
                let mut response = Response::new(Body::from(body));
                response.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json; charset=utf-8"),
                );
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                if save {
                    let filename = format!("hotreload-trace-r{reload_id}.json");
                    if let Ok(value) =
                        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
                    {
                        response
                            .headers_mut()
                            .insert(header::CONTENT_DISPOSITION, value);
                    }
                }
                response
            }
        });
        router
            .route(STATE_PATH, state)
            .route(STATUS_PATH, status)
            .route(EVENTS_PATH, events)
            .route(REPORT_PATH, report)
            .route(TRACE_PATH, trace)
            .route(SCRIPT_PATH, script)
            .layer(axum::middleware::from_fn_with_state(
                self.clone(),
                live_reload_middleware,
            ))
    }

    /// Accept one capped reload report from a browser client.
    async fn accept_report(&self, request: Request) -> Response {
        let bytes = match to_bytes(request.into_body(), MAX_REPORT_BYTES).await {
            Ok(bytes) => bytes,
            Err(_) => {
                return plain_status(StatusCode::PAYLOAD_TOO_LARGE, "report body is too large")
            }
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return plain_status(StatusCode::BAD_REQUEST, "report must be JSON");
        };
        let Some(reason) = value.get("reason").and_then(|value| value.as_str()) else {
            return plain_status(StatusCode::BAD_REQUEST, "report needs a reason");
        };
        if !RELOAD_REASONS.contains(&reason) {
            return plain_status(StatusCode::BAD_REQUEST, "unknown reload reason");
        }
        let reported_generation = value
            .get("generation")
            .and_then(|value| value.as_u64())
            .unwrap_or(0);
        {
            let mut status = self.lock();
            // A report can never record a generation ahead of the server, so
            // `last_reload.generation` stays bounded by the live generation.
            let generation = bound_report_generation(reported_generation, status.generation);
            let reload_id = value
                .get("reload_id")
                .and_then(|value| value.as_u64())
                .filter(|id| *id > 0)
                .unwrap_or(status.trace_reload_id);
            let trace = self.record_trace(reload_id, generation, "report", "status");
            status.trace_tag = Some(trace.tag.clone());
            status.last_reload = Some(ReloadReport {
                reason: reason.to_string(),
                generation,
                reload_id,
                tag: trace.tag,
            });
            self.broadcast(&status);
        }
        plain_status(StatusCode::NO_CONTENT, "")
    }

    fn lock(&self) -> MutexGuard<'_, Status> {
        self.status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Removes one event-stream sender from the subscriber list when the browser
/// closes or the response stream is dropped. Without this guard a sender for a
/// closed client could stay in the list until the next publish.
struct SubscriptionGuard {
    subscribers: Arc<Mutex<Vec<mpsc::Sender<String>>>>,
    sender: mpsc::Sender<String>,
}

impl Drop for SubscriptionGuard {
    fn drop(&mut self) {
        let mut subscribers = self
            .subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        subscribers.retain(|sender| !sender.same_channel(&self.sender));
    }
}

/// A new opaque id for one server process's live-refresh session. The time,
/// process id and counter keep it distinct across restarts and across handles
/// created in one process.
fn new_session_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!(
        "{}-{:x}-{:x}",
        std::process::id(),
        nanos,
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn status_json(status: &Arc<Mutex<Status>>, extension: Option<&StatusExtension>) -> String {
    let status = status
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    status_json_value(&status, extension)
}

fn status_json_value(status: &Status, extension: Option<&StatusExtension>) -> String {
    let mut value = serde_json::json!({
        "session": status.session,
        "generation": status.generation,
        "building": status.building,
        "error": status.error,
        "runtime_error": status.runtime_error,
        "last_build_ms": status.last_build_ms,
        "mode": status.mode.as_str(),
        "change": status.change.as_str(),
        "paths": status.paths,
        "trace_tag": status.trace_tag,
        "last_reload": status.last_reload.as_ref().map(|report| serde_json::json!({
            "reason": report.reason,
            "generation": report.generation,
            "reload_id": report.reload_id,
            "tag": report.tag,
        })),
    });
    if let (Some(extension), Some(object)) = (extension, value.as_object_mut()) {
        if let serde_json::Value::Object(extra) = extension.value() {
            for (key, entry) in extra {
                // Core live-refresh fields such as `generation` stay owned by
                // the browser protocol; host fields that do not collide are
                // merged at the top level, and the full journal is available
                // as the extension's `journal` object.
                if !object.contains_key(&key) {
                    object.insert(key, entry);
                }
            }
        }
    }
    value.to_string()
}

/// Keep only safe URL pathnames for a route-scoped notice. One invalid path
/// makes the whole notice unscoped, so an affected page is never skipped.
fn sanitize_paths(paths: Vec<String>) -> Vec<String> {
    let mut cleaned: Vec<String> = Vec::new();
    for path in paths {
        let path = path.trim();
        if path.is_empty()
            || path.len() > 512
            || !path.starts_with('/')
            || path
                .chars()
                .any(|character| character.is_control() || character.is_whitespace())
        {
            return Vec::new();
        }
        if !cleaned.iter().any(|existing| existing == path) {
            cleaned.push(path.to_string());
        }
        if cleaned.len() >= 64 {
            return Vec::new();
        }
    }
    cleaned
}

/// A small status response for the report endpoint. Always no-store.
fn plain_status(status: StatusCode, message: &'static str) -> Response {
    let mut response = Response::new(Body::from(message));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Keep the overlay useful without letting a pathological compiler log fill
/// the status response. Truncate on a character boundary.
fn truncate_error(mut error: String) -> String {
    if error.len() <= MAX_ERROR_BYTES {
        return error;
    }
    let mut end = MAX_ERROR_BYTES;
    while !error.is_char_boundary(end) {
        end -= 1;
    }
    error.truncate(end);
    error.push_str("\n… (truncated)");
    error
}

/// Skip injection for HEAD: its body is empty by definition, and the headers
/// must describe the GET response.
async fn live_reload_middleware(
    State(live): State<LiveReload>,
    request: Request,
    next: Next,
) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
        .or_else(|| {
            request
                .uri()
                .authority()
                .map(|authority| authority.as_str().to_string())
        });
    let generation = live.generation();
    let limit = live.max_html_bytes;
    let artifact = live
        .artifact_provider
        .as_ref()
        .and_then(ArtifactProvider::identity);
    if request.method() == axum::http::Method::HEAD {
        let mut response = next.run(request).await;
        insert_artifact_header(response.headers_mut(), artifact.as_deref());
        return response;
    }
    inject_response(
        next.run(request).await,
        host.as_deref(),
        generation,
        limit,
        artifact.as_deref(),
    )
    .await
}

fn insert_artifact_header(headers: &mut axum::http::HeaderMap, artifact: Option<&str>) {
    if let Some(artifact) = artifact {
        if let Ok(value) = HeaderValue::from_str(artifact) {
            headers.insert(HeaderName::from_static(ARTIFACT_HEADER), value);
        }
    }
}

/// Add the live-refresh client to one response.
///
/// A host that already has its own middleware can call this directly. The
/// helper applies the same guards as [`LiveReload::wrap`]. Without a request
/// host it uses `'self'` as the `connect-src` fallback when a policy needs the
/// push stream and its fallback poll allowed.
pub async fn inject(response: Response) -> Response {
    inject_response(response, None, 0, MAX_HTML_BYTES, None).await
}

async fn inject_response(
    response: Response,
    host: Option<&str>,
    generation: u64,
    max_html_bytes: usize,
    artifact: Option<&str>,
) -> Response {
    let (mut parts, body) = response.into_parts();
    insert_artifact_header(&mut parts.headers, artifact);
    let is_html = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("text/html"));
    let no_body = parts.status.is_informational()
        || parts.status == StatusCode::NO_CONTENT
        || parts.status == StatusCode::NOT_MODIFIED;
    let length = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    let too_large = length.is_some_and(|length| length > max_html_bytes);
    if !is_html || no_body || too_large || parts.headers.contains_key(header::CONTENT_ENCODING) {
        return Response::from_parts(parts, body);
    }

    let bytes = match length {
        Some(_) => match to_bytes(body, max_html_bytes).await {
            Ok(bytes) => bytes,
            Err(error) => {
                return internal_error(format!("could not read the HTML response: {error}"))
            }
        },
        None => match read_limited_html(body, max_html_bytes).await {
            Ok(bytes) => Bytes::from(bytes),
            Err(body) => return Response::from_parts(parts, body),
        },
    };
    if bytes.is_empty() {
        return Response::from_parts(parts, Body::empty());
    }
    let text = match String::from_utf8(bytes.to_vec()) {
        Ok(text) => text,
        Err(error) => return Response::from_parts(parts, Body::from(error.into_bytes())),
    };

    // A header value that is not UTF-8 cannot be parsed safely. Leave the
    // whole page alone rather than guess at a policy.
    let header_values: Vec<String> = parts
        .headers
        .get_all(header::CONTENT_SECURITY_POLICY)
        .iter()
        .filter_map(|value| value.to_str().ok().map(str::to_string))
        .collect();
    if header_values.len()
        != parts
            .headers
            .get_all(header::CONTENT_SECURITY_POLICY)
            .iter()
            .count()
    {
        return Response::from_parts(parts, Body::from(text));
    }
    let mut header_policies = Vec::with_capacity(header_values.len());
    for value in &header_values {
        let Some(policy) = Policy::parse(value) else {
            return Response::from_parts(parts, Body::from(text));
        };
        header_policies.push(policy);
    }
    let (mut meta_policies, meta_ok) = collect_meta_policies(&text);
    if !meta_ok {
        return Response::from_parts(parts, Body::from(text));
    }

    let sandboxed = header_policies
        .iter()
        .chain(meta_policies.iter().map(|meta| &meta.policy))
        .any(Policy::sandboxed);
    if sandboxed {
        return Response::from_parts(parts, Body::from(text));
    }

    // Prefer the external client when every policy already permits it; that
    // leaves the policy byte-for-byte unchanged. Otherwise inline the client
    // and give a policy that does not already allow inline script exactly one
    // hash for it.
    let external = header_policies
        .iter()
        .chain(meta_policies.iter().map(|meta| &meta.policy))
        .all(Policy::allows_external_client);
    if !external {
        let hash = format!("'{}'", client_script_hash());
        for policy in header_policies
            .iter_mut()
            .chain(meta_policies.iter_mut().map(|meta| &mut meta.policy))
        {
            if !policy.allows_inline_client() {
                policy.add_script_hash(&hash);
            }
        }
    }

    // The overlay and badge use one injected <style> element. When a policy
    // does not already allow inline styles, add exactly one hash for that
    // stylesheet; never add 'unsafe-inline'. The client sees the guard in its
    // script stamp and reloads instead of patching an inline <style> it could
    // not apply.
    let style_guarded = header_policies
        .iter()
        .chain(meta_policies.iter().map(|meta| &meta.policy))
        .any(|policy| !policy.allows_inline_style());
    if style_guarded {
        let hash = format!("'{}'", client_style_hash());
        for policy in header_policies
            .iter_mut()
            .chain(meta_policies.iter_mut().map(|meta| &mut meta.policy))
        {
            if !policy.allows_inline_style() {
                policy.add_style_hash(&hash);
            }
        }
    }

    // The client opens the push stream, may fall back to the status poll and
    // reports a reload reason. Add only those paths (or `'self'`) to an
    // otherwise restricted connect list; a policy that already allows `'self'`
    // or `*` is not touched.
    for source in connect_sources(host) {
        for policy in header_policies
            .iter_mut()
            .chain(meta_policies.iter_mut().map(|meta| &mut meta.policy))
        {
            policy.ensure_connect(&source);
        }
    }

    let mut rendered = text;
    for meta in meta_policies.iter().rev() {
        let policy = meta.policy.render();
        // An already-permissive meta policy is not rewritten. Only an edit
        // that the client needs touches the tag.
        if policy == meta.original {
            continue;
        }
        let replacement = if meta.quote == '\0' {
            format!("\"{}\"", escape_attr(&policy, '"'))
        } else {
            escape_attr(&policy, meta.quote)
        };
        rendered.replace_range(meta.value_start..meta.value_end, &replacement);
    }

    let rendered_headers: Vec<String> = header_policies.iter().map(Policy::render).collect();
    if rendered_headers != header_values {
        let mut values = Vec::with_capacity(rendered_headers.len());
        for value in &rendered_headers {
            match HeaderValue::from_str(value) {
                Ok(value) => values.push(value),
                Err(_) => return Response::from_parts(parts, Body::from(rendered)),
            }
        }
        parts.headers.remove(header::CONTENT_SECURITY_POLICY);
        for value in values {
            parts.headers.append(header::CONTENT_SECURITY_POLICY, value);
        }
    }

    let inline_style = if style_guarded { "guarded" } else { "open" };
    let tag = if external {
        format!(
            "<script src=\"/__hotreload.js\" data-hr-generation=\"{generation}\" data-hr-inline-style=\"{inline_style}\" defer></script>"
        )
    } else {
        format!(
            "<script data-hr-generation=\"{generation}\" data-hr-inline-style=\"{inline_style}\">{}</script>",
            client_script()
        )
    };
    let output = insert_before_body_end(&rendered, &tag);
    parts.headers.remove(header::CONTENT_LENGTH);
    parts
        .headers
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Response::from_parts(parts, Body::from(output))
}

/// Read a chunked HTML body up to `max` bytes. If the body is larger, return a
/// body that yields the buffered bytes followed by the untouched rest, so the
/// response can pass through byte-for-byte. Memory stays bounded by `max`.
async fn read_limited_html(body: Body, max: usize) -> Result<Vec<u8>, Body> {
    use futures_util::StreamExt as _;
    let mut stream = Box::pin(body.into_data_stream());
    let mut buffered = Vec::new();
    loop {
        match stream.next().await {
            None => return Ok(buffered),
            Some(Ok(chunk)) => {
                if buffered.len().saturating_add(chunk.len()) > max {
                    let tail =
                        futures_util::stream::once(async move { Ok::<Bytes, axum::Error>(chunk) })
                            .chain(stream);
                    let passthrough = if buffered.is_empty() {
                        tail.boxed()
                    } else {
                        let head = Bytes::from(buffered);
                        futures_util::stream::once(async move { Ok::<Bytes, axum::Error>(head) })
                            .chain(tail)
                            .boxed()
                    };
                    return Err(Body::from_stream(passthrough));
                }
                buffered.extend_from_slice(&chunk);
            }
            Some(Err(error)) => {
                let head = Bytes::from(buffered);
                let passthrough =
                    futures_util::stream::once(async move { Ok::<Bytes, axum::Error>(head) })
                        .chain(futures_util::stream::once(async move {
                            Err::<Bytes, axum::Error>(error)
                        }));
                return Err(Body::from_stream(passthrough));
            }
        }
    }
}

/// One CSP directive. Directive names are matched case-insensitively.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Directive {
    name: String,
    sources: Vec<String>,
}

impl Directive {
    fn has_source(&self, source: &str) -> bool {
        self.sources
            .iter()
            .any(|value| value.eq_ignore_ascii_case(source))
    }

    fn has_nonce_or_hash(&self) -> bool {
        self.sources.iter().any(|value| {
            let lower = value.to_ascii_lowercase();
            lower.starts_with("'nonce-")
                || lower.starts_with("'sha256-")
                || lower.starts_with("'sha384-")
                || lower.starts_with("'sha512-")
        })
    }

    /// Add one source. `'none'` is removed because it only means "nothing"
    /// when it is the sole source; keeping it beside a real source reads as a
    /// contradiction even though browsers ignore it.
    fn add_source(&mut self, source: &str) {
        self.sources
            .retain(|value| !value.eq_ignore_ascii_case("'none'"));
        // Compare exactly for sources we add: a hash is case-sensitive, and a
        // different-case path is a different URL. Keywords keep the
        // case-insensitive checks above.
        if !self.sources.iter().any(|value| value == source) {
            self.sources.push(source.to_string());
        }
    }
}

/// A parsed Content-Security-Policy.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Policy {
    directives: Vec<Directive>,
}

impl Policy {
    /// Parse one policy. Any comma is refused: it can separate policies, and
    /// it can also occur in a URL. Guessing wrong would corrupt the policy, so
    /// the page is left untouched.
    fn parse(text: &str) -> Option<Policy> {
        if text.contains(',') {
            return None;
        }
        let mut directives = Vec::new();
        for part in text.split(';') {
            let mut tokens = part.split_whitespace();
            let Some(name) = tokens.next() else {
                continue;
            };
            directives.push(Directive {
                name: name.to_string(),
                sources: tokens.map(str::to_string).collect(),
            });
        }
        Some(Policy { directives })
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.directives
            .iter()
            .position(|directive| directive.name.eq_ignore_ascii_case(name))
    }

    fn script_index(&self) -> Option<usize> {
        self.find("script-src-elem")
            .or_else(|| self.find("script-src"))
            .or_else(|| self.find("default-src"))
    }

    fn connect_index(&self) -> Option<usize> {
        self.find("connect-src")
            .or_else(|| self.find("default-src"))
    }

    fn style_index(&self) -> Option<usize> {
        self.find("style-src-elem")
            .or_else(|| self.find("style-src"))
            .or_else(|| self.find("default-src"))
    }

    /// The directive a CSP2 browser uses when this policy has `style-src-elem`.
    fn style_fallback_index(&self) -> Option<usize> {
        let effective = self.style_index()?;
        if !self.directives[effective]
            .name
            .eq_ignore_ascii_case("style-src-elem")
        {
            return None;
        }
        self.find("style-src").or_else(|| self.find("default-src"))
    }

    /// Whether the policy already permits inline style elements. A nonce or
    /// hash makes `'unsafe-inline'` ignored, so that case still needs the one
    /// hash for the injected stylesheet.
    fn allows_inline_style(&self) -> bool {
        let Some(index) = self.style_index() else {
            return true;
        };
        if !Self::directive_allows_inline(&self.directives[index]) {
            return false;
        }
        if let Some(fallback) = self.style_fallback_index() {
            if !Self::directive_allows_inline(&self.directives[fallback]) {
                return false;
            }
        }
        true
    }

    /// Allow the one injected inline stylesheet, with the same fallback rules
    /// as the script hash: a `default-src` fallback gets a dedicated
    /// `style-src` that keeps the old sources, and a `style-src-elem` policy
    /// also gets the hash in its CSP2 `style-src` fallback.
    fn add_style_hash(&mut self, hash: &str) {
        let Some(index) = self.style_index() else {
            return;
        };
        self.add_style_hash_to(index, hash);
        if let Some(fallback) = self.style_fallback_index() {
            self.add_style_hash_to(fallback, hash);
        }
    }

    fn add_style_hash_to(&mut self, index: usize, hash: &str) {
        if Self::directive_allows_inline(&self.directives[index]) {
            return;
        }
        if self.find("default-src") == Some(index) {
            let mut directive = Directive {
                name: "style-src".to_string(),
                sources: self.directives[index].sources.clone(),
            };
            directive.add_source(hash);
            self.directives.push(directive);
        } else {
            self.directives[index].add_source(hash);
        }
    }

    /// A sandbox without scripts cannot run the client, and one without a
    /// same-origin context cannot read the status response. Either way, leave
    /// the page untouched rather than inject a client that cannot work.
    fn sandboxed(&self) -> bool {
        let Some(index) = self.find("sandbox") else {
            return false;
        };
        let directive = &self.directives[index];
        !(directive.has_source("allow-scripts") && directive.has_source("allow-same-origin"))
    }

    /// The directive a CSP2 browser uses when this policy has
    /// `script-src-elem`. CSP3 browsers use `script-src-elem`; older ones fall
    /// back to `script-src`, then `default-src`.
    fn script_fallback_index(&self) -> Option<usize> {
        let effective = self.script_index()?;
        if !self.directives[effective]
            .name
            .eq_ignore_ascii_case("script-src-elem")
        {
            return None;
        }
        self.find("script-src").or_else(|| self.find("default-src"))
    }

    fn directive_allows_external(directive: &Directive) -> bool {
        !directive.has_source("'strict-dynamic'")
            && (directive.has_source("'self'") || directive.has_source("*"))
    }

    fn allows_external_client(&self) -> bool {
        let Some(index) = self.script_index() else {
            return true;
        };
        if !Self::directive_allows_external(&self.directives[index]) {
            return false;
        }
        if let Some(fallback) = self.script_fallback_index() {
            if !Self::directive_allows_external(&self.directives[fallback]) {
                return false;
            }
        }
        true
    }

    fn directive_allows_inline(directive: &Directive) -> bool {
        directive.has_source("'unsafe-inline'")
            && !directive.has_source("'strict-dynamic'")
            && !directive.has_nonce_or_hash()
    }

    fn allows_inline_client(&self) -> bool {
        let Some(index) = self.script_index() else {
            return true;
        };
        if !Self::directive_allows_inline(&self.directives[index]) {
            return false;
        }
        if let Some(fallback) = self.script_fallback_index() {
            if !Self::directive_allows_inline(&self.directives[fallback]) {
                return false;
            }
        }
        true
    }

    /// Allow the one inline client. When scripts currently fall back to
    /// `default-src`, a dedicated `script-src` carries the old sources plus
    /// the hash, so other scripts the page already relied on keep working.
    /// When a policy uses `script-src-elem`, the hash also goes into the CSP2
    /// fallback (`script-src`, or a new `script-src` from `default-src`).
    fn add_script_hash(&mut self, hash: &str) {
        let Some(index) = self.script_index() else {
            return;
        };
        self.add_script_hash_to(index, hash);
        if let Some(fallback) = self.script_fallback_index() {
            self.add_script_hash_to(fallback, hash);
        }
    }

    fn add_script_hash_to(&mut self, index: usize, hash: &str) {
        // Do not add a hash to a directive that already allows inline script:
        // the presence of a hash would make `'unsafe-inline'` ignored and
        // could break the page's other inline scripts.
        if Self::directive_allows_inline(&self.directives[index]) {
            return;
        }
        if self.find("default-src") == Some(index) {
            let mut directive = Directive {
                name: "script-src".to_string(),
                sources: self.directives[index].sources.clone(),
            };
            directive.add_source(hash);
            self.directives.push(directive);
        } else {
            self.directives[index].add_source(hash);
        }
    }

    /// Let the client reach one host route. When `connect-src` is absent and
    /// `default-src` is restricted, the old sources move to a dedicated
    /// `connect-src` with the path added, so existing connections keep their
    /// policy.
    fn ensure_connect(&mut self, source: &str) {
        let Some(index) = self.connect_index() else {
            return;
        };
        if self.directives[index].has_source("'self'") || self.directives[index].has_source("*") {
            return;
        }
        if self.find("connect-src") == Some(index) {
            self.directives[index].add_source(source);
        } else {
            let mut directive = Directive {
                name: "connect-src".to_string(),
                sources: self.directives[index].sources.clone(),
            };
            directive.add_source(source);
            self.directives.push(directive);
        }
    }

    fn render(&self) -> String {
        self.directives
            .iter()
            .map(|directive| {
                if directive.sources.is_empty() {
                    directive.name.clone()
                } else {
                    format!("{} {}", directive.name, directive.sources.join(" "))
                }
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// One CSP carried by a `<meta http-equiv="Content-Security-Policy">` tag.
#[derive(Debug, Clone)]
struct MetaPolicy {
    /// Byte range of the `content` attribute value in the HTML.
    value_start: usize,
    value_end: usize,
    /// The quote character around the value, or `'\0'` for an unquoted value.
    quote: char,
    /// The decoded policy text, for an exact no-edit comparison.
    original: String,
    policy: Policy,
}

/// CSP sources for the push stream and the fallback status poll: the exact
/// host and paths when the request carries a usable Host, else the narrower
/// fallback `'self'` (which `add_source` keeps once).
fn connect_sources(host: Option<&str>) -> Vec<String> {
    match host {
        Some(host) if usable_host(host) => vec![
            format!("{host}{EVENTS_PATH}"),
            format!("{host}{STATUS_PATH}"),
            format!("{host}{REPORT_PATH}"),
        ],
        _ => vec!["'self'".to_string()],
    }
}

/// A Host header must not be able to inject a source expression. In
/// particular `*` would turn the path into a wildcard host, and the separators
/// below would end one CSP source and start another.
fn usable_host(host: &str) -> bool {
    !host.is_empty()
        && !host.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | '\'' | '"' | ';' | ',' | '(' | ')' | '*' | '?' | '#' | '@' | '%'
                )
        })
}

/// Find every meta tag in the document. Ranges cover `<meta ...>`.
///
/// The scanner walks tags, not raw text. A `<meta>` inside an attribute value,
/// a comment, or a script, style, title or textarea is not an element, and
/// editing it would corrupt the page.
fn meta_tags(text: &str) -> Vec<(usize, usize)> {
    let lowered = text.to_ascii_lowercase();
    let bytes = lowered.as_bytes();
    let mut tags = Vec::new();
    let mut index = 0;
    while let Some(offset) = lowered[index..].find('<') {
        index += offset;
        if lowered[index..].starts_with("<!--") {
            match lowered[index + 4..].find("-->") {
                Some(end) => index += 4 + end + 3,
                None => break,
            }
            continue;
        }
        let Some(end) = tag_end(bytes, index) else {
            break;
        };
        let name_start = index + 1;
        let mut name_end = name_start;
        while name_end < end && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'-')
        {
            name_end += 1;
        }
        let name = &lowered[name_start..name_end];
        if matches!(name, "script" | "style" | "title" | "textarea") {
            index = raw_element_end(&lowered, index, name);
            continue;
        }
        if name == "meta" {
            tags.push((index, end + 1));
        }
        index = end + 1;
    }
    tags
}

/// The index of the `>` that ends the tag at `start`, ignoring a `>` inside a
/// quoted attribute value.
fn tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut quote = None;
    let mut index = start + 1;
    while index < bytes.len() {
        match quote {
            Some(open) if bytes[index] == open => quote = None,
            Some(_) => {}
            None => match bytes[index] {
                b'"' | b'\'' => quote = Some(bytes[index]),
                b'>' => return Some(index),
                _ => {}
            },
        }
        index += 1;
    }
    None
}

/// Skip a raw-text element, including its closing tag. An unclosed element runs
/// to the end of the document, as it does in a browser.
fn raw_element_end(lowered: &str, start: usize, name: &str) -> usize {
    let close = format!("</{name}");
    let found = lowered[start..]
        .find(&close)
        .map(|offset| start + offset)
        .unwrap_or(lowered.len());
    let mut end = found + close.len();
    while end < lowered.len() && lowered.as_bytes()[end] != b'>' {
        end += 1;
    }
    (end + 1).min(lowered.len())
}

#[derive(Debug)]
struct Attribute {
    name: String,
    value: String,
    value_start: usize,
    value_end: usize,
    quote: char,
}

/// Read the attributes of one `<meta ...>` tag. Positions are relative to the
/// tag's first byte.
fn attributes(tag: &str) -> Vec<Attribute> {
    let bytes = tag.as_bytes();
    let mut attributes = Vec::new();
    let mut index = 5;
    while index < bytes.len() {
        while index < bytes.len() && (bytes[index].is_ascii_whitespace() || bytes[index] == b'/') {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] == b'>' {
            break;
        }
        let name_start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && !matches!(bytes[index], b'=' | b'>' | b'/')
        {
            index += 1;
        }
        let name = tag[name_start..index].to_string();
        if name.is_empty() {
            index += 1;
            continue;
        }
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != b'=' {
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let (value_start, value_end, quote) = match bytes[index] {
            b'"' | b'\'' => {
                let quote = bytes[index] as char;
                index += 1;
                let start = index;
                while index < bytes.len() && bytes[index] != quote as u8 {
                    index += 1;
                }
                let end = index;
                if index < bytes.len() {
                    index += 1;
                }
                (start, end, quote)
            }
            _ => {
                let start = index;
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && bytes[index] != b'>'
                {
                    index += 1;
                }
                (start, index, '\0')
            }
        };
        attributes.push(Attribute {
            name,
            value: tag[value_start..value_end].to_string(),
            value_start,
            value_end,
            quote,
        });
    }
    attributes
}

/// Collect meta-tag policies. The flag is false when a policy cannot be
/// parsed safely; the caller then leaves the response untouched.
fn collect_meta_policies(text: &str) -> (Vec<MetaPolicy>, bool) {
    let mut policies = Vec::new();
    for (start, end) in meta_tags(text) {
        let tag = &text[start..end];
        let attributes = attributes(tag);
        let Some(http_equiv) = attributes
            .iter()
            .find(|attribute| attribute.name.eq_ignore_ascii_case("http-equiv"))
        else {
            continue;
        };
        if !http_equiv
            .value
            .trim()
            .eq_ignore_ascii_case("content-security-policy")
        {
            continue;
        }
        let Some(content) = attributes
            .iter()
            .find(|attribute| attribute.name.eq_ignore_ascii_case("content"))
        else {
            continue;
        };
        let decoded = decode_html_entities(&content.value);
        let Some(policy) = Policy::parse(&decoded) else {
            return (policies, false);
        };
        policies.push(MetaPolicy {
            value_start: start + content.value_start,
            value_end: start + content.value_end,
            quote: content.quote,
            original: decoded,
            policy,
        });
    }
    (policies, true)
}

/// Decode the character references HTML permits in an attribute value. A CSP
/// uses only ASCII quotes, but decoding before parsing keeps `&amp;` in a
/// reporting URL from being escaped twice.
fn decode_html_entities(value: &str) -> String {
    let mut decoded = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(amp) = rest.find('&') {
        decoded.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semicolon) = after.find(';') else {
            decoded.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semicolon];
        let character = match entity.to_ascii_lowercase().as_str() {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix('#')
                .and_then(|number| {
                    if let Some(hex) = number
                        .strip_prefix('x')
                        .or_else(|| number.strip_prefix('X'))
                    {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        number.parse::<u32>().ok()
                    }
                })
                .and_then(char::from_u32),
        };
        if let Some(character) = character {
            decoded.push(character);
            rest = &after[semicolon + 1..];
        } else {
            decoded.push('&');
            rest = after;
        }
    }
    decoded.push_str(rest);
    decoded
}

fn escape_attr(value: &str, quote: char) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' if quote == '"' => escaped.push_str("&quot;"),
            '\'' if quote == '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn insert_before_body_end(html: &str, tag: &str) -> String {
    let lowered = html.to_ascii_lowercase();
    let marker = lowered.rfind("</body>").unwrap_or(html.len());
    let mut output = String::with_capacity(html.len() + tag.len());
    output.push_str(&html[..marker]);
    output.push_str(tag);
    output.push_str(&html[marker..]);
    output
}

fn internal_error(message: String) -> Response {
    let mut response = Response::new(Body::from(message));
    *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::Request;
    use axum::response::Html;
    use axum::routing::get;
    use axum::Router;
    use tower::ServiceExt;

    async fn body(response: Response) -> String {
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    fn app() -> Router {
        LiveReload::new().wrap(
            Router::new()
                .route(
                    "/",
                    get(|| async {
                        let html = "<html><body>hello</body></html>";
                        (
                            [(header::CONTENT_LENGTH, html.len().to_string())],
                            Html(html),
                        )
                    }),
                )
                .route(
                    "/json",
                    get(|| async {
                        (
                            [
                                (header::CONTENT_TYPE, "application/json"),
                                (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
                            ],
                            "{\"ok\":true}",
                        )
                    }),
                ),
        )
    }

    fn html_response(html: &'static str) -> Response {
        Response::builder()
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CONTENT_LENGTH, html.len())
            .body(Body::from(html))
            .unwrap()
    }

    fn csp_app(policy: &'static str, html: &'static str) -> Router {
        LiveReload::new().wrap(Router::new().route(
            "/",
            get(move || async move {
                let mut response = html_response(html);
                response.headers_mut().insert(
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static(policy),
                );
                response
            }),
        ))
    }

    async fn get_with_host(router: Router, host: Option<&'static str>) -> Response {
        let mut request = Request::builder().uri("/");
        if let Some(host) = host {
            request = request.header(header::HOST, host);
        }
        router
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    fn csp_header(response: &Response) -> String {
        response
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string()
    }

    fn external_tag(generation: u64, inline_style: &str) -> String {
        format!(
            "<script src=\"/__hotreload.js\" data-hr-generation=\"{generation}\" data-hr-inline-style=\"{inline_style}\" defer></script>"
        )
    }

    fn inline_tag(generation: u64, inline_style: &str) -> String {
        format!(
            "<script data-hr-generation=\"{generation}\" data-hr-inline-style=\"{inline_style}\">{}</script>",
            client_script()
        )
    }

    #[test]
    fn route_provider_fills_status_paths_and_scopes_markup_refreshes() {
        let live = LiveReload::new().with_route_provider(|| {
            vec!["/".to_string(), "/users/:id".to_string(), "/".to_string()]
        });
        live.sync_route_scope();
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["paths"], serde_json::json!(["/", "/users/:id"]));
        assert_eq!(
            value["generation"], 0,
            "scoping does not bump the generation"
        );

        live.markup();
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["change"], "markup");
        assert_eq!(value["paths"], serde_json::json!(["/", "/users/:id"]));
        assert_eq!(value["generation"], 1);

        live.begin();
        live.success(Duration::from_millis(2));
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["change"], "build");
        assert_eq!(value["paths"], serde_json::json!(["/", "/users/:id"]));

        live.markup_paths(vec!["/about".to_string()]);
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(
            value["paths"],
            serde_json::json!(["/about"]),
            "explicit paths override the manifest provider"
        );
    }

    #[test]
    fn status_extension_merges_host_journal_fields() {
        let live = LiveReload::new()
            .with_status_extension(|| {
                serde_json::json!({
                    "schema_version": 1,
                    "state": "serving",
                    "route_fingerprint": "0123456789abcdef",
                    "artifact_identity": "0123456789abcdef:123",
                    "loaded_generations": 2,
                })
            })
            .with_artifact_provider(|| Some("0123456789abcdef:123".to_string()));
        live.begin();
        live.success(Duration::from_millis(3));
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["generation"], 1);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["state"], "serving");
        assert_eq!(value["route_fingerprint"], "0123456789abcdef");
        assert_eq!(value["artifact_identity"], "0123456789abcdef:123");
        assert_eq!(value["loaded_generations"], 2);
        // A host key that collides with the browser protocol does not replace it.
        let live_collision = LiveReload::new_at_generation(3)
            .with_status_extension(|| serde_json::json!({"generation": 99, "state": "serving"}));
        let collision: serde_json::Value =
            serde_json::from_str(&live_collision.status_json()).unwrap();
        assert_eq!(collision["generation"], 3);
        assert_eq!(collision["state"], "serving");

        live.begin();
        live.canary_loaded(Duration::from_millis(4));
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["generation"], 1);
        assert_eq!(value["building"], false);
        assert_eq!(value["last_build_ms"], 4);
    }

    #[test]
    fn unchanged_artifact_keeps_the_generation_and_clears_building() {
        let live = LiveReload::new();
        live.begin();
        live.artifact_unchanged(Duration::from_millis(7));
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(
            value["generation"], 0,
            "an unchanged artifact is not a swap"
        );
        assert_eq!(value["building"], false);
        assert_eq!(value["error"], serde_json::Value::Null);
        assert_eq!(value["last_build_ms"], 7);
    }

    #[test]
    fn each_session_has_an_opaque_id_that_is_stable_across_generations() {
        let first = LiveReload::new();
        let second = LiveReload::new();
        let first_value: serde_json::Value = serde_json::from_str(&first.status_json()).unwrap();
        let second_value: serde_json::Value = serde_json::from_str(&second.status_json()).unwrap();
        let session = first_value["session"].as_str().unwrap();
        assert!(!session.is_empty());
        assert!(session
            .chars()
            .all(|character| character.is_ascii_hexdigit() || character == '-'));
        assert_ne!(session, second_value["session"].as_str().unwrap());

        first.begin();
        first.success(Duration::from_millis(2));
        let after: serde_json::Value = serde_json::from_str(&first.status_json()).unwrap();
        assert_eq!(after["generation"], 1);
        assert_eq!(after["session"], session);

        let protected =
            LiveReload::new().with_status_extension(|| serde_json::json!({"session": "host"}));
        let value: serde_json::Value = serde_json::from_str(&protected.status_json()).unwrap();
        assert_ne!(value["session"], "host");
    }

    #[test]
    fn success_records_time_and_increments_the_generation() {
        let live = LiveReload::new();
        live.begin();
        live.success(Duration::from_millis(42));

        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["generation"], 1);
        assert_eq!(value["building"], false);
        assert_eq!(value["error"], serde_json::Value::Null);
        assert_eq!(value["last_build_ms"], 42);
        assert_eq!(value["mode"], "reload");
        assert_eq!(value["change"], "build");
        assert_eq!(value["runtime_error"], serde_json::Value::Null);
        assert_eq!(live.generation(), 1);
    }

    #[test]
    fn a_runtime_error_is_exposed_and_cleared_by_the_next_success() {
        let live = LiveReload::new();
        live.success(Duration::from_millis(10));
        live.runtime_error(
            "Panic in thread 'tokio-runtime-worker' at src/controllers/home.rs:34:9".to_string(),
        );

        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["generation"], 1);
        assert_eq!(
            value["runtime_error"],
            "Panic in thread 'tokio-runtime-worker' at src/controllers/home.rs:34:9"
        );

        // A failing build does not clear the old generation's runtime error.
        live.begin();
        live.failure("error[E0308]: mismatched types".to_string());
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(
            value["runtime_error"],
            "Panic in thread 'tokio-runtime-worker' at src/controllers/home.rs:34:9"
        );

        // A ready new generation clears it.
        live.begin();
        live.success(Duration::from_millis(20));
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["generation"], 2);
        assert_eq!(value["runtime_error"], serde_json::Value::Null);
    }

    #[test]
    fn failure_keeps_the_generation_and_exposes_the_error() {
        let live = LiveReload::new();
        live.success(Duration::from_millis(10));
        live.begin();
        live.failure("error[E0425]: cannot find value `x`".to_string());

        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["generation"], 1);
        assert_eq!(value["building"], false);
        assert_eq!(value["error"], "error[E0425]: cannot find value `x`");
        assert_eq!(value["last_build_ms"], 10);
    }

    #[test]
    fn bump_during_a_build_waits_for_the_success() {
        let live = LiveReload::new();
        live.begin();
        live.bump();
        assert_eq!(live.generation(), 0);
        live.success(Duration::from_millis(5));
        assert_eq!(live.generation(), 1);
    }

    #[test]
    fn bump_marks_a_generic_asset_refresh() {
        let live = LiveReload::new();
        live.bump();

        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["generation"], 1);
        assert_eq!(value["mode"], "reload");
        assert_eq!(value["change"], "asset");
    }

    #[test]
    fn markup_increments_the_generation_with_a_markup_change() {
        let live = LiveReload::new();
        live.markup();

        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["generation"], 1);
        assert_eq!(value["mode"], "reload");
        assert_eq!(value["change"], "markup");
        assert_eq!(live.generation(), 1);
    }

    #[test]
    fn markup_and_styles_during_a_build_wait_for_the_success() {
        let live = LiveReload::new();
        live.begin();
        live.markup();
        assert_eq!(live.generation(), 0);
        live.success(Duration::from_millis(5));
        assert_eq!(live.generation(), 1);
        live.begin();
        live.markup();
        assert_eq!(live.generation(), 1);
        live.success(Duration::from_millis(5));
        assert_eq!(live.generation(), 2);
    }

    #[test]
    fn styles_increment_the_generation_with_a_style_mode() {
        let live = LiveReload::new();
        live.styles();

        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["generation"], 1);
        assert_eq!(value["mode"], "styles");
        assert_eq!(value["change"], "style");
        assert_eq!(live.generation(), 1);
    }

    #[test]
    fn styles_during_a_build_wait_for_the_success() {
        let live = LiveReload::new();
        live.begin();
        live.styles();
        assert_eq!(live.generation(), 0);
        live.success(Duration::from_millis(5));
        assert_eq!(live.generation(), 1);
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["mode"], "reload");
    }

    #[test]
    fn bump_increments_without_clearing_an_error() {
        let live = LiveReload::new();
        live.failure("build failed".to_string());
        live.bump();

        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["generation"], 1);
        assert_eq!(value["error"], "build failed");
    }

    #[test]
    fn a_huge_error_is_truncated_on_a_character_boundary() {
        let live = LiveReload::new();
        live.failure("é".repeat(MAX_ERROR_BYTES));

        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        let error = value["error"].as_str().unwrap();
        assert!(error.len() <= MAX_ERROR_BYTES + "\n… (truncated)".len());
        assert!(error.ends_with("… (truncated)"));
    }

    #[test]
    fn the_client_hash_is_the_hash_of_the_injected_text() {
        let expected = format!(
            "sha256-{}",
            BASE64.encode(Sha256::digest(client_script().as_bytes()))
        );
        assert_eq!(client_script_hash(), expected);
        assert!(!client_script().to_ascii_lowercase().contains("</script"));
        let expected_style = format!(
            "sha256-{}",
            BASE64.encode(Sha256::digest(client_style().as_bytes()))
        );
        assert_eq!(client_style_hash(), expected_style);
        assert!(!client_style().to_ascii_lowercase().contains("</style"));
        assert!(client_script().contains(&serde_json::to_string(client_style()).unwrap()));
        // The client contract: read the pushed status, swap styles, patch the
        // changed markup in place and keep script state, or fall back to a
        // reload for an asset or build change.
        assert!(client_script().contains("EventSource"));
        assert!(client_script().contains("/__hotreload/events"));
        assert!(client_script().contains("/__hotreload/report"));
        assert!(client_script().contains("status.generation !== seen"));
        assert!(client_script().contains("change === \"markup\""));
        assert!(client_script().contains("markup-style"));
        assert!(client_script().contains("swapStyles"));
        assert!(client_script().contains("swapDocument"));
        assert!(client_script().contains("startBaseline"));
        assert!(client_script().contains("patchNode"));
        assert!(client_script().contains("sameScript"));
        assert!(client_script().contains("planHeadPatch"));
        assert!(client_script().contains("createWatchdog"));
        assert!(client_script().contains("sessionStorage"));
        assert!(client_script().contains("TEMPLATE"));
        assert!(client_script().contains("DOMParser"));
        assert!(client_script().contains("__hotreload_scroll"));
        assert!(client_script().contains("window.location.reload()"));
        for reason in RELOAD_REASONS {
            assert!(
                client_script().contains(&format!("\"{reason}\"")),
                "the client has no reload reason {reason}"
            );
        }
    }

    #[tokio::test]
    async fn html_gets_the_client_and_non_html_is_untouched() {
        let response = app()
            .oneshot(Request::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let length = response
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<usize>().ok());
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store",
            "an injected page must not be cached"
        );
        let html = body(response).await;
        assert!(html.contains(&external_tag(0, "open")), "{html}");
        assert!(html.ends_with("</body></html>"));
        if let Some(length) = length {
            assert_eq!(length, html.len(), "Axum must not keep a stale length");
        }

        let response = app()
            .oneshot(Request::get("/json").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "public, max-age=31536000, immutable",
            "a non-HTML response keeps its own cache headers"
        );
        let json = body(response).await;
        assert_eq!(json, "{\"ok\":true}");

        let response = app()
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri("/")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(body(response).await.is_empty());
    }

    #[tokio::test]
    async fn a_strict_csp_gets_only_the_client_hash_and_connect_paths() {
        let html = "<html><body>secure</body></html>";
        let response = get_with_host(
            csp_app("default-src 'none'; style-src 'unsafe-inline'", html),
            Some("localhost:3000"),
        )
        .await;
        let csp = csp_header(&response);
        assert!(csp.contains("default-src 'none'"), "{csp}");
        assert!(csp.contains("style-src 'unsafe-inline'"), "{csp}");
        assert!(
            csp.contains(&format!("script-src '{}'", client_script_hash())),
            "{csp}"
        );
        assert!(
            csp.contains("connect-src localhost:3000/__hotreload/events"),
            "{csp}"
        );
        assert!(csp.contains("localhost:3000/__hotreload/status"), "{csp}");
        assert!(csp.contains("localhost:3000/__hotreload/report"), "{csp}");
        assert!(!csp.contains("script-src 'unsafe-inline'"), "{csp}");
        assert!(!csp.contains("script-src *"), "{csp}");
        assert!(
            !csp.contains(client_style_hash()),
            "style-src 'unsafe-inline' already allows the overlay stylesheet: {csp}"
        );
        let html = body(response).await;
        assert!(html.contains(&inline_tag(0, "open")), "{html}");
        assert!(
            !html.contains("src=\"/__hotreload.js\""),
            "a strict policy uses the inline client, not the external script tag"
        );
    }

    #[tokio::test]
    async fn a_self_csp_gains_only_the_style_hash_and_stays_otherwise_unchanged() {
        let response = get_with_host(
            csp_app("default-src 'self'", "<html><body>secure</body></html>"),
            Some("localhost:3000"),
        )
        .await;
        assert_eq!(
            csp_header(&response),
            format!(
                "default-src 'self'; style-src 'self' '{}'",
                client_style_hash()
            )
        );
        let html = body(response).await;
        assert!(html.contains(&external_tag(0, "guarded")), "{html}");
    }

    #[tokio::test]
    async fn a_policy_that_already_allows_inline_styles_is_not_changed() {
        let response = get_with_host(
            csp_app(
                "default-src 'self'; style-src 'self' 'unsafe-inline'",
                "<html><body>secure</body></html>",
            ),
            Some("localhost:3000"),
        )
        .await;
        assert_eq!(
            csp_header(&response),
            "default-src 'self'; style-src 'self' 'unsafe-inline'"
        );
        let html = body(response).await;
        assert!(html.contains(&external_tag(0, "open")), "{html}");
    }

    #[tokio::test]
    async fn a_style_src_elem_policy_also_allows_the_csp2_style_fallback() {
        let response = get_with_host(
            csp_app(
                "style-src-elem 'none'; style-src 'self'",
                "<html><body>styled</body></html>",
            ),
            Some("localhost:3000"),
        )
        .await;
        let csp = csp_header(&response);
        assert!(
            csp.contains(&format!("style-src-elem '{}'", client_style_hash())),
            "{csp}"
        );
        assert!(
            csp.contains(&format!("style-src 'self' '{}'", client_style_hash())),
            "{csp}"
        );
        assert!(!csp.contains("unsafe-inline"), "{csp}");
        let html = body(response).await;
        assert!(html.contains(&external_tag(0, "guarded")), "{html}");
    }

    #[tokio::test]
    async fn unsafe_inline_does_not_gain_a_hash() {
        let response = get_with_host(
            csp_app(
                "script-src 'unsafe-inline'",
                "<html><body>inline</body></html>",
            ),
            Some("localhost:3000"),
        )
        .await;
        assert_eq!(csp_header(&response), "script-src 'unsafe-inline'");
        let html = body(response).await;
        assert!(html.contains(&inline_tag(0, "open")), "{html}");
        assert!(!html.contains("sha256-"));
    }

    #[tokio::test]
    async fn artifact_identity_is_sent_in_the_response_header() {
        let app = LiveReload::new()
            .with_artifact_provider(|| Some("0123456789abcdef:123".to_string()))
            .wrap(Router::new().route(
                "/",
                get(|| async { html_response("<html><body>hello</body></html>") }),
            ));
        let response = get_with_host(app.clone(), Some("localhost:3000")).await;
        assert_eq!(
            response
                .headers()
                .get(ARTIFACT_HEADER)
                .and_then(|value| value.to_str().ok()),
            Some("0123456789abcdef:123")
        );
        let head = app
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri("/")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            head.headers()
                .get(ARTIFACT_HEADER)
                .and_then(|value| value.to_str().ok()),
            Some("0123456789abcdef:123"),
            "HEAD carries the same identity header"
        );
    }

    #[tokio::test]
    async fn a_meta_csp_gets_the_client_and_scoped_connect_sources() {
        let html = "<html><head><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'\"></head><body>secure</body></html>";
        let response = LiveReload::new()
            .wrap(Router::new().route("/", get(move || async move { html_response(html) })));
        let response = get_with_host(response, Some("localhost:3000")).await;
        let html = body(response).await;
        assert!(
            html.contains(&format!("script-src '{}'", client_script_hash())),
            "{html}"
        );
        assert!(
            html.contains("connect-src localhost:3000/__hotreload/events"),
            "{html}"
        );
        assert!(html.contains("localhost:3000/__hotreload/status"), "{html}");
        assert!(html.contains("localhost:3000/__hotreload/report"), "{html}");
        assert!(
            html.contains(&format!("style-src '{}'", client_style_hash())),
            "{html}"
        );
        assert!(html.contains(&inline_tag(0, "guarded")), "{html}");
    }

    #[tokio::test]
    async fn a_meta_string_inside_a_script_is_not_rewritten() {
        let script = r#"const tag = "<meta http-equiv='Content-Security-Policy' content='default-src none'>";"#;
        let html = format!("<html><body><script>{script}</script></body></html>");
        let length = html.len();
        let response = Response::builder()
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CONTENT_LENGTH, length)
            .body(Body::from(html.clone()))
            .unwrap();
        let response = inject(response).await;
        let body = body(response).await;
        assert!(body.contains(script), "the script text changed: {body}");
        assert!(body.contains("content='default-src none'"), "{body}");
        assert!(body.contains(&external_tag(0, "open")), "{body}");
    }

    #[tokio::test]
    async fn a_sandbox_with_scripts_but_no_same_origin_is_untouched() {
        let html = "<html><body>sandboxed</body></html>";
        let response = get_with_host(
            csp_app("sandbox allow-scripts; default-src 'none'", html),
            Some("localhost:3000"),
        )
        .await;
        assert_eq!(
            csp_header(&response),
            "sandbox allow-scripts; default-src 'none'"
        );
        assert_eq!(body(response).await, html);
    }

    #[tokio::test]
    async fn a_script_src_elem_policy_also_allows_the_csp2_fallback() {
        let response = get_with_host(
            csp_app(
                "script-src-elem 'none'; script-src 'self'",
                "<html><body>csp2</body></html>",
            ),
            Some("localhost:3000"),
        )
        .await;
        let csp = csp_header(&response);
        assert!(
            csp.contains(&format!("script-src-elem '{}'", client_script_hash())),
            "{csp}"
        );
        assert!(
            csp.contains(&format!("script-src 'self' '{}'", client_script_hash())),
            "{csp}"
        );
        let html = body(response).await;
        assert!(html.contains(&inline_tag(0, "open")), "{html}");
    }

    #[tokio::test]
    async fn a_default_src_fallback_keeps_its_existing_sources() {
        let response = get_with_host(
            csp_app(
                "default-src 'none' https://cdn.example.com",
                "<html><body>cdn</body></html>",
            ),
            Some("localhost:3000"),
        )
        .await;
        let csp = csp_header(&response);
        assert!(
            csp.contains(&format!(
                "script-src https://cdn.example.com '{}'",
                client_script_hash()
            )),
            "{csp}"
        );
        assert!(!csp.contains("script-src 'none'"), "{csp}");
    }

    #[tokio::test]
    async fn a_meta_string_inside_an_attribute_is_not_rewritten() {
        let attribute = "<meta http-equiv='Content-Security-Policy' content='default-src none'>";
        let html = format!("<html><body><div title=\"{attribute}\">x</div></body></html>");
        let length = html.len();
        let response = Response::builder()
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CONTENT_LENGTH, length)
            .body(Body::from(html))
            .unwrap();
        let body = body(inject(response).await).await;
        assert!(body.contains(attribute), "the attribute changed: {body}");
        assert!(body.contains(&external_tag(0, "open")), "{body}");
    }

    #[tokio::test]
    async fn a_wildcard_host_cannot_become_a_connect_source() {
        let response = get_with_host(
            csp_app("default-src 'none'", "<html><body>host</body></html>"),
            Some("*"),
        )
        .await;
        let csp = csp_header(&response);
        assert!(csp.contains("connect-src 'self'"), "{csp}");
        assert!(!csp.contains("*/__hotreload/status"), "{csp}");
        assert!(!csp.contains("*/__hotreload/events"), "{csp}");
        assert!(!csp.contains("*/__hotreload/report"), "{csp}");
    }

    #[tokio::test]
    async fn a_sandbox_without_scripts_is_untouched() {
        let html = "<html><body>sandboxed</body></html>";
        let response = get_with_host(
            csp_app("sandbox; default-src 'none'", html),
            Some("localhost:3000"),
        )
        .await;
        assert_eq!(csp_header(&response), "sandbox; default-src 'none'");
        assert_eq!(body(response).await, html);
    }

    #[tokio::test]
    async fn a_comma_joined_policy_is_untouched() {
        let html = "<html><body>comma</body></html>";
        let response = get_with_host(
            csp_app("default-src 'none', script-src 'self'", html),
            Some("localhost:3000"),
        )
        .await;
        assert_eq!(
            csp_header(&response),
            "default-src 'none', script-src 'self'"
        );
        assert_eq!(body(response).await, html);
    }

    #[tokio::test]
    async fn csp_and_no_content_are_untouched() {
        let compressed_app = LiveReload::new().wrap(Router::new().route(
            "/",
            get(|| async {
                (
                    [
                        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                        (header::CONTENT_ENCODING, "gzip"),
                    ],
                    "<html><body>compressed</body></html>",
                )
            }),
        ));
        let response = compressed_app
            .oneshot(Request::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(body(response).await, "<html><body>compressed</body></html>");

        let empty_app = LiveReload::new()
            .wrap(Router::new().route("/", get(|| async { StatusCode::NO_CONTENT })));
        let response = empty_app
            .oneshot(Request::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert!(body(response).await.is_empty());
    }

    #[tokio::test]
    async fn meta_csp_and_chunked_html_get_the_client_and_discussion_text_is_untouched() {
        let html = "<html><head><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'\"></head><body>secure</body></html>";
        let meta = Response::builder()
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CONTENT_LENGTH, html.len())
            .body(Body::from(html))
            .unwrap();
        let meta = inject(meta).await;
        let meta = body(meta).await;
        assert!(
            meta.contains(&format!("script-src '{}'", client_script_hash())),
            "{meta}"
        );
        assert!(
            meta.contains(&format!("style-src '{}'", client_style_hash())),
            "{meta}"
        );
        assert!(meta.contains("connect-src 'self'"), "{meta}");
        assert!(meta.contains(&inline_tag(0, "guarded")), "{meta}");

        // Chunked HTML (no Content-Length) is buffered up to the cap and
        // injected, so a streaming server-rendered page gets live refresh.
        let chunked = Response::builder()
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .body(Body::from("<html><body>chunked</body></html>"))
            .unwrap();
        let chunked = inject(chunked).await;
        let chunked = body(chunked).await;
        assert!(chunked.contains(&external_tag(0, "open")), "{chunked}");
        assert!(chunked.ends_with("</body></html>"), "{chunked}");

        let discussion = "<html><body>http-equiv and content-security-policy</body></html>";
        let discussion = Response::builder()
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CONTENT_LENGTH, discussion.len())
            .body(Body::from(discussion))
            .unwrap();
        let discussion = inject(discussion).await;
        assert!(body(discussion).await.contains(&external_tag(0, "open")));
    }

    #[tokio::test]
    async fn a_chunked_csp_page_gets_the_client_and_an_oversized_stream_is_untouched() {
        let stream_app = LiveReload::new().wrap(Router::new().route(
            "/",
            get(|| async {
                let chunks: Vec<Result<Bytes, std::io::Error>> = vec![
                    Ok(Bytes::from_static(b"<html><body>streamed")),
                    Ok(Bytes::from_static(b" page")),
                    Ok(Bytes::from_static(b"</body></html>")),
                ];
                let body = Body::from_stream(futures_util::stream::iter(chunks));
                Response::builder()
                    .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                    .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'")
                    .body(body)
                    .unwrap()
            }),
        ));
        let response = get_with_host(stream_app, Some("localhost:3000")).await;
        let csp = csp_header(&response);
        assert!(csp.contains("script-src 'sha256-"), "{csp}");
        assert!(
            csp.contains(&format!("style-src '{}'", client_style_hash())),
            "{csp}"
        );
        let html = body(response).await;
        assert!(html.starts_with("<html><body>streamed page"), "{html}");
        assert!(html.contains(&inline_tag(0, "guarded")), "{html}");
        assert!(html.ends_with("</body></html>"), "{html}");

        // A chunked body over the cap passes through byte-for-byte, with its
        // policy and headers untouched and no client injected.
        let capped = LiveReload::new()
            .with_max_html_bytes(32)
            .wrap(Router::new().route(
                "/",
                get(|| async {
                    let chunks: Vec<Result<Bytes, std::io::Error>> = vec![
                        Ok(Bytes::from_static(b"<html><body>")),
                        Ok(Bytes::from_static(
                            b"0123456789012345678901234567890123456789",
                        )),
                        Ok(Bytes::from_static(b"</body></html>")),
                    ];
                    let body = Body::from_stream(futures_util::stream::iter(chunks));
                    Response::builder()
                        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                        .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'")
                        .body(body)
                        .unwrap()
                }),
            ));
        let response = get_with_host(capped, Some("localhost:3000")).await;
        assert_eq!(csp_header(&response), "default-src 'none'");
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(
            String::from_utf8(bytes.to_vec()).unwrap(),
            "<html><body>0123456789012345678901234567890123456789</body></html>"
        );
    }

    #[tokio::test]
    async fn a_large_html_page_is_untouched_by_default_and_works_with_a_raised_cap() {
        let html = format!("<html><body>{}x</body></html>", "y".repeat(MAX_HTML_BYTES));
        let default_live = LiveReload::new();
        let default_app = default_live.wrap(Router::new().route(
            "/",
            get({
                let html = html.clone();
                move || {
                    let html = html.clone();
                    async move {
                        Response::builder()
                            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                            .header(header::CONTENT_LENGTH, html.len())
                            .body(Body::from(html))
                            .unwrap()
                    }
                }
            }),
        ));
        let response = default_app
            .oneshot(Request::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let untouched = body(response).await;
        assert_eq!(untouched.len(), html.len());
        assert!(!untouched.contains("__hotreload.js"));

        let raised = LiveReload::new().with_max_html_bytes(MAX_HTML_BYTES + 1024);
        let raised_app = raised.wrap(Router::new().route(
            "/",
            get({
                let html = html.clone();
                move || {
                    let html = html.clone();
                    async move {
                        Response::builder()
                            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                            .header(header::CONTENT_LENGTH, html.len())
                            .body(Body::from(html))
                            .unwrap()
                    }
                }
            }),
        ));
        let response = raised_app
            .oneshot(Request::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let injected = body(response).await;
        assert!(injected.contains(&external_tag(0, "open")));
        assert!(injected.len() > html.len());
    }

    #[tokio::test]
    async fn the_report_endpoint_is_capped_validated_and_shown_in_status() {
        let live = LiveReload::new();
        for _ in 0..4 {
            live.bump();
        }
        let app = live.clone().wrap(Router::new());
        let report = |body: String| {
            let app = app.clone();
            async move {
                app.oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(REPORT_PATH)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        };
        let response = report("{\"reason\":\"script-changed\",\"generation\":4}".to_string()).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        assert_eq!(live.last_reload().unwrap().reason, "script-changed");
        assert_eq!(live.last_reload().unwrap().generation, 4);
        let status: serde_json::Value = serde_json::from_str(&app_status(&app).await).unwrap();
        assert_eq!(status["last_reload"]["reason"], "script-changed");
        assert_eq!(status["last_reload"]["generation"], 4);

        let response = report("{\"reason\":\"made-up\"}".to_string()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );

        let response = report("not json".to_string()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        let huge = format!(
            "{{\"reason\":\"asset\",\"pad\":\"{}\"}}",
            "x".repeat(MAX_REPORT_BYTES * 2)
        );
        let response = report(huge).await;
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(live.last_reload().unwrap().reason, "script-changed");

        // A report that claims a future generation is bounded to the server's
        // current generation, so last_reload can never pass it.
        let response = report("{\"reason\":\"asset\",\"generation\":99}".to_string()).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(live.last_reload().unwrap().reason, "asset");
        assert_eq!(live.last_reload().unwrap().generation, 4);
    }

    async fn app_status(app: &Router) -> String {
        let response = app
            .clone()
            .oneshot(Request::get(STATUS_PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        body(response).await
    }

    #[test]
    fn markup_styles_sets_the_combined_change_and_scoped_paths() {
        let live = LiveReload::new();
        live.markup_styles();
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["change"], "markup-style");
        assert_eq!(value["mode"], "reload");
        assert_eq!(value["paths"], serde_json::json!([]));
        assert_eq!(value["last_reload"], serde_json::Value::Null);

        live.markup_paths(vec!["/about".to_string(), "/".to_string(), "/".to_string()]);
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["change"], "markup");
        assert_eq!(value["paths"], serde_json::json!(["/about", "/"]));

        live.markup_styles_paths(vec!["/".to_string()]);
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["change"], "markup-style");
        assert_eq!(value["paths"], serde_json::json!(["/"]));

        live.markup_paths(vec!["not-a-path".to_string()]);
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(
            value["paths"],
            serde_json::json!([]),
            "one invalid path makes the notice unscoped"
        );

        live.bump();
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["paths"], serde_json::json!([]));
        live.styles();
        let value: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(value["change"], "style");
        assert_eq!(value["paths"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn a_quiet_event_stream_repeats_the_status_as_a_heartbeat() {
        let live = LiveReload::new().with_heartbeat_interval(Duration::from_millis(25));
        let app = live.clone().wrap(Router::new());
        let response = app
            .oneshot(Request::get(EVENTS_PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let mut body = response.into_body();
        let initial = next_event_frame(&mut body).await;
        assert!(initial.contains("\"generation\":0"), "{initial}");
        let heartbeat = next_event_frame(&mut body).await;
        assert!(heartbeat.contains("\"generation\":0"), "{heartbeat}");
        assert!(heartbeat.contains("\"change\":\"build\""), "{heartbeat}");
    }

    #[tokio::test]
    async fn the_counter_status_and_script_are_served() {
        let live = LiveReload::new();
        let app = live
            .clone()
            .wrap(Router::new().fallback(|| async { "fallback" }));
        let response = app
            .clone()
            .oneshot(Request::get(STATE_PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        assert_eq!(body(response).await, "0");

        live.bump();
        let response = app
            .clone()
            .oneshot(Request::get(STATE_PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(body(response).await, "1");

        let response = app
            .clone()
            .oneshot(Request::get(STATUS_PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/json; charset=utf-8"
        );
        let status: serde_json::Value = serde_json::from_str(&body(response).await).unwrap();
        assert_eq!(status["generation"], 1);
        assert_eq!(status["building"], false);
        assert_eq!(status["error"], serde_json::Value::Null);
        assert_eq!(status["mode"], "reload");

        let response = app
            .oneshot(Request::get(SCRIPT_PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/javascript; charset=utf-8"
        );
        let script = body(response).await;
        assert!(script.contains("/__hotreload/status"));
        assert!(script.contains("/__hotreload/events"));
    }

    async fn next_event_frame(body: &mut Body) -> String {
        use http_body_util::BodyExt as _;
        let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
            .await
            .expect("an SSE frame arrives")
            .expect("the stream is open")
            .expect("a data frame");
        String::from_utf8_lossy(&frame.into_data().expect("event data")).into_owned()
    }

    #[test]
    fn a_closed_client_is_dropped_when_the_next_client_connects() {
        let live = LiveReload::new();
        let (sender, receiver) = mpsc::channel(1);
        let initial = live.subscribe_with_status(sender);
        assert!(initial.contains("\"generation\":0"), "{initial}");
        drop(receiver);

        let (sender, _receiver) = mpsc::channel(1);
        live.subscribe_with_status(sender);
        assert_eq!(live.subscribers.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn events_keep_generations_in_order_under_rapid_publishes() {
        let live = LiveReload::new();
        let app = live.clone().wrap(Router::new());
        let response = app
            .oneshot(Request::get(EVENTS_PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let mut body = response.into_body();
        let initial = next_event_frame(&mut body).await;
        assert!(initial.contains("\"generation\":0"), "{initial}");

        for _ in 0..20 {
            live.bump();
        }
        let mut generations = Vec::new();
        let mut buffer = String::new();
        while generations.len() < 20 {
            buffer.push_str(&next_event_frame(&mut body).await);
            while let Some(end) = buffer.find("\n\n") {
                let event = buffer[..end].to_string();
                buffer.drain(..end + 2);
                if let Some(data) = event.lines().find_map(|line| line.strip_prefix("data: ")) {
                    let value: serde_json::Value = serde_json::from_str(data).unwrap();
                    generations.push(value["generation"].as_u64().unwrap());
                }
            }
        }
        assert!(
            generations.windows(2).all(|window| window[0] < window[1]),
            "{generations:?}"
        );
    }

    #[tokio::test]
    async fn events_stream_releases_its_subscriber_when_the_client_closes() {
        let live = LiveReload::new();
        let app = live.clone().wrap(Router::new());
        let response = app
            .oneshot(Request::get(EVENTS_PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(live.subscribers.lock().unwrap().len(), 1);
        drop(response);
        assert_eq!(live.subscribers.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn events_push_status_without_polling() {
        let live = LiveReload::new();
        let app = live.clone().wrap(Router::new());
        let response = app
            .oneshot(Request::get(EVENTS_PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/event-stream"
        );
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );

        let mut body = response.into_body();
        let initial = next_event_frame(&mut body).await;
        assert!(initial.contains("\"generation\":0"), "{initial}");
        assert!(initial.contains("\"mode\":\"reload\""), "{initial}");
        assert!(
            initial.contains("\"trace_tag\":\"r0:g0:initial:1\""),
            "{initial}"
        );

        live.bump();
        let reload = next_event_frame(&mut body).await;
        assert!(reload.contains("\"generation\":1"), "{reload}");
        assert!(reload.contains("\"mode\":\"reload\""), "{reload}");
        assert!(
            reload.contains("\"trace_tag\":\"r1:g1:asset:2\""),
            "{reload}"
        );

        live.styles();
        let styles = next_event_frame(&mut body).await;
        assert!(styles.contains("\"generation\":2"), "{styles}");
        assert!(styles.contains("\"mode\":\"styles\""), "{styles}");

        live.begin();
        let building = next_event_frame(&mut body).await;
        assert!(building.contains("\"building\":true"), "{building}");
        live.success(Duration::from_millis(12));
        let done = next_event_frame(&mut body).await;
        assert!(done.contains("\"building\":false"), "{done}");
        assert!(done.contains("\"generation\":3"), "{done}");
        assert!(done.contains("\"mode\":\"reload\""), "{done}");
    }

    #[tokio::test]
    async fn events_push_runtime_errors_and_their_clear() {
        let live = LiveReload::new();
        let app = live.clone().wrap(Router::new());
        let response = app
            .oneshot(Request::get(EVENTS_PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let mut body = response.into_body();
        let initial = next_event_frame(&mut body).await;
        assert!(initial.contains("\"runtime_error\":null"), "{initial}");

        live.runtime_error("Panic at src/controllers/home.rs:34:9".to_string());
        let error = next_event_frame(&mut body).await;
        assert!(
            error.contains("Panic at src/controllers/home.rs:34:9"),
            "{error}"
        );

        // The same message again is not pushed a second time; the next event
        // is the build starting and it still carries the runtime error.
        live.runtime_error("Panic at src/controllers/home.rs:34:9".to_string());
        live.begin();
        let building = next_event_frame(&mut body).await;
        assert!(building.contains("\"building\":true"), "{building}");
        assert!(
            building.contains("Panic at src/controllers/home.rs:34:9"),
            "{building}"
        );

        live.success(Duration::from_millis(5));
        let done = next_event_frame(&mut body).await;
        assert!(done.contains("\"runtime_error\":null"), "{done}");
        assert!(done.contains("\"generation\":1"), "{done}");
    }

    #[tokio::test]
    async fn trace_ring_orders_tags_and_writes_the_capped_file_on_request() {
        let path = std::env::temp_dir().join(format!(
            "hotreload-live-trace-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        assert!(LiveReload::new().trace_file_path().is_none());
        let live = LiveReload::new().with_trace_file(&path);
        let app = live.clone().wrap(Router::new());
        live.bump();
        live.styles();
        live.failure("secret-token-value must not enter the trace".to_string());
        live.runtime_error("another secret message".to_string());

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(REPORT_PATH)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        "{\"reason\":\"script-changed\",\"generation\":2,\"reload_id\":2}",
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let report = live.last_reload().unwrap();
        assert_eq!(report.reload_id, 2);
        assert_eq!(report.tag, "r2:g2:report:5");
        let status: serde_json::Value = serde_json::from_str(&live.status_json()).unwrap();
        assert_eq!(status["trace_tag"], "r2:g2:report:5");
        assert_eq!(status["last_reload"]["tag"], "r2:g2:report:5");

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/__hotreload/trace?save=1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/json; charset=utf-8"
        );
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        assert_eq!(
            response.headers().get(header::CONTENT_DISPOSITION).unwrap(),
            "attachment; filename=\"hotreload-trace-r2.json\""
        );
        let body_text = body(response).await;
        assert!(body_text.len() <= TRACE_FILE_CAP_BYTES);
        assert!(!body_text.contains("secret-token-value"));
        assert!(!body_text.contains("another secret message"));
        let value: serde_json::Value = serde_json::from_str(&body_text).unwrap();
        assert_eq!(value["schema"], crate::trace::TRACE_SCHEMA);
        assert_eq!(value["capacity"], crate::trace::TRACE_RING_CAP);
        assert_eq!(value["next_counter"], 5);
        let events = value["events"].as_array().unwrap();
        assert_eq!(events.len(), 5);
        let tags: Vec<&str> = events
            .iter()
            .map(|event| event["tag"].as_str().unwrap())
            .collect();
        assert_eq!(
            tags,
            vec![
                "r1:g1:asset:1",
                "r2:g2:style:2",
                "r2:g2:failure:3",
                "r2:g2:runtime-error:4",
                "r2:g2:report:5",
            ]
        );
        let counters: Vec<u64> = events
            .iter()
            .map(|event| event["counter"].as_u64().unwrap())
            .collect();
        assert_eq!(counters, vec![1, 2, 3, 4, 5]);
        assert_eq!(
            live.trace_events()
                .iter()
                .map(|event| event.tag.clone())
                .collect::<Vec<_>>(),
            tags
        );

        let named_path = crate::trace::trace_file_with_reload_id(&path, 2);
        let written = std::fs::read_to_string(&named_path).unwrap();
        let _ = std::fs::remove_file(&named_path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(written, body_text);
        assert!(written.len() <= TRACE_FILE_CAP_BYTES);
        assert!(named_path.to_string_lossy().contains("-r2.json"));
    }
}
