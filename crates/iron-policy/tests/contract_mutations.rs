//! Contract-mutation tests for `iron-policy`.
//!
//! Each checker accepts the real implementation and must reject deliberate
//! bugs. A mutant that still passes marks a weak contract or a weak checker.

use iron_policy::{authorize, spec, Action, Denied, Policy};

type NameFn = fn(Action) -> &'static str;
type ParseFn = fn(&str) -> Result<Action, String>;
type DecisionFn = fn(bool, Action) -> Result<(), Action>;
type DenialFn = fn(Denied) -> iron::Error;

fn actions() -> Vec<Action> {
    spec::RESTFUL
        .into_iter()
        .map(|(_, action)| action)
        .chain([Action::Custom("publish")])
        .collect()
}

fn real_name(action: Action) -> &'static str {
    action.as_str()
}

fn real_parse(text: &str) -> Result<Action, String> {
    text.parse::<Action>()
        .map_err(|error| error.action().to_string())
}

fn action_check(name: NameFn, parse: ParseFn) -> bool {
    for (expected_name, action) in spec::RESTFUL {
        if name(action) != expected_name {
            return false;
        }
        if parse(expected_name) != Ok(action) {
            return false;
        }
        if parse(&format!("  {expected_name}  ")) != Ok(action) {
            return false;
        }
    }
    if name(Action::Custom("publish")) != "publish" {
        return false;
    }
    for input in ["publish", "  publish  ", "Publish", ""] {
        let expected = input.trim().to_string();
        if parse(input) != Err(expected) {
            return false;
        }
    }
    true
}

fn mutant_name_aliases_index(action: Action) -> &'static str {
    if action == Action::Index {
        "list"
    } else {
        real_name(action)
    }
}

fn mutant_parse_no_trim(text: &str) -> Result<Action, String> {
    if text != text.trim() {
        return Err(text.to_string());
    }
    real_parse(text)
}

fn mutant_parse_case_insensitive(text: &str) -> Result<Action, String> {
    real_parse(text).or_else(|_| {
        text.trim()
            .to_ascii_lowercase()
            .parse::<Action>()
            .map_err(|error| error.action().to_string())
    })
}

fn mutant_parse_error_keeps_whitespace(text: &str) -> Result<Action, String> {
    match real_parse(text) {
        Ok(action) => Ok(action),
        Err(_) => Err(text.to_string()),
    }
}

fn mutant_parse_accepts_any_unknown(text: &str) -> Result<Action, String> {
    match real_parse(text) {
        Ok(action) => Ok(action),
        Err(_) => Ok(Action::Destroy),
    }
}

#[test]
fn action_checker_accepts_real_and_rejects_mutants() {
    assert!(action_check(real_name, real_parse));
    let named: [(NameFn, ParseFn); 1] = [(mutant_name_aliases_index, real_parse)];
    for (index, (name, parse)) in named.into_iter().enumerate() {
        assert!(
            !action_check(name, parse),
            "name mutant {index} passed the contract checker"
        );
    }
    let parse_mutants: [(NameFn, ParseFn); 4] = [
        (real_name, mutant_parse_no_trim),
        (real_name, mutant_parse_case_insensitive),
        (real_name, mutant_parse_error_keeps_whitespace),
        (real_name, mutant_parse_accepts_any_unknown),
    ];
    for (index, (name, parse)) in parse_mutants.into_iter().enumerate() {
        assert!(
            !action_check(name, parse),
            "parse mutant {index} passed the contract checker"
        );
    }
}

struct FixedPolicy {
    allow: bool,
}

impl Policy for FixedPolicy {
    type Resource = ();
    fn authorize(&self, _: Action, _: &()) -> bool {
        self.allow
    }
}

fn real_decision(allow: bool, action: Action) -> Result<(), Action> {
    authorize(&FixedPolicy { allow }, action, &()).map_err(|denied| denied.action())
}

fn decision_check(decide: DecisionFn) -> bool {
    for action in actions() {
        if decide(true, action) != spec::authorize_result(true, action) {
            return false;
        }
        if decide(false, action) != spec::authorize_result(false, action) {
            return false;
        }
    }
    true
}

fn mutant_always_allows(_allow: bool, _action: Action) -> Result<(), Action> {
    Ok(())
}

fn mutant_denies_with_index(_allow: bool, action: Action) -> Result<(), Action> {
    if action == Action::Index {
        Ok(())
    } else {
        Err(Action::Index)
    }
}

fn mutant_allows_custom_when_denied(allow: bool, action: Action) -> Result<(), Action> {
    if !allow && matches!(action, Action::Custom(_)) {
        Ok(())
    } else {
        real_decision(allow, action)
    }
}

#[test]
fn decision_checker_accepts_real_and_rejects_mutants() {
    let real: DecisionFn = real_decision;
    assert!(decision_check(real));
    let mutants: [DecisionFn; 3] = [
        mutant_always_allows,
        mutant_denies_with_index,
        mutant_allows_custom_when_denied,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !decision_check(*mutant),
            "decision mutant {index} passed the contract checker"
        );
    }
}

fn real_denial(denied: Denied) -> iron::Error {
    denied.into()
}

fn denial_check(to_error: DenialFn) -> bool {
    for action in actions() {
        let denied = Denied::new(action);
        if denied.action() != action {
            return false;
        }
        if denied.to_string() != spec::denied_message(action) {
            return false;
        }
        let error = to_error(denied);
        if error.status().code() != spec::DENIED_STATUS {
            return false;
        }
        if error.kind() != spec::DENIED_KIND {
            return false;
        }
        if error.message() != spec::denied_message(action) {
            return false;
        }
    }
    true
}

fn mutant_fixed_message(_denied: Denied) -> iron::Error {
    iron::Error::forbidden("denied")
}

fn mutant_wrong_status(denied: Denied) -> iron::Error {
    iron::Error::not_found(spec::denial_message(&denied))
}

fn mutant_wrong_action(denied: Denied) -> iron::Error {
    if denied.action() != Action::Index {
        Denied::new(Action::Index).into()
    } else {
        denied.into()
    }
}

fn mutant_internal_kind(denied: Denied) -> iron::Error {
    iron::Error::internal(spec::denial_message(&denied))
}

#[test]
fn denial_checker_accepts_real_and_rejects_mutants() {
    let real: DenialFn = real_denial;
    assert!(denial_check(real));
    let mutants: [DenialFn; 4] = [
        mutant_fixed_message,
        mutant_wrong_status,
        mutant_wrong_action,
        mutant_internal_kind,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !denial_check(*mutant),
            "denial mutant {index} passed the contract checker"
        );
    }
}
