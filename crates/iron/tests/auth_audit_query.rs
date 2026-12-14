//! The durable audit sink answers filters and counters.

use iron::auth::{migrations, IronAuditSink};
use iron::orm::Database;
use iron_auth_core::{
    AuditCounters, AuditFilter, AuditQuery, AuditResult, AuditSink, AuthAuditEvent,
};

fn event(action: &str, result: AuditResult, user: Option<i64>, at: &str) -> AuthAuditEvent {
    let mut event = AuthAuditEvent::new(action, result)
        .with_user_id(user)
        .with_ip(Some("203.0.113.9"));
    event.created_at = at.to_string();
    event
}

#[tokio::test]
async fn rows_round_trip_through_filters_and_counters() {
    let db = Database::memory();
    db.migrate(&migrations()).await.unwrap();
    let sink = IronAuditSink::new(db);

    for event in [
        event(
            "auth.sign_in",
            AuditResult::Success,
            Some(1),
            "2026-12-14 10:00:00",
        ),
        event(
            "auth.sign_in",
            AuditResult::Failure,
            Some(1),
            "2026-12-14 10:05:00",
        ),
        event(
            "auth.lockout",
            AuditResult::Success,
            Some(1),
            "2026-12-14 10:06:00",
        ),
        event(
            "auth.password_reset",
            AuditResult::Success,
            Some(2),
            "2026-12-14 11:00:00",
        ),
    ] {
        sink.record(event).await.unwrap();
    }

    let mine = sink.query(AuditFilter::new().user(1)).await.unwrap();
    assert_eq!(mine.len(), 3);
    assert_eq!(mine[0].ip.as_deref(), Some("203.0.113.9"));
    assert_eq!(
        mine[0].created_at.len(),
        "2026-12-14 10:00:00".len(),
        "the core spelling, not the stored RFC 3339 spelling"
    );
    let first = mine[0].created_at.clone();
    let last = mine[2].created_at.clone();

    let failures = sink
        .query(AuditFilter::new().user(1).result(AuditResult::Failure))
        .await
        .unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].action, "auth.sign_in");

    let window = sink
        .query(
            AuditFilter::new()
                .user(1)
                .since(first.clone())
                .until(last.clone()),
        )
        .await
        .unwrap();
    assert_eq!(window.len(), 3, "the recorded window is inclusive");

    let future = sink
        .query(AuditFilter::new().since("2999-01-01 00:00:00"))
        .await
        .unwrap();
    assert!(future.is_empty(), "a later bound selects nothing");

    let page = sink.query(AuditFilter::new().limit(2)).await.unwrap();
    assert_eq!(page.len(), 2);
    assert_eq!(page[1].action, "auth.password_reset");

    assert_eq!(
        sink.counters(AuditFilter::new().user(1)).await.unwrap(),
        AuditCounters {
            success: 2,
            failure: 1,
            lockout: 1,
            reset: 0,
        }
    );
    assert_eq!(
        sink.counters(AuditFilter::new()).await.unwrap(),
        AuditCounters {
            success: 3,
            failure: 1,
            lockout: 1,
            reset: 1,
        }
    );
}
