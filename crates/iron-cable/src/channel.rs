//! The `Channel` trait: the Rails callbacks a channel class implements.
//!
//! In Rails a channel is a class with `subscribed`, `received` and
//! `unsubscribed` methods, and `stream_from` names the stream it listens
//! on. In Rust the hooks are trait methods and the stream is the value
//! `stream()` returns, so one channel type can serve several rooms:
//!
//! ```
//! struct ChatChannel { room: String, stream: String }
//!
//! #[iron::async_trait]
//! impl iron_cable::Channel for ChatChannel {
//!     fn stream(&self) -> &str {
//!         &self.stream
//!     }
//!
//!     async fn received(&mut self, data: &str) {
//!         assert!(!data.is_empty());
//!     }
//! }
//! ```
//!
//! The hooks are `async` so a hook can talk to a database or another
//! service; Rails' hooks are synchronous Ruby, which can do the same
//! because it blocks.

use iron::async_trait;

/// One client's subscription to one stream.
///
/// # Examples
///
/// The smallest channel is a stream name:
///
/// ```
/// use iron_cable::{Channel, Server};
///
/// struct ChatChannel { room: String }
///
/// #[iron::async_trait]
/// impl Channel for ChatChannel {
///     fn stream(&self) -> &str {
///         &self.room
///     }
/// }
///
/// let server = Server::new();
/// server.channel("ChatChannel", |identifier| {
///     Some(ChatChannel { room: identifier.params.get("room")?.as_str()?.to_string() })
/// });
/// ```
///
/// The `Server` owns the transport; a channel owns only its own state. The
/// connection calls `subscribed` after the client has been confirmed and
/// before any message is routed to the channel, `received` for each client
/// message with that identifier, and `unsubscribed` exactly once when the
/// subscription ends, including when the socket closes.
#[async_trait]
pub trait Channel: Send {
    /// The stream this subscription receives broadcasts from.
    ///
    /// Rails calls this `stream_from` inside `subscribed`; making it a
    /// value on the channel lets the server register the subscription
    /// before any hook runs, so a broadcast cannot miss a subscription
    /// that is still being set up.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Channel;
    ///
    /// struct Room;
    ///
    /// #[iron::async_trait]
    /// impl Channel for Room {
    ///     fn stream(&self) -> &str {
    ///         "chat"
    ///     }
    /// }
    ///
    /// assert_eq!(Room.stream(), "chat");
    /// ```
    fn stream(&self) -> &str;

    /// Rails' `subscribed`: run once, after the subscription is confirmed.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Channel;
    ///
    /// #[derive(Default)]
    /// struct Room {
    ///     joined: bool,
    /// }
    ///
    /// #[iron::async_trait]
    /// impl Channel for Room {
    ///     fn stream(&self) -> &str {
    ///         "chat"
    ///     }
    ///
    ///     async fn subscribed(&mut self) {
    ///         self.joined = true;
    ///     }
    /// }
    ///
    /// # #[tokio::main]
    /// # async fn main() {
    /// let mut room = Room::default();
    /// room.subscribed().await;
    /// assert!(room.joined);
    /// # }
    /// ```
    async fn subscribed(&mut self) {}

    /// Rails' `received(data)`: one message the client sent.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Channel;
    ///
    /// #[derive(Default)]
    /// struct Room {
    ///     seen: Vec<String>,
    /// }
    ///
    /// #[iron::async_trait]
    /// impl Channel for Room {
    ///     fn stream(&self) -> &str {
    ///         "chat"
    ///     }
    ///
    ///     async fn received(&mut self, data: &str) {
    ///         self.seen.push(data.to_string());
    ///     }
    /// }
    ///
    /// # #[tokio::main]
    /// # async fn main() {
    /// let mut room = Room::default();
    /// room.received("hello").await;
    /// assert_eq!(room.seen, ["hello"]);
    /// # }
    /// ```
    async fn received(&mut self, data: &str) {
        let _ = data;
    }

    /// Rails' `unsubscribed`: run once when the subscription ends.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Channel;
    ///
    /// #[derive(Default)]
    /// struct Room {
    ///     left: bool,
    /// }
    ///
    /// #[iron::async_trait]
    /// impl Channel for Room {
    ///     fn stream(&self) -> &str {
    ///         "chat"
    ///     }
    ///
    ///     async fn unsubscribed(&mut self) {
    ///         self.left = true;
    ///     }
    /// }
    ///
    /// # #[tokio::main]
    /// # async fn main() {
    /// let mut room = Room::default();
    /// room.unsubscribed().await;
    /// assert!(room.left);
    /// # }
    /// ```
    async fn unsubscribed(&mut self) {}
}
