//! Jobs and the result of running one.

use iron::{Error, Result};
use serde_json::Value;

/// One unit of work: Rails' `ApplicationJob` subclass.
///
/// A job is a value rather than a class. Rails declares the work in a class
/// method and passes arguments to `perform`; here the arguments are fields
/// of the value, so the type carries both the work and its inputs.
///
/// ```ignore
/// struct SendWelcome {
///     user_id: i64,
/// }
///
/// impl Job for SendWelcome {
///     fn perform(&mut self) -> iron::Result<()> {
///         // Send the email.
///         Ok(())
///     }
/// }
/// ```
///
/// `perform` is synchronous and gets no database handle. Rails opens the
/// connection it needs inside the job; an iron job holds the database or
/// the service it needs as a field. A job's error is an [`Error`], so a
/// worker can record the same message the rest of the framework uses.
pub trait Job: Send + 'static {
    /// Rails' `queue_as :default`.
    ///
    /// The name is `'static` because Rails declares it in the class, not
    /// per call. An application with several queues gives jobs different
    /// names and starts one worker per name.
    fn queue(&self) -> &'static str {
        "default"
    }

    /// The total number of attempts, including the first.
    ///
    /// `1` is Rails' default: no retry. `2` means one retry after the
    /// first failure. The queue stops after this many calls to
    /// [`Job::perform`], so a job that never succeeds can run at most
    /// this many times.
    fn max_attempts(&self) -> u32 {
        1
    }

    /// Rails' `discard_on SomeException`: whether a failure is final.
    ///
    /// The queue asks this after a failed attempt, before it looks at
    /// [`Job::max_attempts`]. Returning true removes the job from the queue
    /// and reports [`Outcome::Discarded`], so a job whose input can never
    /// succeed does not burn every retry (Rails' `discard_on` exists for the
    /// same reason). The default never discards, as a Rails job without
    /// `discard_on` retries until its attempts are used.
    fn discard_on(&self, _error: &Error) -> bool {
        false
    }

    /// Rails' `def perform(...)`: do the work.
    ///
    /// Returning `Err` fails the attempt. If attempts remain, the queue
    /// calls `perform` again on the same value; otherwise the error is
    /// returned in [`Outcome::Failed`]. Nothing here retries for you when
    /// the job is run directly.
    fn perform(&mut self) -> Result<()>;
}

/// A job that can be written to a persistent adapter and read back.
///
/// [`Job`] is a value with no serialisation contract: an in-memory queue
/// moves it and no bytes are written. A [`FileAdapter`](crate::FileAdapter)
/// must write the job down, so a job enqueued there implements this trait as
/// well. `encode` is the job's own data, not its behaviour; the decoder is
/// registered when the worker starts, exactly as a Rails worker loads the
/// job classes named in the queue.
///
/// ```ignore
/// impl JobCodec for Welcome {
///     fn kind() -> &'static str { "welcome" }
///     fn encode(&self) -> serde_json::Value { json!({ "user_id": self.user_id }) }
///     fn decode(payload: &serde_json::Value) -> iron::Result<Self> {
///         Ok(Welcome { user_id: payload["user_id"].as_i64().unwrap_or(0) })
///     }
/// }
/// ```
///
/// `kind` is the stable name written to the queue; renaming a job type is
/// fine, renaming its kind orphans the records already written under the old
/// name, so treat the kind as part of the file format.
pub trait JobCodec: Job {
    /// The stable name a persistent adapter writes and looks up.
    fn kind() -> &'static str
    where
        Self: Sized;

    /// The job's data, as JSON.
    fn encode(&self) -> Value;

    /// Build the job from its data, or report a record this build cannot read.
    fn decode(payload: &Value) -> Result<Self>
    where
        Self: Sized;
}

/// What became of one job the queue performed.
///
/// Rails' adapters report a job's success or raise its exception; this
/// enum records either in one value, so a worker can log it, count it or
/// assert on it in a test without catching a panic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// `perform` returned `Ok`; `attempts` is at least one.
    Succeeded {
        /// The queue the job named.
        queue: &'static str,
        /// How many calls to `perform` it took.
        attempts: u32,
    },
    /// Every permitted attempt returned `Err`.
    Failed {
        /// The queue the job named.
        queue: &'static str,
        /// How many calls to `perform` were made; this is the job's
        /// attempt limit.
        attempts: u32,
        /// The error from the last attempt. Earlier errors are not kept,
        /// as Rails' `retry_on` also reports only the final one.
        error: Error,
    },
    /// A failed attempt the job asked not to retry, via [`Job::discard_on`].
    Discarded {
        /// The queue the job named.
        queue: &'static str,
        /// How many calls to `perform` were made; the discard happened on
        /// the first failure that matched.
        attempts: u32,
        /// The error that was discarded.
        error: Error,
    },
}

impl Outcome {
    /// True when the job returned `Ok`.
    pub fn is_success(&self) -> bool {
        matches!(self, Outcome::Succeeded { .. })
    }

    /// True when the job did not return `Ok`, whether it used every attempt
    /// or was discarded on a failure.
    pub fn is_failure(&self) -> bool {
        !self.is_success()
    }

    /// True when the job failed and [`Job::discard_on`] stopped the retries.
    pub fn is_discarded(&self) -> bool {
        matches!(self, Outcome::Discarded { .. })
    }

    /// The queue the job named.
    pub fn queue(&self) -> &'static str {
        match self {
            Outcome::Succeeded { queue, .. }
            | Outcome::Failed { queue, .. }
            | Outcome::Discarded { queue, .. } => queue,
        }
    }

    /// How many times `perform` was called.
    pub fn attempts(&self) -> u32 {
        match self {
            Outcome::Succeeded { attempts, .. }
            | Outcome::Failed { attempts, .. }
            | Outcome::Discarded { attempts, .. } => *attempts,
        }
    }

    /// The final error, or `None` for a job that succeeded.
    pub fn error(&self) -> Option<&Error> {
        match self {
            Outcome::Succeeded { .. } => None,
            Outcome::Failed { error, .. } | Outcome::Discarded { error, .. } => Some(error),
        }
    }
}
