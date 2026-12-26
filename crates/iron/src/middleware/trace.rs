//! Request traces: one `iron_trace::Trace` per request, kept in a ring buffer.
//!
//! The trace is collected only when the application runs in development (or
//! `IRON_DEV` is set). Production pays one pointer check per query and no
//! allocation. The live trace is a task-local so ORM queries and view renders
//! can append to the request they belong to without threading a handle through
//! every public API.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::body::HttpBody as _;
use iron_trace::{Event, Phase, Trace};
use serde_json::Value as Json;

use crate::config::Config;

/// How many traces the development ring buffer keeps by default.
pub const DEFAULT_CAPACITY: usize = 50;

tokio::task_local! {
    static CURRENT: Arc<Mutex<Recorder>>;
}

/// A cloneable ring buffer of finished traces.
///
/// # Examples
///
/// ```
/// # use iron::middleware::trace::TraceBuffer;
/// let buffer = TraceBuffer::new(2);
/// assert!(buffer.is_empty());
/// ```
#[derive(Clone, Debug)]
pub struct TraceBuffer {
    inner: Arc<Mutex<VecDeque<Trace>>>,
    capacity: usize,
}

impl Default for TraceBuffer {
    fn default() -> TraceBuffer {
        TraceBuffer::new(DEFAULT_CAPACITY)
    }
}

impl TraceBuffer {
    /// A buffer that keeps the newest `capacity` traces (at least one).
    pub fn new(capacity: usize) -> TraceBuffer {
        let capacity = capacity.max(1);
        TraceBuffer {
            inner: Arc::new(Mutex::new(VecDeque::with_capacity(capacity))),
            capacity,
        }
    }

    /// Add one finished trace, dropping the oldest when the buffer is full.
    pub fn push(&self, trace: Trace) {
        let mut guard = self.lock();
        while guard.len() >= self.capacity {
            guard.pop_front();
        }
        guard.push_back(trace);
    }

    /// The most recent trace.
    pub fn latest(&self) -> Option<Trace> {
        self.lock().back().cloned()
    }

    /// The most recent trace with `request_id`.
    pub fn by_request_id(&self, request_id: &str) -> Option<Trace> {
        self.lock()
            .iter()
            .rev()
            .find(|trace| trace.request_id == request_id)
            .cloned()
    }

    /// Remove every trace.
    pub fn clear(&self) {
        self.lock().clear();
    }

    /// How many traces are kept.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether the buffer has no traces.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Trace>> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Whether this application collects request traces.
pub(crate) fn enabled(config: &Config) -> bool {
    config.is_development() || std::env::var_os("IRON_DEV").is_some()
}

/// The request id from a non-empty `x-request-id` header, or a fresh one.
pub(crate) fn request_id(header: Option<&str>) -> String {
    header
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string())
}

/// RFC 3339 UTC with millisecond precision and a `Z` suffix.
pub(crate) fn started_at_now() -> String {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let base = crate::time::UtcTime::from_unix(elapsed.as_secs() as i64).to_rfc3339();
    format!(
        "{}.{:03}Z",
        base.trim_end_matches('Z'),
        elapsed.subsec_millis()
    )
}

/// The number of response body bytes.
pub(crate) fn response_bytes(response: &axum::response::Response) -> usize {
    if let Some(exact) = response.body().size_hint().exact() {
        return exact as usize;
    }
    response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0)
}

struct Span {
    phase: Phase,
    name: String,
    start_ms: f64,
    duration_ms: f64,
    parent: Option<usize>,
    data: BTreeMap<String, Json>,
    seq: usize,
    finished: bool,
}

struct Recorder {
    buffer: TraceBuffer,
    request_id: String,
    method: String,
    path: String,
    route: Option<String>,
    started_at: String,
    started: Instant,
    spans: Vec<Span>,
    parent_stack: Vec<usize>,
    next_seq: usize,
}

impl Recorder {
    fn now_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    fn push_span(
        &mut self,
        phase: Phase,
        name: String,
        start_ms: f64,
        duration_ms: f64,
        parent: Option<usize>,
        data: BTreeMap<String, Json>,
    ) -> usize {
        let seq = self.next_seq;
        self.next_seq += 1;
        let index = self.spans.len();
        self.spans.push(Span {
            phase,
            name,
            start_ms,
            duration_ms,
            parent,
            data,
            seq,
            finished: false,
        });
        index
    }

    fn begin(&mut self, phase: Phase, name: String) -> usize {
        let start_ms = self.now_ms();
        let parent = self.parent_stack.last().copied();
        let index = self.push_span(phase, name, start_ms, 0.0, parent, BTreeMap::new());
        self.parent_stack.push(index);
        index
    }

    fn end(&mut self, index: usize) {
        let now = self.now_ms();
        if let Some(span) = self.spans.get_mut(index) {
            if !span.finished {
                span.duration_ms = (now - span.start_ms).max(0.0);
                span.finished = true;
            }
        }
        if self.parent_stack.last() == Some(&index) {
            self.parent_stack.pop();
        } else if let Some(position) = self.parent_stack.iter().rposition(|&item| item == index) {
            self.parent_stack.remove(position);
        }
    }

    fn leaf(
        &mut self,
        phase: Phase,
        name: String,
        start_ms: f64,
        duration_ms: f64,
        parent: Option<usize>,
        data: BTreeMap<String, Json>,
    ) {
        let index = self.push_span(phase, name, start_ms, duration_ms, parent, data);
        if let Some(span) = self.spans.get_mut(index) {
            span.finished = true;
        }
    }

    fn record_query(&mut self, name: String, start_ms: f64, rows: usize) {
        let now = self.now_ms();
        let parent = self.parent_stack.last().copied();
        let mut data = BTreeMap::new();
        data.insert("rows".to_string(), Json::from(rows));
        self.leaf(
            Phase::Query,
            name,
            start_ms,
            (now - start_ms).max(0.0),
            parent,
            data,
        );
    }

    fn record_render(&mut self, name: String, start_ms: f64) {
        let now = self.now_ms();
        let parent = self.parent_stack.last().copied();
        self.leaf(
            Phase::Render,
            name,
            start_ms,
            (now - start_ms).max(0.0),
            parent,
            BTreeMap::new(),
        );
    }

    fn record_controller_error(&mut self, index: usize) {
        let Some(span) = self.spans.get(index) else {
            return;
        };
        let start = span.start_ms;
        let duration = span.duration_ms;
        self.leaf(
            Phase::Controller,
            "error".to_string(),
            start,
            duration,
            None,
            BTreeMap::new(),
        );
    }

    fn finish(&mut self, status: u16) {
        let now = self.now_ms();
        for span in &mut self.spans {
            if !span.finished {
                span.duration_ms = (now - span.start_ms).max(0.0);
                span.finished = true;
            }
        }
        // A child must sit inside its parent's range (TRACE.md rule 7).
        let count = self.spans.len();
        for index in 0..count {
            let Some(parent) = self.spans[index].parent else {
                continue;
            };
            if parent >= count {
                continue;
            }
            let child_start = self.spans[index].start_ms;
            let child_end = child_start + self.spans[index].duration_ms;
            let parent_start = self.spans[parent].start_ms;
            let parent_end = parent_start + self.spans[parent].duration_ms;
            let new_start = parent_start.min(child_start);
            let new_end = parent_end.max(child_end);
            self.spans[parent].start_ms = new_start;
            self.spans[parent].duration_ms = (new_end - new_start).max(0.0);
        }

        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by(|&left, &right| {
            let a = &self.spans[left];
            let b = &self.spans[right];
            a.start_ms
                .partial_cmp(&b.start_ms)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.seq.cmp(&b.seq))
        });
        let mut ids = vec![0u32; count];
        for (position, &index) in order.iter().enumerate() {
            ids[index] = position as u32 + 1;
        }
        let events: Vec<Event> = order
            .iter()
            .map(|&index| {
                let span = &self.spans[index];
                let mut event = Event::new(
                    span.phase,
                    span.name.clone(),
                    span.start_ms.max(0.0),
                    span.duration_ms.max(0.0),
                );
                if let Some(parent) = span.parent {
                    if let Some(&id) = ids.get(parent) {
                        if id != 0 {
                            event = event.with_parent(id);
                        }
                    }
                }
                for (key, value) in &span.data {
                    event = event.with_data(key.clone(), value.clone());
                }
                event
            })
            .collect();

        let total_ms = self.now_ms().max(0.0);
        let mut trace = Trace::new(
            self.request_id.clone(),
            self.method.clone(),
            self.path.clone(),
            self.started_at.clone(),
        );
        if let Some(route) = &self.route {
            trace = trace.with_route(route.clone());
        }
        for event in events {
            trace.push(event);
        }
        trace.finish(status, total_ms);
        if trace.validate().is_ok() {
            self.buffer.push(trace);
        } else {
            debug_assert!(false, "request trace failed validation: {trace:?}");
        }
    }
}

/// The live trace for one request. Cloning shares the same recorder.
#[derive(Clone)]
pub(crate) struct TraceSession {
    recorder: Arc<Mutex<Recorder>>,
}

impl TraceSession {
    pub(crate) fn new(
        buffer: TraceBuffer,
        request_id: String,
        method: &str,
        path: String,
        started_at: String,
        route: Option<&str>,
    ) -> TraceSession {
        let mut recorder = Recorder {
            buffer,
            request_id,
            method: method.to_string(),
            path,
            route: route.map(str::to_owned),
            started_at,
            started: Instant::now(),
            spans: Vec::new(),
            parent_stack: Vec::new(),
            next_seq: 0,
        };
        if let Some(pattern) = route {
            let mut data = BTreeMap::new();
            data.insert("route".to_string(), Json::from(pattern));
            recorder.leaf(Phase::Route, "match".to_string(), 0.0, 0.0, None, data);
        }
        TraceSession {
            recorder: Arc::new(Mutex::new(recorder)),
        }
    }

    pub(crate) fn record_middleware(&self, layer: &str) {
        let mut recorder = self
            .recorder
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let start = recorder.now_ms();
        let mut data = BTreeMap::new();
        data.insert("layer".to_string(), Json::from(layer));
        recorder.leaf(Phase::Middleware, layer.to_string(), start, 0.0, None, data);
    }

    pub(crate) fn finish(&self, status: u16, bytes: usize) {
        let mut recorder = self
            .recorder
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let start = recorder.now_ms();
        let mut data = BTreeMap::new();
        data.insert("bytes".to_string(), Json::from(bytes));
        recorder.leaf(Phase::Response, "send".to_string(), start, 0.0, None, data);
        recorder.finish(status);
    }
}

/// Run `future` with `session` as the active trace.
pub(crate) async fn scope<F: Future>(session: TraceSession, future: F) -> F::Output {
    ensure_observer();
    CURRENT.scope(session.recorder.clone(), future).await
}

fn with_recorder<R>(work: impl FnOnce(&mut Recorder) -> R) -> Option<R> {
    CURRENT
        .try_with(|recorder| {
            let mut guard = recorder
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            work(&mut guard)
        })
        .ok()
}

/// Start a controller span from its two parts. The `controller#action` name is
/// formatted inside the recorder only, so a request without an active trace
/// allocates nothing.
pub(crate) fn begin_controller_parts(controller: &str, action: &str) -> Option<usize> {
    with_recorder(|recorder| recorder.begin(Phase::Controller, format!("{controller}#{action}")))
}

/// End one span started with [`begin_controller`].
pub(crate) fn end_span(span: Option<usize>) {
    if let Some(index) = span {
        with_recorder(|recorder| recorder.end(index));
    }
}

/// Record the `error` controller event after a failed action.
pub(crate) fn controller_failed(span: Option<usize>) {
    if let Some(index) = span {
        with_recorder(|recorder| recorder.record_controller_error(index));
    }
}

/// Record the `error` controller event when an action, filter or around
/// filter fails.
pub(crate) fn controller_error() {
    with_recorder(|recorder| {
        let start = recorder.now_ms();
        recorder.leaf(
            Phase::Controller,
            "error".to_string(),
            start,
            0.0,
            None,
            BTreeMap::new(),
        );
    });
}

/// Start a render span; returns `None` when tracing is off.
pub(crate) fn start_render() -> Option<f64> {
    with_recorder(|recorder| recorder.now_ms())
}

/// Finish a render span started with [`start_render`].
pub(crate) fn finish_render(started: Option<f64>, template: &str) {
    if let Some(start) = started {
        let name = format!("views/{template}.html.erb");
        with_recorder(|recorder| recorder.record_render(name, start));
    }
}

/// The trace module's process-wide query observer.
struct TraceObserver;

impl crate::orm::observer::QueryObserver for TraceObserver {
    fn started_ms(&self) -> Option<f64> {
        with_recorder(|recorder| recorder.now_ms())
    }

    fn finish_query(&self, started: f64, name: &str, rows: usize) {
        with_recorder(|recorder| recorder.record_query(name.to_string(), started, rows));
    }
}

static OBSERVER: TraceObserver = TraceObserver;
static INSTALL_OBSERVER: std::sync::Once = std::sync::Once::new();

fn ensure_observer() {
    INSTALL_OBSERVER.call_once(|| {
        crate::orm::observer::set(&OBSERVER);
    });
}
