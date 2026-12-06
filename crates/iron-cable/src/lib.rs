//! Rails' `ActionCable` for iron: channels, subscriptions and broadcasts.
//!
//! A channel is a type implementing [`Channel`]; its `stream` names the
//! stream a subscription receives broadcasts from, `subscribed` runs after
//! confirmation and `received` runs for each client message. A [`Server`]
//! owns the channel factories and the live subscriptions, so a broadcast
//! reaches every client subscribed to that stream, including the
//! connection that sent it.
//!
//! The transport is WebSockets, as it is in ActionCable. The protocol is
//! the same JSON the Rails client sends: `subscribe`, `unsubscribe` and
//! `message` from the client, `welcome`, `confirm_subscription`,
//! `reject_subscription` and broadcasts from the server. A malformed
//! frame is answered with an `error` frame and the connection continues,
//! rather than the whole server stopping.
//!
//! ```
//! use std::sync::Arc;
//! use iron_cable::{Channel, Server};
//! use serde_json::json;
//!
//! struct ChatChannel { stream: String }
//!
//! #[iron::async_trait]
//! impl Channel for ChatChannel {
//!     fn stream(&self) -> &str {
//!         &self.stream
//!     }
//! }
//!
//! let server = Arc::new(Server::new());
//! server.channel("ChatChannel", |identifier| {
//!     let room = identifier.params.get("room")?.as_str()?.to_string();
//!     Some(ChatChannel { stream: format!("chat:{room}") })
//! });
//! server.broadcast("chat:42", &json!({ "body": "hello" }));
//! ```
//!
//! ## Divergences
//!
//! - Subscriptions live in this process. Without a bus a broadcast reaches
//!   this process's subscribers only, where Rails' Redis adapter reaches
//!   every server process. [`Server::with_bus`](crate::Server::with_bus)
//!   adds the seam: [`FileBus`] carries broadcasts between the server
//!   processes on one host through a shared JSON-lines file. It is not a
//!   broker: no Redis, no cross-host delivery, no compaction, and delivery
//!   is at-least-once. A deployment with several hosts supplies its own
//!   [`Bus`].
//! - The server does not send periodic `ping` frames by default; it answers
//!   a client `ping` with `pong`. [`Server::with_ping_interval`] turns on
//!   ActionCable's server ping for connections that have a subscription;
//!   the timer is per connection and ends with it.
//! - Authentication is [`Server::authenticate`], a hook on the HTTP upgrade
//!   request, like Rails' `ApplicationCable::Connection#connect`. There is
//!   no per-channel authorization hook: a channel factory still returns
//!   `None` to reject one subscription.
//! - There is no built-in mount point in iron's router. An application
//!   owns its `GET /cable` upgrade handler and calls [`Server::accept`]
//!   with the upgraded socket.

mod bus;
mod channel;
mod identifier;
mod protocol;
mod server;

pub use bus::{Bus, BusMessage, FileBus};
pub use channel::Channel;
pub use identifier::Identifier;
pub use server::{Handshake, Server};

pub use iron::{Error, Result};
