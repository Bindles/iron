//! A bridge from [`iron::auth::Mailer`] to any [`Transport`].
//!
//! `iron` cannot depend on this crate because this crate depends on `iron`.
//! The bridge lives here instead, so an application can use the framework's
//! SMTP transport for reset, confirmation, unlock and magic links without a
//! second mail implementation.

use async_trait::async_trait;
use iron::auth::{Email, Mailer};
use iron::Result;

use crate::{Mail, Transport};

/// Delivers auth messages through an iron-mail transport.
///
/// ```no_run
/// use std::sync::Arc;
/// use iron::auth::AuthConfig;
/// use iron_mail::{AuthMailer, SmtpTransport};
///
/// # fn main() -> iron::Result<()> {
/// let transport = SmtpTransport::new("smtp.example.com:587")
///     .starttls()
///     .with_credentials("user", "secret");
/// let mailer = Arc::new(AuthMailer::new(transport, "Notes <notes@example.com>"));
/// let _config = AuthConfig {
///     // ...
///     ..AuthConfig::default()
/// };
/// // let auth = iron::auth::Auth::new_with_mailer(db, sessions, config, mailer)?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct AuthMailer<T> {
    transport: T,
    from: String,
}

impl<T> AuthMailer<T> {
    /// Send auth messages from `from` through `transport`. The transport may
    /// be [`SmtpTransport`](crate::SmtpTransport) or any other
    /// [`Transport`](crate::Transport), including a test transport.
    pub fn new(transport: T, from: impl Into<String>) -> AuthMailer<T> {
        AuthMailer {
            transport,
            from: from.into(),
        }
    }

    /// The transport this bridge delivers through.
    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// The envelope sender.
    pub fn from(&self) -> &str {
        &self.from
    }
}

impl<T> std::fmt::Debug for AuthMailer<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AuthMailer")
            .field("from", &self.from)
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl<T: Transport + 'static> Mailer for AuthMailer<T> {
    async fn deliver(&self, email: Email) -> Result<()> {
        let mut mail =
            Mail::new(self.from.clone(), [email.to], email.subject).with_text(email.body);
        if let Some(html) = email.html {
            mail = mail.with_html(html);
        }
        self.transport.deliver(&mail).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemoryTransport;

    #[tokio::test]
    async fn auth_messages_reach_the_transport() {
        let transport = MemoryTransport::new();
        let mailer = AuthMailer::new(transport, "Notes <notes@example.com>");
        mailer
            .deliver(Email {
                to: "ada@example.com".to_string(),
                subject: "Reset your password".to_string(),
                body: "Use this link: https://example.com/reset?token=abc".to_string(),
                html: None,
                purpose: "reset_password".to_string(),
            })
            .await
            .unwrap();
        let deliveries = mailer.transport().deliveries();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].to(), &["ada@example.com".to_string()]);
        assert_eq!(deliveries[0].subject(), "Reset your password");
        assert!(deliveries[0].text().unwrap().contains("token=abc"));
        assert_eq!(deliveries[0].html(), None);
    }

    #[tokio::test]
    async fn auth_messages_forward_both_bodies() {
        let transport = MemoryTransport::new();
        let mailer = AuthMailer::new(transport, "Notes <notes@example.com>");
        mailer
            .deliver(Email {
                to: "ada@example.com".to_string(),
                subject: "Reset your password".to_string(),
                body: "Use this link: https://example.com/reset?token=abc".to_string(),
                html: Some("<p>Use this link: <a href=\"https://example.com/reset?token=abc\">reset</a></p>".to_string()),
                purpose: "reset_password".to_string(),
            })
            .await
            .unwrap();
        let deliveries = mailer.transport().deliveries();
        assert_eq!(deliveries.len(), 1);
        assert!(deliveries[0].text().unwrap().contains("token=abc"));
        assert!(deliveries[0].html().unwrap().contains("<a href="));
        let message = deliveries[0].to_message().unwrap();
        assert!(message.contains("Content-Type: multipart/alternative"));
        assert!(message.contains("Content-Type: text/plain"));
        assert!(message.contains("Content-Type: text/html"));
        assert!(message.contains("token=abc"));
    }
}
