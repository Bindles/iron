//! Route-table swap versus router rebuild for the generic worker.
//!
//! Run with `cargo bench -p hotreload-axum --bench route_table`; `--smoke`
//! runs a tiny fixed workload. The numbers are machine-dependent and exist to
//! show the swap does not rebuild the router on the host that runs them.

use std::hint::black_box;
use std::time::Instant;

use axum::routing::get;
use hotreload_axum::routes::{swappable, RouteTable};

fn table() -> RouteTable {
    RouteTable::new()
        .route("/", get(|| async { "ok" }))
        .route("/health", get(|| async { "health" }))
        .route("/posts", get(|| async { "posts" }))
        .route("/posts/{id}", get(|| async { "post" }))
        .route("/about", get(|| async { "about" }))
        .route("/admin", get(|| async { "admin" }))
        .route("/api/items", get(|| async { "items" }))
        .route("/api/users/{id}", get(|| async { "user" }))
}

fn measure(name: &str, iterations: usize, rounds: usize, mut work: impl FnMut()) -> f64 {
    let iterations = iterations.max(1);
    for _ in 0..iterations.min(32) {
        work();
    }
    let mut samples = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let start = Instant::now();
        for _ in 0..iterations {
            work();
        }
        samples.push(start.elapsed().as_nanos() as f64 / iterations as f64);
    }
    samples.sort_by(|left, right| left.total_cmp(right));
    let median = samples[samples.len() / 2];
    println!("{name:<30} {median:>12.1} ns/op   ({iterations} iterations, median of {rounds})");
    median
}

fn main() {
    let mut smoke = false;
    for argument in std::env::args().skip(1) {
        if argument == "--smoke" {
            smoke = true;
        }
    }
    let (iterations, rounds) = if smoke { (100, 1) } else { (100_000, 7) };
    println!("hotreload-axum route-table benchmark — median ns/op, lower is better");
    println!("note: machine-dependent numbers; run with `--smoke` for a fast CI check");

    let (_router, handle) = swappable(table());
    let next = table();
    measure("route table swap", iterations, rounds, || {
        handle.swap(black_box(next.clone()));
    });
    measure("router rebuild", iterations.max(1) / 20, rounds, || {
        let _ = black_box(table().into_router());
    });
}
