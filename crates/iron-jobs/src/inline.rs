//! Rails' `:inline` test adapter.

use std::sync::{Arc, Mutex};

use iron::Result;

use crate::adapter::{Adapter, PerformFuture};
use crate::job::{Job, Outcome};
use crate::run::Runner;

/// Rails' `config.active_job.queue_adapter = :inline`: run a job as soon
/// as it is enqueued.
///
/// Jobs never wait, so a test does not need a worker, and an application
/// can make work happen inside the request that scheduled it. The outcomes
/// are recorded so a test can inspect the attempts without catching an
/// error. A final failure is both recorded and returned from
/// [`Queue::enqueue`](crate::Queue::enqueue), as Rails' inline adapter
/// raises the job's exception.
///
/// It is cloneable and cheap to share: clones record into the same list.
///
/// ```
/// use iron_jobs::InlineAdapter;
///
/// let adapter = InlineAdapter::new();
/// assert!(adapter.outcomes().is_empty());
/// ```
#[derive(Clone, Default)]
pub struct InlineAdapter {
    outcomes: Arc<Mutex<Vec<Outcome>>>,
}

impl InlineAdapter {
    /// An adapter with no recorded outcomes.
    ///
    /// ```
    /// use iron_jobs::InlineAdapter;
    ///
    /// let adapter = InlineAdapter::new();
    /// assert!(adapter.outcomes().is_empty());
    /// ```
    pub fn new() -> InlineAdapter {
        InlineAdapter::default()
    }

    /// Every job that has run through this adapter, in the order it ran.
    ///
    /// ```
    /// use iron_jobs::{Adapter, InlineAdapter, Job};
    ///
    /// struct Count;
    /// impl Job for Count {
    ///     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
    /// }
    ///
    /// let adapter = InlineAdapter::new();
    /// adapter.enqueue(Box::new(Count)).unwrap();
    /// assert_eq!(adapter.outcomes().len(), 1);
    /// ```
    pub fn outcomes(&self) -> Vec<Outcome> {
        self.lock().clone()
    }

    /// The most recent outcome, if any job has run.
    ///
    /// ```
    /// use iron_jobs::{Adapter, InlineAdapter, Job};
    ///
    /// struct Count;
    /// impl Job for Count {
    ///     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
    /// }
    ///
    /// let adapter = InlineAdapter::new();
    /// adapter.enqueue(Box::new(Count)).unwrap();
    /// assert!(adapter.last().unwrap().is_success());
    /// ```
    pub fn last(&self) -> Option<Outcome> {
        self.lock().last().cloned()
    }

    /// Forget the recorded outcomes, so the next test starts clean.
    ///
    /// ```
    /// use iron_jobs::{Adapter, InlineAdapter, Job};
    ///
    /// struct Count;
    /// impl Job for Count {
    ///     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
    /// }
    ///
    /// let adapter = InlineAdapter::new();
    /// adapter.enqueue(Box::new(Count)).unwrap();
    /// adapter.clear();
    /// assert!(adapter.outcomes().is_empty());
    /// ```
    pub fn clear(&self) {
        self.lock().clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Outcome>> {
        self.outcomes
            .lock()
            .expect("the inline adapter lock was poisoned")
    }

    fn run(&self, job: Box<dyn Job>) -> Result<()> {
        let mut runner = Runner::new(job);
        let outcome = loop {
            if let Some(outcome) = runner.attempt() {
                break outcome;
            }
        };
        let error = outcome.error().cloned();
        self.lock().push(outcome);
        match error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Adapter for InlineAdapter {
    fn enqueue(&self, job: Box<dyn Job>) -> Result<()> {
        self.run(job)
    }

    fn perform_one<'a>(&'a self, _queue: &'a str) -> PerformFuture<'a> {
        // Everything that was enqueued has already run.
        Box::pin(async { None })
    }

    fn len(&self, _queue: &str) -> usize {
        0
    }
}
