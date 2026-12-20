# HTTP metrics and bounded shutdown

Iron 2.0 gives every app two production seams without adding a default
dependency:

- `iron::metrics` records one sample per completed HTTP response.
- `iron::server` drains in-flight requests for a configured budget after a
  shutdown signal, and `/ready` reports 503 while it drains.

The two seams meet in `Application`: an app owns the drain flag and the metrics
handle, and both are wired before the router is built.

## HTTP metrics seam (A2-09)

### What is recorded

`RequestMetric` has four fields:

| Field | Meaning |
|---|---|
| `method` | `GET`, `POST`, `PUT`, `PATCH`, `DELETE`, `HEAD`, `OPTIONS`, `TRACE` or `CONNECT`. |
| `route` | Low-cardinality route name: an iron pattern such as `/posts/:id` for controller routes, the matched pattern for mounted axum routes such as `/health`, and `unmatched` for the static/404 fallback. Query strings, path parameters and request IDs are never part of the route name. |
| `status` | The HTTP response status code. |
| `duration` | Time from router edge to the final response, as `std::time::Duration`. |

One outer middleware records every completed response exactly once: controller
routes, mounted routers (`/health`, `/ready`, auth, admin), method mismatches
(405), and the fallback (static files and 404s). The default handle is disabled,
so a normal request pays one `Option` check and no allocation.

### Installing a recorder

The seam is dependency-free. Implement `MetricsRecorder` and install it on the
application; `MemoryRecorder` is included for tests and local diagnostics.

```rust
use std::sync::Arc;
use iron::Application;
use iron::metrics::MemoryRecorder;

let recorder = Arc::new(MemoryRecorder::new());
let mut app = Application::new("blog");
app.set_metrics_recorder(recorder.clone());
// app.call(...) or app.run(...) now records one sample per response.
assert!(app.metrics().enabled());
```

`recorder.record` runs on the request task after the response is built. Keep it
cheap: hand the sample to a bounded channel or an aggregator, and do not block
on network I/O.

### OpenTelemetry bridge

Enable the optional `metrics-otel` Cargo feature to compile
`iron::metrics::otel`. It links no OpenTelemetry crate; the host supplies an
`otel::Exporter` that forwards each `OtelPoint` to its meter provider.

| OTel signal | Stability (December 2026) | What iron exposes |
|---|---|---|
| Metrics | Stable | `http.server.request.count` (`{request}`, counter) and `http.server.request.duration` (`s`, histogram), with `http.request.method`, `http.route` and `http.response.status_code` attributes. |
| Logs | Stable | No separate log bridge in this seam; hosts keep structured logs in their logger. |
| Traces | Beta | The request trace ring (`TRACE.md`) is development-only and separate. Iron does not claim a stable OTel trace exporter; a host may export its own spans. |

The bridge is deliberately thin: no collector, no SDK, no background exporter,
and no OTel dependency in the default build. `cargo check -p iron-framework
--features metrics-otel` must compile, and the default build must compile with
the feature off.

## Bounded shutdown and drain (A2-07)

### Configuration

`Config` has a public `drain_timeout: Duration` field. The default is **30
seconds**, the same wait Kubernetes gives a pod before SIGKILL. Set it with the
builder or from the environment:

```rust
use std::time::Duration;
use iron::Config;

let config = Config::new("blog").with_drain_timeout(Duration::from_secs(10));
```

- `IRON_DRAIN_TIMEOUT_SECONDS` sets a positive number of seconds in
  `Config::from_env` (fractions such as `1.5` are accepted). Zero, negative and
  non-numeric values are ignored, so the default stays in place.
- `with_drain_timeout(Duration::ZERO)` disables the wait and aborts in-flight
  connections immediately when shutdown starts.
- Related server limits stay in `Config`: `request_timeout`,
  `header_read_timeout`, `max_connections` and `max_connection_age`.

### Shutdown sequence

`Application::run` and `Application::run_default` call
`server::serve_with_shutdown_and_drain` with the app's shared `DrainState`.
`server::serve` and `server::shutdown_signal` handle SIGINT and, on Unix,
SIGTERM. Windows has no SIGTERM; Ctrl-C is the supported local signal.

When the signal arrives:

1. The server marks the shared `DrainState` as draining and tells existing
   HTTP/1 connections to stop keep-alive after their in-flight request.
2. Existing in-flight requests finish and return their normal responses.
3. New connections accepted during the drain serve one request and close, so a
   load balancer can poll the health routes:
   - `GET /ready` returns **503** with the normal health report plus a
     `draining` degraded check.
   - `GET /health` stays **200** while liveness checks are healthy.
4. When all connections finish, the server returns. If the configured budget
   expires first, the server aborts the remaining connections and returns.
5. The `DrainState` stays true until the process exits.

Custom hosts that build their own router with `Application::build_router`
should call `server::serve_with_shutdown_and_drain` with
`Application::drain_state()` so `/ready` reports the drain. Mount health routes
with `Application::mount_health()` to expose `/health` and `/ready`.

### Tests

The focused checks live with the code:

- `crates/iron/tests/metrics.rs` drives a real router and asserts method,
  route, status and duration for a controller route, a mounted health route, a
  405 and the fallback.
- `crates/iron/tests/drain.rs` uses a real socket and the shared `DrainState` to
  prove that `/ready` is 503 and `/health` is 200 during drain, the slow
  in-flight request completes, and a second run exits at a 150 ms budget while
  the slow handler is still pending.
- `crates/iron/src/metrics.rs` and `crates/iron-health/src/lib.rs` have the
  in-memory recorder and extra-check unit tests.
