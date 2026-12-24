//! Contract-mutation tests for `iron-state`.
//!
//! Each checker accepts the real machine and must reject deliberately broken
//! traces. A mutant that still passes marks a weak contract or a weak checker.

use iron_state::{spec, Error, Machine};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Draft,
    Review,
    Published,
    Archived,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Event {
    Submit,
    Approve,
    Archive,
}

fn script() -> Machine<State, Event> {
    let mut machine = Machine::new(State::Draft);
    machine
        .add_transition(State::Draft, Event::Submit, State::Review)
        .unwrap();
    machine
        .add_transition(State::Review, Event::Approve, State::Published)
        .unwrap();
    machine
        .add_transition(State::Published, Event::Archive, State::Archived)
        .unwrap();
    machine
}

#[test]
fn accepted_transition_checker_rejects_mutated_traces() {
    let mut machine = script();
    machine.trigger(Event::Submit).unwrap();
    let before = spec::view(&machine);
    let target = machine.trigger(Event::Approve).unwrap();
    assert_eq!(*target, State::Published);
    let after = spec::view(&machine);
    assert!(spec::accepted_transition(
        &before,
        &after,
        &Event::Approve,
        &State::Published
    ));

    let mut wrong_state = after.clone();
    wrong_state.state = State::Archived;
    assert!(!spec::accepted_transition(
        &before,
        &wrong_state,
        &Event::Approve,
        &State::Published
    ));
    assert!(!spec::history_forms_a_chain(&wrong_state));

    let mut wrong_event = after.clone();
    if let Some(last) = wrong_event.history.last_mut() {
        last.event = Event::Submit;
    }
    assert!(!spec::accepted_transition(
        &before,
        &wrong_event,
        &Event::Approve,
        &State::Published
    ));

    let mut wrong_sequence = after.clone();
    if let Some(last) = wrong_sequence.history.last_mut() {
        last.sequence = 1;
    }
    assert!(!spec::accepted_transition(
        &before,
        &wrong_sequence,
        &Event::Approve,
        &State::Published
    ));
    assert!(!spec::sequences_are_increasing(&wrong_sequence));

    let mut zero_sequence = after.clone();
    if let Some(first) = zero_sequence.history.first_mut() {
        first.sequence = 0;
    }
    assert!(!spec::accepted_transition(
        &before,
        &zero_sequence,
        &Event::Approve,
        &State::Published
    ));
    assert!(!spec::sequences_are_increasing(&zero_sequence));

    let mut missing_record = after.clone();
    missing_record.history.clear();
    assert!(!spec::accepted_transition(
        &before,
        &missing_record,
        &Event::Approve,
        &State::Published
    ));

    let mut wrong_start = after.clone();
    if let Some(last) = wrong_start.history.last_mut() {
        last.from = State::Archived;
    }
    assert!(!spec::accepted_transition(
        &before,
        &wrong_start,
        &Event::Approve,
        &State::Published
    ));
}

#[test]
fn guard_outcomes_stutter_or_accept() {
    let mut rejecting = Machine::new(2u8);
    rejecting
        .add_guarded_transition(2, 1u8, 3, |_| false)
        .unwrap();
    let before = spec::view(&rejecting);
    assert!(!rejecting.can(&1));
    assert_eq!(rejecting.trigger(1), Err(Error::GuardRejected { event: 1 }));
    let after = spec::view(&rejecting);
    assert!(spec::stutters(&before, &after));
    assert_eq!(*rejecting.state(), 2);

    let mut accepting = Machine::new(2u8);
    accepting
        .add_guarded_transition(2, 1u8, 3, |state| *state >= 2)
        .unwrap();
    let before = spec::view(&accepting);
    assert!(accepting.can(&1));
    assert_eq!(*accepting.trigger(1).unwrap(), 3);
    let after = spec::view(&accepting);
    assert!(spec::accepted_transition(&before, &after, &1, &3));
}

#[test]
fn duplicate_registration_keeps_the_first_transition() {
    let mut machine = Machine::new(State::Draft);
    machine
        .add_transition(State::Draft, Event::Submit, State::Review)
        .unwrap();
    assert_eq!(
        machine.add_transition(State::Draft, Event::Submit, State::Published),
        Err(Error::DuplicateTransition {
            event: Event::Submit
        })
    );
    assert_eq!(*machine.trigger(Event::Submit).unwrap(), State::Review);
}
