//! Iron persistence for small state machines.
//!
//! The `iron-state` core owns the transition rules and history. This module
//! stores the current state and the completed transitions by a stable record
//! id, so a later request continues where the last one stopped. The store is
//! host-owned, like the other adapter stores.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use iron_state::Machine;

use crate::Context;

/// One completed transition as stored by the host.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StateStep {
    /// The state before the transition.
    pub from: String,
    /// The state after the transition.
    pub to: String,
    /// The event that caused the transition.
    pub event: String,
    /// A 1-based sequence number that keeps increasing when history drops.
    pub sequence: u64,
}

/// The current state and completed history of one record.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StateRecord {
    /// The current state.
    pub state: String,
    /// Completed transitions, oldest first.
    pub history: Vec<StateStep>,
}

impl StateRecord {
    /// A record in `state` with no history.
    ///
    /// ```
    /// use iron::host_state::StateRecord;
    ///
    /// let record = StateRecord::new("draft");
    /// assert_eq!(record.state, "draft");
    /// assert!(record.history.is_empty());
    /// ```
    pub fn new(state: impl Into<String>) -> Self {
        StateRecord {
            state: state.into(),
            history: Vec::new(),
        }
    }

    /// Copy the machine's current state and append its completed transitions.
    ///
    /// A machine restored from this record starts with empty history, so the
    /// host calls this method after each trigger to keep the whole chain.
    ///
    /// ```
    /// use iron::host_state::StateRecord;
    /// use iron_state::Machine;
    ///
    /// let mut machine = Machine::new("draft");
    /// machine.add_transition("draft", "publish", "live").unwrap();
    /// machine.trigger("publish").unwrap();
    ///
    /// let mut record = StateRecord::new("draft");
    /// record.apply(&machine);
    /// assert_eq!(record.state, "live");
    /// assert_eq!(record.history.len(), 1);
    /// ```
    pub fn apply<S, E>(&mut self, machine: &Machine<S, E>)
    where
        S: ToString,
        E: ToString,
    {
        self.state = machine.state().to_string();
        // A machine restored from this record starts its own sequence at 1.
        // Continue from the stored history so the chain stays monotonic. With
        // no stored history, keep the core's sequence, which may already have
        // dropped early records. Cap the result at the core's history limit.
        let previous = self.history.last().map(|step| step.sequence);
        let steps: Vec<StateStep> = machine
            .history()
            .enumerate()
            .map(|(offset, record)| StateStep {
                from: record.from.to_string(),
                to: record.to.to_string(),
                event: record.event.to_string(),
                sequence: previous.map_or(record.sequence, |last| last + 1 + offset as u64),
            })
            .collect();
        self.history.extend(steps);
        if self.history.len() > iron_state::DEFAULT_HISTORY_LIMIT {
            let excess = self.history.len() - iron_state::DEFAULT_HISTORY_LIMIT;
            self.history.drain(..excess);
        }
    }
}

/// A process-local store of state-machine records.
///
/// Clones share one map. The lock is held only for one map operation.
#[derive(Debug, Default)]
pub struct StateStore {
    records: RwLock<HashMap<String, StateRecord>>,
}

impl StateStore {
    /// An empty store.
    ///
    /// ```
    /// assert!(iron::host_state::StateStore::new().is_empty());
    /// ```
    pub fn new() -> Self {
        StateStore::default()
    }

    /// Read one record.
    ///
    /// ```
    /// use iron::host_state::{StateRecord, StateStore};
    ///
    /// let store = StateStore::new();
    /// assert!(store.load("order:1").is_none());
    /// store.save("order:1", StateRecord::new("draft"));
    /// assert_eq!(store.load("order:1").unwrap().state, "draft");
    /// ```
    pub fn load(&self, id: &str) -> Option<StateRecord> {
        self.records
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(id)
            .cloned()
    }

    /// Insert or replace one record.
    pub fn save(&self, id: impl Into<String>, record: StateRecord) {
        self.records
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(id.into(), record);
    }

    /// Number of stored records.
    pub fn len(&self) -> usize {
        self.records
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// Whether the store holds no records.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Remove every record.
    pub fn clear(&self) {
        self.records
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}

impl Context {
    /// The state store shared by requests and the host.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// fn records(context: &Context) -> usize {
    ///     context.states().len()
    /// }
    /// ```
    pub fn states(&self) -> &Arc<StateStore> {
        &self.state().host.states
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use iron_state::Machine;

    use super::StateRecord;
    use crate::config::Environment;
    use crate::http::Status;
    use crate::prelude::*;

    struct OrderEvent {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for OrderEvent {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            let id = self
                .ctx
                .params
                .get("id")
                .and_then(|value| value.as_str())
                .ok_or_else(|| Error::bad_request("missing order id"))?
                .to_string();
            let event = self
                .ctx
                .params
                .get("event")
                .and_then(|value| value.as_str())
                .ok_or_else(|| Error::bad_request("missing event"))?
                .to_string();

            let mut record = self
                .ctx
                .states()
                .load(&id)
                .unwrap_or_else(|| StateRecord::new("draft"));
            let mut machine = Machine::<String, String>::new(record.state.clone());
            machine
                .add_transition("draft".into(), "publish".into(), "live".into())
                .map_err(|error| Error::conflict(error.to_string()))?;
            machine
                .add_transition("live".into(), "archive".into(), "archived".into())
                .map_err(|error| Error::conflict(error.to_string()))?;
            machine
                .trigger(event)
                .map_err(|error| Error::conflict(error.to_string()))?;

            record.apply(&machine);
            self.ctx.states().save(&id, record);
            Ok(Response::text(machine.state().clone()))
        }
    }

    #[test]
    fn history_is_capped_and_keeps_the_core_sequence() {
        let mut machine = Machine::<u32, u32>::new(0);
        for step in 0..20 {
            machine.add_transition(step, step, step + 1).unwrap();
        }
        for step in 0..20 {
            machine.trigger(step).unwrap();
        }

        let mut record = StateRecord::new("0");
        record.apply(&machine);
        assert_eq!(record.state, "20");
        assert_eq!(record.history.len(), iron_state::DEFAULT_HISTORY_LIMIT);
        assert_eq!(record.history.first().unwrap().sequence, 5);
        assert_eq!(record.history.last().unwrap().sequence, 20);
    }

    #[tokio::test]
    async fn a_state_machine_continues_across_requests() {
        let config = Config::new("state-host")
            .with_environment(Environment::Test)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.post::<OrderEvent>("/orders/:id/:event", "create");

        let published = app.call(Request::post("/orders/1/publish")).await;
        assert_eq!(published.status, Status::OK);
        assert_eq!(published.body_string(), "live");

        let archived = app.call(Request::post("/orders/1/archive")).await;
        assert_eq!(archived.status, Status::OK);
        assert_eq!(archived.body_string(), "archived");

        let record = app.states().load("1").expect("the record is stored");
        assert_eq!(record.state, "archived");
        assert_eq!(record.history.len(), 2);
        assert_eq!(record.history[0].sequence, 1);
        assert_eq!(record.history[0].event, "publish");
        assert_eq!(record.history[0].to, "live");
        assert_eq!(record.history[1].sequence, 2);
        assert_eq!(record.history[1].event, "archive");
        assert_eq!(record.history[1].from, "live");
        assert_eq!(record.history[1].to, "archived");

        let invalid = app.call(Request::post("/orders/2/ship")).await;
        assert_eq!(invalid.status, Status::CONFLICT);

        let next = Application::from_services(app.services());
        assert_eq!(
            next.states()
                .load("1")
                .expect("the reload keeps the record")
                .state,
            "archived"
        );
    }
}
