//! Rails' `deliver_later`: render now, send from a job.
//!
//! [`DeliverLater`] is the job [`Mailer::deliver_later`](crate::Mailer::deliver_later)
//! enqueues. The message is rendered before the job is handed over, so a
//! missing template is an error at the call site rather than a job that
//! fails in a worker with no request to report it to. That is also how
//! Rails' `deliver_later` behaves: the mailer action runs immediately and
//! only the transport call is deferred.
//!
//! The job is deliberately not serialisable (`JobCodec`): an SMTP message
//! plus a transport is not a payload this crate writes to disk. It can
//! therefore run from [`MemoryAdapter`](iron_jobs::MemoryAdapter) or
//! [`InlineAdapter`](iron_jobs::InlineAdapter); a persistent adapter reports
//! that it cannot store it. A durable delivery queue needs a job that names
//! the mailer action and its arguments, which is a different design and is
//! not part of this crate.

use iron::{Error, Result};
use iron_jobs::{Job, Queue};

use crate::{Mail, Mailer, SmtpTransport, Transport};

/// The job a [`Mailer::deliver_later`] call enqueues.
///
/// The queue is `"mail"`, so a worker can run mail separately from the
/// application's default queue. It has no retries: an SMTP failure is
/// ambiguous (the server may have accepted the message before the
/// connection failed), and a retry can therefore send it twice. Rails'
/// `deliver_later` also retries only through its own queue's policy.
///
/// The constructor is private: [`Mailer::deliver_later`] builds this value and
/// hands it to the queue, so an example cannot name one it made itself. This
/// is the reason the `Examples` sections below are `ignore`d.
///
/// ```ignore
/// // A `DeliverLater` comes from `Mailer::deliver_later`:
/// welcome.deliver_later(&views, &queue, &transport)?;
/// ```
pub struct DeliverLater {
    mail: Mail,
    transport: SmtpTransport,
}

impl DeliverLater {
    pub(crate) fn new(mail: Mail, transport: SmtpTransport) -> DeliverLater {
        DeliverLater { mail, transport }
    }

    /// The message this job will send.
    ///
    /// ```ignore
    /// let mail = job.mail();
    /// ```
    ///
    /// `ignore`d because [`DeliverLater`] has no public constructor.
    pub fn mail(&self) -> &Mail {
        &self.mail
    }

    /// The transport this job will use.
    ///
    /// ```ignore
    /// let transport = job.transport();
    /// ```
    ///
    /// `ignore`d because [`DeliverLater`] has no public constructor.
    pub fn transport(&self) -> &SmtpTransport {
        &self.transport
    }
}

impl std::fmt::Debug for DeliverLater {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DeliverLater")
            .field("mail", &self.mail)
            .field("transport", &self.transport)
            .finish()
    }
}

impl Job for DeliverLater {
    fn queue(&self) -> &'static str {
        "mail"
    }

    fn max_attempts(&self) -> u32 {
        1
    }

    fn perform(&mut self) -> Result<()> {
        let mail = self.mail.clone();
        let transport = self.transport.clone();

        // `Job::perform` is synchronous, while `Transport::deliver` is async.
        // A runtime cannot be created on the worker's thread from inside
        // `perform_one` (that would panic), so the send runs on its own OS
        // thread with a current-thread runtime. One delivery costs one
        // short-lived thread on this in-process path; a transport that is
        // already synchronous does not need it, but SMTP is the transport
        // `deliver_later` accepts.
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| {
                    Error::internal(format!("could not start the mail runtime: {error}"))
                })?;
            runtime.block_on(transport.deliver(&mail))
        })
        .join()
        .map_err(|_| Error::internal("the mail delivery thread panicked"))?
    }
}

/// Render the message and hand it to `queue` without awaiting the transport.
///
/// This is [`Mailer::deliver_later`]; the free function exists so a caller
/// that already has the mailer value can call it without the trait in scope.
///
/// ```no_run
/// use iron::view::ViewEngine;
/// use iron_jobs::{MemoryAdapter, Queue};
/// use iron_mail::{deliver_later, Mailer, SmtpTransport};
///
/// # struct Welcome;
/// # impl Mailer for Welcome {
/// #     fn action(&self) -> &'static str { "welcome" }
/// #     fn from(&self) -> String { "hello@example.com".into() }
/// #     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
/// #     fn subject(&self) -> String { "Welcome".into() }
/// #     fn text_body(&self) -> Option<String> { Some("Hello".into()) }
/// # }
/// # fn main() -> iron::Result<()> {
/// let views = ViewEngine::new("views", false);
/// let queue = Queue::new(MemoryAdapter::new());
/// let transport = SmtpTransport::new("smtp.example.com:587");
/// deliver_later(&Welcome, &views, &queue, &transport)?;
/// # Ok(())
/// # }
/// ```
pub fn deliver_later<M: Mailer + ?Sized>(
    mailer: &M,
    views: &iron::view::ViewEngine,
    queue: &Queue,
    transport: &SmtpTransport,
) -> Result<()> {
    mailer.deliver_later(views, queue, transport)
}
