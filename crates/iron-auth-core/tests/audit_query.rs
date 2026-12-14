//! Filters and counters over recorded audit events.

use iron_auth_core::{
    AuditCounters, AuditFilter, AuditQuery, AuditResult, AuditSink, AuthAuditEvent, MemoryAuditSink,
};

fn event(action: &str, result: AuditResult, user: Option<i64>, at: &str) -> AuthAuditEvent {
    let mut event = AuthAuditEvent::new(action, result).with_user_id(user);
    event.created_at = at.to_string();
    event
}

async fn sample() -> MemoryAuditSink {
    let sink = MemoryAuditSink::new();
    for event in [
        event(
            "auth.sign_in",
            AuditResult::Success,
            Some(7),
            "2026-12-14 10:00:00",
        ),
        event(
            "auth.sign_in",
            AuditResult::Failure,
            Some(7),
            "2026-12-14 10:05:00",
        ),
        event(
            "auth.lockout",
            AuditResult::Success,
            Some(7),
            "2026-12-14 10:06:00",
        ),
        event(
            "auth.password_reset",
            AuditResult::Success,
            Some(8),
            "2026-12-14 11:00:00",
        ),
        event(
            "auth.sign_out",
            AuditResult::Success,
            Some(8),
            "2026-12-14 11:30:00",
        ),
    ] {
        sink.record(event).await.unwrap();
    }
    sink
}

#[tokio::test]
async fn filters_by_user_action_and_time() {
    let sink = sample().await;

    let mine = sink.query(AuditFilter::new().user(7)).await.unwrap();
    assert_eq!(mine.len(), 3);
    assert!(mine.iter().all(|event| event.user_id == Some(7)));
    assert_eq!(
        mine.iter()
            .map(|event| event.created_at.as_str())
            .collect::<Vec<_>>(),
        [
            "2026-12-14 10:00:00",
            "2026-12-14 10:05:00",
            "2026-12-14 10:06:00"
        ],
        "a page reads oldest first"
    );

    let sign_ins = sink
        .query(AuditFilter::new().action("auth.sign_in"))
        .await
        .unwrap();
    assert_eq!(sign_ins.len(), 2);

    let failed = sink
        .query(AuditFilter::new().result(AuditResult::Failure))
        .await
        .unwrap();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].created_at, "2026-12-14 10:05:00");

    let window = sink
        .query(
            AuditFilter::new()
                .since("2026-12-14 10:05:00")
                .until("2026-12-14 11:00:00"),
        )
        .await
        .unwrap();
    assert_eq!(window.len(), 3, "both bounds are inclusive");
    assert_eq!(window[0].created_at, "2026-12-14 10:05:00");
    assert_eq!(window[2].created_at, "2026-12-14 11:00:00");

    let none = sink
        .query(AuditFilter::new().action("auth.unlock"))
        .await
        .unwrap();
    assert!(none.is_empty());
}

#[tokio::test]
async fn a_page_holds_the_newest_matches() {
    let sink = sample().await;
    let page = sink.query(AuditFilter::new().limit(2)).await.unwrap();
    assert_eq!(
        page.iter()
            .map(|event| event.action.as_str())
            .collect::<Vec<_>>(),
        ["auth.password_reset", "auth.sign_out"]
    );

    let clamped = sink.query(AuditFilter::new().limit(0)).await.unwrap();
    assert_eq!(clamped.len(), 1, "zero is clamped to one");
}

#[tokio::test]
async fn counters_count_the_whole_filter() {
    let sink = sample().await;
    assert_eq!(
        sink.counters(AuditFilter::new()).await.unwrap(),
        AuditCounters {
            success: 4,
            failure: 1,
            lockout: 1,
            reset: 1,
        }
    );
    assert_eq!(
        sink.counters(AuditFilter::new().user(7)).await.unwrap(),
        AuditCounters {
            success: 2,
            failure: 1,
            lockout: 1,
            reset: 0,
        }
    );
    assert_eq!(
        sink.counters(AuditFilter::new().limit(1)).await.unwrap(),
        sink.counters(AuditFilter::new()).await.unwrap(),
        "a page size does not change a count"
    );
}

#[tokio::test]
async fn an_event_never_carries_a_secret() {
    let sink = MemoryAuditSink::new();
    sink.record(
        AuthAuditEvent::new("auth.sign_in", AuditResult::Success)
            .with_user(7)
            .with_metadata("method", "password"),
    )
    .await
    .unwrap();
    let events = sink.query(AuditFilter::new()).await.unwrap();
    let json = serde_json::to_value(&events[0]).unwrap();
    let object = json.as_object().unwrap();
    for key in ["password", "token", "digest", "session_id"] {
        assert!(!object.contains_key(key), "event carried `{key}`");
    }
    assert_eq!(events[0].metadata["method"], "password");
}
