//! The row-boundary cost of the ORM, measured against raw SQLite decoding.
//!
//! This is a research diagnostic, not a scorecard. It answers one question:
//! how much of a point read is the ORM's JSON row boundary?
//!
//! ```text
//! cargo run --release -p iron-framework --example orm_row_cost
//! ```
//!
//! The first line is `Database::sqlite_memory` + `Post::find`, which includes
//! SQL building, the schema cache, the JSON row and the typed model. The next
//! two lines use one `rusqlite` connection with `prepare_cached`: the first
//! decodes the eight columns straight into a Rust struct, the second builds a
//! JSON object and then deserializes the model from it. A counting allocator
//! reports allocations and bytes per operation.
//!
//! Limits, stated plainly: one row, one table, no joins, no network, release
//! build, one machine. The point is the shape of the cost, not a universal
//! throughput number. The file-backed `find_by_id` scenario in
//! `conformance/orm/iron.json` is the end-to-end number.

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::json;

use iron::orm::{Database, Model};

static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        System.dealloc(pointer, layout)
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(new_size, Ordering::Relaxed);
        System.realloc(pointer, layout, new_size)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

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

#[derive(Debug)]
struct TypedPost {
    id: i64,
    title: String,
    body: String,
    published: i64,
    views: i64,
    author_id: Option<i64>,
    created_at: String,
    updated_at: String,
}

fn reset() {
    ALLOCS.store(0, Ordering::Relaxed);
    BYTES.store(0, Ordering::Relaxed);
}

fn report(label: &str, seconds: f64, ops: u64) {
    let allocations = ALLOCS.load(Ordering::Relaxed) as f64 / ops as f64;
    let bytes = BYTES.load(Ordering::Relaxed) as f64 / ops as f64;
    println!(
        "{label:<28} {:>10.0} ops/s  {:>8.2} allocs/op  {:>8.1} bytes/op",
        ops as f64 / seconds,
        allocations,
        bytes
    );
}

fn typed_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TypedPost> {
    Ok(TypedPost {
        id: row.get(0)?,
        title: row.get(1)?,
        body: row.get(2)?,
        published: row.get(3)?,
        views: row.get(4)?,
        author_id: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

#[tokio::main]
async fn main() -> iron::Result<()> {
    let db = Database::sqlite_memory()?;
    let row = json!({
        "id": 1,
        "title": "Post 1",
        "body": "Body for post 1",
        "published": true,
        "views": 1,
        "author_id": 1,
        "created_at": "2026-12-12T00:00:00.000001Z",
        "updated_at": "2026-12-12T00:00:00.000001Z",
    })
    .as_object()
    .expect("object")
    .clone();
    Post::query(&db).insert_all(vec![row]).await?;

    for _ in 0..1_000 {
        black_box(Post::find(&db, 1).await?);
    }
    reset();
    let started = Instant::now();
    let ops = 20_000u64;
    for _ in 0..ops {
        black_box(Post::find(&db, 1).await?);
    }
    report(
        "iron find (JSON path)",
        started.elapsed().as_secs_f64(),
        ops,
    );

    let conn = rusqlite::Connection::open_in_memory().expect("sqlite");
    conn.execute_batch(
        "CREATE TABLE posts (
            id INTEGER PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL,
            published INTEGER NOT NULL, views INTEGER NOT NULL,
            author_id INTEGER, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
        );
        INSERT INTO posts VALUES (1, 'Post 1', 'Body for post 1', 1, 1, 1,
            '2026-12-12T00:00:00.000001Z', '2026-12-12T00:00:00.000001Z');",
    )
    .expect("seed");
    let mut statement = conn
        .prepare_cached(
            "SELECT id, title, body, published, views, author_id, created_at, updated_at \
             FROM posts WHERE id = ?",
        )
        .expect("prepare");

    for _ in 0..1_000 {
        black_box(statement.query_row([1], typed_row).expect("row"));
    }
    reset();
    let started = Instant::now();
    for _ in 0..ops {
        black_box(statement.query_row([1], typed_row).expect("row"));
    }
    report("raw SQLite (typed)", started.elapsed().as_secs_f64(), ops);

    reset();
    let started = Instant::now();
    for _ in 0..ops {
        let typed = statement.query_row([1], typed_row).expect("row");
        let map = json!({
            "id": typed.id,
            "title": typed.title,
            "body": typed.body,
            "published": typed.published != 0,
            "views": typed.views,
            "author_id": typed.author_id,
            "created_at": typed.created_at,
            "updated_at": typed.updated_at,
        })
        .as_object()
        .expect("object")
        .clone();
        let decoded: Post = serde_json::from_value(serde_json::Value::Object(map)).expect("decode");
        black_box(decoded);
    }
    report("raw SQLite + JSON", started.elapsed().as_secs_f64(), ops);

    Ok(())
}
