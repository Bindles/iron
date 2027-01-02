//! Contract-mutation tests for `hotreload-cabi`.
//!
//! Each checker accepts the real decision or its spec and must reject
//! deliberate bugs. A mutant that still passes marks a weak contract or a
//! weak checker.

use hotreload::guest::{STATUS_BAD_REQUEST, STATUS_OK, STATUS_PANIC, STATUS_STREAM_CLOSED};
use hotreload::spec::{
    self, ArtifactSignature, GenerationState, ReloadAction, StagedName, StreamOutcome,
};

type ReloadFn = fn(bool, Option<ArtifactSignature>, ArtifactSignature) -> ReloadAction;

fn reload_check(decide: ReloadFn) -> bool {
    let cases = [
        (true, Some((7, 100)), (7, 100), ReloadAction::Unchanged),
        (true, Some((7, 100)), (8, 100), ReloadAction::Swap),
        (true, Some((7, 100)), (7, 101), ReloadAction::Swap),
        (true, None, (7, 100), ReloadAction::Swap),
        (false, Some((7, 100)), (7, 100), ReloadAction::Swap),
        (false, None, (7, 100), ReloadAction::Swap),
    ];
    cases
        .iter()
        .all(|&(same_path, current, candidate, expected)| {
            decide(same_path, current, candidate) == expected
        })
}

fn mutant_always_swap(
    _same_path: bool,
    _current: Option<ArtifactSignature>,
    _candidate: ArtifactSignature,
) -> ReloadAction {
    ReloadAction::Swap
}

fn mutant_always_unchanged(
    _same_path: bool,
    _current: Option<ArtifactSignature>,
    _candidate: ArtifactSignature,
) -> ReloadAction {
    ReloadAction::Unchanged
}

fn mutant_ignores_path(
    _same_path: bool,
    current: Option<ArtifactSignature>,
    candidate: ArtifactSignature,
) -> ReloadAction {
    if current == Some(candidate) {
        ReloadAction::Unchanged
    } else {
        ReloadAction::Swap
    }
}

fn mutant_treats_unknown_as_match(
    same_path: bool,
    current: Option<ArtifactSignature>,
    candidate: ArtifactSignature,
) -> ReloadAction {
    let matches = match current {
        Some(signature) => signature == candidate,
        None => true,
    };
    if same_path && matches {
        ReloadAction::Unchanged
    } else {
        ReloadAction::Swap
    }
}

fn mutant_compares_hash_only(
    same_path: bool,
    current: Option<ArtifactSignature>,
    candidate: ArtifactSignature,
) -> ReloadAction {
    if same_path && current.is_some_and(|(hash, _)| hash == candidate.0) {
        ReloadAction::Unchanged
    } else {
        ReloadAction::Swap
    }
}

#[test]
fn reload_decision_checker_accepts_spec_and_rejects_mutants() {
    let real: ReloadFn = spec::reload_decision;
    assert!(reload_check(real));
    let mutants: [ReloadFn; 5] = [
        mutant_always_swap,
        mutant_always_unchanged,
        mutant_ignores_path,
        mutant_treats_unknown_as_match,
        mutant_compares_hash_only,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !reload_check(*mutant),
            "reload mutant {index} passed the contract checker"
        );
    }
}

type NextStateFn = fn(&GenerationState, &str, ArtifactSignature) -> (GenerationState, ReloadAction);

fn next_state_check(next: NextStateFn) -> bool {
    let state = GenerationState {
        path: "/tmp/guest.so".to_string(),
        signature: Some((7, 100)),
    };
    let (kept, action) = next(&state, "/tmp/guest.so", (7, 100));
    if action != ReloadAction::Unchanged || kept != state {
        return false;
    }
    let (path_changed, action) = next(&state, "/tmp/other.so", (7, 100));
    if action != ReloadAction::Swap
        || path_changed.path != "/tmp/other.so"
        || path_changed.signature != Some((7, 100))
    {
        return false;
    }
    let (signature_changed, action) = next(&state, "/tmp/guest.so", (8, 100));
    action == ReloadAction::Swap
        && signature_changed.path == "/tmp/guest.so"
        && signature_changed.signature == Some((8, 100))
}

fn mutant_unchanged_drops_signature(
    state: &GenerationState,
    path: &str,
    candidate: ArtifactSignature,
) -> (GenerationState, ReloadAction) {
    let (next, action) = spec::next_state(state, path, candidate);
    if action == ReloadAction::Unchanged {
        (
            GenerationState {
                path: next.path,
                signature: None,
            },
            action,
        )
    } else {
        (next, action)
    }
}

fn mutant_swap_keeps_old_signature(
    state: &GenerationState,
    path: &str,
    candidate: ArtifactSignature,
) -> (GenerationState, ReloadAction) {
    let (next, action) = spec::next_state(state, path, candidate);
    if action == ReloadAction::Swap {
        (
            GenerationState {
                path: next.path,
                signature: state.signature,
            },
            action,
        )
    } else {
        (next, action)
    }
}

fn mutant_swap_keeps_old_path(
    state: &GenerationState,
    path: &str,
    candidate: ArtifactSignature,
) -> (GenerationState, ReloadAction) {
    let (next, action) = spec::next_state(state, path, candidate);
    if action == ReloadAction::Swap {
        (
            GenerationState {
                path: state.path.clone(),
                signature: next.signature,
            },
            action,
        )
    } else {
        (next, action)
    }
}

fn mutant_swap_reports_unchanged(
    state: &GenerationState,
    path: &str,
    candidate: ArtifactSignature,
) -> (GenerationState, ReloadAction) {
    let (next, action) = spec::next_state(state, path, candidate);
    let reported = if action == ReloadAction::Swap {
        ReloadAction::Unchanged
    } else {
        action
    };
    (next, reported)
}

#[test]
fn generation_state_checker_accepts_spec_and_rejects_mutants() {
    let real: NextStateFn = spec::next_state;
    assert!(next_state_check(real));
    let mutants: [NextStateFn; 4] = [
        mutant_unchanged_drops_signature,
        mutant_swap_keeps_old_signature,
        mutant_swap_keeps_old_path,
        mutant_swap_reports_unchanged,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !next_state_check(*mutant),
            "generation state mutant {index} passed the contract checker"
        );
    }
}

type AbiFn = fn(u64, u64) -> bool;
type ProtocolFn = fn(u32, u32) -> bool;
type WarmFn = fn(i32) -> bool;

fn load_check(abi: AbiFn, protocol: ProtocolFn, warm: WarmFn) -> bool {
    let abi_cases = [
        (0x686f_745f_7265_6c01u64, 0x686f_745f_7265_6c01u64, true),
        (0x686f_745f_7265_6c01, 0x686f_745f_7265_6c02, false),
    ];
    for (host, guest, expected) in abi_cases {
        if abi(host, guest) != expected {
            return false;
        }
    }
    let protocol_cases = [
        (2u32, 0u32, false),
        (2, 1, true),
        (2, 2, true),
        (2, 3, false),
        (1, 1, true),
        (1, 2, false),
        (0, 0, false),
    ];
    for (host, guest, expected) in protocol_cases {
        if protocol(host, guest) != expected {
            return false;
        }
    }
    let warm_cases = [(0i32, true), (1, false), (-1, false)];
    for (status, expected) in warm_cases {
        if warm(status) != expected {
            return false;
        }
    }
    true
}

fn mutant_abi_inequality(host: u64, guest: u64) -> bool {
    host != guest
}

fn mutant_abi_always_true(_host: u64, _guest: u64) -> bool {
    true
}

fn mutant_protocol_ignores_minimum(host: u32, guest: u32) -> bool {
    guest <= host
}

fn mutant_protocol_rejects_minimum(host: u32, guest: u32) -> bool {
    guest > 1 && guest <= host
}

fn mutant_protocol_ignores_host(_host: u32, guest: u32) -> bool {
    guest >= 1
}

fn mutant_protocol_allows_next(host: u32, guest: u32) -> bool {
    guest >= 1 && guest <= host.saturating_add(1)
}

fn mutant_warm_refuses_zero(status: i32) -> bool {
    status != 0
}

fn mutant_warm_always_true(_status: i32) -> bool {
    true
}

#[test]
fn load_checker_accepts_spec_and_rejects_mutants() {
    assert!(load_check(
        spec::abi_matches,
        spec::protocol_supported,
        spec::warm_admits
    ));
    let mutants: [(AbiFn, ProtocolFn, WarmFn); 8] = [
        (
            mutant_abi_inequality,
            spec::protocol_supported,
            spec::warm_admits,
        ),
        (
            mutant_abi_always_true,
            spec::protocol_supported,
            spec::warm_admits,
        ),
        (
            spec::abi_matches,
            mutant_protocol_ignores_minimum,
            spec::warm_admits,
        ),
        (
            spec::abi_matches,
            mutant_protocol_rejects_minimum,
            spec::warm_admits,
        ),
        (
            spec::abi_matches,
            mutant_protocol_ignores_host,
            spec::warm_admits,
        ),
        (
            spec::abi_matches,
            mutant_protocol_allows_next,
            spec::warm_admits,
        ),
        (
            spec::abi_matches,
            spec::protocol_supported,
            mutant_warm_refuses_zero,
        ),
        (
            spec::abi_matches,
            spec::protocol_supported,
            mutant_warm_always_true,
        ),
    ];
    for (index, (abi, protocol, warm)) in mutants.into_iter().enumerate() {
        assert!(
            !load_check(abi, protocol, warm),
            "load mutant {index} passed the contract checker"
        );
    }
}

type StreamFn = fn(bool, i32) -> StreamOutcome;

fn stream_check(classify: StreamFn) -> bool {
    let cases = [
        (true, STATUS_OK, StreamOutcome::Done),
        (false, STATUS_OK, StreamOutcome::MissingHead),
        (true, STATUS_STREAM_CLOSED, StreamOutcome::Done),
        (false, STATUS_STREAM_CLOSED, StreamOutcome::Done),
        (true, STATUS_PANIC, StreamOutcome::Guest(STATUS_PANIC)),
        (
            false,
            STATUS_BAD_REQUEST,
            StreamOutcome::Guest(STATUS_BAD_REQUEST),
        ),
        (true, 99, StreamOutcome::Guest(99)),
    ];
    cases
        .iter()
        .all(|&(saw_head, status, expected)| classify(saw_head, status) == expected)
}

fn mutant_closed_is_guest(saw_head: bool, status: i32) -> StreamOutcome {
    if status == STATUS_STREAM_CLOSED {
        StreamOutcome::Guest(status)
    } else {
        spec::stream_outcome(saw_head, status)
    }
}

fn mutant_ok_is_always_done(saw_head: bool, status: i32) -> StreamOutcome {
    if status == STATUS_OK {
        StreamOutcome::Done
    } else {
        spec::stream_outcome(saw_head, status)
    }
}

fn mutant_ok_is_always_missing_head(saw_head: bool, status: i32) -> StreamOutcome {
    if status == STATUS_OK {
        StreamOutcome::MissingHead
    } else {
        spec::stream_outcome(saw_head, status)
    }
}

fn mutant_other_status_is_done(saw_head: bool, status: i32) -> StreamOutcome {
    if status != STATUS_OK && status != STATUS_STREAM_CLOSED {
        StreamOutcome::Done
    } else {
        spec::stream_outcome(saw_head, status)
    }
}

fn mutant_loses_guest_status(saw_head: bool, status: i32) -> StreamOutcome {
    match spec::stream_outcome(saw_head, status) {
        StreamOutcome::Guest(_) => StreamOutcome::Guest(0),
        other => other,
    }
}

#[test]
fn stream_checker_accepts_spec_and_rejects_mutants() {
    let real: StreamFn = spec::stream_outcome;
    assert!(stream_check(real));
    let mutants: [StreamFn; 5] = [
        mutant_closed_is_guest,
        mutant_ok_is_always_done,
        mutant_ok_is_always_missing_head,
        mutant_other_status_is_done,
        mutant_loses_guest_status,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !stream_check(*mutant),
            "stream mutant {index} passed the contract checker"
        );
    }
}

type ParseFn = fn(&str) -> Option<(u32, u128)>;

fn parse_check(parse: ParseFn) -> bool {
    let valid = [
        (
            "libhot-reload-demo_guest-1234-7-1765500000123.dll",
            (1234u32, 1_765_500_000_123u128),
        ),
        ("libguest-99-3-99", (99, 99)),
        ("guest-1-0-5.dylib", (1, 5)),
    ];
    for (name, expected) in valid {
        if parse(name) != Some(expected) {
            return false;
        }
    }
    let invalid = [
        "",
        "no-extension-here",
        "-1-0-5.dll",
        "guest-x-0-1.dll",
        "guest-1-x-1.dll",
        "guest-1-0-now.dll",
        "guest-4294967296-0-5.dll",
    ];
    invalid.iter().all(|name| parse(name).is_none())
}

fn time_token(name: &str) -> Option<(&str, &str, &str, &str)> {
    let mut fields = name.rsplit('-');
    let time_and_extension = fields.next()?;
    let counter = fields.next()?;
    let pid = fields.next()?;
    let stem = fields.next()?;
    Some((stem, pid, counter, time_and_extension))
}

fn mutant_splits_from_the_left(name: &str) -> Option<(u32, u128)> {
    let fields: Vec<&str> = name.split('-').collect();
    if fields.len() < 4 {
        return None;
    }
    let pid = fields[1].parse().ok()?;
    let time = fields[fields.len() - 1].split('.').next()?;
    Some((pid, time.parse().ok()?))
}

fn mutant_skips_counter_check(name: &str) -> Option<(u32, u128)> {
    let (stem, pid, _counter, time_and_extension) = time_token(name)?;
    if stem.is_empty() || !pid.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let time = time_and_extension
        .split_once('.')
        .map_or(time_and_extension, |(time, _)| time);
    if time.is_empty() || !time.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((pid.parse().ok()?, time.parse().ok()?))
}

fn mutant_ignores_empty_stem(name: &str) -> Option<(u32, u128)> {
    if let Some(parsed) = spec::parse_staged_name(name) {
        return Some((parsed.pid, parsed.millis));
    }
    let (stem, pid, counter, time_and_extension) = time_token(name)?;
    if !stem.is_empty()
        || counter.is_empty()
        || !counter.bytes().all(|byte| byte.is_ascii_digit())
        || !pid.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let time = time_and_extension
        .split_once('.')
        .map_or(time_and_extension, |(time, _)| time);
    Some((pid.parse().ok()?, time.parse().ok()?))
}

fn mutant_offsets_time_with_extension(name: &str) -> Option<(u32, u128)> {
    let (stem, pid, counter, time_and_extension) = time_token(name)?;
    let time = time_and_extension
        .split_once('.')
        .map_or(time_and_extension, |(time, _)| time);
    if stem.is_empty()
        || counter.is_empty()
        || !counter.bytes().all(|byte| byte.is_ascii_digit())
        || !pid.bytes().all(|byte| byte.is_ascii_digit())
        || time.is_empty()
        || !time.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let mut millis: u128 = time.parse().ok()?;
    if time_and_extension.contains('.') {
        millis = millis.saturating_add(1);
    }
    Some((pid.parse().ok()?, millis))
}

fn mutant_accepts_overflow_pid(name: &str) -> Option<(u32, u128)> {
    if let Some(parsed) = spec::parse_staged_name(name) {
        return Some((parsed.pid, parsed.millis));
    }
    let (stem, pid, counter, time_and_extension) = time_token(name)?;
    let time = time_and_extension
        .split_once('.')
        .map_or(time_and_extension, |(time, _)| time);
    if stem.is_empty()
        || counter.is_empty()
        || !counter.bytes().all(|byte| byte.is_ascii_digit())
        || !pid.bytes().all(|byte| byte.is_ascii_digit())
        || time.is_empty()
        || !time.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some((pid.parse().unwrap_or(u32::MAX), time.parse().ok()?))
}

#[test]
fn staged_name_checker_accepts_spec_and_rejects_mutants() {
    let real: ParseFn =
        |name| spec::parse_staged_name(name).map(|parsed| (parsed.pid, parsed.millis));
    assert!(parse_check(real));
    let mutants: [ParseFn; 5] = [
        mutant_splits_from_the_left,
        mutant_skips_counter_check,
        mutant_ignores_empty_stem,
        mutant_offsets_time_with_extension,
        mutant_accepts_overflow_pid,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !parse_check(*mutant),
            "staged-name mutant {index} passed the contract checker"
        );
    }
}

type SweepFn = fn(StagedName, u128, u128, u32) -> bool;

fn sweep_check(should_sweep: SweepFn) -> bool {
    let parsed = StagedName {
        pid: 7,
        millis: 1_000,
    };
    let cases = [
        (parsed, 1_999u128, 1_000u128, 8u32, false),
        (parsed, 2_000, 1_000, 8, true),
        (parsed, 2_001, 1_000, 8, true),
        (parsed, 500, 0, 8, true),
        (parsed, 500, 1, 8, false),
        (parsed, 5_000, 0, 7, false),
        (parsed, 5_000, 1_000, 7, false),
        (parsed, 2_500, 0, 8, true),
    ];
    cases
        .iter()
        .all(|&(parsed, now, threshold, own_pid, expected)| {
            should_sweep(parsed, now, threshold, own_pid) == expected
        })
}

fn mutant_sweeps_own_pid(
    parsed: StagedName,
    now_millis: u128,
    threshold_millis: u128,
    _own_pid: u32,
) -> bool {
    now_millis.saturating_sub(parsed.millis) >= threshold_millis
}

fn mutant_requires_strictly_older_age(
    parsed: StagedName,
    now_millis: u128,
    threshold_millis: u128,
    own_pid: u32,
) -> bool {
    parsed.pid != own_pid && now_millis.saturating_sub(parsed.millis) > threshold_millis
}

fn mutant_ignores_future_timestamp(
    parsed: StagedName,
    now_millis: u128,
    threshold_millis: u128,
    own_pid: u32,
) -> bool {
    parsed.pid != own_pid && now_millis.wrapping_sub(parsed.millis) >= threshold_millis
}

fn mutant_ignores_threshold(
    parsed: StagedName,
    now_millis: u128,
    _threshold_millis: u128,
    own_pid: u32,
) -> bool {
    parsed.pid != own_pid && now_millis >= parsed.millis
}

#[test]
fn sweep_checker_accepts_spec_and_rejects_mutants() {
    let real: SweepFn = spec::should_sweep;
    assert!(sweep_check(real));
    let mutants: [SweepFn; 4] = [
        mutant_sweeps_own_pid,
        mutant_requires_strictly_older_age,
        mutant_ignores_future_timestamp,
        mutant_ignores_threshold,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !sweep_check(*mutant),
            "sweep mutant {index} passed the contract checker"
        );
    }
}
