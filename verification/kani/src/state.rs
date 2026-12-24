//! Bounded Kani proofs for `iron-state`'s pure transition contract.
//!
//! The state and event types are small enums with three fixed rules and a
//! two-entry history limit, so three symbolic events stay bounded and also
//! exercise history eviction.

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
    let mut machine = Machine::with_history_limit(State::Draft, 2).unwrap();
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

/// `can` agrees with `trigger` and never mutates. Every accepted event writes
/// one chain record (dropping the oldest at the limit); every refused event
/// leaves the state and history unchanged.
#[kani::proof]
#[kani::unwind(12)]
fn trigger_matches_the_trace_contract() {
    let events: [Event; 3] = [any_event(), any_event(), any_event()];
    let mut machine = machine();
    for event in events {
        let before = spec::view(&machine);
        let allowed = machine.can(&event);
        assert!(spec::stutters(&before, &spec::view(&machine)));

        let outcome = machine.trigger(event).map(|state| *state);
        let after = spec::view(&machine);
        assert!(spec::history_is_bounded(&after));
        assert!(spec::history_forms_a_chain(&after));
        assert!(spec::sequences_are_increasing(&after));
        assert_eq!(allowed, outcome.is_ok());

        match outcome {
            Ok(target) => {
                assert!(spec::accepted_transition(&before, &after, &event, &target));
                let last = after
                    .history
                    .last()
                    .expect("an accepted transition writes a record");
                assert_eq!(last.sequence, spec::next_sequence(&before));
            }
            Err(Error::NoTransition { event: rejected }) => {
                assert_eq!(rejected, event);
                assert!(spec::stutters(&before, &after));
            }
            Err(_) => panic!("unguarded rules can only fail with NoTransition"),
        }
    }
}
