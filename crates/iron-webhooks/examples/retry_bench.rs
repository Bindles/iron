//! Measure the retry-delay calculation at increasing attempt counts.
//!
//! Run with:
//!
//! ```sh
//! cargo run --release -p iron-webhooks --example retry_bench
//! ```

use std::hint::black_box;
use std::time::Instant;

use iron_webhooks::RetryPolicy;

const RUNS: u32 = 1_000;

fn main() {
    let policy = RetryPolicy::new(u32::MAX, 1, 60_000).unwrap();
    for attempt in [1, 16, 1_000, 1_000_000, u32::MAX - 1] {
        let started = Instant::now();
        for _ in 0..RUNS {
            black_box(policy.delay_after(black_box(attempt)));
        }
        let elapsed = started.elapsed();
        println!(
            "attempts={attempt:>10} {:>9.1} ns/call",
            elapsed.as_secs_f64() * 1_000_000_000.0 / f64::from(RUNS)
        );
    }
}
