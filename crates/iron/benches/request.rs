//! Dependency-free micro-benchmarks for the request hot path.
//!
//! Every number printed here is machine-dependent: this target exists to make
//! a regression visible on the machine that runs it, not to publish a
//! performance claim. The default run prints a table; `--smoke` runs a tiny
//! fixed workload so CI can prove the binary executes without spending
//! benchmark time.

use std::hint::black_box;
use std::time::Instant;

use iron::prelude::*;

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

/// Run `work` in `rounds` timed rounds and print the median ns per iteration.
///
/// The median is used rather than the mean so one scheduling hiccup does not
/// move the result; the loop itself is the only thing asserted on (by the
/// compiler and the smoke run), never the timing.
fn measure(name: &str, iterations: usize, rounds: usize, mut work: impl FnMut()) -> f64 {
    for _ in 0..iterations.min(32) {
        work();
    }

    let mut samples = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let start = Instant::now();
        for _ in 0..iterations {
            work();
        }
        let elapsed = start.elapsed();
        samples.push(elapsed.as_nanos() as f64 / iterations as f64);
    }
    samples.sort_by(|left, right| left.total_cmp(right));
    let median = samples[samples.len() / 2];

    println!("{name:<30} {median:>12.1} ns/op   ({iterations} iterations, median of {rounds})");
    median
}

fn main() {
    let smoke = std::env::args().any(|argument| argument == "--smoke");
    // `scale` divides each benchmark's iteration count; smoke runs a tiny
    // fixed workload, while the default run is the real measurement.
    let (scale, rounds) = if smoke { (1_000, 1) } else { (1, 5) };

    println!("iron request benchmarks — median ns/op, lower is better");
    println!("note: machine-dependent numbers; run with `--smoke` for a fast CI check\n");

    // Route helper lookup: a Router with the seven RESTful routes registered,
    // asked for the member path of one record.
    let mut router = Router::new();
    router.resources::<BenchController>("posts");
    let table = router.table();
    measure("route helper post_path", 200_000 / scale, rounds, || {
        black_box(table.path_for("post", 42).expect("post_path"));
    });

    // A realistic nested form body: a post with two comment rows, an index
    // gap and the authenticity token a browser sends.
    let body = concat!(
        "authenticity_token=4f9c2a7e5b1d8c3a6e0f2b4d6a8c0e2f",
        "&post[title]=Rewriting%20Rails%20in%20Rust",
        "&post[body]=A%20long%20body%20with%20spaces%2C%20punctuation%20and%20%3Ctags%3E.",
        "&post[published]=1",
        "&post[comments_attributes][0][author]=Ada",
        "&post[comments_attributes][0][body]=First%20comment",
        "&post[comments_attributes][2][author]=Grace",
        "&post[comments_attributes][2][body]=Second%20comment"
    );
    measure("params nested form parse", 20_000 / scale, rounds, || {
        black_box(Params::parse_query(black_box(body)));
    });

    // A small view with interpolation, an escaped value and a conditional.
    let engine = ViewEngine::new(std::env::temp_dir().join("iron-bench-views"), true);
    let template = concat!(
        "<h1><%= @title %></h1>\n",
        "<p><%= @body %></p>\n",
        "<% if @show %><em><%= @note %></em><% end %>\n"
    );
    let mut assigns = Assigns::new();
    assigns.insert("title".into(), json!("Benchmark"));
    assigns.insert(
        "body".into(),
        json!("A body with <escaped> & characters to exercise escaping."),
    );
    assigns.insert("show".into(), json!(true));
    assigns.insert("note".into(), json!("a note"));
    measure("view render_source", 20_000 / scale, rounds, || {
        black_box(
            engine
                .render_source(black_box(template), &assigns)
                .expect("render"),
        );
    });

    // A JSON response body of the shape a typical index action returns.
    let payload = json!({
        "posts": [
            {"id": 1, "title": "One", "body": "First body", "published": true},
            {"id": 2, "title": "Two", "body": "Second body", "published": false},
            {"id": 3, "title": "Three", "body": "Third body", "published": true}
        ],
        "meta": {"page": 1, "count": 3}
    });
    measure("json response", 50_000 / scale, rounds, || {
        black_box(Response::json(black_box(&payload)).expect("json response"));
    });

    // The whole in-process path: build the axum router, route, run the
    // controller and convert the response back. This is what a controller
    // test calls.
    let mut app = Application::new("bench-app");
    app.routes().root::<BenchController>("index");
    app.routes().resources::<BenchController>("posts");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("benchmark runtime");
    measure("dispatch GET /", 2_000 / scale, rounds, || {
        let response = runtime.block_on(app.call(Request::get("/")));
        black_box(response.status);
    });
}
