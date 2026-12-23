//! Direct cases for the hot-reload plan contract.

use hotreload_plan::{
    client_step, step, truncate_error, truncate_error_to, ClientAction, ClientState, ClientStatus,
    Mode, Status, Transition, MAX_ERROR_BYTES, TRUNCATED_SUFFIX,
};

fn base() -> Status {
    Status::default()
}

#[test]
fn default_status_is_generation_zero_and_reload() {
    let status = base();
    assert_eq!(status.generation, 0);
    assert!(!status.building);
    assert!(status.error.is_none());
    assert!(status.runtime_error.is_none());
    assert!(status.last_build_ms.is_none());
    assert_eq!(status.mode, Mode::Reload);
    assert_eq!(Mode::Reload.as_str(), "reload");
    assert_eq!(Mode::Styles.as_str(), "styles");
}

#[test]
fn begin_success_and_failure_follow_the_contract() {
    let started = step(&base(), Transition::Begin);
    assert!(started.applied);
    assert!(started.status.building);
    assert_eq!(started.status.generation, 0);

    let failed = step(
        &started.status,
        Transition::Failure {
            error: "error[E0308]: mismatched types".to_string(),
        },
    );
    assert!(failed.applied);
    assert!(!failed.status.building);
    assert_eq!(failed.status.generation, 0);
    assert_eq!(
        failed.status.error.as_deref(),
        Some("error[E0308]: mismatched types")
    );

    let built = step(&failed.status, Transition::Success { last_build_ms: 42 });
    assert!(built.applied);
    assert!(!built.status.building);
    assert_eq!(built.status.generation, 1);
    assert!(built.status.error.is_none());
    assert!(built.status.runtime_error.is_none());
    assert_eq!(built.status.mode, Mode::Reload);
    assert_eq!(built.status.last_build_ms, Some(42));
}

#[test]
fn error_truncation_stays_on_a_character_boundary() {
    let limit = 5;
    // "aé€" is 1 + 2 + 3 = 6 bytes; limit 5 lands inside the 3-byte char.
    let input = "aé€".to_string();
    let output = truncate_error_to(input.clone(), limit);
    assert_eq!(output, format!("aé{TRUNCATED_SUFFIX}"));
    assert!(output.len() <= limit + TRUNCATED_SUFFIX.len());

    // The prefix stays valid when the cut lands inside the first character.
    let output = truncate_error_to("é".to_string(), 1);
    assert_eq!(output, TRUNCATED_SUFFIX);

    // A message within the limit is unchanged.
    assert_eq!(truncate_error_to("short".to_string(), 5), "short");

    // A limit of zero keeps no input bytes but still adds the suffix.
    assert_eq!(truncate_error_to("x".to_string(), 0), TRUNCATED_SUFFIX);

    // Every limit in a range of multi-byte inputs yields valid UTF-8 and a
    // bounded result.
    let mixed = "aé€😀".repeat(64);
    for limit in [0usize, 1, 2, 3, 4, 5, 6, 7, 8, 15, 16, 255] {
        let output = truncate_error_to(mixed.clone(), limit);
        assert!(output.len() <= limit + TRUNCATED_SUFFIX.len());
        assert!(output.ends_with(TRUNCATED_SUFFIX));
        assert!(mixed.starts_with(output.strip_suffix(TRUNCATED_SUFFIX).unwrap()));
    }

    // The production wrapper uses MAX_ERROR_BYTES.
    let long = "é".repeat(MAX_ERROR_BYTES);
    let output = truncate_error(long.clone());
    assert!(output.len() <= MAX_ERROR_BYTES + TRUNCATED_SUFFIX.len());
    assert!(output.ends_with(TRUNCATED_SUFFIX));
    assert_eq!(
        output.strip_suffix(TRUNCATED_SUFFIX).unwrap().len(),
        MAX_ERROR_BYTES
    );
}

#[test]
fn runtime_errors_deduplicate_and_clear_on_success() {
    let mut status = step(&base(), Transition::Success { last_build_ms: 10 }).status;
    let first = step(
        &status,
        Transition::RuntimeError {
            message: "panic at src/main.rs:1".to_string(),
        },
    );
    assert!(first.applied);
    assert_eq!(
        first.status.runtime_error.as_deref(),
        Some("panic at src/main.rs:1")
    );
    assert_eq!(first.status.generation, 1);
    status = first.status;

    let duplicate = step(
        &status,
        Transition::RuntimeError {
            message: "panic at src/main.rs:1".to_string(),
        },
    );
    assert!(!duplicate.applied);
    assert_eq!(duplicate.status, status);

    // A build failure keeps the runtime error until a ready generation.
    let failed = step(
        &status,
        Transition::Failure {
            error: "build failed".to_string(),
        },
    );
    assert_eq!(
        failed.status.runtime_error.as_deref(),
        Some("panic at src/main.rs:1")
    );
    let built = step(&failed.status, Transition::Success { last_build_ms: 20 });
    assert!(built.status.runtime_error.is_none());
    assert_eq!(built.status.generation, 2);
}

#[test]
fn bump_and_styles_wait_during_a_build() {
    let building = step(
        &step(&base(), Transition::Success { last_build_ms: 5 }).status,
        Transition::Begin,
    )
    .status;
    assert!(building.building);

    let bump = step(&building, Transition::Bump);
    assert!(!bump.applied);
    assert_eq!(bump.status, building);

    let styles = step(&building, Transition::Styles);
    assert!(!styles.applied);
    assert_eq!(styles.status, building);

    // A failure ends the build, and a style refresh then counts without
    // clearing the build error.
    let failed = step(
        &building,
        Transition::Failure {
            error: "build failed".to_string(),
        },
    )
    .status;
    let styled = step(&failed, Transition::Styles);
    assert!(styled.applied);
    assert_eq!(styled.status.generation, 2);
    assert_eq!(styled.status.mode, Mode::Styles);
    assert_eq!(styled.status.error.as_deref(), Some("build failed"));

    let bumped = step(&styled.status, Transition::Bump);
    assert!(bumped.applied);
    assert_eq!(bumped.status.generation, 3);
    assert_eq!(bumped.status.mode, Mode::Reload);
    assert_eq!(bumped.status.error.as_deref(), Some("build failed"));
}

#[test]
fn generation_saturates_instead_of_overflowing() {
    let status = Status {
        generation: u64::MAX,
        ..base()
    };
    for transition in [
        Transition::Success { last_build_ms: 1 },
        Transition::Bump,
        Transition::Styles,
    ] {
        let outcome = step(&status, transition);
        assert!(outcome.applied);
        assert_eq!(outcome.status.generation, u64::MAX);
    }
    let failure = step(
        &status,
        Transition::Failure {
            error: "overflow".to_string(),
        },
    );
    assert_eq!(failure.status.generation, u64::MAX);
}

#[test]
fn client_status_maps_empty_strings_to_absent() {
    let status = Status {
        generation: 3,
        building: false,
        error: Some(String::new()),
        runtime_error: Some("panic".to_string()),
        last_build_ms: Some(7),
        mode: Mode::Styles,
    };
    let view = ClientStatus::from_status(&status);
    assert!(!view.has_error);
    assert!(view.has_runtime_error);
    assert_eq!(view.generation, 3);
    assert_eq!(view.last_build_ms, Some(7));
    assert_eq!(view.mode, Mode::Styles);
}

#[test]
fn client_actions_have_stable_codes() {
    let codes = [
        (ClientAction::Ignore, "ignore"),
        (ClientAction::ShowBuildError, "build-error"),
        (ClientAction::SwapStyles { generation: 1 }, "swap-styles"),
        (
            ClientAction::SwapDocument { generation: 2 },
            "swap-document",
        ),
        (ClientAction::ShowRuntimeError, "runtime-error"),
        (
            ClientAction::ShowBuilding {
                last_build_ms: Some(4),
            },
            "building",
        ),
        (ClientAction::Clear, "idle"),
    ];
    for (action, code) in codes {
        assert_eq!(action.code(), code);
    }
}

#[test]
fn first_status_and_decision_priority() {
    let first = ClientStatus {
        generation: 4,
        building: false,
        has_error: false,
        has_runtime_error: false,
        last_build_ms: None,
        mode: Mode::Reload,
    };
    let step = client_step(ClientState::default(), Some(&first), true);
    assert_eq!(step.seen, Some(4));
    assert_eq!(step.action, ClientAction::Clear);

    let error = ClientStatus {
        generation: 9,
        has_error: true,
        has_runtime_error: true,
        building: true,
        mode: Mode::Styles,
        last_build_ms: Some(1),
    };
    let step = client_step(ClientState { seen: Some(7) }, Some(&error), true);
    assert_eq!(step.seen, Some(7));
    assert_eq!(step.action, ClientAction::ShowBuildError);
}
