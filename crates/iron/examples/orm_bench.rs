//! The iron side of the ORM scorecard benchmark.
//!
//! Every scenario here has the same name, data shape and operation count as
//! `conformance/orm/rails_bench.rb`, so the scorer can divide the two
//! throughputs. Run it against a release build:
//!
//! ```text
//! cargo run --release -p iron-framework --example orm_bench -- --out conformance/orm/iron.json
//! ```
//!
//! Seed time is not measured. One small warm-up run fills the statement and
//! page caches before the timed scenarios, which are timed with
//! `std::time::Instant`.

use std::collections::BTreeMap;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map as JsonMap, Value as Json};

use iron::orm::{Column, ColumnType, Database, Index, Model, TableSchema, Tracked};

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
struct Post {
    id: Option<i64>,
    title: String,
    body: String,
    published: bool,
    views: i64,
    author_id: Option<i64>,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
struct Comment {
    id: Option<i64>,
    post_id: i64,
    body: String,
    created_at: String,
    updated_at: String,
}

#[derive(Serialize)]
struct Scenario {
    ops: u64,
    seconds: f64,
}

#[derive(Serialize)]
struct Report {
    runtime: String,
    sqlite: String,
    platform: String,
    measured_at: String,
    scenarios: BTreeMap<String, Scenario>,
}

macro_rules! measure {
    ($results:expr, $name:expr, $ops:expr, $body:block) => {{
        let started = Instant::now();
        let outcome: iron::Result<()> = async {
            $body
            Ok(())
        }
        .await;
        outcome?;
        let seconds = started.elapsed().as_secs_f64();
        eprintln!(
            "  {:<20} {:>8} ops {:>8.1} ms",
            $name,
            $ops,
            seconds * 1000.0
        );
        $results.insert(
            $name.to_string(),
            Scenario {
                ops: $ops as u64,
                seconds,
            },
        );
    }};
}

fn column(name: &str, kind: ColumnType, nullable: bool, primary_key: bool) -> Column {
    Column {
        name: name.to_string(),
        kind,
        nullable,
        primary_key,
        limit: None,
    }
}

fn table(name: &str, columns: Vec<Column>) -> TableSchema {
    TableSchema {
        name: name.to_string(),
        columns,
    }
}

fn post_row(id: i64, _now: &str) -> JsonMap<String, Json> {
    json!({
        "id": id,
        "title": format!("Post {id}"),
        "body": format!("Body for post {id}"),
        "published": id % 2 == 1,
        "views": id % 97,
        "author_id": (id % 50) + 1,
        "created_at": format!("2026-12-12T00:00:00.{id:06}Z"),
        "updated_at": format!("2026-12-12T00:00:00.{id:06}Z"),
    })
    .as_object()
    .expect("object")
    .clone()
}

fn comment_row(id: i64, now: &str) -> JsonMap<String, Json> {
    json!({
        "id": id,
        "post_id": (id % 10_000) + 1,
        "body": format!("Comment {id}"),
        "created_at": now,
        "updated_at": now,
    })
    .as_object()
    .expect("object")
    .clone()
}

fn next_id(state: &mut u64, modulus: i64) -> i64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    ((*state >> 33) as i64 % modulus) + 1
}

#[tokio::main]
async fn main() -> iron::Result<()> {
    let mut out = "conformance/orm/iron.json".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--out" => out = args.next().expect("--out needs a path"),
            other => panic!("unknown argument: {other}"),
        }
    }

    let path = std::env::temp_dir().join(format!("iron-orm-bench-{}.sqlite3", std::process::id()));
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    let db = Database::sqlite(&path)?;

    db.adapter()
        .ensure_table(&table(
            "authors",
            vec![
                column("id", ColumnType::BigInt, false, true),
                column("name", ColumnType::Text, false, false),
            ],
        ))
        .await?;
    db.adapter()
        .ensure_table(&table(
            "posts",
            vec![
                column("id", ColumnType::BigInt, false, true),
                column("title", ColumnType::Text, false, false),
                column("body", ColumnType::Text, false, false),
                column("published", ColumnType::Boolean, false, false),
                column("views", ColumnType::Integer, false, false),
                column("author_id", ColumnType::BigInt, true, false),
                column("created_at", ColumnType::Text, false, false),
                column("updated_at", ColumnType::Text, false, false),
            ],
        ))
        .await?;
    db.adapter()
        .ensure_table(&table(
            "comments",
            vec![
                column("id", ColumnType::BigInt, false, true),
                column("post_id", ColumnType::BigInt, false, false),
                column("body", ColumnType::Text, false, false),
                column("created_at", ColumnType::Text, false, false),
                column("updated_at", ColumnType::Text, false, false),
            ],
        ))
        .await?;
    for (name, columns) in [
        ("index_posts_on_published", vec!["published"]),
        ("index_posts_on_author_id", vec!["author_id"]),
        ("index_posts_on_created_at", vec!["created_at"]),
        (
            "index_posts_on_published_and_created_at",
            vec!["published", "created_at"],
        ),
        ("index_comments_on_post_id", vec!["post_id"]),
    ] {
        let table = if name.contains("comments") {
            "comments"
        } else {
            "posts"
        };
        db.adapter()
            .create_index(
                table,
                &Index {
                    name: name.to_string(),
                    columns: columns.into_iter().map(str::to_string).collect(),
                    unique: false,
                },
            )
            .await?;
    }

    let now = "2026-12-12T00:00:00Z".to_string();
    let posts: Vec<JsonMap<String, Json>> = (1..=10_000).map(|id| post_row(id, &now)).collect();
    for chunk in posts.chunks(1_000) {
        Post::query(&db).insert_all(chunk.to_vec()).await?;
    }
    let comments: Vec<JsonMap<String, Json>> =
        (1..=20_000).map(|id| comment_row(id, &now)).collect();
    for chunk in comments.chunks(1_000) {
        Comment::query(&db).insert_all(chunk.to_vec()).await?;
    }

    // Warm the statement cache and the page cache, and leave the row counts
    // where the seed put them.
    warm_up(&db, &now).await?;

    let mut results = BTreeMap::new();
    let mut rng = 42u64;

    measure!(results, "find_by_id", 20_000, {
        for _ in 0..20_000 {
            let id = next_id(&mut rng, 10_000);
            let post = Post::find(&db, id).await?;
            std::hint::black_box(post);
        }
    });

    measure!(results, "where_limit", 2_000, {
        for _ in 0..2_000 {
            let posts = Post::query(&db)
                .where_eq("published", true)
                .order_desc("created_at")
                .limit(20)
                .all()
                .await?;
            std::hint::black_box(posts);
        }
    });

    measure!(results, "count", 5_000, {
        for _ in 0..5_000 {
            let count = Post::query(&db).where_eq("published", true).count().await?;
            std::hint::black_box(count);
        }
    });

    measure!(results, "pluck", 300, {
        for _ in 0..300 {
            let rows = Post::query(&db)
                .where_eq("published", true)
                .order_asc("id")
                .limit(100)
                .pluck_many(&["id", "title"])
                .await?;
            std::hint::black_box(rows.len());
        }
    });

    measure!(results, "preload", 300, {
        for _ in 0..300 {
            let posts = Post::query(&db).order_asc("id").limit(20).all().await?;
            let ids: Vec<i64> = posts.iter().filter_map(|post| post.id).collect();
            let comments = db.preload::<Comment>("post_id", &ids).await?;
            let total: usize = comments.values().map(Vec::len).sum();
            std::hint::black_box(total);
        }
    });

    let rows_in_posts = Post::count(&db).await?;
    measure!(results, "find_each", 3 * rows_in_posts, {
        for _ in 0..3 {
            let mut seen = 0u64;
            Post::query(&db)
                .find_each(1_000, |_post| {
                    seen += 1;
                    Ok(())
                })
                .await?;
            assert_eq!(seen, rows_in_posts, "find_each saw {seen}");
        }
    });

    measure!(results, "where_in", 1_000, {
        for _ in 0..1_000 {
            let ids: Vec<i64> = (0..50).map(|_| next_id(&mut rng, 10_000)).collect();
            let posts = Post::query(&db).where_in("id", ids).all().await?;
            std::hint::black_box(posts);
        }
    });

    measure!(results, "exists", 5_000, {
        for _ in 0..5_000 {
            let id = next_id(&mut rng, 10_000);
            let exists = Post::query(&db).where_eq("id", id).exists().await?;
            std::hint::black_box(exists);
        }
    });

    measure!(results, "sum", 1_000, {
        for _ in 0..1_000 {
            let total = Post::query(&db).sum("views").await?;
            std::hint::black_box(total);
        }
    });

    // Insert: time only the creates; the cleanup is outside the measured run.
    let mut inserted_ids = Vec::with_capacity(1_000);
    let started = Instant::now();
    for index in 0..1_000 {
        let mut post = Post {
            id: None,
            title: format!("inserted {index}"),
            body: "body".to_string(),
            published: false,
            views: 0,
            author_id: Some(1),
            created_at: String::new(),
            updated_at: String::new(),
        };
        post.save(&db).await?;
        inserted_ids.push(post.id.expect("assigned id"));
    }
    let seconds = started.elapsed().as_secs_f64();
    eprintln!(
        "  {:<20} {:>8} ops {:>8.1} ms",
        "insert",
        1_000,
        seconds * 1000.0
    );
    results.insert(
        "insert".to_string(),
        Scenario {
            ops: 1_000,
            seconds,
        },
    );
    Post::query(&db)
        .where_in("id", inserted_ids)
        .delete_all()
        .await?;

    // Rails saves only the changed attributes. The tracked model is iron's
    // equivalent, so the update scenario measures the same work.
    let mut loaded: Vec<Tracked<Post>> = Post::query(&db)
        .order_asc("id")
        .limit(1_000)
        .all()
        .await?
        .into_iter()
        .map(Tracked::new)
        .collect::<iron::Result<Vec<_>>>()?;
    measure!(results, "update", loaded.len() as u64, {
        for post in &mut loaded {
            post.model_mut().views += 1;
            post.save(&db).await?;
        }
    });
    let loaded_ids: Vec<i64> = loaded.iter().filter_map(|post| post.model().id).collect();
    let mut reset = JsonMap::new();
    reset.insert("views".to_string(), json!(0));
    Post::query(&db)
        .where_in("id", loaded_ids)
        .update_all(reset)
        .await?;

    let mut doomed = Post::query(&db)
        .order_asc("id")
        .offset(2_000)
        .limit(1_000)
        .all()
        .await?;
    measure!(results, "destroy", doomed.len() as u64, {
        for post in &mut doomed {
            post.destroy(&db).await?;
        }
    });
    drop(doomed);

    measure!(results, "transaction_insert", 3_000, {
        db.transaction(|db| async move {
            for index in 0..3_000 {
                let post = Post {
                    id: None,
                    title: format!("tx {index}"),
                    body: "body".to_string(),
                    published: false,
                    views: 0,
                    author_id: Some(2),
                    created_at: String::new(),
                    updated_at: String::new(),
                };
                post.create(&db).await?;
            }
            Ok(())
        })
        .await?;
    });

    measure!(results, "bulk_insert", 10_000, {
        for batch in 0..10 {
            let rows: Vec<JsonMap<String, Json>> = (0..1_000)
                .map(|index| {
                    json!({
                        "title": format!("bulk {batch}-{index}"),
                        "body": "body",
                        "published": false,
                        "views": 0,
                        "author_id": 3,
                        "created_at": now,
                        "updated_at": now,
                    })
                    .as_object()
                    .expect("object")
                    .clone()
                })
                .collect();
            Post::query(&db).insert_all(rows).await?;
        }
    });

    measure!(results, "upsert_all", 10_000, {
        for batch in 0..10 {
            let rows: Vec<JsonMap<String, Json>> = (0..1_000)
                .map(|index| {
                    let id = batch * 1_000 + index + 1;
                    json!({
                        "id": id,
                        "title": format!("upserted {id}"),
                        "body": "body",
                        "published": false,
                        "views": id % 13,
                        "author_id": 4,
                        "created_at": now,
                        "updated_at": now,
                    })
                    .as_object()
                    .expect("object")
                    .clone()
                })
                .collect();
            Post::query(&db).upsert_all(rows).await?;
        }
    });

    measure!(results, "update_all", 300, {
        for _ in 0..300 {
            let mut views = JsonMap::new();
            views.insert("views".to_string(), json!(0));
            let updated = Post::query(&db)
                .where_eq("author_id", 5)
                .update_all(views)
                .await?;
            std::hint::black_box(updated);
        }
    });

    // Seed the rows to delete before the clock starts, then delete them all in
    // one statement. The Rails script uses the same shape.
    let delete_rows: Vec<JsonMap<String, Json>> = (0..10_000)
        .map(|index| {
            json!({
                "title": format!("delete {index}"),
                "body": "body",
                "published": false,
                "views": 0,
                "author_id": 9,
                "created_at": now,
                "updated_at": now,
            })
            .as_object()
            .expect("object")
            .clone()
        })
        .collect();
    for chunk in delete_rows.chunks(1_000) {
        Post::query(&db).insert_all(chunk.to_vec()).await?;
    }
    measure!(results, "delete_all", 10_000, {
        let removed = Post::query(&db)
            .where_eq("author_id", 9)
            .delete_all()
            .await?;
        assert_eq!(removed, 10_000, "delete_all removed {removed}");
    });

    let report = Report {
        runtime: format!("iron {} / rustc release", env!("CARGO_PKG_VERSION")),
        sqlite: rusqlite::version().to_string(),
        platform: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        measured_at: iron::time::now_rfc3339(),
        scenarios: results,
    };
    std::fs::write(&out, serde_json::to_string_pretty(&report).expect("json"))
        .expect("write report");
    println!("wrote {out}");

    drop(db);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    Ok(())
}

async fn warm_up(db: &Database, now: &str) -> iron::Result<()> {
    Post::find(db, 1).await?;
    Post::query(db)
        .where_eq("published", true)
        .order_desc("created_at")
        .limit(20)
        .all()
        .await?;
    Post::query(db)
        .where_eq("published", true)
        .limit(20)
        .pluck_many(&["id", "title"])
        .await?;
    let ids: Vec<i64> = Post::query(db)
        .order_asc("id")
        .limit(5)
        .all()
        .await?
        .iter()
        .filter_map(|post| post.id)
        .collect();
    db.preload::<Comment>("post_id", &ids).await?;
    Post::query(db)
        .where_in("id", [1_i64, 2, 3])
        .count()
        .await?;
    Post::query(db).sum("views").await?;

    let mut post = Post {
        id: None,
        title: "warm".to_string(),
        body: "warm".to_string(),
        published: false,
        views: 0,
        author_id: Some(1),
        created_at: String::new(),
        updated_at: String::new(),
    };
    post.save(db).await?;
    post.touch(db).await?;
    post.update_columns(db, vec![("views", json!(1))]).await?;
    post.destroy(db).await?;

    let rows = vec![json!({
        "title": "warm bulk",
        "body": "warm",
        "published": false,
        "views": 0,
        "author_id": 1,
        "created_at": now,
        "updated_at": now,
    })
    .as_object()
    .expect("object")
    .clone()];
    Post::query(db).insert_all(rows).await?;
    let upsert = vec![json!({
        "id": 1,
        "title": "warm upsert",
        "body": "warm",
        "published": false,
        "views": 2,
        "author_id": 1,
        "created_at": now,
        "updated_at": now,
    })
    .as_object()
    .expect("object")
    .clone()];
    Post::query(db).upsert_all(upsert).await?;
    Ok(())
}
