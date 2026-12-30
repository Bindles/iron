//! Bounded Kani proofs for the pure hot-reload status kernel.
//!
//! These harnesses cover loop-free status transitions and a small bounded
//! truncation input. Host locks, subscribers, route sanitizing, the browser
//! DOM, the network and CSP handling stay outside Kani.

use hotreload_plan::{step, truncate_error_to, Change, Mode, Status, Transition, TRUNCATED_SUFFIX};

fn any_mode() -> Mode {
    if kani::any() {
        Mode::Styles
    } else {
        Mode::Reload
    }
}

fn any_change() -> Change {
    match kani::any::<u8>() % 5 {
        0 => Change::Build,
        1 => Change::Asset,
        2 => Change::Markup,
        3 => Change::MarkupStyle,
        _ => Change::Style,
    }
}

fn any_optional_u64() -> Option<u64> {
    if kani::any() {
        Some(kani::any())
    } else {
        None
    }
}

/// A symbolic pathname list with at most two entries from two fixed paths.
fn any_paths() -> Vec<String> {
    let count = (kani::any::<u8>() % 3) as usize;
    let mut paths = Vec::new();
    let mut index = 0;
    while index < count {
        let path = if kani::any::<bool>() { "/" } else { "/about" };
        paths.push(path.to_string());
        index += 1;
    }
    paths
}

/// A symbolic status with small fixed error strings so string handling stays
/// cheap. Runtime errors have three cases: absent, equal to the message the
/// runtime-error harness sends, and different from it.
fn any_status() -> Status {
    let runtime_kind: u8 = kani::any();
    Status {
        generation: kani::any(),
        building: kani::any(),
        error: if kani::any() {
            Some("build error".to_string())
        } else {
            None
        },
        runtime_error: match runtime_kind % 3 {
            0 => None,
            1 => Some("runtime error".to_string()),
            _ => Some("other error".to_string()),
        },
        last_build_ms: any_optional_u64(),
        mode: any_mode(),
        change: any_change(),
        paths: any_paths(),
        trace_reload_id: kani::any(),
    }
}

#[kani::proof]
fn begin_clears_only_the_build_error() {
    let before = any_status();
    let out = step(&before, Transition::Begin);
    assert!(out.applied);
    assert!(out.status.building);
    assert!(out.status.error.is_none());
    assert!(out.status.generation == before.generation);
    assert!(out.status.trace_reload_id == before.trace_reload_id);
    assert!(out.status.runtime_error == before.runtime_error);
    assert!(out.status.last_build_ms == before.last_build_ms);
    assert!(out.status.mode == before.mode);
    assert!(out.status.change == before.change);
    assert!(out.status.paths == before.paths);
}

#[kani::proof]
fn success_advances_generation_and_clears_errors() {
    let before = any_status();
    let last_build_ms: u64 = kani::any();
    let paths = any_paths();
    let out = step(
        &before,
        Transition::Success {
            last_build_ms,
            paths: paths.clone(),
        },
    );
    assert!(out.applied);
    assert!(out.status.generation == before.generation.saturating_add(1));
    assert!(out.status.trace_reload_id == before.trace_reload_id.saturating_add(1));
    assert!(!out.status.building);
    assert!(out.status.error.is_none());
    assert!(out.status.runtime_error.is_none());
    assert!(out.status.mode == Mode::Reload);
    assert!(out.status.change == Change::Build);
    assert!(out.status.paths == paths);
    assert!(out.status.last_build_ms == Some(last_build_ms));
}

#[kani::proof]
fn canary_and_unchanged_keep_the_generation() {
    let before = any_status();
    let last_build_ms: u64 = kani::any();
    let transitions = [
        Transition::CanaryLoaded { last_build_ms },
        Transition::ArtifactUnchanged { last_build_ms },
    ];
    let mut index = 0;
    while index < 2 {
        let out = step(&before, transitions[index].clone());
        assert!(out.applied);
        assert!(!out.status.building);
        assert!(out.status.error.is_none());
        assert!(out.status.last_build_ms == Some(last_build_ms));
        assert!(out.status.generation == before.generation);
        assert!(out.status.trace_reload_id == before.trace_reload_id);
        assert!(out.status.runtime_error == before.runtime_error);
        assert!(out.status.mode == before.mode);
        assert!(out.status.change == before.change);
        assert!(out.status.paths == before.paths);
        index += 1;
    }
}

#[kani::proof]
fn failure_preserves_generation_and_runtime_error() {
    let before = any_status();
    let out = step(
        &before,
        Transition::Failure {
            error: "build error".to_string(),
        },
    );
    assert!(out.applied);
    assert!(out.status.generation == before.generation);
    assert!(out.status.trace_reload_id == before.trace_reload_id);
    assert!(!out.status.building);
    assert!(out.status.error.as_deref() == Some("build error"));
    assert!(out.status.runtime_error == before.runtime_error);
    assert!(out.status.mode == before.mode);
    assert!(out.status.change == before.change);
    assert!(out.status.paths == before.paths);
    assert!(out.status.last_build_ms == before.last_build_ms);
}

#[kani::proof]
fn runtime_error_deduplicates_without_touching_feedback() {
    let before = any_status();
    let out = step(
        &before,
        Transition::RuntimeError {
            message: "runtime error".to_string(),
        },
    );
    assert!(out.status.generation == before.generation);
    assert!(out.status.trace_reload_id == before.trace_reload_id);
    assert!(out.status.building == before.building);
    assert!(out.status.error == before.error);
    assert!(out.status.mode == before.mode);
    assert!(out.status.change == before.change);
    assert!(out.status.paths == before.paths);
    assert!(out.status.last_build_ms == before.last_build_ms);
    if before.runtime_error.as_deref() == Some("runtime error") {
        assert!(!out.applied);
        assert!(out.status == before);
    } else {
        assert!(out.applied);
        assert!(out.status.runtime_error.as_deref() == Some("runtime error"));
    }
}

#[kani::proof]
fn bump_waits_during_a_build_and_keeps_feedback() {
    let before = any_status();
    let out = step(&before, Transition::Bump);
    if before.building {
        assert!(!out.applied);
        assert!(out.status == before);
    } else {
        assert!(out.applied);
        assert!(out.status.generation == before.generation.saturating_add(1));
        assert!(out.status.trace_reload_id == before.trace_reload_id.saturating_add(1));
        assert!(out.status.mode == Mode::Reload);
        assert!(out.status.change == Change::Asset);
        assert!(out.status.paths.is_empty());
        assert!(!out.status.building);
        assert!(out.status.error == before.error);
        assert!(out.status.runtime_error == before.runtime_error);
        assert!(out.status.last_build_ms == before.last_build_ms);
    }
}

#[kani::proof]
fn markup_waits_during_a_build_and_sets_the_paths() {
    let before = any_status();
    let paths = any_paths();
    let out = step(
        &before,
        Transition::Markup {
            paths: paths.clone(),
        },
    );
    if before.building {
        assert!(!out.applied);
        assert!(out.status == before);
    } else {
        assert!(out.applied);
        assert!(out.status.generation == before.generation.saturating_add(1));
        assert!(out.status.trace_reload_id == before.trace_reload_id.saturating_add(1));
        assert!(out.status.mode == Mode::Reload);
        assert!(out.status.change == Change::Markup);
        assert!(out.status.paths == paths);
        assert!(!out.status.building);
        assert!(out.status.error == before.error);
        assert!(out.status.runtime_error == before.runtime_error);
        assert!(out.status.last_build_ms == before.last_build_ms);
    }
}

#[kani::proof]
fn markup_styles_wait_during_a_build_and_set_the_change() {
    let before = any_status();
    let paths = any_paths();
    let out = step(
        &before,
        Transition::MarkupStyles {
            paths: paths.clone(),
        },
    );
    if before.building {
        assert!(!out.applied);
        assert!(out.status == before);
    } else {
        assert!(out.applied);
        assert!(out.status.generation == before.generation.saturating_add(1));
        assert!(out.status.trace_reload_id == before.trace_reload_id.saturating_add(1));
        assert!(out.status.mode == Mode::Reload);
        assert!(out.status.change == Change::MarkupStyle);
        assert!(out.status.paths == paths);
        assert!(!out.status.building);
        assert!(out.status.error == before.error);
        assert!(out.status.runtime_error == before.runtime_error);
        assert!(out.status.last_build_ms == before.last_build_ms);
    }
}

#[kani::proof]
fn styles_wait_during_a_build_and_set_style_mode() {
    let before = any_status();
    let out = step(&before, Transition::Styles);
    if before.building {
        assert!(!out.applied);
        assert!(out.status == before);
    } else {
        assert!(out.applied);
        assert!(out.status.generation == before.generation.saturating_add(1));
        assert!(out.status.trace_reload_id == before.trace_reload_id.saturating_add(1));
        assert!(out.status.mode == Mode::Styles);
        assert!(out.status.change == Change::Style);
        assert!(out.status.paths.is_empty());
        assert!(!out.status.building);
        assert!(out.status.error == before.error);
        assert!(out.status.runtime_error == before.runtime_error);
        assert!(out.status.last_build_ms == before.last_build_ms);
    }
}

/// The input is limited to four characters from 1-, 2-, 3- and 4-byte UTF-8
/// sequences, and the limit to 0..=8 bytes, so the proof stays bounded and
/// still covers cuts inside every character width.
#[kani::proof]
#[kani::unwind(24)]
fn truncate_error_to_stays_on_a_character_boundary() {
    let mut input = String::new();
    let mut position = 0;
    while position < 4 {
        let raw: u8 = kani::any();
        let character = match raw % 4 {
            0 => 'a',
            1 => 'é',
            2 => '€',
            _ => '😀',
        };
        input.push(character);
        position += 1;
    }
    let raw_limit: u8 = kani::any();
    let limit = usize::from(raw_limit % 9);
    let output = truncate_error_to(input.clone(), limit);
    if input.len() <= limit {
        assert!(output.len() == input.len());
        let mut index = 0;
        while index < input.len() {
            assert!(output.as_bytes()[index] == input.as_bytes()[index]);
            index += 1;
        }
    } else {
        let suffix = TRUNCATED_SUFFIX.as_bytes();
        assert!(output.len() >= suffix.len());
        let prefix_len = output.len() - suffix.len();
        assert!(prefix_len <= limit);
        let output_bytes = output.as_bytes();
        let suffix_start = output_bytes.len() - suffix.len();
        let mut index = 0;
        while index < suffix.len() {
            assert!(output_bytes[suffix_start + index] == suffix[index]);
            index += 1;
        }
        assert!(input.is_char_boundary(prefix_len));
        let input_bytes = input.as_bytes();
        let mut index = 0;
        while index < prefix_len {
            assert!(output_bytes[index] == input_bytes[index]);
            index += 1;
        }
        assert!(prefix_len == limit || !input.is_char_boundary(prefix_len + 1));
    }
}
