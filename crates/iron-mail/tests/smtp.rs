//! SMTP delivery against a fake server on the loopback interface.
//!
//! The fake server records every command and every DATA line, so the test
//! asserts the conversation the client had, not only that it returned `Ok`.

use std::net::IpAddr;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iron::view::ViewEngine;
use iron_jobs::{MemoryAdapter, Queue};
use iron_mail::{Mail, Mailer, SmtpTransport, Transport};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

struct FakeSmtp {
    address: String,
    logs: Arc<Mutex<Vec<String>>>,
    handle: JoinHandle<()>,
}

impl FakeSmtp {
    async fn start(reject_a_recipient: bool, advertise_auth: bool) -> FakeSmtp {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let logs = Arc::new(Mutex::new(Vec::new()));
        let server_logs = logs.clone();

        let handle = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let (read, mut write) = socket.into_split();
            let mut reader = BufReader::new(read);
            write
                .write_all(b"220 fake ESMTP iron-mail\r\n")
                .await
                .unwrap();

            let mut in_data = false;
            loop {
                let mut line = String::new();
                let read = match reader.read_line(&mut line).await {
                    Ok(read) => read,
                    Err(_) => break,
                };
                if read == 0 {
                    break;
                }

                let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                if in_data {
                    if trimmed == "." {
                        in_data = false;
                        write.write_all(b"250 accepted\r\n").await.unwrap();
                    } else {
                        server_logs
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .push(format!("DATA {trimmed}"));
                    }
                    continue;
                }

                server_logs
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(trimmed.clone());
                let upper = trimmed.to_ascii_uppercase();
                if upper.starts_with("EHLO") {
                    if advertise_auth {
                        write
                            .write_all(b"250-fake\r\n250-AUTH PLAIN LOGIN\r\n250 SIZE 10240000\r\n")
                            .await
                            .unwrap();
                    } else {
                        write
                            .write_all(b"250-fake\r\n250 SIZE 10240000\r\n")
                            .await
                            .unwrap();
                    }
                } else if upper.starts_with("AUTH PLAIN") {
                    write.write_all(b"235 authenticated\r\n").await.unwrap();
                } else if upper.starts_with("MAIL FROM") {
                    write.write_all(b"250 sender ok\r\n").await.unwrap();
                } else if upper.starts_with("RCPT TO") {
                    if reject_a_recipient && trimmed.contains("rejected@") {
                        write.write_all(b"550 no such mailbox\r\n").await.unwrap();
                    } else {
                        write.write_all(b"250 recipient ok\r\n").await.unwrap();
                    }
                } else if upper.starts_with("DATA") {
                    in_data = true;
                    write
                        .write_all(b"354 end with a line containing only a dot\r\n")
                        .await
                        .unwrap();
                } else if upper.starts_with("QUIT") {
                    write.write_all(b"221 goodbye\r\n").await.unwrap();
                    break;
                } else {
                    write.write_all(b"250 ok\r\n").await.unwrap();
                }
            }
        });

        FakeSmtp {
            address,
            logs,
            handle,
        }
    }

    fn address(&self) -> String {
        self.address.clone()
    }

    /// The commands and DATA lines received so far.
    fn logs(&self) -> Vec<String> {
        self.logs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    async fn finish(self) -> Vec<String> {
        tokio::time::timeout(Duration::from_secs(5), self.handle)
            .await
            .expect("the fake SMTP server should finish")
            .expect("the fake SMTP server task should not panic");
        self.logs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

fn data_lines(logs: &[String]) -> String {
    logs.iter()
        .filter_map(|line| line.strip_prefix("DATA "))
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// Decode the base64 token of `AUTH PLAIN`, stopping at padding.
fn decode_base64(encoded: &str) -> Vec<u8> {
    let mut buffer = 0u32;
    let mut bits = 0u32;
    let mut out = Vec::new();
    for byte in encoded.bytes() {
        if byte == b'=' {
            break;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            other => panic!("not base64: {}", char::from(other)),
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

#[tokio::test]
async fn smtp_delivery_speaks_the_protocol_and_writes_the_message() {
    let fake = FakeSmtp::start(false, false).await;
    let transport = SmtpTransport::new(fake.address());
    let mail = Mail::new(
        "Grace <hello@example.com>",
        ["one@example.com", "two@example.com"],
        "Hi",
    )
    .with_text("first line\n.leading dot");

    transport.deliver(&mail).await.unwrap();

    let logs = fake.finish().await;
    assert!(logs.iter().any(|line| line == "EHLO iron"), "{logs:?}");
    assert!(
        logs.iter()
            .any(|line| line == "MAIL FROM:<hello@example.com>"),
        "{logs:?}"
    );
    assert!(
        logs.iter().any(|line| line == "RCPT TO:<one@example.com>"),
        "{logs:?}"
    );
    assert!(
        logs.iter().any(|line| line == "RCPT TO:<two@example.com>"),
        "{logs:?}"
    );
    assert!(logs.iter().any(|line| line == "DATA"), "{logs:?}");

    let data = data_lines(&logs);
    assert!(data.contains("Subject: Hi"), "{data}");
    assert!(data.contains("From: Grace <hello@example.com>"), "{data}");
    assert!(
        data.contains("To: one@example.com, two@example.com"),
        "{data}"
    );
    assert!(data.contains("first line"), "{data}");
    // RFC 5321 transparency: the leading dot is doubled in DATA.
    assert!(data.contains("..leading dot"), "{data}");
}

#[tokio::test]
async fn a_rejected_recipient_is_an_error_with_the_reply() {
    let fake = FakeSmtp::start(true, false).await;
    let transport = SmtpTransport::new(fake.address());
    let mail =
        Mail::new("hello@example.com", ["rejected@example.com"], "Refused").with_text("body");

    let error = transport.deliver(&mail).await.unwrap_err();
    assert!(error.message().contains("550"), "{}", error.message());
    assert!(
        error.message().contains("no such mailbox"),
        "{}",
        error.message()
    );

    // The client stops at the rejected RCPT; the server sees the socket
    // close and finishes without a QUIT.
    let logs = fake.finish().await;
    assert!(
        logs.iter()
            .any(|line| line == "RCPT TO:<rejected@example.com>"),
        "{logs:?}"
    );
}

#[tokio::test]
async fn smtp_auth_plain_sends_the_credentials_and_delivers() {
    let fake = FakeSmtp::start(false, true).await;
    let transport = SmtpTransport::new(fake.address()).with_credentials("alice", "s3cret");
    let mail = Mail::new("hello@example.com", ["bob@example.com"], "Hi").with_text("body");

    transport.deliver(&mail).await.unwrap();

    let logs = fake.finish().await;
    let auth = logs
        .iter()
        .find(|line| line.starts_with("AUTH PLAIN "))
        .expect("an AUTH PLAIN command");
    let token = auth.strip_prefix("AUTH PLAIN ").unwrap();
    assert_eq!(decode_base64(token), b"\0alice\0s3cret");
    assert!(logs.iter().any(|line| line == "DATA"), "{logs:?}");
}

#[tokio::test]
async fn smtp_auth_requires_the_server_to_advertise_plain() {
    // This fake EHLO does not list AUTH, so a configured credential cannot
    // be sent: the client must stop rather than fall back to cleartext.
    let fake = FakeSmtp::start(false, false).await;
    let transport = SmtpTransport::new(fake.address()).with_credentials("alice", "s3cret");
    let mail = Mail::new("hello@example.com", ["bob@example.com"], "Hi").with_text("body");

    let error = transport.deliver(&mail).await.unwrap_err();
    assert!(
        error.message().contains("AUTH PLAIN"),
        "{}",
        error.message()
    );

    let logs = fake.finish().await;
    assert!(
        !logs.iter().any(|line| line.starts_with("AUTH")),
        "no credential was written: {logs:?}"
    );
    assert!(
        !logs.iter().any(|line| line.starts_with("MAIL FROM")),
        "the message was not sent unauthenticated: {logs:?}"
    );
}

/// A self-signed certificate for `localhost` and `127.0.0.1`, with a client
/// configuration that trusts only that certificate. The STARTTLS and
/// implicit-TLS fake servers share it, so both prove the same trust story.
fn self_signed_pair() -> (Arc<ClientConfig>, Arc<ServerConfig>) {
    let mut params = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
    params.subject_alt_names.push(rcgen::SanType::IpAddress(
        "127.0.0.1".parse::<IpAddr>().unwrap(),
    ));
    let key_pair = rcgen::KeyPair::generate().unwrap();
    let certificate = params.self_signed(&key_pair).unwrap();
    let cert_der = CertificateDer::from(certificate.der().to_vec());
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_pair.serialize_der()));

    // rustls deprecates the ring provider for lacking post-quantum algorithms,
    // but this crate enables only the ring feature.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server = ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert_der.clone()], key_der)
        .unwrap();

    let mut roots = RootCertStore::empty();
    roots.add(cert_der).unwrap();
    let client = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    (Arc::new(client), Arc::new(server))
}

/// A fake SMTP server that can advertise and accept STARTTLS.
///
/// The certificate is generated for `localhost` and `127.0.0.1`, and the
/// client is given a config that trusts only that certificate. Commands
/// received after the handshake are logged with a `TLS ` prefix, so a test
/// can tell whether credentials and the message crossed the encrypted side.
struct FakeStartTls {
    address: String,
    client_config: Arc<ClientConfig>,
    logs: Arc<Mutex<Vec<String>>>,
    handle: JoinHandle<()>,
}

impl FakeStartTls {
    async fn start(advertise_starttls: bool) -> FakeStartTls {
        let (client_config, server_config) = self_signed_pair();
        let acceptor = TlsAcceptor::from(server_config);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let logs = Arc::new(Mutex::new(Vec::new()));
        let server_logs = logs.clone();

        let handle = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let (read, mut write) = socket.into_split();
            let mut reader = BufReader::new(read);

            write
                .write_all(b"220 fake ESMTP iron-mail\r\n")
                .await
                .unwrap();
            let ehlo = read_command(&mut reader, &server_logs, "").await;
            assert!(ehlo.is_some(), "the client sent no EHLO");

            if advertise_starttls {
                write
                    .write_all(
                        b"250-fake\r\n250-STARTTLS\r\n250-AUTH PLAIN LOGIN\r\n250 SIZE 10240000\r\n",
                    )
                    .await
                    .unwrap();
                let command = read_command(&mut reader, &server_logs, "")
                    .await
                    .expect("the client should ask for STARTTLS");
                assert_eq!(command, "STARTTLS");
                write
                    .write_all(b"220 ready to start TLS\r\n")
                    .await
                    .unwrap();

                let read = reader.into_inner();
                let tcp = read.reunite(write).unwrap();
                let tls = acceptor.accept(tcp).await.unwrap();
                let (read, mut write) = tokio::io::split(tls);
                let mut reader = BufReader::new(read);
                serve_tls(&mut reader, &mut write, &server_logs).await;
            } else {
                write
                    .write_all(b"250-fake\r\n250-AUTH PLAIN LOGIN\r\n250 SIZE 10240000\r\n")
                    .await
                    .unwrap();
                // STARTTLS was requested, so the client must stop here. It
                // may close the connection instead of sending another line.
                let command = read_command(&mut reader, &server_logs, "").await;
                assert!(
                    command.is_none(),
                    "the client sent {command:?} without a STARTTLS advertisement"
                );
            }
        });

        FakeStartTls {
            address,
            client_config,
            logs,
            handle,
        }
    }

    fn address(&self) -> String {
        self.address.clone()
    }

    fn client_config(&self) -> Arc<ClientConfig> {
        self.client_config.clone()
    }

    async fn finish(self) -> Vec<String> {
        tokio::time::timeout(Duration::from_secs(5), self.handle)
            .await
            .expect("the fake STARTTLS server should finish")
            .expect("the fake STARTTLS server task should not panic");
        self.logs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

async fn read_command<R>(
    reader: &mut R,
    logs: &Arc<Mutex<Vec<String>>>,
    prefix: &str,
) -> Option<String>
where
    R: AsyncBufRead + Unpin,
{
    let mut line = String::new();
    let read = reader.read_line(&mut line).await.ok()?;
    if read == 0 {
        return None;
    }
    let command = line.trim_end_matches(['\r', '\n']).to_string();
    logs.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(format!("{prefix}{command}"));
    Some(command)
}

async fn serve_tls<R, W>(reader: &mut R, write: &mut W, logs: &Arc<Mutex<Vec<String>>>)
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut in_data = false;
    loop {
        let Some(command) = read_command(reader, logs, "TLS ").await else {
            break;
        };
        if in_data {
            if command == "." {
                in_data = false;
                write.write_all(b"250 accepted\r\n").await.unwrap();
            }
            continue;
        }

        let upper = command.to_ascii_uppercase();
        if upper.starts_with("EHLO") {
            write
                .write_all(b"250-fake\r\n250-AUTH PLAIN LOGIN\r\n250 SIZE 10240000\r\n")
                .await
                .unwrap();
        } else if upper.starts_with("AUTH PLAIN") {
            write.write_all(b"235 authenticated\r\n").await.unwrap();
        } else if upper.starts_with("MAIL FROM") {
            write.write_all(b"250 sender ok\r\n").await.unwrap();
        } else if upper.starts_with("RCPT TO") {
            write.write_all(b"250 recipient ok\r\n").await.unwrap();
        } else if upper.starts_with("DATA") {
            in_data = true;
            write
                .write_all(b"354 end with a line containing only a dot\r\n")
                .await
                .unwrap();
        } else if upper.starts_with("QUIT") {
            write.write_all(b"221 goodbye\r\n").await.unwrap();
            break;
        } else {
            write.write_all(b"250 ok\r\n").await.unwrap();
        }
    }
}

#[tokio::test]
async fn smtp_starttls_upgrades_before_auth_and_delivery() {
    let fake = FakeStartTls::start(true).await;
    let transport = SmtpTransport::new(fake.address())
        .starttls()
        .with_tls_config(fake.client_config())
        .with_credentials("alice", "s3cret");
    let mail =
        Mail::new("hello@example.com", ["bob@example.com"], "Hi").with_text("encrypted body");

    transport.deliver(&mail).await.unwrap();

    let logs = fake.finish().await;
    assert!(logs.iter().any(|line| line == "EHLO iron"), "{logs:?}");
    assert!(logs.iter().any(|line| line == "STARTTLS"), "{logs:?}");
    assert!(
        logs.iter().any(|line| line == "TLS EHLO iron"),
        "the client did not EHLO again after the handshake: {logs:?}"
    );
    let auth = logs
        .iter()
        .find(|line| line.starts_with("TLS AUTH PLAIN "))
        .expect("AUTH PLAIN should be sent over TLS");
    assert_eq!(
        decode_base64(auth.strip_prefix("TLS AUTH PLAIN ").unwrap()),
        b"\0alice\0s3cret"
    );
    assert!(
        logs.iter()
            .any(|line| line == "TLS MAIL FROM:<hello@example.com>"),
        "the envelope should be sent over TLS: {logs:?}"
    );
    assert!(
        logs.iter().any(|line| line == "TLS DATA"),
        "the message should be sent over TLS: {logs:?}"
    );
    assert!(
        logs.iter().any(|line| line == "TLS encrypted body"),
        "the body should be sent over TLS: {logs:?}"
    );
    assert!(
        !logs.iter().any(|line| line.starts_with("AUTH PLAIN ")),
        "credentials must not be sent before the handshake: {logs:?}"
    );
}

#[tokio::test]
async fn smtp_starttls_requires_the_server_to_advertise_it() {
    let fake = FakeStartTls::start(false).await;
    let transport = SmtpTransport::new(fake.address())
        .starttls()
        .with_tls_config(fake.client_config());
    let mail = Mail::new("hello@example.com", ["bob@example.com"], "Hi").with_text("body");

    let error = transport.deliver(&mail).await.unwrap_err();
    assert!(error.message().contains("STARTTLS"), "{}", error.message());

    let logs = fake.finish().await;
    assert!(
        !logs.iter().any(|line| line == "STARTTLS"),
        "the client must not ask for STARTTLS when it is not advertised: {logs:?}"
    );
    assert!(
        !logs.iter().any(|line| line.starts_with("TLS ")),
        "no TLS handshake should have started: {logs:?}"
    );
}

/// A fake SMTP server that expects TLS from the first byte, as port 465 does.
/// Every command arrives after the handshake, and `serve_tls` logs them with
/// the `TLS ` prefix.
struct FakeImplicitTls {
    address: String,
    client_config: Arc<ClientConfig>,
    logs: Arc<Mutex<Vec<String>>>,
    handle: JoinHandle<()>,
}

impl FakeImplicitTls {
    async fn start() -> FakeImplicitTls {
        let (client_config, server_config) = self_signed_pair();
        let acceptor = TlsAcceptor::from(server_config);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let logs = Arc::new(Mutex::new(Vec::new()));
        let server_logs = logs.clone();

        let handle = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(socket).await.unwrap();
            let (read, mut write) = tokio::io::split(tls);
            let mut reader = BufReader::new(read);
            write
                .write_all(b"220 fake ESMTP iron-mail\r\n")
                .await
                .unwrap();
            serve_tls(&mut reader, &mut write, &server_logs).await;
        });

        FakeImplicitTls {
            address,
            client_config,
            logs,
            handle,
        }
    }

    fn address(&self) -> String {
        self.address.clone()
    }

    fn client_config(&self) -> Arc<ClientConfig> {
        self.client_config.clone()
    }

    async fn finish(self) -> Vec<String> {
        tokio::time::timeout(Duration::from_secs(5), self.handle)
            .await
            .expect("the fake implicit-TLS server should finish")
            .expect("the fake implicit-TLS server task should not panic");
        self.logs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

#[tokio::test]
async fn smtp_implicit_tls_encrypts_from_the_first_byte() {
    let fake = FakeImplicitTls::start().await;
    let transport = SmtpTransport::new(fake.address())
        .implicit_tls()
        .with_tls_config(fake.client_config());
    let mail =
        Mail::new("hello@example.com", ["bob@example.com"], "Hi").with_text("encrypted body");

    transport.deliver(&mail).await.unwrap();

    let logs = fake.finish().await;
    assert!(logs.iter().any(|line| line == "TLS EHLO iron"), "{logs:?}");
    assert!(
        logs.iter()
            .any(|line| line == "TLS MAIL FROM:<hello@example.com>"),
        "the envelope crossed over TLS: {logs:?}"
    );
    assert!(
        logs.iter()
            .any(|line| line == "TLS RCPT TO:<bob@example.com>"),
        "{logs:?}"
    );
    assert!(logs.iter().any(|line| line == "TLS DATA"), "{logs:?}");
    assert!(
        logs.iter().any(|line| line == "TLS encrypted body"),
        "{logs:?}"
    );
    assert!(
        !logs.iter().any(|line| line.contains("STARTTLS")),
        "SMTP over TLS never negotiates an upgrade: {logs:?}"
    );
}

#[tokio::test]
async fn smtp_implicit_tls_never_falls_back_to_plaintext() {
    // A server that speaks plaintext: its `220` greeting is not a TLS record,
    // so the handshake fails. The client must answer with an error rather
    // than retrying the delivery unencrypted.
    let fake = FakeSmtp::start(false, false).await;
    let transport = SmtpTransport::new(fake.address()).implicit_tls();
    let mail = Mail::new("hello@example.com", ["bob@example.com"], "Hi")
        .with_text("must not cross in the clear");

    let error = transport.deliver(&mail).await.unwrap_err();
    assert!(
        error.message().contains("TLS handshake"),
        "{}",
        error.message()
    );

    let logs = fake.finish().await;
    assert!(
        !logs.iter().any(|line| line.starts_with("MAIL FROM")),
        "the envelope must not be written in the clear: {logs:?}"
    );
    assert!(
        !logs.iter().any(|line| line.starts_with("DATA")),
        "the message must not be written in the clear: {logs:?}"
    );
}

/// A mailer with a body override: no template file is needed, so the test
/// can render into a temporary `views/` directory.
struct LaterWelcome;

impl Mailer for LaterWelcome {
    fn action(&self) -> &'static str {
        "welcome"
    }

    fn from(&self) -> String {
        "hello@example.com".into()
    }

    fn to(&self) -> Vec<String> {
        vec!["later@example.com".into()]
    }

    fn subject(&self) -> String {
        "Later".into()
    }

    fn text_body(&self) -> Option<String> {
        Some("queued body".into())
    }
}

/// A temporary views root; the body override means it stays empty.
fn views() -> (PathBuf, ViewEngine) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "iron-mail-later-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).unwrap();
    let engine = ViewEngine::new(&root, true);
    (root, engine)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deliver_later_enqueues_on_the_mail_queue_and_sends_when_performed() {
    let fake = FakeSmtp::start(false, false).await;
    let transport = SmtpTransport::new(fake.address());
    let queue = Queue::new(MemoryAdapter::new());
    let (root, views) = views();

    LaterWelcome
        .deliver_later(&views, &queue, &transport)
        .unwrap();

    // The message was rendered and queued, not sent: the fake server has not
    // accepted a connection.
    assert_eq!(queue.len("mail"), 1, "the job names the mail queue");
    assert_eq!(queue.len("default"), 0);
    assert!(
        fake.logs().is_empty(),
        "nothing is sent before a worker runs"
    );

    let outcome = queue.perform_one("mail").await.expect("a queued job");
    assert!(outcome.is_success(), "{outcome:?}");
    assert_eq!(outcome.attempts(), 1);
    assert_eq!(queue.len("mail"), 0, "the job left the queue");

    let logs = fake.finish().await;
    let data = data_lines(&logs);
    assert!(data.contains("Subject: Later"), "{data}");
    assert!(data.contains("queued body"), "{data}");
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deliver_later_reports_an_smtp_failure_without_retrying() {
    let fake = FakeSmtp::start(true, false).await;
    let transport = SmtpTransport::new(fake.address());
    let queue = Queue::new(MemoryAdapter::new());
    let (root, views) = views();

    // `rejected@` is refused by the fake server's RCPT TO.
    struct Rejected;
    impl Mailer for Rejected {
        fn action(&self) -> &'static str {
            "welcome"
        }
        fn from(&self) -> String {
            "hello@example.com".into()
        }
        fn to(&self) -> Vec<String> {
            vec!["rejected@example.com".into()]
        }
        fn subject(&self) -> String {
            "Refused".into()
        }
        fn text_body(&self) -> Option<String> {
            Some("body".into())
        }
    }

    Rejected.deliver_later(&views, &queue, &transport).unwrap();
    let outcome = queue.perform_one("mail").await.expect("a queued job");

    assert!(outcome.is_failure());
    assert_eq!(outcome.attempts(), 1, "SMTP delivery is not retried");
    let error = outcome.error().expect("the SMTP error");
    assert!(error.message().contains("550"), "{}", error.message());

    let logs = fake.finish().await;
    assert!(
        logs.iter()
            .any(|line| line == "RCPT TO:<rejected@example.com>"),
        "{logs:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn test_mode_captures_without_connecting_to_an_smtp_server() {
    // No fake server is started: a test delivery must not try to reach one.
    let transport = iron_mail::TestTransport::new();
    let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("body");
    transport.deliver(&mail).await.unwrap();
    assert_eq!(transport.len(), 1);
}

/// The in-process tests prove the protocol. This one proves the part a
/// mailer depends on: the SMTP conversation crosses a real OS process
/// boundary, so the greeting, the socket and the DATA lines are not an
/// artefact of the test's own runtime.
///
/// The child is this same test binary, re-run with `--exact` and a guard
/// environment variable. The child branch serves one delivery and returns;
/// only the parent branch spawns, so the test cannot recurse.
#[tokio::test]
async fn smtp_delivery_crosses_an_os_process_boundary() {
    const CHILD_GUARD: &str = "IRON_MAIL_SMTP_CHILD";
    const CAPTURE: &str = "IRON_MAIL_SMTP_CAPTURE";
    const TEST_NAME: &str = "smtp_delivery_crosses_an_os_process_boundary";

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let capture = std::env::temp_dir().join(format!(
        "iron-mail-cross-process-{}-{}.txt",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));

    if std::env::var_os(CHILD_GUARD).is_some() {
        let path = std::env::var_os(CAPTURE).expect("the parent passes a capture path");
        let fake = FakeSmtp::start(false, false).await;
        // The harness prints too, so the parent looks for this marker.
        println!("IRON_SMTP_ADDRESS {}", fake.address());
        let logs = fake.finish().await;
        std::fs::write(path, logs.join("\r\n")).expect("the child can write its capture");
        return;
    }

    let executable = std::env::current_exe().expect("the test binary has a path");
    let mut child = tokio::process::Command::new(executable)
        .arg("--exact")
        .arg(TEST_NAME)
        .arg("--nocapture")
        .env(CHILD_GUARD, "1")
        .env(CAPTURE, &capture)
        .stdout(Stdio::piped())
        .spawn()
        .expect("the child process starts");
    let stdout = child.stdout.take().expect("the child has a piped stdout");
    let mut lines = BufReader::new(stdout).lines();

    let address = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(line) = lines
            .next_line()
            .await
            .expect("the child stdout is readable")
        {
            if let Some(address) = line.strip_prefix("IRON_SMTP_ADDRESS ") {
                return address.trim().to_string();
            }
        }
        panic!("the child exited before printing its address");
    })
    .await
    .expect("the child prints its address in time");

    let transport = SmtpTransport::new(address);
    let mail = Mail::new("hello@example.com", ["child@example.com"], "Cross process")
        .with_text("from another process");
    transport.deliver(&mail).await.unwrap();

    let status = tokio::time::timeout(Duration::from_secs(20), child.wait())
        .await
        .expect("the child finishes after one delivery")
        .expect("the child can be waited on");
    assert!(status.success(), "the child failed: {status:?}");
    // Drain whatever the harness printed after the marker, so the child can
    // never block writing to a full pipe.
    while let Ok(Some(_)) = lines.next_line().await {}

    let captured = std::fs::read_to_string(&capture).expect("the child left its capture");
    assert!(captured.contains("EHLO iron"), "{captured}");
    assert!(
        captured.contains("MAIL FROM:<hello@example.com>"),
        "{captured}"
    );
    assert!(
        captured.contains("RCPT TO:<child@example.com>"),
        "{captured}"
    );
    assert!(
        captured.contains("DATA Subject: Cross process"),
        "{captured}"
    );
    assert!(captured.contains("from another process"), "{captured}");
    let _ = std::fs::remove_file(&capture);
}
