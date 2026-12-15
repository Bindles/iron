//! Two of iron's batteries on real routes: a cached reply and a rate limit.
//!
//! Run the app:
//!
//! ```text
//! cargo run -p iron-framework --example cache_and_throttle
//! ```
//!
//! Ask for the quote twice. The second answer carries `x-cache: HIT` and does
//! not choose a new quote:
//!
//! ```text
//! curl -i localhost:3000/quote
//! ```
//!
//! Call the login route four times. The first three are allowed, the fourth is
//! a 429 with `Retry-After`:
//!
//! ```text
//! for i in 1 2 3 4; do curl -i -X POST 'localhost:3000/login?user=ada'; done
//! ```
//!
//! Both routes share one `MemoryStore`: the cache and the limiter are two views
//! of the same data. Swap in a `FileStore` to keep entries across a restart.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Query, State};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};

use iron::Application;
use iron_cache::{Cache, MemoryStore};
use iron_throttle::{Limit, Throttle, Verdict};

/// How long a quote stays in the cache.
const QUOTE_TTL: Duration = Duration::from_secs(10);

const QUOTES: [&str; 4] = [
    "Simplicity is prerequisite for reliability.",
    "Make it work, make it right, make it fast.",
    "Deleted code is debugged code.",
    "A little copying is better than a little dependency.",
];

/// What both routes need: one cache, one limiter, one limit.
#[derive(Clone)]
struct Batteries {
    cache: Cache,
    throttle: Throttle,
    login_limit: Limit,
}

#[tokio::main]
async fn main() -> iron::Result<()> {
    let cache = Cache::new(MemoryStore::new())
        .with_prefix("demo")
        .with_ttl(QUOTE_TTL);

    let state = Batteries {
        // One store, two handles: a cached value and a request count live
        // side by side, and both survive as long as the app.
        throttle: Throttle::with_store(cache.store()),
        cache,
        login_limit: Limit::per_minute(3),
    };

    let routes = axum::Router::new()
        .route("/quote", get(show_quote))
        .route("/login", post(login))
        .with_state(state);

    let mut app = Application::new("batteries-demo");
    app.mount(routes);

    println!(
        "GET  /quote              cached for {}s",
        QUOTE_TTL.as_secs()
    );
    println!("POST /login?user=ada     three attempts per minute");
    app.run("127.0.0.1:3000").await
}

/// A quote from the cache, or a fresh one when the entry expired.
async fn show_quote(State(app): State<Batteries>) -> Response {
    let cached = match app.cache.get::<String>("quote").await {
        Ok(cached) => cached,
        Err(error) => return server_error(&error),
    };

    let (quote, source) = match cached {
        Some(quote) => (quote, "HIT"),
        None => {
            let quote = QUOTES[random_index()].to_string();
            if let Err(error) = app.cache.put("quote", &quote).await {
                return server_error(&error);
            }
            (quote, "MISS")
        }
    };

    let mut response = quote.into_response();
    response.headers_mut().insert(
        HeaderName::from_static("x-cache"),
        HeaderValue::from_static(source),
    );
    response
}

/// One login attempt for `user`, refused with 429 past three per minute.
async fn login(
    State(app): State<Batteries>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let user = params.get("user").map(String::as_str).unwrap_or("guest");
    let verdict = match app
        .throttle
        .attempt(&format!("login:{user}"), app.login_limit)
        .await
    {
        Ok(verdict) => verdict,
        Err(error) => return server_error(&error),
    };

    if verdict.allowed() {
        let body = format!(
            "Welcome, {user}. {} attempts left this minute.\n",
            verdict.remaining()
        );
        return with_limits(StatusCode::OK, body, &verdict);
    }
    with_limits(
        StatusCode::TOO_MANY_REQUESTS,
        verdict.error().to_string(),
        &verdict,
    )
}

/// Copy the limiter's headers onto the response, so a client sees the wait.
fn with_limits(status: StatusCode, body: String, verdict: &Verdict) -> Response {
    let mut response = (status, body).into_response();
    for (name, value) in verdict.headers() {
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(&value),
        ) {
            response.headers_mut().insert(name, value);
        }
    }
    response
}

fn server_error(error: &iron_cache::Error) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response()
}

/// A cheap index that changes between calls, so an uncached quote varies.
fn random_index() -> usize {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos() as usize)
        .unwrap_or(0);
    nanos % QUOTES.len()
}
