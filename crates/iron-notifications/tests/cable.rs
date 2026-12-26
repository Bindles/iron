use std::sync::{Arc, Mutex};
use std::time::Duration;

use iron_cable::{Bus, BusMessage, Server};
use iron_notifications::{CableRealtime, MemoryStore, Notification, Notifier, RealtimeSink, Store};
use serde_json::Value;

#[derive(Default)]
struct RecordingBus {
    records: Mutex<Vec<BusMessage>>,
}

impl RecordingBus {
    fn records(&self) -> Vec<BusMessage> {
        self.records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl Bus for RecordingBus {
    fn publish(&self, stream: &str, message: &Value) -> iron_cable::Result<()> {
        self.records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(BusMessage {
                stream: stream.to_string(),
                message: message.clone(),
            });
        Ok(())
    }

    fn poll(&self, cursor: u64) -> iron_cable::Result<(u64, Vec<BusMessage>)> {
        let records = self.records.lock().unwrap_or_else(|p| p.into_inner());
        let end = records.len() as u64;
        let start = usize::try_from(cursor.min(end)).unwrap_or(0);
        Ok((end, records[start..].to_vec()))
    }

    fn end(&self) -> iron_cable::Result<u64> {
        Ok(self
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len() as u64)
    }
}

#[tokio::test]
async fn cable_realtime_broadcasts_the_rendered_notification_to_the_recipient_stream() {
    let bus = Arc::new(RecordingBus::default());
    let server = Arc::new(Server::new().with_bus_interval(bus.clone(), Duration::from_secs(3600)));
    let sink = CableRealtime::new(server);
    assert_eq!(sink.stream_prefix(), CableRealtime::DEFAULT_STREAM_PREFIX);
    assert_eq!(sink.stream_for("user-42"), "notifications:user-42");

    let custom = CableRealtime::with_stream_prefix(Arc::new(Server::new()), "alerts:");
    assert_eq!(custom.stream_for("user-42"), "alerts:user-42");

    let store = MemoryStore::new();
    let notifier = Notifier::new(store.clone()).with_realtime(sink);
    let notification = Notification::new("user-42", "comment", "New comment", "Ada replied")
        .with_id("cable-1")
        .with_created_at(1_700_000_000)
        .with_data(serde_json::json!({ "post_id": 42 }))
        .to_email("ada@example.com")
        .with_channels([iron_notifications::Channel::Realtime]);
    let report = notifier.notify(notification).await.unwrap();
    assert!(report.is_success());
    assert!(report.stored_notification().is_none());

    let records = bus.records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].stream, "notifications:user-42");
    let envelope = &records[0].message;
    assert!(envelope.get("server").is_some());
    let payload = &envelope["payload"];
    assert_eq!(payload["id"], "cable-1");
    assert_eq!(payload["recipient"], "user-42");
    assert_eq!(payload["kind"], "comment");
    assert_eq!(payload["title"], "New comment");
    assert_eq!(payload["body"], "Ada replied");
    assert_eq!(payload["data"]["post_id"], 42);
    assert_eq!(payload["created_at"], 1_700_000_000);
    assert!(payload.get("recipient_email").is_none());
    assert_eq!(store.unread_count("user-42").unwrap(), 0);
}

#[test]
fn cable_realtime_rejects_an_empty_recipient() {
    let sink = CableRealtime::new(Arc::new(Server::new()));
    let rendered = Notification::new("user-1", "comment", "Title", "Body")
        .render(None)
        .unwrap();
    let error = sink.publish(" ", &rendered).unwrap_err();
    assert!(error.message().contains("recipient"), "got: {error}");
    assert_eq!(sink.publish("user-1", &rendered), Ok(()));
}
