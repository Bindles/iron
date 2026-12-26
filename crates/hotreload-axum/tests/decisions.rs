//! Shared-fixture tests for the pure hot-reload decisions.
//!
//! `decisions_cases.json` is also loaded by `decisions.test.mjs`, which runs
//! the shipped client functions from `live.js`; both sides must agree on
//! every case.

use hotreload_axum::decisions::{
    baseline_generation_reason, bound_report_generation, change_plan, document_patch_decision,
    is_reload_reason, response_reason, route_matches, ChangePlan, ChangePlanOptions,
    DocumentPatchFacts, ReloadReason, RELOAD_REASONS,
};
use serde_json::Value;

const CASES: &str = include_str!("decisions_cases.json");

fn fixture() -> Value {
    serde_json::from_str(CASES).expect("valid decisions fixture")
}

fn known_reason(code: &str) -> ReloadReason {
    ReloadReason::from_code(code).unwrap_or_else(|| panic!("unknown reason code {code:?}"))
}

fn expected_reason(value: &Value) -> Option<ReloadReason> {
    match value {
        Value::Null => None,
        Value::String(code) => Some(known_reason(code)),
        other => panic!("expected a reason or null, got {other}"),
    }
}

fn expected_plan(value: &Value) -> ChangePlan {
    if let Some(action) = value.get("action").and_then(Value::as_str) {
        return match action {
            "styles" => ChangePlan::Styles,
            "markup-style" => ChangePlan::MarkupStyle,
            "markup" => ChangePlan::Markup,
            "skip" => ChangePlan::Skip,
            other => panic!("unknown action code {other:?}"),
        };
    }
    let code = value
        .get("reload")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("plan needs action or reload: {value}"));
    ChangePlan::Reload(known_reason(code))
}

#[test]
fn reload_reason_list_matches_the_fixture() {
    let fixture = fixture();
    let listed: Vec<&str> = fixture["reload_reasons"]
        .as_array()
        .expect("reload_reasons array")
        .iter()
        .map(|value| value.as_str().expect("reason string"))
        .collect();
    assert_eq!(listed, RELOAD_REASONS);
    for code in &listed {
        assert!(is_reload_reason(code), "{code}");
        assert_eq!(known_reason(code).as_str(), *code);
    }
}

#[test]
fn change_plan_cases_match_the_fixture() {
    let fixture = fixture();
    for case in fixture["change_plan"]
        .as_array()
        .expect("change_plan array")
    {
        let change = case["change"].as_str().expect("change string");
        let raw = &case["options"];
        let options = ChangePlanOptions {
            style_swappable: raw
                .get("styleSwappable")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            route_skipped: raw
                .get("routeSkipped")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            has_dom: raw.get("hasDom").and_then(Value::as_bool).unwrap_or(true),
            has_baseline: raw
                .get("hasBaseline")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            baseline_reason: raw
                .get("baselineReason")
                .and_then(Value::as_str)
                .map(known_reason),
        };
        let expected = expected_plan(&case["expect"]);
        let plan = change_plan(change, options);
        assert_eq!(plan, expected, "change {change:?} options {raw}");
        match plan {
            ChangePlan::Reload(reason) => {
                assert!(is_reload_reason(reason.as_str()));
                assert_eq!(plan.action_code(), None);
                assert_eq!(plan.reload_reason(), Some(reason));
            }
            action => {
                assert!(action.action_code().is_some());
                assert_eq!(action.reload_reason(), None);
            }
        }
    }
}

#[test]
fn route_matches_cases_match_the_fixture() {
    let fixture = fixture();
    for case in fixture["route_matches"]
        .as_array()
        .expect("route_matches array")
    {
        let pathname = case["pathname"].as_str().expect("pathname string");
        let pattern = case["pattern"].as_str().expect("pattern string");
        let expected = case["expect"].as_bool().expect("boolean expectation");
        assert_eq!(
            route_matches(pathname, pattern),
            expected,
            "route {pathname:?} against {pattern:?}"
        );
    }
}

#[test]
fn baseline_generation_reason_cases_match_the_fixture() {
    let fixture = fixture();
    for case in fixture["baseline_generation_reason"]
        .as_array()
        .expect("baseline_generation_reason array")
    {
        let baseline = case["baseline"].as_u64();
        let current = case["current"].as_u64();
        let expected = expected_reason(&case["expect"]);
        assert_eq!(
            baseline_generation_reason(baseline, current),
            expected,
            "baseline {baseline:?} current {current:?}"
        );
    }
}

#[test]
fn response_reason_cases_match_the_fixture() {
    let fixture = fixture();
    for case in fixture["response_reason"]
        .as_array()
        .expect("response_reason array")
    {
        let ok = case["ok"].as_bool().expect("ok boolean");
        let content_type = case["contentType"].as_str();
        let final_url = case["url"].as_str();
        let page_url = case["pageUrl"].as_str().expect("pageUrl string");
        let expected = expected_reason(&case["expect"]);
        assert_eq!(
            response_reason(ok, content_type, final_url, page_url),
            expected,
            "ok {ok} contentType {content_type:?} url {final_url:?} page {page_url:?}"
        );
    }
}

#[test]
fn document_patch_cases_match_the_fixture() {
    let fixture = fixture();
    for case in fixture["document_patch"]
        .as_array()
        .expect("document_patch array")
    {
        let raw = &case["facts"];
        let facts = DocumentPatchFacts {
            has_document: raw
                .get("hasDocument")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            same_root_node: raw
                .get("sameRootNode")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            styles_changed: raw
                .get("stylesChanged")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            style_guard: raw
                .get("styleGuard")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            head_plan_reason: raw
                .get("headPlanReason")
                .and_then(Value::as_str)
                .map(known_reason),
            after_generation: raw.get("afterGeneration").and_then(Value::as_u64),
            seen: raw.get("seen").and_then(Value::as_u64),
        };
        let expected = expected_reason(&case["expect"]);
        assert_eq!(document_patch_decision(facts), expected, "facts {facts:?}");
    }
}

#[test]
fn report_generation_bound_cases() {
    assert_eq!(bound_report_generation(0, 0), 0);
    assert_eq!(bound_report_generation(4, 4), 4);
    assert_eq!(bound_report_generation(2, 4), 2);
    assert_eq!(bound_report_generation(99, 4), 4);
    assert_eq!(bound_report_generation(u64::MAX, 7), 7);
}
