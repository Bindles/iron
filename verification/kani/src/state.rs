//! Bounded Kani proofs for `iron-state`'s pure transition contract.
//!
//! The state and event types are small enums with three fixed rules and a
//! one-entry history limit, so two symbolic events stay bounded and the second
//! accepted event exercises history eviction. The harness checks the contract
//! directly on the machine's state and history records instead of cloning
//! `MachineView` values; those clones made CBMC run out of memory.

use iron_state::{Error, Machine};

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
    let mut machine = Machine::with_history_limit(State::Draft, 1).unwrap();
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
#[kani::unwind(8)]
fn trigger_matches_the_trace_contract() {
    let mut machine = machine();
    let events = [any_event(), any_event()];
    for event in events {
        let before_state = *machine.state();
        let before_len = machine.history_len();
        let before_last = machine
            .history()
            .last()
            .map(|record| (record.from, record.to, record.event, record.sequence));
        let allowed = machine.can(&event);
        assert_eq!(*machine.state(), before_state);
        assert_eq!(machine.history_len(), before_len);
        let after_can_last = machine
            .history()
            .last()
            .map(|record| (record.from, record.to, record.event, record.sequence));
        assert_eq!(after_can_last, before_last);

        let outcome = machine.trigger(event).map(|state| *state);
        assert_eq!(allowed, outcome.is_ok());
        assert!(machine.history_len() <= 1);
        match outcome {
            Ok(target) => {
                assert_eq!(machine.history_len(), 1);
                let last = machine
                    .history()
                    .last()
                    .expect("accepted transition writes one record");
                assert_eq!(last.from, before_state);
                assert_eq!(last.to, target);
                assert_eq!(last.event, event);
                assert_eq!(last.sequence, before_last.map_or(1, |record| record.3 + 1));
            }
            Err(Error::NoTransition { event: rejected }) => {
                assert_eq!(rejected, event);
                assert_eq!(*machine.state(), before_state);
                assert_eq!(machine.history_len(), before_len);
                let after_last = machine
                    .history()
                    .last()
                    .map(|record| (record.from, record.to, record.event, record.sequence));
                assert_eq!(after_last, before_last);
            }
            Err(_) => panic!("unguarded rules can only fail with NoTransition"),
        }
    }
}
