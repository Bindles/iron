//! The server: channel factories, live subscriptions and broadcasts.
//!
//! One [`Server`] is shared by every client. A connection owns its
//! subscriptions; the server owns the registry that a broadcast walks. That
//! split is what lets a broadcast reach a client whose task knows nothing
//! about the broadcaster, which is the same reason Rails keeps its
//! subscriptions on the server rather than in the channel class.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{json, Value as Json};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{interval_at, Instant};
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::http::{Response as HttpResponse, StatusCode};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

use crate::bus::Bus;
use crate::channel::Channel;
use crate::identifier::Identifier;
use crate::protocol::{self, ClientFrame};
use crate::{Error, Result};

type Factory = Arc<dyn Fn(&Identifier) -> Option<Box<dyn Channel>> + Send + Sync>;
type Authenticator = Arc<dyn Fn(&Handshake) -> bool + Send + Sync>;

/// The HTTP request that asked to upgrade to a WebSocket.
///
/// Rails' `ApplicationCable::Connection#connect` reads `cookies`, `params`
/// and `request.headers`; this is the same information, without the
/// WebSocket library's request type leaking into a caller's closure.
/// Header names are case-insensitive; the query string is kept raw and also
/// parsed by [`Handshake::query_param`].
///
/// # Examples
///
/// A handshake is handed to [`Server::authenticate`], which reads the
/// upgrade request:
///
/// ```
/// use iron_cable::Server;
///
/// let server = Server::new().authenticate(|handshake| {
///     handshake.header("origin").is_some()
/// });
/// ```
#[derive(Debug, Clone, Default)]
pub struct Handshake {
    headers: HashMap<String, String>,
    query: String,
}

impl Handshake {
    fn from_request(request: &Request) -> Handshake {
        let headers = request
            .headers()
            .iter()
            .map(|(name, value)| {
                (
                    name.as_str().to_ascii_lowercase(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect();
        Handshake {
            headers,
            query: request.uri().query().unwrap_or("").to_string(),
        }
    }

    /// One request header, with a case-insensitive name.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Server;
    ///
    /// let server = Server::new().authenticate(|handshake| {
    ///     handshake.header("ORIGIN") == Some("https://example.com")
    /// });
    /// ```
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// The raw query string, without the leading `?`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Server;
    ///
    /// let server = Server::new().authenticate(|handshake| {
    ///     handshake.query().contains("token=")
    /// });
    /// ```
    pub fn query(&self) -> &str {
        &self.query
    }

    /// One query-string value, percent-decoded (`+` is a space).
    ///
    /// A repeated parameter returns the first value; Rails' `params` keeps
    /// the last. An authentication token is normally sent once, so the
    /// difference is visible only in a hand-written request.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Server;
    ///
    /// let server = Server::new().authenticate(|handshake| {
    ///     handshake.query_param("token").as_deref() == Some("open sesame")
    /// });
    /// ```
    pub fn query_param(&self, name: &str) -> Option<String> {
        for pair in self.query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            if percent_decode(key) == name {
                return Some(percent_decode(value));
            }
        }
        None
    }

    /// One cookie from the `Cookie` header, undecoded.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Server;
    ///
    /// let server = Server::new().authenticate(|handshake| {
    ///     handshake.cookie("session").is_some()
    /// });
    /// ```
    pub fn cookie(&self, name: &str) -> Option<String> {
        let header = self.header("cookie")?;
        header.split(';').find_map(|pair| {
            let (key, value) = pair.trim().split_once('=')?;
            (key == name).then(|| value.to_string())
        })
    }

    /// The `Origin` header, when the client sent one.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Server;
    ///
    /// let server = Server::new().authenticate(|handshake| {
    ///     handshake.origin() == Some("https://example.com")
    /// });
    /// ```
    pub fn origin(&self) -> Option<&str> {
        self.header("origin")
    }
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => match (hex(bytes[index + 1]), hex(bytes[index + 2]))
            {
                (Some(high), Some(low)) => {
                    out.push(high * 16 + low);
                    index += 3;
                }
                _ => {
                    out.push(b'%');
                    index += 1;
                }
            },
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// One connection's subscription, as the broadcast registry keeps it.
struct Subscription {
    connection: u64,
    identifier: String,
    outbound: mpsc::UnboundedSender<String>,
}

/// The subscriptions a broadcast walks, shared with the bus poller so the
/// poller can deliver without holding the server alive.
type Subscribers = Mutex<HashMap<String, Vec<Subscription>>>;

/// The ActionCable server.
///
/// # Examples
///
/// ```
/// use std::sync::Arc;
/// use iron_cable::Server;
///
/// let server = Arc::new(Server::new());
/// assert_eq!(server.subscriber_count("chat:42"), 0);
/// ```
///
/// With [`Server::with_bus`], a broadcast also reaches the subscribers of
/// the other server processes that share the bus.
pub struct Server {
    id: u64,
    factories: Mutex<HashMap<String, Factory>>,
    subscribers: Arc<Subscribers>,
    next_connection: AtomicU64,
    authenticator: Option<Authenticator>,
    ping_interval: Option<Duration>,
    bus: Option<Arc<dyn Bus>>,
    bus_interval: Duration,
    poller: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Server {
    /// An empty server: no channel factories and no subscribers.
    ///
    /// Channels are registered before the first connection is accepted, as
    /// the classes under `app/channels` are loaded before the Rails server
    /// starts.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Server;
    ///
    /// let server = Server::new();
    /// assert_eq!(server.subscriber_count("chat:42"), 0);
    /// ```
    pub fn new() -> Server {
        static NEXT_SERVER_ID: AtomicU64 = AtomicU64::new(1);
        Server {
            id: NEXT_SERVER_ID.fetch_add(1, Ordering::Relaxed),
            factories: Mutex::new(HashMap::new()),
            subscribers: Arc::new(Mutex::new(HashMap::new())),
            next_connection: AtomicU64::new(1),
            authenticator: None,
            ping_interval: None,
            bus: None,
            bus_interval: Duration::from_millis(50),
            poller: Mutex::new(None),
        }
    }

    /// Rails' `ApplicationCable::Connection#connect`, run on the HTTP
    /// upgrade request before the WebSocket is accepted.
    ///
    /// The closure sees the request's headers, cookies and query string. A
    /// `false` answer is an HTTP `401 Unauthorized`: the socket is never
    /// upgraded, so the client cannot subscribe. The default accepts every
    /// connection, which is what an application with no connection class
    /// does.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Server;
    ///
    /// let server = Server::new().authenticate(|handshake| {
    ///     handshake.cookie("session").is_some()
    /// });
    /// ```
    pub fn authenticate<F>(mut self, check: F) -> Server
    where
        F: Fn(&Handshake) -> bool + Send + Sync + 'static,
    {
        self.authenticator = Some(Arc::new(check));
        self
    }

    /// Send ActionCable's server `ping` on every connection that has at
    /// least one subscription, every `interval`.
    ///
    /// Rails' connection pings on the same per-connection timer; the timer
    /// starts when the connection is accepted and ends when it closes. The
    /// default is off, because a ping is a liveness check for a client that
    /// may not answer one: only enable it when the client does.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use iron_cable::Server;
    ///
    /// let server = Server::new().with_ping_interval(Duration::from_secs(3));
    /// ```
    pub fn with_ping_interval(mut self, interval: Duration) -> Server {
        self.ping_interval = Some(interval);
        self
    }

    /// Broadcast through a cross-process [`Bus`].
    ///
    /// A broadcast still reaches this server's subscribers immediately, as
    /// it does without a bus; it is also published to the bus, and a
    /// background poller delivers records from other servers to this
    /// server's subscribers. A record from this server is skipped by the
    /// poller, so a local subscriber receives exactly one frame.
    ///
    /// The poller starts on a Tokio runtime and is aborted when the server
    /// is dropped. Delivery is at-least-once: a process that dies between
    /// reading a record and advancing its cursor reads it again. The
    /// default poll interval is 50 ms; [`Server::with_bus_interval`] changes
    /// it.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::sync::Arc;
    /// use iron_cable::{FileBus, Server};
    ///
    /// let server = Server::new().with_bus(Arc::new(FileBus::new("tmp/cable.jsonl")));
    /// ```
    pub fn with_bus(self, bus: Arc<dyn Bus>) -> Server {
        self.with_bus_interval(bus, Duration::from_millis(50))
    }

    /// [`Server::with_bus`] with an explicit poll interval.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::sync::Arc;
    /// use std::time::Duration;
    /// use iron_cable::{FileBus, Server};
    ///
    /// let server = Server::new()
    ///     .with_bus_interval(Arc::new(FileBus::new("tmp/cable.jsonl")), Duration::from_millis(10));
    /// ```
    pub fn with_bus_interval(mut self, bus: Arc<dyn Bus>, interval: Duration) -> Server {
        self.bus = Some(bus);
        self.bus_interval = interval;
        self.ensure_poller();
        self
    }

    /// Start the bus poller if there is a bus, a runtime and no poller yet.
    ///
    /// Constructing a server outside a runtime is allowed (the server can be
    /// built in `main` before the runtime starts); the first broadcast or
    /// accepted connection starts the poller then.
    fn ensure_poller(&self) {
        let Some(bus) = &self.bus else {
            return;
        };
        let Ok(mut poller) = self.poller.lock() else {
            return;
        };
        if poller.is_some() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        // Start at the current end: a new process does not replay the
        // broadcasts that happened before it started, as a pub/sub
        // subscriber does not.
        let cursor = bus.end().unwrap_or(0);
        *poller = Some(runtime.spawn(poll_bus(
            Arc::clone(bus),
            Arc::clone(&self.subscribers),
            self.id,
            self.bus_interval,
            cursor,
        )));
    }

    /// Rails' `class ChatChannel < ApplicationCable::Channel`: register the
    /// channel class `name` and the factory that builds one subscription.
    ///
    /// The factory receives the parsed identifier, so it can build a channel
    /// per room the way `params[:room]` does in Rails. Returning `None`
    /// rejects the subscription, which is what a `reject` in `subscribed`
    /// does.
    ///
    /// # Examples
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
    ///     let room = identifier.params.get("room")?.as_str()?.to_string();
    ///     Some(ChatChannel { room })
    /// });
    /// ```
    pub fn channel<C, F>(&self, name: &str, factory: F)
    where
        C: Channel + 'static,
        F: Fn(&Identifier) -> Option<C> + Send + Sync + 'static,
    {
        let factory = Arc::new(factory);
        let boxed: Factory = Arc::new(move |identifier| {
            factory(identifier).map(|channel| Box::new(channel) as Box<dyn Channel>)
        });
        self.factories
            .lock()
            .expect("cable factories lock")
            .insert(name.to_string(), boxed);
    }

    /// Rails' `ActionCable.server.broadcast(stream, data)`: every
    /// subscriber of `stream` receives the envelope.
    ///
    /// Broadcasting is synchronous and fire-and-forget, as it is in Rails:
    /// it does not wait for each client to read, and a closed connection is
    /// skipped rather than an error. The envelope is
    /// `{"identifier":..., "message":...}`, exactly the frame the Rails
    /// client expects.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Server;
    /// use serde_json::json;
    ///
    /// let server = Server::new();
    /// server.broadcast("chat:42", &json!({ "body": "hello" }));
    /// ```
    pub fn broadcast<D: Serialize>(&self, stream: &str, data: &D) {
        let message = serde_json::to_value(data).unwrap_or(Json::Null);
        self.ensure_poller();
        self.deliver(stream, &message);
        if let Some(bus) = &self.bus {
            // The bus carries opaque payloads; the envelope is this crate's,
            // so the poller can tell its own broadcasts from another
            // server's. A failed publish is dropped like a failed frame: a
            // broadcast is fire-and-forget.
            let envelope = json!({ "server": self.id, "payload": message });
            let _ = bus.publish(stream, &envelope);
        }
    }

    fn deliver(&self, stream: &str, message: &Json) {
        deliver_to(&self.subscribers, stream, message);
    }

    /// How many connections are subscribed to `stream`.
    ///
    /// Rails exposes this through Redis (`pubsub nunumsub`), which this
    /// crate does not have; the count is the same number for one process.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Server;
    ///
    /// let server = Server::new();
    /// assert_eq!(server.subscriber_count("chat:42"), 0);
    /// ```
    pub fn subscriber_count(&self, stream: &str) -> usize {
        self.subscribers
            .lock()
            .expect("cable subscribers lock")
            .get(stream)
            .map(|entries| entries.len())
            .unwrap_or(0)
    }

    /// Accept a TCP connection, perform the WebSocket handshake and serve
    /// the ActionCable protocol on it.
    ///
    /// A handshake failure is an error for that connection only: the caller
    /// decides whether to log it, exactly as a failed connection in a
    /// Rails server does not stop the listener.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::sync::Arc;
    /// use iron_cable::Server;
    /// use tokio::net::TcpListener;
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron_cable::Result<()> {
    /// let server = Arc::new(Server::new());
    /// let listener = TcpListener::bind("127.0.0.1:3000").await?;
    /// let (socket, _) = listener.accept().await?;
    /// server.accept(socket).await
    /// # }
    /// ```
    pub async fn accept(self: &Arc<Self>, socket: TcpStream) -> Result<()> {
        self.ensure_poller();
        let authenticator = self.authenticator.clone();
        let websocket = tokio_tungstenite::accept_hdr_async(
            socket,
            move |request: &Request, response: Response| {
                let accepted = authenticator
                    .as_ref()
                    .is_none_or(|check| check(&Handshake::from_request(request)));
                if accepted {
                    return Ok(response);
                }
                let rejection = HttpResponse::builder()
                    .status(StatusCode::UNAUTHORIZED)
                    .body(Some("cable connection rejected".to_string()))
                    .expect("a static rejection response");
                Err(rejection)
            },
        )
        .await
        .map_err(|error| match &error {
            WsError::Http(response) if response.status() == StatusCode::UNAUTHORIZED => {
                Error::unauthorized("the cable connection was rejected")
            }
            _ => Error::internal(format!("websocket handshake failed: {error}")),
        })?;
        self.handle(websocket).await
    }

    /// Serve the protocol on an already upgraded WebSocket.
    ///
    /// This is public so a test (or an adapter for another server) can hand
    /// in a socket without a TCP listener; [`Server::accept`] is the usual
    /// entry point.
    ///
    /// # Examples
    ///
    /// `handle` starts from a socket a runtime has already upgraded, which a
    /// doc test does not have; [`Server::accept`] performs that upgrade, so
    /// this sketch is `ignore`d rather than duplicated.
    ///
    /// ```ignore
    /// let server = Arc::new(Server::new());
    /// server.handle(websocket).await?;
    /// ```
    pub async fn handle<S>(self: &Arc<Self>, stream: S) -> Result<()>
    where
        S: futures_util::Stream<
                Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>,
            > + futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
            + Unpin
            + Send,
    {
        self.ensure_poller();
        let connection = self.next_connection.fetch_add(1, Ordering::Relaxed);
        let (outbound, mut outgoing) = mpsc::unbounded_channel::<String>();
        let (mut sink, mut source) = stream.split();

        if !send(&mut sink, protocol::welcome()).await {
            return Ok(());
        }

        let mut subscriptions: HashMap<String, Box<dyn Channel>> = HashMap::new();
        let mut pings = self
            .ping_interval
            .map(|period| interval_at(Instant::now() + period, period));
        loop {
            tokio::select! {
                _ = next_ping(&mut pings) => {
                    // The connection is alive only while it has something to
                    // lose: no subscription, no ping. The ticker is dropped
                    // with this task when the connection ends.
                    if !subscriptions.is_empty()
                        && !send(&mut sink, protocol::ping(iron::time::now_unix())).await
                    {
                        break;
                    }
                }
                frame = outgoing.recv() => {
                    let Some(frame) = frame else {
                        break;
                    };
                    if !send(&mut sink, frame).await {
                        break;
                    }
                }
                incoming = source.next() => {
                    match incoming {
                        Some(Ok(Message::Text(text))) => {
                            if !Self::receive(
                                self,
                                connection,
                                &outbound,
                                &mut subscriptions,
                                text.as_str(),
                                &mut sink,
                            ).await {
                                break;
                            }
                        }
                        Some(Ok(Message::Close(_))) | None => break,
                        Some(Ok(_)) => {}
                        Some(Err(_)) => break,
                    }
                }
            }
        }

        for (identifier, mut channel) in subscriptions {
            self.remove(connection, &identifier);
            channel.unsubscribed().await;
        }
        Ok(())
    }

    /// Handle one text frame. Returns false when the connection is gone.
    async fn receive<S>(
        self: &Arc<Self>,
        connection: u64,
        outbound: &mpsc::UnboundedSender<String>,
        subscriptions: &mut HashMap<String, Box<dyn Channel>>,
        text: &str,
        sink: &mut S,
    ) -> bool
    where
        S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
    {
        let frame = match protocol::parse_client(text) {
            Ok(frame) => frame,
            Err(error) => {
                // The frame is rejected; the connection keeps working.
                return send(sink, protocol::error(error.message())).await;
            }
        };

        match frame {
            ClientFrame::Subscribe { identifier } => {
                let parsed = match Identifier::parse(&identifier) {
                    Ok(parsed) => parsed,
                    Err(error) => {
                        return send(sink, protocol::reject(&identifier)).await
                            || send(sink, protocol::error(error.message())).await;
                    }
                };
                let canonical = parsed.to_json();
                let factory = self
                    .factories
                    .lock()
                    .expect("cable factories lock")
                    .get(&parsed.channel)
                    .cloned();
                let Some(factory) = factory else {
                    return send(sink, protocol::reject(&identifier)).await;
                };
                let Some(mut channel) = factory(&parsed) else {
                    return send(sink, protocol::reject(&identifier)).await;
                };

                // A repeated subscribe replaces the old subscription
                // instead of doubling the broadcasts this client receives.
                if let Some(mut previous) = subscriptions.remove(&canonical) {
                    self.remove(connection, &canonical);
                    previous.unsubscribed().await;
                }

                let stream = channel.stream().to_string();
                channel.subscribed().await;
                self.subscribers
                    .lock()
                    .expect("cable subscribers lock")
                    .entry(stream)
                    .or_default()
                    .push(Subscription {
                        connection,
                        identifier: canonical.clone(),
                        outbound: outbound.clone(),
                    });
                subscriptions.insert(canonical.clone(), channel);
                send(sink, protocol::confirm(&canonical)).await
            }
            ClientFrame::Unsubscribe { identifier } => {
                let canonical = canonical_identifier(&identifier);
                if let Some(mut channel) = subscriptions.remove(&canonical) {
                    // Remove the registry entry before the hook runs, so a
                    // broadcast from `unsubscribed` cannot reach a
                    // subscription that is already ending.
                    self.remove(connection, &canonical);
                    channel.unsubscribed().await;
                }
                true
            }
            ClientFrame::Message { identifier, data } => {
                let canonical = canonical_identifier(&identifier);
                if let Some(channel) = subscriptions.get_mut(&canonical) {
                    channel.received(&data.to_string()).await;
                }
                // A message for an identifier that is not subscribed is
                // ignored, as Rails ignores it rather than dropping the
                // connection.
                true
            }
            ClientFrame::Ping => send(sink, protocol::pong()).await,
            ClientFrame::Ignored => true,
        }
    }

    fn remove(&self, connection: u64, identifier: &str) {
        let mut subscribers = self.subscribers.lock().expect("cable subscribers lock");
        for entries in subscribers.values_mut() {
            entries.retain(|entry| {
                !(entry.connection == connection && entry.identifier == identifier)
            });
        }
        subscribers.retain(|_, entries| !entries.is_empty());
    }
}

impl Default for Server {
    fn default() -> Self {
        Server::new()
    }
}

impl std::fmt::Debug for Server {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Server")
            .field(
                "channels",
                &self.factories.lock().expect("cable factories lock").len(),
            )
            .field(
                "streams",
                &self
                    .subscribers
                    .lock()
                    .expect("cable subscribers lock")
                    .len(),
            )
            .field("bus", &self.bus.is_some())
            .finish()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // The poller holds only the bus and the subscriber registry, so it
        // would outlive its server; stop it with the server instead.
        if let Ok(mut poller) = self.poller.lock() {
            if let Some(handle) = poller.take() {
                handle.abort();
            }
        }
    }
}

/// Send one message to every subscription of `stream` in `subscribers`.
fn deliver_to(subscribers: &Subscribers, stream: &str, message: &Json) {
    let subscribers = subscribers.lock().expect("cable subscribers lock");
    let Some(entries) = subscribers.get(stream) else {
        return;
    };
    for entry in entries {
        let frame = protocol::broadcast(&entry.identifier, message);
        // A send fails only when the connection's task has ended; that
        // connection is being cleaned up, so there is nobody to tell.
        let _ = entry.outbound.send(frame);
    }
}

/// Deliver other servers' broadcasts until the server is dropped.
///
/// A record this server published carries its id and is skipped: the local
/// subscribers already received that frame synchronously. The cursor moves
/// past every complete record, including skipped and unknown ones, so a
/// malformed record cannot make the poller read forever.
async fn poll_bus(
    bus: Arc<dyn Bus>,
    subscribers: Arc<Subscribers>,
    own_id: u64,
    interval: Duration,
    mut cursor: u64,
) {
    loop {
        tokio::time::sleep(interval).await;
        let Ok((next, records)) = bus.poll(cursor) else {
            continue;
        };
        cursor = next;
        for record in records {
            let Some(server) = record.message.get("server").and_then(Json::as_u64) else {
                continue;
            };
            if server == own_id {
                continue;
            }
            let Some(payload) = record.message.get("payload") else {
                continue;
            };
            deliver_to(&subscribers, &record.stream, payload);
        }
    }
}

/// The canonical form of an identifier, or the raw string when it is not a
/// valid identifier: unsubscribe and message are not asked to prove what
/// subscribe already checked.
fn canonical_identifier(raw: &str) -> String {
    Identifier::parse(raw)
        .map(|identifier| identifier.to_json())
        .unwrap_or_else(|_| raw.to_string())
}

async fn send<S>(sink: &mut S, text: String) -> bool
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    sink.send(Message::text(text)).await.is_ok()
}

/// Wait for the next ping tick, or forever when pings are off; a branch
/// that never resolves is how the timer is omitted without a second loop.
async fn next_ping(pings: &mut Option<tokio::time::Interval>) {
    match pings {
        Some(pings) => {
            pings.tick().await;
        }
        None => std::future::pending::<()>().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handshake_reads_headers_cookies_and_decoded_query_parameters() {
        let handshake = Handshake {
            headers: HashMap::from([
                ("cookie".to_string(), "session=abc; theme=dark".to_string()),
                ("origin".to_string(), "https://example.com".to_string()),
            ]),
            query: "token=open%20sesame&empty=&flag".to_string(),
        };

        assert_eq!(handshake.header("COOKIE"), Some("session=abc; theme=dark"));
        assert_eq!(handshake.cookie("session").as_deref(), Some("abc"));
        assert_eq!(handshake.cookie("theme").as_deref(), Some("dark"));
        assert_eq!(handshake.cookie("missing"), None);
        assert_eq!(
            handshake.query_param("token").as_deref(),
            Some("open sesame")
        );
        assert_eq!(handshake.query_param("empty").as_deref(), Some(""));
        assert_eq!(handshake.query_param("flag").as_deref(), Some(""));
        assert_eq!(handshake.origin(), Some("https://example.com"));
        assert_eq!(handshake.query(), "token=open%20sesame&empty=&flag");
    }

    #[test]
    fn malformed_percent_escapes_are_kept_literally() {
        assert_eq!(percent_decode("100%25"), "100%");
        assert_eq!(percent_decode("a%zzb"), "a%zzb");
        assert_eq!(percent_decode("one+two"), "one two");
    }

    struct CountingBus {
        inner: crate::bus::FileBus,
        polls: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Bus for CountingBus {
        fn publish(&self, stream: &str, message: &Json) -> Result<()> {
            self.inner.publish(stream, message)
        }

        fn poll(&self, cursor: u64) -> Result<(u64, Vec<crate::bus::BusMessage>)> {
            self.polls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.inner.poll(cursor)
        }

        fn end(&self) -> Result<u64> {
            self.inner.end()
        }
    }

    #[tokio::test]
    async fn dropping_a_server_stops_its_bus_poller() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let path = std::env::temp_dir().join(format!(
            "iron-cable-drop-poller-{}.jsonl",
            std::process::id()
        ));
        let polls = Arc::new(AtomicUsize::new(0));
        let bus = Arc::new(CountingBus {
            inner: crate::bus::FileBus::new(&path),
            polls: Arc::clone(&polls),
        });
        let server = Arc::new(Server::new().with_bus_interval(bus, Duration::from_millis(5)));
        server.broadcast("chat:1", &json!({ "body": "x" }));

        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            polls.load(Ordering::Relaxed) > 0,
            "the poller started with the server"
        );

        drop(server);
        // Let the abort land, then sample twice: a poller that is still
        // running would keep incrementing the counter between samples.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let settled = polls.load(Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(
            polls.load(Ordering::Relaxed),
            settled,
            "the poller stopped with its server"
        );

        let _ = std::fs::remove_file(path);
    }
}
