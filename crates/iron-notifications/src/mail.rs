//! Mail delivery through `iron-mail`.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use iron::{Error, Result};
use iron_mail::{Mail, Transport};

use crate::{Notification, RenderedNotification};

type MailSender =
    Arc<dyn Fn(Mail) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync>;

/// Delivers notifications as email through an [`iron_mail::Transport`].
///
/// The rendered title becomes the subject, the rendered body becomes the
/// `text/plain` body, and the recipient email comes from
/// [`Notification::to_email`]. The transport is held behind an `Arc`, so a
/// test can keep an `Arc<TestTransport>` or `Arc<MemoryTransport>` handle and
/// inspect its deliveries after a notification is sent. Any transport that
/// implements [`iron_mail::Transport`] works, including [`iron_mail::SmtpTransport`].
///
/// Messages are plain text only: notifications do not have HTML bodies,
/// attachments or separate templates. An application that needs those should
/// keep using `iron-mail` mailers directly. A notification without a recipient
/// email fails this channel with an unprocessable error; a message that fails
/// [`Mail::validate`] (bad addresses, header injection in the title) fails the
/// same way before the transport is called.
///
/// ```
/// use std::sync::Arc;
///
/// use iron_mail::TestTransport;
/// use iron_notifications::{MailChannel, Notification};
///
/// # #[tokio::main]
/// # async fn main() -> iron::Result<()> {
/// let transport = Arc::new(TestTransport::new());
/// let channel = MailChannel::new(transport.clone(), "hello@example.com");
/// let notification = Notification::new("user-1", "comment", "New comment", "Ada replied")
///     .to_email("ada@example.com")
///     .via_mail();
/// let rendered = notification.render(None)?;
/// channel.deliver(&notification, &rendered).await?;
/// assert_eq!(transport.deliveries().len(), 1);
/// assert_eq!(transport.deliveries()[0].subject(), "New comment");
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct MailChannel {
    from: String,
    send: MailSender,
}

impl fmt::Debug for MailChannel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MailChannel")
            .field("from", &self.from)
            .finish_non_exhaustive()
    }
}

impl MailChannel {
    /// Build a mail channel around a shared transport and a sender address.
    ///
    /// `from` is passed to [`iron_mail::Mail::new`] and validated with the
    /// message. It may be a plain address or a `Name <address>` form supported
    /// by `iron-mail`.
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use iron_mail::MemoryTransport;
    /// use iron_notifications::MailChannel;
    ///
    /// let channel = MailChannel::new(Arc::new(MemoryTransport::new()), "hello@example.com");
    /// assert_eq!(channel.from(), "hello@example.com");
    /// ```
    pub fn new<T>(transport: Arc<T>, from: impl Into<String>) -> MailChannel
    where
        T: Transport + 'static,
    {
        let send = move |mail: Mail| -> Pin<Box<dyn Future<Output = Result<()>> + Send>> {
            let transport = Arc::clone(&transport);
            Box::pin(async move { transport.deliver(&mail).await })
        };
        MailChannel {
            from: from.into(),
            send: Arc::new(send),
        }
    }

    /// The sender address given at construction.
    pub fn from(&self) -> &str {
        &self.from
    }

    /// Build and validate the message for a notification without sending it.
    ///
    /// Returns an unprocessable error when the notification has no recipient
    /// email or when `iron-mail`'s validation rejects the resulting message.
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use iron_mail::TestTransport;
    /// use iron_notifications::{MailChannel, Notification};
    ///
    /// let channel = MailChannel::new(Arc::new(TestTransport::new()), "hello@example.com");
    /// let notification = Notification::new("user-1", "comment", "New comment", "Ada replied")
    ///     .to_email("ada@example.com");
    /// let rendered = notification.render(None).unwrap();
    /// let mail = channel.build_mail(&notification, &rendered).unwrap();
    /// assert_eq!(mail.from(), "hello@example.com");
    /// assert_eq!(mail.to(), &["ada@example.com"]);
    /// assert_eq!(mail.text(), Some("Ada replied"));
    /// ```
    pub fn build_mail(
        &self,
        notification: &Notification,
        rendered: &RenderedNotification,
    ) -> Result<Mail> {
        let email = notification
            .recipient_email()
            .map(str::trim)
            .filter(|email| !email.is_empty())
            .ok_or_else(|| {
                Error::unprocessable(format!(
                    "notification `{}` requests mail delivery but has no recipient email address",
                    rendered.id()
                ))
            })?;
        let mail = Mail::new(
            self.from.clone(),
            [email.to_string()],
            rendered.title().to_string(),
        )
        .with_text(rendered.body().to_string());
        mail.validate().map_err(|error| {
            Error::unprocessable(format!(
                "the mail for notification `{}` is invalid: {}",
                rendered.id(),
                error.message()
            ))
        })?;
        Ok(mail)
    }

    /// Build the message and deliver it through the transport.
    ///
    /// A transport error is returned unchanged so the notifier can report its
    /// message in the delivery report.
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use iron_mail::MemoryTransport;
    /// use iron_notifications::{MailChannel, Notification};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let transport = Arc::new(MemoryTransport::new());
    /// let channel = MailChannel::new(transport.clone(), "hello@example.com");
    /// let notification = Notification::new("user-1", "comment", "New comment", "Ada replied")
    ///     .to_email("ada@example.com");
    /// let rendered = notification.render(None)?;
    /// channel.deliver(&notification, &rendered).await?;
    /// assert_eq!(transport.last().unwrap().subject(), "New comment");
    /// # Ok(())
    /// # }
    /// ```
    pub async fn deliver(
        &self,
        notification: &Notification,
        rendered: &RenderedNotification,
    ) -> Result<()> {
        let mail = self.build_mail(notification, rendered)?;
        (self.send)(mail).await
    }
}
