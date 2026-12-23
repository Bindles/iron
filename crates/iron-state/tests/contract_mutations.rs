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
    Reopen,
    Unknown,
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
fn accepted_transitions_satisfy_the_spec() {
    let mut machine = Machine::new(State::Draft);
    machine
        .add_transition(State::Draft, Event::Submit, State::Review)
        .unwrap();
    machine
        .add_transition(State::Review, Event::Approve, State::Published)
        .unwrap();
    for (event, target) in [
        (Event::Submit, State::Review),
        (Event::Approve, State::Published),
    ] {
        let before = spec::view(&machine);
        let returned = *machine.trigger(event).unwrap();
        let after = spec::view(&machine);
        assert_eq!(returned, target);
        assert!(spec::accepted_transition(&before, &after, &event, &target));
        assert!(spec::history_is_bounded(&after));
        assert!(spec::history_forms_a_chain(&after));
        assert!(spec::sequences_are_increasing(&after));
    }
    let records: Vec<_> = machine.history().collect();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].sequence, 1);
    assert_eq!(records[1].sequence, 2);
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
fn refusals_stutter_and_mutants_are_rejected() {
    let mut machine = script();
    machine.trigger(Event::Submit).unwrap();
    let before = spec::view(&machine);
    assert_eq!(
        machine.trigger(Event::Reopen),
        Err(Error::NoTransition {
            event: Event::Reopen
        })
    );
    let after = spec::view(&machine);
    assert!(spec::stutters(&before, &after));

    // Mutant policy: a refused event still writes a record and changes state.
    let mut mutant = after.clone();
    mutant.state = State::Archived;
    mutant.history.push(spec::Step {
        from: State::Review,
        to: State::Archived,
        event: Event::Reopen,
        sequence: spec::next_sequence(&mutant),
    });
    assert!(!spec::stutters(&before, &mutant));

    // A rejected guard must stutter too.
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

    // An accepted guard changes state and writes one matching record.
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
fn history_limit_is_enforced_and_mutants_are_rejected() {
    let mut machine = Machine::with_history_limit(0u8, 2).unwrap();
    machine.add_transition(0, 1u8, 1).unwrap();
    machine.add_transition(1, 1u8, 2).unwrap();
    machine.add_transition(2, 1u8, 3).unwrap();
    let mut before = spec::view(&machine);
    for target in 1..=3u8 {
        machine.trigger(1).unwrap();
        let after = spec::view(&machine);
        assert!(spec::accepted_transition(&before, &after, &1, &target));
        before = after;
    }
    let view = spec::view(&machine);
    assert_eq!(view.history_limit, 2);
    assert_eq!(view.history.len(), 2);
    assert_eq!(view.history[0].sequence, 2);
    assert_eq!(view.history[1].sequence, 3);
    assert!(spec::history_is_bounded(&view));

    // Mutant: keep the third record beyond the limit.
    let mut over_limit = view.clone();
    over_limit.history.insert(
        0,
        spec::Step {
            from: 0,
            to: 1,
            event: 1,
            sequence: 1,
        },
    );
    assert!(!spec::history_is_bounded(&over_limit));
}

#[test]
fn duplicate_registration_keeps_the_first_rule() {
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
    let rules = [
        spec::Rule {
            from: State::Draft,
            event: Event::Submit,
            to: State::Review,
        },
        spec::Rule {
            from: State::Draft,
            event: Event::Submit,
            to: State::Published,
        },
    ];
    let first = spec::first_target(&rules, &State::Draft, &Event::Submit);
    assert_eq!(first, Some(&State::Review));
    // Mutant rule table (last write wins) disagrees with the live machine.
    let last = rules
        .iter()
        .rev()
        .find(|rule| rule.from == State::Draft && rule.event == Event::Submit)
        .map(|rule| &rule.to);
    assert_eq!(last, Some(&State::Published));
    assert_ne!(first, last);
    let before = spec::view(&machine);
    let target = *machine.trigger(Event::Submit).unwrap();
    assert_eq!(Some(&target), first);
    let after = spec::view(&machine);
    assert!(spec::accepted_transition(
        &before,
        &after,
        &Event::Submit,
        &target
    ));
}

#[test]
fn can_agrees_with_trigger_without_mutating() {
    for event in [
        Event::Submit,
        Event::Approve,
        Event::Archive,
        Event::Reopen,
        Event::Unknown,
    ] {
        let first = script();
        let before = spec::view(&first);
        let allowed = first.can(&event);
        let still = spec::view(&first);
        assert!(spec::stutters(&before, &still));

        let mut second = script();
        let result = second.trigger(event);
        assert_eq!(allowed, result.is_ok(), "event={event:?}");
        if result.is_err() {
            assert!(spec::stutters(&before, &spec::view(&second)));
        }
    }
}
