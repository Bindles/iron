//! ActionCable over real WebSockets: welcome, subscribe/confirm, message,
//! broadcast, unsubscribe, disconnect and malformed frames.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value as Json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

use iron_cable::{Bus, Channel, FileBus, Identifier, Server};

type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Clone)]
struct Signals {
    subscribed: mpsc::UnboundedSender<String>,
    received: mpsc::UnboundedSender<String>,
    unsubscribed: mpsc::UnboundedSender<String>,
}

struct Receivers {
    subscribed: mpsc::UnboundedReceiver<String>,
    received: mpsc::UnboundedReceiver<String>,
    unsubscribed: mpsc::UnboundedReceiver<String>,
}

fn signals() -> (Signals, Receivers) {
    let (subscribed, subscribed_rx) = mpsc::unbounded_channel();
    let (received, received_rx) = mpsc::unbounded_channel();
    let (unsubscribed, unsubscribed_rx) = mpsc::unbounded_channel();
    (
        Signals {
            subscribed,
            received,
            unsubscribed,
        },
        Receivers {
            subscribed: subscribed_rx,
            received: received_rx,
            unsubscribed: unsubscribed_rx,
        },
    )
}

/// A channel per room, with signals a test can await instead of sleeping.
struct Chat {
    stream: String,
    identifier: String,
    signals: Signals,
}

impl Chat {
    fn new(identifier: &Identifier, signals: Signals) -> Option<Chat> {
        let room = identifier.params.get("room")?.as_str()?.to_string();
        Some(Chat {
            stream: format!("chat:{room}"),
            identifier: identifier.to_json(),
            signals,
        })
    }
}

#[iron::async_trait]
impl Channel for Chat {
    fn stream(&self) -> &str {
        &self.stream
    }

    async fn subscribed(&mut self) {
        let _ = self.signals.subscribed.send(self.identifier.clone());
    }

    async fn received(&mut self, data: &str) {
        let _ = self.signals.received.send(data.to_string());
    }

    async fn unsubscribed(&mut self) {
        let _ = self.signals.unsubscribed.send(self.identifier.clone());
    }
}

async fn serve(server: Arc<Server>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                break;
            };
            let server = server.clone();
            tokio::spawn(async move {
                let _ = server.accept(socket).await;
            });
        }
    });
    address
}

async fn chat_server(signals: Signals) -> (Arc<Server>, SocketAddr) {
    let server = Arc::new(Server::new());
    let factory_signals = signals.clone();
    server.channel("ChatChannel", move |identifier| {
        Chat::new(identifier, factory_signals.clone())
    });
    let address = serve(server.clone()).await;
    (server, address)
}

async fn bus_chat_server(bus: Arc<FileBus>, signals: Signals) -> (Arc<Server>, SocketAddr) {
    let server = Arc::new(Server::new().with_bus_interval(bus, Duration::from_millis(10)));
    let factory_signals = signals.clone();
    server.channel("ChatChannel", move |identifier| {
        Chat::new(identifier, factory_signals.clone())
    });
    let address = serve(server.clone()).await;
    (server, address)
}

async fn connect(address: SocketAddr) -> Client {
    let (client, _) = connect_async(format!("ws://{address}/")).await.unwrap();
    client
}

/// A handshake request with extra headers and an explicit path/query.
fn request(
    address: SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
) -> tokio_tungstenite::tungstenite::handshake::client::Request {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut request = format!("ws://{address}{path}")
        .into_client_request()
        .unwrap();
    for (name, value) in headers {
        let name = name
            .parse::<tokio_tungstenite::tungstenite::http::HeaderName>()
            .unwrap();
        request.headers_mut().insert(name, value.parse().unwrap());
    }
    request
}

async fn read(client: &mut Client) -> Json {
    let message = timeout(Duration::from_secs(2), client.next())
        .await
        .expect("a frame within two seconds")
        .expect("the connection is open")
        .expect("a websocket frame");
    match message {
        Message::Text(text) => serde_json::from_str(text.as_str()).unwrap(),
        other => panic!("expected a text frame, got {other:?}"),
    }
}

async fn send_json(client: &mut Client, value: Json) {
    client.send(Message::text(value.to_string())).await.unwrap();
}

fn subscribe_frame(room: &str) -> Json {
    json!({
        "command": "subscribe",
        "identifier": json!({ "channel": "ChatChannel", "room": room }).to_string(),
    })
}

async fn subscribe(client: &mut Client, room: &str) -> Json {
    send_json(client, subscribe_frame(room)).await;
    let confirmation = read(client).await;
    assert_eq!(confirmation["type"], "confirm_subscription");
    confirmation
}

#[tokio::test]
async fn a_connection_is_welcomed_and_a_subscription_is_confirmed() {
    let (signals, mut receivers) = signals();
    let (server, address) = chat_server(signals).await;
    let mut client = connect(address).await;

    assert_eq!(read(&mut client).await["type"], "welcome");
    let confirmation = subscribe(&mut client, "1").await;
    let identifier = json!({ "channel": "ChatChannel", "room": "1" }).to_string();
    assert_eq!(confirmation["identifier"], identifier);
    assert_eq!(receivers.subscribed.recv().await.unwrap(), identifier);
    assert_eq!(server.subscriber_count("chat:1"), 1);
}

#[tokio::test]
async fn an_unknown_channel_and_a_malformed_frame_do_not_end_the_connection() {
    let (signals, _receivers) = signals();
    let (_server, address) = chat_server(signals).await;
    let mut client = connect(address).await;
    assert_eq!(read(&mut client).await["type"], "welcome");

    send_json(
        &mut client,
        json!({
            "command": "subscribe",
            "identifier": json!({ "channel": "MissingChannel" }).to_string(),
        }),
    )
    .await;
    let rejection = read(&mut client).await;
    assert_eq!(rejection["type"], "reject_subscription");
    assert_eq!(
        rejection["identifier"],
        json!({ "channel": "MissingChannel" }).to_string()
    );

    // A malformed frame is one frame's error; the same connection keeps
    // working, so the subscription after it still succeeds.
    client
        .send(Message::text("not json".to_string()))
        .await
        .unwrap();
    let error = read(&mut client).await;
    assert_eq!(error["type"], "error");

    subscribe(&mut client, "1").await;
}

#[tokio::test]
async fn a_client_message_reaches_its_channel() {
    let (signals, mut receivers) = signals();
    let (_server, address) = chat_server(signals).await;
    let mut client = connect(address).await;
    assert_eq!(read(&mut client).await["type"], "welcome");
    subscribe(&mut client, "1").await;

    send_json(
        &mut client,
        json!({
            "command": "message",
            "identifier": json!({ "channel": "ChatChannel", "room": "1" }).to_string(),
            "data": { "body": "hi" },
        }),
    )
    .await;
    let received = receivers.received.recv().await.unwrap();
    assert_eq!(
        serde_json::from_str::<Json>(&received).unwrap(),
        json!({ "body": "hi" })
    );
}

#[tokio::test]
async fn a_broadcast_reaches_every_subscriber_of_that_stream_and_no_other() {
    let (signals, mut receivers) = signals();
    let (server, address) = chat_server(signals).await;

    let mut one = connect(address).await;
    assert_eq!(read(&mut one).await["type"], "welcome");
    subscribe(&mut one, "1").await;
    receivers.subscribed.recv().await.unwrap();

    let mut two = connect(address).await;
    assert_eq!(read(&mut two).await["type"], "welcome");
    subscribe(&mut two, "1").await;
    receivers.subscribed.recv().await.unwrap();

    let mut other = connect(address).await;
    assert_eq!(read(&mut other).await["type"], "welcome");
    subscribe(&mut other, "2").await;
    receivers.subscribed.recv().await.unwrap();

    server.broadcast("chat:1", &json!({ "body": "one" }));
    server.broadcast("chat:2", &json!({ "body": "two" }));

    // Each connection's frames arrive in order, so a wrongly delivered
    // first stream would be read before the right one.
    let first = read(&mut one).await;
    let second = read(&mut two).await;
    let third = read(&mut other).await;
    assert_eq!(first["message"]["body"], "one");
    assert_eq!(second["message"]["body"], "one");
    assert_eq!(third["message"]["body"], "two");
    assert_eq!(
        first["identifier"],
        json!({ "channel": "ChatChannel", "room": "1" }).to_string()
    );
    assert_eq!(
        third["identifier"],
        json!({ "channel": "ChatChannel", "room": "2" }).to_string()
    );
}

#[tokio::test]
async fn subscribing_twice_replaces_the_subscription_instead_of_duplicating_it() {
    let (signals, mut receivers) = signals();
    let (server, address) = chat_server(signals).await;
    let mut client = connect(address).await;
    assert_eq!(read(&mut client).await["type"], "welcome");

    subscribe(&mut client, "1").await;
    let identifier = json!({ "channel": "ChatChannel", "room": "1" }).to_string();
    assert_eq!(receivers.subscribed.recv().await.unwrap(), identifier);

    subscribe(&mut client, "1").await;
    // The first subscription is ended before the replacement is
    // registered, so the client is not counted twice and does not get a
    // broadcast twice.
    assert_eq!(receivers.unsubscribed.recv().await.unwrap(), identifier);
    assert_eq!(receivers.subscribed.recv().await.unwrap(), identifier);
    assert_eq!(server.subscriber_count("chat:1"), 1);

    server.broadcast("chat:1", &json!({ "body": "once" }));
    assert_eq!(read(&mut client).await["message"]["body"], "once");
    assert!(timeout(Duration::from_millis(150), client.next())
        .await
        .is_err());
}

#[tokio::test]
async fn unsubscribing_stops_broadcasts_and_runs_the_hook_once() {
    let (signals, mut receivers) = signals();
    let (server, address) = chat_server(signals).await;
    let mut client = connect(address).await;
    assert_eq!(read(&mut client).await["type"], "welcome");
    subscribe(&mut client, "1").await;
    receivers.subscribed.recv().await.unwrap();

    send_json(
        &mut client,
        json!({
            "command": "unsubscribe",
            "identifier": json!({ "channel": "ChatChannel", "room": "1" }).to_string(),
        }),
    )
    .await;
    let identifier = json!({ "channel": "ChatChannel", "room": "1" }).to_string();
    assert_eq!(receivers.unsubscribed.recv().await.unwrap(), identifier);
    assert_eq!(server.subscriber_count("chat:1"), 0);

    server.broadcast("chat:1", &json!({ "body": "ignored" }));
    assert!(timeout(Duration::from_millis(150), client.next())
        .await
        .is_err());
}

#[tokio::test]
async fn disconnecting_removes_only_that_connections_subscriptions() {
    let (signals, mut receivers) = signals();
    let (server, address) = chat_server(signals).await;

    let mut one = connect(address).await;
    assert_eq!(read(&mut one).await["type"], "welcome");
    subscribe(&mut one, "1").await;
    receivers.subscribed.recv().await.unwrap();

    let mut two = connect(address).await;
    assert_eq!(read(&mut two).await["type"], "welcome");
    subscribe(&mut two, "1").await;
    receivers.subscribed.recv().await.unwrap();

    drop(one);
    let identifier = json!({ "channel": "ChatChannel", "room": "1" }).to_string();
    assert_eq!(receivers.unsubscribed.recv().await.unwrap(), identifier);
    assert_eq!(server.subscriber_count("chat:1"), 1);

    server.broadcast("chat:1", &json!({ "body": "still here" }));
    let remaining = read(&mut two).await;
    assert_eq!(remaining["message"]["body"], "still here");
}

#[tokio::test]
async fn the_connection_hook_sees_the_upgrade_request_and_rejects_with_401() {
    let (signals, mut receivers) = signals();
    let server = Arc::new(Server::new().authenticate(|handshake| {
        handshake.query_param("token").as_deref() == Some("open sesame")
            && handshake.cookie("session").as_deref() == Some("abc")
            && handshake.header("x-client") == Some("test")
    }));
    let factory_signals = signals.clone();
    server.channel("ChatChannel", move |identifier| {
        Chat::new(identifier, factory_signals.clone())
    });
    let address = serve(server.clone()).await;

    let accepted = request(
        address,
        "/cable?token=open%20sesame",
        &[("Cookie", "session=abc"), ("X-Client", "test")],
    );
    let (mut client, _) = connect_async(accepted).await.unwrap();
    assert_eq!(read(&mut client).await["type"], "welcome");
    subscribe(&mut client, "1").await;
    assert_eq!(
        receivers.subscribed.recv().await.unwrap(),
        json!({ "channel": "ChatChannel", "room": "1" }).to_string()
    );
    assert_eq!(server.subscriber_count("chat:1"), 1);

    // A failed hook answers the HTTP upgrade with 401; there is no socket
    // to send a subscribe frame on, so the rejection is final.
    let rejected = request(
        address,
        "/cable?token=wrong",
        &[("Cookie", "session=abc"), ("X-Client", "test")],
    );
    match connect_async(rejected).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
            assert_eq!(response.status(), 401);
        }
        other => panic!("expected a 401 handshake rejection, got {other:?}"),
    }
    assert_eq!(
        server.subscriber_count("chat:1"),
        1,
        "the rejected connection did not subscribe, and the accepted one is intact"
    );
}

#[tokio::test]
async fn the_server_pings_a_subscribed_connection_on_its_interval() {
    let (signals, _receivers) = signals();
    let server = Arc::new(Server::new().with_ping_interval(Duration::from_millis(20)));
    let factory_signals = signals.clone();
    server.channel("ChatChannel", move |identifier| {
        Chat::new(identifier, factory_signals.clone())
    });
    let address = serve(server.clone()).await;
    let mut client = connect(address).await;
    assert_eq!(read(&mut client).await["type"], "welcome");

    // No subscription, no server ping: a ping is a liveness check for a
    // connection that has something to keep alive.
    assert!(
        timeout(Duration::from_millis(80), client.next())
            .await
            .is_err(),
        "an unsubscribed connection is not pinged"
    );

    subscribe(&mut client, "1").await;
    let ping = read(&mut client).await;
    assert_eq!(ping["type"], "ping");
    assert!(
        ping["message"].as_i64().is_some(),
        "the ping carries unix seconds"
    );
}

#[tokio::test]
async fn a_bus_broadcast_reaches_each_server_exactly_once() {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let path = std::env::temp_dir().join(format!(
        "iron-cable-bus-test-{}-{}.jsonl",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let bus = Arc::new(FileBus::new(&path));

    let (signals_a, mut receivers_a) = signals();
    let (signals_b, mut receivers_b) = signals();
    let (server_a, address_a) = bus_chat_server(Arc::clone(&bus), signals_a).await;
    let (_server_b, address_b) = bus_chat_server(bus, signals_b).await;

    let mut client_a = connect(address_a).await;
    let mut client_b = connect(address_b).await;
    assert_eq!(read(&mut client_a).await["type"], "welcome");
    assert_eq!(read(&mut client_b).await["type"], "welcome");
    subscribe(&mut client_a, "1").await;
    subscribe(&mut client_b, "1").await;
    receivers_a.subscribed.recv().await.unwrap();
    receivers_b.subscribed.recv().await.unwrap();

    server_a.broadcast("chat:1", &json!({ "body": "shared" }));

    // The publisher's own subscriber gets it synchronously; the other
    // server's subscriber gets it from the bus once.
    assert_eq!(read(&mut client_a).await["message"]["body"], "shared");
    assert_eq!(read(&mut client_b).await["message"]["body"], "shared");
    assert!(
        timeout(Duration::from_millis(200), client_a.next())
            .await
            .is_err(),
        "the publisher did not receive its bus record a second time"
    );
    assert!(
        timeout(Duration::from_millis(200), client_b.next())
            .await
            .is_err(),
        "the remote subscriber received the broadcast exactly once"
    );

    // A second broadcast is new, not a replay of the first.
    server_a.broadcast("chat:1", &json!({ "body": "again" }));
    assert_eq!(read(&mut client_b).await["message"]["body"], "again");
    assert!(timeout(Duration::from_millis(200), client_b.next())
        .await
        .is_err());

    let _ = std::fs::remove_file(path);
}

/// The two-server test above proves the protocol inside one process. This
/// test proves the part the module docs claim: a record written by a
/// *different OS process* is visible through the shared file.
///
/// The child is this same test binary, re-run with `--exact` and a guard
/// environment variable. The child branch publishes and returns; only the
/// parent branch spawns, so the test cannot recurse.
#[tokio::test]
async fn a_file_bus_record_crosses_an_os_process_boundary() {
    const CHILD_GUARD: &str = "IRON_CABLE_FILE_BUS_CHILD";
    const BUS_PATH: &str = "IRON_CABLE_FILE_BUS_PATH";
    const TEST_NAME: &str = "a_file_bus_record_crosses_an_os_process_boundary";

    static NEXT: AtomicU64 = AtomicU64::new(1);
    let path = std::env::temp_dir().join(format!(
        "iron-cable-cross-process-{}-{}.jsonl",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));

    if std::env::var_os(CHILD_GUARD).is_some() {
        let path = std::env::var_os(BUS_PATH).expect("the parent passes the bus path");
        let bus = FileBus::new(path);
        bus.publish(
            "chat:cross-process",
            &json!({ "body": "from another process" }),
        )
        .expect("the child can publish to the shared file");
        return;
    }

    let executable = std::env::current_exe().expect("the test binary has a path");
    let output = timeout(
        Duration::from_secs(20),
        tokio::process::Command::new(executable)
            .arg("--exact")
            .arg(TEST_NAME)
            .arg("--nocapture")
            .env(CHILD_GUARD, "1")
            .env(BUS_PATH, &path)
            .output(),
    )
    .await
    .expect("the child process finishes within the timeout")
    .expect("the child process starts");

    assert!(
        output.status.success(),
        "the child process failed: status={:?}\nstdout={}\nstderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let bus = FileBus::new(&path);
    let (cursor, records) = bus.poll(0).expect("the parent can read the shared file");
    assert_eq!(records.len(), 1, "one record from the child: {records:?}");
    assert_eq!(records[0].stream, "chat:cross-process");
    assert_eq!(records[0].message["body"], "from another process");
    assert_eq!(
        cursor,
        std::fs::metadata(&path)
            .expect("the child left the file")
            .len(),
        "the cursor lands at the end of the child's record"
    );

    // The record is not replayed after the cursor has advanced.
    let (next, after) = bus
        .poll(cursor)
        .expect("the parent can poll past the record");
    assert_eq!(next, cursor);
    assert!(after.is_empty(), "the record was delivered exactly once");

    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn a_client_ping_is_answered_with_pong() {
    let (signals, _receivers) = signals();
    let (_server, address) = chat_server(signals).await;
    let mut client = connect(address).await;
    assert_eq!(read(&mut client).await["type"], "welcome");

    send_json(&mut client, json!({ "type": "ping" })).await;
    assert_eq!(read(&mut client).await["type"], "pong");
}

#[test]
fn a_same_length_rotation_is_detected() {
    use iron_cable::FileBus;
    use serde_json::json;
    use std::io::Write;

    let dir = std::env::temp_dir().join(format!(
        "iron-cable-rot-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bus.jsonl");

    let bus = FileBus::new(&path);
    // First record.
    bus.publish("s", &json!({"body": "one"})).unwrap();
    let (cursor, records) = bus.poll(0).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(cursor, std::fs::metadata(&path).unwrap().len());

    // Rotate: replace with a same-length file (different content, same byte count).
    // Build a replacement record of the same total length.
    let original_len = std::fs::metadata(&path).unwrap().len();
    let mut replacement = String::new();
    // Pad body until length matches.
    let mut n = 1usize;
    loop {
        let candidate = format!(
            "{{\"stream\":\"s\",\"message\":{{\"body\":\"{}\"}}}}\n",
            "x".repeat(n)
        );
        if candidate.len() as u64 == original_len {
            replacement = candidate;
            break;
        }
        if candidate.len() as u64 > original_len {
            // adjust by trimming trailing newline handling: just break
            break;
        }
        n += 1;
        if n > 10_000 {
            break;
        }
    }
    assert!(
        !replacement.is_empty(),
        "could not build a same-length replacement"
    );
    // Write replacement (rotate) with a distinct mtime by sleeping briefly.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let mut f = std::fs::File::create(&path).unwrap();
    f.write_all(replacement.as_bytes()).unwrap();
    f.flush().unwrap();
    drop(f);

    // Poll at the old cursor: identity changed and cursor >= new length,
    // so it must reset to 0 and read the new record.
    let (_, records) = bus.poll(cursor).unwrap();
    assert!(
        !records.is_empty(),
        "rotation was not detected: {records:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
