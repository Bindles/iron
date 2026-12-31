//! Pure state-machine history and sequence rules.

/// Whether a kept history respects a positive limit.
pub fn history_is_bounded(history_limit: usize, history_len: usize) -> bool {
    history_limit >= 1 && history_len <= history_limit
}

/// Whether a sequence number is non-zero and strictly after `previous`.
///
/// A zero `previous` is the initial sequence: the first accepted sequence must
/// be at least one.
pub fn sequence_increases(previous: u64, sequence: u64) -> bool {
    sequence != 0 && sequence > previous
}

/// The next sequence number expected given the last kept sequence.
pub fn next_sequence(last: Option<u64>) -> u64 {
    match last {
        Some(sequence) => sequence.saturating_add(1),
        None => 1,
    }
}
