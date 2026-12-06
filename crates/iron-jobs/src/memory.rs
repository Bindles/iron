//! The in-process memory adapter.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use iron::Result;

use crate::adapter::{Adapter, PerformFuture};
use crate::job::Job;
use crate::run::Runner;

/// Rails' `:async`-shaped adapter for this process: jobs wait in memory
/// until a worker performs them.
///
/// This is the adapter to use in development and tests. It is not a
/// persistent queue: a restart loses every waiting job, and no job leaves
/// the process, so this adapter is not a substitute for a durable queue.
/// It is `Send + Sync`, and the queue is FIFO per queue name.
///
/// A retry can wait a fixed [`retry_delay`](MemoryAdapter::retry_delay) plus
/// up to [`jitter`](MemoryAdapter::jitter), so several workers that failed
/// together do not retry together. The jitter is derived from the attempt
/// number with FNV-1a rather than a random source: it spreads retries and is
/// reproducible, and it is not a security mechanism.
///
/// ```
/// use iron_jobs::MemoryAdapter;
///
/// let adapter = MemoryAdapter::new();
/// assert_eq!(adapter.retry_delay(), std::time::Duration::ZERO);
/// ```
#[derive(Default)]
pub struct MemoryAdapter {
    /// One FIFO per queue name. A `BTreeMap` keeps queue names in a
    /// stable order, though each queue is drained independently.
    queues: Mutex<BTreeMap<String, VecDeque<Runner>>>,
    /// How long to wait between an attempt and its retry. Zero by
    /// default, so tests do not sleep.
    retry_delay: Duration,
    /// The largest extra wait added to a retry, chosen from the attempt
    /// number. Zero by default.
    jitter: Duration,
}

impl MemoryAdapter {
    /// An empty adapter that retries without waiting.
    ///
    /// ```
    /// use iron_jobs::MemoryAdapter;
    ///
    /// let adapter = MemoryAdapter::new();
    /// assert!(adapter.retry_delay().is_zero());
    /// ```
    pub fn new() -> MemoryAdapter {
        MemoryAdapter::default()
    }

    /// Set the wait between retries.
    ///
    /// Rails' `retry_on ... wait:` can differ per job and grows (or
    /// jitters); this is one fixed wait for every retry in the adapter.
    /// Zero, the default, retries immediately.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use iron_jobs::MemoryAdapter;
    ///
    /// let adapter = MemoryAdapter::new().with_retry_delay(Duration::from_millis(250));
    /// assert_eq!(adapter.retry_delay(), Duration::from_millis(250));
    /// ```
    pub fn with_retry_delay(mut self, delay: Duration) -> MemoryAdapter {
        self.retry_delay = delay;
        self
    }

    /// Add up to `jitter` of extra wait to each retry.
    ///
    /// The extra wait depends on the attempt number, not on a random source,
    /// so a test can predict it and two processes still spread their retries
    /// across the window. It is added to
    /// [`retry_delay`](MemoryAdapter::retry_delay), so an adapter with a
    /// zero delay waits `0..=jitter` before a retry.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use iron_jobs::MemoryAdapter;
    ///
    /// let adapter = MemoryAdapter::new().with_jitter(Duration::from_millis(50));
    /// assert_eq!(adapter.jitter(), Duration::from_millis(50));
    /// ```
    pub fn with_jitter(mut self, jitter: Duration) -> MemoryAdapter {
        self.jitter = jitter;
        self
    }

    /// The wait between retries.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use iron_jobs::MemoryAdapter;
    ///
    /// let adapter = MemoryAdapter::new().with_retry_delay(Duration::from_secs(1));
    /// assert_eq!(adapter.retry_delay(), Duration::from_secs(1));
    /// ```
    pub fn retry_delay(&self) -> Duration {
        self.retry_delay
    }

    /// The largest extra wait added to a retry.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use iron_jobs::MemoryAdapter;
    ///
    /// let adapter = MemoryAdapter::new().with_jitter(Duration::from_secs(1));
    /// assert_eq!(adapter.jitter(), Duration::from_secs(1));
    /// ```
    pub fn jitter(&self) -> Duration {
        self.jitter
    }

    /// The wait before the retry that follows attempt number `attempt`
    /// (1 is the first attempt).
    ///
    /// The first attempt is never delayed: this is the wait after a failed
    /// attempt, not before the first one.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use iron_jobs::MemoryAdapter;
    ///
    /// let adapter = MemoryAdapter::new().with_retry_delay(Duration::from_millis(10));
    /// assert_eq!(adapter.retry_delay_for(2), Duration::from_millis(10));
    /// ```
    pub fn retry_delay_for(&self, attempt: u32) -> Duration {
        if self.jitter.is_zero() {
            return self.retry_delay;
        }
        let span = self.jitter.as_nanos().min(u128::from(u64::MAX)) as u64;
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in 0x1f3d_5b79_2468_ace1u64
            .to_le_bytes()
            .iter()
            .chain(attempt.to_le_bytes().iter())
        {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.retry_delay + Duration::from_nanos(hash % span.max(1))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, VecDeque<Runner>>> {
        self.queues
            .lock()
            .expect("the memory queue lock was poisoned")
    }
}

impl Adapter for MemoryAdapter {
    fn enqueue(&self, job: Box<dyn Job>) -> Result<()> {
        let runner = Runner::new(job);
        self.lock()
            .entry(runner.queue().to_string())
            .or_default()
            .push_back(runner);
        Ok(())
    }

    fn perform_one<'a>(&'a self, queue: &'a str) -> PerformFuture<'a> {
        Box::pin(async move {
            let mut runner = {
                let mut queues = self.lock();
                queues.get_mut(queue)?.pop_front()?
            };
            loop {
                if let Some(outcome) = runner.attempt() {
                    return Some(outcome);
                }
                let delay = self.retry_delay_for(runner.attempts());
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
            }
        })
    }

    fn len(&self, queue: &str) -> usize {
        self.lock().get(queue).map_or(0, VecDeque::len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_is_bounded_and_reproducible() {
        let adapter = MemoryAdapter::new()
            .with_retry_delay(Duration::from_millis(10))
            .with_jitter(Duration::from_millis(5));
        for attempt in 1..=4 {
            let delay = adapter.retry_delay_for(attempt);
            assert!(delay >= Duration::from_millis(10), "{delay:?}");
            assert!(delay <= Duration::from_millis(15), "{delay:?}");
            assert_eq!(
                delay,
                adapter.retry_delay_for(attempt),
                "the same attempt waits the same time"
            );
        }
    }

    #[test]
    fn without_jitter_the_delay_is_the_configured_one() {
        let adapter = MemoryAdapter::new().with_retry_delay(Duration::from_millis(7));
        assert_eq!(adapter.retry_delay_for(1), Duration::from_millis(7));
        assert_eq!(adapter.retry_delay_for(9), Duration::from_millis(7));

        let jittered = MemoryAdapter::new().with_jitter(Duration::from_millis(3));
        assert_eq!(jittered.jitter(), Duration::from_millis(3));
        assert!(jittered.retry_delay_for(1) <= Duration::from_millis(3));
    }
}
