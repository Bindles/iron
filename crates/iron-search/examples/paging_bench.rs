//! Compare full result materialization with the paged search path.
//!
//! Run with:
//!
//! ```sh
//! cargo run --release -p iron-search --example paging_bench
//! ```

use std::time::{Duration, Instant};

use iron_search::{Document, MemorySearch, SearchAdapter, SearchQuery};

const DOCUMENTS: usize = 20_000;
const PAGE: usize = 20;
const RUNS: usize = 7;

fn main() {
    let search = MemorySearch::new();
    let body = format!("needle {}", "ordinary text ".repeat(24));
    for index in 0..DOCUMENTS {
        search
            .index(
                Document::new(format!("post-{index:05}"))
                    .unwrap()
                    .with_field("title", "Rust web application")
                    .unwrap()
                    .with_field("body", body.clone())
                    .unwrap(),
            )
            .unwrap();
    }

    let full_query = SearchQuery::new().matching("needle");
    let page_query = SearchQuery::new().matching("needle").limit(PAGE);

    for _ in 0..2 {
        let _ = search.search(&full_query).unwrap();
        let _ = search.search(&page_query).unwrap();
    }

    let mut full_times = Vec::with_capacity(RUNS);
    let mut page_times = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let started = Instant::now();
        let full = search.search(&full_query).unwrap();
        full_times.push(started.elapsed());
        let full_page_ids: Vec<String> = full
            .hits
            .iter()
            .take(PAGE)
            .map(|hit| hit.id.clone())
            .collect();
        // Drop the large result before the paged run, so the paged number is
        // not measured under the full result's memory.
        drop(full);

        let started = Instant::now();
        let page = search.search(&page_query).unwrap();
        page_times.push(started.elapsed());
        assert_eq!(page.total, DOCUMENTS);
        assert_eq!(page.hits.len(), PAGE);
        assert_eq!(
            page.hits.iter().map(|hit| &hit.id).collect::<Vec<_>>(),
            full_page_ids.iter().collect::<Vec<_>>()
        );
    }

    full_times.sort();
    page_times.sort();
    let full = median(&full_times);
    let page = median(&page_times);
    println!("documents: {DOCUMENTS}");
    println!("page: {PAGE}");
    println!("full materialization p50: {}", format_duration(full));
    println!("paged search p50: {}", format_duration(page));
    println!("ratio: {:.2}x", full.as_secs_f64() / page.as_secs_f64());
    println!(
        "full p50 -> paged p50: {:.1}% of the time",
        100.0 * page.as_secs_f64() / full.as_secs_f64()
    );
}

fn median(values: &[Duration]) -> Duration {
    values[values.len() / 2]
}

fn format_duration(value: Duration) -> String {
    format!("{:.2} ms", value.as_secs_f64() * 1_000.0)
}
