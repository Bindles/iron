//! Associations on the in-memory adapter: `preload`, `has_one`, `has_many`
//! with and without children loaded, and both join-table shapes.

use std::sync::Arc;

use serde_json::json;

use crate::orm::testing::{row, seed, Comment, CountingAdapter, Post, Tag, Tagging};
use crate::orm::{Database, Model};

#[tokio::test]
async fn preload_groups_children_and_costs_one_query() {
    let counting = Arc::new(CountingAdapter::new());
    let db = Database::with_adapter(counting.clone());
    seed(&db).await;

    let posts = Post::all(&db).await.unwrap();
    let ids: Vec<i64> = posts.iter().filter_map(|post| post.id).collect();

    let selects = counting.selects();
    let grouped = db.preload::<Comment>("post_id", &ids).await.unwrap();
    // One query for every parent's children, not one query per parent.
    assert_eq!(counting.selects() - selects, 1);

    assert_eq!(grouped[&ids[0]].len(), 2);
    assert_eq!(grouped[&ids[1]].len(), 1);
    assert_eq!(grouped[&ids[2]].len(), 0);
    assert_eq!(grouped.len(), 3);
    assert_eq!(grouped[&ids[0]][0].body, "comment 0");

    // No parents, no query, empty map.
    let empty = db.preload::<Comment>("post_id", &[]).await.unwrap();
    assert!(empty.is_empty());
}

#[tokio::test]
async fn has_many_through_walks_the_join_table() {
    let db = Database::memory();
    let mut post = Post::new("tagged");
    post.save(&db).await.unwrap();
    let post_id = post.id.unwrap();

    let mut rust = Tag {
        id: None,
        name: "rust".to_string(),
    };
    rust.save(&db).await.unwrap();
    let mut web = Tag {
        id: None,
        name: "web".to_string(),
    };
    web.save(&db).await.unwrap();

    for tag_id in [rust.id.unwrap(), web.id.unwrap(), rust.id.unwrap()] {
        Tagging {
            id: None,
            post_id,
            tag_id,
        }
        .save(&db)
        .await
        .unwrap();
    }

    let tags: Vec<Tag> = db
        .has_many_through::<Tagging, Tag>("post_id", post_id, "tag_id")
        .await
        .unwrap();
    let names: Vec<&str> = tags.iter().map(|tag| tag.name.as_str()).collect();
    // Deduplicated, ordered by the target's id.
    assert_eq!(names, vec!["rust", "web"]);

    let none: Vec<Tag> = db
        .has_many_through::<Tagging, Tag>("post_id", 999, "tag_id")
        .await
        .unwrap();
    assert!(none.is_empty());
}

#[tokio::test]
async fn has_one_returns_the_first_child_or_none() {
    let db = Database::memory();
    seed(&db).await;

    let first: Option<Comment> = db.has_one::<Comment>("post_id", 1).await.unwrap();
    assert_eq!(first.unwrap().body, "comment 0");

    // No children is `None`, not an error.
    let none: Option<Comment> = db.has_one::<Comment>("post_id", 999).await.unwrap();
    assert!(none.is_none());
}

#[tokio::test]
async fn has_many_count_and_has_one_agree_with_the_loaded_rows() {
    let db = Database::memory();
    seed(&db).await;

    for parent in [1, 2, 3] {
        let loaded = db.has_many::<Comment>("post_id", parent).await.unwrap();
        assert_eq!(
            db.has_many_count::<Comment>("post_id", parent)
                .await
                .unwrap(),
            loaded.len() as u64
        );
        assert_eq!(
            db.has_one::<Comment>("post_id", parent)
                .await
                .unwrap()
                .is_some(),
            !loaded.is_empty()
        );
    }
    assert_eq!(
        db.has_many_count::<Comment>("post_id", 42).await.unwrap(),
        0
    );
}

#[tokio::test]
async fn dependent_destroy_removes_only_that_parents_children() {
    let db = Database::memory();
    seed(&db).await;

    let removed = db
        .has_many_dependent::<Comment>("post_id", 1)
        .await
        .unwrap();
    assert_eq!(removed, 2);
    assert_eq!(db.has_many_count::<Comment>("post_id", 1).await.unwrap(), 0);
    // The other parent keeps its child, and the posts themselves are intact.
    assert_eq!(db.has_many_count::<Comment>("post_id", 2).await.unwrap(), 1);
    assert_eq!(Comment::count(&db).await.unwrap(), 1);
    assert_eq!(Post::count(&db).await.unwrap(), 3);

    // A second call removes nothing, rather than failing.
    assert_eq!(
        db.has_many_dependent::<Comment>("post_id", 1)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn has_and_belongs_to_many_reads_a_join_table_without_a_model() {
    let db = Database::memory();
    let mut rust = Tag {
        id: None,
        name: "rust".to_string(),
    };
    rust.save(&db).await.unwrap();
    let mut web = Tag {
        id: None,
        name: "web".to_string(),
    };
    web.save(&db).await.unwrap();
    let (rust_id, web_id) = (rust.id.unwrap(), web.id.unwrap());

    // A join table holding nothing but the two foreign keys, as Rails' HABTM
    // table does: no `id` column of its own and no model. The duplicate, the
    // string form of an id and a null all have to survive the read.
    for tag_id in [
        json!(web_id),
        json!(rust_id),
        json!(rust_id.to_string()),
        json!(null),
    ] {
        db.adapter()
            .insert(
                "posts_tags",
                row(&[("post_id", json!(7)), ("tag_id", tag_id)]),
            )
            .await
            .unwrap();
    }

    let tags: Vec<Tag> = db
        .has_and_belongs_to_many::<Tag>("posts_tags", "post_id", 7, "tag_id")
        .await
        .unwrap();
    let names: Vec<&str> = tags.iter().map(|tag| tag.name.as_str()).collect();
    // Deduplicated across the number and its string form, ordered by id.
    assert_eq!(names, vec!["rust", "web"]);

    // Another parent has no join rows, and a missing table reads as no rows.
    let other: Vec<Tag> = db
        .has_and_belongs_to_many::<Tag>("posts_tags", "post_id", 8, "tag_id")
        .await
        .unwrap();
    assert!(other.is_empty());
    let missing: Vec<Tag> = db
        .has_and_belongs_to_many::<Tag>("no_such_join", "post_id", 7, "tag_id")
        .await
        .unwrap();
    assert!(missing.is_empty());
}
