//! Rails' `ActiveJob` for iron: jobs, queues, adapters and retries.
//!
//! | Rails | iron |
//! |---|---|
//! | `class WelcomeJob < ApplicationJob` | a type implementing [`Job`] |
//! | `def perform(...)` | [`Job::perform`] |
//! | `queue_as :default` | [`Job::queue`] |
//! | `retry_on`, `attempts:` | [`Job::max_attempts`] |
//! | `discard_on SomeError` | [`Job::discard_on`] |
//! | `WelcomeJob.perform_later(...)` | [`Queue::enqueue`] |
//! | a serialised `perform_later` | [`Queue::enqueue_serialized`] |
//! | a worker calling `perform_now` | [`Queue::perform_one`] |
//! | the `:inline` test adapter | [`InlineAdapter`] |
//! | a durable queue | [`FileAdapter`] |
//! | `config/initializers/schedule.rb` + a worker | [`iron_schedule::Scheduler`] with [`ScheduledJobHook`] |
//!
//! ```ignore
//! struct Welcome {
//!     greeter: Arc<Greeter>,
//! }
//!
//! impl Job for Welcome {
//!     fn perform(&mut self) -> iron::Result<()> {
//!         self.greeter.greet();
//!         Ok(())
//!     }
//! }
//!
//! let queue = Queue::new(MemoryAdapter::new());
//! queue.enqueue(Welcome { greeter: greeter.clone() })?;
//! let outcome = queue.perform_one("default").await;
//! ```
//!
//! That example is `ignore`d because `Greeter` is the application's and the
//! `perform_one` call is shown outside an async context.
//!
//! ## Persistence and retries
//!
//! Rails serialises a job's class and arguments into the queue, so a worker
//! in another process can run it. [`MemoryAdapter`] and [`InlineAdapter`]
//! move the value instead: the state the job captured travels with it and a
//! restart loses the queue. [`FileAdapter`] writes a [`JobCodec`] job's kind
//! and payload to a JSON file, so a restart keeps the queue and a worker only
//! needs the job kinds registered. A plain [`Job`] cannot be persisted:
//! behaviour without data has no written form, which is why the codec is a
//! separate trait instead of a change to every job.
//!
//! `perform` is synchronous and receives no database handle. A Rails job
//! opens the connection it needs inside `perform`; an iron job does the same
//! by holding an [`iron::orm::Database`] or a service handle of its own.
//! The queue therefore couples to no database and no runtime.
//!
//! A retry calls `perform` again on the same value. Rails retries by
//! deserialising a fresh job, so a retried iron job must not rely on state
//! left by its previous attempt. [`Job::discard_on`] ends the retries early,
//! and [`MemoryAdapter::with_jitter`] spreads a fixed retry wait by an amount
//! derived from the attempt number. The retry and its final failure (or its
//! discard) are recorded in [`Outcome`]; they are not written to a
//! dead-letter queue.
//!
//! There is no broker adapter. A broker would implement [`Adapter`] and
//! [`Adapter::enqueue_serialized`]; the trait's in-process method still moves
//! a boxed value, so the two paths stay explicit rather than pretending a
//! job's captured state is serialisable.
//!
//! ## Scheduler hook
//!
//! `iron-jobs` does not own cron syntax or leadership; `iron-schedule` is its
//! own battery. [`ScheduledJobHook`] connects the two: it implements
//! `iron_schedule::JobHook` and enqueues a [`ScheduledJob`] with
//! [`Queue::enqueue_serialized`]. With [`FileAdapter`], the scheduler's cursor
//! and the waiting job both survive a restart. The scheduler applies its
//! explicit missed-run policy and reports every skipped, coalesced or run
//! occurrence in its tick report; the hook never hides a missed run. A job
//! that was already enqueued is at least once if the process crashes after the
//! hook returns and before the scheduler saves its cursor.

mod adapter;
mod file;
mod inline;
mod job;
mod memory;
mod queue;
mod run;
mod schedule;

pub use adapter::{Adapter, PerformFuture};
pub use file::FileAdapter;
pub use inline::InlineAdapter;
pub use job::{Job, JobCodec, Outcome};
pub use memory::MemoryAdapter;
pub use queue::Queue;
pub use schedule::{ScheduledJob, ScheduledJobHook};
