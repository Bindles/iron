//! The queue adapter seam.

use std::future::Future;
use std::pin::Pin;

use iron::{Error, Result};
use serde_json::Value;

use crate::job::{Job, Outcome};

/// The future an adapter returns from [`Adapter::perform_one`].
///
/// It is boxed because a [`Queue`](crate::Queue) holds an
/// `Arc<dyn Adapter>`: an async method in a trait is not callable through
/// a trait object, and boxing is the smallest way to keep both.
pub type PerformFuture<'a> = Pin<Box<dyn Future<Output = Option<Outcome>> + Send + 'a>>;

/// Rails' queue adapter: where `perform_later` puts a job and where a
/// worker takes it from.
///
/// | Rails | iron |
/// |---|---|
/// | `:inline` | [`InlineAdapter`](crate::InlineAdapter) |
/// | `:async` | [`MemoryAdapter`](crate::MemoryAdapter) |
/// | a persistent queue | [`FileAdapter`](crate::FileAdapter) |
///
/// `MemoryAdapter` is the in-process queue this crate ships; `FileAdapter`
/// writes serialised jobs to a file and survives a restart. A broker adapter
/// implements this trait and `enqueue_serialized`; because a boxed [`Job`]
/// carries behaviour that cannot be written down, only a
/// [`JobCodec`](crate::JobCodec) can be persisted.
pub trait Adapter: Send + Sync {
    /// Put a job on the queue it names.
    ///
    /// Rails' `perform_later` returns immediately and a worker performs
    /// the job later; [`InlineAdapter`](crate::InlineAdapter) is the one
    /// exception, because running on enqueue is what it is for.
    fn enqueue(&self, job: Box<dyn Job>) -> Result<()>;

    /// Put a serialised job on the queue, for an adapter that writes it down.
    ///
    /// A [`Queue`](crate::Queue) calls this from
    /// [`Queue::enqueue_serialized`](crate::Queue::enqueue_serialized) with
    /// [`JobCodec`](crate::JobCodec)'s kind and payload. The in-process
    /// adapters cannot use bytes they never write, so the default is a clear
    /// error rather than a silent drop.
    fn enqueue_serialized(&self, _queue: &str, _kind: &str, _payload: Value) -> Result<()> {
        Err(Error::internal(
            "this adapter does not persist jobs; use a FileAdapter",
        ))
    }

    /// Take the next job for `queue` and perform it.
    ///
    /// `None` means the queue is empty. An adapter that ran the job on
    /// enqueue has nothing to take and always returns `None`.
    fn perform_one<'a>(&'a self, queue: &'a str) -> PerformFuture<'a>;

    /// How many jobs are waiting on `queue`.
    fn len(&self, queue: &str) -> usize;

    /// True when `queue` has no waiting jobs.
    fn is_empty(&self, queue: &str) -> bool {
        self.len(queue) == 0
    }
}
