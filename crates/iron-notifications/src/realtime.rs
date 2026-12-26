//! Realtime delivery through `iron-cable`.

use std::fmt;
use std::sync::Arc;

use iron::{Error, Result};
use iron_cable::Server;

use crate::RenderedNotification;

/// A sink that publishes rendered notifications to realtime clients.
///
/// The trait is small and object safe so tests and applications can plug in
/// any realtime transport. The shipped adapter is [`CableRealtime`], which
/// broadcasts through [`iron_cable::Server`]. A sink returns an error when it
/// cannot hand the notification to its transport; the notifier records that
/// error as a failed realtime outcome and still attempts every other requested
/// channel.
///
/// ```
/// use iron_notifications::{RenderedNotification, RealtimeSink};
///
/// struct Logging;
///
/// impl RealtimeSink for Logging {
///     fn publish(
///         &self,
///         recipient: &str,
///         notification: &RenderedNotification,
///     ) -> iron::Result<()> {
///         println!("{recipient}: {}", notification.title());
///         Ok(())
///     }
/// }
///
/// assert!(Logging.publish("user-1", &iron_notifications::Notification::new(
///     "user-1", "comment", "Hello", "Body",
/// ).render(None).unwrap()).is_ok());
/// ```
pub trait RealtimeSink: Send + Sync {
    /// Publish one rendered notification for `recipient`.
    fn publish(&self, recipient: &str, notification: &RenderedNotification) -> Result<()>;
}

impl<T: RealtimeSink + ?Sized> RealtimeSink for Arc<T> {
    fn publish(&self, recipient: &str, notification: &RenderedNotification) -> Result<()> {
        (**self).publish(recipient, notification)
    }
}

/// Publishes notifications through an [`iron_cable::Server`] broadcast.
///
/// Each notification is broadcast on the stream
/// `notifications:<recipient>` (or a custom prefix set with
/// [`with_stream_prefix`](CableRealtime::with_stream_prefix)) as the JSON
/// form of its [`RenderedNotification`]. The payload contains the id,
/// recipient, kind, rendered title and body, structured data and creation
/// time; it does not contain the recipient's email address, translation keys
/// or interpolation variables.
///
/// A server without a bus reaches subscribers in the same process; a server
/// built with [`iron_cable::Server::with_bus`] also publishes to the bus so
/// other server processes can deliver the broadcast. `Server::broadcast` is
/// fire-and-forget: an absent subscriber or a failed bus publish is not
/// reported. This sink still validates the recipient and pre-serializes the
/// payload, so an empty recipient or a serialization error becomes a failed
/// realtime channel outcome. Authorization of who may subscribe to a
/// `notifications:<recipient>` stream belongs to the application's cable
/// channel; this crate does not authenticate WebSocket subscriptions.
///
/// ```
/// use std::sync::Arc;
///
/// use iron_cable::Server;
/// use iron_notifications::CableRealtime;
///
/// let sink = CableRealtime::new(Arc::new(Server::new()));
/// assert_eq!(sink.stream_for("user-42"), "notifications:user-42");
/// ```
#[derive(Clone)]
pub struct CableRealtime {
    server: Arc<Server>,
    prefix: String,
}

impl fmt::Debug for CableRealtime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CableRealtime")
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

impl CableRealtime {
    /// The default stream prefix, `notifications:`.
    pub const DEFAULT_STREAM_PREFIX: &'static str = "notifications:";

    /// Create a sink that broadcasts on `notifications:<recipient>`.
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use iron_cable::Server;
    /// use iron_notifications::CableRealtime;
    ///
    /// let sink = CableRealtime::new(Arc::new(Server::new()));
    /// assert_eq!(sink.stream_prefix(), "notifications:");
    /// ```
    pub fn new(server: Arc<Server>) -> CableRealtime {
        CableRealtime {
            server,
            prefix: CableRealtime::DEFAULT_STREAM_PREFIX.to_string(),
        }
    }

    /// Create a sink with a custom stream prefix.
    ///
    /// The stream for a recipient is `<prefix><recipient>` with no separator
    /// added, so include a colon or slash in the prefix if you want one.
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use iron_cable::Server;
    /// use iron_notifications::CableRealtime;
    ///
    /// let sink = CableRealtime::with_stream_prefix(Arc::new(Server::new()), "alerts:");
    /// assert_eq!(sink.stream_for("user-42"), "alerts:user-42");
    /// ```
    pub fn with_stream_prefix(server: Arc<Server>, prefix: impl Into<String>) -> CableRealtime {
        CableRealtime {
            server,
            prefix: prefix.into(),
        }
    }

    /// The prefix used to build stream names.
    pub fn stream_prefix(&self) -> &str {
        &self.prefix
    }

    /// The cable stream a recipient subscribes to.
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use iron_cable::Server;
    /// use iron_notifications::CableRealtime;
    ///
    /// let sink = CableRealtime::new(Arc::new(Server::new()));
    /// assert_eq!(sink.stream_for("user-42"), "notifications:user-42");
    /// ```
    pub fn stream_for(&self, recipient: &str) -> String {
        let mut stream = self.prefix.clone();
        stream.push_str(recipient);
        stream
    }
}

impl RealtimeSink for CableRealtime {
    fn publish(&self, recipient: &str, notification: &RenderedNotification) -> Result<()> {
        if recipient.trim().is_empty() {
            return Err(Error::unprocessable(
                "realtime delivery requires a non-empty recipient",
            ));
        }
        let stream = self.stream_for(recipient);
        let payload = serde_json::to_value(notification).map_err(|error| {
            Error::internal(format!(
                "could not serialize notification `{}` for realtime delivery: {error}",
                notification.id()
            ))
        })?;
        self.server.broadcast(&stream, &payload);
        Ok(())
    }
}
