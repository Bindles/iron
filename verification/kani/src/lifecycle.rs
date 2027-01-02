//! Bounded Kani proofs for `hotreload-cabi`'s pure generation decisions and
//! life-cycle model.
//!
//! Dynamic loading, staging I/O and the watcher stay in unit and
//! contract-mutation tests. These harnesses cover the total decision rules
//! that the loader, stream call, reloader and staging sweep call, and the
//! finite reload life-cycle state machine in `hotreload::lifecycle`.

use hotreload::guest::{STATUS_OK, STATUS_STREAM_CLOSED};
use hotreload::lifecycle::{
    Event as LifecycleEvent, Generation as LifecycleGeneration, GenerationState as LifecycleState,
    Lifecycle, GENERATION_SLOTS, MAX_VERSION, REQUEST_SLOTS,
};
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

fn any_lifecycle_state() -> LifecycleState {
    match kani::any::<u8>() % 6 {
        0 => LifecycleState::Loading,
        1 => LifecycleState::Ready,
        2 => LifecycleState::Current,
        3 => LifecycleState::Draining,
        4 => LifecycleState::Unloaded,
        _ => LifecycleState::Bad,
    }
}

fn any_lifecycle_generation() -> LifecycleGeneration {
    LifecycleGeneration {
        state: any_lifecycle_state(),
        version: kani::any::<u8>() % (MAX_VERSION + 1),
    }
}

fn any_optional_generation() -> Option<u8> {
    if kani::any::<bool>() {
        Some(kani::any::<u8>() % (GENERATION_SLOTS as u8 + 1))
    } else {
        None
    }
}

fn any_lifecycle() -> Lifecycle {
    let mut generations = [LifecycleGeneration {
        state: LifecycleState::Unloaded,
        version: 0,
    }; GENERATION_SLOTS];
    let mut index = 0usize;
    while index < GENERATION_SLOTS {
        generations[index] = any_lifecycle_generation();
        index += 1;
    }
    let mut requests = [None; REQUEST_SLOTS];
    let mut request_index = 0usize;
    while request_index < REQUEST_SLOTS {
        if kani::any::<bool>() {
            requests[request_index] = Some(kani::any::<u8>() % (GENERATION_SLOTS as u8 + 1));
        }
        request_index += 1;
    }
    Lifecycle {
        generations,
        current: any_optional_generation(),
        pending: any_optional_generation(),
        previous_good: any_optional_generation(),
        requests,
    }
}

fn any_lifecycle_event() -> LifecycleEvent {
    let choice: u8 = kani::any();
    let arg = kani::any::<u8>() % 4;
    match choice % 9 {
        0 => LifecycleEvent::LoadStart,
        1 => LifecycleEvent::LoadOk,
        2 => LifecycleEvent::LoadFail,
        3 => LifecycleEvent::Swap,
        4 => LifecycleEvent::RequestBegin,
        5 => LifecycleEvent::RequestEnd { slot: arg },
        6 => LifecycleEvent::Cancel,
        7 => LifecycleEvent::Rollback,
        _ => LifecycleEvent::Unload { generation: arg },
    }
}

fn lifecycle_slot(generation: u8) -> Option<usize> {
    let index = usize::from(generation);
    (index < GENERATION_SLOTS).then_some(index)
}

/// The life-cycle invariants hold initially and are preserved by every valid
/// transition, including the rule that a request keeps its generation.
#[kani::proof]
#[kani::unwind(8)]
fn reload_lifecycle_invariants_are_inductive() {
    assert!(Lifecycle::new().invariant());
    let before = any_lifecycle();
    kani::assume(before.invariant());
    let event = any_lifecycle_event();
    if let Some(after) = before.step(event) {
        assert!(after.invariant());
        let mut slot = 0usize;
        while slot < REQUEST_SLOTS {
            match (before.requests[slot], after.requests[slot]) {
                (Some(old), Some(new)) => assert_eq!(old, new),
                (Some(_), None) => {
                    assert!(matches!(
                        event,
                        LifecycleEvent::RequestEnd { slot: event_slot }
                            if usize::from(event_slot) == slot
                    ));
                }
                (None, Some(new)) => {
                    assert!(matches!(event, LifecycleEvent::RequestBegin));
                    assert_eq!(before.current, Some(new));
                    assert_eq!(after.current, before.current);
                }
                (None, None) => {}
            }
            slot += 1;
        }
    }
}

/// A generation with request pins never moves to `Unloaded`, and an unload
/// request for a pinned generation is rejected.
#[kani::proof]
#[kani::unwind(8)]
fn reload_lifecycle_never_unloads_a_held_generation() {
    let before = any_lifecycle();
    kani::assume(before.invariant());
    let generation = kani::any::<u8>() % (GENERATION_SLOTS as u8);
    let unload = LifecycleEvent::Unload { generation };
    if before.pins(generation) > 0 {
        assert!(before.step(unload).is_none());
    }
    if let Some(after) = before.step(unload) {
        assert_eq!(before.pins(generation), 0);
        assert_eq!(
            after.generation(generation).map(|slot| slot.state),
            Some(LifecycleState::Unloaded)
        );
    }

    let event = any_lifecycle_event();
    if let Some(after) = before.step(event) {
        let mut held = 0u8;
        while held < GENERATION_SLOTS as u8 {
            if before.pins(held) > 0 {
                assert_ne!(
                    after.generation(held).map(|slot| slot.state),
                    Some(LifecycleState::Unloaded)
                );
            }
            held += 1;
        }
    }
}

/// A failed load clears the pending candidate and leaves the current
/// generation, its slot and the active requests unchanged.
#[kani::proof]
#[kani::unwind(8)]
fn reload_lifecycle_failed_load_keeps_current_generation() {
    let before = any_lifecycle();
    kani::assume(before.invariant());
    if let Some(after) = before.step(LifecycleEvent::LoadFail) {
        assert_eq!(after.current, before.current);
        if let Some(current) = before.current {
            assert_eq!(
                after.generation(current).copied(),
                before.generation(current).copied()
            );
            assert_eq!(
                after.generation(current).map(|slot| slot.state),
                Some(LifecycleState::Current)
            );
        }
        assert_eq!(after.pending, None);
        assert_eq!(after.requests, before.requests);
        assert!(after.invariant());
    }
}

/// A swap is one state transition: the ready pending generation becomes
/// `Current`, the old current becomes `Draining`, and the pins do not move.
/// An older or equal candidate is rejected.
#[kani::proof]
#[kani::unwind(8)]
fn reload_lifecycle_swap_is_atomic() {
    let before = any_lifecycle();
    kani::assume(before.invariant());
    let Some(after) = before.step(LifecycleEvent::Swap) else {
        return;
    };
    let Some(old) = before.current else {
        return;
    };
    let Some(new) = before.pending else {
        return;
    };
    let Some(old_index) = lifecycle_slot(old) else {
        return;
    };
    let Some(new_index) = lifecycle_slot(new) else {
        return;
    };
    assert_ne!(old, new);
    assert_eq!(after.current, Some(new));
    assert_eq!(after.pending, None);
    assert_eq!(after.previous_good, Some(old));
    assert_eq!(after.generations[new_index].state, LifecycleState::Current);
    assert_eq!(after.generations[old_index].state, LifecycleState::Draining);
    assert!(after.generations[new_index].version > before.generations[old_index].version);
    assert_eq!(after.requests, before.requests);

    let mut current_count = 0u8;
    let mut index = 0usize;
    while index < GENERATION_SLOTS {
        if after.generations[index].state == LifecycleState::Current {
            current_count += 1;
        }
        index += 1;
    }
    assert_eq!(current_count, 1);
    assert!(after.invariant());

    let mut stale = before;
    stale.generations[new_index].version = before.generations[old_index].version;
    assert!(stale.step(LifecycleEvent::Swap).is_none());
}

/// Every existing request pin keeps the same generation across arbitrary
/// transitions; only `RequestEnd` releases a pin and only `RequestBegin` adds
/// one (pinned to the current generation).
#[kani::proof]
#[kani::unwind(8)]
fn reload_lifecycle_requests_keep_their_generation() {
    let before = any_lifecycle();
    kani::assume(before.invariant());
    let event = any_lifecycle_event();
    let Some(after) = before.step(event) else {
        return;
    };
    let mut slot = 0usize;
    while slot < REQUEST_SLOTS {
        match (before.requests[slot], after.requests[slot]) {
            (Some(old), Some(new)) => assert_eq!(old, new),
            (Some(_), None) => {
                assert!(matches!(
                    event,
                    LifecycleEvent::RequestEnd { slot: event_slot }
                        if usize::from(event_slot) == slot
                ));
            }
            (None, Some(new)) => {
                assert!(matches!(event, LifecycleEvent::RequestBegin));
                assert_eq!(Some(new), before.current);
            }
            (None, None) => {}
        }
        slot += 1;
    }
}
