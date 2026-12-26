//! Dirty tracking, direct updates and reload policies on both adapters.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map as JsonMap, Value as Json};

use crate::testing::CountingAdapter;
use crate::{Column, ColumnType, Database, Model, Reload, TableSchema, Tracked};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Post {
    id: Option<i64>,
    title: String,
    views: i64,
    published: bool,
    created_at: String,
    updated_at: String,
}

impl Post {
    fn new(title: &str) -> Post {
        Post {
            id: None,
            title: title.to_string(),
            views: 0,
            published: false,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }
}

impl Model for Post {
    const COLUMNS: &'static [&'static str] = &[
        "id",
        "title",
        "views",
        "published",
        "created_at",
        "updated_at",
    ];

    fn table_name() -> String {
        "dirty_posts".to_string()
    }

    fn id(&self) -> Option<i64> {
        self.id
    }

    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }

    fn from_row(row: Json) -> crate::Result<Self> {
        serde_json::from_value(row).map_err(|error| crate::Error::database(error.to_string()))
    }

    fn to_row(&self) -> crate::Result<Json> {
        serde_json::to_value(self).map_err(|error| crate::Error::database(error.to_string()))
    }

    fn set_timestamps(&mut self, created: &str, updated: &str) {
        if !created.is_empty() {
            self.created_at = created.to_string();
        }
        self.updated_at = updated.to_string();
    }
}

/// A model whose `before_save` must not run for `update_columns`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Shout {
    id: Option<i64>,
    title: String,
    updated_at: String,
}

impl Model for Shout {
    const COLUMNS: &'static [&'static str] = &["id", "title", "updated_at"];

    fn table_name() -> String {
        "dirty_shouts".to_string()
    }

    fn id(&self) -> Option<i64> {
        self.id
    }

    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }

    fn from_row(row: Json) -> crate::Result<Self> {
        serde_json::from_value(row).map_err(|error| crate::Error::database(error.to_string()))
    }

    fn to_row(&self) -> crate::Result<Json> {
        serde_json::to_value(self).map_err(|error| crate::Error::database(error.to_string()))
    }

    fn updated_at(&self) -> Option<&str> {
        Some(&self.updated_at)
    }

    fn set_timestamps(&mut self, created: &str, updated: &str) {
        let _ = created;
        self.updated_at = updated.to_string();
    }

    fn before_save(&mut self) -> crate::Result<()> {
        self.title = self.title.to_uppercase();
        Ok(())
    }
}

fn posts_schema() -> TableSchema {
    let mut schema = TableSchema::new("dirty_posts");
    for (name, kind, primary_key) in [
        ("id", ColumnType::BigInt, true),
        ("title", ColumnType::Text, false),
        ("views", ColumnType::BigInt, false),
        ("published", ColumnType::Boolean, false),
        ("created_at", ColumnType::Timestamp, false),
        ("updated_at", ColumnType::Timestamp, false),
    ] {
        schema.push(Column {
            name: name.into(),
            kind,
            nullable: !primary_key,
            primary_key,
            limit: None,
        });
    }
    schema
}

fn shouts_schema() -> TableSchema {
    let mut schema = TableSchema::new("dirty_shouts");
    for (name, kind, primary_key) in [
        ("id", ColumnType::BigInt, true),
        ("title", ColumnType::Text, false),
        ("updated_at", ColumnType::Timestamp, false),
    ] {
        schema.push(Column {
            name: name.into(),
            kind,
            nullable: !primary_key,
            primary_key,
            limit: None,
        });
    }
    schema
}

/// The same behaviour is required from every adapter, so tracking, direct
/// updates and reload are exercised against both.
async fn databases() -> Vec<Database> {
    let databases = vec![Database::memory(), Database::sqlite_memory().unwrap()];
    for db in &databases {
        db.adapter().ensure_table(&posts_schema()).await.unwrap();
    }
    databases
}

async fn shout_databases() -> Vec<Database> {
    let databases = vec![Database::memory(), Database::sqlite_memory().unwrap()];
    for db in &databases {
        db.adapter().ensure_table(&shouts_schema()).await.unwrap();
    }
    databases
}

#[tokio::test]
async fn mutations_are_tracked_against_the_loaded_row() {
    for db in databases().await {
        let mut post = Post::new("one");
        post.save(&db).await.unwrap();
        let id = post.id.unwrap();

        let mut tracked: Tracked<Post> = Tracked::load(&db, id).await.unwrap();
        assert!(!tracked.is_changed().unwrap(), "a loaded row is clean");
        assert!(tracked.saved_changes().is_empty());

        tracked.model_mut().title = "two".to_string();
        assert_eq!(tracked.changed().unwrap(), vec!["title".to_string()]);
        assert_eq!(tracked.changes().unwrap().len(), 1);

        let changes = tracked.changes().unwrap();
        let title = changes.get("title").unwrap();
        assert_eq!(title.old, json!("one"));
        assert_eq!(title.new, json!("two"));

        tracked.model_mut().views = 7;
        tracked.model_mut().published = true;
        assert_eq!(
            tracked.changed().unwrap(),
            vec![
                "title".to_string(),
                "views".to_string(),
                "published".to_string()
            ]
        );
    }
}

#[tokio::test]
async fn save_clears_changes_and_remembers_what_it_wrote() {
    for db in databases().await {
        let mut post = Post::new("one");
        post.save(&db).await.unwrap();
        let id = post.id.unwrap();
        let mut tracked: Tracked<Post> = Tracked::load(&db, id).await.unwrap();

        tracked.model_mut().title = "two".to_string();
        tracked.save(&db).await.unwrap();

        assert!(!tracked.is_changed().unwrap());
        assert_eq!(
            tracked.saved_changes().get("title").unwrap().new,
            json!("two")
        );
        assert_eq!(
            tracked.saved_changes().get("title").unwrap().old,
            json!("one")
        );
        assert_eq!(Post::find(&db, id).await.unwrap().title, "two");

        // The saved changes survive a later, unsaved edit.
        tracked.model_mut().title = "three".to_string();
        assert_eq!(tracked.changed().unwrap(), vec!["title".to_string()]);
        assert_eq!(
            tracked.saved_changes().get("title").unwrap().new,
            json!("two")
        );
    }
}

#[tokio::test]
async fn reload_discards_local_changes() {
    for db in databases().await {
        let mut post = Post::new("one");
        post.save(&db).await.unwrap();
        let id = post.id.unwrap();
        let mut tracked: Tracked<Post> = Tracked::load(&db, id).await.unwrap();
        tracked.model_mut().title = "local".to_string();

        let mut stored = Post::find(&db, id).await.unwrap();
        stored.title = "stored".to_string();
        stored.views = 4;
        stored.save(&db).await.unwrap();

        tracked.reload(&db, Reload::DiscardChanges).await.unwrap();
        assert_eq!(tracked.model().title, "stored");
        assert_eq!(tracked.model().views, 4);
        assert!(!tracked.is_changed().unwrap());
        assert!(tracked.saved_changes().is_empty());
    }
}

#[tokio::test]
async fn reload_keeps_local_changes_explicitly() {
    for db in databases().await {
        let mut post = Post::new("one");
        post.save(&db).await.unwrap();
        let id = post.id.unwrap();
        let mut tracked: Tracked<Post> = Tracked::load(&db, id).await.unwrap();
        tracked.model_mut().title = "local".to_string();

        let mut stored = Post::find(&db, id).await.unwrap();
        stored.title = "stored".to_string();
        stored.views = 4;
        stored.save(&db).await.unwrap();

        tracked.reload(&db, Reload::KeepChanges).await.unwrap();
        // The changed column stays local; the unchanged one is refreshed.
        assert_eq!(tracked.model().title, "local");
        assert_eq!(tracked.model().views, 4);
        assert_eq!(tracked.changed().unwrap(), vec!["title".to_string()]);
        assert!(!tracked.saved_changes().contains("title"));

        // The local change can still be saved, and it wins.
        tracked.save(&db).await.unwrap();
        assert_eq!(Post::find(&db, id).await.unwrap().title, "local");
        assert_eq!(Post::find(&db, id).await.unwrap().views, 4);
    }
}

#[tokio::test]
async fn tracked_save_writes_its_changes_and_runs_callbacks() {
    for db in shout_databases().await {
        let mut shout = Shout {
            id: None,
            title: "quiet".to_string(),
            updated_at: String::new(),
        };
        shout.save(&db).await.unwrap();
        let id = shout.id.unwrap();

        let mut tracked: Tracked<Shout> = Tracked::load(&db, id).await.unwrap();
        tracked.model_mut().title = "loud".to_string();
        tracked.save(&db).await.unwrap();

        // The callback ran on the tracked save, and its change was written
        // with the local one.
        assert_eq!(Shout::find(&db, id).await.unwrap().title, "LOUD");
        assert_eq!(
            tracked.saved_changes().get("title").unwrap().new,
            json!("LOUD")
        );
        assert!(!tracked.is_changed().unwrap());
    }
}

#[tokio::test]
async fn a_tracked_save_sends_only_changed_columns() {
    let adapter = Arc::new(CountingAdapter::new());
    let db = Database::from_adapter(adapter.clone());
    db.adapter().ensure_table(&posts_schema()).await.unwrap();

    let mut post = Post::new("one");
    post.save(&db).await.unwrap();
    let id = post.id.unwrap();

    let mut tracked: Tracked<Post> = Tracked::load(&db, id).await.unwrap();
    tracked.model_mut().title = "two".to_string();
    tracked.save(&db).await.unwrap();

    let sent = adapter.last_update().unwrap();
    assert_eq!(sent["title"], json!("two"));
    // `updated_at` is included only when the second changed; every other
    // column is unchanged and must stay out of the write.
    assert!(sent
        .keys()
        .all(|column| column == "title" || column == "updated_at"));
    for unchanged in ["views", "published", "created_at"] {
        assert!(!sent.contains_key(unchanged), "sent {unchanged}");
    }
}

#[tokio::test]
async fn update_columns_writes_only_the_named_columns() {
    for db in shout_databases().await {
        let mut shout = Shout {
            id: None,
            title: "quiet".to_string(),
            updated_at: String::new(),
        };
        // `save` runs the callback, so the stored title is shouted.
        shout.save(&db).await.unwrap();
        let id = shout.id.unwrap();
        let updated_at = shout.updated_at.clone();
        assert_eq!(Shout::find(&db, id).await.unwrap().title, "QUIET");

        let mut tracked: Tracked<Shout> = Tracked::load(&db, id).await.unwrap();
        let mut columns = JsonMap::new();
        columns.insert("title".to_string(), json!("direct"));
        tracked.update_columns(&db, columns).await.unwrap();

        // The callback did not run, and the timestamp did not move.
        let stored = Shout::find(&db, id).await.unwrap();
        assert_eq!(stored.title, "direct");
        assert_eq!(stored.updated_at, updated_at);
        assert_eq!(tracked.model().title, "direct");
        assert_eq!(
            tracked.saved_changes().get("title").unwrap().new,
            json!("direct")
        );
        assert!(!tracked.is_changed().unwrap());
    }
}

#[tokio::test]
async fn update_columns_keeps_other_local_changes() {
    for db in databases().await {
        let mut post = Post::new("one");
        post.save(&db).await.unwrap();
        let id = post.id.unwrap();
        let mut tracked: Tracked<Post> = Tracked::load(&db, id).await.unwrap();

        tracked.model_mut().title = "local".to_string();
        let mut columns = JsonMap::new();
        columns.insert("views".to_string(), json!(9));
        tracked.update_columns(&db, columns).await.unwrap();

        assert_eq!(tracked.model().title, "local");
        assert_eq!(tracked.model().views, 9);
        // Only the column that was written is clean.
        assert_eq!(tracked.changed().unwrap(), vec!["title".to_string()]);
        assert_eq!(tracked.saved_changes().get("views").unwrap().new, json!(9));

        // The primary key is not a column a direct write can move, even when
        // it is passed explicitly rather than changed on the model.
        let mut primary = JsonMap::new();
        primary.insert("id".to_string(), json!(id + 1));
        let error = tracked.update_columns(&db, primary).await.unwrap_err();
        assert!(error.message().contains("primary key"));

        let stored = Post::find(&db, id).await.unwrap();
        assert_eq!(stored.title, "one");
        assert_eq!(stored.views, 9);
    }
}

#[tokio::test]
async fn update_columns_requires_a_persisted_record() {
    let db = Database::memory();
    let mut tracked: Tracked<Post> = Tracked::new(Post::new("draft")).unwrap();
    let mut columns = JsonMap::new();
    columns.insert("title".to_string(), json!("direct"));

    let error = tracked.update_columns(&db, columns).await.unwrap_err();
    assert_eq!(
        error.status(),
        iron_foundation::http::Status::INTERNAL_SERVER_ERROR
    );
    assert!(error.message().contains("unsaved"));

    // The same limitation applies to reload: there is no row to read.
    let error = tracked
        .reload(&db, Reload::DiscardChanges)
        .await
        .unwrap_err();
    assert_eq!(error.status(), iron_foundation::http::Status::NOT_FOUND);
}

#[tokio::test]
async fn an_id_assigned_on_insert_is_not_a_saved_change() {
    for db in databases().await {
        let mut tracked: Tracked<Post> = Tracked::new(Post::new("new")).unwrap();
        assert!(tracked.changed().unwrap().is_empty());

        tracked.save(&db).await.unwrap();
        assert!(tracked.model().id.is_some());
        assert!(!tracked.is_changed().unwrap());
        // The id and timestamps came from the write, not from the caller.
        assert!(!tracked.saved_changes().contains("id"));
        assert!(tracked.saved_changes().contains("created_at"));
    }
}

#[tokio::test]
async fn a_local_primary_key_change_is_rejected() {
    for db in databases().await {
        let mut first = Post::new("first");
        first.save(&db).await.unwrap();
        let first_id = first.id.unwrap();
        let mut second = Post::new("second");
        second.save(&db).await.unwrap();
        let second_id = second.id.unwrap();

        let mut tracked: Tracked<Post> = Tracked::load(&db, first_id).await.unwrap();
        tracked.model_mut().id = Some(second_id);
        tracked.model_mut().title = "changed".to_string();

        // Letting a changed id through would write the other row. Refuse all
        // three write paths before they reach the adapter.
        assert!(tracked.save(&db).await.is_err());
        let mut columns = JsonMap::new();
        columns.insert("title".to_string(), json!("changed"));
        assert!(tracked.update_columns(&db, columns).await.is_err());
        assert!(tracked.reload(&db, Reload::DiscardChanges).await.is_err());
        assert_eq!(Post::find(&db, first_id).await.unwrap().title, "first");
        assert_eq!(Post::find(&db, second_id).await.unwrap().title, "second");

        // A record that has never been saved is not a way to adopt an id:
        // `Model::save` would see it and update that row instead of insert.
        let mut fresh: Tracked<Post> = Tracked::new(Post::new("draft")).unwrap();
        fresh.model_mut().id = Some(second_id);
        assert!(fresh.save(&db).await.is_err());
        assert_eq!(Post::find(&db, second_id).await.unwrap().title, "second");
    }
}
