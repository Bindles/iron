mod common;

use std::sync::Arc;

use common::{sample_notification, FailingSink, FailingTransport, RecordingSink};
use iron_i18n::Translations;
use iron_mail::{MemoryTransport, TestTransport};
use iron_notifications::{
    Channel, ChannelOutcome, DeliveryReport, ListOptions, MailChannel, MemoryStore, Notification,
    Notifier, Store,
};

#[tokio::test]
async fn notifier_fans_out_to_in_app_mail_and_realtime() {
    let store = MemoryStore::new();
    let transport = Arc::new(MemoryTransport::new());
    let sink = Arc::new(RecordingSink::new());
    let notifier = Notifier::new(store.clone())
        .with_mail(MailChannel::new(transport.clone(), "hello@example.com"))
        .with_realtime(sink.clone());
    let notification = sample_notification()
        .with_id("evt-1")
        .to_email("ada@example.com")
        .via_mail()
        .via_realtime();

    let report = notifier.notify(notification).await.unwrap();
    assert!(report.is_success());
    assert_eq!(report.notification_id(), "evt-1");
    assert_eq!(
        report
            .deliveries()
            .iter()
            .map(|delivery| delivery.channel())
            .collect::<Vec<_>>(),
        vec![Channel::InApp, Channel::Mail, Channel::Realtime]
    );
    assert!(report.failures().next().is_none());

    let stored = report.stored_notification().unwrap();
    assert_eq!(stored.id(), "evt-1");
    assert_eq!(stored.sequence(), 1);
    assert_eq!(stored.recipient(), "user-42");
    assert_eq!(stored.kind(), "comment");
    assert_eq!(stored.title(), "New comment");
    assert_eq!(stored.body(), "Ada replied");
    assert_eq!(stored.data()["post_id"], 42);
    assert_eq!(stored.created_at(), 1_700_000_000);
    assert!(!stored.is_read());
    match report.outcome(Channel::InApp) {
        Some(ChannelOutcome::Delivered {
            notification: Some(in_app),
        }) => assert_eq!(in_app, stored),
        other => panic!("unexpected in-app outcome: {other:?}"),
    }
    match report.outcome(Channel::Mail) {
        Some(ChannelOutcome::Delivered { notification }) => assert!(notification.is_none()),
        other => panic!("unexpected mail outcome: {other:?}"),
    }
    match report.outcome(Channel::Realtime) {
        Some(ChannelOutcome::Delivered { notification }) => assert!(notification.is_none()),
        other => panic!("unexpected realtime outcome: {other:?}"),
    }

    let inbox = store.list("user-42", ListOptions::all()).unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0], *stored);
    assert_eq!(store.unread_count("user-42").unwrap(), 1);

    let mails = transport.deliveries();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].from(), "hello@example.com");
    assert_eq!(mails[0].to(), &["ada@example.com"]);
    assert_eq!(mails[0].subject(), "New comment");
    assert_eq!(mails[0].text(), Some("Ada replied"));
    assert!(mails[0].html().is_none());

    let published = sink.published();
    assert_eq!(published.len(), 1);
    assert_eq!(published[0].0, "user-42");
    let payload = &published[0].1;
    assert_eq!(payload.id(), "evt-1");
    assert_eq!(payload.recipient(), "user-42");
    assert_eq!(payload.kind(), "comment");
    assert_eq!(payload.title(), "New comment");
    assert_eq!(payload.body(), "Ada replied");
    assert_eq!(payload.data()["post_id"], 42);
    assert_eq!(payload.created_at(), 1_700_000_000);
    let json = serde_json::to_value(payload).unwrap();
    assert_eq!(json["recipient"], "user-42");
    assert!(json.get("recipient_email").is_none());
    assert!(json.get("variables").is_none());
    assert!(json.get("title_key").is_none());
}

#[tokio::test]
async fn a_failing_mail_channel_does_not_stop_in_app_or_realtime() {
    let store = MemoryStore::new();
    let sink = Arc::new(RecordingSink::new());
    let notifier = Notifier::new(store.clone())
        .with_mail(MailChannel::new(
            Arc::new(FailingTransport),
            "hello@example.com",
        ))
        .with_realtime(sink.clone());
    let notification = sample_notification()
        .with_id("evt-2")
        .to_email("ada@example.com")
        .via_mail()
        .via_realtime();

    let report = notifier.notify(notification).await.unwrap();
    assert!(!report.is_success());
    assert!(report.stored_notification().is_some());
    assert!(matches!(
        report.outcome(Channel::InApp),
        Some(ChannelOutcome::Delivered {
            notification: Some(_)
        })
    ));
    match report.outcome(Channel::Mail) {
        Some(ChannelOutcome::Failed { message }) => {
            assert!(message.contains("smtp is down"), "got: {message}");
        }
        other => panic!("unexpected mail outcome: {other:?}"),
    }
    assert!(matches!(
        report.outcome(Channel::Realtime),
        Some(ChannelOutcome::Delivered { notification: None })
    ));
    assert_eq!(sink.published().len(), 1);
    let failures = report.failures().collect::<Vec<_>>();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].0, Channel::Mail);
    assert!(failures[0].1.contains("smtp is down"));
    assert_eq!(store.unread_count("user-42").unwrap(), 1);
}

#[tokio::test]
async fn a_failing_realtime_channel_does_not_undo_mail_or_in_app() {
    let store = MemoryStore::new();
    let transport = Arc::new(MemoryTransport::new());
    let notifier = Notifier::new(store.clone())
        .with_mail(MailChannel::new(transport.clone(), "hello@example.com"))
        .with_realtime(FailingSink);
    let notification = sample_notification()
        .with_id("evt-3")
        .to_email("ada@example.com")
        .via_mail()
        .via_realtime();

    let report = notifier.notify(notification).await.unwrap();
    assert!(!report.is_success());
    assert!(report.stored_notification().is_some());
    assert!(matches!(
        report.outcome(Channel::Mail),
        Some(ChannelOutcome::Delivered { notification: None })
    ));
    match report.outcome(Channel::Realtime) {
        Some(ChannelOutcome::Failed { message }) => {
            assert!(message.contains("cable is offline"), "got: {message}");
        }
        other => panic!("unexpected realtime outcome: {other:?}"),
    }
    assert_eq!(transport.deliveries().len(), 1);
    assert_eq!(store.unread_count("user-42").unwrap(), 1);
}

#[tokio::test]
async fn unconfigured_channels_and_a_missing_email_are_reported_as_failures() {
    let store = MemoryStore::new();
    let bare = Notifier::new(store.clone());
    let notification = sample_notification()
        .with_id("evt-4")
        .to_email("ada@example.com")
        .via_mail()
        .via_realtime();
    let report = bare.notify(notification).await.unwrap();
    assert!(!report.is_success());
    assert!(report.stored_notification().is_some());
    assert!(matches!(
        report.outcome(Channel::InApp),
        Some(ChannelOutcome::Delivered {
            notification: Some(_)
        })
    ));
    match report.outcome(Channel::Mail) {
        Some(ChannelOutcome::Failed { message }) => {
            assert!(message.contains("not configured"), "got: {message}");
        }
        other => panic!("unexpected mail outcome: {other:?}"),
    }
    match report.outcome(Channel::Realtime) {
        Some(ChannelOutcome::Failed { message }) => {
            assert!(message.contains("not configured"), "got: {message}");
        }
        other => panic!("unexpected realtime outcome: {other:?}"),
    }

    let transport = Arc::new(MemoryTransport::new());
    let sink = Arc::new(RecordingSink::new());
    let configured = Notifier::new(store.clone())
        .with_mail(MailChannel::new(transport.clone(), "hello@example.com"))
        .with_realtime(sink.clone());
    let without_email = sample_notification()
        .with_id("evt-5")
        .via_mail()
        .via_realtime();
    let report = configured.notify(without_email).await.unwrap();
    assert!(!report.is_success());
    assert!(report.stored_notification().is_some());
    match report.outcome(Channel::Mail) {
        Some(ChannelOutcome::Failed { message }) => {
            assert!(message.contains("email"), "got: {message}");
        }
        other => panic!("unexpected mail outcome: {other:?}"),
    }
    assert!(matches!(
        report.outcome(Channel::Realtime),
        Some(ChannelOutcome::Delivered { notification: None })
    ));
    assert!(transport.deliveries().is_empty());
    assert_eq!(sink.published().len(), 1);
}

#[tokio::test]
async fn invalid_email_addresses_fail_only_the_mail_channel() {
    let store = MemoryStore::new();
    let transport = Arc::new(MemoryTransport::new());
    let sink = Arc::new(RecordingSink::new());
    let notifier = Notifier::new(store.clone())
        .with_mail(MailChannel::new(transport.clone(), "hello@example.com"))
        .with_realtime(sink.clone());
    let notification = sample_notification()
        .with_id("evt-6")
        .to_email("not an address")
        .via_mail()
        .via_realtime();

    let report = notifier.notify(notification).await.unwrap();
    assert!(!report.is_success());
    assert!(report.stored_notification().is_some());
    assert!(matches!(
        report.outcome(Channel::Realtime),
        Some(ChannelOutcome::Delivered { notification: None })
    ));
    match report.outcome(Channel::Mail) {
        Some(ChannelOutcome::Failed { message }) => {
            assert!(message.contains("invalid"), "got: {message}");
        }
        other => panic!("unexpected mail outcome: {other:?}"),
    }
    assert!(transport.deliveries().is_empty());
    assert_eq!(sink.published().len(), 1);
    assert_eq!(store.unread_count("user-42").unwrap(), 1);
}

#[tokio::test]
async fn invalid_notifications_and_missing_translations_fail_before_any_delivery() {
    let store = MemoryStore::new();
    let transport = Arc::new(TestTransport::new());
    let sink = Arc::new(RecordingSink::new());
    let notifier = Notifier::new(store.clone())
        .with_mail(MailChannel::new(transport.clone(), "hello@example.com"))
        .with_realtime(sink.clone());

    let error = notifier
        .notify(sample_notification().with_channels(Vec::<Channel>::new()))
        .await
        .unwrap_err();
    assert!(error.message().contains("channel"), "got: {error}");

    let error = notifier
        .notify(Notification::new("", "comment", "Title", "Body"))
        .await
        .unwrap_err();
    assert!(error.message().contains("recipient"), "got: {error}");

    let error = notifier
        .notify(Notification::new("user-1", "comment", "Title", "Body").with_id(""))
        .await
        .unwrap_err();
    assert!(error.message().contains("id"), "got: {error}");

    let error = notifier
        .notify(Notification::new("user-1", "  ", "Title", "Body"))
        .await
        .unwrap_err();
    assert!(error.message().contains("kind"), "got: {error}");

    let mut translations = Translations::new("en");
    translations.insert("en", "alerts.known", "Known");
    let translated = Notifier::new(store.clone())
        .with_translations(translations)
        .with_mail(MailChannel::new(transport.clone(), "hello@example.com"))
        .with_realtime(sink.clone());
    let broken = Notification::new("user-1", "alert", "", "")
        .with_title_key("alerts.missing")
        .via_mail()
        .via_realtime();
    let error = translated.notify(broken).await.unwrap_err();
    assert!(error.message().contains("alerts.missing"), "got: {error}");

    let no_catalog = Notification::new("user-1", "alert", "", "Body")
        .with_title_key("alerts.missing")
        .via_mail()
        .via_realtime();
    let error = notifier.notify(no_catalog).await.unwrap_err();
    assert!(error.message().contains("alerts.missing"), "got: {error}");

    // Deserialized JSON can bypass the builder's deduplication; validation
    // must reject duplicate channels before any delivery runs.
    let mut raw = serde_json::to_value(sample_notification().with_id("dup")).unwrap();
    raw["channels"] = serde_json::json!(["mail", "mail"]);
    let duplicate: Notification = serde_json::from_value(raw).unwrap();
    let error = notifier.notify(duplicate).await.unwrap_err();
    assert!(error.message().contains("more than once"), "got: {error}");

    assert!(store.is_empty());
    assert!(transport.deliveries().is_empty());
    assert!(sink.published().is_empty());
}

#[test]
fn delivery_report_helpers_describe_outcomes_and_failures() {
    let report = DeliveryReport::new(
        "n-1",
        vec![
            iron_notifications::ChannelDelivery::new(
                Channel::InApp,
                ChannelOutcome::Delivered { notification: None },
            ),
            iron_notifications::ChannelDelivery::new(
                Channel::Mail,
                ChannelOutcome::Failed {
                    message: "smtp is down".to_string(),
                },
            ),
        ],
    );
    assert_eq!(report.notification_id(), "n-1");
    assert_eq!(report.deliveries().len(), 2);
    assert!(!report.is_success());
    assert!(report.stored_notification().is_none());
    assert!(report.outcome(Channel::Realtime).is_none());
    let failures = report.failures().collect::<Vec<_>>();
    assert_eq!(failures, vec![(Channel::Mail, "smtp is down")]);
    let json = serde_json::to_value(&report).unwrap();
    let back: DeliveryReport = serde_json::from_value(json).unwrap();
    assert_eq!(back, report);
}
