//! What the two load hooks cost on a point read.
//!
//! `after_find` and `after_initialize` run on every loaded row, so the cost is
//! per row, not per query. This measures the same `find` on two models — one
//! with no hooks and one with both — on the memory and SQLite adapters.
//!
//! ```text
//! cargo run --release -p iron --example hook_cost
//! ```
//!
//! The difference is the two virtual calls plus the work the hooks do. This
//! example's hooks increment a counter and set a flag, so they are not free,
//! but they are not a database call either. A real hook can do more; the
//! number to read is the fixed cost of the dispatch itself.

use std::hint::black_box;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use iron::orm::{Database, Model};

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
struct PlainPost {
    id: Option<i64>,
    title: String,
    body: String,
    // The same fields as HookedPost, so decoding costs the same and only the
    // hooks differ.
    finds: u64,
    initialized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
#[model(after_find = "mark_found", after_initialize = "mark_initialized")]
struct HookedPost {
    id: Option<i64>,
    title: String,
    body: String,
    finds: u64,
    initialized: bool,
}

impl HookedPost {
    fn mark_found(&mut self) -> iron::Result<()> {
        self.finds += 1;
        Ok(())
    }

    fn mark_initialized(&mut self) -> iron::Result<()> {
        self.initialized = true;
        Ok(())
    }
}

const WARMUP: usize = 1_000;
const ROUNDS: usize = 20_000;
const REPEATS: usize = 5;

async fn plain_find(db: &Database, id: i64) -> iron::Result<()> {
    let post = PlainPost::find(db, id).await?;
    black_box(post.finds + post.title.len() as u64);
    Ok(())
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(|left, right| left.total_cmp(right));
    values[values.len() / 2]
}

async fn hooked_find(db: &Database, id: i64) -> iron::Result<()> {
    let post = HookedPost::find(db, id).await?;
    black_box(post.finds + post.title.len() as u64);
    Ok(())
}

async fn measure(db: &Database, label: &str) -> iron::Result<()> {
    let plain = PlainPost {
        id: None,
        title: "Hello".to_string(),
        body: "Body".to_string(),
        finds: 0,
        initialized: false,
    }
    .create(db)
    .await?;
    let hooked = HookedPost {
        id: None,
        title: "Hello".to_string(),
        body: "Body".to_string(),
        finds: 0,
        initialized: false,
    }
    .create(db)
    .await?;

    for _ in 0..WARMUP {
        plain_find(db, plain.id.unwrap()).await?;
        hooked_find(db, hooked.id.unwrap()).await?;
    }

    let mut plain_runs = Vec::with_capacity(REPEATS);
    let mut hooked_runs = Vec::with_capacity(REPEATS);
    for _ in 0..REPEATS {
        let started = Instant::now();
        for _ in 0..ROUNDS {
            plain_find(db, plain.id.unwrap()).await?;
        }
        plain_runs.push(started.elapsed().as_nanos() as f64 / ROUNDS as f64);

        let started = Instant::now();
        for _ in 0..ROUNDS {
            hooked_find(db, hooked.id.unwrap()).await?;
        }
        hooked_runs.push(started.elapsed().as_nanos() as f64 / ROUNDS as f64);
    }
    let plain_ns = median(plain_runs);
    let hooked_ns = median(hooked_runs);

    let extra = hooked_ns - plain_ns;
    println!(
        "{label:<7} plain {plain_ns:>7.0} ns  hooked {hooked_ns:>7.0} ns  \
         hooks {extra:>+6.0} ns  {:>+6.1}%  (median of {REPEATS} x {ROUNDS})",
        extra / plain_ns * 100.0
    );
    Ok(())
}

#[tokio::main]
async fn main() -> iron::Result<()> {
    measure(&Database::memory(), "memory").await?;
    measure(&Database::sqlite_memory()?, "sqlite").await?;
    Ok(())
}
