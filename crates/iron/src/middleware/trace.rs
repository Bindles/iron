//! Request traces: one `iron_trace::Trace` per request, kept in a ring buffer.
//!
//! The trace is collected only when the application runs in development (or
//! `IRON_DEV` is set). Production pays one pointer check per query and no
//! allocation. The live trace is a task-local so ORM queries and view renders
//! can append to the request they belong to without threading a handle through
//! every public API.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use axum::body::HttpBody as _;
use iron_trace::{Event, Phase, Trace, GENERATION_HEADER};
use serde_json::{Map as JsonMap, Value as Json};

use crate::config::Config;
use crate::error::Result;
use crate::orm::adapter::{Adapter, Aggregate, Index, Query, TableSchema};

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

/// The positive serving generation from the hot-reload host header.
pub(crate) fn generation_from_headers(headers: &axum::http::HeaderMap) -> Option<u64> {
    headers
        .get(GENERATION_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|generation| *generation > 0)
}

/// Copy the serving generation onto the response metadata header.
pub(crate) fn apply_generation_header(
    response: &mut axum::response::Response,
    generation: Option<u64>,
) {
    let Some(generation) = generation else {
        return;
    };
    if let Ok(value) = axum::http::HeaderValue::from_str(&generation.to_string()) {
        response.headers_mut().insert(
            axum::http::HeaderName::from_static(GENERATION_HEADER),
            value,
        );
    }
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
    generation: Option<u64>,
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
        if let Some(generation) = self.generation {
            trace = trace.with_generation(generation);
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
        generation: Option<u64>,
    ) -> TraceSession {
        let mut recorder = Recorder {
            buffer,
            request_id,
            method: method.to_string(),
            path,
            route: route.map(str::to_owned),
            generation,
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

/// Start a controller span; returns `None` when tracing is off.
pub(crate) fn begin_controller(name: String) -> Option<usize> {
    with_recorder(|recorder| recorder.begin(Phase::Controller, name))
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

fn started_ms() -> Option<f64> {
    with_recorder(|recorder| recorder.now_ms())
}

fn finish_query(started: Option<f64>, name: impl FnOnce() -> String, rows: usize) {
    if let Some(start) = started {
        let name = name();
        with_recorder(|recorder| recorder.record_query(name, start, rows));
    }
}

/// Time one ORM query when a request trace is active.
pub(crate) async fn traced_query<T>(
    name: impl FnOnce() -> String,
    future: impl Future<Output = Result<T>>,
    rows: impl FnOnce(&T) -> usize,
) -> Result<T> {
    let started = started_ms();
    let result = future.await;
    if let Some(start) = started {
        let count = match &result {
            Ok(value) => rows(value),
            Err(_) => 0,
        };
        finish_query(Some(start), name, count);
    }
    result
}

/// Start a render span; returns `None` when tracing is off.
pub(crate) fn start_render() -> Option<f64> {
    started_ms()
}

/// Finish a render span started with [`start_render`].
pub(crate) fn finish_render(started: Option<f64>, template: &str) {
    if let Some(start) = started {
        let name = format!("views/{template}.html.erb");
        with_recorder(|recorder| recorder.record_render(name, start));
    }
}

/// Wrap an adapter so each ORM query adds a `query` event to the active trace.
pub(crate) fn wrap_adapter(adapter: Arc<dyn Adapter>) -> Arc<dyn Adapter> {
    Arc::new(TraceAdapter { inner: adapter })
}

struct TraceAdapter {
    inner: Arc<dyn Adapter>,
}

impl fmt::Debug for TraceAdapter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TraceAdapter")
            .field("inner", &self.inner)
            .finish()
    }
}

#[async_trait]
impl Adapter for TraceAdapter {
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()> {
        self.inner.ensure_table(schema).await
    }

    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let started = started_ms();
        let result = self.inner.insert(table, row).await;
        finish_query(
            started,
            || format!("insert {table}"),
            usize::from(result.is_ok()),
        );
        result
    }

    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let started = started_ms();
        let result = self.inner.update(table, id, changes).await;
        finish_query(
            started,
            || format!("update {table}"),
            usize::from(result.is_ok()),
        );
        result
    }

    async fn update_discarding_row(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<()> {
        let started = started_ms();
        let result = self.inner.update_discarding_row(table, id, changes).await;
        finish_query(
            started,
            || format!("update {table}"),
            usize::from(result.is_ok()),
        );
        result
    }

    async fn update_where(
        &self,
        table: &str,
        query: &Query,
        changes: JsonMap<String, Json>,
    ) -> Result<u64> {
        let started = started_ms();
        let result = self.inner.update_where(table, query, changes).await;
        let rows = result
            .as_ref()
            .map(|count| usize::try_from(*count).unwrap_or(usize::MAX))
            .unwrap_or(0);
        finish_query(started, || format!("update {table}"), rows);
        result
    }

    async fn delete(&self, table: &str, id: i64) -> Result<bool> {
        let started = started_ms();
        let result = self.inner.delete(table, id).await;
        let rows = result
            .as_ref()
            .map(|deleted| usize::from(*deleted))
            .unwrap_or(0);
        finish_query(started, || format!("delete {table}"), rows);
        result
    }

    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>> {
        let started = started_ms();
        let result = self.inner.find(table, id).await;
        let rows = result
            .as_ref()
            .map(|row| usize::from(row.is_some()))
            .unwrap_or(0);
        finish_query(started, || format!("find {table}"), rows);
        result
    }

    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>> {
        let started = started_ms();
        let result = self.inner.select(table, query).await;
        let rows = result.as_ref().map(Vec::len).unwrap_or(0);
        finish_query(started, || format!("select {table}"), rows);
        result
    }

    async fn count(&self, table: &str, query: &Query) -> Result<u64> {
        let started = started_ms();
        let result = self.inner.count(table, query).await;
        let rows = result
            .as_ref()
            .map(|count| usize::try_from(*count).unwrap_or(usize::MAX))
            .unwrap_or(0);
        finish_query(started, || format!("count {table}"), rows);
        result
    }

    async fn insert_many(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<u64> {
        let count = rows.len();
        let started = started_ms();
        let result = self.inner.insert_many(table, rows).await;
        let written = result
            .as_ref()
            .map(|written| usize::try_from(*written).unwrap_or(count))
            .unwrap_or(0);
        finish_query(started, || format!("insert {table}"), written);
        result
    }

    async fn upsert_many(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<u64> {
        let count = rows.len();
        let started = started_ms();
        let result = self.inner.upsert_many(table, rows).await;
        let written = result
            .as_ref()
            .map(|written| usize::try_from(*written).unwrap_or(count))
            .unwrap_or(0);
        finish_query(started, || format!("upsert {table}"), written);
        result
    }

    async fn project(
        &self,
        table: &str,
        query: &Query,
        columns: &[String],
        distinct: bool,
    ) -> Result<Vec<Vec<Json>>> {
        let started = started_ms();
        let result = self.inner.project(table, query, columns, distinct).await;
        let rows = result.as_ref().map(Vec::len).unwrap_or(0);
        finish_query(started, || format!("select {table}"), rows);
        result
    }

    async fn aggregate(
        &self,
        table: &str,
        query: &Query,
        column: &str,
        function: Aggregate,
    ) -> Result<Option<Json>> {
        let started = started_ms();
        let result = self.inner.aggregate(table, query, column, function).await;
        let rows = result
            .as_ref()
            .map(|value| usize::from(value.is_some()))
            .unwrap_or(0);
        finish_query(started, || format!("aggregate {table}"), rows);
        result
    }

    async fn count_distinct(
        &self,
        table: &str,
        query: &Query,
        column: Option<&str>,
    ) -> Result<u64> {
        let started = started_ms();
        let result = self.inner.count_distinct(table, query, column).await;
        let rows = result
            .as_ref()
            .map(|count| usize::try_from(*count).unwrap_or(usize::MAX))
            .unwrap_or(0);
        finish_query(started, || format!("count {table}"), rows);
        result
    }

    fn supports_transactions(&self) -> bool {
        self.inner.supports_transactions()
    }

    async fn begin_transaction(&self, nested: bool) -> Result<()> {
        self.inner.begin_transaction(nested).await
    }

    async fn commit_transaction(&self, nested: bool) -> Result<()> {
        self.inner.commit_transaction(nested).await
    }

    async fn rollback_transaction(&self, nested: bool) -> Result<()> {
        self.inner.rollback_transaction(nested).await
    }

    fn abort_transaction(&self, nested: bool) {
        self.inner.abort_transaction(nested)
    }

    async fn delete_where(&self, table: &str, query: &Query) -> Result<u64> {
        let started = started_ms();
        let result = self.inner.delete_where(table, query).await;
        let rows = result
            .as_ref()
            .map(|count| usize::try_from(*count).unwrap_or(usize::MAX))
            .unwrap_or(0);
        finish_query(started, || format!("delete {table}"), rows);
        result
    }

    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        let count = rows.len();
        let started = started_ms();
        let result = self.inner.restore_rows(table, rows).await;
        finish_query(
            started,
            || format!("insert {table}"),
            if result.is_ok() { count } else { 0 },
        );
        result
    }

    async fn drop_table(&self, table: &str) -> Result<()> {
        self.inner.drop_table(table).await
    }

    async fn tables(&self) -> Result<Vec<String>> {
        self.inner.tables().await
    }

    async fn schema(&self, table: &str) -> Result<Option<TableSchema>> {
        self.inner.schema(table).await
    }

    async fn create_index(&self, table: &str, index: &Index) -> Result<()> {
        self.inner.create_index(table, index).await
    }

    async fn drop_index(&self, table: &str, name: &str) -> Result<()> {
        self.inner.drop_index(table, name).await
    }

    async fn indexes(&self, table: &str) -> Result<Vec<Index>> {
        self.inner.indexes(table).await
    }

    fn describe(&self) -> String {
        self.inner.describe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_tags_the_trace_and_response_header() {
        let buffer = TraceBuffer::new(4);
        let session = TraceSession::new(
            buffer.clone(),
            "req-1".to_string(),
            "GET",
            "/items/1".to_string(),
            "2026-12-31T00:00:00.000Z".to_string(),
            Some("/items/:id"),
            Some(7),
        );
        session.finish(500, 12);
        let trace = buffer.latest().expect("trace stored");
        assert_eq!(trace.schema, 2);
        assert_eq!(trace.generation, Some(7));
        assert_eq!(trace.status, 500);
        assert_eq!(trace.route.as_deref(), Some("/items/:id"));
        trace.validate().unwrap();

        let mut response = axum::response::Response::new(axum::body::Body::empty());
        apply_generation_header(&mut response, Some(7));
        assert_eq!(
            response.headers().get(GENERATION_HEADER).unwrap(),
            "7"
        );
    }

    #[test]
    fn generation_header_ignores_missing_and_invalid_values() {
        let mut headers = axum::http::HeaderMap::new();
        assert_eq!(generation_from_headers(&headers), None);
        headers.insert(
            axum::http::HeaderName::from_static(GENERATION_HEADER),
            axum::http::HeaderValue::from_static("0"),
        );
        assert_eq!(generation_from_headers(&headers), None);
        headers.insert(
            axum::http::HeaderName::from_static(GENERATION_HEADER),
            axum::http::HeaderValue::from_static("not-a-number"),
        );
        assert_eq!(generation_from_headers(&headers), None);
        headers.insert(
            axum::http::HeaderName::from_static(GENERATION_HEADER),
            axum::http::HeaderValue::from_static("12"),
        );
        assert_eq!(generation_from_headers(&headers), Some(12));
    }
}
