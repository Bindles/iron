//! Contract-mutation tests for the pure hot-reload status transitions.
//!
//! Each checker accepts the real function and must reject every deliberate
//! mutant. A weak checker fails the test.

use hotreload_plan::{
    step, truncate_error_to, Change, Mode, Status, StepOutcome, Transition, MAX_ERROR_BYTES,
    TRUNCATED_SUFFIX,
};

fn base() -> Status {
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

type StepFn = dyn Fn(&Status, Transition) -> StepOutcome;
type TruncateFn = dyn Fn(String, usize) -> String;

fn check_mode_code(f: &dyn Fn(Mode) -> &'static str) -> bool {
    f(Mode::Reload) == "reload" && f(Mode::Styles) == "styles"
}

#[test]
fn mode_code_checker_rejects_swapped_names() {
    assert!(check_mode_code(&|mode| mode.as_str()));
    assert!(!check_mode_code(&|_| "reload"));
    assert!(!check_mode_code(&|_| "styles"));
    assert!(!check_mode_code(&|mode| match mode {
        Mode::Reload => "styles",
        Mode::Styles => "reload",
    }));
}

fn check_change_codes(f: &dyn Fn(Change) -> &'static str) -> bool {
    let expected = [
        (Change::Build, "build"),
        (Change::Asset, "asset"),
        (Change::Markup, "markup"),
        (Change::MarkupStyle, "markup-style"),
        (Change::Style, "style"),
    ];
    expected.iter().all(|(change, code)| f(*change) == *code)
        && expected.iter().enumerate().all(|(index, (change, _))| {
            expected[index + 1..]
                .iter()
                .all(|(other, _)| f(*change) != f(*other))
        })
}

#[test]
fn change_code_checker_rejects_merged_or_swapped_names() {
    assert!(check_change_codes(&|change| change.as_str()));
    assert!(!check_change_codes(&|_| "build"));
    assert!(!check_change_codes(&|change| match change {
        Change::Asset => "markup",
        Change::Markup => "asset",
        other => other.as_str(),
    }));
    assert!(!check_change_codes(&|change| match change {
        Change::MarkupStyle => "markup-style-typo",
        other => other.as_str(),
    }));
}

fn check_success(f: &StepFn) -> bool {
    let before = base();
    let out = f(
        &before,
        Transition::Success {
            last_build_ms: 42,
            paths: vec!["/about".to_string()],
        },
    );
    out.applied
        && out.status.generation == before.generation + 1
        && out.status.trace_reload_id == before.trace_reload_id + 1
        && !out.status.building
        && out.status.error.is_none()
        && out.status.runtime_error.is_none()
        && out.status.mode == Mode::Reload
        && out.status.change == Change::Build
        && out.status.paths == vec!["/about".to_string()]
        && out.status.last_build_ms == Some(42)
}

#[test]
fn success_checker_rejects_mutants() {
    assert!(check_success(&|s, t| step(s, t)));
    let mutants: Vec<Box<StepFn>> = vec![
        Box::new(|s, _| {
            let mut out = step(
                s,
                Transition::Success {
                    last_build_ms: 42,
                    paths: vec!["/about".to_string()],
                },
            );
            out.status.generation = s.generation;
            out
        }),
        Box::new(|s, _| {
            let mut out = step(
                s,
                Transition::Success {
                    last_build_ms: 42,
                    paths: vec!["/about".to_string()],
                },
            );
            out.status.trace_reload_id = s.trace_reload_id;
            out
        }),
        Box::new(|s, _| {
            let mut out = step(
                s,
                Transition::Success {
                    last_build_ms: 42,
                    paths: vec!["/about".to_string()],
                },
            );
            out.status.error = s.error.clone();
            out
        }),
        Box::new(|s, _| {
            let mut out = step(
                s,
                Transition::Success {
                    last_build_ms: 42,
                    paths: vec!["/about".to_string()],
                },
            );
            out.status.runtime_error = s.runtime_error.clone();
            out
        }),
        Box::new(|s, _| {
            let mut out = step(
                s,
                Transition::Success {
                    last_build_ms: 42,
                    paths: vec!["/about".to_string()],
                },
            );
            out.status.mode = Mode::Styles;
            out
        }),
        Box::new(|s, _| {
            let mut out = step(
                s,
                Transition::Success {
                    last_build_ms: 42,
                    paths: vec!["/about".to_string()],
                },
            );
            out.status.change = Change::Asset;
            out
        }),
        Box::new(|s, _| {
            let mut out = step(
                s,
                Transition::Success {
                    last_build_ms: 42,
                    paths: vec!["/about".to_string()],
                },
            );
            out.status.paths = s.paths.clone();
            out
        }),
        Box::new(|s, _| {
            let mut out = step(
                s,
                Transition::Success {
                    last_build_ms: 42,
                    paths: vec!["/about".to_string()],
                },
            );
            out.status.last_build_ms = None;
            out
        }),
        Box::new(|s, _| {
            let mut out = step(
                s,
                Transition::Success {
                    last_build_ms: 42,
                    paths: vec!["/about".to_string()],
                },
            );
            out.applied = false;
            out
        }),
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !check_success(mutant.as_ref()),
            "mutant {index} was accepted"
        );
    }
}

fn check_failure(f: &StepFn) -> bool {
    let before = base();
    let out = f(
        &before,
        Transition::Failure {
            error: "error[E0308]: mismatched types".to_string(),
        },
    );
    let huge = "é".repeat(MAX_ERROR_BYTES);
    let truncated = f(&before, Transition::Failure { error: huge });
    out.applied
        && out.status.generation == before.generation
        && out.status.trace_reload_id == before.trace_reload_id
        && !out.status.building
        && out.status.error.as_deref() == Some("error[E0308]: mismatched types")
        && out.status.runtime_error == before.runtime_error
        && out.status.mode == before.mode
        && out.status.change == before.change
        && out.status.paths == before.paths
        && out.status.last_build_ms == before.last_build_ms
        && truncated.status.error.as_deref().is_some_and(|error| {
            error.ends_with("… (truncated)")
                && error.len() <= MAX_ERROR_BYTES + TRUNCATED_SUFFIX.len()
        })
}

#[test]
fn failure_checker_rejects_mutants() {
    assert!(check_failure(&|s, t| step(s, t)));
    let mutants: Vec<Box<StepFn>> = vec![
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.generation = s.generation + 1;
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.runtime_error = None;
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.error = Some("build failed".to_string());
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.building = true;
            out
        }),
        Box::new(|s, t| {
            if let Transition::Failure { error } = t {
                StepOutcome {
                    status: Status {
                        error: Some(error),
                        ..s.clone()
                    },
                    applied: true,
                }
            } else {
                step(s, t)
            }
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.mode = Mode::Reload;
            out
        }),
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !check_failure(mutant.as_ref()),
            "mutant {index} was accepted"
        );
    }
}

fn check_runtime_error(f: &StepFn) -> bool {
    let before = base();
    let same = f(
        &before,
        Transition::RuntimeError {
            message: "runtime error".to_string(),
        },
    );
    let changed = f(
        &before,
        Transition::RuntimeError {
            message: "new error".to_string(),
        },
    );
    !same.applied
        && same.status == before
        && changed.applied
        && changed.status.runtime_error.as_deref() == Some("new error")
        && changed.status.generation == before.generation
        && changed.status.building == before.building
        && changed.status.error == before.error
        && changed.status.mode == before.mode
        && changed.status.change == before.change
        && changed.status.paths == before.paths
        && changed.status.trace_reload_id == before.trace_reload_id
        && changed.status.last_build_ms == before.last_build_ms
}

#[test]
fn runtime_error_checker_rejects_mutants() {
    assert!(check_runtime_error(&|s, t| step(s, t)));
    let mutants: Vec<Box<StepFn>> = vec![
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.applied = true;
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            if out.status.runtime_error.as_deref() == Some("new error") {
                out.status.runtime_error = Some("runtime error".to_string());
            }
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.error = None;
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.generation = s.generation + 1;
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.last_build_ms = None;
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.applied = false;
            out
        }),
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !check_runtime_error(mutant.as_ref()),
            "mutant {index} was accepted"
        );
    }
}

fn check_finished_without_swap(f: &StepFn) -> bool {
    let before = Status {
        building: true,
        error: Some("compile error".to_string()),
        ..base()
    };
    [
        Transition::CanaryLoaded { last_build_ms: 7 },
        Transition::ArtifactUnchanged { last_build_ms: 7 },
    ]
    .into_iter()
    .all(|transition| {
        let out = f(&before, transition);
        out.applied
            && !out.status.building
            && out.status.error.is_none()
            && out.status.last_build_ms == Some(7)
            && out.status.generation == before.generation
            && out.status.trace_reload_id == before.trace_reload_id
            && out.status.runtime_error == before.runtime_error
            && out.status.mode == before.mode
            && out.status.change == before.change
            && out.status.paths == before.paths
    })
}

#[test]
fn finished_without_swap_checker_rejects_mutants() {
    assert!(check_finished_without_swap(&|s, t| step(s, t)));
    let mutants: Vec<Box<StepFn>> = vec![
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.generation = s.generation + 1;
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.runtime_error = None;
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.error = s.error.clone();
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.building = true;
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.mode = Mode::Reload;
            out
        }),
        Box::new(|s, t| {
            let mut out = step(s, t);
            out.status.last_build_ms = None;
            out
        }),
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !check_finished_without_swap(mutant.as_ref()),
            "mutant {index} was accepted"
        );
    }
}

fn check_gated(
    f: &StepFn,
    transition: Transition,
    mode: Mode,
    change: Change,
    paths: Vec<String>,
) -> bool {
    let building = Status {
        building: true,
        ..base()
    };
    let waited = f(&building, transition.clone());
    if waited.applied || waited.status != building {
        return false;
    }
    let before = base();
    let out = f(&before, transition);
    out.applied
        && out.status.generation == before.generation + 1
        && out.status.trace_reload_id == before.trace_reload_id + 1
        && out.status.mode == mode
        && out.status.change == change
        && out.status.paths == paths
        && !out.status.building
        && out.status.error == before.error
        && out.status.runtime_error == before.runtime_error
        && out.status.last_build_ms == before.last_build_ms
}

#[test]
fn build_gate_checker_rejects_mutants() {
    let cases = [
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
    for (transition, mode, change, paths) in cases {
        let real = |s: &Status, t: Transition| step(s, t);
        assert!(check_gated(
            &real,
            transition.clone(),
            mode,
            change,
            paths.clone()
        ));
        let mutants: Vec<Box<StepFn>> = vec![
            // Does not wait during a build.
            Box::new(|s, _| {
                let mut out = step(s, Transition::Bump);
                out.status.building = false;
                out.applied = true;
                out
            }),
            // Wrong change kind.
            Box::new(|s, t| {
                let mut out = step(s, t);
                if out.applied {
                    out.status.change = Change::Build;
                }
                out
            }),
            // Wrong mode.
            Box::new(move |s, t| {
                let mut out = step(s, t);
                if out.applied {
                    out.status.mode = if mode == Mode::Reload {
                        Mode::Styles
                    } else {
                        Mode::Reload
                    };
                }
                out
            }),
            // Keeps the old paths.
            Box::new(|s, t| {
                let mut out = step(s, t);
                if out.applied {
                    out.status.paths = s.paths.clone();
                }
                out
            }),
            // Clears the build error.
            Box::new(|s, t| {
                let mut out = step(s, t);
                if out.applied {
                    out.status.error = None;
                }
                out
            }),
            // Drops the trace id increment.
            Box::new(|s, t| {
                let mut out = step(s, t);
                if out.applied {
                    out.status.trace_reload_id = s.trace_reload_id;
                }
                out
            }),
        ];
        for (index, mutant) in mutants.iter().enumerate() {
            assert!(
                !check_gated(
                    mutant.as_ref(),
                    transition.clone(),
                    mode,
                    change,
                    paths.clone()
                ),
                "mutant {index} was accepted for {transition:?}"
            );
        }
    }
}

fn check_truncate(f: &TruncateFn) -> bool {
    let suffix = TRUNCATED_SUFFIX;
    f("abc".to_string(), 5) == "abc"
        && f("abc".to_string(), 3) == "abc"
        && f("abc".to_string(), 2) == format!("ab{suffix}")
        && f("aé".to_string(), 2) == format!("a{suffix}")
        && f("aé".to_string(), 1) == format!("a{suffix}")
        && f("é".to_string(), 0) == suffix
        && f("é".to_string(), 2) == "é"
        && f(String::new(), 0).is_empty()
}

#[test]
fn truncation_checker_rejects_mutants() {
    assert!(check_truncate(&|error, limit| truncate_error_to(
        error, limit
    )));
    let mutants: Vec<Box<TruncateFn>> = vec![
        Box::new(|mut error, limit| {
            if error.len() <= limit {
                error
            } else {
                let mut end = limit.saturating_sub(1);
                while !error.is_char_boundary(end) {
                    end -= 1;
                }
                error.truncate(end);
                error.push_str(TRUNCATED_SUFFIX);
                error
            }
        }),
        Box::new(|mut error, limit| {
            if error.len() <= limit {
                error
            } else {
                let mut end = limit;
                while !error.is_char_boundary(end) {
                    end -= 1;
                }
                error.truncate(end);
                error.push_str("\n... (truncated)");
                error
            }
        }),
        Box::new(|mut error, limit| {
            if error.len() <= limit {
                error
            } else {
                let mut end = limit;
                while !error.is_char_boundary(end) {
                    end -= 1;
                }
                error.truncate(end);
                error.push_str(TRUNCATED_SUFFIX);
                error.push_str(TRUNCATED_SUFFIX);
                error
            }
        }),
        Box::new(|error, limit| {
            if error.len() <= limit {
                error
            } else {
                String::new()
            }
        }),
        Box::new(|error, _| error),
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !check_truncate(mutant.as_ref()),
            "mutant {index} was accepted"
        );
    }
}
