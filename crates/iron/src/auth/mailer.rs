use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::Result;

/// One message the auth service wants delivered.
#[derive(Clone, PartialEq, Eq)]
pub struct Email {
    /// The recipient.
    pub to: String,
    /// The subject line.
    pub subject: String,
    /// The plain-text body, including the action link.
    pub body: String,
    /// The HTML body, when the message has one.
    ///
    /// Auth mail sets both parts. A message built by hand may set only
    /// `body`; a transport then sends text only.
    pub html: Option<String>,
    /// The token flow that produced it: `reset_password`, `confirmation`,
    /// `unlock`, `magic_link` or `security` for an owner notification.
    pub purpose: String,
}

impl std::fmt::Debug for Email {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Email")
            .field("to", &self.to)
            .field("subject", &self.subject)
            .field("purpose", &self.purpose)
            .field("body", &"[redacted]")
            .field("html", &self.html.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

/// Delivers the messages auth produces.
///
/// The default implementation discards them, which is useful for a test that
/// never exercises recovery. A real application supplies an adapter for its
/// mail provider; the auth module deliberately has no network client and no
/// background worker of its own.
#[async_trait]
pub trait Mailer: Send + Sync {
    /// Deliver one message, or report why it could not be delivered.
    async fn deliver(&self, email: Email) -> Result<()>;

    /// The in-memory mailbox behind this mailer, when it has one.
    ///
    /// This exists so tests and a development server can inspect what the
    /// service tried to send without parsing a provider's API response.
    fn memory(&self) -> Option<&MemoryMailer> {
        None
    }
}

/// A mailer that accepts every message and discards it.
///
/// Use it only when the application does not offer password reset,
/// confirmation, unlock or magic-link flows.
#[derive(Debug, Clone, Default)]
pub struct NoopMailer;

#[async_trait]
impl Mailer for NoopMailer {
    async fn deliver(&self, _email: Email) -> Result<()> {
        Ok(())
    }
}

/// A mailer that keeps messages in memory.
///
/// This is the intended tool for tests and local development. Clone it before
/// handing it to [`Auth`](super::Auth); every clone reads the same mailbox.
///
/// ```
/// # use iron::auth::{Email, Mailer, MemoryMailer};
/// # #[tokio::main]
/// # async fn main() -> iron::Result<()> {
/// let mailer = MemoryMailer::new();
/// mailer.deliver(Email {
///     to: "ada@example.com".to_string(),
///     subject: "Hello".to_string(),
///     body: "There".to_string(),
///     html: None,
///     purpose: "confirmation".to_string(),
/// }).await?;
/// assert_eq!(mailer.messages().len(), 1);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Default)]
pub struct MemoryMailer {
    messages: Arc<Mutex<Vec<Email>>>,
}

impl MemoryMailer {
    /// An empty mailbox.
    pub fn new() -> MemoryMailer {
        MemoryMailer::default()
    }

    /// A copy of every delivered message, in delivery order.
    pub fn messages(&self) -> Vec<Email> {
        self.messages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// The most recent message, if any.
    pub fn last(&self) -> Option<Email> {
        self.messages().into_iter().next_back()
    }

    /// The most recent message for a token flow, e.g. `reset_password`.
    pub fn last_for(&self, purpose: &str) -> Option<Email> {
        self.messages()
            .into_iter()
            .rev()
            .find(|message| message.purpose == purpose)
    }

    /// Forget every message.
    pub fn clear(&self) {
        self.messages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}

#[async_trait]
impl Mailer for MemoryMailer {
    async fn deliver(&self, email: Email) -> Result<()> {
        self.messages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(email);
        Ok(())
    }

    fn memory(&self) -> Option<&MemoryMailer> {
        Some(self)
    }
}
