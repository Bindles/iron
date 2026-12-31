//! Small finite state model for the hot-reload life cycle.
//!
//! This module is a pure executable model of the generation life cycle that
//! [`Reloader`](crate::Reloader) and [`Generation`](crate::Generation) implement.
//! It covers:
//!
//! - loading a candidate into the pending slot (`LoadStart`, `LoadOk`,
//!   `LoadFail`) while the current generation keeps serving;
//! - an atomic `Swap` from the pending slot to `current`, moving the old
//!   current generation to `Draining`;
//! - request pins (`RequestBegin`, `RequestEnd`) that keep a generation
//!   loaded for the whole life of each request, including after a swap;
//! - cancelling a pending load, rolling back to the previous good
//!   generation, and unloading only a drained or failed generation with no
//!   request pins.
//!
//! The state is finite: [`GENERATION_SLOTS`] generation slots,
//! [`REQUEST_SLOTS`] request pins and versions `0..=MAX_VERSION`. The Kani
//! harnesses in `verification/kani/src/lifecycle.rs` prove the inductive
//! invariant and the safety properties over this domain. Unit tests also
//! exhaust the reachable state graph.
//!
//! # Mapping to the host
//!
//! - `LoadStart` followed by `LoadOk` is the successful staging and
//!   [`Generation::adopt_staged`](crate::Generation) path. `LoadFail` is any
//!   [`LoadError`](crate::LoadError); `Reloader::reload_from_outcome` returns
//!   before taking the state lock, so `current`, `path` and `signature` stay
//!   unchanged.
//! - `Swap` is the single mutex acquisition in `Reloader::reload_from_outcome`
//!   that replaces `state.current`, records the new path and signature, and
//!   takes the old `Arc<Generation>` out to drop outside the lock.
//! - `RequestBegin` is `Reloader::current()` cloning the `Arc<Generation>`
//!   before dispatch; `RequestEnd` is that clone being dropped after dispatch.
//!   The old generation stays `Draining` while request pins exist.
//! - `Unload` is the last `Arc<Generation>` drop: `Generation::drop` runs the
//!   optional shutdown hook and then unloads the library.
//! - `Cancel` is an uncommitted staged candidate being discarded. `Rollback`
//!   is modeled as a safe transition for a future host API; the current
//!   `Reloader` does not expose a rollback method.
//! - `Canary` is not a state in this model: the current host has no canary
//!   routing path.
//!
//! The model deliberately does not cover dynamic-library loading I/O, hash and
//! staging files, worker panics and unwinding, TLS destructors or thread-local
//! state on Unix, untrusted worker code, OS file locks, the shutdown-hook
//! timeout/leak path, a stream future outliving the synchronous dispatch call,
//! or process teardown. Those limits are also recorded in `HOT_RELOAD.md`.

/// Number of generation slots in the model.
pub const GENERATION_SLOTS: usize = 3;

/// Number of request pin slots in the model.
pub const REQUEST_SLOTS: usize = 2;

/// Highest generation version representable in the finite model.
pub const MAX_VERSION: u8 = 4;

/// Life-cycle state of one generation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GenerationState {
    /// A candidate is being loaded into the pending slot.
    Loading,
    /// A candidate finished loading and validation and can be swapped in.
    Ready,
    /// The single generation that serves new requests.
    Current,
    /// A replaced generation that can finish in-flight requests.
    Draining,
    /// The slot is free; no library image is loaded.
    Unloaded,
    /// A failed or rejected generation that cannot serve requests.
    Bad,
}

/// One generation slot: its life-cycle state and monotonic version.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Generation {
    /// The current life-cycle state of the slot.
    pub state: GenerationState,
    /// The build order; a newer build has a larger version.
    pub version: u8,
}

/// A small finite state of the hot-reload life cycle.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Lifecycle {
    /// Generation slots, indexed by generation id.
    pub generations: [Generation; GENERATION_SLOTS],
    /// The generation that serves new requests; it is always present.
    pub current: Option<u8>,
    /// The pending-load slot when a candidate is `Loading` or `Ready`.
    pub pending: Option<u8>,
    /// The previous serving generation kept available for rollback.
    pub previous_good: Option<u8>,
    /// Active request pins; each entry names the generation held by that
    /// request for its whole life.
    pub requests: [Option<u8>; REQUEST_SLOTS],
}

/// One life-cycle operation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    /// Start loading a candidate into a free slot.
    LoadStart,
    /// Mark the pending candidate as loaded, validated and ready to swap.
    LoadOk,
    /// Fail the pending load and keep the current generation serving.
    LoadFail,
    /// Atomically make the ready candidate current and start draining the old
    /// current generation.
    Swap,
    /// Pin the current generation for a new request.
    RequestBegin,
    /// Release the pin of the selected request slot.
    RequestEnd {
        /// Request slot to release.
        slot: u8,
    },
    /// Discard a pending load without changing the current generation.
    Cancel,
    /// Swap back to the previous good generation.
    Rollback,
    /// Unload a drained or bad generation when it has no request pins.
    Unload {
        /// Generation slot to unload.
        generation: u8,
    },
}

impl Lifecycle {
    /// Initial state: generation 0 is current and serving requests.
    pub const fn new() -> Self {
        let unloaded = Generation {
            state: GenerationState::Unloaded,
            version: 0,
        };
        Self {
            generations: [
                Generation {
                    state: GenerationState::Current,
                    version: 1,
                },
                unloaded,
                unloaded,
            ],
            current: Some(0),
            pending: None,
            previous_good: None,
            requests: [None; REQUEST_SLOTS],
        }
    }

    /// Return the generation slot when `generation` is in range.
    pub fn generation(&self, generation: u8) -> Option<&Generation> {
        self.generations.get(usize::from(generation))
    }

    /// Number of active request pins that hold `generation`.
    pub fn pins(&self, generation: u8) -> u8 {
        let mut count = 0;
        let mut index = 0;
        while index < REQUEST_SLOTS {
            if self.requests[index] == Some(generation) {
                count += 1;
            }
            index += 1;
        }
        count
    }

    /// Whether a draining generation has no request pins left.
    pub fn drain_done(&self, generation: u8) -> bool {
        self.generation(generation).is_some_and(|slot| {
            slot.state == GenerationState::Draining && self.pins(generation) == 0
        })
    }

    /// The finite-state invariant preserved by every transition.
    ///
    /// It states that:
    ///
    /// - there is exactly one `Current` generation and `current` names it;
    /// - `Loading` and `Ready` are exactly the pending slot;
    /// - `pending` is newer than `current`, and `previous_good` is an older
    ///   `Draining` generation;
    /// - every request pin holds a `Current` or `Draining` generation, so no
    ///   request can hold an unloaded or bad generation;
    /// - versions stay inside `0..=MAX_VERSION`.
    pub fn invariant(&self) -> bool {
        let Some(current) = self.current else {
            return false;
        };
        let Some(current_index) = valid_index(current) else {
            return false;
        };

        let mut current_count = 0usize;
        let mut index = 0usize;
        while index < GENERATION_SLOTS {
            let generation = self.generations[index];
            let id = index as u8;
            if generation.version > MAX_VERSION {
                return false;
            }
            if generation.state == GenerationState::Current {
                current_count += 1;
            }
            let is_loading_or_ready = matches!(
                generation.state,
                GenerationState::Loading | GenerationState::Ready
            );
            if is_loading_or_ready != (self.pending == Some(id)) {
                return false;
            }
            if generation.state != GenerationState::Unloaded && generation.version == 0 {
                return false;
            }
            index += 1;
        }
        let current_slot = self.generations[current_index];
        if current_count != 1 || current_slot.state != GenerationState::Current {
            return false;
        }

        if let Some(pending) = self.pending {
            let Some(pending_index) = valid_index(pending) else {
                return false;
            };
            if pending_index == current_index {
                return false;
            }
            if self.generations[pending_index].version <= current_slot.version {
                return false;
            }
        }

        if let Some(previous) = self.previous_good {
            let Some(previous_index) = valid_index(previous) else {
                return false;
            };
            if previous_index == current_index || self.pending == Some(previous) {
                return false;
            }
            let previous_slot = self.generations[previous_index];
            if previous_slot.state != GenerationState::Draining
                || previous_slot.version >= current_slot.version
            {
                return false;
            }
        }

        let mut request_index = 0usize;
        while request_index < REQUEST_SLOTS {
            if let Some(generation) = self.requests[request_index] {
                let Some(slot_index) = valid_index(generation) else {
                    return false;
                };
                let state = self.generations[slot_index].state;
                if !matches!(state, GenerationState::Current | GenerationState::Draining) {
                    return false;
                }
            }
            request_index += 1;
        }
        true
    }

    /// Apply one life-cycle operation.
    ///
    /// Returns `None` when the operation is not valid in this state; the caller
    /// must then keep the current state unchanged. Every `Some(next)` result
    /// is one complete transition and satisfies [`Lifecycle::invariant`] when
    /// `self` does.
    pub fn step(&self, event: Event) -> Option<Self> {
        match event {
            Event::LoadStart => self.load_start(),
            Event::LoadOk => self.load_ok(),
            Event::LoadFail => self.load_fail(),
            Event::Swap => self.swap(),
            Event::RequestBegin => self.request_begin(),
            Event::RequestEnd { slot } => self.request_end(slot),
            Event::Cancel => self.cancel(),
            Event::Rollback => self.rollback(),
            Event::Unload { generation } => self.unload(generation),
        }
    }

    fn max_version(&self) -> u8 {
        let mut max = 0u8;
        let mut index = 0usize;
        while index < GENERATION_SLOTS {
            let version = self.generations[index].version;
            if version > max {
                max = version;
            }
            index += 1;
        }
        max
    }

    fn load_start(&self) -> Option<Self> {
        if self.pending.is_some() {
            return None;
        }
        let current = self.current?;
        let current_index = valid_index(current)?;
        if self.generations[current_index].state != GenerationState::Current {
            return None;
        }
        let max_version = self.max_version();
        if max_version >= MAX_VERSION {
            return None;
        }
        let free_index = self
            .generations
            .iter()
            .position(|generation| generation.state == GenerationState::Unloaded)?;
        let mut next = *self;
        next.generations[free_index] = Generation {
            state: GenerationState::Loading,
            version: max_version + 1,
        };
        next.pending = Some(free_index as u8);
        Some(next)
    }

    fn load_ok(&self) -> Option<Self> {
        let pending = self.pending?;
        let index = valid_index(pending)?;
        if self.generations[index].state != GenerationState::Loading {
            return None;
        }
        let mut next = *self;
        next.generations[index].state = GenerationState::Ready;
        Some(next)
    }

    fn load_fail(&self) -> Option<Self> {
        let pending = self.pending?;
        let index = valid_index(pending)?;
        if self.generations[index].state != GenerationState::Loading {
            return None;
        }
        let mut next = *self;
        next.generations[index].state = GenerationState::Bad;
        next.pending = None;
        Some(next)
    }

    fn swap(&self) -> Option<Self> {
        let pending = self.pending?;
        let current = self.current?;
        if pending == current {
            return None;
        }
        let pending_index = valid_index(pending)?;
        let current_index = valid_index(current)?;
        let current_slot = self.generations[current_index];
        let pending_slot = self.generations[pending_index];
        if current_slot.state != GenerationState::Current
            || pending_slot.state != GenerationState::Ready
            || pending_slot.version <= current_slot.version
        {
            return None;
        }
        let mut next = *self;
        next.generations[pending_index].state = GenerationState::Current;
        next.generations[current_index].state = GenerationState::Draining;
        next.current = Some(pending);
        next.pending = None;
        next.previous_good = Some(current);
        Some(next)
    }

    fn request_begin(&self) -> Option<Self> {
        let current = self.current?;
        let current_index = valid_index(current)?;
        if self.generations[current_index].state != GenerationState::Current {
            return None;
        }
        let free = (0..REQUEST_SLOTS).find(|&index| self.requests[index].is_none())?;
        let mut next = *self;
        next.requests[free] = Some(current);
        Some(next)
    }

    fn request_end(&self, slot: u8) -> Option<Self> {
        let index = usize::from(slot);
        if index >= REQUEST_SLOTS || self.requests[index].is_none() {
            return None;
        }
        let mut next = *self;
        next.requests[index] = None;
        Some(next)
    }

    fn cancel(&self) -> Option<Self> {
        let pending = self.pending?;
        let index = valid_index(pending)?;
        if !matches!(
            self.generations[index].state,
            GenerationState::Loading | GenerationState::Ready
        ) {
            return None;
        }
        let mut next = *self;
        next.generations[index].state = GenerationState::Unloaded;
        next.pending = None;
        Some(next)
    }

    fn rollback(&self) -> Option<Self> {
        if self.pending.is_some() {
            return None;
        }
        let current = self.current?;
        let previous = self.previous_good?;
        if current == previous {
            return None;
        }
        let current_index = valid_index(current)?;
        let previous_index = valid_index(previous)?;
        let current_slot = self.generations[current_index];
        let previous_slot = self.generations[previous_index];
        if current_slot.state != GenerationState::Current
            || previous_slot.state != GenerationState::Draining
            || previous_slot.version >= current_slot.version
        {
            return None;
        }
        let mut next = *self;
        next.generations[current_index].state = GenerationState::Draining;
        next.generations[previous_index].state = GenerationState::Current;
        next.current = Some(previous);
        next.previous_good = None;
        Some(next)
    }

    fn unload(&self, generation: u8) -> Option<Self> {
        let index = valid_index(generation)?;
        let state = self.generations[index].state;
        if !matches!(state, GenerationState::Draining | GenerationState::Bad)
            || self.pins(generation) != 0
        {
            return None;
        }
        let mut next = *self;
        next.generations[index].state = GenerationState::Unloaded;
        if next.previous_good == Some(generation) {
            next.previous_good = None;
        }
        Some(next)
    }
}

impl Default for Lifecycle {
    fn default() -> Self {
        Self::new()
    }
}

fn valid_index(generation: u8) -> Option<usize> {
    let index = usize::from(generation);
    (index < GENERATION_SLOTS).then_some(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashSet, VecDeque};

    fn apply(state: Lifecycle, event: Event) -> Lifecycle {
        let next = state.step(event).expect("event must be valid");
        assert!(next.invariant(), "invariant broke after {event:?}");
        next
    }

    fn loaded_ready(state: Lifecycle) -> Lifecycle {
        let loading = apply(state, Event::LoadStart);
        apply(loading, Event::LoadOk)
    }

    #[test]
    fn failed_load_keeps_current_generation_unchanged() {
        let initial = Lifecycle::new();
        let current = initial.current.expect("initial current");
        let current_before = initial.generations[usize::from(current)];
        let loading = apply(initial, Event::LoadStart);
        let candidate = loading.pending.expect("pending load");
        assert_eq!(
            loading.generations[usize::from(candidate)].state,
            GenerationState::Loading
        );

        let failed = apply(loading, Event::LoadFail);
        assert_eq!(failed.current, Some(current));
        assert_eq!(failed.generations[usize::from(current)], current_before);
        assert_eq!(failed.pending, None);
        assert_eq!(
            failed.generations[usize::from(candidate)].state,
            GenerationState::Bad
        );
        assert_eq!(failed.requests, initial.requests);
    }

    #[test]
    fn swap_is_atomic_and_a_request_keeps_its_generation() {
        let initial = Lifecycle::new();
        let old = initial.current.expect("initial current");
        let with_request = apply(initial, Event::RequestBegin);
        assert_eq!(with_request.requests[0], Some(old));
        assert_eq!(with_request.pins(old), 1);

        let ready = loaded_ready(with_request);
        let candidate = ready.pending.expect("pending candidate");
        let swapped = apply(ready, Event::Swap);

        assert_eq!(swapped.current, Some(candidate));
        assert_eq!(swapped.pending, None);
        assert_eq!(swapped.previous_good, Some(old));
        assert_eq!(
            swapped.generations[usize::from(candidate)].state,
            GenerationState::Current
        );
        assert_eq!(
            swapped.generations[usize::from(old)].state,
            GenerationState::Draining
        );
        assert!(
            swapped.generations[usize::from(candidate)].version
                > ready.generations[usize::from(old)].version
        );
        assert_eq!(swapped.requests, ready.requests);
        assert_eq!(swapped.requests[0], Some(old));
        assert_eq!(
            usize::from(swapped.current.expect("current")),
            usize::from(candidate)
        );

        // The old generation is pinned, so it cannot unload yet.
        assert!(swapped.step(Event::Unload { generation: old }).is_none());
        assert_eq!(swapped.pins(old), 1);
        let ended = apply(swapped, Event::RequestEnd { slot: 0 });
        assert_eq!(ended.pins(old), 0);
        assert!(ended.drain_done(old));
        let unloaded = apply(ended, Event::Unload { generation: old });
        assert_eq!(
            unloaded.generations[usize::from(old)].state,
            GenerationState::Unloaded
        );
    }

    #[test]
    fn cancel_and_rollback_pick_the_expected_generation() {
        let initial = Lifecycle::new();
        let old = initial.current.expect("initial current");
        let loading = apply(initial, Event::LoadStart);
        let candidate = loading.pending.expect("pending candidate");
        let cancelled = apply(loading, Event::Cancel);
        assert_eq!(cancelled.current, Some(old));
        assert_eq!(cancelled.pending, None);
        assert_eq!(
            cancelled.generations[usize::from(candidate)].state,
            GenerationState::Unloaded
        );

        let first_swap = apply(loaded_ready(initial), Event::Swap);
        let second_swap = apply(loaded_ready(first_swap), Event::Swap);
        let newer = second_swap.current.expect("new current");
        let previous = second_swap.previous_good.expect("previous good");
        assert_eq!(previous, first_swap.current.expect("first current"));

        let rolled_back = apply(second_swap, Event::Rollback);
        assert_eq!(rolled_back.current, Some(previous));
        assert_eq!(rolled_back.previous_good, None);
        assert_eq!(
            rolled_back.generations[usize::from(previous)].state,
            GenerationState::Current
        );
        assert_eq!(
            rolled_back.generations[usize::from(newer)].state,
            GenerationState::Draining
        );
    }

    #[test]
    fn older_or_equal_build_cannot_swap_over_the_current_generation() {
        let ready = loaded_ready(Lifecycle::new());
        let current = ready.current.expect("current");
        let pending = ready.pending.expect("pending");
        let mut stale = ready;
        stale.generations[usize::from(pending)].version =
            stale.generations[usize::from(current)].version;
        assert!(stale.step(Event::Swap).is_none());
        stale.generations[usize::from(pending)].version = stale.generations[usize::from(current)]
            .version
            .saturating_sub(1);
        assert!(stale.step(Event::Swap).is_none());
    }

    fn all_events() -> Vec<Event> {
        let mut events = vec![
            Event::LoadStart,
            Event::LoadOk,
            Event::LoadFail,
            Event::Swap,
            Event::RequestBegin,
            Event::Cancel,
            Event::Rollback,
        ];
        for slot in 0..=REQUEST_SLOTS as u8 {
            events.push(Event::RequestEnd { slot });
        }
        for generation in 0..=GENERATION_SLOTS as u8 {
            events.push(Event::Unload { generation });
        }
        events
    }

    fn assert_step_safety(before: &Lifecycle, after: &Lifecycle, event: Event) {
        assert!(after.invariant(), "invariant broke for {event:?}");

        for generation in 0..GENERATION_SLOTS as u8 {
            let index = usize::from(generation);
            if before.pins(generation) > 0 {
                assert_ne!(
                    after.generations[index].state,
                    GenerationState::Unloaded,
                    "pinned generation {generation} unloaded by {event:?}"
                );
            }
            if before.generations[index].state != GenerationState::Unloaded
                && after.generations[index].state == GenerationState::Unloaded
            {
                assert_eq!(before.pins(generation), 0);
            }
        }

        for slot in 0..REQUEST_SLOTS {
            match (before.requests[slot], after.requests[slot]) {
                (Some(old), Some(new)) => assert_eq!(old, new),
                (Some(_), None) => {
                    assert!(
                        matches!(event, Event::RequestEnd { slot: event_slot } if usize::from(event_slot) == slot)
                    );
                }
                (None, Some(new)) => {
                    assert!(matches!(event, Event::RequestBegin));
                    assert_eq!(Some(new), before.current);
                }
                (None, None) => {}
            }
        }

        match event {
            Event::LoadFail => {
                let current = before.current.expect("invariant current");
                let index = usize::from(current);
                assert_eq!(after.current, Some(current));
                assert_eq!(after.generations[index], before.generations[index]);
                assert_eq!(after.pending, None);
                assert_eq!(after.requests, before.requests);
            }
            Event::Swap => {
                let old = before.current.expect("invariant current");
                let new = before.pending.expect("swap needs pending");
                assert_eq!(after.current, Some(new));
                assert_eq!(after.pending, None);
                assert_eq!(after.previous_good, Some(old));
                assert_eq!(
                    after.generations[usize::from(new)].state,
                    GenerationState::Current
                );
                assert_eq!(
                    after.generations[usize::from(old)].state,
                    GenerationState::Draining
                );
                assert!(
                    after.generations[usize::from(new)].version
                        > before.generations[usize::from(old)].version
                );
                assert_eq!(after.requests, before.requests);
            }
            Event::Rollback => {
                let old = before.current.expect("invariant current");
                let previous = before.previous_good.expect("rollback needs previous good");
                assert_eq!(after.current, Some(previous));
                assert_eq!(after.previous_good, None);
                assert_eq!(
                    after.generations[usize::from(previous)].state,
                    GenerationState::Current
                );
                assert_eq!(
                    after.generations[usize::from(old)].state,
                    GenerationState::Draining
                );
            }
            Event::Unload { generation } => {
                assert_eq!(before.pins(generation), 0);
                assert_eq!(
                    after.generations[usize::from(generation)].state,
                    GenerationState::Unloaded
                );
            }
            _ => {}
        }
    }

    #[test]
    fn every_reachable_state_and_transition_preserves_the_contract() {
        let events = all_events();
        let initial = Lifecycle::new();
        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        seen.insert(initial);
        queue.push_back(initial);

        while let Some(state) = queue.pop_front() {
            assert!(state.invariant());
            for &event in &events {
                if let Some(next) = state.step(event) {
                    assert_step_safety(&state, &next, event);
                    if seen.insert(next) {
                        queue.push_back(next);
                    }
                }
            }
        }
        eprintln!("lifecycle reachable states: {}", seen.len());
        assert!(seen.len() > 1, "the model must have reachable transitions");
    }
}
