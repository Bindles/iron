//! Contract-mutation tests for the pure hot-reload decision tables.
//!
//! Each checker accepts the real function and must reject every deliberate
//! mutant: a wrong action, a skipped guard, a swapped priority or an
//! off-by-one. A mutant that still passes the shared fixture is a contract
//! gap, so the test fails with the mutant's name.

use hotreload_axum::decisions::{
    baseline_generation_reason, bound_report_generation, change_plan, document_patch_decision,
    response_reason, route_matches, ChangePlan, ChangePlanOptions, DocumentPatchFacts,
    ReloadReason,
};
use serde_json::Value;

type ChangeMutant = Box<dyn Fn(&str, ChangePlanOptions) -> ChangePlan>;
type RouteMutant = Box<dyn Fn(&str, &str) -> bool>;
type BaselineMutant = Box<dyn Fn(Option<u64>, Option<u64>) -> Option<ReloadReason>>;
type ResponseCheck = dyn Fn(bool, Option<&str>, Option<&str>, &str) -> Option<ReloadReason>;
type ResponseMutant = Box<ResponseCheck>;
type DocumentMutant = Box<dyn Fn(DocumentPatchFacts) -> Option<ReloadReason>>;
type BoundMutant = Box<dyn Fn(u64, u64) -> u64>;

fn fixture() -> Value {
    serde_json::from_str(include_str!("decisions_cases.json")).expect("valid decisions fixture")
}

fn known_reason(code: &str) -> ReloadReason {
    ReloadReason::from_code(code).unwrap_or_else(|| panic!("unknown reason code {code:?}"))
}

fn reason_or_null(value: &Value) -> Option<ReloadReason> {
    match value {
        Value::Null => None,
        Value::String(code) => Some(known_reason(code)),
        other => panic!("expected a reason or null, got {other}"),
    }
}

#[derive(Clone)]
struct ChangeCase {
    change: String,
    options: ChangePlanOptions,
    expected: ChangePlan,
}

fn change_cases() -> Vec<ChangeCase> {
    fixture()["change_plan"]
        .as_array()
        .expect("change_plan array")
        .iter()
        .map(|case| {
            let raw = &case["options"];
            let expected_value = &case["expect"];
            let expected =
                if let Some(action) = expected_value.get("action").and_then(Value::as_str) {
                    match action {
                        "styles" => ChangePlan::Styles,
                        "markup-style" => ChangePlan::MarkupStyle,
                        "markup" => ChangePlan::Markup,
                        "skip" => ChangePlan::Skip,
                        other => panic!("unknown action code {other:?}"),
                    }
                } else {
                    ChangePlan::Reload(known_reason(
                        expected_value["reload"].as_str().expect("reload string"),
                    ))
                };
            ChangeCase {
                change: case["change"].as_str().expect("change string").to_string(),
                options: ChangePlanOptions {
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
                },
                expected,
            }
        })
        .collect()
}

fn check_change_plan(
    f: &dyn Fn(&str, ChangePlanOptions) -> ChangePlan,
    cases: &[ChangeCase],
) -> bool {
    cases
        .iter()
        .all(|case| f(&case.change, case.options) == case.expected)
}

#[test]
fn change_plan_checker_rejects_mutants() {
    let cases = change_cases();
    assert!(check_change_plan(&change_plan, &cases));
    let mutants: Vec<(&str, ChangeMutant)> = vec![
        (
            "style guard ignored",
            Box::new(|change, options| {
                if change == "style" {
                    ChangePlan::Styles
                } else {
                    change_plan(change, options)
                }
            }),
        ),
        (
            "route skip ignored on markup",
            Box::new(|change, options| {
                if change == "markup" && options.route_skipped {
                    ChangePlan::Markup
                } else {
                    change_plan(change, options)
                }
            }),
        ),
        (
            "build honours route skip",
            Box::new(|change, options| {
                if change == "build" && options.route_skipped {
                    ChangePlan::Skip
                } else {
                    change_plan(change, options)
                }
            }),
        ),
        (
            "unknown change becomes markup",
            Box::new(|change, options| match change {
                "style" | "markup-style" | "markup" | "build" | "asset" => {
                    change_plan(change, options)
                }
                _ => ChangePlan::Markup,
            }),
        ),
        (
            "baseline reason ignored",
            Box::new(|change, options| {
                change_plan(
                    change,
                    ChangePlanOptions {
                        baseline_reason: None,
                        ..options
                    },
                )
            }),
        ),
        (
            "no-baseline checked before no-dom",
            Box::new(|change, options| {
                let patched = matches!(change, "markup" | "build" | "markup-style");
                let early = match change {
                    "markup-style" => options.route_skipped || !options.style_swappable,
                    "markup" => options.route_skipped,
                    _ => false,
                };
                if patched && !early && !options.has_baseline {
                    ChangePlan::Reload(ReloadReason::NoBaseline)
                } else {
                    change_plan(change, options)
                }
            }),
        ),
        (
            "route skip before style guard",
            Box::new(|change, options| {
                if change == "markup-style" && options.route_skipped {
                    ChangePlan::Styles
                } else {
                    change_plan(change, options)
                }
            }),
        ),
    ];
    for (name, mutant) in mutants {
        assert!(
            !check_change_plan(mutant.as_ref(), &cases),
            "change_plan mutant `{name}` was not caught"
        );
    }
}

#[derive(Clone)]
struct RouteCase {
    pathname: String,
    pattern: String,
    expected: bool,
}

fn route_cases() -> Vec<RouteCase> {
    fixture()["route_matches"]
        .as_array()
        .expect("route_matches array")
        .iter()
        .map(|case| RouteCase {
            pathname: case["pathname"].as_str().expect("pathname").to_string(),
            pattern: case["pattern"].as_str().expect("pattern").to_string(),
            expected: case["expect"].as_bool().expect("boolean"),
        })
        .collect()
}

fn check_route_matches(f: &dyn Fn(&str, &str) -> bool, cases: &[RouteCase]) -> bool {
    cases
        .iter()
        .all(|case| f(&case.pathname, &case.pattern) == case.expected)
}

#[test]
fn route_matches_checker_rejects_mutants() {
    let cases = route_cases();
    assert!(check_route_matches(&route_matches, &cases));
    let mutants: Vec<(&str, RouteMutant)> = vec![
        (
            "trailing slash kept",
            Box::new(|pathname, pattern| {
                if (pathname.len() > 1 && pathname.ends_with('/'))
                    || (pattern.len() > 1 && pattern.ends_with('/'))
                {
                    false
                } else {
                    route_matches(pathname, pattern)
                }
            }),
        ),
        (
            "wildcard needs a segment",
            Box::new(|pathname, pattern| {
                let path_parts = pathname.split('/').filter(|part| !part.is_empty()).count();
                let pattern_parts = pattern.split('/').filter(|part| !part.is_empty()).count();
                if pattern.contains("/*") && path_parts < pattern_parts {
                    false
                } else {
                    route_matches(pathname, pattern)
                }
            }),
        ),
        (
            "missing param segment accepted",
            Box::new(|pathname, pattern| {
                if pattern == "/posts/:id" && pathname == "/posts" {
                    true
                } else {
                    route_matches(pathname, pattern)
                }
            }),
        ),
        (
            "relative pattern accepted",
            Box::new(|pathname, pattern| {
                if !pattern.starts_with('/') {
                    true
                } else {
                    route_matches(pathname, pattern)
                }
            }),
        ),
        (
            "prefix accepted",
            Box::new(|pathname, pattern| {
                if pattern == "/posts/:id" && pathname == "/posts/42/edit" {
                    true
                } else {
                    route_matches(pathname, pattern)
                }
            }),
        ),
        (
            "param matched literally",
            Box::new(|pathname, pattern| {
                if pattern == "/posts/:id" && pathname == "/posts/42" {
                    false
                } else {
                    route_matches(pathname, pattern)
                }
            }),
        ),
    ];
    for (name, mutant) in mutants {
        assert!(
            !check_route_matches(mutant.as_ref(), &cases),
            "route_matches mutant `{name}` was not caught"
        );
    }
}

type BaselineCase = (Option<u64>, Option<u64>, Option<ReloadReason>);

fn baseline_cases() -> Vec<BaselineCase> {
    fixture()["baseline_generation_reason"]
        .as_array()
        .expect("baseline_generation_reason array")
        .iter()
        .map(|case| {
            (
                case["baseline"].as_u64(),
                case["current"].as_u64(),
                reason_or_null(&case["expect"]),
            )
        })
        .collect()
}

fn check_baseline(
    f: &dyn Fn(Option<u64>, Option<u64>) -> Option<ReloadReason>,
    cases: &[BaselineCase],
) -> bool {
    cases
        .iter()
        .all(|(baseline, current, expected)| f(*baseline, *current) == *expected)
}

#[test]
fn baseline_generation_checker_rejects_mutants() {
    let cases = baseline_cases();
    assert!(check_baseline(&baseline_generation_reason, &cases));
    let mutants: Vec<(&str, BaselineMutant)> = vec![
        (
            "missing stamp accepted",
            Box::new(|baseline, current| {
                if baseline.is_none() || current.is_none() {
                    None
                } else {
                    baseline_generation_reason(baseline, current)
                }
            }),
        ),
        (
            "only ahead is a race",
            Box::new(|baseline, current| match (baseline, current) {
                (Some(baseline), Some(current)) if baseline > current => {
                    Some(ReloadReason::BaselineRace)
                }
                (Some(_), Some(_)) => None,
                _ => Some(ReloadReason::NoBaselineStamp),
            }),
        ),
        (
            "off by one",
            Box::new(|baseline, current| match (baseline, current) {
                (Some(baseline), Some(current)) if baseline + 1 == current => None,
                _ => baseline_generation_reason(baseline, current),
            }),
        ),
    ];
    for (name, mutant) in mutants {
        assert!(
            !check_baseline(mutant.as_ref(), &cases),
            "baseline_generation_reason mutant `{name}` was not caught"
        );
    }
}

type ResponseCase = (
    bool,
    Option<String>,
    Option<String>,
    String,
    Option<ReloadReason>,
);

fn response_cases() -> Vec<ResponseCase> {
    fixture()["response_reason"]
        .as_array()
        .expect("response_reason array")
        .iter()
        .map(|case| {
            (
                case["ok"].as_bool().expect("ok boolean"),
                case["contentType"].as_str().map(str::to_string),
                case["url"].as_str().map(str::to_string),
                case["pageUrl"].as_str().expect("pageUrl").to_string(),
                reason_or_null(&case["expect"]),
            )
        })
        .collect()
}

fn check_response(f: &ResponseCheck, cases: &[ResponseCase]) -> bool {
    cases.iter().all(|(ok, content_type, url, page, expected)| {
        f(*ok, content_type.as_deref(), url.as_deref(), page) == *expected
    })
}

#[test]
fn response_reason_checker_rejects_mutants() {
    let cases = response_cases();
    assert!(check_response(&response_reason, &cases));
    let mutants: Vec<(&str, ResponseMutant)> = vec![
        (
            "fetch failure accepted",
            Box::new(|ok, content_type, url, page| {
                if !ok {
                    None
                } else {
                    response_reason(ok, content_type, url, page)
                }
            }),
        ),
        (
            "non-html accepted",
            Box::new(|ok, content_type, url, page| {
                let html = content_type
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains("text/html");
                if ok && !html {
                    None
                } else {
                    response_reason(ok, content_type, url, page)
                }
            }),
        ),
        (
            "path ignored",
            Box::new(|ok, content_type, url, page| {
                response_reason(ok, content_type, url, url.unwrap_or(page))
            }),
        ),
        (
            "query ignored",
            Box::new(|ok, content_type, url, page| {
                let strip = |value: &str| value.split('?').next().unwrap_or(value).to_string();
                let url = url.map(strip);
                let page = strip(page);
                response_reason(ok, content_type, url.as_deref(), &page)
            }),
        ),
    ];
    for (name, mutant) in mutants {
        assert!(
            !check_response(mutant.as_ref(), &cases),
            "response_reason mutant `{name}` was not caught"
        );
    }
}

#[derive(Clone)]
struct DocumentCase {
    facts: DocumentPatchFacts,
    expected: Option<ReloadReason>,
}

fn document_cases() -> Vec<DocumentCase> {
    fixture()["document_patch"]
        .as_array()
        .expect("document_patch array")
        .iter()
        .map(|case| {
            let raw = &case["facts"];
            DocumentCase {
                facts: DocumentPatchFacts {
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
                },
                expected: reason_or_null(&case["expect"]),
            }
        })
        .collect()
}

fn check_document(
    f: &dyn Fn(DocumentPatchFacts) -> Option<ReloadReason>,
    cases: &[DocumentCase],
) -> bool {
    cases.iter().all(|case| f(case.facts) == case.expected)
}

#[test]
fn document_patch_checker_rejects_mutants() {
    let cases = document_cases();
    assert!(check_document(&document_patch_decision, &cases));
    let mutants: Vec<(&str, DocumentMutant)> = vec![
        (
            "style guard ignored",
            Box::new(|facts| {
                document_patch_decision(DocumentPatchFacts {
                    style_guard: false,
                    ..facts
                })
            }),
        ),
        (
            "head reason before inline style",
            Box::new(|facts| {
                if let Some(reason) = facts.head_plan_reason {
                    Some(reason)
                } else {
                    document_patch_decision(facts)
                }
            }),
        ),
        (
            "missing document checked after root",
            Box::new(|facts| {
                if !facts.has_document && facts.same_root_node {
                    Some(ReloadReason::MissingDocument)
                } else if !facts.same_root_node {
                    Some(ReloadReason::DocumentChanged)
                } else {
                    document_patch_decision(facts)
                }
            }),
        ),
        (
            "baseline race reversed",
            Box::new(|facts| {
                let early = !facts.has_document
                    || !facts.same_root_node
                    || (facts.styles_changed && facts.style_guard)
                    || facts.head_plan_reason.is_some();
                if !early {
                    if let (Some(after), Some(seen)) = (facts.after_generation, facts.seen) {
                        if after > seen {
                            return Some(ReloadReason::BaselineRace);
                        }
                        if after < seen {
                            return None;
                        }
                    }
                }
                document_patch_decision(facts)
            }),
        ),
        (
            "baseline race off by one",
            Box::new(|facts| {
                document_patch_decision(DocumentPatchFacts {
                    after_generation: facts.after_generation.map(|after| after + 1),
                    ..facts
                })
            }),
        ),
        (
            "style guard without a style change",
            Box::new(|facts| {
                if facts.style_guard
                    && facts.has_document
                    && facts.same_root_node
                    && facts.head_plan_reason.is_none()
                    && !facts.styles_changed
                {
                    Some(ReloadReason::InlineStyleCsp)
                } else {
                    document_patch_decision(facts)
                }
            }),
        ),
    ];
    for (name, mutant) in mutants {
        assert!(
            !check_document(mutant.as_ref(), &cases),
            "document_patch_decision mutant `{name}` was not caught"
        );
    }
}

#[test]
fn report_generation_bound_checker_rejects_mutants() {
    let cases: [(u64, u64, u64); 5] = [
        (0, 0, 0),
        (4, 4, 4),
        (2, 4, 2),
        (99, 4, 4),
        (u64::MAX, 7, 7),
    ];
    let check = |f: &dyn Fn(u64, u64) -> u64| {
        cases
            .iter()
            .all(|(reported, current, expected)| f(*reported, *current) == *expected)
    };
    assert!(check(&bound_report_generation));
    let mutants: Vec<(&str, BoundMutant)> = vec![
        ("returns reported", Box::new(|reported, _| reported)),
        (
            "off by one",
            Box::new(|reported, current| {
                bound_report_generation(reported, current).saturating_add(1)
            }),
        ),
        ("returns current", Box::new(|_, current| current)),
    ];
    for (name, mutant) in mutants {
        assert!(
            !check(mutant.as_ref()),
            "bound_report_generation mutant `{name}` was not caught"
        );
    }
}
