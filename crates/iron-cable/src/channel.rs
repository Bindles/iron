//! The `Channel` trait: the Rails callbacks a channel class implements.
//!
//! In Rails a channel is a class with `subscribed`, `received` and
//! `unsubscribed` methods, and `stream_from` names the stream it listens
//! on. In Rust the hooks are trait methods and the stream is the value
//! `stream()` returns, so one channel type can serve several rooms:
//!
//! ```ignore
//! struct ChatChannel { room: String, stream: String }
//!
//! #[iron::async_trait]
//! impl iron_cable::Channel for ChatChannel {
//!     fn stream(&self) -> &str {
//!         &self.stream
//!     }
//!
//!     async fn received(&mut self, data: &str) {
//!         // a client message for this room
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
    fn stream(&self) -> &str;

    /// Rails' `subscribed`: run once, after the subscription is confirmed.
    async fn subscribed(&mut self) {}

    /// Rails' `received(data)`: one message the client sent.
    async fn received(&mut self, data: &str) {
        let _ = data;
    }

    /// Rails' `unsubscribed`: run once when the subscription ends.
    async fn unsubscribed(&mut self) {}
}
