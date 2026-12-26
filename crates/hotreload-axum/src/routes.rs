//! Swappable route tables for the generic worker.
//!
//! A worker usually exports one whole [`axum::Router`], and a new generation
//! builds a fresh router. A route-table change only needs the routes replaced:
//! [`RouteTable`] is a snapshot of the routes, and [`swappable`] builds one
//! stable router around a [`RouteTableHandle`]. [`RouteTableHandle::swap`]
//! replaces the table in place, drops the old table and keeps the built router,
//! its layers and the worker runtime alive.
//!
//! ```ignore
//! use axum::routing::get;
//! use hotreload_axum::routes::{swappable, RouteTable};
//!
//! let table = RouteTable::new()
//!     .route("/", get(|| async { "one" }))
//!     .route("/health", get(|| async { "ok" }));
//! let (router, handle) = swappable(table);
//! // Export `router` from the worker. A route-table generation change calls:
//! handle.swap(
//!     RouteTable::new()
//!         .route("/", get(|| async { "two" }))
//!         .route("/health", get(|| async { "ok" })),
//! );
//! ```

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::task::{Context, Poll};

use axum::body::Body;
use axum::http::Request;
use axum::response::Response;
use axum::routing::MethodRouter;
use axum::Router;
use tower::Service;

/// A snapshot of a worker's routes.
///
/// The table is data that can be replaced on a built router. Building a router
/// applies the routes once; swapping the table does not rebuild it.
#[derive(Clone)]
pub struct RouteTable {
    router: Router,
}

impl Default for RouteTable {
    fn default() -> Self {
        RouteTable::new()
    }
}

impl RouteTable {
    /// An empty route table.
    pub fn new() -> RouteTable {
        RouteTable {
            router: Router::new(),
        }
    }

    /// Wrap an existing router as a route table.
    pub fn from_router(router: Router) -> RouteTable {
        RouteTable { router }
    }

    /// Add one path and method router to the table.
    ///
    /// This is [`axum::Router::route`] with the same matching and overlap
    /// rules; a duplicate route panics with axum's message.
    pub fn route(self, path: &str, method_router: MethodRouter) -> RouteTable {
        RouteTable {
            router: self.router.route(path, method_router),
        }
    }

    /// Merge another table's routes into this one.
    pub fn merge(self, other: RouteTable) -> RouteTable {
        RouteTable {
            router: self.router.merge(other.router),
        }
    }

    /// The router this table builds.
    pub fn into_router(self) -> Router {
        self.router
    }
}

impl std::fmt::Debug for RouteTable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("RouteTable")
    }
}

/// A handle that swaps the route table of a built worker router.
#[derive(Clone)]
pub struct RouteTableHandle {
    live: Arc<RwLock<Arc<RouteTable>>>,
}

impl RouteTableHandle {
    /// A handle whose router serves `table`.
    pub fn new(table: RouteTable) -> RouteTableHandle {
        RouteTableHandle {
            live: Arc::new(RwLock::new(Arc::new(table))),
        }
    }

    /// Replace the live table. The old table drops when the last request that
    /// started on it finishes.
    pub fn swap(&self, table: RouteTable) {
        let next = Arc::new(table);
        let previous = {
            let mut live = self
                .live
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::replace(&mut *live, next)
        };
        drop(previous);
    }

    /// The table the next request will use.
    pub fn current(&self) -> RouteTable {
        let live = self
            .live
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        live.as_ref().clone()
    }

    /// A stable router that dispatches every request through the live table.
    ///
    /// The returned router does not need to be rebuilt when the table swaps.
    pub fn router(&self) -> Router {
        Router::new().fallback_service(RouteTableService {
            live: Arc::clone(&self.live),
        })
    }
}

impl std::fmt::Debug for RouteTableHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("RouteTableHandle")
    }
}

/// Build one stable router and the handle that swaps its route table.
pub fn swappable(table: RouteTable) -> (Router, RouteTableHandle) {
    let handle = RouteTableHandle::new(table);
    let router = handle.router();
    (router, handle)
}

struct RouteTableService {
    live: Arc<RwLock<Arc<RouteTable>>>,
}

impl Clone for RouteTableService {
    fn clone(&self) -> Self {
        RouteTableService {
            live: Arc::clone(&self.live),
        }
    }
}

impl Service<Request<Body>> for RouteTableService {
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        let live = Arc::clone(&self.live);
        Box::pin(async move {
            let table = {
                let live = live.read().unwrap_or_else(|poisoned| poisoned.into_inner());
                Arc::clone(&live)
            };
            let router = table.router.clone();
            tower::ServiceExt::oneshot(router, request).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::routing::get;
    use tower::ServiceExt as _;

    #[tokio::test]
    async fn swapping_a_route_table_drops_the_old_table_and_serves_the_new_one() {
        let alive = Arc::new(());
        let old_alive = Arc::downgrade(&alive);
        let alive_for_route = Arc::clone(&alive);
        let first = RouteTable::new()
            .route(
                "/",
                get(move || {
                    let alive = Arc::clone(&alive_for_route);
                    async move {
                        let _keep = alive;
                        "one"
                    }
                }),
            )
            .route("/old", get(|| async { "old" }));
        let (router, handle) = swappable(first);
        drop(alive);
        assert!(old_alive.upgrade().is_some(), "the old table is live");

        let response = router
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let body = to_bytes(response.into_body(), 64).await.unwrap();
        assert_eq!(&body[..], b"one");

        handle.swap(
            RouteTable::new()
                .route("/", get(|| async { "two" }))
                .route("/new", get(|| async { "new" })),
        );
        assert!(
            old_alive.upgrade().is_none(),
            "the old route table must drop after the swap"
        );

        let response = router
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let body = to_bytes(response.into_body(), 64).await.unwrap();
        assert_eq!(&body[..], b"two");

        let added = router
            .clone()
            .oneshot(Request::builder().uri("/new").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(added.status(), axum::http::StatusCode::OK);

        let gone = router
            .oneshot(Request::builder().uri("/old").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(gone.status(), axum::http::StatusCode::NOT_FOUND);
    }
}
