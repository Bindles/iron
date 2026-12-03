//! End-to-end tests for `#[derive(Model)]`.
//!
//! These exercise the derive through the public API only: table naming,
//! column metadata, row conversion, timestamp maintenance and querying. A
//! model without timestamps is included to prove the derive omits those
//! methods rather than generating code that cannot compile.

use ironrails::orm::{Database, Model};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, ironrails::Model)]
struct Post {
    pub id: Option<i64>,
    pub title: String,
    pub published: bool,
    pub created_at: String,
    pub updated_at: String,
}

fn post(title: &str, published: bool) -> Post {
    Post {
        id: None,
        title: title.to_string(),
        published,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

#[tokio::test]
async fn saves_finds_and_updates() {
    assert_eq!(Post::table_name(), "posts");
    assert_eq!(
        Post::COLUMNS.to_vec(),
        vec!["id", "title", "published", "created_at", "updated_at"]
    );

    let db = Database::memory();
    let mut record = post("Hello", false);
    record.save(&db).await.unwrap();

    assert_eq!(record.id, Some(1), "insert assigns a primary key");
    assert!(!record.created_at.is_empty(), "created_at is stamped");
    assert!(!record.updated_at.is_empty(), "updated_at is stamped");
    assert_eq!(
        Model::created_at(&record),
        Some(record.created_at.as_str()),
        "created_at accessor exposes the field"
    );

    let created_at = record.created_at.clone();
    record.title = "Edited".to_string();
    record.save(&db).await.unwrap();

    assert_eq!(
        record.created_at, created_at,
        "created_at must not change on update"
    );

    let stored = Post::find(&db, 1).await.unwrap();
    assert_eq!(stored.title, "Edited");
    assert_eq!(stored.id, Some(1));
    assert!(!stored.published);

    let stored = Post::find(&db, 1).await.unwrap();
    assert_eq!(Post::count(&db).await.unwrap(), 1, "{stored:?}");
}

#[tokio::test]
async fn timestamps_are_managed_by_set_timestamps() {
    let mut record = post("x", true);

    record.set_timestamps("2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z");
    assert_eq!(record.created_at, "2026-01-01T00:00:00Z");
    assert_eq!(record.updated_at, "2026-01-02T00:00:00Z");
    assert_eq!(
        Model::updated_at(&record),
        Some("2026-01-02T00:00:00Z"),
        "updated_at accessor exposes the field"
    );

    // `save` passes an empty `created` for updates; it must not clobber the
    // original creation time.
    record.set_timestamps("", "2026-02-02T00:00:00Z");
    assert_eq!(record.created_at, "2026-01-01T00:00:00Z");
    assert_eq!(record.updated_at, "2026-02-02T00:00:00Z");
}

#[test]
fn rows_round_trip_through_serde() {
    let original = Post {
        id: Some(7),
        title: "Round trip".to_string(),
        published: true,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    };

    let row = original.to_row().unwrap();
    assert_eq!(row["id"], 7);
    assert_eq!(row["title"], "Round trip");

    let restored = Post::from_row(row).unwrap();
    assert_eq!(restored.id, Some(7));
    assert_eq!(restored.title, "Round trip");
    assert!(restored.published);
}

/// No timestamps, no table override: the derive must omit `created_at`,
/// `updated_at` and `set_timestamps`, and the inflector must produce the
/// irregular plural.
#[derive(Debug, Clone, Serialize, Deserialize, ironrails::Model)]
struct Person {
    pub id: Option<i64>,
    pub name: String,
}

#[tokio::test]
async fn models_without_timestamps_still_work() {
    assert_eq!(Person::table_name(), "people");

    let db = Database::memory();
    let mut person = Person {
        id: None,
        name: "Ada".to_string(),
    };
    person.save(&db).await.unwrap();

    assert_eq!(person.id, Some(1));
    assert_eq!(Person::find(&db, 1).await.unwrap().name, "Ada");
    assert_eq!(Person::count(&db).await.unwrap(), 1);
}

#[derive(Debug, Clone, Serialize, Deserialize, ironrails::Model)]
#[model(table = "articles")]
struct Article {
    pub id: Option<i64>,
    pub title: String,
}

#[test]
fn table_names_can_be_overridden() {
    assert_eq!(Article::table_name(), "articles");
    assert_eq!(Article::COLUMNS.to_vec(), vec!["id", "title"]);
}

/// Only one of the two timestamps: each combination of present/absent fields
/// is a separate branch in the derive, so all four are exercised.
#[derive(Debug, Clone, Serialize, Deserialize, ironrails::Model)]
struct OnlyCreated {
    pub id: Option<i64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ironrails::Model)]
struct OnlyUpdated {
    pub id: Option<i64>,
    pub updated_at: String,
}

#[test]
fn partial_timestamps_are_handled() {
    let mut created = OnlyCreated {
        id: None,
        created_at: String::new(),
    };
    created.set_timestamps("2026-01-01T00:00:00Z", "ignored");
    assert_eq!(created.created_at, "2026-01-01T00:00:00Z");
    assert_eq!(Model::created_at(&created), Some("2026-01-01T00:00:00Z"));
    assert_eq!(Model::updated_at(&created), None);

    let mut updated = OnlyUpdated {
        id: None,
        updated_at: String::new(),
    };
    updated.set_timestamps("ignored", "2026-02-02T00:00:00Z");
    assert_eq!(updated.updated_at, "2026-02-02T00:00:00Z");
    assert_eq!(Model::created_at(&updated), None);
    assert_eq!(Model::updated_at(&updated), Some("2026-02-02T00:00:00Z"));
}

/// Callbacks declared on the derive: each name is an inherent method on the
/// struct, and the derive forwards the hook to it.
#[derive(Debug, Clone, Serialize, Deserialize, ironrails::Model)]
#[model(before_save = "trim_title", before_create = "mark_new")]
struct Draft {
    pub id: Option<i64>,
    pub title: String,
}

impl Draft {
    fn trim_title(&mut self) -> ironrails::Result<()> {
        self.title = self.title.trim().to_string();
        Ok(())
    }

    fn mark_new(&mut self) -> ironrails::Result<()> {
        // `before_create` runs after `before_save`, so the title has already
        // been trimmed when this runs.
        self.title.push_str(" (new)");
        Ok(())
    }
}

/// A callback that refuses a save must stop it before the write.
#[derive(Debug, Clone, Serialize, Deserialize, ironrails::Model)]
#[model(before_save = "require_title")]
struct Guarded {
    pub id: Option<i64>,
    pub title: String,
}

impl Guarded {
    fn require_title(&mut self) -> ironrails::Result<()> {
        if self.title.trim().is_empty() {
            return Err(ironrails::Error::database("title is required"));
        }
        Ok(())
    }
}

#[tokio::test]
async fn callbacks_declared_on_the_derive_run_around_the_write() {
    let db = Database::memory();
    let mut draft = Draft {
        id: None,
        title: "  spaced  ".to_string(),
    };
    draft.save(&db).await.unwrap();

    assert_eq!(draft.title, "spaced (new)");
    assert_eq!(Draft::find(&db, 1).await.unwrap().title, "spaced (new)");

    // `before_create` is an insert callback; an update skips it.
    draft.title = " edited ".to_string();
    draft.save(&db).await.unwrap();
    assert_eq!(Draft::find(&db, 1).await.unwrap().title, "edited");

    let mut guarded = Guarded {
        id: None,
        title: " ".to_string(),
    };
    assert!(guarded.save(&db).await.is_err());
    assert_eq!(Guarded::count(&db).await.unwrap(), 0);
}

#[tokio::test]
async fn queries_work_on_typed_fields() {
    let db = Database::memory();
    for (title, published) in [("one", true), ("two", false), ("three", true)] {
        post(title, published).save(&db).await.unwrap();
    }

    let published = Post::query(&db)
        .where_eq("published", true)
        .order_asc("id")
        .all()
        .await
        .unwrap();
    assert_eq!(published.len(), 2);
    assert_eq!(published[0].title, "one");
    assert_eq!(published[1].title, "three");

    let first = Post::query(&db)
        .where_eq("title", "two")
        .one()
        .await
        .unwrap();
    assert!(!first.published);
    assert_eq!(Post::count(&db).await.unwrap(), 3);
}
