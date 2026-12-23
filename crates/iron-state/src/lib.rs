//! Small guarded state machines with transition history.
//!
//! Orders, tickets and onboarding can share one explicit state contract. A
//! [`Machine`] owns the current state and a bounded audit history. The caller
//! owns the state and event types, so a host can use an enum, a database row
//! or a domain type without this crate knowing about it.
//!
//! ```
//! use iron_state::Machine;
//!
//! #[derive(Clone, Copy, PartialEq, Eq, Debug)]
//! enum State { Draft, Published }
//!
//! #[derive(Clone, Copy, PartialEq, Eq, Debug)]
//! enum Event { Publish }
//!
//! let mut machine = Machine::new(State::Draft);
//! machine.add_transition(State::Draft, Event::Publish, State::Published).unwrap();
//! assert!(machine.can(&Event::Publish));
//! assert_eq!(*machine.trigger(Event::Publish).unwrap(), State::Published);
//! assert_eq!(machine.history().count(), 1);
//! ```
//!
//! A transition fires only from its declared state, and only when its optional
//! guard accepts the current state. A missing transition or a rejected guard
//! does not change the state or write history.
//!
//! ## The deliberate limits
//!
//! - **No persistence and no clock.** The caller stores the state and passes
//!   the event. History records a sequence number, not a timestamp, because a
//!   framework-neutral crate has no time source.
//! - **One match per state and event.** A duplicate registration is an error,
//!   not a silent last-write-wins. Use different events for different actions.
//! - **Guards are synchronous.** A guard cannot wait on a database or a
//!   network. Resolve remote conditions before calling [`Machine::trigger`].
//! - **History is bounded.** The oldest record is dropped when the limit is
//!   reached. The sequence number still increases, so a gap is visible.
//! - **History is in memory.** Write the returned record to durable storage
//!   when an audit log must survive a restart.
//!
//! ## Contracts
//!
//! Fallible and mutating operations list **Requires**, **Ensures**, **Panics**,
//! **Effects** and **Termination** sections. The [`spec`] module holds total,
//! panic-free views and predicates that tests and Kani harnesses use to check
//! these claims.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod spec;

use std::collections::VecDeque;
use std::error::Error as StdError;
use std::fmt;

/// The default number of history records a machine keeps.
pub const DEFAULT_HISTORY_LIMIT: usize = 16;

/// A guard that decides whether a transition may fire for the current state.
pub type Guard<S> = Box<dyn Fn(&S) -> bool + Send + Sync>;

/// One registered transition from a state, on an event, to another state.
struct Transition<S, E> {
    from: S,
    event: E,
    to: S,
    guard: Option<Guard<S>>,
}

/// One completed transition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record<S, E> {
    /// The state before the transition.
    pub from: S,
    /// The state after the transition.
    pub to: S,
    /// The event that caused the transition.
    pub event: E,
    /// A 1-based sequence number. It keeps increasing when old records drop.
    pub sequence: u64,
}

/// A state-machine failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error<E> {
    /// No transition is registered from the current state for this event.
    NoTransition {
        /// The event that had no transition.
        event: E,
    },
    /// The transition exists, but its guard rejected the current state.
    GuardRejected {
        /// The event whose guard rejected the state.
        event: E,
    },
    /// A transition for this state and event is already registered.
    DuplicateTransition {
        /// The event that is already registered.
        event: E,
    },
    /// A history limit of zero was requested.
    ZeroHistoryLimit,
}

impl<E: fmt::Display> fmt::Display for Error<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoTransition { event } => {
                write!(formatter, "no transition for event {event}")
            }
            Error::GuardRejected { event } => {
                write!(formatter, "guard rejected event {event}")
            }
            Error::DuplicateTransition { event } => {
                write!(formatter, "duplicate transition for event {event}")
            }
            Error::ZeroHistoryLimit => formatter.write_str("history limit must be at least 1"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> StdError for Error<E> {}

/// A state machine with guarded transitions and bounded history.
///
/// The machine starts in the caller's initial state. Add transitions before
/// triggering events. A transition is matched by the current state and the
/// event, so one event may have different targets in different states.
///
/// ```
/// use iron_state::Machine;
///
/// #[derive(Clone, PartialEq, Eq, Debug)]
/// enum Status { Open, Closed }
///
/// #[derive(Clone, PartialEq, Eq, Debug)]
/// enum Action { Close }
///
/// let mut machine = Machine::new(Status::Open);
/// machine.add_transition(Status::Open, Action::Close, Status::Closed).unwrap();
/// assert_eq!(machine.trigger(Action::Close).unwrap(), &Status::Closed);
/// ```
pub struct Machine<S, E> {
    state: S,
    transitions: Vec<Transition<S, E>>,
    history: VecDeque<Record<S, E>>,
    history_limit: usize,
    next_sequence: u64,
}

impl<S, E> Machine<S, E> {
    /// Build a machine in `initial` with [`DEFAULT_HISTORY_LIMIT`] records.
    ///
    /// # Requires
    ///
    /// None.
    ///
    /// # Ensures
    ///
    /// The machine starts in `initial`, its history is empty, its limit is
    /// [`DEFAULT_HISTORY_LIMIT`] and the next accepted transition gets
    /// sequence number 1.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always terminates in constant time.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_state::{Machine, DEFAULT_HISTORY_LIMIT};
    ///
    /// let machine = Machine::<u8, u8>::new(0);
    /// assert_eq!(*machine.state(), 0);
    /// assert_eq!(machine.history_limit(), DEFAULT_HISTORY_LIMIT);
    /// ```
    pub fn new(initial: S) -> Self {
        Machine {
            state: initial,
            transitions: Vec::new(),
            history: VecDeque::with_capacity(DEFAULT_HISTORY_LIMIT),
            history_limit: DEFAULT_HISTORY_LIMIT,
            next_sequence: 1,
        }
    }

    /// Build a machine with an explicit positive history limit.
    ///
    /// A limit of zero is [`Error::ZeroHistoryLimit`]. Use [`Machine::new`]
    /// for the default limit.
    ///
    /// # Requires
    ///
    /// None. A zero limit is reported as an error.
    ///
    /// # Ensures
    ///
    /// Returns `Err(Error::ZeroHistoryLimit)` exactly when `limit == 0`.
    /// Otherwise the machine starts in `initial` with empty history and the
    /// given positive limit; sequence numbers start at 1.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always terminates in constant time.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_state::Machine;
    ///
    /// let machine = Machine::<u8, u8>::with_history_limit(0, 4).unwrap();
    /// assert_eq!(machine.history_limit(), 4);
    /// assert!(Machine::<u8, u8>::with_history_limit(0, 0).is_err());
    /// ```
    pub fn with_history_limit(initial: S, limit: usize) -> Result<Self, Error<E>> {
        if limit == 0 {
            return Err(Error::ZeroHistoryLimit);
        }
        Ok(Machine {
            state: initial,
            transitions: Vec::new(),
            history: VecDeque::with_capacity(limit),
            history_limit: limit,
            next_sequence: 1,
        })
    }

    /// The current state.
    ///
    /// # Examples
    ///
    /// ```
    /// let machine = iron_state::Machine::<u8, u8>::new(3);
    /// assert_eq!(*machine.state(), 3);
    /// ```
    pub fn state(&self) -> &S {
        &self.state
    }

    /// The maximum number of records kept in history.
    ///
    /// # Examples
    ///
    /// ```
    /// let machine = iron_state::Machine::<u8, u8>::with_history_limit(0, 2).unwrap();
    /// assert_eq!(machine.history_limit(), 2);
    /// ```
    pub fn history_limit(&self) -> usize {
        self.history_limit
    }

    /// The audit history, oldest record first.
    ///
    /// If the limit was reached, the oldest record has been dropped. The
    /// [`Record::sequence`] values still show the missing range.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_state::Machine;
    ///
    /// let machine = Machine::<u8, u8>::new(0);
    /// assert_eq!(machine.history().count(), 0);
    /// ```
    pub fn history(&self) -> impl Iterator<Item = &Record<S, E>> {
        self.history.iter()
    }

    /// The number of records currently kept.
    ///
    /// # Examples
    ///
    /// ```
    /// let machine = iron_state::Machine::<u8, u8>::new(0);
    /// assert_eq!(machine.history_len(), 0);
    /// ```
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    /// Whether the kept history is empty.
    ///
    /// # Examples
    ///
    /// ```
    /// let machine = iron_state::Machine::<u8, u8>::new(0);
    /// assert!(machine.history_is_empty());
    /// ```
    pub fn history_is_empty(&self) -> bool {
        self.history.is_empty()
    }
}

impl<S: PartialEq, E: PartialEq> Machine<S, E> {
    /// Register an unguarded transition.
    ///
    /// A duplicate `from`/`event` pair is [`Error::DuplicateTransition`].
    ///
    /// # Requires
    ///
    /// None. A duplicate `from`/`event` pair is reported as an error.
    ///
    /// # Ensures
    ///
    /// On `Ok(())`, exactly one unguarded rule `(from, event) -> to` is added
    /// and existing rules are unchanged. On `Err(Error::DuplicateTransition)`,
    /// a rule already exists for the same `from` and `event`; the machine is
    /// unchanged and the first registered target is kept.
    ///
    /// # Panics
    ///
    /// Never panics for values with ordinary equality.
    ///
    /// # Effects
    ///
    /// Mutates only the transition table; state and history are unchanged.
    ///
    /// # Termination
    ///
    /// Terminates in time linear in the number of registered rules.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_state::Machine;
    ///
    /// let mut machine = Machine::new("draft");
    /// machine.add_transition("draft", "publish", "live").unwrap();
    /// assert!(machine.can(&"publish"));
    /// ```
    pub fn add_transition(&mut self, from: S, event: E, to: S) -> Result<(), Error<E>> {
        self.add_guarded_transition(from, event, to, |_| true)
    }

    /// Register a transition that fires only when `guard` returns `true`.
    ///
    /// The guard receives the current state. It runs once on
    /// [`Machine::trigger`] and also on [`Machine::can`]; keep it fast and
    /// side-effect free where possible.
    ///
    /// # Requires
    ///
    /// `guard` should be fast, deterministic and side-effect free.
    ///
    /// # Ensures
    ///
    /// On `Ok(())`, exactly one rule `(from, event) -> to` with `guard` is
    /// added and existing rules are unchanged. On
    /// `Err(Error::DuplicateTransition)`, a rule already exists for the same
    /// `from` and `event`; the machine is unchanged and the first registered
    /// rule and guard are kept.
    ///
    /// # Panics
    ///
    /// Never panics unless stored-value equality panics; the guard is not
    /// called by this method.
    ///
    /// # Effects
    ///
    /// Mutates only the transition table; state and history are unchanged.
    ///
    /// # Termination
    ///
    /// Terminates in time linear in the number of registered rules.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_state::Machine;
    ///
    /// let mut machine = Machine::new(2);
    /// machine
    ///     .add_guarded_transition(2, "ship", 3, |state| *state >= 2)
    ///     .unwrap();
    /// assert!(machine.can(&"ship"));
    /// ```
    pub fn add_guarded_transition<F>(
        &mut self,
        from: S,
        event: E,
        to: S,
        guard: F,
    ) -> Result<(), Error<E>>
    where
        F: Fn(&S) -> bool + Send + Sync + 'static,
    {
        if self
            .transitions
            .iter()
            .any(|transition| transition.from == from && transition.event == event)
        {
            return Err(Error::DuplicateTransition { event });
        }
        self.transitions.push(Transition {
            from,
            event,
            to,
            guard: Some(Box::new(guard)),
        });
        Ok(())
    }

    /// Whether an event can fire from the current state.
    ///
    /// A registered transition with a rejecting guard returns `false`.
    /// `can` does not change state or write history.
    ///
    /// # Requires
    ///
    /// None. If the matching rule's guard panics, the panic propagates.
    ///
    /// # Ensures
    ///
    /// Returns `true` exactly when a rule for the current state and `event`
    /// exists and its guard returns `true` for the current state. The state,
    /// transitions and history are unchanged.
    ///
    /// # Panics
    ///
    /// Only if a user guard panics.
    ///
    /// # Effects
    ///
    /// None. Calling `can` does not write history or change state.
    ///
    /// # Termination
    ///
    /// Terminates when the guard terminates; otherwise linear in the rules.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_state::Machine;
    ///
    /// let machine = Machine::<u8, u8>::new(0);
    /// assert!(!machine.can(&1));
    /// ```
    pub fn can(&self, event: &E) -> bool {
        self.transition_for(event)
            .is_some_and(|transition| match &transition.guard {
                Some(guard) => guard(&self.state),
                None => true,
            })
    }

    /// Fire an event and return the new state.
    ///
    /// On success, one history record is written. On a missing transition or
    /// a rejected guard, the state and history are unchanged.
    ///
    /// # Requires
    ///
    /// The matching guard, if any, must terminate and should not panic.
    ///
    /// # Ensures
    ///
    /// On `Ok(new_state)`, the rule `(old_state, event) -> new_state` was
    /// found and its guard accepted the old state; the machine state is
    /// `new_state`; exactly one record `(from = old_state, to = new_state,
    /// event, sequence = next)` is appended; if that exceeds the limit, the
    /// oldest record is dropped; sequence numbers increase by one and never
    /// repeat; history length is at most the positive limit and its steps form
    /// a chain ending at the current state. On `Err(Error::NoTransition)`, no
    /// rule matched and state and history are unchanged. On
    /// `Err(Error::GuardRejected)`, the rule exists but its guard returned
    /// `false`; state and history are unchanged.
    ///
    /// # Panics
    ///
    /// Only if a user guard, or a clone of the state or event, panics.
    ///
    /// # Effects
    ///
    /// Mutates the in-memory state, history and sequence counter only; no IO,
    /// clock or persistence.
    ///
    /// # Termination
    ///
    /// Terminates in time linear in the number of rules plus the guard's cost.
    ///
    /// # Errors
    ///
    /// [`Error::NoTransition`] when no transition matches the current state
    /// and event. [`Error::GuardRejected`] when the guard returns `false`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_state::Machine;
    ///
    /// let mut machine = Machine::new("open");
    /// machine.add_transition("open", "close", "closed").unwrap();
    /// assert_eq!(machine.trigger("close").unwrap(), &"closed");
    /// assert!(!machine.can(&"close"));
    /// ```
    pub fn trigger(&mut self, event: E) -> Result<&S, Error<E>>
    where
        S: Clone,
        E: Clone,
    {
        let index = self
            .transitions
            .iter()
            .position(|transition| transition.from == self.state && transition.event == event)
            .ok_or_else(|| Error::NoTransition {
                event: event.clone(),
            })?;

        if let Some(guard) = &self.transitions[index].guard {
            if !guard(&self.state) {
                return Err(Error::GuardRejected { event });
            }
        }

        let from = self.state.clone();
        let to = self.transitions[index].to.clone();
        self.state = to;
        let record = Record {
            from,
            to: self.state.clone(),
            event,
            sequence: self.next_sequence,
        };
        self.next_sequence += 1;
        self.history.push_back(record);
        while self.history.len() > self.history_limit {
            self.history.pop_front();
        }
        Ok(&self.state)
    }

    fn transition_for(&self, event: &E) -> Option<&Transition<S, E>> {
        self.transitions
            .iter()
            .find(|transition| transition.from == self.state && transition.event == *event)
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, Machine};

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum State {
        Draft,
        Published,
        Archived,
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Event {
        Publish,
        Archive,
    }

    #[test]
    fn a_registered_transition_changes_state() {
        let mut machine = Machine::new(State::Draft);
        machine
            .add_transition(State::Draft, Event::Publish, State::Published)
            .unwrap();

        assert_eq!(*machine.trigger(Event::Publish).unwrap(), State::Published);
        assert_eq!(*machine.state(), State::Published);
    }

    #[test]
    fn a_missing_transition_is_a_typed_error_and_does_not_change_state() {
        let mut machine = Machine::new(State::Draft);
        machine
            .add_transition(State::Draft, Event::Publish, State::Published)
            .unwrap();

        assert_eq!(
            machine.trigger(Event::Archive),
            Err(Error::NoTransition {
                event: Event::Archive
            })
        );
        assert_eq!(*machine.state(), State::Draft);
        assert!(machine.history_is_empty());
    }

    #[test]
    fn a_rejected_guard_keeps_the_state_and_writes_no_history() {
        let mut machine = Machine::new(State::Draft);
        machine
            .add_guarded_transition(State::Draft, Event::Publish, State::Published, |_| false)
            .unwrap();

        assert!(!machine.can(&Event::Publish));
        assert_eq!(
            machine.trigger(Event::Publish),
            Err(Error::GuardRejected {
                event: Event::Publish
            })
        );
        assert_eq!(*machine.state(), State::Draft);
        assert_eq!(machine.history_len(), 0);
    }

    #[test]
    fn an_accepted_guard_changes_state() {
        let mut machine = Machine::new(2);
        machine
            .add_guarded_transition(2, 1, 3, |state| *state >= 2)
            .unwrap();

        assert!(machine.can(&1));
        assert_eq!(*machine.trigger(1).unwrap(), 3);
    }

    #[test]
    fn history_is_oldest_first_and_sequence_increases() {
        let mut machine = Machine::new(State::Draft);
        machine
            .add_transition(State::Draft, Event::Publish, State::Published)
            .unwrap();
        machine
            .add_transition(State::Published, Event::Archive, State::Archived)
            .unwrap();

        machine.trigger(Event::Publish).unwrap();
        machine.trigger(Event::Archive).unwrap();

        let records: Vec<_> = machine.history().collect();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].from, State::Draft);
        assert_eq!(records[0].to, State::Published);
        assert_eq!(records[0].event, Event::Publish);
        assert_eq!(records[0].sequence, 1);
        assert_eq!(records[1].from, State::Published);
        assert_eq!(records[1].to, State::Archived);
        assert_eq!(records[1].sequence, 2);
    }

    #[test]
    fn history_drops_the_oldest_record_at_the_limit() {
        let mut machine = Machine::with_history_limit(0, 2).unwrap();
        machine.add_transition(0, 1, 1).unwrap();
        machine.add_transition(1, 1, 2).unwrap();
        machine.add_transition(2, 1, 3).unwrap();

        machine.trigger(1).unwrap();
        machine.trigger(1).unwrap();
        machine.trigger(1).unwrap();

        let records: Vec<_> = machine.history().collect();
        assert_eq!(machine.history_len(), 2);
        assert_eq!(records[0].from, 1);
        assert_eq!(records[0].sequence, 2);
        assert_eq!(records[1].from, 2);
        assert_eq!(records[1].sequence, 3);
    }

    #[test]
    fn a_self_transition_is_recorded() {
        let mut machine = Machine::new(0);
        machine.add_transition(0, 9, 0).unwrap();

        assert_eq!(*machine.trigger(9).unwrap(), 0);
        let record = machine.history().next().unwrap();
        assert_eq!(record.from, 0);
        assert_eq!(record.to, 0);
        assert_eq!(record.sequence, 1);
    }

    #[test]
    fn a_zero_history_limit_is_rejected() {
        let result = Machine::<u8, u8>::with_history_limit(0, 0);
        assert!(matches!(result, Err(Error::ZeroHistoryLimit)));
    }

    #[test]
    fn a_duplicate_transition_is_rejected() {
        let mut machine = Machine::new(State::Draft);
        machine
            .add_transition(State::Draft, Event::Publish, State::Published)
            .unwrap();

        assert_eq!(
            machine.add_transition(State::Draft, Event::Publish, State::Archived),
            Err(Error::DuplicateTransition {
                event: Event::Publish
            })
        );
    }

    #[test]
    fn can_does_not_mutate_the_machine() {
        let mut machine = Machine::new(State::Draft);
        machine
            .add_transition(State::Draft, Event::Publish, State::Published)
            .unwrap();

        assert!(machine.can(&Event::Publish));
        assert_eq!(*machine.state(), State::Draft);
        assert!(machine.history_is_empty());
    }

    #[test]
    fn one_event_can_have_different_targets_in_different_states() {
        let mut machine = Machine::new(State::Draft);
        machine
            .add_transition(State::Draft, Event::Archive, State::Archived)
            .unwrap();
        machine
            .add_transition(State::Published, Event::Archive, State::Archived)
            .unwrap();

        assert!(machine.can(&Event::Archive));
        assert_eq!(*machine.trigger(Event::Archive).unwrap(), State::Archived);
    }
}
