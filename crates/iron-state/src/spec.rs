//! Executable specification views for [`crate`] state machines.
//!
//! The functions here are total, panic-free reference checks over plain-data
//! views. Contracts, tests and Kani harnesses use them to state what a
//! [`Machine`] must do without depending on its storage.

use crate::Machine;

/// A plain-data copy of one completed transition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step<S, E> {
    /// The state before the transition.
    pub from: S,
    /// The state after the transition.
    pub to: S,
    /// The event that caused the transition.
    pub event: E,
    /// The 1-based sequence number.
    pub sequence: u64,
}

/// A plain-data view of a [`Machine`] at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineView<S, E> {
    /// The current state.
    pub state: S,
    /// The kept history, oldest first.
    pub history: Vec<Step<S, E>>,
    /// The positive history limit.
    pub history_limit: usize,
}

/// Capture the logical state of `machine`.
pub fn view<S: Clone, E: Clone>(machine: &Machine<S, E>) -> MachineView<S, E> {
    MachineView {
        state: machine.state().clone(),
        history: machine
            .history()
            .map(|record| Step {
                from: record.from.clone(),
                to: record.to.clone(),
                event: record.event.clone(),
                sequence: record.sequence,
            })
            .collect(),
        history_limit: machine.history_limit(),
    }
}

/// Whether the kept history respects the positive limit.
pub fn history_is_bounded<S, E>(view: &MachineView<S, E>) -> bool {
    iron_rules::state::history_is_bounded(view.history_limit, view.history.len())
}

/// Whether consecutive steps form a chain that ends at the current state.
pub fn history_forms_a_chain<S: PartialEq, E>(view: &MachineView<S, E>) -> bool {
    let Some(first) = view.history.first() else {
        return true;
    };
    let mut current = &first.to;
    for step in view.history.iter().skip(1) {
        if step.from != *current {
            return false;
        }
        current = &step.to;
    }
    *current == view.state
}

/// Whether history sequence numbers are non-zero and strictly increasing.
pub fn sequences_are_increasing<S, E>(view: &MachineView<S, E>) -> bool {
    let mut previous = 0u64;
    for step in &view.history {
        if !iron_rules::state::sequence_increases(previous, step.sequence) {
            return false;
        }
        previous = step.sequence;
    }
    true
}

/// The next sequence number expected given the kept history.
pub fn next_sequence<S, E>(view: &MachineView<S, E>) -> u64 {
    iron_rules::state::next_sequence(view.history.last().map(|step| step.sequence))
}

/// Whether `after` is exactly the state of a refused event: the same state and
/// the same history as `before`.
pub fn stutters<S: PartialEq, E: PartialEq>(
    before: &MachineView<S, E>,
    after: &MachineView<S, E>,
) -> bool {
    before.state == after.state && before.history == after.history
}

/// Whether `after` is the result of one accepted transition by `event` from
/// `before` into `target`.
pub fn accepted_transition<S: PartialEq + Clone, E: PartialEq + Clone>(
    before: &MachineView<S, E>,
    after: &MachineView<S, E>,
    event: &E,
    target: &S,
) -> bool {
    if after.state != *target {
        return false;
    }
    let Some(last) = after.history.last() else {
        return false;
    };
    if last.from != before.state || last.to != *target || last.event != *event {
        return false;
    }
    if last.sequence != next_sequence(before) {
        return false;
    }
    if !history_is_bounded(after)
        || !history_forms_a_chain(after)
        || !sequences_are_increasing(after)
    {
        return false;
    }
    let mut expected = before.history.clone();
    expected.push(last.clone());
    let overflow = expected.len().saturating_sub(after.history_limit);
    expected.drain(0..overflow);
    expected == after.history
}
