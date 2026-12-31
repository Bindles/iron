//! Executable specification views for generation loading, replacement and
//! staging decisions.
//!
//! The functions here are total, panic-free reference calculations over plain
//! values. Contracts, tests and Kani harnesses use them to state what the
//! loader, reloader, stream call and staging sweep must do without depending
//! on I/O, locks or dynamic loading.

pub use iron_rules::hotreload::{
    abi_matches, parse_staged_name, protocol_supported, reload_decision, should_sweep,
    stream_outcome, warm_admits, ArtifactSignature, ReloadAction, StagedName, StreamOutcome,
};

/// The artifact identity of the current generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationState {
    /// The artifact path the current generation was loaded from.
    pub path: String,
    /// The staged artifact signature, or `None` when the signature could not
    /// be read.
    pub signature: Option<ArtifactSignature>,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::{STATUS_OK, STATUS_STREAM_CLOSED};
    use crate::protocol::MIN_PROTOCOL_VERSION;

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
