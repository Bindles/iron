//! Fan-out, per-channel outcomes and background delivery.

use std::sync::Arc;

use iron::{Error, Result};
use iron_i18n::Translations;
use iron_jobs::{Job, Queue};
use serde::{Deserialize, Serialize};

use crate::{Channel, MailChannel, Notification, RealtimeSink, Store, StoredNotification};

/// The queue [`Notifier::notify_later`] enqueues jobs on.
pub const NOTIFICATIONS_QUEUE: &str = "notifications";

/// What happened on one requested channel.
///
/// Every requested channel gets one outcome. `Delivered` with a stored
/// notification is the in-app channel; `Delivered` with `notification: None`
/// is mail or realtime. A failure carries the underlying error message and
/// never stops the other channels from being attempted.
///
/// ```
/// use iron_notifications::ChannelOutcome;
///
/// let delivered = ChannelOutcome::Delivered { notification: None };
/// assert!(matches!(delivered, ChannelOutcome::Delivered { .. }));
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ChannelOutcome {
    /// The channel accepted the notification.
    Delivered {
        /// The stored in-app notification for the in-app channel, or `None`
        /// for the mail and realtime channels.
        notification: Option<StoredNotification>,
    },
    /// The channel rejected the notification or was not configured.
    Failed {
        /// The reason the channel failed, from the underlying error or the
        /// notifier's configuration check.
        message: String,
    },
}

/// The outcome for one requested channel.
///
/// ```
/// use iron_notifications::{Channel, ChannelDelivery, ChannelOutcome};
///
/// let delivery = ChannelDelivery::new(
///     Channel::InApp,
///     ChannelOutcome::Delivered { notification: None },
/// );
/// assert_eq!(delivery.channel(), Channel::InApp);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelDelivery {
    channel: Channel,
    outcome: ChannelOutcome,
}

impl ChannelDelivery {
    /// Pair a channel with its outcome.
    pub fn new(channel: Channel, outcome: ChannelOutcome) -> ChannelDelivery {
        ChannelDelivery { channel, outcome }
    }

    /// The channel this outcome belongs to.
    pub fn channel(&self) -> Channel {
        self.channel
    }

    /// What happened on the channel.
    pub fn outcome(&self) -> &ChannelOutcome {
        &self.outcome
    }
}

/// The result of one [`Notifier::notify`] call.
///
/// The report holds one [`ChannelDelivery`] per requested channel in the
/// notification's channel order. It is returned for both full success and
/// partial failure; channel failures are visible in the report instead of
/// aborting the call. Input validation and translation errors make `notify`
/// itself return an error before any channel runs.
///
/// ```
/// use iron_notifications::{Channel, ChannelDelivery, ChannelOutcome, DeliveryReport};
///
/// let report = DeliveryReport::new(
///     "notification-1",
///     vec![ChannelDelivery::new(
///         Channel::InApp,
///         ChannelOutcome::Delivered { notification: None },
///     )],
/// );
/// assert!(report.is_success());
/// assert_eq!(report.notification_id(), "notification-1");
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeliveryReport {
    notification_id: String,
    deliveries: Vec<ChannelDelivery>,
}

impl DeliveryReport {
    /// Build a report from a notification id and channel outcomes.
    pub fn new(
        notification_id: impl Into<String>,
        deliveries: Vec<ChannelDelivery>,
    ) -> DeliveryReport {
        DeliveryReport {
            notification_id: notification_id.into(),
            deliveries,
        }
    }

    /// The stable id of the notification that was delivered.
    pub fn notification_id(&self) -> &str {
        &self.notification_id
    }

    /// Every requested channel's outcome, in the notification's channel order.
    pub fn deliveries(&self) -> &[ChannelDelivery] {
        &self.deliveries
    }

    /// The outcome for one channel, when that channel was requested.
    pub fn outcome(&self, channel: Channel) -> Option<&ChannelOutcome> {
        self.deliveries
            .iter()
            .find(|delivery| delivery.channel() == channel)
            .map(ChannelDelivery::outcome)
    }

    /// The stored in-app notification, when in-app delivery succeeded.
    pub fn stored_notification(&self) -> Option<&StoredNotification> {
        match self.outcome(Channel::InApp) {
            Some(ChannelOutcome::Delivered {
                notification: Some(stored),
            }) => Some(stored),
            _ => None,
        }
    }

    /// Whether every requested channel was delivered.
    pub fn is_success(&self) -> bool {
        self.deliveries
            .iter()
            .all(|delivery| matches!(delivery.outcome(), ChannelOutcome::Delivered { .. }))
    }

    /// Every failed channel and its message, in delivery order.
    pub fn failures(&self) -> impl Iterator<Item = (Channel, &str)> + '_ {
        self.deliveries.iter().filter_map(|delivery| {
            if let ChannelOutcome::Failed { message } = delivery.outcome() {
                Some((delivery.channel(), message.as_str()))
            } else {
                None
            }
        })
    }
}

/// Delivers notifications to the in-app inbox, mail and realtime channels.
///
/// A notifier holds a [`Store`], an optional [`MailChannel`], an optional
/// [`RealtimeSink`] and an optional shared [`Translations`] catalog. Clones
/// are cheap and share the same store, channels and catalog.
///
/// # Delivery order and failures
///
/// [`notify`](Notifier::notify) first validates the notification and renders
/// its title and body once. A validation or translation error returns `Err`
/// before any channel runs, so a broken notification is never half-delivered.
/// It then attempts each requested channel in the notification's channel order
/// (`InApp`, `Mail`, `Realtime`) and returns a [`DeliveryReport`] even when a
/// channel fails. A mail or realtime channel that is requested but not
/// configured is a failure for that channel; so is mail requested without a
/// recipient email. Other channels still run and the report carries every
/// failure message.
///
/// The in-app channel stores the rendered notification and returns the stored
/// record in its outcome. Mail renders a plain-text message with the title as
/// subject and the body as text. Realtime passes the rendered notification to
/// the sink. Requesting no channels at all is a bad-request error.
///
/// ```
/// use std::sync::Arc;
///
/// use iron_mail::TestTransport;
/// use iron_notifications::{Channel, MailChannel, MemoryStore, Notification, Notifier, Store};
///
/// # #[tokio::main]
/// # async fn main() -> iron::Result<()> {
/// let store = MemoryStore::new();
/// let transport = Arc::new(TestTransport::new());
/// let notifier = Notifier::new(store.clone())
///     .with_mail(MailChannel::new(transport.clone(), "hello@example.com"));
/// let notification = Notification::new("user-42", "comment", "New comment", "Ada replied")
///     .to_email("ada@example.com")
///     .via_mail();
/// let report = notifier.notify(notification).await?;
/// assert!(report.is_success());
/// assert!(matches!(report.outcome(Channel::InApp), Some(_)));
/// assert_eq!(store.unread_count("user-42")?, 1);
/// assert_eq!(transport.deliveries().len(), 1);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Notifier {
    store: Arc<dyn Store>,
    mail: Option<MailChannel>,
    realtime: Option<Arc<dyn RealtimeSink>>,
    translations: Option<Arc<Translations>>,
}

impl Notifier {
    /// Create a notifier over a store, with no mail or realtime channel and no
    /// translations.
    ///
    /// A notification that requests mail or realtime on this notifier gets a
    /// failed outcome for each unconfigured channel while in-app delivery
    /// still runs. Add channels with [`with_mail`](Notifier::with_mail) and
    /// [`with_realtime`](Notifier::with_realtime).
    ///
    /// ```
    /// use iron_notifications::{MemoryStore, Notifier};
    ///
    /// let notifier = Notifier::new(MemoryStore::new());
    /// let _clone = notifier.clone();
    /// ```
    pub fn new(store: impl Store + 'static) -> Notifier {
        Notifier {
            store: Arc::new(store),
            mail: None,
            realtime: None,
            translations: None,
        }
    }

    /// Attach a mail channel.
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use iron_mail::TestTransport;
    /// use iron_notifications::{MailChannel, MemoryStore, Notifier};
    ///
    /// let notifier = Notifier::new(MemoryStore::new())
    ///     .with_mail(MailChannel::new(Arc::new(TestTransport::new()), "hello@example.com"));
    /// ```
    pub fn with_mail(mut self, channel: MailChannel) -> Notifier {
        self.mail = Some(channel);
        self
    }

    /// Attach a realtime sink.
    ///
    /// The sink can be a [`crate::CableRealtime`], an `Arc` around one, or any
    /// custom [`RealtimeSink`].
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use iron_cable::Server;
    /// use iron_notifications::{CableRealtime, MemoryStore, Notifier};
    ///
    /// let notifier = Notifier::new(MemoryStore::new())
    ///     .with_realtime(CableRealtime::new(Arc::new(Server::new())));
    /// ```
    pub fn with_realtime<S>(mut self, sink: S) -> Notifier
    where
        S: RealtimeSink + 'static,
    {
        self.realtime = Some(Arc::new(sink));
        self
    }

    /// Attach shared translation catalogs used to render title and body keys.
    ///
    /// Without translations, a translation key falls back to its non-empty
    /// literal text. With translations, lookup follows the shared
    /// [`iron_i18n::Translations`] rules: requested locale, default locale,
    /// then literal fallback, with interpolation applied to the winning
    /// message.
    ///
    /// ```
    /// use iron_i18n::Translations;
    /// use iron_notifications::{MemoryStore, Notifier};
    ///
    /// let mut translations = Translations::new("en");
    /// translations.insert("en", "alerts.hello", "Hello, %{name}");
    /// let notifier = Notifier::new(MemoryStore::new()).with_translations(translations);
    /// ```
    pub fn with_translations(mut self, translations: Translations) -> Notifier {
        self.translations = Some(Arc::new(translations));
        self
    }

    /// The configured translation catalogs, when any.
    pub fn translations(&self) -> Option<&Translations> {
        self.translations.as_deref()
    }

    /// Deliver a notification to every channel it requests.
    ///
    /// Validation and rendering happen once, before any channel. Each
    /// requested channel then gets an outcome in the returned report; a failed
    /// channel does not stop the channels after it. `Err` means the
    /// notification itself was invalid or could not be rendered, and no
    /// channel ran.
    ///
    /// ```
    /// use iron_notifications::{ChannelOutcome, MemoryStore, Notification, Notifier, Store};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let store = MemoryStore::new();
    /// let notifier = Notifier::new(store.clone());
    /// let notification = Notification::new("user-1", "welcome", "Welcome", "Hello");
    /// let report = notifier.notify(notification).await?;
    /// assert!(report.is_success());
    /// assert!(matches!(
    ///     report.outcome(iron_notifications::Channel::InApp),
    ///     Some(ChannelOutcome::Delivered { notification: Some(_) })
    /// ));
    /// assert_eq!(store.unread_count("user-1")?, 1);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn notify(&self, notification: Notification) -> Result<DeliveryReport> {
        notification.validate()?;
        let rendered = notification.render(self.translations.as_deref())?;
        let mut deliveries = Vec::with_capacity(notification.channels().len());
        for channel in notification.channels().iter().copied() {
            let outcome = match channel {
                Channel::InApp => match self.store.insert(&rendered) {
                    Ok(stored) => ChannelOutcome::Delivered {
                        notification: Some(stored),
                    },
                    Err(error) => ChannelOutcome::Failed {
                        message: error.message().to_string(),
                    },
                },
                Channel::Mail => match &self.mail {
                    None => ChannelOutcome::Failed {
                        message: "mail channel is not configured".to_string(),
                    },
                    Some(mail) => match mail.deliver(&notification, &rendered).await {
                        Ok(()) => ChannelOutcome::Delivered { notification: None },
                        Err(error) => ChannelOutcome::Failed {
                            message: error.message().to_string(),
                        },
                    },
                },
                Channel::Realtime => match &self.realtime {
                    None => ChannelOutcome::Failed {
                        message: "realtime channel is not configured".to_string(),
                    },
                    Some(sink) => match sink.publish(rendered.recipient(), &rendered) {
                        Ok(()) => ChannelOutcome::Delivered { notification: None },
                        Err(error) => ChannelOutcome::Failed {
                            message: error.message().to_string(),
                        },
                    },
                },
            };
            deliveries.push(ChannelDelivery::new(channel, outcome));
        }
        Ok(DeliveryReport::new(notification.id(), deliveries))
    }

    /// Validate and render now, then deliver the notification from an
    /// [`iron_jobs::Queue`].
    ///
    /// The job is enqueued on the [`NOTIFICATIONS_QUEUE`] (`"notifications"`)
    /// queue. Invalid input or a missing translation returns an error here,
    /// before the job is enqueued. The job runs [`Notifier::notify`] on its own
    /// short-lived OS thread with a current-thread Tokio runtime, the same
    /// pattern `iron-mail`'s `deliver_later` uses for async transports inside a
    /// synchronous [`Job::perform`].
    ///
    /// If any channel fails, the job returns an error naming the failed
    /// channels, so the queue records a failed outcome. Channels that ran
    /// before the failure keep their effects: in-app may already be stored and
    /// mail may already be sent. A retry is therefore at-least-once, and the
    /// memory store's idempotency by notification id is the only duplicate
    /// protection. The job is a plain [`Job`], not a [`iron_jobs::JobCodec`]:
    /// it holds the notifier's store, transports and sink and cannot be
    /// serialized, so `MemoryAdapter` and `InlineAdapter` run it while a
    /// persistent adapter rejects it.
    ///
    /// ```
    /// use iron_jobs::{MemoryAdapter, Queue};
    /// use iron_notifications::{MemoryStore, Notification, Notifier, Store, NOTIFICATIONS_QUEUE};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let store = MemoryStore::new();
    /// let notifier = Notifier::new(store.clone());
    /// let queue = Queue::new(MemoryAdapter::new());
    /// notifier.notify_later(
    ///     &queue,
    ///     Notification::new("user-1", "welcome", "Welcome", "Hello"),
    /// )?;
    /// assert_eq!(queue.len(NOTIFICATIONS_QUEUE), 1);
    /// let outcome = queue.perform_one(NOTIFICATIONS_QUEUE).await.unwrap();
    /// assert!(outcome.is_success());
    /// assert_eq!(store.unread_count("user-1")?, 1);
    /// # Ok(())
    /// # }
    /// ```
    pub fn notify_later(&self, queue: &Queue, notification: Notification) -> Result<()> {
        notification.validate()?;
        notification.render(self.translations.as_deref())?;
        queue.enqueue(NotifyJob {
            notifier: self.clone(),
            notification,
        })
    }
}

struct NotifyJob {
    notifier: Notifier,
    notification: Notification,
}

impl Job for NotifyJob {
    fn queue(&self) -> &'static str {
        NOTIFICATIONS_QUEUE
    }

    fn perform(&mut self) -> Result<()> {
        let notifier = self.notifier.clone();
        let notification = self.notification.clone();
        let handle = std::thread::spawn(move || -> Result<DeliveryReport> {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| {
                    Error::internal(format!("could not start the notification runtime: {error}"))
                })?;
            runtime.block_on(notifier.notify(notification))
        });
        let report = handle
            .join()
            .map_err(|_| Error::internal("the notification delivery thread panicked"))??;
        if report.is_success() {
            Ok(())
        } else {
            let failures = report
                .failures()
                .map(|(channel, message)| format!("{channel}: {message}"))
                .collect::<Vec<_>>()
                .join(", ");
            Err(Error::internal(format!(
                "notification `{}` failed on {failures}",
                report.notification_id()
            )))
        }
    }
}
