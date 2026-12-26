#![allow(dead_code)]

use std::sync::Mutex;

use iron_notifications::{Notification, RealtimeSink, RenderedNotification};

pub fn sample_notification() -> Notification {
    Notification::new("user-42", "comment", "New comment", "Ada replied")
        .with_created_at(1_700_000_000)
        .with_data(serde_json::json!({ "post_id": 42 }))
}

pub fn rendered_for(recipient: &str, id: &str, title: &str) -> RenderedNotification {
    Notification::new(recipient, "comment", title, "Body")
        .with_id(id)
        .with_created_at(1_700_000_000)
        .render(None)
        .unwrap()
}

#[derive(Default)]
pub struct RecordingSink {
    published: Mutex<Vec<(String, RenderedNotification)>>,
}

impl RecordingSink {
    pub fn new() -> RecordingSink {
        RecordingSink::default()
    }

    pub fn published(&self) -> Vec<(String, RenderedNotification)> {
        self.published
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl RealtimeSink for RecordingSink {
    fn publish(&self, recipient: &str, notification: &RenderedNotification) -> iron::Result<()> {
        self.published
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((recipient.to_string(), notification.clone()));
        Ok(())
    }
}

pub struct FailingSink;

impl RealtimeSink for FailingSink {
    fn publish(&self, _recipient: &str, _notification: &RenderedNotification) -> iron::Result<()> {
        Err(iron::Error::internal("cable is offline"))
    }
}

pub struct FailingTransport;

impl iron_mail::Transport for FailingTransport {
    async fn deliver(&self, _mail: &iron_mail::Mail) -> iron::Result<()> {
        Err(iron::Error::internal("smtp is down"))
    }
}
