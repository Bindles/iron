//! Executable specification views for generation loading, replacement and
//! staging decisions.
//!
//! The functions here are total, panic-free reference calculations over plain
//! values. Contracts, tests and Kani harnesses use them to state what the
//! loader, reloader, stream call and staging sweep must do without depending
//! on I/O, locks or dynamic loading.

use crate::guest::{STATUS_OK, STATUS_STREAM_CLOSED};
use crate::protocol::MIN_PROTOCOL_VERSION;

/// The content hash and byte length of a staged artifact.
///
/// The pair is the guard for the unchanged-generation skip.
pub type ArtifactSignature = (u64, u64);

/// Whether a worker's ABI magic matches the host's magic.
pub fn abi_matches(host: u64, guest: u64) -> bool {
    host == guest
}

/// Whether `guest` is a protocol version the host at `host` supports.
///
/// The accepted range is inclusive: [`MIN_PROTOCOL_VERSION`] through `host`.
pub fn protocol_supported(host: u32, guest: u32) -> bool {
    guest >= MIN_PROTOCOL_VERSION && guest <= host
}

/// Whether an optional warm hook admitted the generation.
///
/// Status zero is ready; every other value is a refusal.
pub fn warm_admits(status: i32) -> bool {
    status == 0
}

/// The artifact identity of the current generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationState {
    /// The artifact path the current generation was loaded from.
    pub path: String,
    /// The staged artifact signature, or `None` when the signature could not
    /// be read.
    pub signature: Option<ArtifactSignature>,
}

/// What a validated reload candidate does to the current generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReloadAction {
    /// The path and known signature match: keep the current generation.
    Unchanged,
    /// The path differs, or the signature differs or is unknown: load and swap.
    Swap,
}

/// The reload decision for a candidate artifact.
///
/// `same_path` says whether the candidate path equals the recorded path;
/// `current` is the recorded signature and `candidate` is the signature read
/// from the staged candidate bytes.
pub fn reload_decision(
    same_path: bool,
    current: Option<ArtifactSignature>,
    candidate: ArtifactSignature,
) -> ReloadAction {
    if same_path && current == Some(candidate) {
        ReloadAction::Unchanged
    } else {
        ReloadAction::Swap
    }
}

/// The generation state after a validated reload candidate.
///
/// `Unchanged` keeps the state; `Swap` records the candidate path and
/// signature.
pub fn next_state(
    state: &GenerationState,
    path: &str,
    candidate: ArtifactSignature,
) -> (GenerationState, ReloadAction) {
    let action = reload_decision(state.path == path, state.signature, candidate);
    match action {
        ReloadAction::Unchanged => (state.clone(), action),
        ReloadAction::Swap => (
            GenerationState {
                path: path.to_owned(),
                signature: Some(candidate),
            },
            action,
        ),
    }
}

/// The host's decision after a streaming worker call returns, when the emit
/// callback did not already fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamOutcome {
    /// The stream ended normally: a head was sent, or the receiver closed.
    Done,
    /// The worker reported success before sending a head.
    MissingHead,
    /// The worker returned a non-zero status other than stream closed.
    Guest(i32),
}

/// Classify a streaming worker's return status.
pub fn stream_outcome(saw_head: bool, status: i32) -> StreamOutcome {
    match status {
        STATUS_OK if saw_head => StreamOutcome::Done,
        STATUS_OK => StreamOutcome::MissingHead,
        STATUS_STREAM_CLOSED => StreamOutcome::Done,
        other => StreamOutcome::Guest(other),
    }
}

/// The fields the staging sweep reads from a staged file name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagedName {
    /// The process id that staged the file.
    pub pid: u32,
    /// The staging time, in Unix milliseconds.
    pub millis: u128,
}

/// Parse `{stem}-{pid}-{counter}-{unix_millis}{.ext}` from the right.
///
/// The stem may itself contain hyphens, so only the last three fields are
/// positional. A name that does not fit the pattern is not a staged file.
pub fn parse_staged_name(name: &str) -> Option<StagedName> {
    let mut fields = name.rsplit('-');
    let time_and_extension = fields.next()?;
    let counter = fields.next()?;
    let pid = fields.next()?;
    let stem = fields.next()?;
    if stem.is_empty()
        || fields.next().is_some_and(|rest| rest.is_empty())
        || !counter.bytes().all(|byte| byte.is_ascii_digit())
        || !pid.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let time = time_and_extension
        .split_once('.')
        .map_or(time_and_extension, |(time, _)| time);
    if time.is_empty() || !time.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(StagedName {
        pid: pid.parse().ok()?,
        millis: time.parse().ok()?,
    })
}

/// Whether a well-formed staged file is stale and safe for this process to
/// remove.
///
/// The file must belong to another process and its age must be at least
/// `threshold_millis`. A timestamp in the future has age zero.
pub fn should_sweep(
    parsed: StagedName,
    now_millis: u128,
    threshold_millis: u128,
    own_pid: u32,
) -> bool {
    parsed.pid != own_pid && now_millis.saturating_sub(parsed.millis) >= threshold_millis
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reload_decision_keeps_only_an_equal_path_and_known_signature() {
        assert_eq!(
            reload_decision(true, Some((7, 100)), (7, 100)),
            ReloadAction::Unchanged
        );
        assert_eq!(
            reload_decision(true, Some((7, 100)), (8, 100)),
            ReloadAction::Swap
        );
        assert_eq!(
            reload_decision(true, Some((7, 100)), (7, 101)),
            ReloadAction::Swap
        );
        assert_eq!(reload_decision(true, None, (7, 100)), ReloadAction::Swap);
        assert_eq!(
            reload_decision(false, Some((7, 100)), (7, 100)),
            ReloadAction::Swap
        );
    }

    #[test]
    fn next_state_keeps_unchanged_and_records_a_swap() {
        let state = GenerationState {
            path: "/tmp/guest.so".to_string(),
            signature: Some((7, 100)),
        };
        assert_eq!(
            next_state(&state, "/tmp/guest.so", (7, 100)),
            (state.clone(), ReloadAction::Unchanged)
        );
        let (swapped, action) = next_state(&state, "/tmp/other.so", (7, 100));
        assert_eq!(action, ReloadAction::Swap);
        assert_eq!(swapped.path, "/tmp/other.so");
        assert_eq!(swapped.signature, Some((7, 100)));
    }

    #[test]
    fn load_predicates_bound_the_accepted_worker() {
        assert!(abi_matches(0xabc, 0xabc));
        assert!(!abi_matches(0xabc, 0xabd));
        assert!(!protocol_supported(2, 0));
        assert!(protocol_supported(2, MIN_PROTOCOL_VERSION));
        assert!(protocol_supported(2, 2));
        assert!(!protocol_supported(2, 3));
        assert!(warm_admits(0));
        assert!(!warm_admits(1));
        assert!(!warm_admits(-1));
    }

    #[test]
    fn stream_outcome_follows_status_and_head() {
        assert_eq!(stream_outcome(true, STATUS_OK), StreamOutcome::Done);
        assert_eq!(stream_outcome(false, STATUS_OK), StreamOutcome::MissingHead);
        assert_eq!(
            stream_outcome(false, STATUS_STREAM_CLOSED),
            StreamOutcome::Done
        );
        assert_eq!(
            stream_outcome(true, STATUS_STREAM_CLOSED),
            StreamOutcome::Done
        );
        assert_eq!(stream_outcome(true, 2), StreamOutcome::Guest(2));
    }

    #[test]
    fn parse_staged_name_reads_fields_from_the_right() {
        assert_eq!(
            parse_staged_name("libhot-reload-demo_guest-1234-7-1765500000123.dll"),
            Some(StagedName {
                pid: 1234,
                millis: 1_765_500_000_123
            })
        );
        assert_eq!(
            parse_staged_name("libguest-99-3-99"),
            Some(StagedName {
                pid: 99,
                millis: 99
            })
        );
        for invalid in [
            "",
            "no-extension-here",
            "-1-0-5.dll",
            "guest-x-0-1.dll",
            "guest-1-x-1.dll",
            "guest-1-0-now.dll",
            "guest-4294967296-0-5.dll",
        ] {
            assert_eq!(parse_staged_name(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn should_sweep_requires_another_pid_and_an_old_enough_timestamp() {
        let parsed = StagedName {
            pid: 7,
            millis: 1_000,
        };
        assert!(!should_sweep(parsed, 1_999, 1_000, 8));
        assert!(should_sweep(parsed, 2_000, 1_000, 8));
        assert!(should_sweep(parsed, 500, 0, 8));
        assert!(!should_sweep(parsed, 500, 1, 8));
        assert!(!should_sweep(parsed, 5_000, 1_000, 7));
    }
}
