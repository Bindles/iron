//! The message a mailer builds and a transport sends.
//!
//! A [`Mail`] is the envelope (from, to, subject) plus one or both bodies.
//! [`Mail::to_message`] turns it into the RFC 5322 message a transport
//! writes, with a `Date`, a `Message-ID`, a `Content-Type` and CRLF line
//! endings. Validation happens there, not in the builder: a builder that
//! returned `Result` from every chained call would be an ergonomic tax on
//! the common case, and the transport would still have to validate before
//! it wrote the bytes.

use std::time::SystemTime;

use iron::time::{now_unix, unix_seconds, UtcTime};
use iron::{Error, Result};

/// One email message: Rails' `Mail::Message`.
///
/// ```
/// use iron_mail::Mail;
///
/// let mail = Mail::new("hello@example.com", ["you@example.com"], "Hi")
///     .with_text("Hello from iron")
///     .with_header("X-Application", "blog");
/// assert_eq!(mail.headers()[0].0, "X-Application");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    from: String,
    to: Vec<String>,
    reply_to: Option<String>,
    subject: String,
    text: Option<String>,
    html: Option<String>,
    headers: Vec<(String, String)>,
    attachments: Vec<Attachment>,
}

/// One attachment: Rails' `attachments["name"] = File.read(...)`.
///
/// The bytes are kept as they were handed in; base64 is written by
/// [`Mail::to_message`], not by the builder, for the same reason validation
/// happens there.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Attachment {
    filename: String,
    content_type: String,
    bytes: Vec<u8>,
}

impl Mail {
    /// Start a message with its envelope. `to` may be one address or many.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("hello@example.com", ["you@example.com"], "Hi");
    /// assert_eq!(mail.subject(), "Hi");
    /// ```
    pub fn new(
        from: impl Into<String>,
        to: impl IntoIterator<Item = impl Into<String>>,
        subject: impl Into<String>,
    ) -> Mail {
        Mail {
            from: from.into(),
            to: to.into_iter().map(Into::into).collect(),
            reply_to: None,
            subject: subject.into(),
            text: None,
            html: None,
            headers: Vec::new(),
            attachments: Vec::new(),
        }
    }

    /// Attach a file: Rails' `attachments["report.pdf"] = File.read(...)`.
    ///
    /// One attachment turns the message into `multipart/mixed`; the bodies
    /// stay the first part and each attachment is a base64 part with its
    /// content type and a `Content-Disposition: attachment` filename. A
    /// non-ASCII filename is written as an RFC 2231 `filename*=UTF-8''...`
    /// parameter rather than a raw UTF-8 header.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Files")
    ///     .with_text("See attached")
    ///     .attach("notes.txt", "text/plain", b"hello".to_vec());
    /// let message = mail.to_message().unwrap();
    /// assert!(message.contains("filename=\"notes.txt\""));
    /// ```
    pub fn attach(
        mut self,
        filename: impl Into<String>,
        content_type: impl Into<String>,
        bytes: impl Into<Vec<u8>>,
    ) -> Mail {
        self.attachments.push(Attachment {
            filename: filename.into(),
            content_type: content_type.into(),
            bytes: bytes.into(),
        });
        self
    }

    /// Set the `text/plain` body.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("Hello");
    /// assert_eq!(mail.text(), Some("Hello"));
    /// ```
    pub fn with_text(mut self, body: impl Into<String>) -> Mail {
        self.text = Some(body.into());
        self
    }

    /// Set the `text/html` body. Both bodies make a multipart message, as
    /// Rails' `mail` with both templates does.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi")
    ///     .with_html("<p>Hello</p>");
    /// assert_eq!(mail.html(), Some("<p>Hello</p>"));
    /// ```
    pub fn with_html(mut self, body: impl Into<String>) -> Mail {
        self.html = Some(body.into());
        self
    }

    /// Set the `Reply-To` header. A reply goes to this address rather than
    /// `From`, which is what a mailing list or support mailbox needs.
    ///
    /// ```rust
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi")
    ///     .with_reply_to("support@example.com");
    /// assert_eq!(mail.reply_to(), Some("support@example.com"));
    /// ```
    pub fn with_reply_to(mut self, address: impl Into<String>) -> Mail {
        self.reply_to = Some(address.into());
        self
    }

    /// The `Reply-To` address, if one was set.
    pub fn reply_to(&self) -> Option<&str> {
        self.reply_to.as_deref()
    }

    /// Add a header (`Reply-To`, `X-Application`, ...).
    ///
    /// The headers the envelope owns (`From`, `To`, `Cc`, `Bcc`, `Subject`,
    /// `Content-Type`, `MIME-Version`, `Date`, `Message-ID`) are reserved:
    /// adding one is an error at [`Mail::validate`] time rather than a
    /// duplicate header in a message that a receiving server may parse
    /// differently. `Cc` and `Bcc` are reserved on purpose: SMTP delivers to
    /// `RCPT TO`, so a `Cc` header without a matching recipient would look
    /// copied in the message and never arrive. Put every recipient in
    /// [`Mail::to`]; there is no hidden-recipient form here.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi")
    ///     .with_text("body")
    ///     .with_header("Reply-To", "support@example.com");
    /// assert_eq!(mail.headers()[0].0, "Reply-To");
    /// ```
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Mail {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// The envelope sender, exactly as the mailer set it.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("hello@example.com", ["you@example.com"], "Hi");
    /// assert_eq!(mail.from(), "hello@example.com");
    /// ```
    pub fn from(&self) -> &str {
        &self.from
    }

    /// Every recipient, in the order the mailer gave them.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("a@example.com", ["one@example.com", "two@example.com"], "Hi");
    /// assert_eq!(mail.to().len(), 2);
    /// assert_eq!(mail.to()[1], "two@example.com");
    /// ```
    pub fn to(&self) -> &[String] {
        &self.to
    }

    /// The subject line, before any encoded-word encoding.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Welcome");
    /// assert_eq!(mail.subject(), "Welcome");
    /// ```
    pub fn subject(&self) -> &str {
        &self.subject
    }

    /// The `text/plain` body, if the mailer set one.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi");
    /// assert_eq!(mail.text(), None);
    /// ```
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// The `text/html` body, if the mailer set one.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi")
    ///     .with_html("<p>Hello</p>");
    /// assert_eq!(mail.html(), Some("<p>Hello</p>"));
    /// ```
    pub fn html(&self) -> Option<&str> {
        self.html.as_deref()
    }

    /// The extra headers, in the order they were added.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi")
    ///     .with_header("X-Application", "blog");
    /// assert_eq!(mail.headers()[0].0, "X-Application");
    /// ```
    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    /// Check the envelope and the headers before anything is written.
    ///
    /// A carriage return or line feed in a header value would let a caller
    /// inject a header, so both are rejected rather than silently stripped.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("body");
    /// mail.validate().unwrap();
    ///
    /// let injected = Mail::new("a@example.com", ["b@example.com"], "Hi")
    ///     .with_text("body")
    ///     .with_header("X-Test", "one\r\nBcc: evil@example.com");
    /// assert!(injected.validate().is_err());
    /// ```
    pub fn validate(&self) -> Result<()> {
        validate_address("From", &self.from)?;
        if let Some(reply_to) = &self.reply_to {
            validate_address("Reply-To", reply_to)?;
        }
        if self.to.is_empty() {
            return Err(Error::internal("mail has no recipients"));
        }
        for address in &self.to {
            validate_address("To", address)?;
        }
        if self.subject.contains('\r') || self.subject.contains('\n') {
            return Err(Error::internal(
                "the subject cannot contain a carriage return or line feed",
            ));
        }
        for (name, value) in &self.headers {
            validate_header_name(name)?;
            if value.contains('\r') || value.contains('\n') {
                return Err(Error::internal(format!(
                    "header `{name}` cannot contain a carriage return or line feed"
                )));
            }
            if is_reserved_header(name) {
                return Err(Error::internal(format!(
                    "header `{name}` is reserved for the mail envelope"
                )));
            }
        }
        if self.text.is_none() && self.html.is_none() {
            return Err(Error::internal("mail has no body"));
        }
        for attachment in &self.attachments {
            validate_attachment(attachment)?;
        }
        // The envelope addresses are the only part SMTP can carry in MAIL
        // FROM and RCPT TO; a display name is stripped, as Rails' Mail gem
        // does when it writes the envelope by hand.
        envelope_address(&self.from)?;
        for address in &self.to {
            envelope_address(address)?;
        }
        Ok(())
    }

    /// Serialise to the message a transport writes inside SMTP's DATA.
    ///
    /// Line endings are CRLF, a `Date` and a `Message-ID` are added, and the
    /// bodies are chosen by what the mailer set: text, html or both.
    ///
    /// ```
    /// use iron_mail::Mail;
    ///
    /// let message = Mail::new("a@example.com", ["b@example.com"], "Hi")
    ///     .with_text("Hello")
    ///     .to_message()
    ///     .unwrap();
    /// assert!(message.contains("Content-Type: text/plain"));
    /// assert!(message.contains("\r\n\r\nHello"));
    /// ```
    pub fn to_message(&self) -> Result<String> {
        self.validate()?;

        let mut message = String::new();
        push_header(&mut message, "From", &format_address(&self.from));
        push_header(
            &mut message,
            "To",
            &self
                .to
                .iter()
                .map(|address| format_address(address))
                .collect::<Vec<_>>()
                .join(", "),
        );
        let has_reply_to_header = self
            .headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("reply-to"));
        if !has_reply_to_header {
            if let Some(reply_to) = &self.reply_to {
                push_header(&mut message, "Reply-To", &format_address(reply_to));
            }
        }
        push_header(&mut message, "Subject", &encode_header_value(&self.subject));
        push_header(&mut message, "MIME-Version", "1.0");
        push_header(&mut message, "Date", &rfc5322_date(SystemTime::now()));
        push_header(
            &mut message,
            "Message-ID",
            &format!(
                "<{:016x}.{:016x}@iron.local>",
                self.digest(),
                now_unix().max(0) as u64
            ),
        );

        if !self.attachments.is_empty() {
            return self.to_message_with_attachments(message);
        }

        match (&self.text, &self.html) {
            (Some(text), Some(html)) => {
                let boundary = self.boundary("iron-mail");
                push_header(
                    &mut message,
                    "Content-Type",
                    &format!("multipart/alternative; boundary=\"{boundary}\""),
                );
                for (name, value) in &self.headers {
                    push_header(&mut message, name, value);
                }
                message.push_str("\r\n");
                push_part(
                    &mut message,
                    &boundary,
                    "text/plain; charset=\"utf-8\"",
                    text,
                );
                push_part(
                    &mut message,
                    &boundary,
                    "text/html; charset=\"utf-8\"",
                    html,
                );
                message.push_str(&format!("--{boundary}--\r\n"));
            }
            (Some(text), None) => {
                push_header(
                    &mut message,
                    "Content-Type",
                    "text/plain; charset=\"utf-8\"",
                );
                push_header(&mut message, "Content-Transfer-Encoding", "8bit");
                for (name, value) in &self.headers {
                    push_header(&mut message, name, value);
                }
                message.push_str("\r\n");
                message.push_str(&crlf(text));
            }
            (None, Some(html)) => {
                push_header(&mut message, "Content-Type", "text/html; charset=\"utf-8\"");
                push_header(&mut message, "Content-Transfer-Encoding", "8bit");
                for (name, value) in &self.headers {
                    push_header(&mut message, name, value);
                }
                message.push_str("\r\n");
                message.push_str(&crlf(html));
            }
            (None, None) => {
                // `validate` already rejected this; keeping the match total
                // makes the impossibility explicit rather than unreachable.
                return Err(Error::internal("mail has no body"));
            }
        }

        Ok(message)
    }

    /// The `multipart/mixed` message: the bodies as the first part, then one
    /// base64 part per attachment.
    fn to_message_with_attachments(&self, mut message: String) -> Result<String> {
        let mixed = self.boundary("iron-mail-mixed");
        push_header(
            &mut message,
            "Content-Type",
            &format!("multipart/mixed; boundary=\"{mixed}\""),
        );
        for (name, value) in &self.headers {
            push_header(&mut message, name, value);
        }
        message.push_str("\r\n");

        match (&self.text, &self.html) {
            (Some(text), Some(html)) => {
                let alternative = self.boundary("iron-mail-alternative");
                message.push_str(&format!("--{mixed}\r\n"));
                message.push_str(&format!(
                    "Content-Type: multipart/alternative; boundary=\"{alternative}\"\r\n\r\n"
                ));
                push_part(
                    &mut message,
                    &alternative,
                    "text/plain; charset=\"utf-8\"",
                    text,
                );
                push_part(
                    &mut message,
                    &alternative,
                    "text/html; charset=\"utf-8\"",
                    html,
                );
                message.push_str(&format!("--{alternative}--\r\n"));
            }
            (Some(text), None) => {
                push_part(&mut message, &mixed, "text/plain; charset=\"utf-8\"", text)
            }
            (None, Some(html)) => {
                push_part(&mut message, &mixed, "text/html; charset=\"utf-8\"", html)
            }
            (None, None) => return Err(Error::internal("mail has no body")),
        }

        for attachment in &self.attachments {
            message.push_str(&format!("--{mixed}\r\n"));
            message.push_str(&format!("Content-Type: {}\r\n", attachment.content_type));
            message.push_str("Content-Transfer-Encoding: base64\r\n");
            message.push_str(&format!(
                "Content-Disposition: attachment; {}\r\n\r\n",
                filename_parameter(&attachment.filename)
            ));
            message.push_str(&base64_body(&attachment.bytes));
        }
        message.push_str(&format!("--{mixed}--\r\n"));

        Ok(message)
    }

    /// A stable digest of the message, used for the MIME boundary and the
    /// Message-ID. FNV-1a is fixed by its specification, so a boundary does
    /// not drift between compiler versions.
    fn digest(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |bytes: &[u8]| {
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        feed(self.from.as_bytes());
        feed(b"\0");
        for address in &self.to {
            feed(address.as_bytes());
            feed(b"\0");
        }
        feed(self.subject.as_bytes());
        feed(b"\0");
        if let Some(text) = &self.text {
            feed(text.as_bytes());
        }
        feed(b"\0");
        if let Some(html) = &self.html {
            feed(html.as_bytes());
        }
        feed(b"\0");
        for (name, value) in &self.headers {
            feed(name.to_lowercase().as_bytes());
            feed(b"\0");
            feed(value.as_bytes());
        }
        feed(b"\0");
        for attachment in &self.attachments {
            feed(attachment.filename.as_bytes());
            feed(b"\0");
            feed(attachment.content_type.as_bytes());
            feed(b"\0");
            feed(&attachment.bytes);
            feed(b"\0");
        }
        hash
    }
}

fn validate_attachment(attachment: &Attachment) -> Result<()> {
    if attachment.filename.trim().is_empty() {
        return Err(Error::internal("attachment filename is empty"));
    }
    if attachment.filename.contains(['\r', '\n']) {
        return Err(Error::internal(
            "an attachment filename cannot contain a carriage return or line feed",
        ));
    }
    if attachment.content_type.trim().is_empty() || !attachment.content_type.contains('/') {
        return Err(Error::internal(format!(
            "attachment `{}` has no valid content type",
            attachment.filename
        )));
    }
    if attachment.content_type.contains(['\r', '\n']) {
        return Err(Error::internal(
            "an attachment content type cannot contain a carriage return or line feed",
        ));
    }
    Ok(())
}

/// RFC 2047 encoded words for a header value that is not ASCII.
///
/// The value is split on character boundaries into chunks whose UTF-8 bytes
/// fit one encoded word (45 bytes becomes 60 base64 characters, under the
/// 75-character limit), and the words are folded with CRLF and a space.
/// Adjacent encoded words are concatenated by a reader, so a folded subject
/// still decodes to the original text. ASCII values are returned unchanged.
pub(crate) fn encode_header_value(value: &str) -> String {
    if value.is_ascii() {
        return fold_ascii(value);
    }
    encoded_words(value)
}

/// Split `value` into adjacent RFC 2047 words. A reader concatenates them, so
/// this can split anywhere, including inside a word.
fn encoded_words(value: &str) -> String {
    let mut words = Vec::new();
    let mut chunk = String::new();
    for character in value.chars() {
        if !chunk.is_empty() && chunk.len() + character.len_utf8() > 45 {
            words.push(encode_word(&chunk));
            chunk.clear();
        }
        chunk.push(character);
    }
    if !chunk.is_empty() {
        words.push(encode_word(&chunk));
    }
    words.join("\r\n ")
}

fn encode_word(chunk: &str) -> String {
    format!("=?UTF-8?B?{}?=", base64_encode(chunk.as_bytes()))
}

/// Fold an ASCII header value at whitespace so no line exceeds RFC 5322's
/// comfort limit. A reader unfolds the `\r\n ` back to a space. A token longer
/// than the limit is split as adjacent encoded words, so an unbroken subject
/// still cannot produce an over-long line; the words decode to the token with
/// no whitespace inserted.
fn fold_ascii(value: &str) -> String {
    const LIMIT: usize = 78;
    if value.len() <= LIMIT {
        return value.to_string();
    }
    let mut folded = String::with_capacity(value.len() + value.len() / LIMIT * 3);
    let mut column = 0;
    for (index, word) in value.split_ascii_whitespace().enumerate() {
        if word.len() > LIMIT {
            if index > 0 {
                // Start the encoded block on a folded line even when the
                // current column is short: the first encoded word would
                // otherwise push that line past the limit.
                folded.push_str("\r\n ");
            }
            let encoded = encoded_words(word);
            column = encoded
                .rsplit("\r\n ")
                .next()
                .map(str::len)
                .unwrap_or(encoded.len());
            folded.push_str(&encoded);
            continue;
        }
        if index > 0 {
            if column + 1 + word.len() > LIMIT {
                folded.push_str("\r\n ");
                column = 1;
            } else {
                folded.push(' ');
                column += 1;
            }
        }
        folded.push_str(word);
        column += word.len();
    }
    folded
}

impl Mail {
    /// A MIME boundary for `prefix` that does not occur in any body or
    /// attachment, so a body cannot terminate its own part.
    fn boundary(&self, prefix: &str) -> String {
        let mut bodies: Vec<&[u8]> = Vec::new();
        if let Some(text) = &self.text {
            bodies.push(text.as_bytes());
        }
        if let Some(html) = &self.html {
            bodies.push(html.as_bytes());
        }
        for attachment in &self.attachments {
            bodies.push(&attachment.bytes);
        }
        choose_boundary(prefix, self.digest(), &bodies)
    }
}

/// Pick a boundary for `prefix` that is absent from every body, salting it
/// until it is. Split out of [`Mail`] so the collision path can be tested with
/// a chosen digest.
fn choose_boundary(prefix: &str, digest: u64, bodies: &[&[u8]]) -> String {
    let mut salt = 0u32;
    loop {
        let boundary = if salt == 0 {
            format!("{prefix}-{digest:016x}")
        } else {
            format!("{prefix}-{digest:016x}-{salt}")
        };
        let delimiter = format!("--{boundary}");
        let collides = bodies.iter().any(|body| {
            body.windows(delimiter.len())
                .any(|window| window == delimiter.as_bytes())
        });
        if !collides {
            return boundary;
        }
        salt += 1;
    }
}

/// Encode a display name in an address, leaving the address itself alone.
///
/// `Zoë <zoe@example.com>` becomes `=?UTF-8?B?...?= <zoe@example.com>`;
/// an ASCII display name and a bare address are unchanged, because changing
/// either would alter a message that already parses.
fn format_address(address: &str) -> String {
    let trimmed = address.trim();
    let Some(open) = trimmed.rfind('<') else {
        return address.to_string();
    };
    if !trimmed.ends_with('>') {
        return address.to_string();
    }
    let display = trimmed[..open].trim().trim_matches('"');
    if display.is_empty() || display.is_ascii() {
        return address.to_string();
    }
    let inner = &trimmed[open + 1..trimmed.len() - 1];
    format!("{} <{}>", encode_header_value(display), inner)
}

/// The `filename` or `filename*` parameter of `Content-Disposition`.
///
/// A plain ASCII filename is quoted; anything with a quote, a backslash or a
/// non-ASCII byte uses RFC 2231's `filename*=UTF-8''` form, which a reader
/// decodes without guessing the header's encoding.
fn filename_parameter(filename: &str) -> String {
    let plain = filename.is_ascii() && !filename.contains(['"', '\\']);
    if plain {
        format!("filename=\"{filename}\"")
    } else {
        format!("filename*=UTF-8''{}", percent_encode(filename))
    }
}

fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let allowed = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            );
        if allowed {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Base64 with RFC 2045's 76-character lines and CRLF endings.
fn base64_body(bytes: &[u8]) -> String {
    let encoded = base64_encode(bytes);
    let mut out = String::with_capacity(encoded.len() + encoded.len() / 76 * 2 + 2);
    for (index, character) in encoded.chars().enumerate() {
        if index > 0 && index % 76 == 0 {
            out.push_str("\r\n");
        }
        out.push(character);
    }
    out.push_str("\r\n");
    out
}

/// The standard base64 alphabet, padded with `=`; used by MIME bodies and
/// SMTP's `AUTH PLAIN` initial response.
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = u32::from(chunk[0]);
        let second = u32::from(*chunk.get(1).unwrap_or(&0));
        let third = u32::from(*chunk.get(2).unwrap_or(&0));
        let bits = (first << 16) | (second << 8) | third;
        out.push(char::from(TABLE[(bits >> 18) as usize & 63]));
        out.push(char::from(TABLE[(bits >> 12) as usize & 63]));
        out.push(if chunk.len() > 1 {
            char::from(TABLE[(bits >> 6) as usize & 63])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(TABLE[bits as usize & 63])
        } else {
            '='
        });
    }
    out
}

/// The address SMTP writes after `MAIL FROM:` and `RCPT TO:`.
///
/// A display name (`Grace <grace@example.com>`) is stripped to the angle
/// brackets' contents, as the Mail gem does for the envelope. A bare
/// address is returned unchanged.
pub(crate) fn envelope_address(address: &str) -> Result<&str> {
    let address = address.trim();
    if address.is_empty() {
        return Err(Error::internal("mail address is empty"));
    }
    if address.contains('\r') || address.contains('\n') {
        return Err(Error::internal(
            "a mail address cannot contain a carriage return or line feed",
        ));
    }
    if let Some(open) = address.rfind('<') {
        if let Some(inner) = address.get(open + 1..address.len().saturating_sub(1)) {
            if address.ends_with('>') {
                let inner = inner.trim();
                if inner.is_empty() {
                    return Err(Error::internal("mail address is empty"));
                }
                if inner.contains(' ') {
                    return Err(Error::internal(format!(
                        "mail address `{address}` has whitespace inside the angle brackets"
                    )));
                }
                return Ok(inner);
            }
        }
    }
    if address.split_whitespace().count() != 1 {
        return Err(Error::internal(format!(
            "mail address `{address}` has a display name without angle brackets"
        )));
    }
    Ok(address)
}

fn validate_address(field: &str, address: &str) -> Result<()> {
    if address.trim().is_empty() {
        return Err(Error::internal(format!("{field} address is empty")));
    }
    if address.contains('\r') || address.contains('\n') {
        return Err(Error::internal(format!(
            "{field} address cannot contain a carriage return or line feed"
        )));
    }
    Ok(())
}

fn validate_header_name(name: &str) -> Result<()> {
    if name.trim().is_empty() {
        return Err(Error::internal("header name is empty"));
    }
    if name.contains(':') || name.contains('\r') || name.contains('\n') {
        return Err(Error::internal(format!("invalid header name `{name}`")));
    }
    Ok(())
}

fn is_reserved_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "from"
            | "to"
            | "cc"
            | "bcc"
            | "subject"
            | "content-type"
            | "mime-version"
            | "date"
            | "message-id"
    )
}

fn push_header(message: &mut String, name: &str, value: &str) {
    message.push_str(name);
    message.push_str(": ");
    // Header values were validated without CR or LF, so normalising the
    // line ending here cannot create a second header.
    message.push_str(&crlf(value));
    message.push_str("\r\n");
}

fn push_part(message: &mut String, boundary: &str, content_type: &str, body: &str) {
    message.push_str(&format!("--{boundary}\r\n"));
    message.push_str(&format!("Content-Type: {content_type}\r\n"));
    message.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
    message.push_str(&crlf(body));
    if !message.ends_with("\r\n") {
        message.push_str("\r\n");
    }
}

/// Convert every line ending to CRLF, without doubling existing ones.
pub(crate) fn crlf(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            _ => out.push(character),
        }
    }
    out
}

/// Apply SMTP's transparency rule: a line beginning with `.` gets another.
pub(crate) fn dot_stuffed(message: &str) -> String {
    let mut out = String::with_capacity(message.len() + 8);
    let mut at_line_start = true;
    for character in message.chars() {
        if at_line_start && character == '.' {
            out.push('.');
        }
        out.push(character);
        at_line_start = character == '\n';
    }
    out
}

/// A `Date` header in RFC 5322 form, `Thu, 03 Dec 2026 23:00:00 +0000`.
///
/// The framework is UTC-only here: a message date carries `+0000`, as a
/// server's clock does when it is not configured otherwise.
fn rfc5322_date(time: SystemTime) -> String {
    let time = UtcTime::from_unix(unix_seconds(time).unwrap_or(0));
    format!(
        "{}, {:02} {} {} {:02}:{:02}:{:02} +0000",
        time.weekday_abbrev(),
        time.day,
        time.month_abbrev(),
        time.year,
        time.hour,
        time.minute,
        time.second
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[test]
    fn the_date_header_is_rfc5322() {
        let epoch = UNIX_EPOCH + std::time::Duration::from_secs(784_111_777);
        assert_eq!(rfc5322_date(epoch), "Sun, 06 Nov 1994 08:49:37 +0000");
    }

    #[test]
    fn a_text_message_is_plain_and_crlf() {
        let mail = Mail::new("a@example.com", ["b@example.com"], "Hi").with_text("one\ntwo");
        let message = mail.to_message().unwrap();
        assert!(message.contains("Content-Type: text/plain; charset=\"utf-8\""));
        assert!(message.contains("\r\n\r\none\r\ntwo"));
        assert!(!message.contains("\n\none"));
        assert!(message.contains("Date: "));
        assert!(message.contains("Message-ID: <"));
    }

    #[test]
    fn both_bodies_make_a_multipart_message() {
        let mail = Mail::new("a@example.com", ["b@example.com"], "Hi")
            .with_text("plain")
            .with_html("<p>html</p>");
        let message = mail.to_message().unwrap();
        assert!(message.contains("Content-Type: multipart/alternative; boundary=\"iron-mail-"));
        assert!(message.contains("Content-Type: text/plain; charset=\"utf-8\""));
        assert!(message.contains("Content-Type: text/html; charset=\"utf-8\""));
        assert!(message.contains("\r\nplain\r\n"));
        assert!(message.contains("<p>html</p>"));
        let boundary = message
            .lines()
            .find_map(|line| line.strip_prefix("Content-Type: multipart/alternative; boundary=\""))
            .and_then(|rest| rest.strip_suffix('"'))
            .unwrap();
        assert!(message.ends_with(&format!("--{boundary}--\r\n")));
    }

    #[test]
    fn header_injection_and_reserved_headers_are_refused() {
        let injected = Mail::new("a@example.com", ["b@example.com"], "Hi")
            .with_text("body")
            .with_header("X-Test", "one\r\nBcc: evil@example.com");
        assert!(injected.to_message().is_err());

        let reserved = Mail::new("a@example.com", ["b@example.com"], "Hi")
            .with_text("body")
            .with_header("Reply-To", "other@example.com");
        assert!(reserved.to_message().is_ok());

        let duplicate = Mail::new("a@example.com", ["b@example.com"], "Hi")
            .with_text("body")
            .with_header("Subject", "and again");
        assert!(duplicate.to_message().is_err());

        let subject = Mail::new("a@example.com", ["b@example.com"], "Hi\r\nBcc: evil");
        assert!(subject.with_text("body").to_message().is_err());

        let cc = Mail::new("a@example.com", ["b@example.com"], "Hi")
            .with_text("body")
            .with_header("Cc", "other@example.com");
        assert!(cc.to_message().is_err());
    }

    #[test]
    fn a_display_name_is_stripped_for_the_envelope() {
        assert_eq!(
            envelope_address("Grace <grace@example.com>").unwrap(),
            "grace@example.com"
        );
        assert_eq!(
            envelope_address("grace@example.com").unwrap(),
            "grace@example.com"
        );
        assert!(envelope_address("Grace grace@example.com").is_err());
    }

    #[test]
    fn dot_stuffing_adds_one_dot_per_line() {
        assert_eq!(dot_stuffed("one\r\n.two\r\n"), "one\r\n..two\r\n");
        assert_eq!(dot_stuffed("one"), "one");
    }

    /// Decode standard base64, stopping at padding, for the MIME assertions.
    fn decode_base64(encoded: &str) -> Vec<u8> {
        let mut buffer = 0u32;
        let mut bits = 0u32;
        let mut out = Vec::new();
        for byte in encoded.bytes() {
            if byte == b'=' {
                break;
            }
            if byte == b'\r' || byte == b'\n' {
                continue;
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

    /// The body of the first attachment part, after its header block.
    fn attachment_body<'a>(message: &'a str, filename: &str) -> &'a str {
        let start = message.find(&format!("filename=\"{filename}\"")).unwrap();
        let body = &message[start..];
        let body = body.split("\r\n\r\n").nth(1).unwrap();
        body.split("\r\n--").next().unwrap()
    }

    #[test]
    fn attachments_make_a_multipart_mixed_message_with_base64_parts() {
        let mail = Mail::new("a@example.com", ["b@example.com"], "Files")
            .with_text("plain")
            .with_html("<p>rich</p>")
            .attach("notes.txt", "text/plain", b"hello attachment".to_vec())
            .attach(
                "report.bin",
                "application/octet-stream",
                vec![0, 159, 146, 150],
            );

        let message = mail.to_message().unwrap();
        assert!(
            message.contains("Content-Type: multipart/mixed; boundary=\"iron-mail-mixed-"),
            "{message}"
        );
        assert!(message.contains("Content-Type: multipart/alternative; boundary=\"iron-mail-"));
        assert!(message.contains("Content-Disposition: attachment; filename=\"notes.txt\""));
        assert!(message.contains("Content-Disposition: attachment; filename=\"report.bin\""));
        assert!(message.contains("Content-Transfer-Encoding: base64"));
        assert!(message.contains("Content-Type: application/octet-stream"));
        assert!(
            message.trim_end().ends_with("--"),
            "the mixed boundary is closed"
        );

        assert_eq!(
            decode_base64(attachment_body(&message, "notes.txt")),
            b"hello attachment"
        );
        assert_eq!(
            decode_base64(attachment_body(&message, "report.bin")),
            vec![0, 159, 146, 150]
        );
    }

    #[test]
    fn base64_attachment_lines_are_at_most_76_characters() {
        let mail = Mail::new("a@example.com", ["b@example.com"], "Long")
            .with_text("body")
            .attach("long.bin", "application/octet-stream", vec![b'x'; 200]);
        let message = mail.to_message().unwrap();
        let body = attachment_body(&message, "long.bin");
        for line in body.lines() {
            assert!(line.len() <= 76, "line of {}: {line}", line.len());
        }
        assert_eq!(decode_base64(body), vec![b'x'; 200]);
    }

    #[test]
    fn a_non_ascii_subject_is_encoded_as_rfc2047_words() {
        let subject = "Héllo ☃ — a subject long enough that one encoded word would not fit in \
                       the seventy-five character limit of RFC 2047";
        let mail = Mail::new("a@example.com", ["b@example.com"], subject).with_text("body");
        let message = mail.to_message().unwrap();

        let start = message.find("Subject: ").unwrap() + "Subject: ".len();
        let end = message.find("\r\nMIME-Version:").unwrap();
        let value = &message[start..end];
        assert!(value.contains("=?UTF-8?B?"), "{value}");
        assert!(
            value.matches("=?UTF-8?B?").count() > 1,
            "the long subject is split: {value}"
        );

        let mut decoded = Vec::new();
        for part in value.split("=?UTF-8?B?").skip(1) {
            let word = part.split("?=").next().unwrap();
            assert!(word.len() <= 60, "a base64 word is too long: {word}");
            decoded.extend(decode_base64(word));
        }
        assert_eq!(String::from_utf8(decoded).unwrap(), subject);
    }

    #[test]
    fn an_ascii_subject_stays_unchanged() {
        let mail = Mail::new("a@example.com", ["b@example.com"], "Plain subject").with_text("body");
        let message = mail.to_message().unwrap();
        assert!(message.contains("Subject: Plain subject\r\n"));
        assert!(!message.contains("=?UTF-8?B?"));
    }

    #[test]
    fn a_long_ascii_subject_is_folded_without_changing_it() {
        let subject = "A rather long ASCII subject that keeps going past the seventy-eight \
                       character comfort limit of RFC 5322";
        let mail = Mail::new("a@example.com", ["b@example.com"], subject).with_text("body");
        let message = mail.to_message().unwrap();

        let start = message.find("Subject: ").unwrap() + "Subject: ".len();
        let end = message.find("\r\nMIME-Version:").unwrap();
        let value = &message[start..end];
        assert!(value.contains("\r\n "), "the subject is folded: {value}");
        assert_eq!(value.replace("\r\n ", " "), subject);
        for line in value.lines() {
            assert!(line.len() <= 78, "line of {}: {line}", line.len());
        }
    }

    #[test]
    fn a_single_long_ascii_token_is_split_as_encoded_words() {
        let token = "a".repeat(300);
        let subject = format!("short {token}");
        let mail = Mail::new("a@example.com", ["b@example.com"], subject).with_text("body");
        let message = mail.to_message().unwrap();

        let start = message.find("Subject: ").unwrap() + "Subject: ".len();
        let end = message.find("\r\nMIME-Version:").unwrap();
        let value = &message[start..end];
        assert!(value.contains("=?UTF-8?B?"), "{value}");
        let mut decoded = Vec::new();
        for part in value.split("=?UTF-8?B?").skip(1) {
            let word = part.split("?=").next().unwrap();
            decoded.extend(decode_base64(word));
        }
        assert_eq!(String::from_utf8(decoded).unwrap(), token);
        for line in value.lines() {
            assert!(line.len() <= 78, "line of {}: {line}", line.len());
        }
    }

    #[test]
    fn a_boundary_is_salted_until_no_body_contains_it() {
        let bodies: [&[u8]; 2] = [
            b"--iron-mail-0000000000000002",
            b"and --iron-mail-0000000000000002-1",
        ];
        let boundary = choose_boundary("iron-mail", 2, &bodies);

        assert_eq!(boundary, "iron-mail-0000000000000002-2");
        assert!(!bodies.iter().any(|body| body
            .windows(boundary.len() + 2)
            .any(|window| window == format!("--{boundary}").as_bytes())));
    }

    #[test]
    fn the_alternative_boundary_is_absent_from_both_bodies() {
        let text = "--iron-mail-0000000000000000";
        let html = "<p>--iron-mail-0000000000000000</p>";
        let mail = Mail::new("a@example.com", ["b@example.com"], "Hi")
            .with_text(text)
            .with_html(html);
        let message = mail.to_message().unwrap();
        let boundary = message
            .lines()
            .find_map(|line| line.strip_prefix("Content-Type: multipart/alternative; boundary=\""))
            .and_then(|rest| rest.strip_suffix('"'))
            .unwrap();
        assert!(!text.contains(&format!("--{boundary}")));
        assert!(!html.contains(&format!("--{boundary}")));
    }

    #[test]
    fn a_non_ascii_display_name_is_encoded_without_breaking_the_address() {
        let mail =
            Mail::new("Zoë <zoe@example.com>", ["李 <li@example.com>"], "Hi").with_text("body");
        let message = mail.to_message().unwrap();
        assert!(message.contains("<zoe@example.com>"));
        assert!(message.contains("<li@example.com>"));
        let from = message
            .lines()
            .find(|line| line.starts_with("From: "))
            .unwrap();
        assert!(from.contains("=?UTF-8?B?"), "{from}");
        let to = message
            .lines()
            .find(|line| line.starts_with("To: "))
            .unwrap();
        assert!(to.contains("=?UTF-8?B?"), "{to}");
        // The encoded words still decode to the display names.
        let from_name = from
            .split("=?UTF-8?B?")
            .nth(1)
            .unwrap()
            .split("?=")
            .next()
            .unwrap();
        assert_eq!(decode_base64(from_name), "Zoë".as_bytes());
    }

    #[test]
    fn attachment_headers_cannot_be_injected() {
        let bad_name = Mail::new("a@example.com", ["b@example.com"], "Hi")
            .with_text("body")
            .attach("evil\r\nBcc: x@example.com", "text/plain", b"x".to_vec());
        assert!(bad_name.to_message().is_err());

        let bad_type = Mail::new("a@example.com", ["b@example.com"], "Hi")
            .with_text("body")
            .attach("x.txt", "text/plain\r\nX-Injected: yes", b"x".to_vec());
        assert!(bad_type.to_message().is_err());
    }

    #[test]
    fn a_non_ascii_filename_uses_rfc2231() {
        let mail = Mail::new("a@example.com", ["b@example.com"], "Hi")
            .with_text("body")
            .attach("résumé.pdf", "application/pdf", b"pdf".to_vec());
        let message = mail.to_message().unwrap();
        assert!(
            message.contains("filename*=UTF-8''r%C3%A9sum%C3%A9.pdf"),
            "{message}"
        );
    }
}
