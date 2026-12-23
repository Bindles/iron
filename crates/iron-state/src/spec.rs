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

/// A single rule in a pure rule table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule<S, E> {
    /// The state the rule starts from.
    pub from: S,
    /// The event the rule handles.
    pub event: E,
    /// The state the rule moves to.
    pub to: S,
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

/// The first registered rule for `state` and `event`.
///
/// Registration refuses a duplicate, so the first rule is the only one for a
/// state and event pair.
pub fn first_target<'a, S: PartialEq, E: PartialEq>(
    rules: &'a [Rule<S, E>],
    state: &S,
    event: &E,
) -> Option<&'a S> {
    rules
        .iter()
        .find(|rule| rule.from == *state && rule.event == *event)
        .map(|rule| &rule.to)
}

/// Whether the kept history respects the positive limit.
pub fn history_is_bounded<S, E>(view: &MachineView<S, E>) -> bool {
    view.history_limit >= 1 && view.history.len() <= view.history_limit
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
        if step.sequence == 0 || step.sequence <= previous {
            return false;
        }
        previous = step.sequence;
    }
    true
}

/// The next sequence number expected given the kept history.
pub fn next_sequence<S, E>(view: &MachineView<S, E>) -> u64 {
    view.history
        .last()
        .map(|step| step.sequence.saturating_add(1))
        .unwrap_or(1)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    #[test]
    fn a_scripted_run_satisfies_every_view_predicate() {
        let mut machine = Machine::new(0u8);
        machine.add_transition(0, 1u8, 1).unwrap();
        machine.add_transition(1, 1u8, 2).unwrap();
        let mut before = view(&machine);
        for target in 1..=2u8 {
            machine.trigger(1).unwrap();
            let after = view(&machine);
            assert!(accepted_transition(&before, &after, &1, &target));
            assert!(history_is_bounded(&after));
            assert!(history_forms_a_chain(&after));
            assert!(sequences_are_increasing(&after));
            before = after;
        }
        assert_eq!(before.history.len(), 2);
        assert_eq!(next_sequence(&before), 3);
    }

    #[test]
    fn refused_events_stutter() {
        let machine = Machine::<u8, u8>::new(0);
        let before = view(&machine);
        let mut other = Machine::<u8, u8>::new(0);
        assert_eq!(other.trigger(1), Err(Error::NoTransition { event: 1 }));
        let after = view(&other);
        assert!(stutters(&before, &after));
        other.add_guarded_transition(0, 1, 2, |_| false).unwrap();
        assert_eq!(other.trigger(1), Err(Error::GuardRejected { event: 1 }));
        assert!(stutters(&view(&other), &before));
    }

    #[test]
    fn the_first_registered_rule_wins() {
        let rules = [
            Rule {
                from: 0u8,
                event: 1u8,
                to: 2u8,
            },
            Rule {
                from: 0u8,
                event: 1u8,
                to: 3u8,
            },
        ];
        assert_eq!(first_target(&rules, &0, &1), Some(&2));
        assert_eq!(first_target(&rules, &0, &2), None);
    }

    #[test]
    fn limit_drops_the_oldest_step_but_keeps_the_chain() {
        let mut machine = Machine::with_history_limit(0u8, 2).unwrap();
        machine.add_transition(0, 1u8, 1).unwrap();
        machine.add_transition(1, 1u8, 2).unwrap();
        machine.add_transition(2, 1u8, 3).unwrap();
        let mut before = view(&machine);
        for target in 1..=3u8 {
            machine.trigger(1).unwrap();
            let after = view(&machine);
            assert!(accepted_transition(&before, &after, &1, &target));
            before = after;
        }
        assert_eq!(before.history.len(), 2);
        assert_eq!(before.history[0].sequence, 2);
        assert_eq!(before.history[1].sequence, 3);
        assert_eq!(before.state, 3);
    }
}
