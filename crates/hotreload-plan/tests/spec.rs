//! Specification tests for the pure hot-reload status transitions.

use hotreload_plan::{
    step, truncate_error, truncate_error_to, Change, Mode, Status, Transition, MAX_ERROR_BYTES,
    TRUNCATED_SUFFIX,
};

fn status() -> Status {
    Status {
        generation: 4,
        building: false,
        error: Some("old error".to_string()),
        runtime_error: Some("runtime error".to_string()),
        last_build_ms: Some(10),
        mode: Mode::Styles,
        change: Change::Style,
        paths: vec!["/old".to_string()],
        trace_reload_id: 9,
    }
}

#[test]
fn default_status_starts_at_generation_zero() {
    let status = Status::default();
    assert_eq!(status.generation, 0);
    assert!(!status.building);
    assert_eq!(status.error, None);
    assert_eq!(status.runtime_error, None);
    assert_eq!(status.last_build_ms, None);
    assert_eq!(status.mode, Mode::Reload);
    assert_eq!(status.change, Change::Build);
    assert!(status.paths.is_empty());
    assert_eq!(status.trace_reload_id, 0);
    assert_eq!(Mode::Reload.as_str(), "reload");
    assert_eq!(Mode::Styles.as_str(), "styles");
    assert_eq!(Change::Build.as_str(), "build");
    assert_eq!(Change::Asset.as_str(), "asset");
    assert_eq!(Change::Markup.as_str(), "markup");
    assert_eq!(Change::MarkupStyle.as_str(), "markup-style");
    assert_eq!(Change::Style.as_str(), "style");
}

#[test]
fn begin_success_and_failure_follow_the_contract() {
    let before = status();
    let begun = step(&before, Transition::Begin);
    assert!(begun.applied);
    assert!(begun.status.building);
    assert_eq!(begun.status.error, None);
    assert_eq!(begun.status.generation, before.generation);
    assert_eq!(begun.status.runtime_error, before.runtime_error);
    assert_eq!(begun.status.last_build_ms, before.last_build_ms);
    assert_eq!(begun.status.mode, before.mode);
    assert_eq!(begun.status.change, before.change);
    assert_eq!(begun.status.paths, before.paths);
    assert_eq!(begun.status.trace_reload_id, before.trace_reload_id);

    let succeeded = step(
        &begun.status,
        Transition::Success {
            last_build_ms: 42,
            paths: vec!["/about".to_string()],
        },
    );
    assert!(succeeded.applied);
    assert!(!succeeded.status.building);
    assert_eq!(succeeded.status.generation, 5);
    assert_eq!(succeeded.status.trace_reload_id, 10);
    assert_eq!(succeeded.status.error, None);
    assert_eq!(succeeded.status.runtime_error, None);
    assert_eq!(succeeded.status.mode, Mode::Reload);
    assert_eq!(succeeded.status.change, Change::Build);
    assert_eq!(succeeded.status.paths, vec!["/about".to_string()]);
    assert_eq!(succeeded.status.last_build_ms, Some(42));

    let failed = step(
        &succeeded.status,
        Transition::Failure {
            error: "error[E0308]: mismatched types".to_string(),
        },
    );
    assert!(failed.applied);
    assert!(!failed.status.building);
    assert_eq!(
        failed.status.error.as_deref(),
        Some("error[E0308]: mismatched types")
    );
    assert_eq!(failed.status.generation, 5);
    assert_eq!(failed.status.trace_reload_id, 10);
    assert_eq!(failed.status.mode, Mode::Reload);
    assert_eq!(failed.status.change, Change::Build);
    assert_eq!(failed.status.last_build_ms, Some(42));
}

#[test]
fn canary_and_unchanged_keep_the_generation_and_clear_building() {
    for transition in [
        Transition::CanaryLoaded { last_build_ms: 7 },
        Transition::ArtifactUnchanged { last_build_ms: 7 },
    ] {
        let before = Status {
            building: true,
            error: Some("compile error".to_string()),
            ..status()
        };
        let out = step(&before, transition);
        assert!(out.applied);
        assert!(!out.status.building);
        assert_eq!(out.status.error, None);
        assert_eq!(out.status.last_build_ms, Some(7));
        assert_eq!(out.status.generation, before.generation);
        assert_eq!(out.status.trace_reload_id, before.trace_reload_id);
        assert_eq!(out.status.runtime_error, before.runtime_error);
        assert_eq!(out.status.mode, before.mode);
        assert_eq!(out.status.change, before.change);
        assert_eq!(out.status.paths, before.paths);
    }
}

#[test]
fn error_truncation_stays_on_a_character_boundary() {
    assert_eq!(truncate_error_to("short".to_string(), 5), "short");
    assert_eq!(truncate_error_to("short".to_string(), 10), "short");
    let exact = truncate_error_to("abc".to_string(), 2);
    assert_eq!(exact, format!("ab{TRUNCATED_SUFFIX}"));
    // `é` is two bytes: a limit of 2 cannot split it after the first byte of a
    // two-byte character in `aé`.
    let split = truncate_error_to("aé".to_string(), 2);
    assert_eq!(split, format!("a{TRUNCATED_SUFFIX}"));
    assert!(split.len() <= 2 + TRUNCATED_SUFFIX.len());
    let empty = truncate_error_to("é".to_string(), 0);
    assert_eq!(empty, TRUNCATED_SUFFIX);
    assert_eq!(truncate_error_to("abc".to_string(), 3), "abc");

    let huge = truncate_error("é".repeat(MAX_ERROR_BYTES));
    assert!(huge.len() <= MAX_ERROR_BYTES + TRUNCATED_SUFFIX.len());
    assert!(huge.ends_with("… (truncated)"));
    assert!(huge.is_char_boundary(huge.len() - TRUNCATED_SUFFIX.len()));
}

#[test]
fn runtime_errors_deduplicate_and_clear_on_success() {
    let before = status();
    let same = step(
        &before,
        Transition::RuntimeError {
            message: "runtime error".to_string(),
        },
    );
    assert!(!same.applied);
    assert_eq!(same.status, before);

    let changed = step(
        &before,
        Transition::RuntimeError {
            message: "new runtime error".to_string(),
        },
    );
    assert!(changed.applied);
    assert_eq!(
        changed.status.runtime_error.as_deref(),
        Some("new runtime error")
    );
    assert_eq!(changed.status.generation, before.generation);
    assert_eq!(changed.status.building, before.building);
    assert_eq!(changed.status.error, before.error);
    assert_eq!(changed.status.mode, before.mode);
    assert_eq!(changed.status.change, before.change);
    assert_eq!(changed.status.paths, before.paths);
    assert_eq!(changed.status.trace_reload_id, before.trace_reload_id);
    assert_eq!(changed.status.last_build_ms, before.last_build_ms);

    // A failing build does not clear the old generation's runtime error.
    let failed = step(
        &changed.status,
        Transition::Failure {
            error: "build failed".to_string(),
        },
    );
    assert_eq!(failed.status.runtime_error, changed.status.runtime_error);
    // An unchanged artifact keeps it too; a ready new generation clears it.
    let unchanged = step(
        &failed.status,
        Transition::ArtifactUnchanged { last_build_ms: 3 },
    );
    assert_eq!(unchanged.status.runtime_error, changed.status.runtime_error);
    let succeeded = step(
        &unchanged.status,
        Transition::Success {
            last_build_ms: 4,
            paths: Vec::new(),
        },
    );
    assert_eq!(succeeded.status.runtime_error, None);
}

#[test]
fn bump_markup_markup_styles_and_styles_wait_during_a_build() {
    let transitions = [
        (Transition::Bump, Mode::Reload, Change::Asset, Vec::new()),
        (
            Transition::Markup {
                paths: vec!["/about".to_string()],
            },
            Mode::Reload,
            Change::Markup,
            vec!["/about".to_string()],
        ),
        (
            Transition::MarkupStyles {
                paths: vec!["/about".to_string()],
            },
            Mode::Reload,
            Change::MarkupStyle,
            vec!["/about".to_string()],
        ),
        (Transition::Styles, Mode::Styles, Change::Style, Vec::new()),
    ];
    for (transition, mode, change, paths) in transitions {
        let building = Status {
            building: true,
            ..status()
        };
        let waited = step(&building, transition.clone());
        assert!(!waited.applied);
        assert_eq!(waited.status, building);

        let before = status();
        let out = step(&before, transition);
        assert!(out.applied);
        assert_eq!(out.status.generation, before.generation + 1);
        assert_eq!(out.status.trace_reload_id, before.trace_reload_id + 1);
        assert_eq!(out.status.mode, mode);
        assert_eq!(out.status.change, change);
        assert_eq!(out.status.paths, paths);
        assert!(!out.status.building);
        assert_eq!(out.status.error, before.error);
        assert_eq!(out.status.runtime_error, before.runtime_error);
        assert_eq!(out.status.last_build_ms, before.last_build_ms);
    }
}

#[test]
fn generation_and_trace_id_saturate_instead_of_overflowing() {
    let before = Status {
        generation: u64::MAX,
        trace_reload_id: u64::MAX,
        ..status()
    };
    for transition in [
        Transition::Success {
            last_build_ms: 1,
            paths: Vec::new(),
        },
        Transition::Bump,
        Transition::Markup {
            paths: vec!["/".to_string()],
        },
        Transition::MarkupStyles { paths: Vec::new() },
        Transition::Styles,
    ] {
        let out = step(&before, transition);
        assert!(out.applied);
        assert_eq!(out.status.generation, u64::MAX);
        assert_eq!(out.status.trace_reload_id, u64::MAX);
    }
}
