//! Dependency-free micro-benchmarks for the request hot path.
//!
//! Every number printed here is machine-dependent: this target exists to make
//! a regression visible on the machine that runs it, not to publish a
//! performance claim. The default run prints a table; `--smoke` runs a tiny
//! fixed workload so CI can prove the binary executes without spending
//! benchmark time. `--filter TEXT` times only the rows whose name contains
//! `TEXT`, so one hot path can be measured without the noise of the whole
//! table.

use std::collections::HashMap;
use std::hint::black_box;
use std::sync::OnceLock;
use std::time::Instant;

use axum::body::Body as AxumBody;
use iron::orm::Database;
use iron::prelude::*;
use tower::ServiceExt as _;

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
static FILTER: OnceLock<String> = OnceLock::new();

fn measure(name: &str, iterations: usize, rounds: usize, mut work: impl FnMut()) -> f64 {
    let filter = FILTER.get().map(String::as_str).unwrap_or("");
    if !filter.is_empty() && !name.contains(filter) {
        return 0.0;
    }
    // Smoke runs divide the iteration count and can reach zero. One iteration
    // still exercises the workload and avoids printing an infinite time.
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
        let elapsed = start.elapsed();
        samples.push(elapsed.as_nanos() as f64 / iterations as f64);
    }
    samples.sort_by(|left, right| left.total_cmp(right));
    let median = samples[samples.len() / 2];

    println!("{name:<30} {median:>12.1} ns/op   ({iterations} iterations, median of {rounds})");
    median
}

fn main() {
    let mut smoke = false;
    let mut filter = String::new();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--smoke" => smoke = true,
            "--filter" => filter = arguments.next().unwrap_or_default(),
            _ => {}
        }
    }
    let _ = FILTER.set(filter);
    // `scale` divides each benchmark's iteration count; smoke runs a tiny
    // fixed workload, while the default run is the real measurement.
    let (scale, rounds) = if smoke { (1_000, 1) } else { (1, 5) };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("benchmark runtime");

    println!("iron request benchmarks — median ns/op, lower is better");
    println!("note: machine-dependent numbers; run with `--smoke` for a fast CI check\n");

    // The edge and parser primitives that every request pays for.
    measure("method parse GET", 2_000_000 / scale, rounds, || {
        black_box(Method::parse(black_box("GET")).expect("method"));
    });
    measure("normalize path", 2_000_000 / scale, rounds, || {
        black_box(iron::http::normalize_path(black_box("/posts/1")));
    });
    let mut lookup_headers = HeaderMap::new();
    lookup_headers.insert("content-type", "application/json");
    measure("header lookup", 2_000_000 / scale, rounds, || {
        black_box(lookup_headers.get(black_box("Content-Type")));
    });
    measure("response html", 1_000_000 / scale, rounds, || {
        black_box(Response::html(black_box("<h1>ok</h1>")));
    });
    measure("params simple form parse", 200_000 / scale, rounds, || {
        black_box(Params::parse_query(black_box(
            "title=Hello&body=World&page=2&published=true",
        )));
    });

    // The edge conversions and the per-request session, measured apart from
    // the router so a slow one names itself.
    measure("server request convert", 100_000 / scale, rounds, || {
        let request = axum::http::Request::builder()
            .method("GET")
            .uri("/posts?page=2")
            .body(AxumBody::empty())
            .expect("axum request");
        black_box(
            runtime
                .block_on(iron::server::to_request(request, &HashMap::new()))
                .expect("iron request"),
        );
    });
    measure("server response convert", 500_000 / scale, rounds, || {
        black_box(iron::server::to_response(Response::html("<h1>ok</h1>")));
    });
    let sessions = iron::session::SessionStore::new("_bench", 3600);
    let mint_sessions = iron::session::SessionStore::new("_mint", 3600);
    measure("session mint + commit", 20_000 / scale, rounds, || {
        let mut session = mint_sessions.load(&Request::get("/"));
        let mut response = Response::ok();
        mint_sessions.commit(&mut session, &mut response);
        black_box(session.id());
    });
    let mint_only_sessions = iron::session::SessionStore::new("_mint_only", 3600);
    let mint_request = Request::get("/");
    measure("session mint only", 50_000 / scale, rounds, || {
        let session = mint_only_sessions.load(&mint_request);
        black_box(session.id());
    });
    let mut session = sessions.load(&Request::get("/"));
    let mut response = Response::ok();
    sessions.commit(&mut session, &mut response);
    let cookie = format!("_bench={}", session.id());
    let session_request = Request::get("/").header("cookie", cookie);
    measure("session load + commit", 50_000 / scale, rounds, || {
        let mut session = sessions.load(&session_request);
        let mut response = Response::ok();
        sessions.commit(&mut session, &mut response);
        black_box(session.id());
    });
    // These stores hold hundreds of thousands of sessions by now. Release
    // them before the later rows so those rows do not run under that memory
    // pressure.
    drop((mint_sessions, mint_only_sessions, sessions));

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

    // Escaping is paid for every escaped `<%= %>` value. Measure the common
    // plain string apart from one full of the five significant characters.
    let plain = "A plain paragraph without any HTML-significant characters at all. ".repeat(8);
    let escaped = "<p class=\"intro\">Tom & Jerry's <em>story</em></p>".repeat(4);
    // One escape at the end: the scan cannot stop early and the whole value
    // takes the character loop, the worst case for the fast path.
    let trailing = format!("{}&", "text ".repeat(100));
    measure("escape_html plain", 2_000_000 / scale, rounds, || {
        black_box(escape_html(black_box(&plain)));
    });
    measure("escape_html escaped", 500_000 / scale, rounds, || {
        black_box(escape_html(black_box(&escaped)));
    });
    measure("escape_html trailing", 500_000 / scale, rounds, || {
        black_box(escape_html(black_box(&trailing)));
    });

    // A small view with interpolation, an escaped value and a conditional.
    let engine = ViewEngine::new(std::env::temp_dir().join("iron-bench-views"), true);
    let template = concat!(
        "<h1><%= @title %></h1>\n",
        "<p><%= @body %></p>\n",
        "<% if @show %><em><%= @note %></em><% end %>\n"
    );
    let static_template = concat!(
        "<h1>Benchmark</h1>\n",
        "<p>A static page with no template tags at all.</p>\n",
        "<footer>iron</footer>\n"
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
    measure("view render_source static", 100_000 / scale, rounds, || {
        black_box(
            engine
                .render_source(black_box(static_template), &assigns)
                .expect("render"),
        );
    });
    measure("view parse inline", 50_000 / scale, rounds, || {
        black_box(
            iron::view::engine::Template::parse(black_box(template), "<inline>").expect("parse"),
        );
    });
    measure("view parse static", 200_000 / scale, rounds, || {
        black_box(
            iron::view::engine::Template::parse(black_box(static_template), "<inline>")
                .expect("parse"),
        );
    });

    // A named template in production mode. The first call resolves the file;
    // later calls should hit the name and parsed-template caches.
    let named_root = std::env::temp_dir().join(format!(
        "iron-bench-views-{}-{}",
        std::process::id(),
        "named"
    ));
    std::fs::create_dir_all(named_root.join("posts")).expect("benchmark views");
    std::fs::write(named_root.join("posts/index.html.erb"), template).expect("benchmark template");
    let named_engine = ViewEngine::new(&named_root, true);
    measure("view render named", 20_000 / scale, rounds, || {
        black_box(
            named_engine
                .render("posts/index", &assigns)
                .expect("render"),
        );
    });
    std::fs::remove_dir_all(&named_root).ok();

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

    // A static file large enough to exercise the warm cache, body copy and
    // header path. The first read and hash are paid before the timed rounds.
    let public = std::env::temp_dir().join(format!("iron-bench-public-{}", std::process::id()));
    std::fs::create_dir_all(&public).expect("benchmark public");
    std::fs::write(public.join("app.css"), vec![b'a'; 64 * 1024]).expect("benchmark asset");
    measure("static file 64 KiB", 2_000 / scale, rounds, || {
        black_box(iron::server::serve_public(&public, "/app.css").expect("static file"));
    });
    let mut compressed_headers = HeaderMap::new();
    compressed_headers.insert("accept-encoding", "gzip");
    measure("static gzip 64 KiB", 500 / scale, rounds, || {
        black_box(
            iron::server::serve_public_with(&public, Method::Get, &compressed_headers, "/app.css")
                .expect("static gzip"),
        );
    });
    std::fs::remove_dir_all(&public).ok();

    // SQLite find: prepared SELECT, schema memo and row decode. The memory
    // adapter runs this inline; a file adapter uses the blocking pool.
    let database = Database::sqlite_memory().expect("sqlite benchmark");
    let adapter = database.adapter();
    let seed = json!({"title": "One", "body": "First body", "published": true});
    runtime
        .block_on(adapter.insert("posts", seed.as_object().unwrap().clone()))
        .expect("seed sqlite");
    measure("sqlite find one row", 2_000 / scale, rounds, || {
        black_box(
            runtime
                .block_on(adapter.find("posts", 1))
                .expect("sqlite find"),
        );
    });

    // The whole in-process path: route, run the controller and convert the
    // response back. This is what a controller test calls; the router is
    // cached after the first call.
    let mut app =
        Application::with_config(Config::new("bench-app").with_environment(Environment::Test))
            .expect("benchmark application");
    app.routes().root::<BenchController>("index");
    app.routes().resources::<BenchController>("posts");
    // `Application::call` is the in-process test entry point. Its first call
    // builds the router and later calls reuse it.
    measure(
        "dispatch GET / (test helper)",
        2_000 / scale,
        rounds,
        || {
            let response = runtime.block_on(app.call(Request::get("/")));
            black_box(response.status);
        },
    );

    // The server path: the router is built once, as `Application::run` does.
    // This is the number to compare with a plain axum handler.
    let router = app.build_router();
    measure("dispatch GET / (prebuilt)", 20_000 / scale, rounds, || {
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
    let mut warm = app.sessions().load(&Request::get("/"));
    let mut warm_response = Response::ok();
    app.sessions().commit(&mut warm, &mut warm_response);
    let cookie = format!("{}={}", app.sessions().cookie_name(), warm.id());
    measure("dispatch GET / (signed in)", 20_000 / scale, rounds, || {
        let request = axum::http::Request::builder()
            .method("GET")
            .uri("/")
            .header("cookie", &cookie)
            .body(AxumBody::empty())
            .expect("axum request");
        let response = runtime
            .block_on(router.clone().oneshot(request))
            .expect("dispatch");
        black_box(response.status());
    });

    // A generation swap carries a new route table. Swapping the table into an
    // application with a built router avoids rebuilding axum; the two rows
    // measure both sides of that path.
    let mut swap_app =
        Application::with_config(Config::new("swap-bench").with_environment(Environment::Test))
            .expect("swap benchmark application");
    swap_app.routes().root::<BenchController>("index");
    let mut next_app =
        Application::with_config(Config::new("swap-bench").with_environment(Environment::Test))
            .expect("swap benchmark application");
    next_app.routes().root::<BenchController>("index");
    let next_table = next_app.route_table();
    let _swap_router = swap_app.build_router();
    measure("route table swap", 20_000 / scale, rounds, || {
        swap_app.swap_route_table(next_table.clone());
        black_box(swap_app.route_table());
    });
    measure("router rebuild", 2_000 / scale, rounds, || {
        let _ = black_box(next_app.build_router());
    });

    // Route data: a route edit is a text load and a table swap, not a compile.
    // The source has eight routes, the same shape as the reload benchmark app.
    let route_data = concat!(
        "get / BenchController index\n",
        "get /health BenchController index\n",
        "get /posts BenchController index\n",
        "get /posts/:id BenchController index\n",
        "get /about BenchController index\n",
        "get /admin BenchController index\n",
        "get /api/items BenchController index\n",
        "get /api/users/:id BenchController index\n",
    );
    let mut data_builder =
        Application::with_config(Config::new("data-bench").with_environment(Environment::Test))
            .expect("data route benchmark application");
    data_builder.register_controller::<BenchController>();
    measure("route data build", 20_000 / scale, rounds, || {
        let table = data_builder
            .routes()
            .route_table_from_data(black_box(route_data))
            .expect("route data");
        black_box(table);
    });
    let mut data_app =
        Application::with_config(Config::new("data-bench").with_environment(Environment::Test))
            .expect("data route benchmark application");
    data_app.register_controller::<BenchController>();
    data_app
        .apply_routes_data(route_data)
        .expect("route data benchmark routes");
    let _data_router = data_app.build_router();
    measure("route data apply", 20_000 / scale, rounds, || {
        let table = data_app
            .apply_routes_data(black_box(route_data))
            .expect("route data");
        black_box(table.len());
    });

    // A same-runtime baseline with no iron controller pipeline. The gap is
    // the framework's own cost, not a comparison with another platform.
    let plain = axum::Router::new().route("/", axum::routing::get(|| async { "ok" }));
    measure("axum plain GET /", 50_000 / scale, rounds, || {
        let request = axum::http::Request::builder()
            .method("GET")
            .uri("/")
            .body(AxumBody::empty())
            .expect("axum request");
        let response = runtime
            .block_on(plain.clone().oneshot(request))
            .expect("axum dispatch");
        black_box(response.status());
    });
}
