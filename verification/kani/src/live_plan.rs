//! Bounded Kani proofs for the pure hot-reload plan kernel.
//!
//! These harnesses cover loop-free status transitions, the client decision
//! table and a small bounded truncation input. Host locks, subscribers, the
//! browser DOM, the network and CSP handling stay outside Kani.

use hotreload_plan::{
    client_step, step, truncate_error_to, ClientAction, ClientState, ClientStatus, Mode, Status,
    Transition, TRUNCATED_SUFFIX,
};

fn any_mode() -> Mode {
    if kani::any() {
        Mode::Styles
    } else {
        Mode::Reload
    }
}

fn any_optional_u64() -> Option<u64> {
    if kani::any() {
        Some(kani::any())
    } else {
        None
    }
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
    assert!(out.status.runtime_error == before.runtime_error);
    assert!(out.status.last_build_ms == before.last_build_ms);
    assert!(out.status.mode == before.mode);
}

#[kani::proof]
fn success_advances_generation_and_clears_errors() {
    let before = any_status();
    let last_build_ms: u64 = kani::any();
    let out = step(&before, Transition::Success { last_build_ms });
    assert!(out.applied);
    assert!(out.status.generation == before.generation.saturating_add(1));
    assert!(!out.status.building);
    assert!(out.status.error.is_none());
    assert!(out.status.runtime_error.is_none());
    assert!(out.status.mode == Mode::Reload);
    assert!(out.status.last_build_ms == Some(last_build_ms));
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
    assert!(!out.status.building);
    assert!(out.status.error.as_deref() == Some("build error"));
    assert!(out.status.runtime_error == before.runtime_error);
    assert!(out.status.mode == before.mode);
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
    assert!(out.status.building == before.building);
    assert!(out.status.error == before.error);
    assert!(out.status.mode == before.mode);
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
        assert!(out.status.mode == Mode::Reload);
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
        assert!(out.status.mode == Mode::Styles);
        assert!(!out.status.building);
        assert!(out.status.error == before.error);
        assert!(out.status.runtime_error == before.runtime_error);
        assert!(out.status.last_build_ms == before.last_build_ms);
    }
}

#[kani::proof]
fn client_step_follows_the_decision_order() {
    let seen = any_optional_u64();
    let generation: u64 = kani::any();
    let building: bool = kani::any();
    let has_error: bool = kani::any();
    let has_runtime_error: bool = kani::any();
    let styles_swappable: bool = kani::any();
    let last_build_ms = any_optional_u64();
    let status = ClientStatus {
        generation,
        building,
        has_error,
        has_runtime_error,
        last_build_ms,
        mode: any_mode(),
    };
    let out = client_step(ClientState { seen }, Some(&status), styles_swappable);
    if has_error {
        assert!(out.action == ClientAction::ShowBuildError);
        assert!(out.seen == seen.or(Some(generation)));
    } else if seen.is_some() && seen != Some(generation) {
        assert!(out.seen == Some(generation));
        if status.mode == Mode::Styles && styles_swappable {
            assert!(out.action == ClientAction::SwapStyles { generation });
        } else {
            assert!(out.action == ClientAction::SwapDocument { generation });
        }
    } else {
        assert!(out.seen == Some(generation));
        if has_runtime_error {
            assert!(out.action == ClientAction::ShowRuntimeError);
        } else if building {
            assert!(out.action == ClientAction::ShowBuilding { last_build_ms });
        } else {
            assert!(out.action == ClientAction::Clear);
        }
    }
}

#[kani::proof]
fn client_step_without_status_keeps_seen() {
    let seen = any_optional_u64();
    let styles_swappable: bool = kani::any();
    let out = client_step(ClientState { seen }, None, styles_swappable);
    assert!(out.seen == seen);
    assert!(out.action == ClientAction::Ignore);
}

/// The input is limited to four characters from 1-, 2-, 3- and 4-byte UTF-8
/// sequences, and the limit to 0..=8 bytes, so the proof stays bounded and
/// still covers cuts inside every character width.
#[kani::proof]
#[kani::unwind(24)]
fn truncate_error_to_stays_on_a_character_boundary() {
    let mut input = String::new();
    for _ in 0..4 {
        let raw: u8 = kani::any();
        let character = match raw % 4 {
            0 => 'a',
            1 => 'é',
            2 => '€',
            _ => '😀',
        };
        input.push(character);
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
