//! Optimistic locking: `save` checks `lock_version` and writes the next one.

use serde::{Deserialize, Serialize};
use serde_json::json;

use iron_foundation::http::Status;

use crate::{Database, Model, Tracked};

#[derive(Debug, Clone, Serialize, Deserialize, iron_orm::Model)]
#[model(crate = "iron_orm")]
struct LockedPost {
    id: Option<i64>,
    title: String,
    lock_version: i64,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, iron_orm::Model)]
#[model(crate = "iron_orm")]
struct UnlockedPost {
    id: Option<i64>,
    title: String,
}

fn locked(title: &str) -> LockedPost {
    LockedPost {
        id: None,
        title: title.to_string(),
        lock_version: 0,
        updated_at: String::new(),
    }
}

#[tokio::test]
async fn lock_version_bumps_on_every_save() {
    for (name, db) in [
        ("memory", Database::memory()),
        ("sqlite", Database::sqlite_memory().unwrap()),
    ] {
        let mut post = locked("One").create(&db).await.unwrap();
        assert_eq!(post.lock_version, 0, "{name}: a new row starts at 0");

        post.title = "Two".to_string();
        post.save(&db).await.unwrap();
        assert_eq!(
            post.lock_version, 1,
            "{name}: the model takes the new version"
        );

        post.title = "Three".to_string();
        post.save(&db).await.unwrap();
        assert_eq!(post.lock_version, 2);

        let stored = LockedPost::find(&db, post.id.unwrap()).await.unwrap();
        assert_eq!(
            (stored.title.as_str(), stored.lock_version),
            ("Three", 2),
            "{name}: the row and the model agree"
        );
    }
}

#[tokio::test]
async fn stale_lock_version_is_rejected_on_save() {
    for (name, db) in [
        ("memory", Database::memory()),
        ("sqlite", Database::sqlite_memory().unwrap()),
    ] {
        let original = locked("Original").create(&db).await.unwrap();
        let id = original.id.unwrap();

        let mut first = LockedPost::find(&db, id).await.unwrap();
        let mut second = LockedPost::find(&db, id).await.unwrap();

        first.title = "First".to_string();
        first.save(&db).await.unwrap();
        assert_eq!(first.lock_version, 1);

        second.title = "Second".to_string();
        let error = second.save(&db).await.unwrap_err();
        assert!(
            format!("{error}").starts_with("stale object:"),
            "{name}: {error}"
        );
        assert_eq!(
            error.status(),
            Status::CONFLICT,
            "{name}: a stale save is a conflict, not a server error"
        );

        let stored = LockedPost::find(&db, id).await.unwrap();
        assert_eq!(
            stored.title, "First",
            "{name}: the stale write did not land"
        );
        assert_eq!(stored.lock_version, 1);

        // Reloading the loser and saving again is the Rails recovery path.
        second.reload(&db).await.unwrap();
        assert_eq!(second.lock_version, 1);
        second.title = "Second".to_string();
        second.save(&db).await.unwrap();
        assert_eq!(second.lock_version, 2);
        assert_eq!(
            LockedPost::find(&db, id).await.unwrap().title,
            "Second",
            "{name}: the reloaded write lands"
        );
    }
}

#[tokio::test]
async fn update_columns_and_touch_do_not_check_lock_version() {
    for (name, db) in [
        ("memory", Database::memory()),
        ("sqlite", Database::sqlite_memory().unwrap()),
    ] {
        let original = locked("Original").create(&db).await.unwrap();
        let id = original.id.unwrap();

        let mut stale = LockedPost::find(&db, id).await.unwrap();
        let mut other = LockedPost::find(&db, id).await.unwrap();
        other.title = "Moved".to_string();
        other.save(&db).await.unwrap();
        assert_eq!(other.lock_version, 1);

        stale
            .update_columns(&db, vec![("title", json!("Direct"))])
            .await
            .unwrap();
        assert_eq!(
            stale.lock_version, 0,
            "{name}: the model keeps its stale version"
        );
        let stored = LockedPost::find(&db, id).await.unwrap();
        assert_eq!(stored.title, "Direct");
        assert_eq!(
            stored.lock_version, 1,
            "{name}: update_columns does not bump"
        );

        stale.touch(&db).await.unwrap();
        let stored = LockedPost::find(&db, id).await.unwrap();
        assert_eq!(stored.lock_version, 1, "{name}: touch does not bump");

        // A direct write does not make the stale record safe to save.
        stale.title = "Late".to_string();
        let error = stale.save(&db).await.unwrap_err();
        assert!(
            format!("{error}").starts_with("stale object:"),
            "{name}: {error}"
        );
    }
}

#[tokio::test]
async fn a_tracked_save_guards_the_lock_version() {
    for (name, db) in [
        ("memory", Database::memory()),
        ("sqlite", Database::sqlite_memory().unwrap()),
    ] {
        let original = locked("Original").create(&db).await.unwrap();
        let id = original.id.unwrap();

        let mut first: Tracked<LockedPost> = Tracked::load(&db, id).await.unwrap();
        let mut second: Tracked<LockedPost> = Tracked::load(&db, id).await.unwrap();

        first.model_mut().title = "First".to_string();
        first.save(&db).await.unwrap();
        assert_eq!(
            first
                .saved_changes()
                .get("lock_version")
                .map(|change| change.new.clone()),
            Some(json!(1)),
            "{name}: a tracked save reports the version it wrote"
        );

        second.model_mut().title = "Second".to_string();
        let error = second.save(&db).await.unwrap_err();
        assert_eq!(
            error.status(),
            Status::CONFLICT,
            "{name}: a stale tracked save is a conflict"
        );
        assert!(
            format!("{error}").starts_with("stale object:"),
            "{name}: {error}"
        );

        let mut reloaded: Tracked<LockedPost> = Tracked::load(&db, id).await.unwrap();
        assert_eq!(reloaded.model().lock_version, 1);
        reloaded.model_mut().title = "Second".to_string();
        reloaded.save(&db).await.unwrap();
        assert_eq!(reloaded.model().lock_version, 2);
        assert_eq!(
            LockedPost::find(&db, id).await.unwrap().title,
            "Second",
            "{name}: the reloaded tracked write lands"
        );
    }
}

#[tokio::test]
async fn a_model_without_lock_version_saves_as_before() {
    for (name, db) in [
        ("memory", Database::memory()),
        ("sqlite", Database::sqlite_memory().unwrap()),
    ] {
        let mut post = UnlockedPost {
            id: None,
            title: "One".to_string(),
        }
        .create(&db)
        .await
        .unwrap();
        post.title = "Two".to_string();
        post.save(&db).await.unwrap();
        assert_eq!(post.title, "Two");
        assert_eq!(
            UnlockedPost::find(&db, post.id.unwrap())
                .await
                .unwrap()
                .title,
            "Two",
            "{name}: a table without the column is not guarded"
        );
    }
}
