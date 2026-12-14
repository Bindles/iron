//! End-to-end test for a derived `has_many_through` association.
//!
//! The association is declared on the model and loaded with the ambient
//! ActiveRecord database, exactly as a controller action would use it.

use iron::orm::{active_record, Database, Model};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
#[model(has_many_through = "tags:Tag:Tagging:post_id:tag_id")]
struct Post {
    pub id: Option<i64>,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
struct Tag {
    pub id: Option<i64>,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
struct Tagging {
    pub id: Option<i64>,
    pub post_id: i64,
    pub tag_id: i64,
}

/// Create one post, two tags, and three join rows. The same tag appears twice,
/// so the association has to deduplicate as the call-site method does.
async fn seed(db: &Database) -> (Post, Vec<Tag>) {
    let mut post = Post {
        id: None,
        title: "Through".to_string(),
    };
    post.save(db).await.unwrap();

    let mut rust = Tag {
        id: None,
        name: "rust".to_string(),
    };
    rust.save(db).await.unwrap();
    let mut web = Tag {
        id: None,
        name: "web".to_string(),
    };
    web.save(db).await.unwrap();

    for tag in [&rust, &web, &rust] {
        Tagging {
            id: None,
            post_id: post.id.unwrap(),
            tag_id: tag.id.unwrap(),
        }
        .save(db)
        .await
        .unwrap();
    }

    (post, vec![rust, web])
}

#[tokio::test]
async fn derived_has_many_through_loads_rows_on_memory() {
    let db = Database::memory();
    let (post, tags) = seed(&db).await;

    let loaded = active_record::with_database(db, async move { post.tags().await })
        .await
        .expect("the association loads through the ambient database");

    assert_eq!(loaded.len(), 2, "one row per target, not per join row");
    assert_eq!(loaded[0].id, tags[0].id);
    assert_eq!(loaded[1].id, tags[1].id);
}

#[tokio::test]
async fn derived_has_many_through_loads_rows_on_sqlite() {
    let db = Database::sqlite_memory().unwrap();
    let (post, tags) = seed(&db).await;

    let loaded = active_record::with_database(db, async move { post.tags().await })
        .await
        .expect("the association loads through the ambient database");

    assert_eq!(loaded.len(), 2, "one row per target, not per join row");
    assert_eq!(loaded[0].id, tags[0].id);
    assert_eq!(loaded[1].id, tags[1].id);
}

#[tokio::test]
async fn an_unsaved_parent_is_an_error() {
    let db = Database::memory();
    let post = Post {
        id: None,
        title: "Draft".to_string(),
    };

    let error = active_record::with_database(db, async move { post.tags().await })
        .await
        .expect_err("an unsaved parent cannot load a through association");

    let message = error.to_string();
    assert!(
        message.contains("cannot load `tags` for an unsaved posts"),
        "{message}"
    );
}
