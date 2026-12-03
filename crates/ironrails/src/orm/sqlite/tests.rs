//! The adapter's tests: CRUD, schema round-trips, and agreement with the
//! in-memory adapter on the same query script.

use super::*;
use crate::orm::adapter::{Column, ColumnType, Direction, Order, Where, WhereOp};
use crate::orm::memory::MemoryAdapter;
use crate::orm::testing::{row, schema};
use serde_json::json;
use std::path::PathBuf;

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "ironrails-sqlite-{}-{}.sqlite3",
        name,
        uuid::Uuid::new_v4().simple()
    ))
}

#[tokio::test]
async fn inserts_assigns_ids_and_finds() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();

    let stored = adapter
        .insert("posts", row(&[("title", json!("Hello"))]))
        .await
        .unwrap();
    assert_eq!(stored.get("id"), Some(&json!(1)));
    assert_eq!(stored.get("title"), Some(&json!("Hello")));

    let second = adapter
        .insert("posts", row(&[("title", json!("Second"))]))
        .await
        .unwrap();
    assert_eq!(second.get("id"), Some(&json!(2)));

    let found = adapter.find("posts", 1).await.unwrap().unwrap();
    assert_eq!(found.get("title"), Some(&json!("Hello")));
    assert!(adapter.find("posts", 99).await.unwrap().is_none());
}

#[tokio::test]
async fn booleans_json_and_numbers_round_trip_through_the_declared_types() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    adapter
        .insert(
            "posts",
            row(&[
                ("title", json!("Types")),
                ("published", json!(true)),
                ("views", json!(7)),
                ("metadata", json!({"tags": ["rust"], "draft": false})),
            ]),
        )
        .await
        .unwrap();

    let found = adapter.find("posts", 1).await.unwrap().unwrap();
    // `true` is stored as `1` and read back as `true`, not `1`.
    assert_eq!(found.get("published"), Some(&json!(true)));
    assert_eq!(found.get("views"), Some(&json!(7)));
    // A declared `json` column comes back as a structure.
    assert_eq!(
        found.get("metadata"),
        Some(&json!({"tags": ["rust"], "draft": false}))
    );
}

#[tokio::test]
async fn schema_is_read_back_from_sqlite() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();

    let stored = adapter.schema("posts").await.unwrap().unwrap();
    assert!(stored.has_column("id"));
    assert_eq!(stored.column("title").unwrap().limit, Some(140));
    assert_eq!(
        stored.column("published").unwrap().kind,
        ColumnType::Boolean
    );
    assert_eq!(stored.column("views").unwrap().kind, ColumnType::Integer);
    assert_eq!(stored.column("metadata").unwrap().kind, ColumnType::Json);
    assert!(!stored.column("title").unwrap().primary_key);
    assert!(stored.column("id").unwrap().primary_key);
    assert!(adapter.schema("nope").await.unwrap().is_none());
}

#[tokio::test]
async fn ensure_table_adds_missing_columns_and_refuses_required_ones() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();

    let mut extended = schema();
    extended.push(Column {
        name: "slug".into(),
        kind: ColumnType::Text,
        nullable: true,
        primary_key: false,
        limit: None,
    });
    adapter.ensure_table(&extended).await.unwrap();
    let stored = adapter.schema("posts").await.unwrap().unwrap();
    assert!(stored.has_column("slug"));

    let mut required = schema();
    required.push(Column {
        name: "author".into(),
        kind: ColumnType::Text,
        nullable: false,
        primary_key: false,
        limit: None,
    });
    let error = adapter.ensure_table(&required).await.unwrap_err();
    assert!(error.message().contains("cannot add required column"));
}

#[tokio::test]
async fn updates_merge_and_missing_rows_are_errors() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    adapter
        .insert("posts", row(&[("title", json!("a")), ("body", json!("b"))]))
        .await
        .unwrap();

    let updated = adapter
        .update("posts", 1, row(&[("title", json!("c"))]))
        .await
        .unwrap();
    assert_eq!(updated.get("title"), Some(&json!("c")));
    assert_eq!(updated.get("body"), Some(&json!("b")));

    assert!(adapter
        .update("posts", 42, row(&[("title", json!("x"))]))
        .await
        .is_err());
    // An update with no columns still proves the row exists.
    assert!(adapter.update("posts", 1, JsonMap::new()).await.is_ok());
    assert!(adapter.update("posts", 99, JsonMap::new()).await.is_err());
}

#[tokio::test]
async fn selects_with_filters_ordering_and_paging() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    for (title, views, published) in [("a", 3, true), ("b", 1, false), ("c", 2, true)] {
        adapter
            .insert(
                "posts",
                row(&[
                    ("title", json!(title)),
                    ("views", json!(views)),
                    ("published", json!(published)),
                ]),
            )
            .await
            .unwrap();
    }

    let ordered = adapter
        .select(
            "posts",
            &Query {
                orders: vec![Order {
                    column: "views".to_string(),
                    direction: Direction::Desc,
                }],
                limit: Some(2),
                ..Query::new()
            },
        )
        .await
        .unwrap();
    assert_eq!(ordered.len(), 2);
    assert_eq!(ordered[0].get("title"), Some(&json!("a")));
    assert_eq!(ordered[1].get("title"), Some(&json!("c")));

    let filtered = Query {
        wheres: vec![Where::new("published", WhereOp::Eq, json!(true))],
        ..Query::new()
    };
    assert_eq!(adapter.count("posts", &filtered).await.unwrap(), 2);

    let searched = Query {
        wheres: vec![Where::new("title", WhereOp::Like, json!("%B%"))],
        ..Query::new()
    };
    // `LIKE` is case-insensitive in SQLite, like the in-memory adapter.
    assert_eq!(adapter.select("posts", &searched).await.unwrap().len(), 1);

    let listed = Query {
        wheres: vec![Where::new("id", WhereOp::In, json!([1, 3]))],
        ..Query::new()
    };
    assert_eq!(adapter.select("posts", &listed).await.unwrap().len(), 2);

    let empty_list = Query {
        wheres: vec![Where::new("id", WhereOp::In, json!([]))],
        ..Query::new()
    };
    assert_eq!(adapter.select("posts", &empty_list).await.unwrap().len(), 0);

    let null = Query {
        wheres: vec![Where::new("body", WhereOp::Eq, json!(null))],
        ..Query::new()
    };
    assert_eq!(adapter.select("posts", &null).await.unwrap().len(), 3);
}

#[tokio::test]
async fn deletes_rows_and_reports_counts() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    adapter
        .insert(
            "posts",
            row(&[("title", json!("a")), ("published", json!(true))]),
        )
        .await
        .unwrap();
    adapter
        .insert(
            "posts",
            row(&[("title", json!("b")), ("published", json!(false))]),
        )
        .await
        .unwrap();

    assert!(adapter.delete("posts", 1).await.unwrap());
    assert!(!adapter.delete("posts", 1).await.unwrap());
    assert_eq!(adapter.count("posts", &Query::new()).await.unwrap(), 1);

    let drafts = Query {
        wheres: vec![Where::new("published", WhereOp::Eq, json!(false))],
        ..Query::new()
    };
    assert_eq!(adapter.delete_where("posts", &drafts).await.unwrap(), 1);
    assert_eq!(
        adapter.delete_where("posts", &Query::new()).await.unwrap(),
        0
    );
}

#[tokio::test]
async fn titles_cannot_become_sql() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    let hostile = "'; DROP TABLE posts; --";
    adapter
        .insert("posts", row(&[("title", json!(hostile))]))
        .await
        .unwrap();

    let found = adapter.find("posts", 1).await.unwrap().unwrap();
    assert_eq!(found.get("title"), Some(&json!(hostile)));
    // The table is still there, because the title was a bound parameter.
    assert_eq!(adapter.tables().await.unwrap(), vec!["posts".to_string()]);
}

#[tokio::test]
async fn declared_text_limits_are_enforced() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    adapter
        .insert("posts", row(&[("title", json!("x".repeat(140)))]))
        .await
        .unwrap();

    let error = adapter
        .insert("posts", row(&[("title", json!("x".repeat(141)))]))
        .await
        .unwrap_err();
    assert!(error.message().contains("limited to 140"));
}

#[tokio::test]
async fn values_persist_across_reopens() {
    let path = temp_path("persist");
    {
        let adapter = SqliteAdapter::open(&path).unwrap();
        adapter.ensure_table(&schema()).await.unwrap();
        adapter
            .insert("posts", row(&[("title", json!("Hello"))]))
            .await
            .unwrap();
    }
    {
        let adapter = SqliteAdapter::open(&path).unwrap();
        let found = adapter.find("posts", 1).await.unwrap().unwrap();
        assert_eq!(found.get("title"), Some(&json!("Hello")));
    }
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
    let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
}

#[tokio::test]
async fn tables_and_drop_table() {
    let adapter = SqliteAdapter::memory().unwrap();
    assert!(adapter.tables().await.unwrap().is_empty());
    adapter.ensure_table(&schema()).await.unwrap();
    assert_eq!(adapter.tables().await.unwrap(), vec!["posts".to_string()]);
    adapter.drop_table("posts").await.unwrap();
    assert!(adapter.tables().await.unwrap().is_empty());
    // Dropping a missing table is not an error.
    adapter.drop_table("posts").await.unwrap();
}

#[tokio::test]
async fn restore_rows_replaces_a_table_exactly() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    adapter
        .insert("posts", row(&[("title", json!("a"))]))
        .await
        .unwrap();
    adapter
        .insert("posts", row(&[("title", json!("b"))]))
        .await
        .unwrap();

    let snapshot = adapter.select("posts", &Query::new()).await.unwrap();
    adapter
        .insert("posts", row(&[("title", json!("c"))]))
        .await
        .unwrap();
    adapter
        .restore_rows("posts", snapshot.clone())
        .await
        .unwrap();

    let rows = adapter.select("posts", &Query::new()).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].get("title"), Some(&json!("b")));
    // Ids survive the restore, so rows keep their identities.
    assert_eq!(rows[1].get("id"), Some(&json!(2)));
    assert!(adapter.restore_rows("missing", Vec::new()).await.is_err());
}

/// The promise of the `Adapter` trait, tested: the same operations give
/// the same answers on both adapters, for the operations below.
async fn exercise(adapter: &dyn Adapter) -> Vec<String> {
    adapter.ensure_table(&schema()).await.unwrap();
    for (title, views, published) in [("Rust", 3, true), ("Rails", 1, false), ("Both", 2, true)] {
        adapter
            .insert(
                "posts",
                row(&[
                    ("title", json!(title)),
                    ("views", json!(views)),
                    ("published", json!(published)),
                ]),
            )
            .await
            .unwrap();
    }

    let mut lines = Vec::new();
    let ordered = adapter
        .select(
            "posts",
            &Query {
                orders: vec![Order {
                    column: "views".to_string(),
                    direction: Direction::Asc,
                }],
                ..Query::new()
            },
        )
        .await
        .unwrap();
    for post in &ordered {
        lines.push(format!(
            "{} {}",
            post.get("title").unwrap(),
            post.get("views").unwrap()
        ));
    }

    let published = Query {
        wheres: vec![
            Where::new("published", WhereOp::Eq, json!(true)),
            Where::new("views", WhereOp::Gte, json!(2)),
        ],
        ..Query::new()
    };
    lines.push(format!(
        "count {}",
        adapter.count("posts", &published).await.unwrap()
    ));
    let searched = Query {
        wheres: vec![Where::new("title", WhereOp::Like, json!("%a%"))],
        ..Query::new()
    };
    lines.push(format!(
        "searched {}",
        adapter.select("posts", &searched).await.unwrap().len()
    ));
    lines.push(format!(
        "deleted {}",
        adapter.delete_where("posts", &published).await.unwrap()
    ));
    lines.push(format!(
        "remaining {}",
        adapter.select("posts", &Query::new()).await.unwrap().len()
    ));
    lines.push(format!("tables {:?}", adapter.tables().await.unwrap()));
    lines
}

#[tokio::test]
async fn both_adapters_agree_on_the_query_script() {
    let memory = MemoryAdapter::new();
    let sqlite = SqliteAdapter::memory().unwrap();
    assert_eq!(exercise(&memory).await, exercise(&sqlite).await);
}

#[tokio::test]
async fn an_unknown_column_is_an_error_not_a_match() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    adapter
        .insert("posts", row(&[("title", json!("Rust"))]))
        .await
        .unwrap();
    let typo = Query {
        wheres: vec![Where::new("nope", WhereOp::Eq, json!("nope"))],
        ..Query::new()
    };
    // With SQLite's double-quoted-string misfeature left on, `"nope"`
    // would be read as the string `'nope'` and this would match
    // every row — a typo that lets everything through.
    assert!(adapter.select("posts", &typo).await.is_err());
}

#[tokio::test]
async fn like_folds_all_of_unicode_like_the_other_adapters() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    adapter
        .insert("posts", row(&[("title", json!("Échelle"))]))
        .await
        .unwrap();
    let accented = Query {
        wheres: vec![Where::new("title", WhereOp::Like, json!("%échelle%"))],
        ..Query::new()
    };
    // SQLite's own `LIKE` folds ASCII only and would find nothing.
    assert_eq!(adapter.select("posts", &accented).await.unwrap().len(), 1);
}

async fn null_like_matches(adapter: &dyn Adapter) -> usize {
    adapter.ensure_table(&schema()).await.unwrap();
    // `title` is required and `body` is not, so this row is valid on
    // every adapter and only `body` is null.
    adapter
        .insert(
            "posts",
            row(&[("title", json!("Rust")), ("body", json!(null))]),
        )
        .await
        .unwrap();
    let searched = Query {
        wheres: vec![Where::new("body", WhereOp::Like, json!("%a%"))],
        ..Query::new()
    };
    adapter.select("posts", &searched).await.unwrap().len()
}

async fn non_text_like_matches(adapter: &dyn Adapter) -> usize {
    adapter.ensure_table(&schema()).await.unwrap();
    adapter
        .insert(
            "posts",
            row(&[("title", json!("Rust")), ("views", json!(12))]),
        )
        .await
        .unwrap();
    let searched = Query {
        wheres: vec![Where::new("views", WhereOp::Like, json!("%1%"))],
        ..Query::new()
    };
    adapter.select("posts", &searched).await.unwrap().len()
}

#[tokio::test]
async fn like_on_a_null_column_filters_on_every_adapter() {
    // A null is not text, so it never matches — and it must filter the
    // row rather than fail the query.
    assert_eq!(null_like_matches(&MemoryAdapter::new()).await, 0);
    assert_eq!(
        null_like_matches(&SqliteAdapter::memory().unwrap()).await,
        0
    );
    // A number is not text either, and SQLite must not coerce it to one.
    assert_eq!(non_text_like_matches(&MemoryAdapter::new()).await, 0);
    assert_eq!(
        non_text_like_matches(&SqliteAdapter::memory().unwrap()).await,
        0
    );
}
