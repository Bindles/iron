//! Bounded Kani proofs for `hotreload-cabi`'s pure generation decisions.
//!
//! Dynamic loading, staging I/O and the watcher stay in unit and
//! contract-mutation tests. These harnesses cover the total decision rules
//! that the loader, stream call, reloader and staging sweep call.

use hotreload::guest::{STATUS_OK, STATUS_STREAM_CLOSED};
use hotreload::protocol::MIN_PROTOCOL_VERSION;
use hotreload::spec::{self, ReloadAction, StagedName, StreamOutcome};

/// A reload skips loading only for the same path with a known equal signature;
/// every other candidate swaps.
#[kani::proof]
fn reload_decision_swaps_unless_path_and_signature_match() {
    let same_path: bool = kani::any();
    let has_signature: bool = kani::any();
    let current_hash: u64 = kani::any();
    let current_len: u64 = kani::any();
    let hash: u64 = kani::any();
    let len: u64 = kani::any();
    let current = if has_signature {
        Some((current_hash, current_len))
    } else {
        None
    };
    let candidate = (hash, len);
    match spec::reload_decision(same_path, current, candidate) {
        ReloadAction::Unchanged => {
            assert!(same_path);
            assert_eq!(current, Some(candidate));
        }
        ReloadAction::Swap => {
            assert!(!same_path || current != Some(candidate));
        }
    }
}

/// ABI equality is exact, a protocol is accepted only inside the inclusive
/// range and the warm hook admits only status zero.
#[kani::proof]
fn load_predicates_accept_exact_matches_and_supported_versions() {
    let host_abi: u64 = kani::any();
    let guest_abi: u64 = kani::any();
    if host_abi == guest_abi {
        assert!(spec::abi_matches(host_abi, guest_abi));
    }
    if spec::abi_matches(host_abi, guest_abi) {
        assert_eq!(host_abi, guest_abi);
    }

    let host: u32 = kani::any();
    let guest: u32 = kani::any();
    if spec::protocol_supported(host, guest) {
        assert!(guest >= MIN_PROTOCOL_VERSION);
        assert!(guest <= host);
    } else {
        assert!(guest < MIN_PROTOCOL_VERSION || guest > host);
    }

    let status: i32 = kani::any();
    if status == 0 {
        assert!(spec::warm_admits(status));
    } else {
        assert!(!spec::warm_admits(status));
    }
}

/// The stream result is `Done` for a head or a closed receiver, asks for a
/// head when the worker succeeds without one, and keeps every other status.
#[kani::proof]
fn stream_outcome_classifies_head_and_status() {
    let saw_head: bool = kani::any();
    let status: i32 = kani::any();
    match spec::stream_outcome(saw_head, status) {
        StreamOutcome::Done => {
            assert!(status == STATUS_STREAM_CLOSED || (status == STATUS_OK && saw_head));
        }
        StreamOutcome::MissingHead => {
            assert_eq!(status, STATUS_OK);
            assert!(!saw_head);
        }
        StreamOutcome::Guest(code) => {
            assert_ne!(code, STATUS_OK);
            assert_ne!(code, STATUS_STREAM_CLOSED);
        }
    }
}

/// Only another process's stale file is removed; the exact threshold counts as
/// stale and a future timestamp has age zero.
#[kani::proof]
fn sweep_decision_needs_another_pid_and_the_age_threshold() {
    let parsed = StagedName {
        pid: kani::any(),
        millis: kani::any(),
    };
    let now: u128 = kani::any();
    let threshold: u128 = kani::any();
    let own_pid: u32 = kani::any();
    if parsed.pid == own_pid {
        assert!(!spec::should_sweep(parsed, now, threshold, own_pid));
    }
    if now.saturating_sub(parsed.millis) < threshold {
        assert!(!spec::should_sweep(parsed, now, threshold, own_pid));
    }
    if parsed.pid != own_pid && now.saturating_sub(parsed.millis) >= threshold {
        assert!(spec::should_sweep(parsed, now, threshold, own_pid));
    }
}
