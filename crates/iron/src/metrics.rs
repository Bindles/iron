//! Dependency-free HTTP metrics seam.
//!
//! One [`RequestMetric`] is recorded at the router edge for each completed
//! response: controller routes, mounted routers, method mismatches and the
//! fallback (static file or 404). Each sample carries the method, matched route
//! name, response status and duration. A host installs a [`MetricsRecorder`] on
//! an [`Application`](crate::Application) with
//! [`Application::set_metrics_recorder`](crate::Application::set_metrics_recorder);
//! the default is no recorder, so the default path pays one option check and no
//! allocation.
//!
//! No collector, exporter or OpenTelemetry dependency is required. The
//! optional `metrics-otel` feature adds a dependency-free bridge that turns each
//! sample into OpenTelemetry-shaped points for a host-supplied exporter; see
//! `METRICS.md`.
//!
//! ```
//! use std::sync::Arc;
//! use std::time::Duration;
//! use iron::http::Method;
//! use iron::metrics::{HttpMetrics, MemoryRecorder, RequestMetric};
//!
//! let recorder = Arc::new(MemoryRecorder::new());
//! let metrics = HttpMetrics::new(recorder.clone());
//! metrics.record(RequestMetric {
//!     method: Method::Get,
//!     route: "/posts".to_string(),
//!     status: 200,
//!     duration: Duration::from_millis(2),
//! });
//! assert_eq!(recorder.samples().len(), 1);
//! ```

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::http::Method;

/// The route name used for a response that matched no iron route (a static
/// file or a 404 page).
pub const UNMATCHED_ROUTE: &str = "unmatched";

/// One completed HTTP request sample.
///
/// `route` is low-cardinality: the matched iron route pattern (for example
/// `/posts/:id`), the matched pattern of a mounted axum router (for example
/// `/health`), or [`UNMATCHED_ROUTE`] for the static-file/404 fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestMetric {
    /// The request method.
    pub method: Method,
    /// The matched route pattern, or [`UNMATCHED_ROUTE`].
    pub route: String,
    /// The response status code.
    pub status: u16,
    /// The elapsed time from dispatch to the final response.
    pub duration: Duration,
}

/// A sink for completed HTTP request samples.
///
/// `record` runs on the request task after the response is built. Keep it
/// cheap and do not block on network I/O; hand samples to a bounded channel or
/// an aggregator in an exporter implementation.
pub trait MetricsRecorder: Send + Sync + 'static {
    /// Record one completed request.
    fn record(&self, sample: &RequestMetric);
}

/// A cloneable metrics handle held by an application.
///
/// `HttpMetrics::default()` has no recorder and does nothing. Clones share the
/// same recorder.
#[derive(Clone, Default)]
pub struct HttpMetrics {
    recorder: Option<Arc<dyn MetricsRecorder>>,
}

impl fmt::Debug for HttpMetrics {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HttpMetrics")
            .field("enabled", &self.recorder.is_some())
            .finish()
    }
}

impl HttpMetrics {
    /// A disabled handle with no recorder.
    pub fn disabled() -> Self {
        Self::default()
    }

    /// A handle that sends every sample to `recorder`.
    pub fn new(recorder: Arc<dyn MetricsRecorder>) -> Self {
        Self {
            recorder: Some(recorder),
        }
    }

    /// Whether a recorder is installed.
    pub fn enabled(&self) -> bool {
        self.recorder.is_some()
    }

    /// Send one completed request to the installed recorder, if any.
    pub fn record(&self, sample: RequestMetric) {
        if let Some(recorder) = &self.recorder {
            recorder.record(&sample);
        }
    }
}

/// A thread-safe in-memory recorder for tests and local diagnostics.
///
/// Clones share one sample list. It stores every sample, so use it in tests or
/// short-lived diagnostics, not as an unbounded production store.
#[derive(Debug, Clone, Default)]
pub struct MemoryRecorder {
    samples: Arc<Mutex<Vec<RequestMetric>>>,
}

impl MemoryRecorder {
    /// An empty recorder.
    pub fn new() -> Self {
        Self::default()
    }

    /// A copy of every sample recorded so far, in completion order.
    pub fn samples(&self) -> Vec<RequestMetric> {
        self.lock().clone()
    }

    /// How many samples were recorded.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether no sample was recorded.
    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Drop every stored sample.
    pub fn clear(&self) {
        self.lock().clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<RequestMetric>> {
        self.samples
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl MetricsRecorder for MemoryRecorder {
    fn record(&self, sample: &RequestMetric) {
        self.lock().push(sample.clone());
    }
}

/// Optional dependency-free OpenTelemetry-shaped exporter bridge.
///
/// Enable the `metrics-otel` Cargo feature to compile this module. It does not
/// link the OpenTelemetry SDK; the host supplies an [`Exporter`] that forwards
/// each [`OtelPoint`] to its meter provider.
#[cfg(feature = "metrics-otel")]
pub mod otel {
    use std::sync::Arc;

    use super::{HttpMetrics, MetricsRecorder, RequestMetric};

    /// The OpenTelemetry instrument shape of a point.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum InstrumentKind {
        /// A monotonic counter.
        Counter,
        /// A value distribution; the SDK records count, sum and buckets.
        Histogram,
    }

    /// One OpenTelemetry-shaped metric point.
    ///
    /// Instrument names, units and attributes follow the OpenTelemetry HTTP
    /// semantic conventions where they exist. See `METRICS.md` for the stable
    /// and beta signal boundary.
    #[derive(Debug, Clone, PartialEq)]
    pub struct OtelPoint {
        /// The instrument name.
        pub name: &'static str,
        /// The instrument kind.
        pub kind: InstrumentKind,
        /// The numeric value: `1` for a count, seconds for a duration.
        pub value: f64,
        /// The unit, such as `{request}` or `s`.
        pub unit: &'static str,
        /// Low-cardinality attributes: method, route and status code.
        pub attributes: Vec<(&'static str, String)>,
    }

    /// A host-supplied OTel export hook.
    ///
    /// Forward each point to the OTel meter provider's counter or histogram.
    /// `export` runs on the request task; use a non-blocking SDK handle.
    pub trait Exporter: Send + Sync + 'static {
        /// Export one metric point.
        fn export(&self, point: OtelPoint);
    }

    /// A recorder that emits OTel-shaped request count and duration points.
    #[derive(Clone)]
    pub struct Recorder {
        exporter: Arc<dyn Exporter>,
    }

    impl Recorder {
        /// Build a recorder that sends points to `exporter`.
        pub fn new(exporter: Arc<dyn Exporter>) -> Self {
            Self { exporter }
        }

        /// Build an [`HttpMetrics`] handle around `exporter`.
        pub fn handle(exporter: Arc<dyn Exporter>) -> HttpMetrics {
            HttpMetrics::new(Arc::new(Self::new(exporter)))
        }
    }

    impl MetricsRecorder for Recorder {
        fn record(&self, sample: &RequestMetric) {
            let attributes = vec![
                ("http.request.method", sample.method.as_str().to_string()),
                ("http.route", sample.route.clone()),
                ("http.response.status_code", sample.status.to_string()),
            ];
            self.exporter.export(OtelPoint {
                name: "http.server.request.count",
                kind: InstrumentKind::Counter,
                value: 1.0,
                unit: "{request}",
                attributes: attributes.clone(),
            });
            self.exporter.export(OtelPoint {
                name: "http.server.request.duration",
                kind: InstrumentKind::Histogram,
                value: sample.duration.as_secs_f64(),
                unit: "s",
                attributes,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_memory_recorder_keeps_method_route_status_and_duration() {
        let recorder = Arc::new(MemoryRecorder::new());
        let metrics = HttpMetrics::new(recorder.clone());
        assert!(metrics.enabled());
        assert!(recorder.is_empty());

        let sample = RequestMetric {
            method: Method::Get,
            route: "/posts/:id".to_string(),
            status: 200,
            duration: Duration::from_millis(7),
        };
        metrics.record(sample.clone());

        assert_eq!(recorder.len(), 1);
        assert_eq!(recorder.samples(), vec![sample]);
        recorder.clear();
        assert!(recorder.is_empty());
    }

    #[test]
    fn disabled_metrics_have_no_recorder_to_call() {
        let metrics = HttpMetrics::disabled();
        assert!(!metrics.enabled());
        metrics.record(RequestMetric {
            method: Method::Post,
            route: "/posts".to_string(),
            status: 201,
            duration: Duration::from_micros(1),
        });
    }

    #[cfg(feature = "metrics-otel")]
    #[test]
    fn the_otel_bridge_emits_count_and_duration_points_with_semantic_attributes() {
        use std::sync::Mutex;

        struct Collect(Mutex<Vec<otel::OtelPoint>>);
        impl otel::Exporter for Collect {
            fn export(&self, point: otel::OtelPoint) {
                self.0.lock().unwrap().push(point);
            }
        }

        let exporter = Arc::new(Collect(Mutex::new(Vec::new())));
        let metrics = otel::Recorder::handle(exporter.clone());
        metrics.record(RequestMetric {
            method: Method::Patch,
            route: "/posts/:id".to_string(),
            status: 422,
            duration: Duration::from_millis(12),
        });

        let points = exporter.0.lock().unwrap();
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].name, "http.server.request.count");
        assert_eq!(points[0].kind, otel::InstrumentKind::Counter);
        assert_eq!(points[0].value, 1.0);
        assert_eq!(points[1].name, "http.server.request.duration");
        assert_eq!(points[1].kind, otel::InstrumentKind::Histogram);
        assert!((points[1].value - 0.012).abs() < 1e-9);
        assert_eq!(points[1].unit, "s");
        assert!(points[1]
            .attributes
            .contains(&("http.request.method", "PATCH".to_string())));
        assert!(points[1]
            .attributes
            .contains(&("http.route", "/posts/:id".to_string())));
        assert!(points[1]
            .attributes
            .contains(&("http.response.status_code", "422".to_string())));
    }
}
