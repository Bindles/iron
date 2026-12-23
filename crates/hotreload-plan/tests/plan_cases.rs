//! The shared fixture keeps the Rust plan and the JavaScript client in step.

use hotreload_plan::{client_step, ClientAction, ClientState, ClientStatus, Mode};
use serde_json::Value;

#[test]
fn client_plan_matches_the_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../hotreload-axum/tests/live_plan_cases.json"
    ))
    .expect("fixture is valid JSON");
    let actions: Vec<&str> = fixture["actions"]
        .as_array()
        .expect("actions array")
        .iter()
        .map(|action| action.as_str().expect("action name"))
        .collect();
    let cases = fixture["cases"].as_array().expect("cases array");
    assert!(!cases.is_empty());

    for case in cases {
        let name = case["name"].as_str().expect("case name");
        let seen = case["seen"].as_u64();
        let status = match &case["status"] {
            Value::Null => None,
            value => Some(ClientStatus {
                generation: value["generation"].as_u64().expect("generation"),
                building: value["building"].as_bool().expect("building"),
                has_error: value["error"]
                    .as_str()
                    .is_some_and(|message| !message.is_empty()),
                has_runtime_error: value["runtime_error"]
                    .as_str()
                    .is_some_and(|message| !message.is_empty()),
                last_build_ms: value["last_build_ms"].as_u64(),
                mode: match value["mode"].as_str().expect("mode") {
                    "styles" => Mode::Styles,
                    "reload" => Mode::Reload,
                    other => panic!("{name}: unknown mode {other}"),
                },
            }),
        };
        let styles_swappable = case["styles_swappable"]
            .as_bool()
            .expect("styles_swappable");
        let step = client_step(ClientState { seen }, status.as_ref(), styles_swappable);
        let expect = &case["expect"];

        assert_eq!(step.seen, expect["seen"].as_u64(), "{name}: seen");
        let action = expect["action"].as_str().expect("expected action");
        assert!(actions.contains(&action), "{name}: unknown action");
        assert_eq!(step.action.code(), action, "{name}: action");
        match step.action {
            ClientAction::SwapStyles { generation } | ClientAction::SwapDocument { generation } => {
                assert_eq!(
                    Some(generation),
                    expect["generation"].as_u64(),
                    "{name}: generation"
                );
            }
            ClientAction::ShowBuilding { last_build_ms } => {
                assert_eq!(
                    last_build_ms,
                    expect["last_build_ms"].as_u64(),
                    "{name}: last_build_ms"
                );
            }
            _ => {}
        }
    }
}
