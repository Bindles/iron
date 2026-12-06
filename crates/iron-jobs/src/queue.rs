//! The queue handle applications hold.

use std::sync::Arc;

use iron::Result;

use crate::adapter::Adapter;
use crate::job::{Job, JobCodec, Outcome};

/// Rails' queue handle: what an application calls to enqueue a job and a
/// worker calls to perform one.
///
/// It is cheap to clone: every clone shares one adapter, as Rails' global
/// adapter is shared. [`Queue::new`] takes an adapter by value and
/// [`Queue::with_adapter`] takes one that is already shared.
///
/// ```
/// use iron_jobs::{MemoryAdapter, Queue};
///
/// let queue = Queue::new(MemoryAdapter::new());
/// assert!(queue.is_empty("default"));
/// ```
#[derive(Clone)]
pub struct Queue {
    adapter: Arc<dyn Adapter>,
}

impl Queue {
    /// Build a queue around an adapter.
    ///
    /// ```
    /// use iron_jobs::{MemoryAdapter, Queue};
    ///
    /// let queue = Queue::new(MemoryAdapter::new());
    /// assert!(queue.is_empty("default"));
    /// ```
    pub fn new<A: Adapter + 'static>(adapter: A) -> Queue {
        Queue {
            adapter: Arc::new(adapter),
        }
    }

    /// Build a queue around an adapter that is already shared, so the
    /// caller can keep a handle to inspect it (an [`InlineAdapter`](crate::InlineAdapter)'s
    /// recorded outcomes, for example).
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use iron_jobs::{MemoryAdapter, Queue};
    ///
    /// let adapter = Arc::new(MemoryAdapter::new());
    /// let queue = Queue::with_adapter(adapter);
    /// assert!(queue.is_empty("default"));
    /// ```
    pub fn with_adapter(adapter: Arc<dyn Adapter>) -> Queue {
        Queue { adapter }
    }

    /// Rails' `MyJob.perform_later(...)`: hand the job to the adapter.
    ///
    /// The job is moved onto its named queue. An [`InlineAdapter`](crate::InlineAdapter)
    /// performs it before this returns, and reports a final failure as an
    /// error; a queued adapter only reports a problem handing the job over.
    ///
    /// ```
    /// use iron_jobs::{Job, MemoryAdapter, Queue};
    ///
    /// struct Count;
    /// impl Job for Count {
    ///     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
    /// }
    ///
    /// let queue = Queue::new(MemoryAdapter::new());
    /// queue.enqueue(Count).unwrap();
    /// assert_eq!(queue.len("default"), 1);
    /// ```
    pub fn enqueue<J: Job>(&self, job: J) -> Result<()> {
        self.adapter.enqueue(Box::new(job))
    }

    /// Enqueue a job that a persistent adapter writes down.
    ///
    /// An in-process adapter holds the value itself, so it has nothing to
    /// encode; this method is for a [`FileAdapter`](crate::FileAdapter) and
    /// an adapter that writes a broker record. The adapter reports a clear
    /// error if it does not persist jobs.
    ///
    /// ```no_run
    /// use iron_jobs::{FileAdapter, Job, JobCodec, Queue};
    ///
    /// # struct Welcome { user_id: i64 }
    /// # impl Job for Welcome {
    /// #     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
    /// # }
    /// # impl JobCodec for Welcome {
    /// #     fn kind() -> &'static str { "welcome" }
    /// #     fn encode(&self) -> serde_json::Value {
    /// #         serde_json::json!({ "user_id": self.user_id })
    /// #     }
    /// #     fn decode(payload: &serde_json::Value) -> iron::Result<Self> {
    /// #         Ok(Welcome { user_id: payload["user_id"].as_i64().unwrap_or(0) })
    /// #     }
    /// # }
    /// # fn main() -> iron::Result<()> {
    /// let adapter = FileAdapter::open("tmp/queue.json")?;
    /// adapter.register::<Welcome>();
    /// let queue = Queue::new(adapter);
    /// queue.enqueue_serialized(Welcome { user_id: 7 })?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn enqueue_serialized<J: JobCodec>(&self, job: J) -> Result<()> {
        let payload = job.encode();
        self.adapter
            .enqueue_serialized(job.queue(), J::kind(), payload)
    }

    /// Rails' `perform_now`: take one job from `queue` and run it.
    ///
    /// `None` means there was nothing waiting. A job that fails every
    /// permitted attempt is a [`Outcome::Failed`], not an error from this
    /// method, so a worker loop keeps going after a bad job.
    ///
    /// ```
    /// use iron_jobs::{Job, MemoryAdapter, Queue};
    ///
    /// struct Count;
    /// impl Job for Count {
    ///     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
    /// }
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let queue = Queue::new(MemoryAdapter::new());
    /// queue.enqueue(Count)?;
    /// let outcome = queue.perform_one("default").await;
    /// assert!(outcome.unwrap().is_success());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn perform_one(&self, queue: &str) -> Option<Outcome> {
        self.adapter.perform_one(queue).await
    }

    /// Drain `queue`, performing every waiting job in order.
    ///
    /// A failure does not stop the drain; its outcome is in the returned
    /// list and the next job still runs. An empty queue is an empty list.
    ///
    /// ```
    /// use iron_jobs::{Job, MemoryAdapter, Queue};
    ///
    /// struct Count;
    /// impl Job for Count {
    ///     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
    /// }
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let queue = Queue::new(MemoryAdapter::new());
    /// queue.enqueue(Count)?;
    /// queue.enqueue(Count)?;
    /// let outcomes = queue.perform_all("default").await;
    /// assert_eq!(outcomes.len(), 2);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn perform_all(&self, queue: &str) -> Vec<Outcome> {
        let mut outcomes = Vec::new();
        while let Some(outcome) = self.perform_one(queue).await {
            outcomes.push(outcome);
        }
        outcomes
    }

    /// How many jobs are waiting on `queue`.
    ///
    /// ```
    /// use iron_jobs::{Job, MemoryAdapter, Queue};
    ///
    /// struct Count;
    /// impl Job for Count {
    ///     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
    /// }
    ///
    /// let queue = Queue::new(MemoryAdapter::new());
    /// queue.enqueue(Count).unwrap();
    /// assert_eq!(queue.len("default"), 1);
    /// ```
    pub fn len(&self, queue: &str) -> usize {
        self.adapter.len(queue)
    }

    /// True when `queue` has no waiting jobs.
    ///
    /// ```
    /// use iron_jobs::{MemoryAdapter, Queue};
    ///
    /// let queue = Queue::new(MemoryAdapter::new());
    /// assert!(queue.is_empty("default"));
    /// ```
    pub fn is_empty(&self, queue: &str) -> bool {
        self.adapter.is_empty(queue)
    }
}
