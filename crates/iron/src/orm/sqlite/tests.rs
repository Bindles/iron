//! The adapter's tests: CRUD, schema round-trips, and agreement with the
//! in-memory adapter on the same query script.

use super::*;
use crate::orm::adapter::{Column, ColumnType, Direction, Index, Join, Order, Where, WhereOp};
use crate::orm::memory::MemoryAdapter;
use crate::orm::testing::{row, schema};
use crate::orm::{Database, Model};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "iron-sqlite-{}-{}.sqlite3",
        name,
        uuid::Uuid::new_v4().simple()
    ))
}

#[tokio::test]
async fn update_where_writes_every_match_in_one_statement() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    for (title, published) in [("a", false), ("b", false), ("c", true)] {
        adapter
            .insert(
                "posts",
                row(&[("title", json!(title)), ("published", json!(published))]),
            )
            .await
            .unwrap();
    }

    let query = Query {
        wheres: vec![Where::new("published", WhereOp::Eq, json!(false))],
        ..Query::new()
    };
    assert_eq!(
        adapter
            .update_where("posts", &query, row(&[("published", json!(true))]))
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        adapter
            .count(
                "posts",
                &Query {
                    wheres: vec![Where::new("published", WhereOp::Eq, json!(true))],
                    ..Query::new()
                }
            )
            .await
            .unwrap(),
        3
    );

    // A value is checked against the declared limit before the statement, and
    // an unknown column is named rather than left to SQLite's own error.
    let too_long = row(&[("title", json!("x".repeat(141)))]);
    assert!(adapter
        .update_where("posts", &Query::new(), too_long)
        .await
        .is_err());
    let unknown = row(&[("nope", json!(1))]);
    let error = adapter
        .update_where("posts", &Query::new(), unknown)
        .await
        .unwrap_err();
    assert!(error.message().contains("nope"), "{}", error.message());

    // A joined query is refused on every adapter: `update_all` refuses one
    // first, and a bulk statement cannot tell which table a clause belongs to.
    let joined = Query {
        joins: vec![Join::new("comments", "id", "post_id")],
        ..Query::new()
    };
    let error = adapter
        .update_where("posts", &joined, row(&[("views", json!(1))]))
        .await
        .unwrap_err();
    assert!(error.message().contains("joined"), "{}", error.message());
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
async fn an_update_returns_the_complete_merged_row() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    adapter
        .insert(
            "posts",
            row(&[
                ("title", json!("before")),
                ("body", json!("kept")),
                ("published", json!(true)),
                ("views", json!(3)),
                ("metadata", json!({"draft": false})),
            ]),
        )
        .await
        .unwrap();

    // `RETURNING *` returns the row the `UPDATE` wrote, with the untouched
    // columns already merged in, not just the changed ones.
    let updated = adapter
        .update("posts", 1, row(&[("views", json!(9))]))
        .await
        .unwrap();

    assert_eq!(updated.get("id"), Some(&json!(1)));
    assert_eq!(updated.get("title"), Some(&json!("before")));
    assert_eq!(updated.get("body"), Some(&json!("kept")));
    assert_eq!(updated.get("published"), Some(&json!(true)));
    assert_eq!(updated.get("views"), Some(&json!(9)));
    assert_eq!(updated.get("metadata"), Some(&json!({"draft": false})));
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

    // A list containing NULL must still exclude every listed value, and the
    // NULL itself must not turn the whole predicate into unknown. This is
    // what the other adapters do; SQLite's plain `IN` would return no rows
    // for `NOT IN ('a', NULL)`.
    let in_with_null = Query {
        wheres: vec![Where::new("title", WhereOp::In, json!(["a", null]))],
        ..Query::new()
    };
    assert_eq!(
        adapter.select("posts", &in_with_null).await.unwrap().len(),
        1
    );
    let not_in_with_null = Query {
        wheres: vec![Where::new("title", WhereOp::NotIn, json!(["a", null]))],
        ..Query::new()
    };
    assert_eq!(
        adapter
            .select("posts", &not_in_with_null)
            .await
            .unwrap()
            .len(),
        2
    );
    let only_null = Query {
        wheres: vec![Where::new("title", WhereOp::In, json!([null]))],
        ..Query::new()
    };
    assert_eq!(adapter.select("posts", &only_null).await.unwrap().len(), 0);
    let only_null_not_in = Query {
        wheres: vec![Where::new("title", WhereOp::NotIn, json!([null]))],
        ..Query::new()
    };
    assert_eq!(
        adapter
            .select("posts", &only_null_not_in)
            .await
            .unwrap()
            .len(),
        3
    );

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
async fn values_persist_and_other_connections_see_ddl() {
    let path = temp_path("persist");
    {
        let first = SqliteAdapter::open(&path).unwrap();
        first.ensure_table(&schema()).await.unwrap();
        first
            .insert("posts", row(&[("title", json!("Hello"))]))
            .await
            .unwrap();

        // The second connection reads and caches the first schema.
        let second = SqliteAdapter::open(&path).unwrap();
        let found = second.find("posts", 1).await.unwrap().unwrap();
        assert_eq!(found.get("title"), Some(&json!("Hello")));

        // DDL through the first connection must invalidate the second's
        // memo; otherwise its cached column list hides the new `slug`.
        let mut extended = schema();
        extended.push(Column {
            name: "slug".into(),
            kind: ColumnType::Text,
            nullable: true,
            primary_key: false,
            limit: None,
        });
        first.ensure_table(&extended).await.unwrap();
        first
            .insert(
                "posts",
                row(&[("title", json!("Slugged")), ("slug", json!("hello"))]),
            )
            .await
            .unwrap();
        let found = second.find("posts", 2).await.unwrap().unwrap();
        assert_eq!(found.get("slug"), Some(&json!("hello")));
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
async fn a_cached_find_plan_is_rebuilt_after_drop_and_recreate() {
    let adapter = SqliteAdapter::memory().unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    adapter
        .insert("posts", row(&[("title", json!("Before"))]))
        .await
        .unwrap();
    assert_eq!(
        adapter
            .find("posts", 1)
            .await
            .unwrap()
            .unwrap()
            .get("title"),
        Some(&json!("Before"))
    );

    adapter.drop_table("posts").await.unwrap();
    adapter.ensure_table(&schema()).await.unwrap();
    adapter
        .insert("posts", row(&[("title", json!("After"))]))
        .await
        .unwrap();
    assert_eq!(
        adapter
            .find("posts", 1)
            .await
            .unwrap()
            .unwrap()
            .get("title"),
        Some(&json!("After"))
    );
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

    let either = Query {
        wheres: vec![Where::new("published", WhereOp::Eq, json!(true))],
        or_groups: vec![vec![Where::new("views", WhereOp::Lt, json!(2))]],
        orders: vec![Order {
            column: "id".to_string(),
            direction: Direction::Asc,
        }],
        ..Query::new()
    };
    let either_titles: Vec<String> = adapter
        .select("posts", &either)
        .await
        .unwrap()
        .iter()
        .map(|post| post.get("title").unwrap().as_str().unwrap().to_string())
        .collect();
    lines.push(format!("or {either_titles:?}"));

    let mut comments = TableSchema::new("comments");
    for (name, kind, primary_key) in [
        ("id", ColumnType::BigInt, true),
        ("post_id", ColumnType::BigInt, false),
        ("body", ColumnType::Text, false),
        // A column named like the parent's, to prove joined conditions are
        // qualified rather than left ambiguous.
        ("title", ColumnType::Text, false),
    ] {
        comments.push(Column {
            name: name.to_string(),
            kind,
            nullable: false,
            primary_key,
            limit: None,
        });
    }
    adapter.ensure_table(&comments).await.unwrap();
    for (post_id, body) in [(1, "one"), (1, "two"), (2, "three")] {
        adapter
            .insert(
                "comments",
                row(&[
                    ("post_id", json!(post_id)),
                    ("body", json!(body)),
                    ("title", json!("comment")),
                ]),
            )
            .await
            .unwrap();
    }
    let joined = Query {
        joins: vec![Join::new("comments", "id", "post_id")],
        orders: vec![Order {
            column: "id".to_string(),
            direction: Direction::Asc,
        }],
        ..Query::new()
    };
    lines.push(format!(
        "joined {} {}",
        adapter.select("posts", &joined).await.unwrap().len(),
        adapter.count("posts", &joined).await.unwrap()
    ));
    // `title` exists on both tables; the parent's value decides the filter.
    let ambiguous = Query {
        wheres: vec![Where::new("title", WhereOp::Eq, json!("Rust"))],
        joins: vec![Join::new("comments", "id", "post_id")],
        ..Query::new()
    };
    lines.push(format!(
        "ambiguous {}",
        adapter.select("posts", &ambiguous).await.unwrap().len()
    ));
    let missing = Query {
        joins: vec![Join::new("missing", "id", "post_id")],
        ..Query::new()
    };
    lines.push(format!(
        "missing join error {}",
        adapter.select("posts", &missing).await.is_err()
    ));
    // A missing parent table is empty, not an error, even with a join.
    lines.push(format!(
        "missing parent {}",
        adapter.select("nowhere", &joined).await.unwrap().len()
    ));
    let unknown = Query {
        joins: vec![Join::new("comments", "id", "nope")],
        ..Query::new()
    };
    lines.push(format!(
        "unknown join column error {}",
        adapter.select("posts", &unknown).await.is_err()
    ));
    let joined_like = Query {
        wheres: vec![Where::new("title", WhereOp::Like, json!("%u%"))],
        joins: vec![Join::new("comments", "id", "post_id")],
        ..Query::new()
    };
    lines.push(format!(
        "joined like {}",
        adapter.select("posts", &joined_like).await.unwrap().len()
    ));
    let joined_not_in = Query {
        wheres: vec![Where::new("title", WhereOp::NotIn, json!(["Rails"]))],
        joins: vec![Join::new("comments", "id", "post_id")],
        ..Query::new()
    };
    lines.push(format!(
        "joined not in {}",
        adapter.select("posts", &joined_not_in).await.unwrap().len()
    ));

    let index = Index {
        name: "index_posts_on_title".to_string(),
        columns: vec!["title".to_string()],
        unique: true,
    };
    adapter.create_index("posts", &index).await.unwrap();
    lines.push(format!(
        "indexes {:?}",
        adapter.indexes("posts").await.unwrap()
    ));
    let duplicate = adapter
        .insert("posts", row(&[("title", json!("Rust"))]))
        .await;
    lines.push(format!("duplicate rejected {}", duplicate.is_err()));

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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TypedPost {
    id: Option<i64>,
    title: String,
    body: Option<String>,
    published: Option<bool>,
    views: Option<i64>,
    metadata: Option<Json>,
}

static TYPED_ROWS: AtomicUsize = AtomicUsize::new(0);
static AFTER_FIND: AtomicBool = AtomicBool::new(false);

impl Model for TypedPost {
    const COLUMNS: &'static [&'static str] =
        &["id", "title", "body", "published", "views", "metadata"];

    fn table_name() -> String {
        "posts".to_string()
    }

    fn id(&self) -> Option<i64> {
        self.id
    }

    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }

    fn from_row(row: Json) -> crate::error::Result<Self> {
        serde_json::from_value(row).map_err(|error| Error::database(error.to_string()))
    }

    fn to_row(&self) -> crate::error::Result<Json> {
        serde_json::to_value(self).map_err(|error| Error::database(error.to_string()))
    }

    #[cfg(feature = "sqlite")]
    fn from_sql_row(row: &rusqlite::Row<'_>, schema: &TableSchema) -> crate::error::Result<Self> {
        TYPED_ROWS.fetch_add(1, Ordering::Relaxed);
        let index = |name: &str| {
            schema
                .columns
                .iter()
                .position(|column| column.name == name)
                .unwrap_or_else(|| panic!("missing column `{name}`"))
        };
        let sql = |error: rusqlite::Error| Error::database(error.to_string());
        let metadata = match row
            .get::<_, Option<String>>(index("metadata"))
            .map_err(sql)?
        {
            Some(text) => Some(
                serde_json::from_str(&text).map_err(|error| Error::database(error.to_string()))?,
            ),
            None => None,
        };
        Ok(TypedPost {
            id: Some(row.get(index("id")).map_err(sql)?),
            title: row.get(index("title")).map_err(sql)?,
            body: row.get(index("body")).map_err(sql)?,
            published: row.get(index("published")).map_err(sql)?,
            views: row.get(index("views")).map_err(sql)?,
            metadata,
        })
    }

    fn after_find(&mut self) -> crate::error::Result<()> {
        AFTER_FIND.store(true, Ordering::Relaxed);
        Ok(())
    }
}

#[tokio::test]
async fn typed_sqlite_find_and_where_decode_rows_and_run_hooks() {
    let db = Database::sqlite_memory().unwrap();
    db.adapter().ensure_table(&schema()).await.unwrap();
    db.adapter()
        .insert(
            "posts",
            row(&[
                ("title", json!("Typed")),
                ("body", json!("Body")),
                ("published", json!(true)),
                ("views", json!(3)),
                ("metadata", json!({"tags": ["rust"]})),
            ]),
        )
        .await
        .unwrap();
    db.adapter()
        .insert(
            "posts",
            row(&[("title", json!("Nulls")), ("published", json!(false))]),
        )
        .await
        .unwrap();

    TYPED_ROWS.store(0, Ordering::Relaxed);
    AFTER_FIND.store(false, Ordering::Relaxed);
    let found = TypedPost::find(&db, 1).await.unwrap();
    assert_eq!(found.title, "Typed");
    assert_eq!(found.body.as_deref(), Some("Body"));
    assert_eq!(found.published, Some(true));
    assert_eq!(found.metadata, Some(json!({"tags": ["rust"]})));
    assert!(AFTER_FIND.load(Ordering::Relaxed));

    let matching = TypedPost::where_eq(&db, "published", true).await.unwrap();
    assert_eq!(matching.len(), 1);
    assert_eq!(matching[0].views, Some(3));
    assert!(TYPED_ROWS.load(Ordering::Relaxed) >= 2);

    let nulls = TypedPost::where_eq(&db, "published", false).await.unwrap();
    assert_eq!(nulls.len(), 1);
    assert_eq!(nulls[0].body, None);
    assert_eq!(nulls[0].metadata, None);

    let last = TypedPost::query(&db).last().await.unwrap().unwrap();
    assert_eq!(last.id, Some(2));
    assert!(TypedPost::find_optional(&db, 99).await.unwrap().is_none());
    assert!(TypedPost::find(&db, 99).await.is_err());

    // A handle built from the trait object cannot expose the concrete SQLite
    // adapter, so the same query keeps the JSON path and still works.
    let boxed = Database::with_adapter(Arc::new(SqliteAdapter::memory().unwrap()));
    boxed.adapter().ensure_table(&schema()).await.unwrap();
    boxed
        .adapter()
        .insert("posts", row(&[("title", json!("Boxed"))]))
        .await
        .unwrap();
    let boxed_found = TypedPost::find(&boxed, 1).await.unwrap();
    assert_eq!(boxed_found.title, "Boxed");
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
