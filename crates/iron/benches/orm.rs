//! ORM typed-row spike benchmark.
//!
//! Compares three ways to read the same SQLite rows:
//!
//! - the existing JSON boundary: `SqliteAdapter` builds a `JsonMap`, then
//!   `serde_json` builds the model;
//! - the typed spike: the model reads `rusqlite::Row` directly;
//! - raw SQL: the same `SELECT` through `rusqlite` without the ORM.
//!
//! The first two use `Database::sqlite_memory`, so they share the query
//! builder and prepared-statement cache. The raw connection is a second
//! in-memory database with the same rows. That keeps the comparison about
//! decoding, not disk I/O, while still showing SQLite's own cost.
//!
//! Run with `cargo bench -p iron-framework --bench orm`; `--smoke` runs a tiny workload.

use std::alloc::{GlobalAlloc, Layout, System};
use std::future::Future;
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use iron::orm::{Column, ColumnType, Database, Model, TableSchema};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map as JsonMap, Value as Json};

struct CountingAllocator;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const ROWS: i64 = 1_000;
const TIMING_SAMPLES: usize = 5;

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
    schema
}

fn orm_rows() -> Vec<JsonMap<String, Json>> {
    (0..ROWS)
        .map(|index| {
            let mut row = JsonMap::new();
            row.insert("id".into(), json!(index + 1));
            row.insert("title".into(), json!(format!("Post {index}")));
            row.insert(
                "body".into(),
                if index % 5 == 0 {
                    Json::Null
                } else {
                    json!(format!("Body for post {index}"))
                },
            );
            row.insert("published".into(), json!(index % 2 == 0));
            row.insert("views".into(), json!(index * 7));
            row
        })
        .collect()
}

async fn prepare_orm(db: &Database) {
    db.adapter().ensure_table(&schema()).await.unwrap();
    db.adapter().insert_many("posts", orm_rows()).await.unwrap();
}

fn prepare_raw() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE posts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            title TEXT NOT NULL,
            body TEXT,
            published INTEGER,
            views INTEGER
        );",
    )
    .unwrap();
    let transaction = conn.unchecked_transaction().unwrap();
    {
        let mut statement = transaction
            .prepare(
                "INSERT INTO posts (id, title, body, published, views) VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .unwrap();
        for index in 0..ROWS {
            let body = if index % 5 == 0 {
                None
            } else {
                Some(format!("Body for post {index}"))
            };
            statement
                .execute(params![
                    index + 1,
                    format!("Post {index}"),
                    body,
                    index % 2 == 0,
                    index * 7
                ])
                .unwrap();
        }
    }
    transaction.commit().unwrap();
    conn
}

macro_rules! common_model {
    () => {
        const COLUMNS: &'static [&'static str] = &["id", "title", "body", "published", "views"];

        fn table_name() -> String {
            "posts".to_string()
        }

        fn id(&self) -> Option<i64> {
            self.id
        }

        fn set_id(&mut self, id: i64) {
            self.id = Some(id);
        }

        fn from_row(row: Json) -> iron::Result<Self> {
            serde_json::from_value(row).map_err(|error| iron::Error::database(error.to_string()))
        }

        fn to_row(&self) -> iron::Result<Json> {
            serde_json::to_value(self).map_err(|error| iron::Error::database(error.to_string()))
        }
    };
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JsonPost {
    id: Option<i64>,
    title: String,
    body: Option<String>,
    published: Option<bool>,
    views: Option<i64>,
}

impl Model for JsonPost {
    common_model!();
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TypedPost {
    id: Option<i64>,
    title: String,
    body: Option<String>,
    published: Option<bool>,
    views: Option<i64>,
}

impl Model for TypedPost {
    common_model!();

    fn from_sql_row(row: &rusqlite::Row<'_>, _schema: &TableSchema) -> iron::Result<Self> {
        // The benchmark table declares these columns in this order. A real
        // decoder would bind the positions once, not search by name for every
        // field of every row.
        let sql = |error: rusqlite::Error| iron::Error::database(error.to_string());
        Ok(TypedPost {
            id: Some(row.get(0).map_err(sql)?),
            title: row.get(1).map_err(sql)?,
            body: row.get(2).map_err(sql)?,
            published: row.get(3).map_err(sql)?,
            views: row.get(4).map_err(sql)?,
        })
    }
}

fn raw_post(row: &rusqlite::Row<'_>) -> rusqlite::Result<TypedPost> {
    Ok(TypedPost {
        id: Some(row.get(0)?),
        title: row.get(1)?,
        body: row.get(2)?,
        published: row.get(3)?,
        views: row.get(4)?,
    })
}

struct Measurement {
    allocations: f64,
    bytes: f64,
    operations_per_second: f64,
}

fn measure<T>(
    name: &str,
    iterations: usize,
    rows_per_operation: usize,
    mut work: impl FnMut() -> T,
) -> Measurement {
    let iterations = iterations.max(1);
    for _ in 0..iterations.min(32) {
        black_box(work());
    }

    ALLOCATIONS.store(0, Ordering::Relaxed);
    BYTES.store(0, Ordering::Relaxed);
    for _ in 0..iterations {
        black_box(work());
    }
    let allocations = ALLOCATIONS.load(Ordering::Relaxed);
    let bytes = BYTES.load(Ordering::Relaxed);

    let mut rates = Vec::with_capacity(TIMING_SAMPLES);
    for _ in 0..TIMING_SAMPLES {
        let started = Instant::now();
        for _ in 0..iterations {
            black_box(work());
        }
        rates.push(iterations as f64 / started.elapsed().as_secs_f64());
    }
    rates.sort_by(|left, right| left.partial_cmp(right).unwrap());
    let operations_per_second = rates[TIMING_SAMPLES / 2];

    let measurement = Measurement {
        allocations: allocations as f64 / iterations as f64,
        bytes: bytes as f64 / iterations as f64,
        operations_per_second,
    };
    println!(
        "{name:<38} {:>8.2} allocs/op {:>11.1} B/op {:>12.0} ops/s {:>12.0} rows/s (median of {TIMING_SAMPLES})",
        measurement.allocations,
        measurement.bytes,
        measurement.operations_per_second,
        measurement.operations_per_second * rows_per_operation as f64
    );
    measurement
}

fn measure_async<T, F, Fut>(
    name: &str,
    iterations: usize,
    rows_per_operation: usize,
    runtime: &tokio::runtime::Runtime,
    mut work: F,
) -> Measurement
where
    F: FnMut() -> Fut,
    Fut: Future<Output = T>,
{
    let iterations = iterations.max(1);
    for _ in 0..iterations.min(32) {
        runtime.block_on(async {
            black_box(work().await);
        });
    }

    ALLOCATIONS.store(0, Ordering::Relaxed);
    BYTES.store(0, Ordering::Relaxed);
    runtime.block_on(async {
        for _ in 0..iterations {
            black_box(work().await);
        }
    });
    let allocations = ALLOCATIONS.load(Ordering::Relaxed);
    let bytes = BYTES.load(Ordering::Relaxed);

    let mut rates = Vec::with_capacity(TIMING_SAMPLES);
    for _ in 0..TIMING_SAMPLES {
        let started = Instant::now();
        runtime.block_on(async {
            for _ in 0..iterations {
                black_box(work().await);
            }
        });
        rates.push(iterations as f64 / started.elapsed().as_secs_f64());
    }
    rates.sort_by(|left, right| left.partial_cmp(right).unwrap());

    let measurement = Measurement {
        allocations: allocations as f64 / iterations as f64,
        bytes: bytes as f64 / iterations as f64,
        operations_per_second: rates[TIMING_SAMPLES / 2],
    };
    println!(
        "{name:<38} {:>8.2} allocs/op {:>11.1} B/op {:>12.0} ops/s {:>12.0} rows/s (median of {TIMING_SAMPLES})",
        measurement.allocations,
        measurement.bytes,
        measurement.operations_per_second,
        measurement.operations_per_second * rows_per_operation as f64
    );
    measurement
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let smoke = std::env::args().any(|argument| argument == "--smoke");
    let scale = if smoke { 100 } else { 1 };
    let find_iterations = 20_000 / scale;
    let where_iterations = 200 / scale;

    println!("iron ORM typed-row benchmark — lower allocs/bytes is better");
    println!(
        "dataset: {ROWS} posts; where matches 500; machine-dependent numbers; \
         ORM operations include the async runtime and query builder; raw SQL builds the same model directly\n"
    );

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let db = Database::sqlite_memory()?;
    runtime.block_on(prepare_orm(&db));
    let raw = prepare_raw();

    let typed_find = || async { TypedPost::find(&db, 500).await.unwrap() };
    let json_find = || async { JsonPost::find(&db, 500).await.unwrap() };
    let mut raw_find_statement =
        raw.prepare("SELECT id, title, body, published, views FROM posts WHERE id = ?1")?;
    let raw_find = || raw_find_statement.query_row([500], raw_post).unwrap();

    let typed_where = || async { TypedPost::where_eq(&db, "published", true).await.unwrap() };
    let json_where = || async { JsonPost::where_eq(&db, "published", true).await.unwrap() };
    let mut raw_where_statement = raw.prepare(
        "SELECT id, title, body, published, views FROM posts WHERE published = ?1 ORDER BY id ASC",
    )?;
    let raw_where = || {
        raw_where_statement
            .query_map([1], raw_post)
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };

    measure_async(
        "find typed sqlite",
        find_iterations,
        1,
        &runtime,
        typed_find,
    );
    measure_async(
        "find json boundary",
        find_iterations,
        1,
        &runtime,
        json_find,
    );
    measure("find raw SQL", find_iterations, 1, raw_find);
    println!();
    measure_async(
        "where typed sqlite (500 rows)",
        where_iterations,
        500,
        &runtime,
        typed_where,
    );
    measure_async(
        "where json boundary (500 rows)",
        where_iterations,
        500,
        &runtime,
        json_where,
    );
    measure("where raw SQL (500 rows)", where_iterations, 500, raw_where);

    Ok(())
}
