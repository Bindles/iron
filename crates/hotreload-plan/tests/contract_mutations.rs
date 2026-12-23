//! Contract-mutation tests for the pure hot-reload plan.
//!
//! Each checker accepts the real function and must reject every deliberate
//! mutant: wrong action, skipped update, swapped priority and broken
//! truncation. The mutants are local closures over the real functions.

use hotreload_plan::{
    client_step, step, truncate_error, truncate_error_to, ClientAction, ClientState, ClientStatus,
    Mode, Status, StepOutcome, Transition, MAX_ERROR_BYTES, TRUNCATED_SUFFIX,
};

fn status(
    generation: u64,
    building: bool,
    error: Option<&str>,
    runtime_error: Option<&str>,
    last_build_ms: Option<u64>,
    mode: Mode,
) -> Status {
    Status {
        generation,
        building,
        error: error.map(str::to_string),
        runtime_error: runtime_error.map(str::to_string),
        last_build_ms,
        mode,
    }
}

fn client_status(
    generation: u64,
    building: bool,
    has_error: bool,
    has_runtime_error: bool,
    last_build_ms: Option<u64>,
    mode: Mode,
) -> ClientStatus {
    ClientStatus {
        generation,
        building,
        has_error,
        has_runtime_error,
        last_build_ms,
        mode,
    }
}

/// An independent truncation oracle: walk forward by whole characters and stop
/// before the first character that would pass the limit.
fn reference_truncate(input: &str, limit: usize) -> String {
    if input.len() <= limit {
        return input.to_string();
    }
    let mut cut = 0;
    for (index, character) in input.char_indices() {
        let end = index + character.len_utf8();
        if end > limit {
            break;
        }
        cut = end;
    }
    let mut output = String::from(&input[..cut]);
    output.push_str(TRUNCATED_SUFFIX);
    output
}

#[test]
fn mode_code_checker_rejects_swapped_names() {
    let check = |f: &dyn Fn(Mode) -> &'static str| {
        f(Mode::Reload) == "reload" && f(Mode::Styles) == "styles"
    };
    assert!(check(&|mode| mode.as_str()));
    assert!(!check(&|_| "reload"));
    assert!(!check(&|mode| match mode {
        Mode::Reload => "styles",
        Mode::Styles => "reload",
    }));
}

fn check_success(f: &dyn Fn(&Status, Transition) -> StepOutcome) -> bool {
    let before = status(
        7,
        true,
        Some("old error"),
        Some("old runtime"),
        Some(3),
        Mode::Styles,
    );
    let out = f(&before, Transition::Success { last_build_ms: 42 });
    out.applied
        && out.status.generation == 8
        && !out.status.building
        && out.status.error.is_none()
        && out.status.runtime_error.is_none()
        && out.status.mode == Mode::Reload
        && out.status.last_build_ms == Some(42)
}

#[test]
fn success_checker_rejects_mutants() {
    let real = |s: &Status, t: Transition| step(s, t);
    assert!(check_success(&real));

    let keeps_generation = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.generation = s.generation;
        out
    };
    assert!(!check_success(&keeps_generation));

    let keeps_runtime_error = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.runtime_error = s.runtime_error.clone();
        out
    };
    assert!(!check_success(&keeps_runtime_error));

    let stays_building = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.building = true;
        out
    };
    assert!(!check_success(&stays_building));

    let style_mode = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.mode = Mode::Styles;
        out
    };
    assert!(!check_success(&style_mode));

    let skips_last_build_ms = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.last_build_ms = None;
        out
    };
    assert!(!check_success(&skips_last_build_ms));

    let not_applied = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.applied = false;
        out
    };
    assert!(!check_success(&not_applied));
}

fn check_failure(f: &dyn Fn(&Status, Transition) -> StepOutcome) -> bool {
    let before = status(
        4,
        true,
        Some("old"),
        Some("runtime kept"),
        Some(9),
        Mode::Styles,
    );
    let long = "é".repeat(MAX_ERROR_BYTES);
    let expected = reference_truncate(&long, MAX_ERROR_BYTES);
    let out = f(
        &before,
        Transition::Failure {
            error: long.clone(),
        },
    );
    let short = f(
        &status(4, true, None, None, None, Mode::Reload),
        Transition::Failure {
            error: "short".to_string(),
        },
    );
    out.applied
        && out.status.generation == 4
        && !out.status.building
        && out.status.error.as_deref() == Some(expected.as_str())
        && out.status.runtime_error.as_deref() == Some("runtime kept")
        && out.status.mode == Mode::Styles
        && out.status.last_build_ms == Some(9)
        && short.applied
        && short.status.error.as_deref() == Some("short")
}

#[test]
fn failure_checker_rejects_mutants() {
    let real = |s: &Status, t: Transition| step(s, t);
    assert!(check_failure(&real));

    let increments_generation = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.generation = s.generation.saturating_add(1);
        out
    };
    assert!(!check_failure(&increments_generation));

    let keeps_building = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.building = true;
        out
    };
    assert!(!check_failure(&keeps_building));

    let clears_runtime_error = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.runtime_error = None;
        out
    };
    assert!(!check_failure(&clears_runtime_error));

    let reload_mode = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.mode = Mode::Reload;
        out
    };
    assert!(!check_failure(&reload_mode));

    let raw_error = |s: &Status, t: Transition| {
        let raw = match &t {
            Transition::Failure { error } => Some(error.clone()),
            _ => None,
        };
        let mut out = step(s, t);
        if let Some(raw) = raw {
            out.status.error = Some(raw);
        }
        out
    };
    assert!(!check_failure(&raw_error));

    let not_applied = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.applied = false;
        out
    };
    assert!(!check_failure(&not_applied));
}

fn check_runtime_error(f: &dyn Fn(&Status, Transition) -> StepOutcome) -> bool {
    let same = status(
        5,
        false,
        Some("build err"),
        Some("same"),
        Some(2),
        Mode::Styles,
    );
    let duplicate = f(
        &same,
        Transition::RuntimeError {
            message: "same".to_string(),
        },
    );
    let fresh = f(
        &same,
        Transition::RuntimeError {
            message: "new".to_string(),
        },
    );
    let base = status(0, false, None, None, None, Mode::Reload);
    let long = "é".repeat(MAX_ERROR_BYTES);
    let expected = reference_truncate(&long, MAX_ERROR_BYTES);
    let truncated = f(
        &base,
        Transition::RuntimeError {
            message: long.clone(),
        },
    );
    let empty = f(
        &base,
        Transition::RuntimeError {
            message: String::new(),
        },
    );
    !duplicate.applied
        && duplicate.status == same
        && fresh.applied
        && fresh.status.runtime_error.as_deref() == Some("new")
        && fresh.status.generation == 5
        && !fresh.status.building
        && fresh.status.error.as_deref() == Some("build err")
        && fresh.status.mode == Mode::Styles
        && fresh.status.last_build_ms == Some(2)
        && truncated.applied
        && truncated.status.runtime_error.as_deref() == Some(expected.as_str())
        && truncated.status.generation == 0
        && empty.applied
        && empty.status.runtime_error.as_deref() == Some("")
}

#[test]
fn runtime_error_checker_rejects_mutants() {
    let real = |s: &Status, t: Transition| step(s, t);
    assert!(check_runtime_error(&real));

    let always_applied = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.applied = true;
        out
    };
    assert!(!check_runtime_error(&always_applied));

    let duplicate_is_replaced = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        if !out.applied {
            out.status.runtime_error = None;
            out.applied = true;
        }
        out
    };
    assert!(!check_runtime_error(&duplicate_is_replaced));

    let increments_generation = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.generation = s.generation.saturating_add(1);
        out
    };
    assert!(!check_runtime_error(&increments_generation));

    let clears_build_error = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.error = None;
        out
    };
    assert!(!check_runtime_error(&clears_build_error));

    let wrong_mode = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.mode = Mode::Reload;
        out
    };
    assert!(!check_runtime_error(&wrong_mode));

    let raw_message = |s: &Status, t: Transition| {
        let raw = match &t {
            Transition::RuntimeError { message } => Some(message.clone()),
            _ => None,
        };
        let mut out = step(s, t);
        if let Some(raw) = raw {
            out.status.runtime_error = Some(raw);
        }
        out
    };
    assert!(!check_runtime_error(&raw_message));
}

fn check_gate(
    f: &dyn Fn(&Status, Transition) -> StepOutcome,
    transition: Transition,
    expected_mode: Mode,
) -> bool {
    let building = status(3, true, None, Some("rt"), Some(5), Mode::Styles);
    let idle = status(3, false, Some("err"), Some("rt"), Some(5), Mode::Styles);
    let waited = f(&building, transition.clone());
    let moved = f(&idle, transition);
    !waited.applied
        && waited.status == building
        && moved.applied
        && moved.status.generation == 4
        && moved.status.mode == expected_mode
        && !moved.status.building
        && moved.status.error.as_deref() == Some("err")
        && moved.status.runtime_error.as_deref() == Some("rt")
        && moved.status.last_build_ms == Some(5)
}

#[test]
fn build_gate_checker_rejects_mutants() {
    let real = |s: &Status, t: Transition| step(s, t);
    assert!(check_gate(&real, Transition::Bump, Mode::Reload));
    assert!(check_gate(&real, Transition::Styles, Mode::Styles));

    let ignores_build_gate = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        if s.building {
            out.applied = true;
            out.status.generation = s.generation.saturating_add(1);
        }
        out
    };
    assert!(!check_gate(
        &ignores_build_gate,
        Transition::Bump,
        Mode::Reload
    ));
    assert!(!check_gate(
        &ignores_build_gate,
        Transition::Styles,
        Mode::Styles
    ));

    let always_styles = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.mode = Mode::Styles;
        out
    };
    assert!(!check_gate(&always_styles, Transition::Bump, Mode::Reload));

    let always_reload = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.mode = Mode::Reload;
        out
    };
    assert!(!check_gate(
        &always_reload,
        Transition::Styles,
        Mode::Styles
    ));

    let clears_feedback = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.status.error = None;
        out.status.runtime_error = None;
        out
    };
    assert!(!check_gate(
        &clears_feedback,
        Transition::Bump,
        Mode::Reload
    ));
    assert!(!check_gate(
        &clears_feedback,
        Transition::Styles,
        Mode::Styles
    ));

    let not_applied = |s: &Status, t: Transition| {
        let mut out = step(s, t);
        out.applied = false;
        out
    };
    assert!(!check_gate(&not_applied, Transition::Bump, Mode::Reload));
    assert!(!check_gate(&not_applied, Transition::Styles, Mode::Styles));
}

type PlanFn = dyn Fn(ClientState, Option<&ClientStatus>, bool) -> hotreload_plan::ClientStep;

fn check_client_plan(f: &PlanFn) -> bool {
    // A missing status changes nothing and keeps `seen`.
    let out = f(ClientState { seen: Some(5) }, None, false);
    if out.seen != Some(5) || out.action != ClientAction::Ignore {
        return false;
    }
    let out = f(ClientState { seen: None }, None, true);
    if out.seen.is_some() || out.action != ClientAction::Ignore {
        return false;
    }

    // The first valid status is remembered and never swaps, even in style
    // mode with a swappable stylesheet.
    let first = client_status(4, false, false, false, None, Mode::Styles);
    let out = f(ClientState { seen: None }, Some(&first), true);
    if out.seen != Some(4) || out.action != ClientAction::Clear {
        return false;
    }

    // A first status with a build error remembers its generation.
    let first_error = client_status(6, true, true, false, None, Mode::Reload);
    let out = f(ClientState { seen: None }, Some(&first_error), false);
    if out.seen != Some(6) || out.action != ClientAction::ShowBuildError {
        return false;
    }

    // A build error wins over a generation change and does not update `seen`.
    let changed_error = client_status(9, false, true, true, Some(10), Mode::Styles);
    let out = f(ClientState { seen: Some(7) }, Some(&changed_error), true);
    if out.seen != Some(7) || out.action != ClientAction::ShowBuildError {
        return false;
    }

    // A stylesheet generation swaps only when links are swappable.
    let styles = client_status(8, false, false, false, None, Mode::Styles);
    let out = f(ClientState { seen: Some(7) }, Some(&styles), true);
    if out.seen != Some(8) || out.action != (ClientAction::SwapStyles { generation: 8 }) {
        return false;
    }
    let out = f(ClientState { seen: Some(7) }, Some(&styles), false);
    if out.seen != Some(8) || out.action != (ClientAction::SwapDocument { generation: 8 }) {
        return false;
    }

    // A reload generation swaps the document even with styles available.
    let reload = client_status(8, false, false, false, None, Mode::Reload);
    let out = f(ClientState { seen: Some(7) }, Some(&reload), true);
    if out.seen != Some(8) || out.action != (ClientAction::SwapDocument { generation: 8 }) {
        return false;
    }

    // A generation change wins over runtime error and building.
    let busy_change = client_status(8, true, false, true, Some(2), Mode::Reload);
    let out = f(ClientState { seen: Some(7) }, Some(&busy_change), false);
    if out.seen != Some(8) || out.action != (ClientAction::SwapDocument { generation: 8 }) {
        return false;
    }

    // An older generation still counts as a change because the client checks
    // inequality, not order.
    let older = client_status(3, false, false, false, None, Mode::Reload);
    let out = f(ClientState { seen: Some(9) }, Some(&older), false);
    if out.seen != Some(3) || out.action != (ClientAction::SwapDocument { generation: 3 }) {
        return false;
    }

    // At the same generation, build error beats runtime error and building.
    let all_errors = client_status(4, true, true, true, None, Mode::Reload);
    let out = f(ClientState { seen: Some(4) }, Some(&all_errors), false);
    if out.action != ClientAction::ShowBuildError {
        return false;
    }

    // Runtime error beats building at the same generation.
    let runtime = client_status(4, true, false, true, Some(5), Mode::Styles);
    let out = f(ClientState { seen: Some(4) }, Some(&runtime), true);
    if out.seen != Some(4) || out.action != ClientAction::ShowRuntimeError {
        return false;
    }

    // Building carries the last build time when the generation is unchanged.
    let building = client_status(4, true, false, false, Some(12), Mode::Reload);
    let out = f(ClientState { seen: Some(4) }, Some(&building), false);
    if out.seen != Some(4)
        || out.action
            != (ClientAction::ShowBuilding {
                last_build_ms: Some(12),
            })
    {
        return false;
    }

    // Idle clears feedback.
    let idle = client_status(4, false, false, false, Some(12), Mode::Reload);
    let out = f(ClientState { seen: Some(4) }, Some(&idle), true);
    !(out.seen != Some(4) || out.action != ClientAction::Clear)
}

#[test]
fn client_plan_checker_rejects_mutants() {
    let real = |state: ClientState,
                status: Option<&ClientStatus>,
                swappable: bool|
     -> hotreload_plan::ClientStep { client_step(state, status, swappable) };
    assert!(check_client_plan(&real));

    let error_updates_seen = |state: ClientState,
                              status: Option<&ClientStatus>,
                              swappable: bool|
     -> hotreload_plan::ClientStep {
        let mut out = client_step(state, status, swappable);
        if let Some(status) = status {
            if status.has_error {
                out.seen = Some(status.generation);
            }
        }
        out
    };
    assert!(!check_client_plan(&error_updates_seen));

    let first_status_swaps = |state: ClientState,
                              status: Option<&ClientStatus>,
                              swappable: bool|
     -> hotreload_plan::ClientStep {
        if state.seen.is_none() {
            if let Some(status) = status {
                if !status.has_error && status.mode == Mode::Styles && swappable {
                    return hotreload_plan::ClientStep {
                        seen: Some(status.generation),
                        action: ClientAction::SwapStyles {
                            generation: status.generation,
                        },
                    };
                }
            }
        }
        client_step(state, status, swappable)
    };
    assert!(!check_client_plan(&first_status_swaps));

    let styles_ignores_swappable = |state: ClientState,
                                    status: Option<&ClientStatus>,
                                    swappable: bool|
     -> hotreload_plan::ClientStep {
        let mut out = client_step(state, status, swappable);
        if let Some(status) = status {
            let changed = state.seen.is_some_and(|seen| seen != status.generation);
            if changed && status.mode == Mode::Styles && !status.has_error {
                out.action = ClientAction::SwapStyles {
                    generation: status.generation,
                };
            }
        }
        out
    };
    assert!(!check_client_plan(&styles_ignores_swappable));

    let mode_ignored = |state: ClientState,
                        status: Option<&ClientStatus>,
                        swappable: bool|
     -> hotreload_plan::ClientStep {
        let mut out = client_step(state, status, swappable);
        if let ClientAction::SwapStyles { generation } = out.action {
            out.action = ClientAction::SwapDocument { generation };
        }
        out
    };
    assert!(!check_client_plan(&mode_ignored));

    let runtime_before_generation = |state: ClientState,
                                     status: Option<&ClientStatus>,
                                     swappable: bool|
     -> hotreload_plan::ClientStep {
        let mut out = client_step(state, status, swappable);
        if let Some(status) = status {
            if status.has_runtime_error
                && !status.has_error
                && state.seen.is_some_and(|seen| seen != status.generation)
            {
                out.action = ClientAction::ShowRuntimeError;
            }
        }
        out
    };
    assert!(!check_client_plan(&runtime_before_generation));

    let building_before_runtime = |state: ClientState,
                                   status: Option<&ClientStatus>,
                                   swappable: bool|
     -> hotreload_plan::ClientStep {
        let mut out = client_step(state, status, swappable);
        if let Some(status) = status {
            if status.building
                && status.has_runtime_error
                && !status.has_error
                && state.seen == Some(status.generation)
            {
                out.action = ClientAction::ShowBuilding {
                    last_build_ms: status.last_build_ms,
                };
            }
        }
        out
    };
    assert!(!check_client_plan(&building_before_runtime));

    let ignore_resets_seen = |state: ClientState,
                              status: Option<&ClientStatus>,
                              swappable: bool|
     -> hotreload_plan::ClientStep {
        let mut out = client_step(state, status, swappable);
        if status.is_none() {
            out.seen = None;
        }
        out
    };
    assert!(!check_client_plan(&ignore_resets_seen));
}

fn check_truncate(f: &dyn Fn(String, usize) -> String) -> bool {
    let inputs = [
        String::new(),
        "short".to_string(),
        "é".repeat(MAX_ERROR_BYTES),
        format!("a{}", "é".repeat(MAX_ERROR_BYTES)),
        "aé€😀".repeat(MAX_ERROR_BYTES / 2),
        "aé€😀aé€😀".to_string(),
    ];
    let limits = [
        0usize,
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        8,
        15,
        16,
        MAX_ERROR_BYTES - 2,
        MAX_ERROR_BYTES - 1,
        MAX_ERROR_BYTES,
        MAX_ERROR_BYTES + 1,
    ];
    for input in &inputs {
        for &limit in &limits {
            let actual = f(input.clone(), limit);
            if actual != reference_truncate(input, limit) {
                return false;
            }
            if actual.len() > limit + TRUNCATED_SUFFIX.len() {
                return false;
            }
            match actual.strip_suffix(TRUNCATED_SUFFIX) {
                Some(prefix) => {
                    if prefix.len() > limit
                        || !input.starts_with(prefix)
                        || !input.is_char_boundary(prefix.len())
                    {
                        return false;
                    }
                }
                None if input.len() > limit => return false,
                None => {}
            }
        }
    }
    true
}

#[test]
fn truncation_checker_rejects_mutants() {
    let real = |error: String, limit: usize| truncate_error_to(error, limit);
    assert!(check_truncate(&real));

    let no_truncation = |error: String, _limit: usize| error;
    assert!(!check_truncate(&no_truncation));

    let one_byte_short =
        |error: String, limit: usize| truncate_error_to(error, limit.saturating_sub(1));
    assert!(!check_truncate(&one_byte_short));

    let two_bytes_early =
        |error: String, limit: usize| truncate_error_to(error, limit.saturating_sub(2));
    assert!(!check_truncate(&two_bytes_early));

    let no_suffix = |error: String, limit: usize| {
        let output = truncate_error_to(error, limit);
        let trimmed = output.strip_suffix(TRUNCATED_SUFFIX).map(str::to_string);
        trimmed.unwrap_or(output)
    };
    assert!(!check_truncate(&no_suffix));

    let suffix_without_cut = |error: String, limit: usize| {
        if error.len() > limit {
            let mut output = error;
            output.push_str(TRUNCATED_SUFFIX);
            output
        } else {
            error
        }
    };
    assert!(!check_truncate(&suffix_without_cut));

    let check_wrapper = |f: &dyn Fn(String) -> String| {
        let long = "é".repeat(MAX_ERROR_BYTES);
        f("short".to_string()) == "short"
            && f(long.clone()) == reference_truncate(&long, MAX_ERROR_BYTES)
    };
    assert!(check_wrapper(&truncate_error));
    assert!(!check_wrapper(&|error| truncate_error_to(
        error,
        MAX_ERROR_BYTES - 1
    )));
}
