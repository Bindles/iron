mod common;

use common::{rendered_for, sample_notification};
use iron_notifications::{
    Channel, ListOptions, MemoryStore, Notification, Store, StoredNotification,
};
use serde_json::json;

#[test]
fn notification_model_has_a_stable_id_channels_and_a_json_round_trip() {
    let first = Notification::new("user-1", "comment", "Title", "Body");
    let second = Notification::new("user-1", "comment", "Title", "Body");
    assert_ne!(first.id(), second.id());
    assert!(!first.id().is_empty());
    assert_eq!(first.channels(), &[Channel::InApp]);
    assert!(first.wants(Channel::InApp));
    assert!(!first.wants(Channel::Mail));
    assert!(!first.wants(Channel::Realtime));

    let built = Notification::new("user-1", "comment", "Fallback title", "Fallback body")
        .with_id("evt-1")
        .with_kind("mention")
        .to_email("ada@example.com")
        .with_data(json!({ "post_id": 42 }))
        .with_title_key("notifications.comment.title")
        .with_body_key("notifications.comment.body")
        .with_locale("pl")
        .with_count(2)
        .with_variable("actor", "Ada")
        .with_created_at(1_700_000_000)
        .with_channels([
            Channel::Mail,
            Channel::Mail,
            Channel::Realtime,
            Channel::InApp,
            Channel::Mail,
        ]);
    assert_eq!(
        built.channels(),
        &[Channel::Mail, Channel::Realtime, Channel::InApp]
    );
    assert_eq!(built.id(), "evt-1");
    assert_eq!(built.recipient(), "user-1");
    assert_eq!(built.recipient_email(), Some("ada@example.com"));
    assert_eq!(built.kind(), "mention");
    assert_eq!(built.title(), "Fallback title");
    assert_eq!(built.body(), "Fallback body");
    assert_eq!(built.title_key(), Some("notifications.comment.title"));
    assert_eq!(built.body_key(), Some("notifications.comment.body"));
    assert_eq!(built.locale(), Some("pl"));
    assert_eq!(built.count(), Some(2));
    assert_eq!(built.variables()["actor"], "Ada");
    assert_eq!(built.data()["post_id"], 42);
    assert_eq!(built.created_at(), 1_700_000_000);

    let json = serde_json::to_value(&built).unwrap();
    let round_trip: Notification = serde_json::from_value(json).unwrap();
    assert_eq!(round_trip, built);

    let all = built
        .clone()
        .with_channels([Channel::Mail])
        .in_app()
        .via_mail()
        .via_realtime();
    assert_eq!(
        all.channels(),
        &[Channel::Mail, Channel::InApp, Channel::Realtime]
    );
    assert!(all.wants(Channel::InApp));
    assert!(all.wants(Channel::Mail));
    assert!(all.wants(Channel::Realtime));
}

#[test]
fn memory_store_assigns_monotonic_sequences_and_lists_newest_first() {
    let store = MemoryStore::new();
    let first = store
        .insert(&rendered_for("user-1", "n1", "First"))
        .unwrap();
    let second = store
        .insert(&rendered_for("user-1", "n2", "Second"))
        .unwrap();
    let third = store
        .insert(&rendered_for("user-1", "n3", "Third"))
        .unwrap();
    let other = store
        .insert(&rendered_for("user-2", "n4", "Other"))
        .unwrap();

    assert_eq!(first.sequence(), 1);
    assert_eq!(second.sequence(), 2);
    assert_eq!(third.sequence(), 3);
    assert_eq!(
        other.sequence(),
        4,
        "sequence is monotonic across recipients"
    );
    assert_eq!(store.len(), 4);
    assert!(!store.is_empty());
    assert_eq!(store.len(), 4);

    let listed = store.list("user-1", ListOptions::all()).unwrap();
    let ids = listed
        .iter()
        .map(StoredNotification::id)
        .collect::<Vec<_>>();
    assert_eq!(ids, vec!["n3", "n2", "n1"]);
    assert_eq!(
        listed
            .iter()
            .map(StoredNotification::sequence)
            .collect::<Vec<_>>(),
        vec![3, 2, 1]
    );

    let limited = store
        .list("user-1", ListOptions::all().with_limit(2))
        .unwrap();
    let ids = limited
        .iter()
        .map(StoredNotification::id)
        .collect::<Vec<_>>();
    assert_eq!(ids, vec!["n3", "n2"]);

    let zero = store
        .list("user-1", ListOptions::all().with_limit(0))
        .unwrap();
    assert!(zero.is_empty());

    let other_list = store.list("user-2", ListOptions::all()).unwrap();
    assert_eq!(other_list.len(), 1);
    assert_eq!(other_list[0].id(), "n4");
    assert_eq!(unique_recipient("user-1", &store), vec!["n3", "n2", "n1"]);
}

fn unique_recipient(recipient: &str, store: &MemoryStore) -> Vec<String> {
    store
        .list(recipient, ListOptions::all())
        .unwrap()
        .into_iter()
        .map(|item| item.id().to_string())
        .collect()
}

#[test]
fn memory_store_isolates_recipients_and_marks_read_idempotently() {
    let store = MemoryStore::new();
    let first = store
        .insert(&rendered_for("user-1", "n1", "First"))
        .unwrap();
    store
        .insert(&rendered_for("user-1", "n2", "Second"))
        .unwrap();
    store
        .insert(&rendered_for("user-2", "other", "Other"))
        .unwrap();
    assert_eq!(first.read_at(), None);
    assert!(!first.is_read());

    assert_eq!(store.unread_count("user-1").unwrap(), 2);
    assert_eq!(store.unread_count("user-2").unwrap(), 1);
    assert_eq!(store.unread_count("nobody").unwrap(), 0);
    assert_eq!(store.get("user-1", "n1").unwrap(), Some(first.clone()));
    assert!(store.get("user-1", "other").unwrap().is_none());
    assert!(store.get("user-2", "n1").unwrap().is_none());
    assert!(store.get("user-1", "missing").unwrap().is_none());

    let read = store.mark_read("user-1", "n1", 100).unwrap().unwrap();
    assert_eq!(read.read_at(), Some(100));
    assert!(read.is_read());
    let read_again = store.mark_read("user-1", "n1", 200).unwrap().unwrap();
    assert_eq!(
        read_again.read_at(),
        Some(100),
        "the first read timestamp is kept"
    );
    assert!(
        store.mark_read("user-1", "other", 300).unwrap().is_none(),
        "another recipient's id behaves as missing"
    );
    assert!(store.mark_read("user-1", "missing", 300).unwrap().is_none());
    assert!(!store.get("user-2", "other").unwrap().unwrap().is_read());
    assert_eq!(store.unread_count("user-1").unwrap(), 1);
    assert_eq!(store.unread_count("user-2").unwrap(), 1);

    let unread = store.list("user-1", ListOptions::unread()).unwrap();
    assert_eq!(
        unread
            .iter()
            .map(StoredNotification::id)
            .collect::<Vec<_>>(),
        vec!["n2"]
    );
    assert!(unread.iter().all(|item| !item.is_read()));

    assert_eq!(store.mark_all_read("user-1", 300).unwrap(), 1);
    assert_eq!(
        store.get("user-1", "n1").unwrap().unwrap().read_at(),
        Some(100)
    );
    assert_eq!(
        store.get("user-1", "n2").unwrap().unwrap().read_at(),
        Some(300)
    );
    assert_eq!(
        store.mark_all_read("user-1", 400).unwrap(),
        0,
        "mark-all is idempotent when nothing is unread"
    );
    assert_eq!(store.unread_count("user-1").unwrap(), 0);
    assert_eq!(store.unread_count("user-2").unwrap(), 1);
    assert!(store
        .list("user-1", ListOptions::unread())
        .unwrap()
        .is_empty());
    let all = store.list("user-1", ListOptions::all()).unwrap();
    assert_eq!(
        all.iter().map(StoredNotification::id).collect::<Vec<_>>(),
        vec!["n2", "n1"]
    );
    assert!(all.iter().all(StoredNotification::is_read));
}

#[test]
fn memory_store_insert_is_idempotent_for_same_content_and_conflicts_otherwise() {
    let store = MemoryStore::new();
    let original = Notification::new("user-1", "comment", "Title", "Body")
        .with_id("fixed")
        .with_created_at(1_700_000_000);
    let rendered = original.render(None).unwrap();
    let first = store.insert(&rendered).unwrap();
    let second = store.insert(&rendered).unwrap();
    assert_eq!(first, second);
    assert_eq!(store.len(), 1);

    let changed_content = Notification::new("user-1", "comment", "Different", "Body")
        .with_id("fixed")
        .with_created_at(1_700_000_000)
        .render(None)
        .unwrap();
    let error = store.insert(&changed_content).unwrap_err();
    assert!(error.message().contains("different content"));
    assert!(error.message().contains("fixed"));
    assert_eq!(store.len(), 1);

    let other_recipient = Notification::new("user-2", "comment", "Title", "Body")
        .with_id("fixed")
        .with_created_at(1_700_000_000)
        .render(None)
        .unwrap();
    let error = store.insert(&other_recipient).unwrap_err();
    assert!(error.message().contains("different recipient"));
    assert_eq!(store.len(), 1);

    let next = store.insert(&rendered_for("user-1", "n2", "Next")).unwrap();
    assert_eq!(
        next.sequence(),
        2,
        "a duplicate insert does not consume a sequence"
    );
}

#[test]
fn memory_store_is_thread_safe_and_keeps_sequences_unique() {
    let store = MemoryStore::new();
    std::thread::scope(|scope| {
        for worker in 0..8 {
            let store = store.clone();
            scope.spawn(move || {
                for item in 0..25 {
                    let recipient = format!("user-{}", worker % 4);
                    let id = format!("n-{worker}-{item}");
                    let rendered = Notification::new(
                        recipient.as_str(),
                        "comment",
                        format!("Title {id}"),
                        "Body",
                    )
                    .with_id(id.as_str())
                    .render(None)
                    .unwrap();
                    store.insert(&rendered).unwrap();
                }
            });
        }
    });
    assert_eq!(store.len(), 200);
    let mut sequences = Vec::new();
    for recipient in 0..4 {
        let listed = store
            .list(&format!("user-{recipient}"), ListOptions::all())
            .unwrap();
        assert_eq!(listed.len(), 50);
        sequences.extend(listed.iter().map(StoredNotification::sequence));
    }
    sequences.sort_unstable();
    assert_eq!(sequences, (1..=200).collect::<Vec<u64>>());
}

#[test]
fn stored_notification_constructors_expose_read_state() {
    let notification = sample_notification();
    let rendered = notification.render(None).unwrap();
    let stored = StoredNotification::from_rendered(9, &rendered);
    assert_eq!(stored.id(), notification.id());
    assert_eq!(stored.sequence(), 9);
    assert_eq!(stored.recipient(), "user-42");
    assert_eq!(stored.kind(), "comment");
    assert_eq!(stored.title(), "New comment");
    assert_eq!(stored.body(), "Ada replied");
    assert_eq!(stored.data()["post_id"], 42);
    assert_eq!(stored.created_at(), 1_700_000_000);
    assert_eq!(stored.read_at(), None);
    assert!(!stored.is_read());
    let read = stored.clone().with_read_at(Some(500));
    assert_eq!(read.read_at(), Some(500));
    assert!(read.is_read());
    let unread = read.with_read_at(None);
    assert!(!unread.is_read());
}
