//! Where a message goes: Rails' `delivery_method`.
//!
//! [`SmtpTransport`] speaks SMTP over a socket. [`TestTransport`] and
//! [`MemoryTransport`] capture messages without a socket, which is Rails'
//! `delivery_method = :test` and the reason a mailer test does not need a
//! network.

use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use iron::{Error, Result};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use crate::mail::{base64_encode, dot_stuffed, envelope_address};
use crate::Mail;

/// A delivery method: SMTP, a captured test transport, or an application's own.
///
/// `deliver` is an `async fn` in the trait, like [`iron::Model`]'s class
/// methods: a transport is used through a concrete type, never through
/// `dyn Transport`, so the future does not need a `Send` bound here.
///
/// ```
/// use iron_mail::{Mail, Transport};
///
/// struct Logging;
///
/// impl Transport for Logging {
///     async fn deliver(&self, mail: &Mail) -> iron::Result<()> {
///         println!("sending {}", mail.subject());
///         Ok(())
///     }
/// }
/// ```
pub trait Transport: Send + Sync {
    /// Deliver one message, or return why the transport refused it.
    ///
    /// ```
    /// use iron_mail::{Mail, MemoryTransport, Transport};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let transport = MemoryTransport::new();
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("body");
    /// transport.deliver(&mail).await?;
    /// assert_eq!(transport.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    fn deliver(&self, mail: &Mail) -> impl std::future::Future<Output = Result<()>> + Send;
}

/// Messages captured by a test, in delivery order.
#[derive(Debug, Default)]
struct Deliveries {
    captured: Mutex<Vec<Mail>>,
}

impl Deliveries {
    fn push(&self, mail: Mail) {
        self.captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(mail);
    }

    fn all(&self) -> Vec<Mail> {
        self.captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn last(&self) -> Option<Mail> {
        self.captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .last()
            .cloned()
    }

    fn clear(&self) {
        self.captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    fn len(&self) -> usize {
        self.captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

/// Rails' `delivery_method = :test`: captures messages and never opens a
/// socket, so a mailer test can assert what would have been sent.
///
/// ```ignore
/// let transport = TestTransport::new();
/// Welcome { user }.deliver(&views, &transport).await?;
/// assert_eq!(transport.deliveries().len(), 1);
/// ```
///
/// That example is `ignore`d because `Welcome` and its views belong to the
/// application.
#[derive(Debug, Default)]
pub struct TestTransport {
    deliveries: Deliveries,
}

impl TestTransport {
    /// A transport that has captured nothing yet.
    ///
    /// ```
    /// use iron_mail::TestTransport;
    ///
    /// let transport = TestTransport::new();
    /// assert!(transport.is_empty());
    /// ```
    pub fn new() -> TestTransport {
        TestTransport::default()
    }

    /// Every delivered message, in order.
    ///
    /// ```
    /// use iron_mail::{Mail, TestTransport, Transport};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let transport = TestTransport::new();
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("body");
    /// transport.deliver(&mail).await?;
    /// assert_eq!(transport.deliveries().len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub fn deliveries(&self) -> Vec<Mail> {
        self.deliveries.all()
    }

    /// The most recently delivered message.
    ///
    /// ```
    /// use iron_mail::{Mail, TestTransport, Transport};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let transport = TestTransport::new();
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Latest").with_text("body");
    /// transport.deliver(&mail).await?;
    /// assert_eq!(transport.last().unwrap().subject(), "Latest");
    /// # Ok(())
    /// # }
    /// ```
    pub fn last(&self) -> Option<Mail> {
        self.deliveries.last()
    }

    /// Forget every captured message, as Rails' `ActionMailer::Base.deliveries.clear` does.
    ///
    /// ```
    /// use iron_mail::{Mail, TestTransport, Transport};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let transport = TestTransport::new();
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("body");
    /// transport.deliver(&mail).await?;
    /// transport.clear();
    /// assert!(transport.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub fn clear(&self) {
        self.deliveries.clear();
    }

    /// How many messages it has captured.
    ///
    /// ```
    /// use iron_mail::{Mail, TestTransport, Transport};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let transport = TestTransport::new();
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("body");
    /// transport.deliver(&mail).await?;
    /// assert_eq!(transport.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub fn len(&self) -> usize {
        self.deliveries.len()
    }

    /// Whether it has captured nothing.
    ///
    /// ```
    /// use iron_mail::TestTransport;
    ///
    /// assert!(TestTransport::new().is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Transport for TestTransport {
    async fn deliver(&self, mail: &Mail) -> Result<()> {
        mail.validate()?;
        self.deliveries.push(mail.clone());
        Ok(())
    }
}

/// A capturing transport for development and for tests that want to inspect
/// what a background task would have sent.
///
/// It is the same behaviour as [`TestTransport`]; the two names mark the two
/// Rails settings (`:test` and a memory transport in a test suite) that a
/// reader may look for.
///
/// ```
/// use iron_mail::{Mail, MemoryTransport, Transport};
///
/// # #[tokio::main]
/// # async fn main() -> iron::Result<()> {
/// let transport = MemoryTransport::new();
/// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("body");
/// transport.deliver(&mail).await?;
/// assert_eq!(transport.last().unwrap().subject(), "Hi");
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Default)]
pub struct MemoryTransport {
    deliveries: Deliveries,
}

impl MemoryTransport {
    /// A transport that has captured nothing yet.
    ///
    /// ```
    /// use iron_mail::MemoryTransport;
    ///
    /// assert!(MemoryTransport::new().is_empty());
    /// ```
    pub fn new() -> MemoryTransport {
        MemoryTransport::default()
    }

    /// Every delivered message, in order.
    ///
    /// ```
    /// use iron_mail::{Mail, MemoryTransport, Transport};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let transport = MemoryTransport::new();
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("body");
    /// transport.deliver(&mail).await?;
    /// assert_eq!(transport.deliveries().len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub fn deliveries(&self) -> Vec<Mail> {
        self.deliveries.all()
    }

    /// The most recently delivered message.
    ///
    /// ```
    /// use iron_mail::{Mail, MemoryTransport, Transport};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let transport = MemoryTransport::new();
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Latest").with_text("body");
    /// transport.deliver(&mail).await?;
    /// assert_eq!(transport.last().unwrap().subject(), "Latest");
    /// # Ok(())
    /// # }
    /// ```
    pub fn last(&self) -> Option<Mail> {
        self.deliveries.last()
    }

    /// Forget every captured message.
    ///
    /// ```
    /// use iron_mail::{Mail, MemoryTransport, Transport};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let transport = MemoryTransport::new();
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("body");
    /// transport.deliver(&mail).await?;
    /// transport.clear();
    /// assert!(transport.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub fn clear(&self) {
        self.deliveries.clear();
    }

    /// How many messages it has captured.
    ///
    /// ```
    /// use iron_mail::{Mail, MemoryTransport, Transport};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let transport = MemoryTransport::new();
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("body");
    /// transport.deliver(&mail).await?;
    /// assert_eq!(transport.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub fn len(&self) -> usize {
        self.deliveries.len()
    }

    /// Whether it has captured nothing.
    ///
    /// ```
    /// use iron_mail::MemoryTransport;
    ///
    /// assert!(MemoryTransport::new().is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Transport for MemoryTransport {
    async fn deliver(&self, mail: &Mail) -> Result<()> {
        mail.validate()?;
        self.deliveries.push(mail.clone());
        Ok(())
    }
}

/// How the SMTP connection is protected, as one value rather than two flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TlsMode {
    /// No TLS: the default.
    Plain,
    /// Upgrade with `STARTTLS` after the greeting.
    StartTls,
    /// TLS from the first byte, usually port 465.
    Implicit,
}

/// Rails' `delivery_method = :smtp`: SMTP on a socket, plain by default and
/// with optional STARTTLS and `AUTH PLAIN`.
///
/// The client sends `EHLO`, `MAIL FROM`, one `RCPT TO` per recipient,
/// `DATA` with the message (dot-stuffed, as RFC 5321 requires), and `QUIT`.
/// With [`SmtpTransport::with_credentials`] it authenticates with `AUTH
/// PLAIN` after `EHLO`, provided the server advertises that mechanism; a
/// server that does not is an error, never a silent unauthenticated send.
///
/// Plain SMTP remains the default. [`SmtpTransport::starttls`] upgrades the
/// connection after the greeting and before credentials or the message are
/// written, and fails if the server does not advertise STARTTLS.
/// [`SmtpTransport::implicit_tls`] speaks TLS from the first byte (usually
/// port 465): the handshake happens before the server's greeting, so no byte
/// of the conversation is ever in the clear. The two are alternatives, and
/// setting one clears the other. The default trust store is the public webpki
/// root set; [`SmtpTransport::with_tls_config`] supplies a custom
/// [`ClientConfig`] for a private CA or a test, in either TLS mode.
///
/// ```
/// use iron_mail::SmtpTransport;
///
/// let transport = SmtpTransport::new("smtp.example.com:465").implicit_tls();
/// assert_eq!(transport.address(), "smtp.example.com:465");
/// ```
#[derive(Clone)]
pub struct SmtpTransport {
    address: String,
    credentials: Option<(String, String)>,
    tls: TlsMode,
    tls_config: Option<Arc<ClientConfig>>,
}

impl fmt::Debug for SmtpTransport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SmtpTransport")
            .field("address", &self.address)
            .field(
                "credentials",
                &self.credentials.as_ref().map(|(username, _)| username),
            )
            .field("tls", &self.tls)
            .field("tls_config", &self.tls_config.as_ref().map(|_| "custom"))
            .finish()
    }
}

impl SmtpTransport {
    /// `address` is a `host:port` the client connects to. Plain SMTP is the
    /// default.
    ///
    /// ```
    /// use iron_mail::SmtpTransport;
    ///
    /// let transport = SmtpTransport::new("smtp.example.com:25");
    /// assert_eq!(transport.address(), "smtp.example.com:25");
    /// ```
    pub fn new(address: impl Into<String>) -> SmtpTransport {
        SmtpTransport {
            address: address.into(),
            credentials: None,
            tls: TlsMode::Plain,
            tls_config: None,
        }
    }

    /// Authenticate with `AUTH PLAIN` after `EHLO`.
    ///
    /// The username and password are sent base64-encoded as SMTP requires;
    /// base64 is encoding, not encryption. Use [`SmtpTransport::starttls`] on
    /// a submission port that upgrades, or [`SmtpTransport::implicit_tls`] on
    /// port 465, so the credentials do not cross the network in the clear.
    ///
    /// ```
    /// use iron_mail::SmtpTransport;
    ///
    /// let transport = SmtpTransport::new("smtp.example.com:587")
    ///     .with_credentials("user", "secret");
    /// assert_eq!(transport.address(), "smtp.example.com:587");
    /// ```
    pub fn with_credentials(
        mut self,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> SmtpTransport {
        self.credentials = Some((username.into(), password.into()));
        self
    }

    /// Negotiate STARTTLS after the first `EHLO`, before authenticating or
    /// sending the message.
    ///
    /// A server that does not advertise STARTTLS is an error; the client never
    /// falls back to plaintext. The certificate is checked against the public
    /// webpki roots unless [`SmtpTransport::with_tls_config`] supplies another
    /// configuration. Calling it clears [`SmtpTransport::implicit_tls`]: the
    /// two TLS modes are alternatives, never a sequence.
    ///
    /// ```
    /// use iron_mail::SmtpTransport;
    ///
    /// let transport = SmtpTransport::new("smtp.example.com:587").starttls();
    /// assert_eq!(transport.address(), "smtp.example.com:587");
    /// ```
    pub fn starttls(mut self) -> SmtpTransport {
        self.tls = TlsMode::StartTls;
        self
    }

    /// Speak TLS from the first byte, usually port 465, as SMTP over TLS.
    ///
    /// The handshake happens before the server's `220` greeting, so the whole
    /// conversation is encrypted. A failed handshake is an error; the client
    /// never retries in plaintext. Calling it clears
    /// [`SmtpTransport::starttls`], because a connection is encrypted either
    /// from its first byte or after an upgrade, not both.
    ///
    /// ```
    /// use iron_mail::SmtpTransport;
    ///
    /// let transport = SmtpTransport::new("smtp.example.com:465").implicit_tls();
    /// assert_eq!(transport.address(), "smtp.example.com:465");
    /// ```
    pub fn implicit_tls(mut self) -> SmtpTransport {
        self.tls = TlsMode::Implicit;
        self
    }

    /// Use `config` for a TLS handshake instead of the public roots.
    ///
    /// This is for a private CA, a pinned certificate, or a test, and applies
    /// to both [`SmtpTransport::starttls`] and
    /// [`SmtpTransport::implicit_tls`]. It does not enable TLS by itself; call
    /// one of those as well. The caller remains responsible for certificate
    /// verification: this crate ships no insecure verifier.
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use iron_mail::SmtpTransport;
    /// use rustls::{ClientConfig, RootCertStore};
    ///
    /// let config = Arc::new(
    ///     ClientConfig::builder()
    ///         .with_root_certificates(RootCertStore::empty())
    ///         .with_no_client_auth(),
    /// );
    /// let transport = SmtpTransport::new("smtp.example.com:587")
    ///     .starttls()
    ///     .with_tls_config(config);
    /// assert_eq!(transport.address(), "smtp.example.com:587");
    /// ```
    pub fn with_tls_config(mut self, config: Arc<ClientConfig>) -> SmtpTransport {
        self.tls_config = Some(config);
        self
    }

    /// The `host:port` the client connects to.
    ///
    /// ```
    /// use iron_mail::SmtpTransport;
    ///
    /// let transport = SmtpTransport::new("127.0.0.1:2525");
    /// assert_eq!(transport.address(), "127.0.0.1:2525");
    /// ```
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Speak SMTP until the server accepted the message, or return the reply
    /// that refused it.
    async fn send(&self, mail: &Mail) -> Result<()> {
        let message = mail.to_message()?;
        let from = envelope_address(mail.from())?.to_string();
        let recipients: Vec<String> = mail
            .to()
            .iter()
            .map(|address| envelope_address(address).map(str::to_string))
            .collect::<Result<Vec<_>>>()?;
        // Parse the name before opening the socket, so a bad `host:port` fails
        // before the client has sent a STARTTLS command or a handshake.
        let tls_name = match self.tls {
            TlsMode::Plain => None,
            TlsMode::StartTls | TlsMode::Implicit => Some(server_name(&self.address)?),
        };

        let stream = TcpStream::connect(&self.address).await.map_err(|err| {
            Error::internal(format!(
                "could not connect to the SMTP server at {}: {err}",
                self.address
            ))
        })?;

        // SMTP over TLS: the handshake comes before the greeting, so every
        // byte of the conversation is encrypted. Nothing is written in the
        // clear here, and a failed handshake is never retried as plaintext.
        if self.tls == TlsMode::Implicit {
            let name = tls_name.expect("an implicit TLS transport parsed its server name");
            let config = self.tls_config.clone().unwrap_or_else(default_tls_config);
            let tls = TlsConnector::from(config)
                .connect(name, stream)
                .await
                .map_err(|error| Error::internal(format!("SMTP TLS handshake failed: {error}")))?;
            let (read, mut write) = tokio::io::split(tls);
            let mut reader = BufReader::new(read);
            expect_reply(&mut reader, &[220]).await?;
            command(&mut write, "EHLO iron\r\n").await?;
            let ehlo = expect_reply(&mut reader, &[250]).await?;
            return send_authenticated(
                &mut reader,
                &mut write,
                &ehlo,
                self.credentials.as_ref(),
                &from,
                &recipients,
                &message,
            )
            .await;
        }

        let (read, mut write) = stream.into_split();
        let mut reader = BufReader::new(read);

        expect_reply(&mut reader, &[220]).await?;
        command(&mut write, "EHLO iron\r\n").await?;
        let mut ehlo = expect_reply(&mut reader, &[250]).await?;

        if self.tls == TlsMode::StartTls {
            if !advertises(&ehlo, "STARTTLS") {
                return Err(Error::internal(
                    "the SMTP server does not advertise STARTTLS",
                ));
            }
            command(&mut write, "STARTTLS\r\n").await?;
            expect_reply(&mut reader, &[220]).await?;

            // Discard any bytes buffered past the 220: RFC 3207 says the
            // server must not send anything after its STARTTLS reply, and the
            // TLS handshake starts from the first byte of the new stream.
            let read = reader.into_inner();
            let tcp = read
                .reunite(write)
                .map_err(|_| Error::internal("could not rejoin the SMTP stream for STARTTLS"))?;
            let name = tls_name.expect("a STARTTLS transport parsed its server name");
            let config = self.tls_config.clone().unwrap_or_else(default_tls_config);
            let connector = TlsConnector::from(config);
            let tls = connector.connect(name, tcp).await.map_err(|error| {
                Error::internal(format!("SMTP STARTTLS handshake failed: {error}"))
            })?;

            let (read, mut write) = tokio::io::split(tls);
            let mut reader = BufReader::new(read);
            command(&mut write, "EHLO iron\r\n").await?;
            ehlo = expect_reply(&mut reader, &[250]).await?;
            return send_authenticated(
                &mut reader,
                &mut write,
                &ehlo,
                self.credentials.as_ref(),
                &from,
                &recipients,
                &message,
            )
            .await;
        }

        send_authenticated(
            &mut reader,
            &mut write,
            &ehlo,
            self.credentials.as_ref(),
            &from,
            &recipients,
            &message,
        )
        .await
    }
}

impl Transport for SmtpTransport {
    async fn deliver(&self, mail: &Mail) -> Result<()> {
        self.send(mail).await
    }
}

async fn command<W>(write: &mut W, line: &str) -> Result<()>
where
    W: AsyncWrite + Unpin + ?Sized,
{
    write.write_all(line.as_bytes()).await.map_err(io_error)
}

async fn expect_reply<R>(reader: &mut R, expected: &[u16]) -> Result<String>
where
    R: AsyncBufRead + Unpin + ?Sized,
{
    let (code, reply) = read_reply(reader).await?;
    if !expected.contains(&code) {
        let expected = expected
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(" or ");
        return Err(Error::internal(format!(
            "the SMTP server replied {code} where {expected} was expected: {}",
            one_line(&reply)
        )));
    }
    Ok(reply)
}

/// Finish the conversation after the final `EHLO`: authenticate if asked,
/// then write the envelope and the message. Generic over the stream so the
/// plain and TLS paths run this one implementation.
async fn send_authenticated<R, W>(
    reader: &mut R,
    write: &mut W,
    ehlo: &str,
    credentials: Option<&(String, String)>,
    from: &str,
    recipients: &[String],
    message: &str,
) -> Result<()>
where
    R: AsyncBufRead + Unpin + ?Sized,
    W: AsyncWrite + Unpin + ?Sized,
{
    if let Some((username, password)) = credentials {
        if username.contains(['\r', '\n']) || password.contains(['\r', '\n']) {
            return Err(Error::internal(
                "SMTP credentials cannot contain a carriage return or line feed",
            ));
        }
        if !auth_mechanisms(ehlo)
            .iter()
            .any(|mechanism| mechanism.eq_ignore_ascii_case("PLAIN"))
        {
            return Err(Error::internal(
                "the SMTP server does not advertise AUTH PLAIN",
            ));
        }
        let token = base64_encode(format!("\0{username}\0{password}").as_bytes());
        command(write, &format!("AUTH PLAIN {token}\r\n")).await?;
        expect_reply(reader, &[235]).await?;
    }

    command(write, &format!("MAIL FROM:<{from}>\r\n")).await?;
    expect_reply(reader, &[250]).await?;

    for recipient in recipients {
        command(write, &format!("RCPT TO:<{recipient}>\r\n")).await?;
        expect_reply(reader, &[250, 251]).await?;
    }

    command(write, "DATA\r\n").await?;
    expect_reply(reader, &[354]).await?;

    let stuffed = dot_stuffed(message);
    write
        .write_all(stuffed.as_bytes())
        .await
        .map_err(io_error)?;
    if !stuffed.ends_with("\r\n") {
        write.write_all(b"\r\n").await.map_err(io_error)?;
    }
    write.write_all(b".\r\n").await.map_err(io_error)?;
    expect_reply(reader, &[250]).await?;

    // `QUIT` is courtesy: the message was accepted by the 250 above, so
    // a server that closes the socket here has not lost it.
    let _ = command(write, "QUIT\r\n").await;
    let _ = expect_reply(reader, &[221]).await;
    Ok(())
}

/// The process crypto provider, or the ring provider when none is installed.
///
/// iron-mail enables only rustls' `ring` feature, so ring is the provider the
/// crate features select. The deprecation note is about post-quantum support;
/// switching to `aws-lc-rs` would add a C build dependency.
fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    if let Some(provider) = rustls::crypto::CryptoProvider::get_default() {
        return provider.clone();
    }
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    provider
}

/// The public roots used when no custom TLS configuration is supplied.
#[allow(deprecated)]
fn default_tls_config() -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    Arc::new(
        ClientConfig::builder_with_provider(crypto_provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

/// The TLS server name from `host:port`, including a bracketed IPv6 host.
fn server_name(address: &str) -> Result<ServerName<'static>> {
    let host = if let Some(rest) = address.strip_prefix('[') {
        rest.split_once(']')
            .map(|(host, _)| host)
            .ok_or_else(|| Error::internal(format!("`{address}` has no closing `]`")))?
    } else {
        address
            .rsplit_once(':')
            .map(|(host, _)| host)
            .unwrap_or(address)
    };
    if host.is_empty() {
        return Err(Error::internal(format!(
            "`{address}` has no host for the TLS server name"
        )));
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(ServerName::IpAddress(ip.into()));
    }
    ServerName::try_from(host.to_string())
        .map_err(|_| Error::internal(format!("`{host}` is not a valid TLS server name")))
}

/// Whether an `EHLO` reply advertises `capability` as a whole token.
fn advertises(reply: &str, capability: &str) -> bool {
    reply.lines().any(|line| {
        let line = line.trim_end_matches(['\r', '\n']);
        line.get(4..)
            .map(|rest| {
                rest.split_whitespace()
                    .any(|token| token.eq_ignore_ascii_case(capability))
            })
            .unwrap_or(false)
    })
}

/// The mechanisms an EHLO reply advertises, from its `250-AUTH ...` lines.
///
/// RFC 5321's multiline form is `250-AUTH PLAIN LOGIN`; the space form
/// (`250 AUTH PLAIN`) is accepted too, and the comparison is ASCII
/// case-insensitive.
fn auth_mechanisms(reply: &str) -> Vec<String> {
    let mut mechanisms = Vec::new();
    for line in reply.lines() {
        let line = line.trim_end_matches(['\r', '\n']);
        let Some(rest) = line.get(4..) else {
            continue;
        };
        if rest.len() >= 4 && rest[..4].eq_ignore_ascii_case("AUTH") {
            mechanisms.extend(rest[4..].split_whitespace().map(str::to_string));
        }
    }
    mechanisms
}

/// Read one reply, following RFC 5321's multiline form: `250-first` lines
/// continue until a line with a space after the code.
async fn read_reply<R>(reader: &mut R) -> Result<(u16, String)>
where
    R: AsyncBufRead + Unpin + ?Sized,
{
    let mut reply = String::new();
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).await.map_err(io_error)?;
        if read == 0 {
            return Err(Error::internal(
                "the SMTP server closed the connection before replying",
            ));
        }
        let code = line
            .get(..3)
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| Error::internal(format!("malformed SMTP reply: {}", one_line(&line))))?;
        reply.push_str(&line);
        if line.as_bytes().get(3) != Some(&b'-') {
            return Ok((code, reply));
        }
    }
}

fn one_line(reply: &str) -> String {
    reply.trim().replace(['\r', '\n'], " ")
}

fn io_error(error: std::io::Error) -> Error {
    Error::internal(format!("SMTP connection failed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tls_server_name_comes_from_the_host() {
        assert_eq!(
            server_name("example.com:25").unwrap(),
            ServerName::try_from("example.com".to_string()).unwrap()
        );
        assert_eq!(
            server_name("127.0.0.1:25").unwrap(),
            ServerName::IpAddress("127.0.0.1".parse::<IpAddr>().unwrap().into())
        );
        assert_eq!(
            server_name("[::1]:25").unwrap(),
            ServerName::IpAddress("::1".parse::<IpAddr>().unwrap().into())
        );
    }

    #[test]
    fn a_tls_server_name_rejects_an_empty_host() {
        assert!(server_name(":25").is_err());
    }

    #[test]
    fn starttls_is_a_whole_capability_token() {
        assert!(advertises("250-fake\r\n250-STARTTLS\r\n", "STARTTLS"));
        assert!(!advertises("250-NOSTARTTLS\r\n", "STARTTLS"));
    }

    #[test]
    fn the_last_tls_choice_wins() {
        let transport = SmtpTransport::new("localhost:465").implicit_tls();
        assert_eq!(transport.tls, TlsMode::Implicit);

        // One mode is a value, not two flags: a transport cannot be both.
        let transport = transport.starttls();
        assert_eq!(transport.tls, TlsMode::StartTls);

        let transport = transport.implicit_tls();
        assert_eq!(transport.tls, TlsMode::Implicit);

        assert_eq!(SmtpTransport::new("localhost:25").tls, TlsMode::Plain);
    }
}
