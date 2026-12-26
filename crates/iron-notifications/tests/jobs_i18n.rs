mod common;

use std::sync::Arc;

use common::{sample_notification, FailingSink, RecordingSink};
use iron_i18n::Translations;
use iron_jobs::{InlineAdapter, MemoryAdapter, Queue};
use iron_mail::MemoryTransport;
use iron_notifications::{
    Channel, MailChannel, MemoryStore, Notification, Notifier, Store, NOTIFICATIONS_QUEUE,
};

#[test]
fn catalogs_render_title_and_body_with_locale_and_default_locale_fallback() {
    let mut translations = Translations::new("en");
    translations
        .load_str(
            "en",
            r#"{"notifications":{"comment":{"title":"%{actor} replied","body":"%{count} new replies"}}}"#,
        )
        .unwrap();
    translations
        .load_str(
            "pl",
            r#"{"notifications":{"comment":{"title":"%{actor} odpowiedział","body":"Nowa odpowiedź"}}}"#,
        )
        .unwrap();

    let polish = Notification::new("user-42", "comment", "Fallback title", "Fallback body")
        .with_locale("pl")
        .with_title_key("notifications.comment.title")
        .with_body_key("notifications.comment.body")
        .with_variable("actor", "Ada")
        .with_count(2);
    let rendered = polish.render(Some(&translations)).unwrap();
    assert_eq!(rendered.title(), "Ada odpowiedział");
    assert_eq!(rendered.body(), "Nowa odpowiedź");

    let fallback_locale =
        Notification::new("user-42", "comment", "Fallback title", "Fallback body")
            .with_locale("de")
            .with_title_key("notifications.comment.title")
            .with_body_key("notifications.comment.body")
            .with_variable("actor", "Ada")
            .with_count(2);
    let rendered = fallback_locale.render(Some(&translations)).unwrap();
    assert_eq!(rendered.title(), "Ada replied");
    assert_eq!(rendered.body(), "2 new replies");
}

#[test]
fn missing_keys_use_literal_fallbacks_and_unkeyed_literals_stay_literal() {
    let mut translations = Translations::new("en");
    translations.insert("en", "alerts.known", "Known %{name}");

    let fallback = Notification::new("user-1", "alert", "Fallback for %{name}", "Body %{name}")
        .with_title_key("alerts.missing.title")
        .with_variable("name", "Ada");
    let rendered = fallback.render(Some(&translations)).unwrap();
    assert_eq!(
        rendered.title(),
        "Fallback for Ada",
        "literal key fallback is interpolated by translate_in"
    );
    assert_eq!(
        rendered.body(),
        "Body %{name}",
        "literal text without a key is returned unchanged"
    );

    let no_catalog = Notification::new("user-1", "alert", "Fallback %{name}", "Body")
        .with_title_key("alerts.missing.title")
        .with_variable("name", "Ada");
    let rendered = no_catalog.render(None).unwrap();
    assert_eq!(rendered.title(), "Fallback %{name}");

    let broken =
        Notification::new("user-1", "alert", "", "Body").with_title_key("alerts.missing.title");
    let error = broken.render(Some(&translations)).unwrap_err();
    assert!(error.message().contains("alerts.missing.title"));

    let empty_key = Notification::new("user-1", "alert", "Title", "Body").with_title_key("  ");
    let error = empty_key.render(Some(&translations)).unwrap_err();
    assert!(error.message().contains("empty title translation key"));

    let empty_body =
        Notification::new("user-1", "alert", "Title", "").with_body_key("alerts.missing");
    let error = empty_body.render(Some(&translations)).unwrap_err();
    assert!(error.message().contains("alerts.missing"));
}

#[tokio::test]
async fn localized_notifications_render_the_same_text_in_every_channel() {
    let mut translations = Translations::new("en");
    translations
        .load_str(
            "en",
            r#"{"notifications":{"comment":{"title":"%{actor} replied","body":"%{count} new replies"}}}"#,
        )
        .unwrap();
    translations
        .load_str(
            "pl",
            r#"{"notifications":{"comment":{"title":"%{actor} odpowiedział","body":"Nowa odpowiedź"}}}"#,
        )
        .unwrap();

    let store = MemoryStore::new();
    let transport = Arc::new(MemoryTransport::new());
    let sink = Arc::new(RecordingSink::new());
    let notifier = Notifier::new(store.clone())
        .with_translations(translations)
        .with_mail(MailChannel::new(transport.clone(), "hello@example.com"))
        .with_realtime(sink.clone());
    let notification = sample_notification()
        .with_id("evt-pl")
        .with_locale("pl")
        .with_title_key("notifications.comment.title")
        .with_body_key("notifications.comment.body")
        .with_variable("actor", "Ada")
        .with_count(2)
        .to_email("ada@example.com")
        .via_mail()
        .via_realtime();

    let report = notifier.notify(notification).await.unwrap();
    assert!(report.is_success());
    let stored = report.stored_notification().unwrap();
    assert_eq!(stored.title(), "Ada odpowiedział");
    assert_eq!(stored.body(), "Nowa odpowiedź");
    let mails = transport.deliveries();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].subject(), "Ada odpowiedział");
    assert_eq!(mails[0].text(), Some("Nowa odpowiedź"));
    let published = sink.published();
    assert_eq!(published.len(), 1);
    assert_eq!(published[0].1.title(), "Ada odpowiedział");
    assert_eq!(published[0].1.body(), "Nowa odpowiedź");
    assert_eq!(published[0].1.data()["post_id"], 42);
}

#[tokio::test]
async fn notify_later_delivers_on_the_notifications_queue() {
    let store = MemoryStore::new();
    let transport = Arc::new(MemoryTransport::new());
    let notifier = Notifier::new(store.clone())
        .with_mail(MailChannel::new(transport.clone(), "hello@example.com"));
    let queue = Queue::new(MemoryAdapter::new());
    let notification = sample_notification()
        .with_id("job-1")
        .to_email("ada@example.com")
        .via_mail();

    notifier.notify_later(&queue, notification).unwrap();
    assert_eq!(queue.len(NOTIFICATIONS_QUEUE), 1);
    assert_eq!(queue.len("default"), 0);
    assert!(store.is_empty());
    assert!(transport.deliveries().is_empty());

    let outcome = queue.perform_one(NOTIFICATIONS_QUEUE).await.unwrap();
    assert!(outcome.is_success());
    assert_eq!(outcome.queue(), NOTIFICATIONS_QUEUE);
    assert_eq!(store.unread_count("user-42").unwrap(), 1);
    assert_eq!(transport.deliveries().len(), 1);
    assert!(queue.is_empty(NOTIFICATIONS_QUEUE));
}

#[tokio::test]
async fn notify_later_jobs_can_be_drained_with_perform_all() {
    let store = MemoryStore::new();
    let notifier = Notifier::new(store.clone());
    let queue = Queue::new(MemoryAdapter::new());
    notifier
        .notify_later(&queue, sample_notification().with_id("job-2a"))
        .unwrap();
    notifier
        .notify_later(&queue, sample_notification().with_id("job-2b"))
        .unwrap();
    assert_eq!(queue.len(NOTIFICATIONS_QUEUE), 2);

    let outcomes = queue.perform_all(NOTIFICATIONS_QUEUE).await;
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes.iter().all(|outcome| outcome.is_success()));
    assert_eq!(store.unread_count("user-42").unwrap(), 2);
    let ids = store
        .list("user-42", iron_notifications::ListOptions::all())
        .unwrap()
        .into_iter()
        .map(|item| item.id().to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        vec!["job-2b", "job-2a"],
        "the store lists newest first"
    );
}

#[tokio::test]
async fn notify_later_works_with_the_inline_adapter() {
    let store = MemoryStore::new();
    let adapter = InlineAdapter::new();
    let queue = Queue::new(adapter.clone());
    let notifier = Notifier::new(store.clone());

    notifier
        .notify_later(&queue, sample_notification().with_id("inline-1"))
        .unwrap();
    assert_eq!(store.unread_count("user-42").unwrap(), 1);
    let outcomes = adapter.outcomes();
    assert_eq!(outcomes.len(), 1);
    assert!(outcomes[0].is_success());
    assert_eq!(outcomes[0].queue(), NOTIFICATIONS_QUEUE);
    assert!(queue.is_empty(NOTIFICATIONS_QUEUE));
}

#[tokio::test]
async fn notify_later_validates_before_enqueue_and_reports_channel_failures() {
    let store = MemoryStore::new();
    let adapter = InlineAdapter::new();
    let queue = Queue::new(adapter.clone());
    let notifier = Notifier::new(store.clone()).with_realtime(FailingSink);

    let error = notifier
        .notify_later(
            &queue,
            sample_notification()
                .with_id("bad-1")
                .with_channels(Vec::<Channel>::new()),
        )
        .unwrap_err();
    assert!(error.message().contains("channel"), "got: {error}");
    assert!(queue.is_empty(NOTIFICATIONS_QUEUE));
    assert!(adapter.outcomes().is_empty());

    let notification = sample_notification().with_id("fail-1").via_realtime();
    let error = notifier.notify_later(&queue, notification).unwrap_err();
    assert!(error.message().contains("realtime"), "got: {error}");
    assert!(error.message().contains("cable is offline"), "got: {error}");
    assert_eq!(
        store.unread_count("user-42").unwrap(),
        1,
        "in-app ran before realtime failed"
    );
    assert_eq!(adapter.outcomes().len(), 1);
    assert!(adapter.last().unwrap().is_failure());
}
