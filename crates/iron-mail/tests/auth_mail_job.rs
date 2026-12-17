//! Queued auth mail: worker delivery, inline fallback and synchronous failure.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use iron::auth::{Email, Mailer};
use iron::{Error, Result};
use iron_jobs::{FileAdapter, InlineAdapter, Job, MemoryAdapter, Queue};
use iron_mail::{AuthMailJob, AuthMailer, QueuedAuthMailer, TestTransport, Transport};

fn sample_email() -> Email {
    Email {
        to: "ada@example.com".to_string(),
        subject: "Reset your password".to_string(),
        body: "Use this link: https://example.com/reset?token=abc".to_string(),
        html: Some(
            "<p>Use this link: <a href=\"https://example.com/reset?token=abc\">reset</a></p>"
                .to_string(),
        ),
        purpose: "reset_password".to_string(),
    }
}

#[derive(Clone)]
struct SharedTransport(Arc<TestTransport>);

impl SharedTransport {
    fn new() -> SharedTransport {
        SharedTransport(Arc::new(TestTransport::new()))
    }

    fn deliveries(&self) -> Vec<iron_mail::Mail> {
        self.0.deliveries()
    }
}

impl Transport for SharedTransport {
    async fn deliver(&self, mail: &iron_mail::Mail) -> Result<()> {
        self.0.deliver(mail).await
    }
}

#[tokio::test]
async fn queued_auth_mail_waits_for_the_mail_worker() {
    let transport = SharedTransport::new();
    let queue = Queue::new(MemoryAdapter::new());
    let mailer = QueuedAuthMailer::new(
        Arc::new(AuthMailer::new(
            transport.clone(),
            "Notes <notes@example.com>",
        )),
        queue.clone(),
    );
    let email = sample_email();

    mailer.deliver(email.clone()).await.unwrap();
    assert!(
        transport.deliveries().is_empty(),
        "delivery must wait for a worker"
    );
    assert_eq!(queue.len("mail"), 1);

    let outcome = queue
        .perform_one("mail")
        .await
        .expect("queued auth mail job");
    assert!(outcome.is_success(), "worker outcome: {outcome:?}");
    assert_eq!(queue.len("mail"), 0);

    let deliveries = transport.deliveries();
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].to(), &["ada@example.com".to_string()]);
    assert_eq!(deliveries[0].subject(), "Reset your password");
    assert!(deliveries[0].text().unwrap().contains("token=abc"));
    assert!(deliveries[0].html().unwrap().contains("<a href="));
}

#[test]
fn auth_mail_job_is_single_attempt_on_the_mail_queue() {
    let email = sample_email();
    let mailer = Arc::new(iron::auth::NoopMailer);
    let job = AuthMailJob::new(mailer, email.clone());
    assert_eq!(job.queue(), "mail");
    assert_eq!(job.max_attempts(), 1);
    assert_eq!(job.email(), &email);
    assert!(job.mailer().memory().is_none());
}

#[tokio::test]
async fn queued_auth_mailer_falls_back_inline_when_the_queue_refuses() {
    let path = std::env::temp_dir().join(format!(
        "iron-mail-auth-fallback-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let adapter = FileAdapter::open(&path).unwrap();
    let queue = Queue::new(adapter);
    let transport = SharedTransport::new();
    let mailer = QueuedAuthMailer::new(
        Arc::new(AuthMailer::new(
            transport.clone(),
            "Notes <notes@example.com>",
        )),
        queue.clone(),
    );

    mailer.deliver(sample_email()).await.unwrap();

    let deliveries = transport.deliveries();
    assert_eq!(deliveries.len(), 1);
    assert!(deliveries[0].text().unwrap().contains("token=abc"));
    assert!(deliveries[0].html().unwrap().contains("<a href="));
    assert_eq!(queue.len("mail"), 0);
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn inline_only_auth_mailer_delivers_immediately() {
    let transport = SharedTransport::new();
    let mailer = QueuedAuthMailer::inline(Arc::new(AuthMailer::new(
        transport.clone(),
        "Notes <notes@example.com>",
    )));

    mailer.deliver(sample_email()).await.unwrap();

    assert_eq!(transport.deliveries().len(), 1);
}

#[tokio::test]
async fn auth_mailer_queued_builder_uses_the_mail_queue() {
    let queue = Queue::new(MemoryAdapter::new());
    let mailer =
        AuthMailer::new(SharedTransport::new(), "Notes <notes@example.com>").queued(queue.clone());

    mailer.deliver(sample_email()).await.unwrap();

    assert_eq!(queue.len("mail"), 1);
}

struct FailingMailer {
    attempts: AtomicUsize,
}

#[async_trait]
impl Mailer for FailingMailer {
    async fn deliver(&self, _email: Email) -> Result<()> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        Err(Error::internal("smtp is down"))
    }
}

#[tokio::test]
async fn synchronous_queue_failure_is_not_retried_inline() {
    let failing = Arc::new(FailingMailer {
        attempts: AtomicUsize::new(0),
    });
    let queue = Queue::new(InlineAdapter::new());
    let mailer = QueuedAuthMailer::new(failing.clone(), queue.clone());

    let error = mailer.deliver(sample_email()).await.unwrap_err();
    assert!(error.message().contains("smtp is down"));
    assert_eq!(failing.attempts.load(Ordering::SeqCst), 1);
    assert_eq!(queue.len("mail"), 0);
}
