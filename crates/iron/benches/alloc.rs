//! Allocation benchmarks for the request hot path.
//!
//! This target counts allocator calls and bytes requested for one operation.
//! It complements the time benchmarks: a change can move the clock a little
//! and still remove half the allocation traffic, or the reverse. Numbers are
//! machine-dependent like the other targets; the workload definitions and the
//! ratio between two runs on the same machine are the useful parts.
//!
//! Run with `cargo bench -p iron-framework --bench alloc`; `--smoke` runs a tiny fixed
//! workload so CI can prove the binary executes.

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::Body as AxumBody;
use iron::prelude::*;
use tower::ServiceExt as _;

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

struct BenchController {
    ctx: Context,
}

#[iron::async_trait]
impl Controller for BenchController {
    iron::controller_context!();

    async fn index(&mut self) -> Result<Response> {
        Ok(Response::html("<h1>ok</h1>"))
    }
}

fn measure<T>(name: &str, iterations: usize, mut work: impl FnMut() -> T) {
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
    println!(
        "{name:<34} {:>8.2} allocs/op {:>12.1} bytes/op",
        allocations as f64 / iterations as f64,
        bytes as f64 / iterations as f64
    );
}

fn main() {
    let smoke = std::env::args().any(|argument| argument == "--smoke");
    let scale = if smoke { 100 } else { 1 };

    println!("iron allocation benchmarks — lower is better");
    println!("note: machine-dependent numbers; allocations include the runtime\n");

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("benchmark runtime");

    let simple = "title=Hello&body=World&page=2&published=true";
    let nested = concat!(
        "authenticity_token=4f9c2a7e5b1d8c3a6e0f2b4d6a8c0e2f",
        "&post[title]=Rewriting%20Rails%20in%20Rust",
        "&post[body]=A%20long%20body%20with%20spaces%2C%20punctuation%20and%20%3Ctags%3E.",
        "&post[published]=1",
        "&post[comments_attributes][0][author]=Ada",
        "&post[comments_attributes][0][body]=First%20comment",
        "&post[comments_attributes][2][author]=Grace",
        "&post[comments_attributes][2][body]=Second%20comment"
    );
    let wide: String = (0..100)
        .map(|index| format!("field{index}=value{index}"))
        .collect::<Vec<_>>()
        .join("&");
    let plain = "A plain paragraph without any HTML-significant characters at all. ".repeat(8);
    let escaped = "<p class=\"intro\">Tom & Jerry's <em>story</em></p>".repeat(4);

    measure("params simple form parse", 20_000 / scale, || {
        Params::parse_query(black_box(simple))
    });
    measure("params nested form parse", 4_000 / scale, || {
        Params::parse_query(black_box(nested))
    });
    measure("params 100-key form parse", 500 / scale, || {
        Params::parse_query(black_box(&wide))
    });
    measure("escape_html plain", 20_000 / scale, || {
        escape_html(black_box(&plain))
    });
    measure("escape_html escaped", 20_000 / scale, || {
        escape_html(black_box(&escaped))
    });
    measure("response html", 20_000 / scale, || {
        Response::html(black_box("<h1>ok</h1>"))
    });

    let sessions = iron::session::SessionStore::new("_alloc", 3600);
    measure("session load + commit", 10_000 / scale, || {
        let mut session = sessions.load(&Request::get("/"));
        let mut response = Response::ok();
        sessions.commit(&mut session, &mut response);
        black_box(session.id());
    });
    drop(sessions);

    measure("server request convert", 10_000 / scale, || {
        let server_request = axum::http::Request::builder()
            .method("GET")
            .uri("/posts?page=2")
            .body(AxumBody::empty())
            .expect("axum request");
        runtime
            .block_on(iron::server::to_request(
                server_request,
                &std::collections::HashMap::new(),
            ))
            .expect("iron request")
    });

    let mut app =
        Application::with_config(Config::new("alloc-bench").with_environment(Environment::Test))
            .expect("benchmark application");
    app.routes().root::<BenchController>("index");
    let router = app.build_router();

    measure("dispatch GET / (prebuilt)", 5_000 / scale, || {
        let request = axum::http::Request::builder()
            .method("GET")
            .uri("/")
            .body(AxumBody::empty())
            .expect("axum request");
        let response = runtime
            .block_on(router.clone().oneshot(request))
            .expect("dispatch");
        black_box(response.status());
    });

    let plain_router = axum::Router::new().route("/", axum::routing::get(|| async { "ok" }));
    measure("axum plain GET /", 10_000 / scale, || {
        let request = axum::http::Request::builder()
            .method("GET")
            .uri("/")
            .body(AxumBody::empty())
            .expect("axum request");
        let response = runtime
            .block_on(plain_router.clone().oneshot(request))
            .expect("dispatch");
        black_box(response.status());
    });
}
