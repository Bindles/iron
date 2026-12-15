//! Point-read benchmark for the network ORM adapters.
//!
//! This is the before/after harness for the PostgreSQL and MySQL schema cache,
//! statement cache and pool work. It measures the public `Adapter::find` path,
//! including JSON decoding, so the result is the point read an application
//! actually performs.
//!
//! Run one database at a time against a disposable database. The workload is
//! set by environment variables so the same shape can be used before and after
//! a change; the pre-cache MySQL read is slow enough that the default warm-up
//! is not practical on a shared machine:
//!
//! ```text
//! IRON_POSTGRES_URL=postgresql://postgres@127.0.0.1:55432/iron_test \
//! IRON_BENCH_ROWS=10 IRON_BENCH_WARMUP=2 IRON_BENCH_SAMPLES=1 \
//! IRON_BENCH_READS=20 IRON_BENCH_WORKERS=2 IRON_BENCH_CONCURRENT_READS=2 \
//!   cargo run --release -p iron-framework --example orm_network_point_read -- postgres --json before.json
//! ```

use std::hint::black_box;
use std::time::Instant;

use iron::orm::{Column, ColumnType, Database, TableSchema};
use serde_json::json;

#[derive(Debug, Clone, Copy)]
struct Workload {
    rows: i64,
    warmup: usize,
    samples: usize,
    reads: usize,
    workers: usize,
    concurrent_reads: usize,
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn schema() -> TableSchema {
    let mut schema = TableSchema::new("orm_point_reads");
    for (name, kind, primary_key) in [
        ("id", ColumnType::BigInt, true),
        ("title", ColumnType::Text, false),
        ("body", ColumnType::Text, false),
        ("views", ColumnType::Integer, false),
        ("published", ColumnType::Boolean, false),
    ] {
        schema.push(Column {
            name: name.to_string(),
            kind,
            nullable: !primary_key,
            primary_key,
            limit: None,
        });
    }
    schema
}

fn percentile(sorted: &[u64], percent: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let index = ((sorted.len() as f64 - 1.0) * percent).round() as usize;
    sorted[index]
}

fn summary(latencies: &mut [u64], elapsed_seconds: f64) -> serde_json::Value {
    latencies.sort_unstable();
    json!({
        "samples": latencies.len(),
        "ops_per_sec": latencies.len() as f64 / elapsed_seconds,
        "p50_us": percentile(latencies, 0.50) as f64 / 1_000.0,
        "p95_us": percentile(latencies, 0.95) as f64 / 1_000.0,
        "p99_us": percentile(latencies, 0.99) as f64 / 1_000.0,
        "max_us": latencies.last().copied().unwrap_or(0) as f64 / 1_000.0,
    })
}

async fn prepare(db: &Database, workload: Workload) {
    db.adapter().drop_table("orm_point_reads").await.unwrap();
    db.adapter().ensure_table(&schema()).await.unwrap();
    for index in 0..workload.rows {
        db.adapter()
            .insert(
                "orm_point_reads",
                json!({
                    "title": format!("Post {index}"),
                    "body": format!("Body for post {index}"),
                    "views": index * 7,
                    "published": index % 2 == 0,
                })
                .as_object()
                .unwrap()
                .clone(),
            )
            .await
            .unwrap();
    }
}

async fn run(db: &Database, label: &str, workload: Workload) -> serde_json::Value {
    prepare(db, workload).await;

    // Warm the schema and statement paths. The configured warm-up can be
    // shorter than the row count, so this does not promise to touch every row.
    for index in 0..workload.warmup {
        let row = db
            .adapter()
            .find("orm_point_reads", index as i64 % workload.rows + 1)
            .await
            .unwrap()
            .expect("the prepared row");
        black_box(row);
    }

    let mut sequential_latencies = Vec::with_capacity(workload.samples * workload.reads);
    let mut sequential_rates = Vec::with_capacity(workload.samples);
    for sample in 0..workload.samples {
        let started = Instant::now();
        for index in 0..workload.reads {
            let id = ((sample * workload.reads + index) % workload.rows as usize) as i64 + 1;
            let read_started = Instant::now();
            let row = db
                .adapter()
                .find("orm_point_reads", id)
                .await
                .unwrap()
                .expect("the prepared row");
            black_box(row);
            sequential_latencies.push(read_started.elapsed().as_nanos() as u64);
        }
        sequential_rates.push(workload.reads as f64 / started.elapsed().as_secs_f64());
    }
    sequential_rates.sort_by(|left, right| left.partial_cmp(right).unwrap());
    let sequential_elapsed = workload.reads as f64 / sequential_rates[sequential_rates.len() / 2];

    let concurrent_started = Instant::now();
    let mut handles = Vec::with_capacity(workload.workers);
    for worker in 0..workload.workers {
        let db = db.clone();
        handles.push(tokio::spawn(async move {
            let mut latencies = Vec::with_capacity(workload.concurrent_reads);
            for index in 0..workload.concurrent_reads {
                let id = ((worker * workload.concurrent_reads + index) % workload.rows as usize)
                    as i64
                    + 1;
                let started = Instant::now();
                let row = db
                    .adapter()
                    .find("orm_point_reads", id)
                    .await
                    .unwrap()
                    .expect("the prepared row");
                black_box(row);
                latencies.push(started.elapsed().as_nanos() as u64);
            }
            latencies
        }));
    }
    let mut concurrent_latencies = Vec::with_capacity(workload.workers * workload.concurrent_reads);
    for handle in handles {
        concurrent_latencies.extend(handle.await.unwrap());
    }
    let concurrent_elapsed = concurrent_started.elapsed().as_secs_f64();

    let mut sequential = summary(&mut sequential_latencies, sequential_elapsed);
    sequential["median_sample_ops_per_sec"] = json!(sequential_rates[sequential_rates.len() / 2]);
    let result = json!({
        "label": label,
        "rows": workload.rows,
        "workload": {
            "warmup": workload.warmup,
            "sequential_samples": workload.samples,
            "sequential_reads": workload.reads,
            "concurrent_workers": workload.workers,
            "concurrent_reads": workload.concurrent_reads,
        },
        "sequential": sequential,
        "concurrent": {
            "workers": workload.workers,
            "summary": summary(&mut concurrent_latencies, concurrent_elapsed),
        }
    });
    // Leave the disposable database clean: the live contract tests refuse to
    // run when an unrelated table is present.
    db.adapter()
        .drop_table("orm_point_reads")
        .await
        .expect("drop the benchmark table");
    result
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let database = args.next().unwrap_or_else(|| "postgres".to_string());
    let mut output = None;
    while let Some(argument) = args.next() {
        if argument == "--json" {
            output = args.next();
        }
    }
    let label = std::env::var("IRON_BENCH_LABEL").unwrap_or_else(|_| "run".to_string());
    let workload = Workload {
        rows: env_usize("IRON_BENCH_ROWS", 100) as i64,
        warmup: env_usize("IRON_BENCH_WARMUP", 200),
        samples: env_usize("IRON_BENCH_SAMPLES", 5),
        reads: env_usize("IRON_BENCH_READS", 1_000),
        workers: env_usize("IRON_BENCH_WORKERS", 8),
        concurrent_reads: env_usize("IRON_BENCH_CONCURRENT_READS", 250),
    };
    if workload.rows == 0 || workload.reads == 0 || workload.samples == 0 {
        return Err("the row, read and sample counts must be greater than zero".into());
    }

    let result = match database.as_str() {
        "postgres" => {
            let url = std::env::var("IRON_POSTGRES_URL")
                .map_err(|_| "IRON_POSTGRES_URL must name a live PostgreSQL database")?;
            let db = Database::postgres(&url).await?;
            let mut result = run(&db, &label, workload).await;
            result["database"] = json!("postgres");
            result
        }
        "mysql" => {
            let url = std::env::var("IRON_MYSQL_URL")
                .map_err(|_| "IRON_MYSQL_URL must name a live MySQL database")?;
            let db = Database::mysql(&url).await?;
            let mut result = run(&db, &label, workload).await;
            result["database"] = json!("mysql");
            result
        }
        other => return Err(format!("expected `postgres` or `mysql`, got `{other}`").into()),
    };

    let pretty = serde_json::to_string_pretty(&result)?;
    println!("{pretty}");
    if let Some(path) = output {
        std::fs::write(path, format!("{pretty}\n"))?;
    }
    Ok(())
}
