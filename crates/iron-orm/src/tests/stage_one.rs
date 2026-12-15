//! Stage 1's exit test: every operation added in that stage answers the same
//! on the in-memory adapter, the JSON file adapter and SQLite.
//!
//! The adapter contract test in `sqlite/tests.rs` proves the query-level
//! additions at the `Adapter` seam; this proves the whole builder and schema
//! surface above it, over three different stores.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::adapter::ColumnType;
use crate::migrations::{Migration, Migrator, Schema};
use crate::testing::{Comment, CountingAdapter, Reply, Tag, Tagging};
use crate::{Database, Model, Where, WhereOp};
use iron_foundation::error::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StagePost {
    id: Option<i64>,
    title: String,
    views: i64,
    published: bool,
}

impl Model for StagePost {
    const COLUMNS: &'static [&'static str] = &["id", "title", "views", "published"];

    fn table_name() -> String {
        "posts".to_string()
    }

    fn id(&self) -> Option<i64> {
        self.id
    }

    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }

    fn from_row(row: serde_json::Value) -> Result<Self> {
        serde_json::from_value(row).map_err(|err| Error::database(err.to_string()))
    }

    fn to_row(&self) -> Result<serde_json::Value> {
        serde_json::to_value(self).map_err(|err| Error::database(err.to_string()))
    }
}

impl StagePost {
    fn new(title: &str, views: i64, published: bool) -> StagePost {
        StagePost {
            id: None,
            title: title.to_string(),
            views,
            published,
        }
    }
}

fn stage_tables(schema: &mut Schema) {
    schema.create_table("posts", |table| {
        table.string("title", 140);
        table.integer("views");
        table.boolean("published");
    });
    schema.create_table("comments", |table| {
        table.integer("post_id");
        table.text("body");
    });
    schema.create_table("replies", |table| {
        table.integer("comment_id");
        table.text("body");
    });
    schema.create_table("tags", |table| {
        table.string("name", 60);
    });
    schema.create_table("taggings", |table| {
        table.integer("post_id");
        table.integer("tag_id");
    });
}

fn change_title(schema: &mut Schema) {
    schema.change_column_with_limit("posts", "title", ColumnType::Text, 100);
}

fn unique_title(schema: &mut Schema) {
    schema.add_unique_index("posts", &["title"]);
}

/// Runs the stage's operations and renders each answer as a line, so the
/// adapters can be compared by the answers rather than by internals.
async fn exercise(db: &Database) -> Vec<String> {
    Migrator::new(vec![Migration::new(
        "20261204000001",
        "stage_one_tables",
        stage_tables,
    )])
    .run(db)
    .await
    .unwrap();

    let mut rust = StagePost::new("Rust", 10, true);
    rust.save(db).await.unwrap();
    let rust_id = rust.id.unwrap();
    let mut rails = StagePost::new("Rails", 5, true);
    rails.save(db).await.unwrap();
    let rails_id = rails.id.unwrap();
    StagePost::new("Draft", 1, false).save(db).await.unwrap();

    let mut lines = Vec::new();

    // `or`
    let either: Vec<String> = StagePost::query(db)
        .where_eq("published", true)
        .or(StagePost::query(db).where_eq("title", "Draft"))
        .unwrap()
        .all()
        .await
        .unwrap()
        .into_iter()
        .map(|post| post.title)
        .collect();
    lines.push(format!("or {either:?}"));

    // `joins`, and its refusal to delete through one.
    let mut first_comment = Comment {
        id: None,
        post_id: rust_id,
        body: "one".to_string(),
    };
    first_comment.save(db).await.unwrap();
    let first_comment_id = first_comment.id.unwrap();
    Comment {
        id: None,
        post_id: rust_id,
        body: "two".to_string(),
    }
    .save(db)
    .await
    .unwrap();
    let joined: Vec<String> = StagePost::query(db)
        .joins::<Comment>("id", "post_id")
        .all()
        .await
        .unwrap()
        .into_iter()
        .map(|post| post.title)
        .collect();
    let joined_count = StagePost::query(db)
        .joins::<Comment>("id", "post_id")
        .count()
        .await
        .unwrap();
    let delete_refused = StagePost::query(db)
        .joins::<Comment>("id", "post_id")
        .delete_all()
        .await
        .is_err();
    lines.push(format!(
        "joins {joined:?} {joined_count} refused {delete_refused}"
    ));

    // `preload_belongs_to`
    let loaded = db
        .preload_belongs_to::<StagePost>(&[rails_id, rust_id, rails_id])
        .await
        .unwrap();
    let mut loaded_titles: Vec<String> = loaded.values().map(|post| post.title.clone()).collect();
    loaded_titles.sort();
    lines.push(format!("belongs_to {loaded_titles:?}"));

    // `find_or_create_by`: a hit, then a miss that inserts.
    let found = StagePost::query(db)
        .find_or_create_by("title", "Rails", || StagePost::new("unused", 0, false))
        .await
        .unwrap();
    let created = StagePost::query(db)
        .find_or_create_by("title", "New", || StagePost::new("ignored", 7, true))
        .await
        .unwrap();
    lines.push(format!(
        "find_or_create {} {} {} {} {}",
        found.title,
        found.views,
        created.title,
        created.views,
        StagePost::count(db).await.unwrap()
    ));

    // `group_by`, `having` and `counts`.
    let groups = StagePost::query(db)
        .group_by("published")
        .counts()
        .await
        .unwrap();
    let busy = StagePost::query(db)
        .group_by("published")
        .having(WhereOp::Gt, 2)
        .counts()
        .await
        .unwrap();
    lines.push(format!("groups {groups:?} busy {busy:?}"));

    // `change_column`
    Migrator::new(vec![Migration::new(
        "20261204000002",
        "change_title",
        change_title,
    )])
    .run(db)
    .await
    .unwrap();
    let schema = db.adapter().schema("posts").await.unwrap().unwrap();
    let title = schema.column("title").expect("title");
    let titles = StagePost::query(db).pluck("title").await.unwrap();
    lines.push(format!(
        "change_column {:?} {:?} {titles:?}",
        title.kind, title.limit
    ));

    // `add_index`: recorded, and unique is enforced.
    Migrator::new(vec![Migration::new(
        "20261204000003",
        "unique_title",
        unique_title,
    )])
    .run(db)
    .await
    .unwrap();
    let indexes = db.adapter().indexes("posts").await.unwrap();
    let duplicate = StagePost::new("Rust", 0, false).save(db).await.is_err();
    lines.push(format!(
        "indexes {indexes:?} duplicate rejected {duplicate}"
    ));

    // `preload_through_where`
    let mut rust_tag = Tag {
        id: None,
        name: "rust".to_string(),
    };
    rust_tag.save(db).await.unwrap();
    let mut web_tag = Tag {
        id: None,
        name: "web".to_string(),
    };
    web_tag.save(db).await.unwrap();
    for (post_id, tag_id) in [
        (rust_id, rust_tag.id.unwrap()),
        (rails_id, web_tag.id.unwrap()),
    ] {
        Tagging {
            id: None,
            post_id,
            tag_id,
        }
        .save(db)
        .await
        .unwrap();
    }
    let through = db
        .preload_through_where::<Tagging, Tag>(
            "post_id",
            &[rust_id, rails_id],
            "tag_id",
            &[Where::new("name", WhereOp::Eq, json!("rust"))],
        )
        .await
        .unwrap();
    let through_names = |parent: i64| -> Vec<String> {
        through[&parent]
            .iter()
            .map(|tag| tag.name.clone())
            .collect()
    };
    lines.push(format!(
        "through {:?} {:?}",
        through_names(rust_id),
        through_names(rails_id)
    ));

    // `preload_nested`
    Reply {
        id: None,
        comment_id: first_comment_id,
        body: "reply".to_string(),
    }
    .save(db)
    .await
    .unwrap();
    let nested = db
        .preload_nested::<Comment, Reply>("post_id", &[rust_id, rails_id], "comment_id")
        .await
        .unwrap();
    let paired: Vec<(String, usize)> = nested[&rust_id]
        .iter()
        .map(|(comment, replies)| (comment.body.clone(), replies.len()))
        .collect();
    lines.push(format!("nested {paired:?} {}", nested[&rails_id].len()));

    lines
}

#[tokio::test]
async fn find_each_makes_progress_through_an_or_query() {
    let db = Database::memory();
    for i in 0..5 {
        StagePost {
            id: None,
            title: format!("post {i}"),
            views: i,
            published: false,
        }
        .save(&db)
        .await
        .unwrap();
    }

    let mut seen = Vec::new();
    let walked = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        StagePost::query(&db)
            .where_eq("views", 0)
            .or(StagePost::query(&db).where_eq("published", false))
            .unwrap()
            .find_each(2, |post| {
                seen.push(post.id.unwrap());
                Ok(())
            })
            .await
    })
    .await
    .expect("a query with or() must still make progress");
    walked.unwrap();
    assert_eq!(seen.len(), 5);
}

#[tokio::test]
async fn update_all_rejects_an_unknown_column_and_an_empty_change_set() {
    let db = Database::memory();
    StagePost {
        id: None,
        title: "one".to_string(),
        views: 0,
        published: false,
    }
    .save(&db)
    .await
    .unwrap();

    let unknown = json!({"nope": 1}).as_object().unwrap().clone();
    let error = StagePost::query(&db).update_all(unknown).await.unwrap_err();
    assert!(error.message().contains("nope"), "{}", error.message());

    let empty = serde_json::Map::new();
    assert_eq!(StagePost::query(&db).update_all(empty).await.unwrap(), 0);
}

#[tokio::test]
async fn find_each_pages_by_id_and_ignores_the_query_order() {
    let db = Database::memory();
    for i in 0..1_001 {
        StagePost {
            id: None,
            title: format!("post {i}"),
            views: i,
            published: i % 2 == 0,
        }
        .save(&db)
        .await
        .unwrap();
    }

    let mut seen = Vec::new();
    StagePost::query(&db)
        .order_desc("views")
        .find_each(500, |post| {
            seen.push(post.id.unwrap());
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(seen.len(), 1_001);
    assert!(
        seen.windows(2).all(|pair| pair[0] < pair[1]),
        "the walk is in id order whatever order the query asked for"
    );

    // A filter is honoured, and a zero batch is refused before any query.
    let mut published = 0;
    StagePost::query(&db)
        .where_eq("published", true)
        .find_each(100, |_post| {
            published += 1;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(published, 501);
    assert!(StagePost::query(&db)
        .find_each(0, |_post| Ok(()))
        .await
        .is_err());
}

#[tokio::test]
async fn where_any_ands_with_the_existing_filter() {
    let db = Database::memory();
    for (title, views) in [("rust", 1), ("rust", 2), ("rails", 3)] {
        StagePost {
            id: None,
            title: title.to_string(),
            views,
            published: false,
        }
        .save(&db)
        .await
        .unwrap();
    }

    let matched = StagePost::query(&db)
        .where_eq("title", "rust")
        .where_any(&["title"], "%rails%")
        .all()
        .await
        .unwrap();
    assert!(
        matched.is_empty(),
        "two where_any groups AND together, so rust and rails cannot both match"
    );

    let rows = StagePost::query(&db)
        .where_eq("published", false)
        .where_any(&["title"], "%rust%")
        .order_asc("id")
        .all()
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].views, 1);
    assert_eq!(rows[1].views, 2);
}

#[tokio::test]
async fn update_all_uses_one_bulk_call_until_the_query_is_paged() {
    let counting = std::sync::Arc::new(CountingAdapter::new());
    let db = Database::with_adapter(counting.clone());
    for title in ["a", "b"] {
        StagePost {
            id: None,
            title: title.to_string(),
            views: 0,
            published: false,
        }
        .save(&db)
        .await
        .unwrap();
    }

    let mut changes = serde_json::Map::new();
    changes.insert("published".to_string(), json!(true));
    assert_eq!(
        StagePost::query(&db)
            .where_eq("published", false)
            .update_all(changes.clone())
            .await
            .unwrap(),
        2
    );
    assert_eq!(counting.update_wheres(), 1, "one bulk call");
    assert_eq!(counting.updates(), 0, "no per-row update");

    // A limited update still touches only the rows it selects, so it must use
    // the row loop even though a bulk statement would be faster.
    assert_eq!(
        StagePost::query(&db)
            .limit(1)
            .update_all(changes)
            .await
            .unwrap(),
        1
    );
    assert_eq!(counting.update_wheres(), 1, "no bulk call with a limit");
    assert_eq!(counting.updates(), 1, "one row update");
}

#[tokio::test]
async fn stage_one_operations_agree_on_every_adapter() {
    let memory = exercise(&Database::memory()).await;
    let sqlite = exercise(&Database::sqlite_memory().unwrap()).await;

    let path = std::env::temp_dir().join(format!(
        "iron-stage-one-{}.json",
        uuid::Uuid::new_v4().simple()
    ));
    let file_db = Database::file(&path).unwrap();
    let file = exercise(&file_db).await;
    drop(file_db);
    let _ = std::fs::remove_file(&path);

    assert_eq!(sqlite, memory);
    assert_eq!(file, memory);

    // Parity alone could be three adapters agreeing on the wrong answer, so
    // name the answers that the exit test is meant to freeze.
    assert_eq!(memory[0], r#"or ["Rust", "Rails", "Draft"]"#);
    assert!(memory[1].starts_with("joins [\"Rust\"] 1 refused true"));
    assert!(memory[4].contains(r#"groups {"false": 1, "true": 3}"#));
    assert!(memory[6].contains("duplicate rejected true"));
    assert!(memory[7].contains(r#"through ["rust"] []"#));
    assert!(memory[8].contains(r#"nested [("one", 1), ("two", 0)] 0"#));
}
