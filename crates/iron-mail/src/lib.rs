//! Rails' `ActionMailer` for iron: mailers, messages and delivery.
//!
//! A mailer is the class that builds a message; a transport is where the
//! message goes. Delivery is an explicit call, as it is in Rails, so a test
//! can capture what would have been sent instead of opening a socket.
//!
//! ```ignore
//! struct Welcome { user: User }
//!
//! impl iron_mail::Mailer for Welcome {
//!     fn action(&self) -> &'static str { "welcome" }
//!     fn from(&self) -> String { "hello@example.com".into() }
//!     fn to(&self) -> Vec<String> { vec![self.user.email.clone()] }
//!     fn subject(&self) -> String { "Welcome".into() }
//!     fn assigns(&self) -> iron::view::Assigns {
//!         let mut assigns = iron::view::Assigns::new();
//!         assigns.insert("user".into(), json!(self.user));
//!         assigns
//!     }
//! }
//!
//! let transport = iron_mail::TestTransport::new();
//! Welcome { user }.deliver(&views, &transport).await?;
//! assert_eq!(transport.deliveries().len(), 1);
//! ```
//!
//! That example is `ignore`d because `User` and the view directory are the
//! application's, not this crate's.
//!
//! ## What is Rails-shaped
//!
//! | Rails | iron-mail |
//! |---|---|
//! | `UserMailer.welcome(user)` | a type implementing [`Mailer`] |
//! | `app/views/user_mailer/welcome.text.erb` | `views/user_mailer/welcome.text.erb` |
//! | `app/views/user_mailer/welcome.html.erb` | `views/user_mailer/welcome.html.erb` |
//! | `mail(from:, to:, subject:)` | [`Mailer::from`], [`Mailer::to`], [`Mailer::subject`] |
//! | `deliver_now` | [`Mailer::deliver`] |
//! | `deliver_later` | [`Mailer::deliver_later`] with an `iron_jobs::Queue` |
//! | queued auth mail | [`QueuedAuthMailer`] and [`AuthMailJob`] with an inline fallback |
//! | `delivery_method = :smtp` | [`SmtpTransport`] |
//! | `enable_starttls_auto` | [`SmtpTransport::starttls`] |
//! | `delivery_method = :test` | [`TestTransport`] |
//! | `ActionMailer::Base.deliveries` | [`TestTransport::deliveries`] |
//! | `attachments["report.pdf"] = File.read(...)` | [`Mail::attach`] |
//! | SMTP username and password | [`SmtpTransport::with_credentials`] |
//!
//! ## What is deliberately not here
//!
//! * **TLS is STARTTLS, and plain remains the default.** [`SmtpTransport`]
//!   speaks plain SMTP unless [`SmtpTransport::starttls`] is called; that
//!   method requires the server to advertise STARTTLS and fails rather than
//!   falling back to plaintext. The certificate is checked against the public
//!   webpki roots, or a caller-supplied `rustls::ClientConfig` through
//!   [`SmtpTransport::with_tls_config`] for a private CA. `AUTH PLAIN`
//!   credentials are base64, not encryption, so use `starttls()` or
//!   `implicit_tls()` over a network. Implicit TLS (SMTP over TLS from the
//!   first byte, usually port 465) is [`SmtpTransport::implicit_tls`]: it
//!   handshakes before the greeting and never falls back to plaintext.
//! * **`deliver_later` is only as durable as its queue.**
//!   [`Mailer::deliver_later`] renders the message now and enqueues it on the
//!   `"mail"` queue; the job is not serialisable, so it runs from an
//!   in-process adapter and a persistent adapter reports that it cannot store
//!   it. The job sends on its own short-lived thread because `Job::perform`
//!   is synchronous while the transport is async.
//! * **Attachments and encoded words are supported, with two shape choices.**
//!   Attachments make the message `multipart/mixed` and are base64-encoded;
//!   a non-ASCII subject or display name becomes an RFC 2047 encoded word,
//!   and a non-ASCII attachment filename uses RFC 2231's `filename*`. Extra
//!   headers are written as given: encoding a structured header such as
//!   `References` could change its meaning.
//! * **No implicit template.** A mailer with no body override and no template
//!   file is an error that names both expected paths. Rails raises a missing
//!   template too, so a typo does not send an empty message.

#![allow(async_fn_in_trait)]
// `Transport::deliver` is awaited by a concrete transport, never `dyn Transport`; the same reason `iron::Model` allows it.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod auth_mail_job;
mod auth_mailer;
mod later;
mod mail;
mod mailer;
mod transport;

pub use auth_mail_job::{AuthMailJob, QueuedAuthMailer, AUTH_MAIL_QUEUE};
pub use auth_mailer::AuthMailer;
pub use later::{deliver_later, DeliverLater};
pub use mail::Mail;
pub use mailer::Mailer;
pub use transport::{MemoryTransport, SmtpTransport, TestTransport, Transport};
