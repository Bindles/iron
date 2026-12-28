//! Mailer rendering and the captured test transport.
//!
//! Every test builds its own `views/` directory under the system temp
//! directory and removes it afterwards, so the tests can run in parallel.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use iron::prelude::json;
use iron::view::{Assigns, ViewEngine};
use iron_mail::{Mail, Mailer, MemoryTransport, TestTransport, Transport};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
    views: ViewEngine,
}

impl Fixture {
    fn new(files: &[(&str, &str)]) -> Fixture {
        let root = std::env::temp_dir().join(format!(
            "iron-mail-views-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        for (path, source) in files {
            let path = root.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, source).unwrap();
        }
        let views = ViewEngine::new(&root, true);
        Fixture { root, views }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Welcome {
    name: String,
}

impl Mailer for Welcome {
    fn action(&self) -> &'static str {
        "welcome"
    }

    fn from(&self) -> String {
        "hello@example.com".to_string()
    }

    fn to(&self) -> Vec<String> {
        vec!["bob@example.com".to_string()]
    }

    fn subject(&self) -> String {
        format!("Welcome, {}", self.name)
    }

    fn assigns(&self) -> Assigns {
        let mut assigns = Assigns::new();
        assigns.insert("name".to_string(), json!(self.name));
        assigns
    }
}

struct Notice {
    name: String,
}

impl Mailer for Notice {
    fn action(&self) -> &'static str {
        "notice"
    }

    fn from(&self) -> String {
        "hello@example.com".to_string()
    }

    fn to(&self) -> Vec<String> {
        vec!["bob@example.com".to_string()]
    }

    fn subject(&self) -> String {
        "Notice".to_string()
    }

    fn assigns(&self) -> Assigns {
        let mut assigns = Assigns::new();
        assigns.insert("name".to_string(), json!(self.name));
        assigns
    }
}

struct Digest {
    name: String,
}

impl Mailer for Digest {
    fn action(&self) -> &'static str {
        "digest"
    }

    fn from(&self) -> String {
        "hello@example.com".to_string()
    }

    fn to(&self) -> Vec<String> {
        vec!["bob@example.com".to_string()]
    }

    fn subject(&self) -> String {
        "Digest".to_string()
    }

    fn assigns(&self) -> Assigns {
        let mut assigns = Assigns::new();
        assigns.insert("name".to_string(), json!(self.name));
        assigns
    }
}

struct Broadcast;

impl Mailer for Broadcast {
    fn action(&self) -> &'static str {
        "broadcast"
    }

    fn from(&self) -> String {
        "Grace <hello@example.com>".to_string()
    }

    fn to(&self) -> Vec<String> {
        vec![
            "one@example.com".to_string(),
            "Two <two@example.com>".to_string(),
            "three@example.com".to_string(),
        ]
    }

    fn subject(&self) -> String {
        "Broadcast".to_string()
    }

    fn text_body(&self) -> Option<String> {
        Some("to everyone".to_string())
    }

    fn headers(&self) -> Vec<(String, String)> {
        vec![("Reply-To".to_string(), "replies@example.com".to_string())]
    }
}

struct Custom;

impl Mailer for Custom {
    fn action(&self) -> &'static str {
        "custom"
    }

    fn from(&self) -> String {
        "hello@example.com".to_string()
    }

    fn to(&self) -> Vec<String> {
        vec!["bob@example.com".to_string()]
    }

    fn subject(&self) -> String {
        "Custom".to_string()
    }

    fn text_body(&self) -> Option<String> {
        Some("plain body".to_string())
    }

    fn html_body(&self) -> Option<String> {
        Some("<p>html body</p>".to_string())
    }
}

struct Missing;

impl Mailer for Missing {
    fn action(&self) -> &'static str {
        "missing"
    }

    fn from(&self) -> String {
        "hello@example.com".to_string()
    }

    fn to(&self) -> Vec<String> {
        vec!["bob@example.com".to_string()]
    }

    fn subject(&self) -> String {
        "Missing".to_string()
    }
}

#[tokio::test]
async fn a_mailer_renders_its_text_template_and_envelope() {
    let fixture = Fixture::new(&[("welcome/welcome.text.erb", "Hi <%= @name %>")]);
    let transport = TestTransport::new();

    Welcome {
        name: "Ada".to_string(),
    }
    .deliver(&fixture.views, &transport)
    .await
    .unwrap();

    let delivered = transport.last().unwrap();
    assert_eq!(delivered.from(), "hello@example.com");
    assert_eq!(delivered.to(), ["bob@example.com"]);
    assert_eq!(delivered.subject(), "Welcome, Ada");
    assert_eq!(delivered.text(), Some("Hi Ada"));
    assert!(delivered.html().is_none());

    let message = delivered.to_message().unwrap();
    assert!(message.contains("From: hello@example.com\r\n"));
    assert!(message.contains("Subject: Welcome, Ada\r\n"));
    assert!(message.contains("Content-Type: text/plain"));
    assert!(message.contains("\r\n\r\nHi Ada"));
}

#[tokio::test]
async fn a_mailer_renders_its_html_template_without_a_text_body() {
    let fixture = Fixture::new(&[("notice/notice.html.erb", "<p>Hello <%= @name %></p>")]);
    let transport = TestTransport::new();

    Notice {
        name: "Ada".to_string(),
    }
    .deliver(&fixture.views, &transport)
    .await
    .unwrap();

    let delivered = transport.last().unwrap();
    assert_eq!(delivered.html(), Some("<p>Hello Ada</p>"));
    assert!(delivered.text().is_none());
    let message = delivered.to_message().unwrap();
    assert!(message.contains("Content-Type: text/html; charset=\"utf-8\""));
    assert!(message.contains("<p>Hello Ada</p>"));
}

#[tokio::test]
async fn both_templates_make_a_multipart_message() {
    let fixture = Fixture::new(&[
        ("digest/digest.text.erb", "plain <%= @name %>"),
        ("digest/digest.html.erb", "<p>rich <%= @name %></p>"),
    ]);
    let transport = TestTransport::new();

    Digest {
        name: "Ada".to_string(),
    }
    .deliver(&fixture.views, &transport)
    .await
    .unwrap();

    let delivered = transport.last().unwrap();
    assert_eq!(delivered.text(), Some("plain Ada"));
    assert_eq!(delivered.html(), Some("<p>rich Ada</p>"));
    let message = delivered.to_message().unwrap();
    assert!(message.contains("Content-Type: multipart/alternative; boundary=\"iron-mail-"));
    assert!(message.contains("plain Ada"));
    assert!(message.contains("<p>rich Ada</p>"));
}

#[tokio::test]
async fn a_mailer_can_supply_both_bodies_without_templates() {
    let fixture = Fixture::new(&[]);
    let transport = MemoryTransport::new();

    Custom.deliver(&fixture.views, &transport).await.unwrap();

    let delivered = transport.last().unwrap();
    assert_eq!(delivered.text(), Some("plain body"));
    assert_eq!(delivered.html(), Some("<p>html body</p>"));
    let message = delivered.to_message().unwrap();
    assert!(message.contains("plain body"));
    assert!(message.contains("<p>html body</p>"));
}

#[tokio::test]
async fn every_recipient_and_extra_header_reach_the_message() {
    let fixture = Fixture::new(&[]);
    let transport = TestTransport::new();

    Broadcast.deliver(&fixture.views, &transport).await.unwrap();

    let delivered = transport.last().unwrap();
    assert_eq!(
        delivered.to(),
        [
            "one@example.com",
            "Two <two@example.com>",
            "three@example.com"
        ]
    );
    let message = delivered.to_message().unwrap();
    assert!(message.contains("To: one@example.com, Two <two@example.com>, three@example.com"));
    assert!(message.contains("Reply-To: replies@example.com"));
}

#[tokio::test]
async fn a_missing_template_names_both_expected_paths() {
    let fixture = Fixture::new(&[]);
    let error = Missing.mail(&fixture.views).unwrap_err();
    let message = error.message();
    assert!(message.contains("missing/missing"));
    assert!(message.contains("missing/missing.text.erb"));
    assert!(message.contains("missing/missing.html.erb"));
}

#[tokio::test]
async fn the_test_transport_captures_clears_and_never_needs_a_socket() {
    let transport = TestTransport::new();
    let first = Mail::new("a@example.com", ["b@example.com"], "One").with_text("one");
    let second = Mail::new("a@example.com", ["b@example.com"], "Two").with_text("two");

    transport.deliver(&first).await.unwrap();
    transport.deliver(&second).await.unwrap();
    assert_eq!(transport.len(), 2);
    assert_eq!(transport.last().unwrap().subject(), "Two");
    assert_eq!(transport.deliveries()[0].subject(), "One");

    transport.clear();
    assert!(transport.is_empty());
    assert!(transport.last().is_none());
}

#[test]
fn a_reply_to_header_is_rendered_and_validated() {
    let mail = Mail::new("a@example.com", ["b@example.com"], "Hi")
        .with_text("Hello")
        .with_reply_to("support@example.com");
    let message = mail.to_message().unwrap();
    assert!(
        message.contains("Reply-To: support@example.com"),
        "{message}"
    );

    let bad = Mail::new("a@example.com", ["b@example.com"], "Hi")
        .with_text("Hello")
        .with_reply_to("");
    assert!(
        bad.to_message().is_err(),
        "an empty Reply-To must fail validation"
    );
}
