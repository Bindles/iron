#![cfg(all(feature = "mysql", feature = "sqlite"))]

//! The adapter contract against a real MySQL or MariaDB server.
//!
//! This test is ignored by default because it needs a live database. It runs
//! the same query script against memory, the JSON file, SQLite and MySQL and
//! requires the same answers, which is stage 2's exit test:
//!
//! ```text
//! IRON_MYSQL_URL=mysql://root:root@127.0.0.1:3306/iron_test \
//!     cargo test -p iron-orm --test mysql --features mysql,sqlite -- --ignored --nocapture
//! ```
//!
//! Point `IRON_MYSQL_URL` at a throwaway database: the test drops the tables
//! it uses, and refuses to run if the database holds any other table.

use iron_orm::adapter::{
    Adapter, Column, ColumnType, Direction, Index, Join, Order, Query, TableSchema, Where, WhereOp,
};
use iron_orm::file::FileAdapter;
use iron_orm::memory::MemoryAdapter;
use iron_orm::mysql::MysqlAdapter;
use iron_orm::sqlite::SqliteAdapter;
use iron_orm::{Database, Migration, Migrator, Schema};
use mysql_async::prelude::Queryable;
use serde_json::{json, Map as JsonMap, Value as Json};

/// The `posts` table every adapter is asked to store.
fn schema() -> TableSchema {
    let mut schema = TableSchema::new("posts");
    schema.push(Column {
        name: "id".into(),
        kind: ColumnType::BigInt,
        nullable: false,
        primary_key: true,
        limit: None,
    });
    schema.push(Column {
        name: "title".into(),
        kind: ColumnType::Text,
        nullable: false,
        primary_key: false,
        limit: Some(140),
    });
    schema.push(Column {
        name: "body".into(),
        kind: ColumnType::Text,
        nullable: true,
        primary_key: false,
        limit: None,
    });
    schema.push(Column {
        name: "published".into(),
        kind: ColumnType::Boolean,
        nullable: true,
        primary_key: false,
        limit: None,
    });
    schema.push(Column {
        name: "views".into(),
        kind: ColumnType::Integer,
        nullable: true,
        primary_key: false,
        limit: None,
    });
    schema.push(Column {
        name: "metadata".into(),
        kind: ColumnType::Json,
        nullable: true,
        primary_key: false,
        limit: None,
    });
    schema
}

fn row(pairs: &[(&str, Json)]) -> JsonMap<String, Json> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect()
}

/// One script, run against every adapter; the lines are the answers.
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

    // A NULL in a list must not turn `NOT IN` into unknown: every adapter
    // excludes the listed values and ignores the null entry.
    let in_null = Query {
        wheres: vec![Where::new("title", WhereOp::In, json!(["Rust", null]))],
        orders: vec![Order {
            column: "id".to_string(),
            direction: Direction::Asc,
        }],
        ..Query::new()
    };
    let in_titles: Vec<String> = adapter
        .select("posts", &in_null)
        .await
        .unwrap()
        .iter()
        .map(|post| post.get("title").unwrap().as_str().unwrap().to_string())
        .collect();
    lines.push(format!("in null {in_titles:?}"));
    let not_in_null = Query {
        wheres: vec![Where::new("title", WhereOp::NotIn, json!(["Rails", null]))],
        orders: vec![Order {
            column: "id".to_string(),
            direction: Direction::Asc,
        }],
        ..Query::new()
    };
    let not_in_titles: Vec<String> = adapter
        .select("posts", &not_in_null)
        .await
        .unwrap()
        .iter()
        .map(|post| post.get("title").unwrap().as_str().unwrap().to_string())
        .collect();
    lines.push(format!("not in null {not_in_titles:?}"));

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

    // One statement on every adapter, the same rows and count. `update_all`
    // reaches this method only when the query has no limit or offset.
    // A base clause AND an OR group: the placeholder order of two SET
    // columns, a comparison and a group must agree on every renderer.
    let bulk = Query {
        wheres: vec![Where::new("views", WhereOp::Gt, json!(0))],
        and_or_groups: vec![vec![
            Where::new("title", WhereOp::Eq, json!("Rust")),
            Where::new("title", WhereOp::Eq, json!("Both")),
        ]],
        ..Query::new()
    };
    lines.push(format!(
        "bulk updated {}",
        adapter
            .update_where("posts", &bulk, row(&[("views", json!(9))]))
            .await
            .unwrap()
    ));
    let after = adapter
        .select(
            "posts",
            &Query {
                orders: vec![Order {
                    column: "id".to_string(),
                    direction: Direction::Asc,
                }],
                ..Query::new()
            },
        )
        .await
        .unwrap();
    lines.push(format!(
        "bulk views {:?}",
        after
            .iter()
            .map(|post| (
                post.get("title").unwrap().as_str().unwrap().to_string(),
                post.get("views").unwrap().as_i64().unwrap()
            ))
            .collect::<Vec<_>>()
    ));
    // An empty change set writes nothing and reports no rows.
    lines.push(format!(
        "bulk empty {}",
        adapter
            .update_where("posts", &Query::new(), JsonMap::new())
            .await
            .unwrap()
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
#[ignore = "needs a live MySQL at IRON_MYSQL_URL"]
async fn every_adapter_agrees_on_the_query_script() {
    let url =
        std::env::var("IRON_MYSQL_URL").expect("IRON_MYSQL_URL must name a live MySQL database");
    let mysql = MysqlAdapter::connect(&url).await.expect("connect to MySQL");
    // A shared database keeps its tables between runs; the script expects
    // exactly the tables it creates. Drop the tables it uses, and refuse to
    // touch a database that holds anything else, because this test empties
    // tables and must only ever point at a disposable one.
    for table in [
        "posts",
        "comments",
        "widgets",
        "legacy_times",
        "_iron_migrations",
    ] {
        mysql.drop_table(table).await.unwrap();
    }
    let unrelated = mysql.tables().await.unwrap();
    assert!(
        unrelated.is_empty(),
        "IRON_MYSQL_URL must name a disposable database; found unrelated tables {unrelated:?}"
    );

    let memory = MemoryAdapter::new();
    let sqlite = SqliteAdapter::memory().unwrap();
    let file_path =
        std::env::temp_dir().join(format!("iron-mysql-contract-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&file_path);
    let file = FileAdapter::open(&file_path).unwrap();
    let expected = exercise(&memory).await;
    let sqlite_lines = exercise(&sqlite).await;
    assert_eq!(expected, sqlite_lines, "memory and SQLite disagree");
    let file_lines = exercise(&file).await;
    assert_eq!(expected, file_lines, "memory and the JSON file disagree");
    let _ = std::fs::remove_file(&file_path);
    let mysql_lines = exercise(&mysql).await;
    assert_eq!(
        expected, mysql_lines,
        "MySQL disagrees with the local adapters\nmemory: {expected:#?}\nmysql: {mysql_lines:#?}"
    );

    // The parity script cannot see a schema round-trip or the sequence a
    // restore leaves behind, so those are checked here, on the same server.
    check_types_limits_and_restore(&mysql).await;
    check_update_order_and_paging(&mysql).await;
    check_alter_and_migrations(&mysql, &url).await;

    // The framework's snapshot transaction is built on `restore_rows`, so
    // prove that path too: a failed transaction leaves no row behind.
    let db = Database::mysql(&url).await.unwrap();
    db.adapter().ensure_table(&schema()).await.unwrap();
    let outcome: iron_orm::Result<()> = db
        .transaction(|db| async move {
            db.adapter()
                .insert("posts", row(&[("title", json!("rolled back"))]))
                .await?;
            Err(iron_orm::Error::database("stop"))
        })
        .await;
    assert!(outcome.is_err(), "the transaction must report its failure");
    assert_eq!(
        db.adapter().count("posts", &Query::new()).await.unwrap(),
        0,
        "a failed transaction must leave no row behind"
    );
    db.adapter().drop_table("posts").await.unwrap();
    mysql.drop_table("comments").await.unwrap();
}

/// NULL ordering, paging without a limit, update and delete, compared to the
/// in-memory adapter.
async fn check_update_order_and_paging(mysql: &MysqlAdapter) {
    async fn lines(adapter: &dyn Adapter) -> Vec<String> {
        adapter.drop_table("posts").await.unwrap();
        adapter.ensure_table(&schema()).await.unwrap();
        for (title, views) in [("null", Json::Null), ("one", json!(1)), ("two", json!(2))] {
            adapter
                .insert("posts", row(&[("title", json!(title)), ("views", views)]))
                .await
                .unwrap();
        }

        let mut lines = Vec::new();
        for (label, direction) in [("asc", Direction::Asc), ("desc", Direction::Desc)] {
            let query = Query {
                orders: vec![Order {
                    column: "views".to_string(),
                    direction,
                }],
                ..Query::new()
            };
            let titles: Vec<String> = adapter
                .select("posts", &query)
                .await
                .unwrap()
                .iter()
                .map(|post| post.get("title").unwrap().as_str().unwrap().to_string())
                .collect();
            lines.push(format!("{label} {titles:?}"));
        }

        let page = Query {
            orders: vec![Order {
                column: "views".to_string(),
                direction: Direction::Asc,
            }],
            limit: Some(1),
            offset: Some(1),
            ..Query::new()
        };
        let titles: Vec<String> = adapter
            .select("posts", &page)
            .await
            .unwrap()
            .iter()
            .map(|post| post.get("title").unwrap().as_str().unwrap().to_string())
            .collect();
        lines.push(format!("page {titles:?}"));

        let offset_only = Query {
            orders: vec![Order {
                column: "views".to_string(),
                direction: Direction::Asc,
            }],
            offset: Some(1),
            ..Query::new()
        };
        let titles: Vec<String> = adapter
            .select("posts", &offset_only)
            .await
            .unwrap()
            .iter()
            .map(|post| post.get("title").unwrap().as_str().unwrap().to_string())
            .collect();
        lines.push(format!("offset {titles:?}"));

        // A list containing NULL must still exclude every listed value, and
        // the NULL itself must not turn the whole predicate into unknown.
        let not_in_null = Query {
            wheres: vec![Where::new("title", WhereOp::NotIn, json!(["one", null]))],
            orders: vec![Order {
                column: "views".to_string(),
                direction: Direction::Asc,
            }],
            ..Query::new()
        };
        let titles: Vec<String> = adapter
            .select("posts", &not_in_null)
            .await
            .unwrap()
            .iter()
            .map(|post| post.get("title").unwrap().as_str().unwrap().to_string())
            .collect();
        lines.push(format!("not in null {titles:?}"));

        let updated = adapter
            .update("posts", 1, row(&[("title", json!("edited"))]))
            .await
            .unwrap();
        lines.push(format!("updated {}", updated.get("title").unwrap()));
        adapter
            .update("posts", 1, row(&[("title", json!("edited"))]))
            .await
            .unwrap();
        lines.push("same value ok".to_string());
        lines.push(format!(
            "missing update error {}",
            adapter
                .update("posts", 99, row(&[("title", json!("x"))]))
                .await
                .is_err()
        ));
        // A no-op bulk update reports the matched row. MySQL asks the server
        // for found rows, not only rows whose values changed.
        lines.push(format!(
            "bulk no-op {}",
            adapter
                .update_where(
                    "posts",
                    &Query {
                        wheres: vec![Where::new("views", WhereOp::Eq, json!(1))],
                        ..Query::new()
                    },
                    row(&[("views", json!(1))]),
                )
                .await
                .unwrap()
        ));
        lines.push(format!(
            "delete {}",
            adapter.delete("posts", 3).await.unwrap()
        ));
        lines.push(format!(
            "delete again {}",
            adapter.delete("posts", 3).await.unwrap()
        ));
        lines.push(format!(
            "delete null {}",
            adapter
                .delete_where(
                    "posts",
                    &Query {
                        wheres: vec![Where::new("views", WhereOp::IsNull, Json::Null)],
                        ..Query::new()
                    },
                )
                .await
                .unwrap()
        ));
        lines
    }

    let memory = MemoryAdapter::new();
    let expected = lines(&memory).await;
    let actual = lines(mysql).await;
    assert_eq!(
        expected, actual,
        "MySQL paging/update/delete disagree with memory\nmemory: {expected:#?}\nmysql: {actual:#?}"
    );
}

/// `ensure_table`'s `ALTER TABLE` path and a real `Migrator` run, neither of
/// which the parity script exercises.
async fn check_alter_and_migrations(mysql: &MysqlAdapter, url: &str) {
    mysql.drop_table("posts").await.unwrap();
    mysql.ensure_table(&schema()).await.unwrap();
    mysql
        .insert("posts", row(&[("title", json!("before alter"))]))
        .await
        .unwrap();

    // A nullable column added to an existing table goes through ALTER TABLE,
    // and the schema read back must include it.
    let mut extended = schema();
    extended.push(Column {
        name: "slug".into(),
        kind: ColumnType::Text,
        nullable: true,
        primary_key: false,
        limit: None,
    });
    mysql.ensure_table(&extended).await.unwrap();
    assert!(
        mysql
            .schema("posts")
            .await
            .unwrap()
            .unwrap()
            .has_column("slug"),
        "ALTER TABLE ADD COLUMN must round-trip through schema()"
    );
    // The pre-existing row must survive the ALTER, with a null new column:
    // a drop-and-recreate implementation would fail here.
    let before = mysql.find("posts", 1).await.unwrap().unwrap();
    assert_eq!(before.get("title"), Some(&json!("before alter")));
    assert_eq!(before.get("slug"), Some(&Json::Null));
    mysql
        .insert(
            "posts",
            row(&[("title", json!("with slug")), ("slug", json!("with-slug"))]),
        )
        .await
        .unwrap();
    let found = mysql.find("posts", 2).await.unwrap().unwrap();
    assert_eq!(found.get("slug"), Some(&json!("with-slug")));

    // A unique index must survive a failed snapshot transaction on the network
    // adapter too, not only on memory and SQLite.
    mysql
        .create_index(
            "posts",
            &Index {
                name: "index_posts_on_slug".to_string(),
                columns: vec!["slug".to_string()],
                unique: true,
            },
        )
        .await
        .unwrap();
    let txdb = Database::mysql(url).await.unwrap();
    let rolled_back = txdb
        .transaction(|db| async move {
            db.adapter()
                .insert(
                    "posts",
                    row(&[("title", json!("duplicate")), ("slug", json!("with-slug"))]),
                )
                .await?;
            Err::<(), _>(iron_orm::Error::database("rollback"))
        })
        .await;
    assert!(rolled_back.is_err());
    assert!(
        mysql
            .indexes("posts")
            .await
            .unwrap()
            .iter()
            .any(|index| index.name == "index_posts_on_slug" && index.unique),
        "a failed transaction must restore the unique index"
    );
    let duplicate = mysql
        .insert(
            "posts",
            row(&[("title", json!("duplicate")), ("slug", json!("with-slug"))]),
        )
        .await;
    assert!(
        duplicate.is_err(),
        "the unique index must still be enforced after a rollback"
    );

    // A real migration run and rollback on the network database, not only on
    // the local adapters.
    let db = Database::mysql(url).await.unwrap();
    let migrations = vec![Migration::reversible(
        "20261206000001",
        "create_widgets",
        |schema: &mut Schema| {
            schema.create_table("widgets", |table| {
                table.string("name", 80);
            });
        },
        |schema: &mut Schema| {
            schema.drop_table("widgets");
        },
    )];
    let applied = db.migrate(&migrations).await.unwrap();
    assert_eq!(applied, vec!["20261206000001".to_string()]);
    assert!(db.tables().await.unwrap().contains(&"widgets".to_string()));

    let rolled_back = Migrator::new(migrations.clone())
        .rollback(&db, 1)
        .await
        .unwrap();
    assert_eq!(rolled_back, vec!["20261206000001".to_string()]);
    assert!(!db.tables().await.unwrap().contains(&"widgets".to_string()));

    mysql.drop_table("posts").await.unwrap();
    mysql.drop_table("widgets").await.unwrap();
    mysql.drop_table("_iron_migrations").await.unwrap();
}

async fn check_types_limits_and_restore(mysql: &MysqlAdapter) {
    mysql.drop_table("posts").await.unwrap();
    mysql.ensure_table(&schema()).await.unwrap();

    let stored = mysql.schema("posts").await.unwrap().unwrap();
    assert_eq!(
        stored.column("title").unwrap().limit,
        Some(140),
        "VARCHAR(140) round-trips its limit"
    );
    assert_eq!(
        stored.column("published").unwrap().kind,
        ColumnType::Boolean
    );
    assert_eq!(stored.column("views").unwrap().kind, ColumnType::Integer);
    assert_eq!(stored.column("metadata").unwrap().kind, ColumnType::Json);
    assert!(stored.column("id").unwrap().primary_key);

    mysql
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
    let found = mysql.find("posts", 1).await.unwrap().unwrap();
    assert_eq!(found.get("published"), Some(&json!(true)));
    assert_eq!(found.get("views"), Some(&json!(7)));
    assert_eq!(
        found.get("metadata"),
        Some(&json!({"tags": ["rust"], "draft": false}))
    );
    assert_eq!(found.get("body"), Some(&json!(null)));

    // A value is a bound parameter, not SQL text: a hostile title stays a
    // title and the table survives.
    let hostile = mysql
        .insert("posts", row(&[("title", json!("'; DROP TABLE posts; --"))]))
        .await
        .unwrap();
    let hostile_id = hostile.get("id").unwrap().as_i64().unwrap();
    let hostile_found = mysql.find("posts", hostile_id).await.unwrap().unwrap();
    assert_eq!(
        hostile_found.get("title"),
        Some(&json!("'; DROP TABLE posts; --"))
    );
    assert!(mysql.tables().await.unwrap().contains(&"posts".to_string()));
    mysql.delete("posts", hostile_id).await.unwrap();

    // A string in a JSON column is still a string to LIKE; the adapter checks
    // JSON_TYPE before it extracts.
    let string_json = mysql
        .insert(
            "posts",
            row(&[
                ("title", json!("JSON string")),
                ("metadata", json!("needle")),
            ]),
        )
        .await
        .unwrap();
    let string_id = string_json.get("id").unwrap().as_i64().unwrap();
    let query = Query {
        wheres: vec![Where::new("metadata", WhereOp::Like, json!("%needle%"))],
        ..Query::new()
    };
    let matched = mysql.select("posts", &query).await.unwrap();
    assert_eq!(matched.len(), 1, "LIKE must match a JSON string");
    assert_eq!(matched[0].get("title"), Some(&json!("JSON string")));

    // A structure that contains the same text is not a string match. Without
    // the JSON_TYPE guard a plain LIKE would match its serialized form too.
    let object = mysql
        .insert(
            "posts",
            row(&[
                ("title", json!("JSON object")),
                ("metadata", json!({"needle": true})),
            ]),
        )
        .await
        .unwrap();
    let object_id = object.get("id").unwrap().as_i64().unwrap();
    let still = mysql.select("posts", &query).await.unwrap();
    assert_eq!(still.len(), 1, "LIKE must not match a JSON object");
    assert_eq!(still[0].get("title"), Some(&json!("JSON string")));
    mysql.delete("posts", object_id).await.unwrap();
    mysql.delete("posts", string_id).await.unwrap();

    let error = mysql
        .insert("posts", row(&[("title", json!("x".repeat(141)))]))
        .await
        .unwrap_err();
    assert!(error.message().contains("limited to 140"));

    // A restore keeps explicit ids and moves AUTO_INCREMENT past them, so the
    // next insert is 2 rather than a collision.
    let snapshot = mysql.select("posts", &Query::new()).await.unwrap();
    mysql.restore_rows("posts", snapshot).await.unwrap();
    let next = mysql
        .insert("posts", row(&[("title", json!("After"))]))
        .await
        .unwrap();
    assert_eq!(next.get("id"), Some(&json!(2)));

    // An empty restore has no MAX(id) to read; it must restart the sequence
    // rather than panic on the NULL.
    mysql.restore_rows("posts", Vec::new()).await.unwrap();
    let first = mysql
        .insert("posts", row(&[("title", json!("First"))]))
        .await
        .unwrap();
    assert_eq!(first.get("id"), Some(&json!(1)));

    mysql.drop_table("posts").await.unwrap();

    // A pre-existing DATETIME column is read through CAST(... AS CHAR), so an
    // application can keep a real calendar type in an existing schema.
    {
        let mut conn = mysql.connection().await;
        conn.query_drop("DROP TABLE IF EXISTS legacy_times")
            .await
            .unwrap();
        conn.query_drop(
            "CREATE TABLE legacy_times (\
             id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY, \
             happened DATETIME NOT NULL) ENGINE=InnoDB",
        )
        .await
        .unwrap();
        conn.query_drop("INSERT INTO legacy_times (happened) VALUES ('2026-12-06 12:34:56')")
            .await
            .unwrap();
    }
    let legacy = mysql.find("legacy_times", 1).await.unwrap().unwrap();
    assert_eq!(
        legacy.get("happened"),
        Some(&json!("2026-12-06 12:34:56")),
        "a DATETIME column must read back as its text form"
    );
    mysql.drop_table("legacy_times").await.unwrap();
}
