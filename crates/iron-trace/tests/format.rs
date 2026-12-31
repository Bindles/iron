//! Public acceptance tests for the schema-2 trace document.

use iron_trace::{Event, Phase, Trace, TraceError, SCHEMA_VERSION};
use serde_json::json;

const EXAMPLE: &str = r#"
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
      "parent": null,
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

#[test]
fn the_contract_example_parses_and_validates() {
    let trace = Trace::from_json(EXAMPLE).unwrap();

    // The controller is a root, and the query and render events nest under it.
    trace.validate().unwrap();
    assert_eq!(trace.events[1].parent, None);

    assert_eq!(trace.schema, SCHEMA_VERSION);
    assert_eq!(trace.request_id, "01J8Z3K4Q7");
    assert_eq!(trace.method, "GET");
    assert_eq!(trace.path, "/posts/10");
    assert_eq!(trace.route.as_deref(), Some("/posts/:id"));
    assert_eq!(trace.generation, Some(7));
    assert_eq!(trace.status, 200);
    assert_eq!(trace.events.len(), 4);
    assert_eq!(trace.count(Phase::Query), 1);
    assert_eq!(trace.count(Phase::Render), 1);

    let compact = trace.to_json().unwrap();
    assert_eq!(Trace::from_json(&compact).unwrap(), trace);

    let pretty = trace.to_json_pretty().unwrap();
    assert_eq!(Trace::from_json(&pretty).unwrap(), trace);
}

#[test]
fn a_built_trace_round_trips() {
    let mut trace =
        Trace::new("01J8Z3K4Q8", "POST", "/posts", "2026-12-14T10:00:01.000Z").with_route("/posts");

    let controller = trace.push(Event::new(
        Phase::Controller,
        "PostsController#create",
        0.1,
        4.0,
    ));
    trace.push(
        Event::new(Phase::Query, "insert posts", 0.2, 1.0)
            .with_parent(controller)
            .with_data("rows", json!(1)),
    );
    trace.push(Event::new(Phase::Response, "send", 4.1, 0.1).with_data("bytes", json!(302)));
    trace.finish(302, 4.2);

    trace.validate().unwrap();
    let text = trace.to_json().unwrap();
    assert_eq!(Trace::from_json(&text).unwrap(), trace);
}

#[test]
fn a_child_that_outlives_its_parent_is_rejected() {
    let mut trace = Trace::from_json(EXAMPLE).unwrap();
    trace.events[1].parent = Some(trace.events[0].id);

    assert_eq!(
        trace.validate(),
        Err(TraceError::EventExceedsParent {
            event: 2,
            parent: 1
        })
    );
}

#[test]
fn an_unknown_schema_is_rejected() {
    let mut value: serde_json::Value = serde_json::from_str(EXAMPLE).unwrap();
    value["schema"] = json!(3);

    assert_eq!(
        Trace::from_json(&value.to_string()).unwrap_err(),
        TraceError::UnsupportedSchema {
            found: 3,
            supported: SCHEMA_VERSION
        }
    );
}

#[test]
fn an_unknown_phase_is_rejected() {
    let mut value: serde_json::Value = serde_json::from_str(EXAMPLE).unwrap();
    value["events"][0]["phase"] = json!("warp");

    let error = Trace::from_json(&value.to_string()).unwrap_err();
    assert!(matches!(error, TraceError::Json(message) if message.contains("unknown variant")));
}

#[test]
fn unknown_top_level_fields_are_allowed() {
    let mut value: serde_json::Value = serde_json::from_str(EXAMPLE).unwrap();
    value["future"] = json!({ "added": "later" });

    let trace = Trace::from_json(&value.to_string()).unwrap();
    assert_eq!(trace.request_id, "01J8Z3K4Q7");
}

#[test]
fn duplicate_ids_and_bad_parents_fail_validation() {
    let mut duplicate = Trace::from_json(EXAMPLE).unwrap();
    duplicate.events[1].id = duplicate.events[0].id;
    assert_eq!(duplicate.validate(), Err(TraceError::DuplicateId(1)));

    let mut parent = Trace::from_json(EXAMPLE).unwrap();
    parent.events[1].parent = Some(parent.events[2].id);
    assert_eq!(
        parent.validate(),
        Err(TraceError::ParentNotEarlier {
            event: 2,
            parent: 3
        })
    );

    let mut order = Trace::from_json(EXAMPLE).unwrap();
    order.events[0].start_ms = 1.0;
    order.events[1].start_ms = 0.0;
    assert_eq!(
        order.validate(),
        Err(TraceError::OutOfOrder {
            index: 1,
            previous: 1,
            current: 2
        })
    );
}

#[test]
fn an_empty_trace_is_valid() {
    let trace = Trace::new("r1", "GET", "/", "2026-12-14T10:00:00.000Z");
    trace.validate().unwrap();
    assert_eq!(trace.count(Phase::Route), 0);
}
