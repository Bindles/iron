//! The schema-2 trace document.
//!
//! The field names, phase names and validation rules are the public contract.
//! Schema 2 adds the optional serving `generation` field. A rename or a new
//! phase is a schema bump.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The only trace schema this crate writes and reads.
pub const SCHEMA_VERSION: u32 = 2;
/// JSON field that carries the serving generation identity.
pub const GENERATION_FIELD: &str = "generation";
/// Response header that carries the serving generation identity.
pub const GENERATION_HEADER: &str = "x-iron-generation";

/// Allowed clock slack between an event and its parent or the total, in
/// milliseconds.
const CLOCK_SLACK_MS: f64 = 1.0;

/// One request, job or delivery, with its events in start order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    /// Format version. Always [`SCHEMA_VERSION`] for a trace this crate writes.
    pub schema: u32,
    /// The request id from the request layer.
    pub request_id: String,
    /// HTTP method, uppercase. `JOB` for a background job.
    pub method: String,
    /// Request path, no query string.
    pub path: String,
    /// The matched route pattern, or `null` when no route matched.
    #[serde(default)]
    pub route: Option<String>,
    /// Serving generation identity from the hot-reload host, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u64>,
    /// Response status. `0` when the request did not produce one.
    pub status: u16,
    /// RFC 3339 UTC with millisecond precision and `Z`.
    pub started_at: String,
    /// Wall time from entry to response, in milliseconds.
    pub total_ms: f64,
    /// Events, ordered by `start_ms`, then `id`.
    pub events: Vec<Event>,
}

impl Trace {
    /// Start a trace with no events and no status.
    pub fn new(
        request_id: impl Into<String>,
        method: impl Into<String>,
        path: impl Into<String>,
        started_at: impl Into<String>,
    ) -> Self {
        Self {
            schema: SCHEMA_VERSION,
            request_id: request_id.into(),
            method: method.into(),
            path: path.into(),
            route: None,
            generation: None,
            status: 0,
            started_at: started_at.into(),
            total_ms: 0.0,
            events: Vec::new(),
        }
    }

    /// Set the matched route pattern.
    pub fn with_route(mut self, route: impl Into<String>) -> Self {
        self.route = Some(route.into());
        self
    }

    /// Tag the trace with the serving generation identity.
    pub fn with_generation(mut self, generation: u64) -> Self {
        self.generation = Some(generation);
        self
    }

    /// Append an event and return its id.
    ///
    /// An event with id `0` is assigned the next free id. An event with a
    /// non-zero id keeps it. The caller is responsible for uniqueness and
    /// order; [`Trace::validate`] checks both.
    pub fn push(&mut self, mut event: Event) -> u32 {
        if event.id == 0 {
            event.id = self.events.iter().map(|event| event.id).max().unwrap_or(0) + 1;
        }
        let id = event.id;
        self.events.push(event);
        id
    }

    /// Set the response status and total wall time.
    pub fn finish(&mut self, status: u16, total_ms: f64) {
        self.status = status;
        self.total_ms = total_ms;
    }

    /// The number of events in one phase.
    pub fn count(&self, phase: Phase) -> usize {
        self.events
            .iter()
            .filter(|event| event.phase == phase)
            .count()
    }

    /// Validate the document against the schema-2 rules.
    pub fn validate(&self) -> Result<(), TraceError> {
        if self.schema != SCHEMA_VERSION {
            return Err(TraceError::UnsupportedSchema {
                found: self.schema,
                supported: SCHEMA_VERSION,
            });
        }
        if self.generation == Some(0) {
            return Err(TraceError::ZeroGeneration);
        }
        if !self.total_ms.is_finite() {
            return Err(TraceError::NonFiniteTotal);
        }
        if self.total_ms < 0.0 {
            return Err(TraceError::TotalNegative);
        }

        // id -> (start, end) for earlier events only.
        let mut seen: HashMap<u32, (f64, f64)> = HashMap::new();
        let mut previous: Option<(f64, u32)> = None;

        for (index, event) in self.events.iter().enumerate() {
            if !event.start_ms.is_finite() || !event.duration_ms.is_finite() {
                return Err(TraceError::NonFiniteTime { event: event.id });
            }
            if event.start_ms < 0.0 || event.duration_ms < 0.0 {
                return Err(TraceError::NegativeTime { event: event.id });
            }
            if seen.contains_key(&event.id) {
                return Err(TraceError::DuplicateId(event.id));
            }

            if let Some(parent_id) = event.parent {
                if !seen.contains_key(&parent_id) {
                    return Err(TraceError::ParentNotEarlier {
                        event: event.id,
                        parent: parent_id,
                    });
                }
            }

            if let Some((previous_start, previous_id)) = previous {
                let out_of_order = event.start_ms < previous_start
                    || (event.start_ms == previous_start && event.id <= previous_id);
                if out_of_order {
                    return Err(TraceError::OutOfOrder {
                        index,
                        previous: previous_id,
                        current: event.id,
                    });
                }
            }

            if let Some(parent_id) = event.parent {
                let &(parent_start, parent_end) = seen.get(&parent_id).expect("parent was checked");
                let event_end = event.start_ms + event.duration_ms;
                if event.start_ms + CLOCK_SLACK_MS < parent_start
                    || event_end > parent_end + CLOCK_SLACK_MS
                {
                    return Err(TraceError::EventExceedsParent {
                        event: event.id,
                        parent: parent_id,
                    });
                }
            }

            if event.start_ms + event.duration_ms > self.total_ms + CLOCK_SLACK_MS {
                return Err(TraceError::EventExceedsTotal { event: event.id });
            }

            seen.insert(
                event.id,
                (event.start_ms, event.start_ms + event.duration_ms),
            );
            previous = Some((event.start_ms, event.id));
        }

        Ok(())
    }

    /// Serialize to compact JSON.
    pub fn to_json(&self) -> Result<String, TraceError> {
        serde_json::to_string(self).map_err(|error| TraceError::Json(error.to_string()))
    }

    /// Serialize to pretty JSON, for a person or a fixture file.
    pub fn to_json_pretty(&self) -> Result<String, TraceError> {
        serde_json::to_string_pretty(self).map_err(|error| TraceError::Json(error.to_string()))
    }

    /// Read a document.
    ///
    /// The schema version and the JSON shape (including phase names) are
    /// checked here. Structural rules that a viewer can still draw around,
    /// such as order and parent ranges, are checked by [`Trace::validate`].
    pub fn from_json(text: &str) -> Result<Self, TraceError> {
        let trace: Trace =
            serde_json::from_str(text).map_err(|error| TraceError::Json(error.to_string()))?;
        if trace.schema != SCHEMA_VERSION {
            return Err(TraceError::UnsupportedSchema {
                found: trace.schema,
                supported: SCHEMA_VERSION,
            });
        }
        Ok(trace)
    }
}

/// One phase of a request or job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// The router matched a pattern.
    Route,
    /// A middleware layer ran.
    Middleware,
    /// The dispatcher called a controller action.
    Controller,
    /// The ORM ran a statement.
    Query,
    /// A template rendered.
    Render,
    /// The server sent the response.
    Response,
    /// A background job ran.
    Job,
    /// A mailer delivered a message.
    Mail,
    /// A cache read or write.
    Cache,
}

impl Phase {
    /// The stable JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Route => "route",
            Phase::Middleware => "middleware",
            Phase::Controller => "controller",
            Phase::Query => "query",
            Phase::Render => "render",
            Phase::Response => "response",
            Phase::Job => "job",
            Phase::Mail => "mail",
            Phase::Cache => "cache",
        }
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One event in a trace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Unique within the trace. `0` means "assign the next id" on push.
    pub id: u32,
    /// The containing event, or `null` for a root.
    #[serde(default)]
    pub parent: Option<u32>,
    /// The phase name.
    pub phase: Phase,
    /// A short, stable label. Not a user message.
    pub name: String,
    /// Offset from the trace start, in milliseconds.
    pub start_ms: f64,
    /// Duration in milliseconds. `0` for an instant event.
    pub duration_ms: f64,
    /// Small, phase-specific values. Never bodies, secrets or SQL bind values.
    #[serde(default)]
    pub data: BTreeMap<String, Value>,
}

impl Event {
    /// Create an event. The id is assigned by [`Trace::push`].
    pub fn new(phase: Phase, name: impl Into<String>, start_ms: f64, duration_ms: f64) -> Self {
        Self {
            id: 0,
            parent: None,
            phase,
            name: name.into(),
            start_ms,
            duration_ms,
            data: BTreeMap::new(),
        }
    }

    /// Set an explicit id.
    pub fn with_id(mut self, id: u32) -> Self {
        self.id = id;
        self
    }

    /// Set the parent event.
    pub fn with_parent(mut self, parent: u32) -> Self {
        self.parent = Some(parent);
        self
    }

    /// Add one data value.
    pub fn with_data(mut self, key: impl Into<String>, value: Value) -> Self {
        self.data.insert(key.into(), value);
        self
    }
}

/// Why a trace is not valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TraceError {
    /// The document is not valid JSON, is missing a field, or has an unknown
    /// phase.
    Json(String),
    /// The document is a different schema version.
    UnsupportedSchema { found: u32, supported: u32 },
    /// A generation identity must be positive when present.
    ZeroGeneration,
    /// The same event id appears twice.
    DuplicateId(u32),
    /// A parent is missing or appears after its child.
    ParentNotEarlier { event: u32, parent: u32 },
    /// Events are not ordered by `start_ms`, then `id`.
    OutOfOrder {
        index: usize,
        previous: u32,
        current: u32,
    },
    /// A start or duration is negative.
    NegativeTime { event: u32 },
    /// A start or duration is NaN or infinite.
    NonFiniteTime { event: u32 },
    /// An event ends after `total_ms`.
    EventExceedsTotal { event: u32 },
    /// A nested event is not inside its parent's range.
    EventExceedsParent { event: u32, parent: u32 },
    /// `total_ms` is negative.
    TotalNegative,
    /// `total_ms` is NaN or infinite.
    NonFiniteTotal,
}

impl fmt::Display for TraceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TraceError::Json(message) => write!(formatter, "invalid trace JSON: {message}"),
            TraceError::UnsupportedSchema { found, supported } => write!(
                formatter,
                "unsupported trace schema {found}; this reader supports {supported}"
            ),
            TraceError::ZeroGeneration => write!(formatter, "generation must be greater than zero"),
            TraceError::DuplicateId(id) => {
                write!(formatter, "event id {id} appears more than once")
            }
            TraceError::ParentNotEarlier { event, parent } => write!(
                formatter,
                "event {event} names parent {parent}, which is not an earlier event"
            ),
            TraceError::OutOfOrder {
                index,
                previous,
                current,
            } => write!(
                formatter,
                "event {current} at index {index} starts before event {previous}"
            ),
            TraceError::NegativeTime { event } => {
                write!(formatter, "event {event} has a negative start or duration")
            }
            TraceError::NonFiniteTime { event } => write!(
                formatter,
                "event {event} has a non-finite start or duration"
            ),
            TraceError::EventExceedsTotal { event } => {
                write!(formatter, "event {event} ends after total_ms")
            }
            TraceError::EventExceedsParent { event, parent } => write!(
                formatter,
                "event {event} is not inside the range of parent {parent}"
            ),
            TraceError::TotalNegative => write!(formatter, "total_ms is negative"),
            TraceError::NonFiniteTotal => write!(formatter, "total_ms is not finite"),
        }
    }
}

impl std::error::Error for TraceError {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn example() -> Trace {
        let mut trace = Trace::new("01J8Z3K4Q7", "GET", "/posts/10", "2026-12-14T10:00:00.000Z")
            .with_route("/posts/:id")
            .with_generation(7);

        let route = trace.push(
            Event::new(Phase::Route, "match", 0.0, 0.3).with_data("route", json!("/posts/:id")),
        );
        let controller = trace.push(Event::new(
            Phase::Controller,
            "PostsController#show",
            0.6,
            10.1,
        ));
        trace.push(
            Event::new(Phase::Query, "select posts", 4.2, 1.8)
                .with_parent(controller)
                .with_data("rows", json!(1)),
        );
        trace.push(
            Event::new(Phase::Render, "views/posts/show.html.erb", 6.5, 3.4)
                .with_parent(controller),
        );
        trace.finish(200, 12.4);

        assert_eq!(route, 1);
        trace
    }

    #[test]
    fn a_new_trace_starts_empty() {
        let trace = Trace::new("r1", "GET", "/", "2026-12-14T10:00:00.000Z");
        assert_eq!(trace.schema, SCHEMA_VERSION);
        assert_eq!(trace.status, 0);
        assert_eq!(trace.total_ms, 0.0);
        assert!(trace.events.is_empty());
        trace.validate().unwrap();
    }

    #[test]
    fn push_assigns_ids_and_finish_sets_the_totals() {
        let mut trace = Trace::new("r1", "GET", "/", "2026-12-14T10:00:00.000Z");
        let first = trace.push(Event::new(Phase::Route, "match", 0.0, 0.1));
        let explicit = trace.push(Event::new(Phase::Render, "index", 0.1, 0.2).with_id(7));
        let next = trace.push(Event::new(Phase::Response, "send", 0.3, 0.1));

        assert_eq!(first, 1);
        assert_eq!(explicit, 7);
        assert_eq!(next, 8);
        assert_eq!(trace.count(Phase::Route), 1);

        trace.finish(204, 0.4);
        assert_eq!(trace.status, 204);
        assert_eq!(trace.total_ms, 0.4);
        trace.validate().unwrap();
    }

    #[test]
    fn query_and_render_counts_are_available() {
        let trace = example();
        assert_eq!(trace.count(Phase::Query), 1);
        assert_eq!(trace.count(Phase::Render), 1);
        assert_eq!(trace.count(Phase::Job), 0);
    }

    #[test]
    fn an_unknown_schema_is_rejected() {
        let trace = example();
        let mut value = serde_json::to_value(&trace).unwrap();
        value["schema"] = json!(3);
        let error = Trace::from_json(&value.to_string()).unwrap_err();
        assert_eq!(
            error,
            TraceError::UnsupportedSchema {
                found: 3,
                supported: SCHEMA_VERSION
            }
        );
    }

    #[test]
    fn generation_is_optional_and_must_be_positive() {
        let trace = example();
        assert_eq!(trace.generation, Some(7));
        assert_eq!(trace.validate(), Ok(()));
        let value = serde_json::to_value(&trace).unwrap();
        assert_eq!(value["generation"], json!(7));
        let mut zero = trace.clone();
        zero.generation = Some(0);
        assert_eq!(zero.validate(), Err(TraceError::ZeroGeneration));
        let mut older = trace.clone();
        older.generation = None;
        older.validate().unwrap();
        let value = serde_json::to_value(&older).unwrap();
        assert!(value.get("generation").is_none());
    }

    #[test]
    fn an_unknown_phase_is_rejected() {
        let trace = example();
        let mut value = serde_json::to_value(&trace).unwrap();
        value["events"][0]["phase"] = json!("warp");
        let error = Trace::from_json(&value.to_string()).unwrap_err();
        assert!(matches!(error, TraceError::Json(message) if message.contains("unknown variant")));
    }

    #[test]
    fn unknown_top_level_fields_are_allowed() {
        let trace = example();
        let mut value = serde_json::to_value(&trace).unwrap();
        value["future"] = json!({ "added": "later" });
        let parsed = Trace::from_json(&value.to_string()).unwrap();
        assert_eq!(parsed, trace);
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let mut trace = example();
        trace.events[1].id = trace.events[0].id;
        assert_eq!(trace.validate(), Err(TraceError::DuplicateId(1)));
    }

    #[test]
    fn a_parent_must_come_first() {
        let mut trace = example();
        trace.events[1].parent = Some(trace.events[2].id);
        assert_eq!(
            trace.validate(),
            Err(TraceError::ParentNotEarlier {
                event: 2,
                parent: 3
            })
        );
    }

    #[test]
    fn events_must_be_ordered() {
        let mut trace = example();
        trace.events[0].start_ms = 1.0;
        trace.events[1].start_ms = 0.0;
        assert_eq!(
            trace.validate(),
            Err(TraceError::OutOfOrder {
                index: 1,
                previous: 1,
                current: 2
            })
        );
    }

    #[test]
    fn a_negative_time_is_rejected() {
        let mut trace = example();
        trace.events[0].duration_ms = -0.1;
        assert_eq!(trace.validate(), Err(TraceError::NegativeTime { event: 1 }));
    }

    #[test]
    fn a_non_finite_time_is_rejected() {
        let mut trace = example();
        trace.events[0].duration_ms = f64::NAN;
        assert_eq!(
            trace.validate(),
            Err(TraceError::NonFiniteTime { event: 1 })
        );
    }

    #[test]
    fn an_event_must_fit_inside_the_total() {
        let mut trace = example();
        trace.events[3].parent = None;
        trace.events[3].start_ms = 13.0;
        trace.events[3].duration_ms = 1.0;
        assert_eq!(
            trace.validate(),
            Err(TraceError::EventExceedsTotal { event: 4 })
        );
    }

    #[test]
    fn a_child_must_stay_inside_its_parent() {
        let mut trace = example();
        trace.events[2].start_ms = 11.0;
        assert_eq!(
            trace.validate(),
            Err(TraceError::EventExceedsParent {
                event: 3,
                parent: 2
            })
        );
    }

    #[test]
    fn a_negative_or_non_finite_total_is_rejected() {
        let mut trace = example();
        trace.total_ms = -1.0;
        assert_eq!(trace.validate(), Err(TraceError::TotalNegative));

        trace.total_ms = f64::INFINITY;
        assert_eq!(trace.validate(), Err(TraceError::NonFiniteTotal));
    }

    #[test]
    fn the_example_from_the_contract_round_trips() {
        // TRACE.md's example nests the controller under the route event, but
        // the route ends at 0.3 ms and the controller starts at 0.6 ms. Rule 7
        // says a nested event stays inside its parent's range, so the example
        // as written is invalid. The parser accepts the shape; validation
        // names the conflict, and the corrected document round-trips.
        let text = r#"
        {
          "schema": 2,
          "request_id": "01J8Z3K4Q7",
          "generation": 7,
          "method": "GET",
          "path": "/posts/10",
          "route": "/posts/:id",
          "status": 200,
          "started_at": "2026-12-14T10:00:00.000Z",
          "total_ms": 12.4,
          "events": [
            {
              "id": 1,
              "parent": null,
              "phase": "route",
              "name": "match",
              "start_ms": 0.0,
              "duration_ms": 0.3,
              "data": { "route": "/posts/:id" }
            },
            {
              "id": 2,
              "parent": 1,
              "phase": "controller",
              "name": "PostsController#show",
              "start_ms": 0.6,
              "duration_ms": 10.1,
              "data": {}
            },
            {
              "id": 3,
              "parent": 2,
              "phase": "query",
              "name": "select posts",
              "start_ms": 4.2,
              "duration_ms": 1.8,
              "data": { "rows": 1 }
            },
            {
              "id": 4,
              "parent": 2,
              "phase": "render",
              "name": "views/posts/show.html.erb",
              "start_ms": 6.5,
              "duration_ms": 3.4,
              "data": {}
            }
          ]
        }
        "#;

        let mut trace = Trace::from_json(text).unwrap();
        assert_eq!(
            trace.validate(),
            Err(TraceError::EventExceedsParent {
                event: 2,
                parent: 1
            })
        );

        // The intended shape: the controller is a root event, and the query
        // and render events nest under it.
        trace.events[1].parent = None;
        trace.validate().unwrap();
        assert_eq!(trace.request_id, "01J8Z3K4Q7");
        assert_eq!(trace.route.as_deref(), Some("/posts/:id"));
        assert_eq!(trace.generation, Some(7));
        assert_eq!(trace.events[2].phase, Phase::Query);

        let compact = trace.to_json().unwrap();
        assert_eq!(Trace::from_json(&compact).unwrap(), trace);

        let pretty = trace.to_json_pretty().unwrap();
        assert_eq!(Trace::from_json(&pretty).unwrap(), trace);
    }

    #[test]
    fn every_phase_has_a_stable_name() {
        let phases = [
            (Phase::Route, "route"),
            (Phase::Middleware, "middleware"),
            (Phase::Controller, "controller"),
            (Phase::Query, "query"),
            (Phase::Render, "render"),
            (Phase::Response, "response"),
            (Phase::Job, "job"),
            (Phase::Mail, "mail"),
            (Phase::Cache, "cache"),
        ];
        for (phase, name) in phases {
            assert_eq!(phase.as_str(), name);
            assert_eq!(phase.to_string(), name);
            let encoded = serde_json::to_string(&phase).unwrap();
            assert_eq!(encoded, format!("\"{name}\""));
        }
    }
}
