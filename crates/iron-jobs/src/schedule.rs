//! The scheduler hook: turn an `iron-schedule` occurrence into a persistent job.
//!
//! `iron-schedule` owns cron parsing, time zones, the leader lease and the
//! missed-run policy. This module owns the bridge to the job queue: a
//! [`ScheduledJobHook`] builds a [`ScheduledJob`] from the occurrence and
//! enqueues it through [`Queue::enqueue_serialized`]. With a [`FileAdapter`]
//! both sides survive a restart: the scheduler keeps its cursor and the queue
//! keeps the job record.
//!
//! ```no_run
//! use iron_jobs::{FileAdapter, Job, JobCodec, Queue, ScheduledJob, ScheduledJobHook};
//! use iron_schedule::{MissedRun, Scheduler, ScheduledRun, TimeZone};
//! use serde_json::json;
//!
//! struct Digest {
//!     scheduled_for: i64,
//! }
//!
//! impl Job for Digest {
//!     fn perform(&mut self) -> iron::Result<()> {
//!         println!("digest for {}", self.scheduled_for);
//!         Ok(())
//!     }
//! }
//!
//! impl JobCodec for Digest {
//!     fn kind() -> &'static str { "digest" }
//!     fn encode(&self) -> serde_json::Value {
//!         json!({ "scheduled_for": self.scheduled_for })
//!     }
//!     fn decode(payload: &serde_json::Value) -> iron::Result<Self> {
//!         Ok(Digest { scheduled_for: payload["scheduled_for"].as_i64().unwrap_or(0) })
//!     }
//! }
//!
//! impl ScheduledJob for Digest {
//!     fn from_scheduled_run(run: &ScheduledRun) -> Self {
//!         Digest { scheduled_for: run.scheduled_for }
//!     }
//! }
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
//! let adapter = FileAdapter::open("tmp/queue.json")?;
//! adapter.register::<Digest>();
//! let queue = Queue::new(adapter);
//! let mut scheduler = Scheduler::open("tmp/schedule.json")?;
//! scheduler.add_job_hook(
//!     "digest",
//!     "@daily",
//!     TimeZone::utc(),
//!     MissedRun::RunOnce,
//!     std::sync::Arc::new(ScheduledJobHook::<Digest>::new(queue.clone())),
//! )?;
//! # let _ = scheduler.tick(0);
//! # Ok(())
//! # }
//! ```
//!
//! [`FileAdapter`]: crate::FileAdapter

use std::marker::PhantomData;

use iron_schedule::{HookError, HookResult, JobHook, ScheduledRun};

use crate::job::JobCodec;
use crate::queue::Queue;

/// A persistent job that can be built from one scheduler occurrence.
///
/// Implement this alongside [`Job`](crate::Job) and [`JobCodec`] so
/// [`ScheduledJobHook`] can encode the occurrence's identity into the queue
/// record. Store every value needed to perform the job in `encode`, because a
/// worker that picks the record up after a restart decodes only that payload.
///
/// ```no_run
/// use iron_jobs::{Job, JobCodec, ScheduledJob};
/// use iron_schedule::ScheduledRun;
/// use serde_json::json;
///
/// struct Digest {
///     scheduled_for: i64,
/// }
///
/// impl Job for Digest {
///     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
/// }
///
/// impl JobCodec for Digest {
///     fn kind() -> &'static str { "digest" }
///     fn encode(&self) -> serde_json::Value {
///         json!({ "scheduled_for": self.scheduled_for })
///     }
///     fn decode(payload: &serde_json::Value) -> iron::Result<Self> {
///         Ok(Digest { scheduled_for: payload["scheduled_for"].as_i64().unwrap_or(0) })
///     }
/// }
///
/// impl ScheduledJob for Digest {
///     fn from_scheduled_run(run: &ScheduledRun) -> Self {
///         Digest { scheduled_for: run.scheduled_for }
///     }
/// }
/// ```
pub trait ScheduledJob: JobCodec {
    /// Build the job for one hook call.
    ///
    /// `run.scheduled_for` is the occurrence timestamp. Under
    /// [`MissedRun::RunOnce`](iron_schedule::MissedRun::RunOnce) it is the
    /// latest due occurrence and `run.coalesced` lists the older ones; save
    /// `coalesced.len()` as well if the job must report how many runs were
    /// folded into this one.
    fn from_scheduled_run(run: &ScheduledRun) -> Self;
}

/// An [`iron_schedule::JobHook`] that enqueues a [`ScheduledJob`] on a [`Queue`].
///
/// `ScheduledJobHook` is cheap to clone: every clone shares the same queue
/// handle. The hook only works with an adapter that persists serialised jobs,
/// such as [`FileAdapter`](crate::FileAdapter). An in-memory adapter refuses
/// `enqueue_serialized`, and the hook returns that error to the scheduler,
/// which records it in the tick report as a failed run and keeps the
/// occurrence due for retry on the next tick. This is deliberate: a missing
/// queue record must be visible rather than silently dropped.
///
/// ```no_run
/// use std::sync::Arc;
///
/// use iron_jobs::{FileAdapter, Job, JobCodec, Queue, ScheduledJob, ScheduledJobHook};
/// use iron_schedule::{MissedRun, Scheduler, ScheduledRun, TimeZone};
/// use serde_json::json;
///
/// struct Digest { scheduled_for: i64 }
/// impl Job for Digest {
///     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
/// }
/// impl JobCodec for Digest {
///     fn kind() -> &'static str { "digest" }
///     fn encode(&self) -> serde_json::Value {
///         json!({ "scheduled_for": self.scheduled_for })
///     }
///     fn decode(payload: &serde_json::Value) -> iron::Result<Self> {
///         Ok(Digest { scheduled_for: payload["scheduled_for"].as_i64().unwrap_or(0) })
///     }
/// }
/// impl ScheduledJob for Digest {
///     fn from_scheduled_run(run: &ScheduledRun) -> Self {
///         Digest { scheduled_for: run.scheduled_for }
///     }
/// }
///
/// # fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
/// let adapter = FileAdapter::open("tmp/queue.json")?;
/// adapter.register::<Digest>();
/// let hook = ScheduledJobHook::<Digest>::new(Queue::new(adapter));
/// let mut scheduler = Scheduler::open("tmp/schedule.json")?;
/// scheduler.add_job_hook("digest", "@daily", TimeZone::utc(), MissedRun::RunOnce, Arc::new(hook))?;
/// # let _ = scheduler.tick(0);
/// # Ok(())
/// # }
/// ```
pub struct ScheduledJobHook<J> {
    queue: Queue,
    marker: PhantomData<fn() -> J>,
}

impl<J> Clone for ScheduledJobHook<J> {
    fn clone(&self) -> Self {
        ScheduledJobHook {
            queue: self.queue.clone(),
            marker: PhantomData,
        }
    }
}

impl<J> ScheduledJobHook<J> {
    /// Build a hook that enqueues jobs on `queue`.
    ///
    /// ```no_run
    /// use iron_jobs::{FileAdapter, Job, JobCodec, Queue, ScheduledJob, ScheduledJobHook};
    /// use iron_schedule::ScheduledRun;
    ///
    /// # struct Digest;
    /// # impl Job for Digest {
    /// #     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
    /// # }
    /// # impl JobCodec for Digest {
    /// #     fn kind() -> &'static str { "digest" }
    /// #     fn encode(&self) -> serde_json::Value { serde_json::json!({}) }
    /// #     fn decode(_: &serde_json::Value) -> iron::Result<Self> { Ok(Digest) }
    /// # }
    /// # impl ScheduledJob for Digest {
    /// #     fn from_scheduled_run(_: &ScheduledRun) -> Self { Digest }
    /// # }
    /// let queue = Queue::new(FileAdapter::open("tmp/queue.json").unwrap());
    /// let hook = ScheduledJobHook::<Digest>::new(queue.clone());
    /// assert_eq!(hook.queue().len("default"), 0);
    /// ```
    pub fn new(queue: Queue) -> Self {
        ScheduledJobHook {
            queue,
            marker: PhantomData,
        }
    }

    /// The queue this hook enqueues on.
    ///
    /// ```no_run
    /// use iron_jobs::{FileAdapter, MemoryAdapter, Queue, ScheduledJobHook};
    ///
    /// # struct Digest;
    /// # impl iron_jobs::Job for Digest {
    /// #     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
    /// # }
    /// # impl iron_jobs::JobCodec for Digest {
    /// #     fn kind() -> &'static str { "digest" }
    /// #     fn encode(&self) -> serde_json::Value { serde_json::json!({}) }
    /// #     fn decode(_: &serde_json::Value) -> iron::Result<Self> { Ok(Digest) }
    /// # }
    /// # impl iron_jobs::ScheduledJob for Digest {
    /// #     fn from_scheduled_run(_: &iron_schedule::ScheduledRun) -> Self { Digest }
    /// # }
    /// let queue = Queue::new(FileAdapter::open("tmp/queue.json").unwrap());
    /// let hook = ScheduledJobHook::<Digest>::new(queue);
    /// assert_eq!(hook.queue().len("default"), 0);
    /// ```
    pub fn queue(&self) -> &Queue {
        &self.queue
    }
}

impl<J> JobHook for ScheduledJobHook<J>
where
    J: ScheduledJob,
{
    fn run(&self, run: ScheduledRun) -> HookResult {
        let job = J::from_scheduled_run(&run);
        self.queue
            .enqueue_serialized(job)
            .map_err(|error| Box::new(error) as HookError)
    }
}
