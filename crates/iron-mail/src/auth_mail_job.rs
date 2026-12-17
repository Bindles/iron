//! Queued auth mail through `iron_jobs`, with an inline fallback.
//!
//! [`AuthMailer`](crate::AuthMailer) delivers an [`iron::auth::Email`] inline:
//! the request waits for the SMTP conversation. [`QueuedAuthMailer`] hands the
//! same message to an [`iron_jobs::Queue`] instead, so a worker sends it after
//! the request returns. An inline mailer stays behind as the fallback when no
//! queue is configured or when the queue adapter refuses the hand-off.
//!
//! The job is [`AuthMailJob`]: it carries the rendered [`Email`] and the
//! [`Mailer`] handle, and runs on the `"mail"` queue. Like
//! [`DeliverLater`](crate::DeliverLater), the job is not serialisable
//! (`iron_jobs::JobCodec`): a live mailer and transport are not bytes a queue
//! file should hold. Use [`MemoryAdapter`](iron_jobs::MemoryAdapter) or
//! [`InlineAdapter`](iron_jobs::InlineAdapter) for the queue; a
//! [`FileAdapter`](iron_jobs::FileAdapter) rejects the plain job and the
//! wrapper falls back to inline delivery so auth mail is not lost.
//!
//! ```no_run
//! use std::sync::Arc;
//! use iron::auth::{AuthConfig, Mailer};
//! use iron_jobs::{MemoryAdapter, Queue};
//! use iron_mail::{AuthMailer, SmtpTransport};
//!
//! # fn main() -> iron::Result<()> {
//! let queue = Queue::new(MemoryAdapter::new());
//! let transport = SmtpTransport::new("smtp.example.com:587");
//! let mailer: Arc<dyn Mailer> = Arc::new(
//!     AuthMailer::new(transport, "Notes <notes@example.com>").queued(queue.clone()),
//! );
//! // Hand `mailer` to `Auth::new_with_mailer`; a worker drains the "mail" queue.
//! # Ok(())
//! # }
//! ```

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use iron::auth::{Email, Mailer, MemoryMailer};
use iron::{Error, Result};
use iron_jobs::{Job, Queue};

use crate::{AuthMailer, Transport};

/// The queue name shared with [`DeliverLater`](crate::DeliverLater).
pub const AUTH_MAIL_QUEUE: &str = "mail";

/// One queued auth mail delivery.
///
/// The job keeps the rendered [`Email`] (text and HTML bodies, subject,
/// recipient and purpose) and the [`Mailer`] that will send it. It runs on the
/// `"mail"` queue with one attempt: an SMTP failure is ambiguous because the
/// server may have accepted the message before the connection failed, so a
/// retry could send it twice.
///
/// Build it with [`AuthMailJob::new`] or let [`QueuedAuthMailer`] build it for
/// you. The job is not serialisable (`iron_jobs::JobCodec`), so an in-process
/// adapter such as [`MemoryAdapter`](iron_jobs::MemoryAdapter) or
/// [`InlineAdapter`](iron_jobs::InlineAdapter) runs it.
pub struct AuthMailJob {
    mailer: Arc<dyn Mailer>,
    email: Email,
    attempted: Option<Arc<AtomicBool>>,
}

impl AuthMailJob {
    /// Build a job that delivers `email` through `mailer`.
    ///
    /// ```no_run
    /// use std::sync::Arc;
    /// use iron::auth::{Email, Mailer, NoopMailer};
    /// use iron_mail::AuthMailJob;
    ///
    /// let job = AuthMailJob::new(
    ///     Arc::new(NoopMailer),
    ///     Email {
    ///         to: "ada@example.com".to_string(),
    ///         subject: "Reset your password".to_string(),
    ///         body: "Use the link".to_string(),
    ///         html: None,
    ///         purpose: "reset_password".to_string(),
    ///     },
    /// );
    /// ```
    pub fn new(mailer: Arc<dyn Mailer>, email: Email) -> AuthMailJob {
        AuthMailJob {
            mailer,
            email,
            attempted: None,
        }
    }

    fn tracked(mailer: Arc<dyn Mailer>, email: Email, attempted: Arc<AtomicBool>) -> AuthMailJob {
        AuthMailJob {
            mailer,
            email,
            attempted: Some(attempted),
        }
    }

    /// The rendered auth message this job will deliver.
    pub fn email(&self) -> &Email {
        &self.email
    }

    /// A handle to the mailer this job delivers through.
    pub fn mailer(&self) -> Arc<dyn Mailer> {
        self.mailer.clone()
    }
}

impl fmt::Debug for AuthMailJob {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuthMailJob")
            .field("email", &self.email)
            .finish_non_exhaustive()
    }
}

impl Job for AuthMailJob {
    fn queue(&self) -> &'static str {
        AUTH_MAIL_QUEUE
    }

    fn max_attempts(&self) -> u32 {
        1
    }

    fn perform(&mut self) -> Result<()> {
        if let Some(attempted) = &self.attempted {
            attempted.store(true, Ordering::SeqCst);
        }
        let mailer = self.mailer.clone();
        let email = self.email.clone();

        // `Job::perform` is synchronous while `Mailer::deliver` is async. The
        // send runs on its own thread with a current-thread runtime, as in
        // `DeliverLater`; creating a runtime on a worker thread that is already
        // inside one would panic.
        std::thread::spawn(move || -> Result<()> {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| {
                    Error::internal(format!("could not start the auth mail runtime: {error}"))
                })?;
            runtime.block_on(mailer.deliver(email))
        })
        .join()
        .map_err(|_| Error::internal("the auth mail delivery thread panicked"))?
    }
}

/// A queue-aware auth [`Mailer`] with an inline fallback.
///
/// [`QueuedAuthMailer`] hands each auth message to an [`iron_jobs::Queue`] as
/// an [`AuthMailJob`] on the `"mail"` queue. If no queue is configured, or if
/// the adapter rejects the hand-off before running the job (for example a
/// persistent [`FileAdapter`](iron_jobs::FileAdapter) refuses a job that cannot
/// be serialised), the message is delivered inline through the wrapped mailer.
/// When an adapter runs the job synchronously and the delivery fails (for
/// example [`InlineAdapter`](iron_jobs::InlineAdapter)), the error is returned
/// and inline delivery does not repeat, so a failed SMTP attempt is never sent
/// twice.
///
/// ```no_run
/// use std::sync::Arc;
/// use iron::auth::{Email, Mailer};
/// use iron_jobs::{MemoryAdapter, Queue};
/// use iron_mail::{AuthMailer, QueuedAuthMailer, TestTransport};
///
/// # async fn example() -> iron::Result<()> {
/// let queue = Queue::new(MemoryAdapter::new());
/// let base: Arc<dyn Mailer> = Arc::new(AuthMailer::new(
///     TestTransport::new(),
///     "Notes <notes@example.com>",
/// ));
/// let queued = QueuedAuthMailer::new(base, queue.clone());
/// queued
///     .deliver(Email {
///         to: "ada@example.com".to_string(),
///         subject: "Reset your password".to_string(),
///         body: "Use the link".to_string(),
///         html: None,
///         purpose: "reset_password".to_string(),
///     })
///     .await?;
/// assert_eq!(queue.len("mail"), 1);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct QueuedAuthMailer {
    mailer: Arc<dyn Mailer>,
    queue: Option<Queue>,
}

impl QueuedAuthMailer {
    /// Queue messages on `queue`, with `mailer` as the inline fallback and
    /// the worker's delivery handle.
    pub fn new(mailer: Arc<dyn Mailer>, queue: Queue) -> QueuedAuthMailer {
        QueuedAuthMailer {
            mailer,
            queue: Some(queue),
        }
    }

    /// Deliver messages inline through `mailer` without a queue.
    pub fn inline(mailer: Arc<dyn Mailer>) -> QueuedAuthMailer {
        QueuedAuthMailer {
            mailer,
            queue: None,
        }
    }

    /// Build a mailer from an optional queue.
    ///
    /// `None` behaves like [`QueuedAuthMailer::inline`].
    pub fn with_optional_queue(mailer: Arc<dyn Mailer>, queue: Option<Queue>) -> QueuedAuthMailer {
        QueuedAuthMailer { mailer, queue }
    }

    /// Add a queue to an inline mailer.
    pub fn with_queue(mut self, queue: Queue) -> QueuedAuthMailer {
        self.queue = Some(queue);
        self
    }

    /// Remove the queue and keep only inline delivery.
    pub fn without_queue(mut self) -> QueuedAuthMailer {
        self.queue = None;
        self
    }

    /// The configured queue, if any.
    pub fn queue(&self) -> Option<&Queue> {
        self.queue.as_ref()
    }

    /// The wrapped mailer used for workers and the inline fallback.
    pub fn mailer(&self) -> &Arc<dyn Mailer> {
        &self.mailer
    }
}

impl fmt::Debug for QueuedAuthMailer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("QueuedAuthMailer")
            .field("queued", &self.queue.is_some())
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl Mailer for QueuedAuthMailer {
    async fn deliver(&self, email: Email) -> Result<()> {
        if let Some(queue) = &self.queue {
            let attempted = Arc::new(AtomicBool::new(false));
            let job = AuthMailJob::tracked(self.mailer.clone(), email.clone(), attempted.clone());
            match queue.enqueue(job) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    if attempted.load(Ordering::SeqCst) {
                        // The adapter ran the job synchronously and it failed.
                        // Falling back here would attempt delivery twice.
                        return Err(error);
                    }
                    // The queue refused the hand-off before any attempt; fall
                    // through to inline delivery so the auth message is not lost.
                }
            }
        }
        self.mailer.deliver(email).await
    }

    fn memory(&self) -> Option<&MemoryMailer> {
        self.mailer.memory()
    }
}

impl<T: Transport + 'static> AuthMailer<T> {
    /// Wrap this bridge in a queue-aware mailer.
    ///
    /// This is shorthand for `QueuedAuthMailer::new(Arc::new(self), queue)`.
    pub fn queued(self, queue: Queue) -> QueuedAuthMailer {
        QueuedAuthMailer::new(Arc::new(self), queue)
    }
}
