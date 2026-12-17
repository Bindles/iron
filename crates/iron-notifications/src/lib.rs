//! In-app, mail and realtime notifications for iron.
//!
//! `iron-notifications` is the delivery fan-out battery: an application builds
//! one [`Notification`], and a [`Notifier`] delivers it to the recipient's
//! inbox, as email through [`iron-mail`], and as a realtime broadcast through
//! [`iron-cable`]. It uses the shared [`iron-i18n`] catalogs for localized
//! text and [`iron-jobs`] for background delivery.
//!
//! | Rails / Noticed | iron-notifications |
//! |---|---|
//! | `notify(recipient, Notification)` | [`Notification::new`] + [`Notifier::notify`] |
//! | `deliver_by :database` (in-app) | [`Channel::InApp`] + [`Store`] / [`MemoryStore`] |
//! | `deliver_by :email` | [`Channel::Mail`] + [`MailChannel`] |
//! | `deliver_by :action_cable` | [`Channel::Realtime`] + [`CableRealtime`] |
//! | `deliver_later` | [`Notifier::notify_later`] with an `iron_jobs::Queue` |
//! | `I18n.t` title and body | translation keys, locale, count and variables via [`iron_i18n::Translations`] |
//! | per-delivery method result | [`DeliveryReport`] with one [`ChannelDelivery`] per channel |
//!
//! ## Example
//!
//! ```
//! use std::sync::Arc;
//!
//! use iron_mail::MemoryTransport;
//! use iron_notifications::{
//!     Channel, MailChannel, MemoryStore, Notification, Notifier, Store,
//! };
//!
//! # #[tokio::main]
//! # async fn main() -> iron::Result<()> {
//! let store = MemoryStore::new();
//! let transport = Arc::new(MemoryTransport::new());
//! let notifier = Notifier::new(store.clone())
//!     .with_mail(MailChannel::new(transport.clone(), "hello@example.com"));
//!
//! let notification = Notification::new("user-42", "comment", "New comment", "Ada replied")
//!     .to_email("ada@example.com")
//!     .with_data(serde_json::json!({ "post_id": 42 }))
//!     .via_mail();
//! let report = notifier.notify(notification).await?;
//!
//! assert!(report.is_success());
//! assert!(report.stored_notification().is_some());
//! assert_eq!(store.unread_count("user-42")?, 1);
//! assert_eq!(transport.deliveries().len(), 1);
//! assert_eq!(transport.deliveries()[0].subject(), "New comment");
//! assert!(matches!(
//!     report.outcome(Channel::InApp),
//!     Some(iron_notifications::ChannelOutcome::Delivered { .. })
//! ));
//! # Ok(())
//! # }
//! ```
//!
//! ## Channels
//!
//! * **In-app.** The rendered notification is inserted into a [`Store`].
//!   [`MemoryStore`] is a thread-safe inbox with per-recipient isolation,
//!   monotonic sequence numbers for newest-first listing, unread counts,
//!   idempotent mark-read and limit filters. Implement [`Store`] over a
//!   database for an inbox that survives a restart. The stored record is
//!   included in the in-app [`ChannelOutcome`].
//! * **Mail.** [`MailChannel`] holds an [`iron_mail::Transport`] and a sender
//!   address. It builds a plain-text `iron_mail::Mail` with the rendered title
//!   as subject and the rendered body as text, validates it with `iron-mail`,
//!   and awaits the transport. The recipient's address comes from
//!   [`Notification::to_email`]; missing or invalid addresses fail the mail
//!   channel before the transport is called. HTML bodies, attachments and
//!   templates stay in `iron-mail`.
//! * **Realtime.** A [`RealtimeSink`] receives the recipient and the rendered
//!   [`RenderedNotification`]. [`CableRealtime`] broadcasts the serialized
//!   notification through an [`iron_cable::Server`] on
//!   `notifications:<recipient>` (configurable prefix). The payload contains
//!   no email address, translation keys or variables. Cable broadcasts are
//!   fire-and-forget, so subscriber absence and bus publish failures are not
//!   reported by the sink; the application owns WebSocket authorization for
//!   the recipient stream.
//!
//! ## Fan-out and failure semantics
//!
//! [`Notifier::notify`] validates the notification and renders its title and
//! body once, before any channel runs. Invalid input (empty id, recipient,
//! kind or channel list) or a translation key with no translation and no
//! literal fallback returns `Err` and delivers nothing. Otherwise every
//! requested channel is attempted in order — `InApp`, then `Mail`, then
//! `Realtime` as requested — and the call returns a [`DeliveryReport`] even
//! when channels fail. A failed channel never stops the next one. A requested
//! mail or realtime channel that was not configured is reported as a failed
//! outcome, not skipped silently. There is no automatic retry inside
//! `notify`; the report exposes every failure message.
//!
//! ## Jobs and the persistence boundary
//!
//! [`Notifier::notify_later`] validates and renders eagerly, then enqueues an
//! in-process job on the `"notifications"` queue. The job runs `notify` on its
//! own short-lived thread and fails if any channel fails, with an error naming
//! the failed channels. Like `iron-mail`'s `deliver_later`, the job holds the
//! notifier's store, transports and sink and is not serializable: it works
//! with `iron-jobs`' `MemoryAdapter` and `InlineAdapter`, while a persistent
//! adapter rejects it. Retrying a partially failed job is at-least-once; the
//! in-app store's idempotency by notification id does not deduplicate mail or
//! realtime deliveries.
//!
//! ## Internationalization
//!
//! A notification carries literal title and body text and optional
//! `title_key` / `body_key`, locale, plural count and interpolation variables.
//! With translations attached via [`Notifier::with_translations`] or
//! [`Notification::render`], the shared `iron-i18n` engine resolves the key in
//! the requested locale, then the catalog's default locale, then the literal
//! text, interpolating whichever message wins. A key with an empty literal and
//! no translation is an error. Without translations configured, a key uses its
//! non-empty literal. Literal text without a key is returned unchanged.
//!
//! ## Deliberate limits
//!
//! * [`MemoryStore`] is in-process only; there is no TTL, retention policy or
//!   database adapter in this crate. The [`Store`] trait is the seam for one.
//! * Mail is plain text only, with no open/click tracking, batching or digest.
//! * Realtime streams are one per recipient; multi-device fan-out is the
//!   cable server's job, and cross-process delivery needs a cable bus.
//! * Notification kinds are application strings; this crate ships no routing
//!   table, preference centre, quiet hours or unsubscribe policy.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod mail;
mod notification;
mod notifier;
mod realtime;
mod store;

pub use mail::MailChannel;
pub use notification::{Channel, Notification, RenderedNotification};
pub use notifier::{
    ChannelDelivery, ChannelOutcome, DeliveryReport, Notifier, NOTIFICATIONS_QUEUE,
};
pub use realtime::{CableRealtime, RealtimeSink};
pub use store::{ListOptions, MemoryStore, Store, StoredNotification};
