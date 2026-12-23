//! Bounded Kani proofs for `iron-state`'s pure transition contract.
//!
//! The state and event types are small enums with three fixed rules, so the
//! history and sequence reasoning stays bounded.

use iron_state::{spec, Error, Machine};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Draft,
    Review,
    Published,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Event {
    Submit,
    Approve,
    Archive,
    Unknown,
}

fn any_event() -> Event {
    let choice: u8 = kani::any();
    match choice % 4 {
        0 => Event::Submit,
        1 => Event::Approve,
        2 => Event::Archive,
        _ => Event::Unknown,
    }
}

fn machine() -> Machine<State, Event> {
    let mut machine = Machine::new(State::Draft);
    machine
        .add_transition(State::Draft, Event::Submit, State::Review)
        .unwrap();
    machine
        .add_transition(State::Review, Event::Approve, State::Published)
        .unwrap();
    machine
        .add_transition(State::Published, Event::Archive, State::Draft)
        .unwrap();
    machine
}

#[kani::proof]
#[kani::unwind(8)]
fn trigger_preserves_the_trace_contract() {
    let event = any_event();
    let mut machine = machine();
    let before = spec::view(&machine);
    let outcome = machine.trigger(event).map(|state| *state);
    let after = spec::view(&machine);

    assert!(spec::history_is_bounded(&after));
    assert!(spec::history_forms_a_chain(&after));
    assert!(spec::sequences_are_increasing(&after));
    match outcome {
        Ok(target) => {
            assert_eq!(after.state, target);
            assert_eq!(after.history.len(), before.history.len() + 1);
            if let Some(last) = after.history.last() {
                assert_eq!(last.from, before.state);
                assert_eq!(last.to, target);
                assert_eq!(last.event, event);
                assert_eq!(last.sequence, spec::next_sequence(&before));
            } else {
                panic!("an accepted transition must write a record");
            }
        }
        Err(Error::NoTransition { .. }) => {
            assert!(spec::stutters(&before, &after));
        }
        Err(_) => panic!("unguarded rules can only fail with NoTransition"),
    }
}

#[kani::proof]
#[kani::unwind(8)]
fn can_agrees_with_trigger_and_does_not_mutate() {
    let event = any_event();
    let mut machine = machine();
    let before = spec::view(&machine);
    let allowed = machine.can(&event);
    let after_can = spec::view(&machine);
    assert!(spec::stutters(&before, &after_can));

    let succeeded = machine.trigger(event).is_ok();
    assert_eq!(allowed, succeeded);
    if !succeeded {
        assert!(spec::stutters(&before, &spec::view(&machine)));
    }
}

#[kani::proof]
#[kani::unwind(8)]
fn rejected_guard_and_missing_rule_stutter() {
    let mut guarded = Machine::new(1u8);
    guarded
        .add_guarded_transition(1, 1u8, 2, |_| false)
        .unwrap();
    let before = spec::view(&guarded);
    assert!(!guarded.can(&1));
    let outcome = guarded.trigger(1);
    assert!(matches!(
        outcome,
        Err(Error::GuardRejected { event: 1 })
    ));
    let after = spec::view(&guarded);
    assert!(spec::stutters(&before, &after));
    assert_eq!(*guarded.state(), 1);

    let mut missing = Machine::<u8, u8>::new(7);
    let before = spec::view(&missing);
    assert_eq!(
        missing.trigger(1),
        Err(Error::NoTransition { event: 1 })
    );
    assert!(spec::stutters(&before, &spec::view(&missing)));
}

#[kani::proof]
#[kani::unwind(8)]
fn duplicate_registration_keeps_the_first_target() {
    let mut machine = Machine::new(0u8);
    machine.add_transition(0, 1u8, 2).unwrap();
    let outcome = machine.add_transition(0, 1u8, 3);
    assert!(matches!(
        outcome,
        Err(Error::DuplicateTransition { event: 1 })
    ));
    assert_eq!(*machine.trigger(1).unwrap(), 2);
}

#[kani::proof]
#[kani::unwind(8)]
fn history_limit_drops_the_oldest_record() {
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
    assert_eq!(before.history.len(), 2);
    assert_eq!(before.history[0].sequence, 2);
    assert_eq!(before.history[1].sequence, 3);
    assert_eq!(before.state, 3);
}
