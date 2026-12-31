//! Atomic generation replacement.
//!
//! [`Reloader`] keeps one current [`Generation`] behind an `Arc`. A request
//! clones the current generation before calling it, so a swap can happen at
//! any point without shortening the life of an in-flight request. The old
//! library is dropped only after the last clone is released.
//!
//! A failed load leaves the previous generation serving. That is the property
//! a development loop needs: a typo must not take the app down.
//!
//! A rebuild that produces the same artifact bytes is not swapped at all: the
//! generation would be equivalent, and a fresh runtime would construct fresh
//! state for nothing.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::loader::{Generation, HandleError, LoadError, WebSocketBus};
use crate::manifest::WorkerManifest;
use crate::protocol::{CancellationToken, Request, Response, StreamEvent, WebSocketFrame};
use crate::safeguards::{HealthGate, TestWindowPolicy, TestWindowStatus};
use crate::spec;
use crate::staging::DEFAULT_SWEEP_AGE;

/// What a reload did.
#[derive(Debug)]
pub enum Reloaded {
    /// A new generation is current.
    Swapped(Arc<Generation>),
    /// The path and staged signature equal the loaded generation; the staged
    /// link was removed and nothing was loaded or swapped.
    Unchanged,
}

/// A source of generated responses.
///
/// [`Reloader`] implements this for a real dynamic library. A framework
/// adapter can depend on the trait while a test supplies a fake, without
/// opening a library.
///
/// # Implementor contract
///
/// `handle` returns one decoded response or the failure of its generation.
/// `dispatch_stream` emits a head before any body event and returns
/// [`HandleError`] when a frame or worker status fails. The default
/// `dispatch_stream` adapts a buffered source: it emits a head, then one body
/// event when the body is not empty, and stops early when the callback returns
/// `false`.
pub trait GenerationSource: Send + Sync {
    /// Handle one request through the current generation.
    ///
    /// # Requires
    ///
    /// None. Any request is accepted; the source reports a malformed request
    /// through [`HandleError`].
    ///
    /// # Ensures
    ///
    /// Returns the source's response for `request`, or its [`HandleError`].
    ///
    /// # Panics
    ///
    /// An implementation should not panic. A worker panic in a real generation
    /// is caught at the C-ABI boundary and becomes an error or guest status.
    ///
    /// # Effects
    ///
    /// Sends the request to the source. [`Reloader`] leaves its generation
    /// state unchanged.
    ///
    /// # Termination
    ///
    /// Returns when the source's dispatch returns.
    fn handle(&self, request: Request) -> Result<Response, HandleError>;

    /// Handle one request and deliver a head plus body chunks.
    ///
    /// # Requires
    ///
    /// None. Any request and callback are accepted.
    ///
    /// # Ensures
    ///
    /// The default adapts a buffered source, so a test or a v1-only host still
    /// works with the streaming service: it emits a head, then one body event
    /// when the body is not empty. A callback result of `false` stops the
    /// events and returns `Ok(())`. An error from `handle` is returned before
    /// any event is emitted. A real generation overrides this method and emits
    /// the worker's stream frames.
    ///
    /// # Panics
    ///
    /// The default propagates a panic from `emit`. A real generation catches a
    /// panic in `emit` and returns [`HandleError::StreamProtocol`].
    ///
    /// # Effects
    ///
    /// Calls `handle` and `emit`. [`Reloader`] leaves its generation state
    /// unchanged; the worker's own state may change.
    ///
    /// # Termination
    ///
    /// Returns when the source finishes or `emit` returns `false`.
    fn dispatch_stream(
        &self,
        request: Request,
        mut emit: Box<dyn FnMut(StreamEvent) -> bool + Send>,
    ) -> Result<(), HandleError> {
        let response = self.handle(request)?;
        if !emit(StreamEvent::Head(response.head_only())) {
            return Ok(());
        }
        if !response.body.is_empty() && !emit(StreamEvent::Body(response.body)) {
            return Ok(());
        }
        Ok(())
    }

    /// Handle one request with a cancellation token. The default wraps
    /// [`dispatch_stream`](GenerationSource::dispatch_stream) and stops emitting
    /// when the token is cancelled.
    fn dispatch_stream_cancelled(
        &self,
        request: Request,
        token: CancellationToken,
        mut emit: Box<dyn FnMut(StreamEvent) -> bool + Send>,
    ) -> Result<(), HandleError> {
        let check = token.clone();
        let guarded = move |event: StreamEvent| {
            if check.is_cancelled() {
                false
            } else {
                emit(event)
            }
        };
        let result = self.dispatch_stream(request, Box::new(guarded));
        if token.is_cancelled() {
            return Err(HandleError::Cancelled);
        }
        result
    }
}

/// The current generation plus the artifact path most recently loaded.
pub struct Reloader {
    state: Mutex<State>,
    in_flight: AtomicU64,
    cancelled_calls: AtomicU64,
}

struct State {
    path: PathBuf,
    current: Arc<Generation>,
    /// Optional read-only health gate for candidates and canary promotion.
    health: Option<HealthGate>,
    /// Ready canary generation, isolated from normal traffic until promotion.
    canary: Option<Arc<Generation>>,
    /// Previous good generation kept ready while a test window is active.
    previous: Option<Arc<Generation>>,
    /// Active or last post-swap test window.
    test_window: Option<TestWindowRuntime>,
    /// Opt-in test-window policy; `None` keeps the old simple swap behavior.
    test_window_policy: Option<TestWindowPolicy>,
    /// Candidate generation counter.
    test_generation: u64,
    /// Automatic test-window rollback count.
    rollbacks: u64,
    /// Reason for the last automatic rollback.
    last_rollback_reason: Option<String>,
    /// Recent test-window journal events.
    events: Vec<String>,
    /// Content hash and byte length of the artifact the current generation
    /// came from. `None` when the signature could not be read, which forces a
    /// load rather than a skipped one.
    signature: Option<spec::ArtifactSignature>,
    /// Maximum loaded generations; zero means unlimited.
    max_generations: u64,
    /// Generations admitted since this host opened, including failed loads.
    loaded_generations: u64,
}

struct TestWindowRuntime {
    candidate_generation: u64,
    previous_generation: u64,
    started: Instant,
    duration_ms: u64,
    max_requests: u64,
    failure_threshold: u32,
    requests: u64,
    failures: u32,
    panics: u32,
    server_errors: u64,
    active: bool,
    state: String,
}

impl TestWindowRuntime {
    fn new(candidate_generation: u64, policy: &TestWindowPolicy) -> Self {
        TestWindowRuntime {
            candidate_generation,
            previous_generation: candidate_generation.saturating_sub(1),
            started: Instant::now(),
            duration_ms: policy.duration_ms,
            max_requests: policy.max_requests,
            failure_threshold: policy.failure_threshold.max(1),
            requests: 0,
            failures: 0,
            panics: 0,
            server_errors: 0,
            active: true,
            state: "testing".to_string(),
        }
    }

    fn expired(&self) -> bool {
        self.duration_ms > 0 && self.started.elapsed().as_millis() as u64 >= self.duration_ms
    }

    fn passed_by_requests(&self) -> bool {
        self.max_requests > 0 && self.requests >= self.max_requests
    }

    /// Count one result and return the rollback reason when the threshold is hit.
    fn observe(&mut self, result: &Result<Response, HandleError>) -> Option<String> {
        self.requests = self.requests.saturating_add(1);
        match result {
            Ok(response) if response.status >= 500 => {
                self.failures = self.failures.saturating_add(1);
                self.server_errors = self.server_errors.saturating_add(1);
            }
            Err(_) => {
                self.failures = self.failures.saturating_add(1);
                self.panics = self.panics.saturating_add(1);
            }
            _ => {}
        }
        if self.failures >= self.failure_threshold {
            if self.panics > 0 {
                Some("candidate panicked during the test window".to_string())
            } else {
                Some(format!(
                    "candidate returned {} 5xx response(s) during the test window",
                    self.server_errors
                ))
            }
        } else {
            None
        }
    }
}

fn push_event(events: &mut Vec<String>, event: String) {
    events.push(event);
    if events.len() > 32 {
        events.remove(0);
    }
}

/// Pick the health gate for a candidate. A manifest health probe wins over a
/// host-configured path, while the host's timeout and retry settings still
/// apply. Without a manifest probe the configured gate is used as before.
fn effective_health_gate(
    configured: Option<&HealthGate>,
    manifest: Option<&WorkerManifest>,
) -> Option<HealthGate> {
    let timeout_ms = configured.map(|gate| gate.timeout_ms).unwrap_or(2_000);
    let retries = configured.map(|gate| gate.retries).unwrap_or(0);
    if let Some((method, path)) = manifest.and_then(|manifest| manifest.health_probe()) {
        return Some(HealthGate {
            method: method.to_string(),
            path: path.to_string(),
            timeout_ms,
            retries,
        });
    }
    configured.cloned()
}

fn check_health(generation: &Generation, gate: &HealthGate) -> Result<(), LoadError> {
    let report = gate.check(|method, path| {
        generation
            .handle(Request::new(method, path))
            .map(|response| response.status)
            .map_err(|error| error.to_string())
    });
    if report.ok {
        Ok(())
    } else {
        Err(LoadError::Unhealthy(
            report
                .last_error
                .unwrap_or_else(|| "health check failed".to_string()),
        ))
    }
}

impl std::fmt::Debug for Reloader {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        formatter
            .debug_struct("Reloader")
            .field("path", &state.path)
            .field("generation", &state.current)
            .finish()
    }
}

impl Reloader {
    /// Load the first generation from `path`.
    ///
    /// The artifact is hard-linked to a unique staging path before loading, so
    /// the original stays replaceable even on Windows. The first open in a
    /// process also sweeps abandoned staged links from an earlier host that
    /// was killed; a failed sweep is ignored because it must never stop a host
    /// from serving.
    ///
    /// # Requires
    ///
    /// `path` names a trusted dynamic library built against the hotreload C
    /// ABI.
    ///
    /// # Ensures
    ///
    /// On `Ok`, the reloader serves the generation staged from `path`, and
    /// `path()` returns `path`. The recorded signature is
    /// [`staging::artifact_signature`](crate::staging::artifact_signature) of
    /// the staged link, or `None` when that read fails (which forces the next
    /// reload to load). On `Err`, no reloader is returned.
    ///
    /// # Panics
    ///
    /// Never panics for any `path`; staging and validation failures return
    /// [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages a link to `path`, maps it into the process, and may delete stale
    /// staged links. The process-wide sweep runs at most once per process.
    ///
    /// # Termination
    ///
    /// Returns after staging, validation and the sweep attempts.
    ///
    /// # Errors
    ///
    /// Returns [`LoadError::Stage`] when staging fails, and the load errors of
    /// [`Generation::load`] when validation fails. A sweep failure is printed
    /// and does not fail the open.
    pub fn open(path: impl Into<PathBuf>) -> Result<Reloader, LoadError> {
        Reloader::open_inner(path.into())
    }

    fn open_inner(path: PathBuf) -> Result<Reloader, LoadError> {
        if let Some(Err(error)) = crate::staging::sweep_once() {
            eprintln!("hotreload: could not sweep stale staged links: {error}");
        }
        // Hash the bytes that are actually mapped, not the source path: a
        // replacement between the hash and the load must not become a false
        // `Unchanged`.
        let staged = crate::staging::stage(&path).map_err(LoadError::Stage)?;
        let signature = crate::staging::artifact_signature(&staged).ok();
        let generation = Arc::new(Generation::adopt_staged(&staged)?);
        if let Err(error) = crate::staging::sweep_next_to(&path, DEFAULT_SWEEP_AGE) {
            eprintln!("hotreload: could not sweep local staged links: {error}");
        }
        Ok(Reloader {
            state: Mutex::new(State {
                path,
                current: generation,
                health: None,
                canary: None,
                previous: None,
                test_window: None,
                test_window_policy: None,
                test_generation: 1,
                rollbacks: 0,
                last_rollback_reason: None,
                events: Vec::new(),
                signature,
                max_generations: 0,
                loaded_generations: 1,
            }),
            in_flight: AtomicU64::new(0),
            cancelled_calls: AtomicU64::new(0),
        })
    }

    /// The artifact path most recently loaded.
    ///
    /// # Requires
    ///
    /// None.
    ///
    /// # Ensures
    ///
    /// Returns the path recorded by the last successful open or swap. An
    /// unchanged or failed reload does not change it.
    ///
    /// # Panics
    ///
    /// Never panics. A poisoned lock is recovered.
    ///
    /// # Effects
    ///
    /// None. Clones the recorded path.
    ///
    /// # Termination
    ///
    /// Returns after one lock acquisition.
    pub fn path(&self) -> PathBuf {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .path
            .clone()
    }

    /// Set the loaded-generation cap. Zero disables the cap. The cap is
    /// checked before a new generation is loaded; a refusal leaves the current
    /// generation serving.
    pub fn set_max_generations(&self, max: u64) {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .max_generations = max;
    }

    /// Configured generation cap (zero means unlimited).
    pub fn max_generations(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .max_generations
    }

    /// Generations admitted since open, including failed loads.
    pub fn loaded_generations(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .loaded_generations
    }

    fn admit_generation(&self) -> Result<(), LoadError> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.max_generations > 0 && state.loaded_generations >= state.max_generations {
            return Err(LoadError::GenerationCapReached {
                limit: state.max_generations,
            });
        }
        state.loaded_generations = state.loaded_generations.saturating_add(1);
        Ok(())
    }

    /// A snapshot of the current generation.
    ///
    /// # Requires
    ///
    /// None.
    ///
    /// # Ensures
    ///
    /// Returns a new `Arc` clone of the current generation. The generation
    /// stays loaded while the clone exists, even if a later reload swaps it
    /// out.
    ///
    /// # Panics
    ///
    /// Never panics. A poisoned lock is recovered.
    ///
    /// # Effects
    ///
    /// None beyond incrementing the generation reference count.
    ///
    /// # Termination
    ///
    /// Returns after one lock acquisition.
    pub fn current(&self) -> Arc<Generation> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(&state.current)
    }

    /// Rebuild-less reload from the same artifact path.
    ///
    /// The new library is opened before the lock is taken; if it is invalid,
    /// nothing is swapped.
    ///
    /// # Requires
    ///
    /// The artifact at `path()` is trusted and readable.
    ///
    /// # Ensures
    ///
    /// Equivalent to `reload_from(self.path())`: returns the new generation
    /// when a swap happened, or the current generation when the path and
    /// signature matched. A failed reload leaves the current generation,
    /// path and signature unchanged.
    ///
    /// # Panics
    ///
    /// Never panics; staging and validation failures return [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages and hashes the artifact and loads a generation only when
    /// [`spec::reload_decision`] returns `Swap`.
    /// An unchanged artifact removes its staged link.
    ///
    /// # Termination
    ///
    /// Returns after staging, hashing and at most one library load.
    ///
    /// # Errors
    ///
    /// Returns the staging, signature-read or validation errors of
    /// [`Reloader::reload_from_outcome`].
    pub fn reload(&self) -> Result<Arc<Generation>, LoadError> {
        self.reload_from(self.path())
    }

    /// Rebuild-less reload that reports whether the artifact changed.
    ///
    /// # Requires
    ///
    /// The artifact at `path()` is trusted and readable.
    ///
    /// # Ensures
    ///
    /// Equivalent to `reload_from_outcome(self.path())`. Returns
    /// [`Reloaded::Swapped`] only when a new generation was loaded and made
    /// current; returns [`Reloaded::Unchanged`] when the path and signature
    /// matched the current generation. A failed reload changes nothing.
    ///
    /// # Panics
    ///
    /// Never panics; staging and validation failures return [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages and hashes the artifact, removes the staged link on an unchanged
    /// artifact, and swaps the current generation on a change.
    ///
    /// # Termination
    ///
    /// Returns after staging, hashing and at most one library load.
    ///
    /// # Errors
    ///
    /// Returns the staging, signature-read or validation errors of
    /// [`Reloader::reload_from_outcome`].
    pub fn reload_outcome(&self) -> Result<Reloaded, LoadError> {
        self.reload_from_outcome(self.path())
    }

    /// Load `path` and make it current if it passes validation.
    ///
    /// The old generation is dropped after the lock is released, so its
    /// unload cannot block a concurrent request behind the mutex.
    ///
    /// # Requires
    ///
    /// `path` names a trusted dynamic library built against the hotreload C
    /// ABI.
    ///
    /// # Ensures
    ///
    /// On `Ok(generation)`, that generation is the current one returned by
    /// `current()` at the time of return. It is new when the path differs or
    /// the signature differs or is unknown, and the existing generation when
    /// the path and signature match. On `Err`, the current generation, path
    /// and signature are unchanged.
    ///
    /// # Panics
    ///
    /// Never panics; staging and validation failures return [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages and hashes `path`, loads a new library on a swap, replaces the
    /// current generation, and removes the staged link on an unchanged
    /// artifact. The old generation is dropped after the lock is released.
    ///
    /// # Termination
    ///
    /// Returns after staging, hashing and at most one library load.
    ///
    /// # Errors
    ///
    /// Returns the staging, signature-read or validation errors of
    /// [`Reloader::reload_from_outcome`].
    pub fn reload_from(&self, path: impl AsRef<Path>) -> Result<Arc<Generation>, LoadError> {
        match self.reload_from_outcome(path)? {
            Reloaded::Swapped(generation) => Ok(generation),
            Reloaded::Unchanged => Ok(self.current()),
        }
    }

    /// Like [`Reloader::reload_from`], but tells the caller whether a swap
    /// happened.
    ///
    /// The signature comes from the staged bytes, so the bytes that were
    /// hashed are the bytes that would be mapped. An unchanged artifact costs
    /// one staged link and one file read, not a new generation.
    ///
    /// # Requires
    ///
    /// `path` names a trusted dynamic library built against the hotreload C
    /// ABI.
    ///
    /// # Ensures
    ///
    /// Let `same_path` be whether `path` equals the recorded path and
    /// `candidate` the signature of the staged bytes. The decision equals
    /// [`spec::reload_decision`]:
    ///
    /// - `Unchanged`: the path and known signature match. The staged link is
    ///   removed, state and current generation are unchanged, and
    ///   [`Reloaded::Unchanged`] is returned.
    /// - `Swap`: the path differs or the signature differs or is unknown. The
    ///   staged generation is loaded and validated, state records `path` and
    ///   `Some(candidate)`, the old generation is dropped after the lock is
    ///   released, and [`Reloaded::Swapped`] returns the new generation.
    ///
    /// On `Err`, the recorded path, signature and current generation are
    /// unchanged, and no staged link remains.
    ///
    /// The decision uses the state read before loading. A concurrent reload
    /// can race with this call; the last swap to take the lock makes its
    /// generation current.
    ///
    /// # Panics
    ///
    /// Never panics; staging, signature-read and validation failures return
    /// [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages and hashes `path`, loads a new library on a swap, updates the
    /// generation state, drops the old generation outside the lock, and
    /// deletes staged links that will not be loaded.
    ///
    /// # Termination
    ///
    /// Returns after staging, hashing and at most one library load.
    ///
    /// # Errors
    ///
    /// Returns [`LoadError::Stage`] when staging or hashing fails, and the
    /// validation errors of `Generation::adopt_staged` when the new generation
    /// fails to load.
    pub fn reload_from_outcome(&self, path: impl AsRef<Path>) -> Result<Reloaded, LoadError> {
        let path = path.as_ref().to_path_buf();
        // Stage first, then hash the exact bytes that would be mapped. Hashing
        // the source path can describe bytes that a concurrent write replaced.
        let staged = crate::staging::stage(&path).map_err(LoadError::Stage)?;
        let signature = match crate::staging::artifact_signature(&staged) {
            Ok(signature) => signature,
            Err(error) => {
                let _ = std::fs::remove_file(&staged);
                return Err(LoadError::Stage(error));
            }
        };
        {
            let state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let decision = spec::reload_decision(state.path == path, state.signature, signature);
            if decision == spec::ReloadAction::Unchanged {
                let _ = std::fs::remove_file(&staged);
                return Ok(Reloaded::Unchanged);
            }
        }
        self.admit_generation()?;
        let generation = Arc::new(Generation::adopt_staged(&staged)?);
        let configured = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .health
            .clone();
        if let Some(gate) = effective_health_gate(configured.as_ref(), generation.manifest()) {
            check_health(&generation, &gate)?;
        }
        {
            let serving = self.current();
            if let (Some(old), Some(new)) = (serving.manifest(), generation.manifest()) {
                for warning in old.removal_warnings(new) {
                    eprintln!("{warning}");
                }
            }
        }
        let old = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let old = std::mem::replace(&mut state.current, Arc::clone(&generation));
            state.path = path;
            state.signature = Some(signature);
            state.canary = None;
            state.test_generation = state.test_generation.saturating_add(1);
            if let Some(policy) = state.test_window_policy.clone() {
                state.previous = Some(Arc::clone(&old));
                state.test_window = Some(TestWindowRuntime::new(state.test_generation, &policy));
                push_event(&mut state.events, "test_window_started".to_string());
            } else {
                state.previous = None;
                state.test_window = None;
            }
            old
        };
        drop(old);
        Ok(Reloaded::Swapped(generation))
    }

    /// Handle a request through a snapshot of the current generation.
    ///
    /// # Requires
    ///
    /// None. Any request is accepted.
    ///
    /// # Ensures
    ///
    /// Calls [`Generation::handle`] on `.current()`. A concurrent swap cannot
    /// change the generation that answers, and that generation stays loaded
    /// until the call returns. The result is that generation's result.
    ///
    /// # Panics
    ///
    /// Never panics in Rust; a worker panic is caught at the C-ABI boundary.
    ///
    /// # Effects
    ///
    /// Calls into the current generation. The reloader state is unchanged;
    /// the worker's own state may change.
    ///
    /// # Termination
    ///
    /// Returns when the generation's dispatch returns.
    pub fn handle(&self, request: Request) -> Result<Response, HandleError> {
        self.expire_test_window();
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let generation = self.current();
        let result = generation.handle(request);
        self.observe_test_window(&result);
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        result
    }

    /// Enable or disable the opt-in post-swap test window.
    pub fn set_test_window(&self, policy: Option<TestWindowPolicy>) {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .test_window_policy = policy;
    }

    /// Snapshot of the test window for status and the journal.
    pub fn test_window_status(&self) -> TestWindowStatus {
        self.expire_test_window();
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (
            active,
            window_state,
            candidate_generation,
            previous_generation,
            requests,
            failures,
            panics,
            server_errors,
            failure_threshold,
            max_requests,
            duration_ms,
        ) = match &state.test_window {
            Some(window) => (
                window.active,
                window.state.clone(),
                window.candidate_generation,
                Some(window.previous_generation),
                window.requests,
                window.failures,
                window.panics,
                window.server_errors,
                window.failure_threshold,
                window.max_requests,
                window.duration_ms,
            ),
            None => (
                false,
                "idle".to_string(),
                state.test_generation,
                None,
                0,
                0,
                0,
                0,
                state
                    .test_window_policy
                    .as_ref()
                    .map(|policy| policy.failure_threshold)
                    .unwrap_or(1),
                state
                    .test_window_policy
                    .as_ref()
                    .map(|policy| policy.max_requests)
                    .unwrap_or(0),
                state
                    .test_window_policy
                    .as_ref()
                    .map(|policy| policy.duration_ms)
                    .unwrap_or(0),
            ),
        };
        TestWindowStatus {
            active,
            state: window_state,
            candidate_generation,
            previous_generation,
            requests,
            failures,
            panics,
            server_errors,
            failure_threshold,
            max_requests,
            duration_ms,
            rollbacks: state.rollbacks,
            last_reason: state.last_rollback_reason.clone(),
            events: state.events.clone(),
        }
    }

    fn expire_test_window(&self) {
        let old = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let due = state
                .test_window
                .as_ref()
                .is_some_and(|window| window.active && window.expired());
            if !due {
                return;
            }
            if let Some(window) = state.test_window.as_mut() {
                window.active = false;
                window.state = "passed".to_string();
            }
            push_event(&mut state.events, "test_window_passed".to_string());
            state.previous.take()
        };
        drop(old);
    }

    fn observe_test_window(&self, result: &Result<Response, HandleError>) {
        let mut drops = Vec::new();
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(window) = state.test_window.as_mut() else {
                return;
            };
            if !window.active {
                return;
            }
            let rollback = window.observe(result);
            if let Some(reason) = rollback {
                window.active = false;
                window.state = "rolled_back".to_string();
                state.rollbacks = state.rollbacks.saturating_add(1);
                state.last_rollback_reason = Some(reason.clone());
                push_event(&mut state.events, format!("rollback: {reason}"));
                if let Some(old) = state.previous.take() {
                    let bad = std::mem::replace(&mut state.current, old);
                    drops.push(bad);
                }
            } else if window.passed_by_requests() {
                window.active = false;
                window.state = "passed".to_string();
                push_event(&mut state.events, "test_window_passed".to_string());
                if let Some(old) = state.previous.take() {
                    drops.push(old);
                }
            }
        }
        drop(drops);
    }

    /// Configure the read-only health gate used before publishing a candidate.
    pub fn set_health_gate(&self, gate: Option<HealthGate>) {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .health = gate;
    }

    /// Requests currently pinned to a generation.
    pub fn in_flight(&self) -> u64 {
        self.in_flight.load(Ordering::SeqCst)
    }

    /// Worker calls cancelled by the host so far.
    pub fn cancelled_calls(&self) -> u64 {
        self.cancelled_calls.load(Ordering::SeqCst)
    }

    /// Run a streaming call with a cancellation token while pinning the current
    /// generation. The pin is released only after the worker call returns.
    pub fn dispatch_stream_cancel<F>(
        &self,
        request: Request,
        token: CancellationToken,
        emit: F,
    ) -> Result<(), HandleError>
    where
        F: FnMut(StreamEvent) -> bool,
    {
        self.expire_test_window();
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let generation = self.current();
        let result = generation.dispatch_stream_cancel(request, token, emit);
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        if matches!(result, Err(HandleError::Cancelled)) {
            self.cancelled_calls.fetch_add(1, Ordering::SeqCst);
        }
        result
    }

    /// Stream a request body to the current generation while pinning it.
    pub fn dispatch_stream_body<F>(
        &self,
        request: Request,
        body: &[u8],
        token: CancellationToken,
        emit: F,
    ) -> Result<(), HandleError>
    where
        F: FnMut(StreamEvent) -> bool,
    {
        self.expire_test_window();
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let generation = self.current();
        let result = generation.dispatch_stream_body(request, body, token, emit);
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        result
    }

    /// Run a full-duplex WebSocket session while pinning the generation for the
    /// whole socket lifetime.
    pub fn run_websocket<F>(
        &self,
        request: Request,
        token: CancellationToken,
        bus: &WebSocketBus,
        on_frame: F,
    ) -> Result<(), HandleError>
    where
        F: FnMut(WebSocketFrame) -> bool,
    {
        self.expire_test_window();
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let generation = self.current();
        let result = generation.websocket(request, token, bus, on_frame);
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        if matches!(result, Err(HandleError::Cancelled)) {
            self.cancelled_calls.fetch_add(1, Ordering::SeqCst);
        }
        result
    }

    /// Snapshot the ready canary generation, if any.
    pub fn canary(&self) -> Option<Arc<Generation>> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .canary
            .clone()
    }

    /// Load a candidate as a canary without changing normal traffic. The
    /// configured health gate runs before the canary becomes ready.
    pub fn load_canary_from(&self, path: impl AsRef<Path>) -> Result<Arc<Generation>, LoadError> {
        self.admit_generation()?;
        let staged = crate::staging::stage(path.as_ref()).map_err(LoadError::Stage)?;
        let generation = Arc::new(Generation::adopt_staged(&staged)?);
        let configured = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .health
            .clone();
        if let Some(gate) = effective_health_gate(configured.as_ref(), generation.manifest()) {
            check_health(&generation, &gate)?;
        }
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .canary = Some(Arc::clone(&generation));
        Ok(generation)
    }

    /// Promote the ready canary to primary after a fresh health check.
    pub fn promote_canary(&self) -> Result<Arc<Generation>, LoadError> {
        let canary = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .canary
            .clone()
            .ok_or_else(|| LoadError::Unhealthy("no canary is ready".to_string()))?;
        let configured = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .health
            .clone();
        if let Some(gate) = effective_health_gate(configured.as_ref(), canary.manifest()) {
            check_health(&canary, &gate)?;
        }
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let old = std::mem::replace(&mut state.current, Arc::clone(&canary));
        state.canary = None;
        state.test_generation = state.test_generation.saturating_add(1);
        if let Some(policy) = state.test_window_policy.clone() {
            state.previous = Some(Arc::clone(&old));
            state.test_window = Some(TestWindowRuntime::new(state.test_generation, &policy));
            push_event(&mut state.events, "test_window_started".to_string());
        } else {
            state.previous = None;
            state.test_window = None;
        }
        drop(state);
        drop(old);
        Ok(canary)
    }

    /// Roll back the ready canary. Normal traffic keeps the primary.
    pub fn rollback_canary(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .canary
            .take()
            .is_some()
    }
}

impl GenerationSource for Reloader {
    fn handle(&self, request: Request) -> Result<Response, HandleError> {
        Reloader::handle(self, request)
    }

    fn dispatch_stream(
        &self,
        request: Request,
        emit: Box<dyn FnMut(StreamEvent) -> bool + Send>,
    ) -> Result<(), HandleError> {
        self.current().dispatch_stream(request, emit)
    }

    fn dispatch_stream_cancelled(
        &self,
        request: Request,
        token: CancellationToken,
        emit: Box<dyn FnMut(StreamEvent) -> bool + Send>,
    ) -> Result<(), HandleError> {
        Reloader::dispatch_stream_cancel(self, request, token, emit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny worker that always answers 200 with body `hi`.
    const OK_WORKER: &str = r#"
#include <stdlib.h>
#include <string.h>
#include "hotreload.h"
#ifdef _WIN32
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif
uint64_t hot_reload_abi(void) { return HOT_RELOAD_ABI; }
uint32_t hot_reload_protocol(void) { return HOT_RELOAD_PROTOCOL; }
hot_reload_buffer_t hot_reload_dispatch(const uint8_t *request, size_t len) {
    (void)request; (void)len;
    const char *json = "{\"status\":200,\"headers\":[],\"body\":\"aGk=\"}";
    size_t size = strlen(json);
    uint8_t *bytes = (uint8_t *)malloc(size);
    memcpy(bytes, json, size);
    hot_reload_buffer_t buffer = {bytes, size, size, 0};
    return buffer;
}
void hot_reload_free(hot_reload_buffer_t buffer) { free(buffer.ptr); }
EXPORT int32_t hot_reload_warm(void) { return 0; }
"#;

    fn ok_worker() -> Option<PathBuf> {
        let compiler = std::env::var_os("CC").or_else(|| {
            ["cc", "gcc", "clang"].into_iter().find_map(|candidate| {
                std::process::Command::new(candidate)
                    .arg("--version")
                    .output()
                    .is_ok_and(|output| output.status.success())
                    .then(|| candidate.into())
            })
        })?;
        let root = std::env::temp_dir().join(format!(
            "hotreload-reloader-{}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).ok()?;
        let source = root.join("ok_worker.c");
        std::fs::write(&source, OK_WORKER).ok()?;
        let library = root.join(format!("ok_worker{}", std::env::consts::DLL_SUFFIX));
        let mut command = std::process::Command::new(compiler);
        command.arg("-shared");
        if !cfg!(windows) {
            command.arg("-fPIC");
        }
        let built = command
            .arg("-O1")
            .arg("-I")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("include"))
            .arg("-o")
            .arg(&library)
            .arg(&source)
            .output()
            .ok()?;
        if !built.status.success() {
            eprintln!(
                "skipping reloader test: fixture did not build: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            return None;
        }
        Some(library)
    }

    #[test]
    fn identical_artifact_bytes_do_not_swap() {
        let Some(dylib) = ok_worker() else {
            eprintln!("skipping reloader test: no C compiler");
            return;
        };
        let reloader = Reloader::open(&dylib).expect("open the fixture");
        let before = reloader.current();

        let outcome = reloader
            .reload_from_outcome(&dylib)
            .expect("reload the same bytes");

        assert!(
            matches!(outcome, Reloaded::Unchanged),
            "the same artifact must not build a new generation"
        );
        assert!(
            Arc::ptr_eq(&before, &reloader.current()),
            "the current generation must be the same value"
        );
        let response = reloader.handle(Request::new("GET", "/")).unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hi");
    }
}
