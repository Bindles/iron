# Go request/trace parity cards and reload spike (A2-19)

**Status:** spike report and in-repo host parity, 2026-12-20. **GO-04,
GO-05 and GO-06 shipped in-repo; no Go hot-reload implementation is claimed.**
A2-19 asks for two things: define the Go host HTTP/trace parity cards, and run
a measured `gohotreload` spike comparing restart with readiness-gated handoff.
This file does both, and the in-repo HTTP/trace cards GO-04..GO-06 shipped on
2026-12-20 in `go/host` with four shared cases. The reload work remains a spike:
this file does not add a Go hot-reload implementation and it does not claim that
`Bindles/gohotreload` or the 270 ms total reload bar has passed.

**Evidence boundary.** The measured artifact is a prebuilt
`go/cmd/conformance-fixture` binary:

| Item | Value |
|---|---|
| Worktree HEAD | `701f08c24f097872ace58053351ee7422f12b49a` |
| Machine | `LegionPC`, Windows `windows/amd64`, 12 logical CPUs |
| Toolchain | `go1.27.5` |
| Measured at | 2026-12-20T04:23:39Z |
| Fixture binary | `C:\Users\B1NDL\AppData\Local\Temp\iron-go-fixture-spike.exe` |
| Binary SHA-256 | `40eb4e3c8ae4290e8226fc36a9f68c76e72f63c568d4f562be12c120608f8324` |
| Binary size | 12,466,176 bytes |
| Harness | [`go/spike/main.go`](go/spike/main.go) (stdlib only) |
| Tests | [`go/spike/spike_test.go`](go/spike/spike_test.go) |
| Raw results | [`go/spike/results.json`](go/spike/results.json) |

A sibling roadmap task may edit fixture sources after this binary was built; the
binary SHA-256 above is the identity of the measured artifact. No compile,
build, watcher-detect or browser-paint timings are in these numbers.

## 1. Canonical `gohotreload` brief reviewed

The canonical repository named by the doctrine,
`https://github.com/Bindles/gohotreload`, returned **HTTP 404** on 2026-12-20.
A web search found no public indexed copy of that brief. **No
`Bindles/gohotreload` code was imported or executed.** The brief was reviewed
from the in-repo sources in the iron repository:

- [`SUBDOCTRINE.md`](SUBDOCTRINE.md) (Go worker rule and fixed decisions, 2026-12-14): one
  `Worker` interface with `load`, `handle`, `stream`, `warm` and `shutdown`;
  two backends, process and shared library; the process backend wins a tie
  because unload is real; home `Bindles/gohotreload`; the hot-reload budget is
  40 detect + 200 build + 10 swap/warm + 20 paint = 270 ms; "no performance
  claim without a benchmark in the same change"; a feature is doctrine only
  when iron and Go both pass.
- [`GO-PARITY.md`](GO-PARITY.md) ("Related Go host work"): the Go hot-reload worker rule is
  one `Worker` interface, process and shared-library backends, default by
  measurement, same 270 ms reload bar. GO-00, GO-01, GO-02 and GO-03 are
  recorded there as landed; this card is the spike before any reload worker
  claim.
- [`KANBAN.md`](KANBAN.md): GO-00..GO-03 evidence, the Go rule, and the 2026-12-14 decision
  "Go repo: new `Bindles/gohotreload`".

Ecosystem constraints reviewed (not measured here; they are the basis for the
no-go below): Go's `plugin` package supports only Linux and macOS, has
toolchain/ABI coupling, and cannot safely unload a plugin; `yaegi` is an
experimental interpreter that does not support all Go features (for example
generics) and is not recommended for production. A same-address hot slice or
shared-library backend therefore cannot be a portable Windows/Linux/macOS Go
default without solving platform support and safe unload.

## 2. Method

Commands (both exited 0; Git Bash on Windows):

```bash
# Build the measured fixture artifact (exit 0)
cd go
/c/Project/ironruby/tools/go/bin/go.exe build \
  -o "$(cygpath -w /tmp/iron-go-fixture-spike.exe)" ./cmd/conformance-fixture

# Run seven trials per mode (exit 0)
/c/Project/ironruby/tools/go/bin/go.exe run ./spike \
  --fixture-bin "$(cygpath -w /tmp/iron-go-fixture-spike.exe)" \
  --out spike/results.json --trials 7 --grace-ms 250 \
  --concurrency 8 --warmup-ms 30
```

Harness checks (exit 0):

```bash
cd go
/c/Project/ironruby/tools/go/bin/go.exe test ./spike
/c/Project/ironruby/tools/go/bin/go.exe vet ./spike
```

The harness uses loopback only. Each trial starts the **real Go conformance
fixture** with `CONFORMANCE=1 --port 0` and puts a small stdlib reverse proxy in
front of it. Responses carry `X-Spike-Generation: 1` or `2`; a generation
proves which process answered. Readiness is `GET /__conformance/ready` == 200;
the application probe is `GET /flags` with `Accept: application/json` == 200
with a JSON `flags` array. The fixture has no application `/health` or `/ready`
route.

| Term | Definition |
|---|---|
| Trigger `t0` | Restart: just before stopping the old process. Handoff: just before spawning the new process. |
| `stop_ms` | Restart only: `t0` to the old process stopped (`Kill` + `Wait`). |
| `start_ms` | `t0` to the new process printing its startup line. (`spawn_to_listen_ms` is the same minus trigger overhead.) |
| `readiness_ms` | `t0` to the first 200 from the new process `/__conformance/ready` (polled every 500 µs). |
| `switch_ms` | `t0` to the atomic proxy target/header switch (done immediately after readiness). |
| `first_request_ms` | `t0` to the end of the first dedicated probe response with status 200 and generation 2. |
| `failed_window_ms` | Restart only: first failed dedicated probe start to the first generation-2 200 end. |
| `drain_after_switch_ms` | Handoff only: proxy switch to the old process stopped, after its active request count reached zero (or the 250 ms grace force). |
| In-flight request | Handoff only: one real `POST /files` request holds 16 of its 64 body bytes open on generation 1 across the switch; the harness waits 20 ms after the switch, releases the remaining bytes, and requires status 201 with generation 1. |
| Load | 8 concurrent workers continuously `GET /flags` through the proxy (1 ms sleep between requests), 30 ms warmup, during the whole reload window; failed = proxy 502 or transport error; bad = any other non-200/wrong body. No trial was dropped. |

**Restart mode:** stop the old process, start the new process on the old port,
wait for readiness, mark new responses generation 2. Clients see proxy 502s
during the gap.

**Handoff mode:** keep the old process serving while starting the new process
on a fresh port; wait for readiness; atomically switch the proxy; keep the old
process alive until its active requests drain, then stop it.

## 3. Results

### 3.1 Summary (seven trials per mode)

| Metric (ms unless noted) | Restart median (min–max) | Readiness-gated handoff median (min–max) |
|---|---:|---:|
| `stop_ms` | 3.761 (3.221–4.325) | n/a (old stops after drain) |
| `spawn_to_listen_ms` | 64.030 (63.157–68.913) | 63.347 (58.617–64.432) |
| `start_ms` | 67.815 (66.882–73.068) | 63.347 (58.617–64.432) |
| `readiness_ms` | 68.730 (68.418–74.095) | 63.967 (59.676–65.095) |
| `switch_ms` | 68.730 (68.418–74.095) | 63.967 (59.676–65.095) |
| `first_request_ms` | 70.430 (69.562–75.145) | **65.508 (60.204–66.484)** |
| `failed_window_ms` | **70.430 (69.562–75.145)** | **no failed window; 0 failures** |
| `drain_after_switch_ms` | n/a | 24.822 (24.321–26.333) |
| In-flight complete after switch | n/a | 21.385 (20.672–22.233) |
| Old active requests at switch | n/a | 1 (min 1, max 5) |
| Old-generation probes served while new starts | n/a | 48 (43–51) |
| Load requests (7 trials, total) | 4,531 | 5,143 |
| Load OK (old gen + new gen) | 1,771 (65 + 1,706) | 5,143 (2,711 + 2,432) |
| Load failed (502/error) | **2,760** | **0** |
| Load bad (non-200/wrong body) | 0 | 0 |
| Dedicated probe failures | **349** (40–58 per trial) | **0** |
| Combined failed requests | **3,109** | **0** |
| In-flight `POST /files` 201 from gen 1 | n/a | **7 / 7** |
| Old drain completed without force | n/a | **7 / 7** (0 forced) |
| Load latency p95 | 0.664 (0.550–1.023) | 0.577 (0.561–0.599) |

All 14 trials are included; no outliers were removed. The largest single
values are restart trial 1 (`failed_window_ms` 75.145) and handoff trial 5
(`first_request_ms` 66.484); handoff stayed under 66.5 ms in every trial.
Load median latency rounds to 0.000 ms (`<0.5 ms`) on loopback in both modes.
Raw per-trial values are in [`go/spike/results.json`](go/spike/results.json).

### 3.2 Raw trials

Restart (stop → start on the same port):

| Trial | `stop_ms` | `start_ms` | `readiness_ms` | `first_request_ms` = `failed_window_ms` | Probe failures | Load failed / total |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 4.155 | 73.068 | 74.095 | 75.145 | 58 | 464 / 704 |
| 2 | 4.146 | 67.815 | 68.464 | 69.562 | 52 | 411 / 669 |
| 3 | 3.761 | 67.642 | 68.730 | 71.487 | 50 | 399 / 642 |
| 4 | 3.221 | 67.700 | 68.725 | 70.309 | 40 | 310 / 579 |
| 5 | 3.666 | 68.730 | 69.764 | 71.797 | 51 | 397 / 630 |
| 6 | 4.325 | 68.355 | 69.399 | 70.430 | 49 | 387 / 654 |
| 7 | 3.631 | 66.882 | 68.418 | 70.008 | 49 | 392 / 653 |

Handoff (start new → wait ready → switch → drain old):

| Trial | `start_ms` | `readiness_ms` | `first_request_ms` | Old probes | `drain_after_switch_ms` | In-flight after switch | In-flight status / gen | Load failed / total |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 61.862 | 63.042 | 64.154 | 46 | 24.822 | 21.224 | 201 / 1 | 0 / 732 |
| 2 | 64.052 | 65.095 | 66.137 | 49 | 25.602 | 21.375 | 201 / 1 | 0 / 778 |
| 3 | 63.588 | 64.109 | 66.226 | 48 | 26.333 | 22.233 | 201 / 1 | 0 / 735 |
| 4 | 61.950 | 63.018 | 64.046 | 48 | 24.525 | 21.385 | 201 / 1 | 0 / 719 |
| 5 | 64.432 | 64.946 | 66.484 | 48 | 25.401 | 21.776 | 201 / 1 | 0 / 777 |
| 6 | 63.347 | 63.967 | 65.508 | 51 | 24.761 | 22.107 | 201 / 1 | 0 / 733 |
| 7 | 58.617 | 59.676 | 60.204 | 43 | 24.321 | 20.672 | 201 / 1 | 0 / 669 |

In handoff every old generation had 1–5 active requests at the switch (the
held `POST /files` plus any load request already forwarded). All finished on
generation 1; the harness never hit the 250 ms grace force. `drain_after_switch_ms`
includes the deliberate 20 ms wait before releasing the held request body.

## 4. Findings and go/no-go

1. **Readiness-gated handoff works on this Go fixture.** In 7/7 trials no
   client request failed: 5,143 load requests completed (2,711 on the old
   generation and 2,432 on the new one) with 0 failed and 0 bad, while 48
   probes on average kept getting generation-1 responses during the new
   process startup. Every held in-flight `POST /files` finished with 201 from
   generation 1 across the switch.
2. **Restart on the same port creates a real failed window.** Every trial had
   a ~70 ms failed-request window (median 70.430 ms): 2,760 proxy 502s under
   load plus 349 dedicated probe failures (3,109 combined). That is worse for
   a developer editing while a browser or agent polls the app.
3. **Handoff is faster to the first new-generation request and error-free.**
   First request median 65.508 ms versus restart 70.430 ms; readiness 63.967 ms
   versus 68.730 ms. Startup dominates both (spawn-to-listen median 63.3 ms);
   stop is 3.8 ms and the post-readiness switch plus first probe is about
   1.5 ms.
4. **The 270 ms total bar is not claimed.** These numbers use a prebuilt
   binary. Compile/build, file watch/detect and browser paint are outside the
   measurement. Go's compile stage could dominate a real save-to-screen loop;
   measure build + handoff before claiming the 270 ms bar.
5. **Recommendation — go for process readiness-gated handoff; no-go for
   in-process/shared-library hot slicing as the Go 2.0 default.**
   `plugin` is Linux/macOS only and cannot unload safely; `yaegi` is
   experimental; `Bindles/gohotreload` is not publicly available to import;
   the Windows measurement here proves the process mechanism instead. Use the
   process backend as the default candidate, keep the `Worker` interface
   contract, and gate any claim on a fresh seven-trial report with compile
   included and zero failed requests.
   - **GO:** process reload with a readiness gate + atomic proxy switch + bounded
     drain; prebuilt handoff is ~65.5 ms and had 0 failures.
   - **NO-GO:** naive stop-and-restart on the fixed port as the default; every
     trial had a ~70 ms failure window.
   - **NO-GO (2.0):** shared-library/in-process Go worker; portability and
     unload are unsolved. Park it unless a portable unload path is measured.

## 5. Go host HTTP/trace parity cards

These are the concrete cards A2-19 asks us to define for board integration.
Statuses are honest as of 2026-12-20. Existing GO-00..GO-03 and A2-04 work
(the Go runner/fixture, schema-1 `go/trace` package and the three original
shared trace cases) are inputs, not repeated here. GO-04, GO-05 and GO-06
shipped in-repo on 2026-12-20; GO-RELOAD-01 and GO-RELOAD-02 are not done.

| ID | Title | Depends | Status | Done when |
|---|---|---|---|---|
| GO-04 | Go HTTP request core parity | GO-01 (shipped), A2-04 | **shipped in-repo 2026-12-20** | DONE: extracted `go/host` reusable HTTP/request layer (param/wildcard/method routing where `*` needs one or more non-empty segments, HEAD via GET with empty body and Content-Length, JSON 404/405 with `Allow` in route registration order and HEAD after GET, `application/json; charset=utf-8`, `X-Request-Id` accept/echo, request context `RequestID`/`Route`/`Params`). Shared `http.host_semantics` covers route match, 404, 405/HEAD, request-id echo, generated id and exact `Allow` order for `/posts/:id`; shared `storage.blob.put_get_delete_and_round_trip` pins exact `Allow` order for `/storage/blobs/*` and bare-wildcard 404; direct Go host/fixture and Rust fixture tests also cover `Allow` order, bare-wildcard 404, HEAD trace bytes and `POST /jobs/run` / `GET /__conformance/jobs`. The single `featureRouteSpecs()` registry in `routes.go` now owns each route's handler and trace metadata, is checked two-way against every route in `conformance/fixture/spec.json` (only `/auth` and `/admin/auth` are approved root aliases), and drives `trace.go` labels (405 traces keep the route label when the table sets one, with router fallback controller/query); the dead `/files/:id` shape guard and unreachable handler method checks are removed. Direct Go and Rust fixture tests pin `/auth` and `/admin/auth` root redirects and the JSON 404 response on trailing-slash paths. Both real CLIs pass 100/100 (99/99 core) with one `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`; `go test ./...` and `go vet ./...` pass. |
| GO-05 | Go trace middleware parity | GO-03 (landed base), A2-04 | **shipped in-repo 2026-12-20** | DONE: `host.TraceMiddleware` owns generated `req-N` fallback (TRACE.md section 1.1 requires a non-empty string `request_id`, so an absent header is not `null`), `X-Request-Id` echo, request context, failed-route root controller `error` event with status, status `0` before a handler writes -> 200, bounded ring (default 50) with concurrent requests and reset, and no trace/echo/sequence use for test-only conformance paths. HEAD responses record the measured GET body bytes in trace `response/send` while sending no body, the zero-value `TraceRecorder` is usable, and direct `go/host` and fixture tests fail if a failed request lacks a trace, if HEAD trace bytes differ from the GET body, or if the ring bound or concurrency breaks; shared trace cases pass iron and Go with the same `cases_hash`. |
| GO-06 | Shared HTTP/trace negative cases | GO-04, GO-05, A2-04 | **shipped in-repo 2026-12-20** | DONE: shared cases under `conformance/cases/http/` and `conformance/cases/trace/`: `http.host_semantics` (HEAD no body with captured GET length/status, 405 with exact `Allow` order for `/posts` and `/posts/:id`, echo/generated id), `storage.blob.put_get_delete_and_round_trip` (exact `Allow` order for `/storage/blobs/*` and bare-wildcard 404), `trace.failed_requests_and_unmatched_routes` (failed status 404 with `error` event, unmatched route `route: null` and status 404), `trace.request_id.generated` (absent id gets `req-1`, per TRACE.md section 1.1), and `trace.conformance_paths_not_traced` (skip adds no trace/echo/sequence use). Concurrent ring bound/reset is covered by direct Go host and fixture tests because shared case steps are sequential; direct Go and Rust fixture tests also cover `Allow` ordering, wildcard zero-segment 404, HEAD trace bytes and the table jobs routes. Both runners pass 97/97 (96/96 core) with one hash; fixture spec stays v9 with `HEAD /posts` added to the route table. |
| GO-RELOAD-01 | Go process reload worker with readiness-gated handoff | A2-19 (this spike), GO-04 | open, XL | In `Bindles/gohotreload`, implement the `Worker` interface (`load`, `handle`, `stream`, `warm`, `shutdown`) with the process backend as the default candidate: start a new process on a fresh port, wait for `/ready` 200, switch the proxy atomically, drain old active requests within a bounded grace, and stop the old process. Publish a clean seven-trial benchmark including build + detect + switch + drain against the 270 ms bar, with zero failed client requests and in-flight completion. Shared conformance cases pass on the worker host; no claim without the report and canonical repo commit. |
| GO-RELOAD-02 | Go shared-library backend feasibility | A2-19, GO-RELOAD-01 | **no-go for 2.0 (parked)** | Reopen only if a portable unload mechanism exists across Linux, macOS and Windows. Must document that `plugin` is Linux/macOS only and cannot unload safely, and that `yaegi` is experimental; any prototype must beat the process backend on a measured report without breaking conformance. Until then keep the no-go decision in the board and do not ship a partial claim. |

**Board note for the integrator:** GO-04, GO-05 and GO-06 are shipped in-repo
in `go/host` and the shared cases; GO-RELOAD-01 and GO-RELOAD-02 remain the
open/parked Go host cards. Link this spike as A2-19 evidence and leave A2-19
marked **spike complete / canonical review open** with prebuilt numbers only.
No Go hot-reload implementation is claimed.

## 6. Limits and follow-ups

- `Bindles/gohotreload` was not available at
  `https://github.com/Bindles/gohotreload` (HTTP 404, 2026-12-20); only the
  in-repo brief was reviewed. Importing or benchmarking that library remains
  open, as does writing to its canonical repo.
- Build/compile, file-watch detect, browser paint and Linux/macOS runs are not
  measured. The 270 ms total bar remains unverified.
- The fixture's readiness path is `/__conformance/ready`; the Go host's
  application `/health` and `/ready` routes and drain semantics are not part of
  this spike or the GO-04..GO-06 host HTTP/trace pass, and remain open.
- This is one Windows machine and one fixture binary; no CI run, no race
  detector run and no cross-machine trial were done.
