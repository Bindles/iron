//! Mail delivery for recovery, confirmation, unlock and magic links.
//!
//! The core composes the message and the host delivers it. Every auth message
//! has a plain-text body and an HTML body; the composition lives in
//! `mail_templates.rs`. The default mailer discards every message, so a test
//! that does not exercise mail needs no provider. [`MemoryMailer`] keeps them
//! for tests and local development.

use std::fmt;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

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

impl fmt::Debug for Email {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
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

/// A mail delivery failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailerError(pub String);

impl fmt::Display for MailerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for MailerError {}

/// Delivers the messages auth produces.
///
/// A real application supplies an adapter for its provider. The core has no
/// network client and no background worker.
#[async_trait]
pub trait Mailer: Send + Sync {
    /// Deliver one message, or report why it could not be delivered.
    async fn deliver(&self, email: Email) -> Result<(), MailerError>;
}

/// The mailer used when the host supplies none. It discards every message.
#[derive(Debug, Clone, Default)]
pub struct NoopMailer;

#[async_trait]
impl Mailer for NoopMailer {
    async fn deliver(&self, _email: Email) -> Result<(), MailerError> {
        Ok(())
    }
}

/// A mailer that keeps messages in memory.
///
/// Clone it before handing it to [`Auth`](crate::Auth); every clone reads the
/// same mailbox.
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
    async fn deliver(&self, email: Email) -> Result<(), MailerError> {
        self.messages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(email);
        Ok(())
    }
}
