# Release checklist

A second person can run these steps on a clean machine. Each item names the
command and the expected result. Items marked `[x]` were run on the branch
during the pass named next to them; an unchecked item still needs a run on the
final tree.

The workspace version is 1.0.0. The Iron 2.0 work is committed and pushed on
`feat/iron-core-roundtrip` (PR #2) and unreleased; the checked-in source and
built-artifact records are regenerated on a clean source commit with
`dirty: false` and committed as a records-only follow-up, and both `--check`
commands pass on the branch HEAD. Do not tag or publish from this checklist
alone: both need the owner's sign-off, and the 1.0.0 local annotated tag is not
pushed.

## Release and deploy hardening (slice 11, 2026-12-21)

This pass adds built, checkable release steps beyond the unsigned in-repo
records. The checked-in four release records are not changed by this pass;
regenerate them after committing the source tree.

- **Crate source tarballs.** `scripts/release-crates.mjs` writes one
deterministic `.crate` (ustar+gzip) per publishable workspace crate into
`target/crates`, plus `manifest.json` and `CRATES.sha256`. Entries are sorted
under `<name>-<version>/` with mode `0644`, uid/gid 0, mtime 0, gzip mtime 0
and OS 255, deflate level 9. `--check` rebuilds every archive in memory and
compares every byte, the manifest and the sums. Path dependencies are recorded
in the manifest and kept as written, so this is a reproducible source snapshot,
not a `cargo publish` normalized package; crates with unpublished path
dependencies still cannot pass `cargo package`. Run locally:
`bun scripts/release-crates.mjs` (45 tarballs, 1,988,437 bytes total) and
`bun scripts/release-crates.mjs --check` (pass).
- **Reproducible-build plan and check.** `scripts/reproducible-build.mjs`
records the exact inputs: `cargo build --release -p iron-cli --locked
--target-dir target`, `SOURCE_DATE_EPOCH` (from `git log -1 --format=%ct`
unless set), `RUSTFLAGS` with `--remap-path-prefix` for the workspace root to
`/iron` and Cargo home to `/cargo` (native and slash forms), `CARGO_INCREMENTAL=0`,
`LC_ALL=C` and `TZ=UTC`. `--plan` prints the plan without building; `--build`
writes a single-build manifest; `--compare` builds the CLI, cleans only the
`iron-cli` package, rebuilds it in the same target folder and compares the two
executables; `--check` verifies the manifest and artifact, and
`--require-proof` requires `reproducible: true`. Locally: `--plan` and the script
tests passed; `--build` and `--compare` were not run on this host (a release
rebuild is slow here), so no local two-build or cross-host reproducibility
proof is claimed. The release workflow runs `--compare` on Linux.
- **External signing.** `scripts/release-sign.mjs --sign` writes detached
armored GPG signatures for `release/SHA256SUMS` and
`release/BUILT_ARTIFACTS.sha256` using an external key from
`IRON_RELEASE_GPG_KEY` and an optional isolated keyring from
`IRON_RELEASE_GNUPGHOME` (or `--key` / `--gpg-home`). `--check` verifies both
signatures and can require a key fingerprint. The default records stay
unsigned and no `.asc` files are committed; the local test generated a
throwaway ed25519 key in a temporary `GNUPGHOME`, signed, verified, refused a
wrong key and rejected tampered bytes, then deleted the keyring. No external
release identity is configured; real signing stays owner-only.
- **CI and container path.** `.github/workflows/release.yml` runs on tags and
manual dispatch: it checks source provenance, runs the two-build compare and
manifest proof check, writes and checks the Linux built-artifact record and
crate tarballs, runs the hardening tests, signs and verifies checksum records
when the `IRON_RELEASE_GPG_PRIVATE_KEY` secret is present, and uploads the
binary, SBOM, crate tarballs, manifest and signatures. Its Docker job runs
`iron deploy:init` in `examples/core-studio`, builds
`docker/core-studio.Dockerfile` from the workspace root, starts the container
on loopback and checks `/health`, `GET /posts` and the
`x-iron-core-revision` header. `.dockerignore` trims the workspace build
context, and `ci.yml` adds a `release-scripts` job for the crate tarball check
and hardening tests. Docker is not installed on this host, so the image build
and container smoke were not run here, and the new workflow was not run on
GitHub in this pass.
- **Tests run locally.** `bun test scripts/release-hardening.test.mjs` (4 pass:
crate tarball determinism and tamper detection, isolated GPG sign/verify and
tamper rejection, reproducible plan/manifest checks, workflow and Dockerfile
coverage), `bun scripts/release-crates.mjs` and `--check` (pass),
`bun test scripts/release-records.test.mjs` (3 pass), and
`bun scripts/release-sign.mjs --check` (exit 1 with the expected unsigned-record
message). The existing `release-provenance.mjs --check` and
`release-artifacts.mjs --check` were not used as passes on this uncommitted
tree; refresh both records on a clean commit before tagging.

## 2.0 closure evidence (2026-12-20 pass)

This section records what the Iron 2.0 cards in this tree proved locally and in
live CI, and what stays open. A card is not marked fully closed when its own
criterion still needs an external repository, a cloud service or external
review. Commands run from the repository root unless noted.

| Card | Result | Command or report |
|---|---|---|
| A2-03 Agent pack | Pass locally | `cargo test -p iron-cli --bin iron agents` (6 pass), generated-project snapshot test, real `iron new` / `iron agents sync` smoke, and `cd site && bun run docs && bun run check:docs` (pass). `AGENTS.md` has one managed block; `site/public/llms.txt` lists the docs map. |
| A2-04 Shared trace cases | Pass | Three shared cases under `conformance/cases/trace/` (six trace cases today after GO-05/GO-06); both real conformance CLIs pass `100/100` (99/99 core, 0 failed, 0 skipped) at fixture spec `11` with the same `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`. See [`CONFORMANCE.md`](CONFORMANCE.md). |
| A2-06 Passkey browser ceremony | Pass locally and live CI | `node scripts/passkey-ceremony.mjs` passed locally on 2026-12-20 with Playwright 1.55.0 and Chromium 1187 (enroll, sign-out, passkey sign-in); `cargo test -p reference` (3 pass), `cargo test -p iron-auth-core --test passkey_routes` (8 pass), `cargo test -p iron-auth-passkey` (9 pass). Live CI: GitHub Actions Passkey ceremony run `50629977190` (job `156226327986`) passed on `ubuntu-24.04` at commit `f4d513c` on 2026-12-20 with register password account, enroll passkey, sign-out and passkey sign-in all passing (run completed in 4m44s); it passed again in run `50632354672` (job `156233818302`) at commit `ef7e5fc` on 2026-12-20 (1m56s). See [`AUTH.md`](AUTH.md#passkeys). |
| A2-07 Bounded shutdown and drain | Pass locally | `cargo test -p iron-framework --test drain` (2 pass: real socket proves `/ready` 503, `/health` 200, in-flight completion and forced exit at a 150 ms budget); config test passes; [`METRICS.md`](METRICS.md) documents `drain_timeout` (30 s default, `IRON_DRAIN_TIMEOUT_SECONDS`). |
| A2-08 Reload budget CI gate | Pass locally and live CI | `bun test benchmarks/reload/gate.test.mjs` (11 pass) and `bun benchmarks/reload/gate.mjs --latest` (pass: 30.3 ms total against the 270 ms budget). Live CI: CI run `50629977150` (Reload gate job `156226328109`) passed on `windows-latest` at commit `f4d513c` on 2026-12-20 with 11 gate tests, `gate.mjs --latest` at 30.3 ms, and live 7-trial medians detect 1.0 / rebuild 1.3 / swap+warm 1.5 / paint 10.0 / total 12.9 ms against 40/200/10/20/270 ms budgets; trial 1 clean rebuild was 115.1 ms and hot trials 11.0-14.8 ms; both safety checks passed (24 old-generation 200 responses during build, 0 failures; failed build kept generation 2); `reload-live` artifact uploaded. The gate also passed at commit `ef7e5fc` (CI run `50632354673`, Reload gate job `156233818414`): 11 gate tests, live medians detect 1.0 / rebuild 2.5 / swap+warm 1.9 / paint 9.0 / total 25.4 ms vs 270 ms; trial 1 clean rebuild was 179 ms; both safety checks passed (37 old-generation 200 responses during build, 0 failures; failed build kept generation 2); `reload-live` artifact uploaded. |
| A2-09 HTTP metrics seam | Pass locally | `cargo test -p iron-framework --test metrics` (1 pass through a real router: controller route, `/health`, 404 and 405 record method, route, status and duration); `cargo test -p iron-framework --lib metrics::` (2 pass; 3 with `--features metrics-otel`); `cargo check -p iron-framework` and `--features metrics-otel` pass. Default build links no OTel crate; [`METRICS.md`](METRICS.md) marks OTel metrics/logs stable and traces beta. |
| A2-10 Shared storage cases | Pass | Three shared cases under `conformance/cases/storage/` (put/get/delete and round trip, signed URL verify/expiry, local adapter reset) with a local disk storage adapter on both fixtures; both real CLIs pass `100/100` (99/99 core, 0 failed, 0 skipped) at fixture spec `11` with hash `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`. Live S3 (I-25) stays open. |
| A2-11 ORM constraints and callbacks | Direct tests pass; shared case final | `cargo test -p iron-framework --test orm_constraints` (10 pass, memory and SQLite: validation contexts, scoped uniqueness, savepoints and commit/rollback hooks), `rails_orm_port` (31 pass), `cargo test -p iron-framework --lib orm::` (242 pass), `cargo test -p iron-derive` (6 pass), `bun scripts/orm-score.mjs --check` (pass: capability 86.8, total 170.3). Shared ORM cases `orm.validation_contexts_scoped_uniqueness` and `orm.transaction_callbacks` pass on iron and in-repo Go at fixture spec 11. See `conformance/orm/README.md`. |
| A2-12 Dev MCP bridge | Pass locally; shipped | Shared route contract in `crates/iron-conformance/src/route_check.rs` (route table checked against fixture spec v11; shared matcher used by the Rust fixture and the bridge, verified against all seven 200 steps in `conformance/cases/http/route_check.json`). `cargo test -p iron-conformance route_check` (2 pass), `cargo test -p iron-cli --bin iron mcp` (12 pass), `cargo test -p iron-cli --test dev_mcp_process` (1 pass: starts a real `iron dev` process and checks the six-tool list, the `get_request_trace` success path through a probe app, and `core_unavailable` for an app without `core/`) and `cargo test -p iron-cli --test dev_core_process` (3 pass: real `iron dev` core startup sync, view edit and rebuild, refusal with file and line in `get_core_state` and `get_errors`, recovery, no adoption after a failed build, and a copy of the real `examples/core-studio` app serving a changed destroy guard `409` to `423` and full CRUD after a `core/views/blog.rb` edit). Tool shapes and loopback Host guard are in [`DEV_MCP.md`](DEV_MCP.md); the core state contract is in [`CORE_STUDIO.md`](CORE_STUDIO.md). |
| A2-13 `iron certify --json` | Pass; current limit named | `cargo test -p iron-cli --bin iron certify` (6 pass): fixture pass returns exit 0 and a schema-1 report with verdict/next actions; a seeded failure exits 1; the report passes the schema assertions against `conformance/schema/report.schema.json`. Real runs on 2026-12-20: default core run passed 96/96 under the then-current spec 9; filtered fixture run exited 0. Limit: it certifies the workspace fixture through the iron adapter; a plain generated app needs `--cases`/`--fixture`, and `--host go` is rejected. |
| A2-15 `devise_for :admins` shared case | Pass | `conformance/cases/auth/devise_for_admins_scopes.json` passes on iron and the in-repo Go host with the same `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`; two scopes on `/auth` and `/admin/auth` cover register, sign in, isolated sign-out and cross-scope CSRF refusal. AUTH-14 still has open items listed in [`CONFORMANCE.md`](CONFORMANCE.md). |
| A2-17 `iron deploy:init` and `iron smoke` | Pass locally; Docker build not run | `cargo test -p iron-cli --test deploy_smoke` (2 pass, 74.65 s): the real generated-app run generates a scaffold and smoke checks `/`, `/health`, `/ready` and the distinct `GET /posts` route; `deploy::` (3 pass), `smoke::` (2 pass), CLI tests pass. `Docker` is not installed on this host, so the generated `Dockerfile` was not built; [`DEPLOY.md`](DEPLOY.md) states the path-dependency vendoring requirement. No cloud credentials are needed. |
| A2-19 Go request/trace core and reload spike | GO-04..GO-06 shipped in-repo; spike complete; canonical review open | [`GO_RELOAD_SPIKE.md`](GO_RELOAD_SPIKE.md) and `go/spike/results.json` (7 trials): restart on the same port had a 70.430 ms median failed window and 3,109 failed requests; readiness-gated handoff had a 65.508 ms median first new-generation request, 0 failed requests across 5,143 load requests, and 7/7 held in-flight `POST /files` requests completed with 201. `go test ./spike` and `go vet ./spike` pass. GO-04 (Go HTTP request core), GO-05 (Go trace middleware) and GO-06 (shared HTTP/trace negative cases) shipped in `go/host` plus four shared cases (`http.host_semantics` pins exact `Allow` order for `/posts/:id`, the storage blob shared case pins `/storage/blobs/*` order plus bare-wildcard 404; the Go fixture's single route registry owns handlers and trace metadata and is checked against every route in `spec.json` (`trace.go` derives labels from it; 405 traces keep the route label when the table sets one, with router fallback labels; direct Go and Rust fixture tests pin `/auth` roots and the JSON 404 response on trailing-slash paths), and `go/host` tests cover explicit auth roots, `Recorder.AddBytes` and the zero-value 50-entry ring bound): both real conformance CLIs pass `100/100` (99/99 core, same `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`); `go test ./...`, `go vet ./...`, `cargo test -p iron-conformance`, `cargo test -p conformance-fixture` and `cargo test -p iron-framework mount_with_fallback_router` pass. `Bindles/gohotreload` was unavailable (HTTP 404 on 2026-12-20); only the in-repo brief was reviewed. Go for process handoff, no-go for shared-library/in-process Go hot slicing for 2.0; GO-RELOAD-01 stays open, GO-RELOAD-02 is parked. |
| A2-21 Release provenance and 2.0 docs | Pass locally; shipped; unsigned; clean-commit records | `cd site && bun run docs && bun run check:docs` passes with `43` pages plus `robots.txt`, `sitemap.xml` and `llms.txt`. `bun scripts/release-provenance.mjs --check` verifies the full tracked+untracked non-ignored source snapshot in `release/provenance.json` and `release/SHA256SUMS` (1,311 artifacts; generated release records excluded). Generated release records do not count as dirty source files; both generators record `dirty: false` on a clean source commit and the four record files are committed as a separate records-only follow-up. `--check` accepts `HEAD` when it equals the recorded commit or one records-only follow-up commit whose parent is the recorded commit and that changes only the four generated release records, and rejects `dirty: true` records and uncommitted source changes outside generated records. `cargo build --release -p iron-cli --locked` built `target/release/iron.exe`; `bun scripts/release-artifacts.mjs --check` passed for both recorded artifacts: the executable and its 474-component CycloneDX SBOM at `target/sbom.cdx.json`, with sizes and SHA-256 recorded in `release/built-artifacts.json` and `release/BUILT_ARTIFACTS.sha256` against the recorded commit and the rustc host. Both records are unsigned (`signed: false`, no Sigstore/GPG/key-based/external claim). Open: crate tarballs are not covered, and reproducible-build proof and external signing stay open, as marked in `release/README.md`. |

## Core Studio slice evidence (2026-12-21 pass)

This section records the Iron Core Studio vertical slice, which sits beside the
2.0 cards. Manual: [`CORE_STUDIO.md`](CORE_STUDIO.md); story:
[`CORE_STUDIO_BLOG.md`](CORE_STUDIO_BLOG.md); Phase 2 plan:
[`CORE_STUDIO_2.md`](CORE_STUDIO_2.md).

| Piece | Result | Command or report |
|---|---|---|
| `iron-up` round trip, emitter, lines | Pass locally | `cargo test -p iron-up`: 32 pass (3 unit, 4 behavior, 3 demo, 6 refusals, 8 Iron emitter, 8 round-trip). `crates/up/REPORT.md` records the 16-direction matrix, the compile-and-compare behavior tests and the core v0 limits. `iron-up` is unpublished. |
| `iron core sync` and dev core loop | Pass locally | `cargo test -p iron-cli --bin iron -- core mcp parses_core_sync`: 30 pass (17 core sync tests, 1 CLI parse test, 12 MCP tests). `cargo test -p iron-cli --test dev_core_process`: 3 pass (startup repair, Ruby view edit and rebuild, broken `core/app.up` refused with file and line in `get_core_state` and `get_errors`, restored bytes clear the error, failed build does not adopt the serving revision, and a temporary copy of the real `examples/core-studio` app built by `iron dev` whose destroy guard answers `409` before a `core/views/blog.rb` edit and `423` with `Published posts are locked` plus full CRUD after the rebuild). Refusals start with `Rust-only: `, name the file and line and write no file. |
| MCP `get_core_state` | Pass locally | Read-only `get_core_state` returns revision, serving generation and revision, `in_sync`, canonical path and SHA-256, views, generated outputs, concepts, last sync and error; `get_errors` merges `kind: "core"`; an app without `core/` returns `core_unavailable`. `cargo test -p iron-cli --test dev_mcp_process`: 1 pass (six-tool list). Shapes in [`DEV_MCP.md`](DEV_MCP.md). |
| `examples/core-studio/` and CS-01 | Pass locally | Blog app at revision `13a449ecf83c`; `core/app.up` plus three checked-in views (`blog.rb`, `blog.py`, `blog.rs`). `cargo test -p core-studio`: 3 app tests at the CS-01 pass, 7 pass after CS-02 (checked-in views equal `iron_up::print` and parse back; `src/generated_core.rs` equals `emit_iron` byte for byte and `src/routes.rs` holds the emitted block; HTTP app matches the interpreter on every behavior-script step and refuses bad requests as documented). `iron core sync --from core/views/blog.{rb,py,rs}` prints three `ok:` lines; `iron core sync --check` passes. `bash examples/core-studio/smoke.sh`: pass (sync check, each view accepted, crate tests, live HTTP CRUD on loopback). |
| CS-02 durable JSON store | Pass locally | `emit_iron` reads `IRON_CORE_DATA` at first use: unset or empty keeps the in-memory store (unset-env interpreter parity and `smoke.sh` unchanged); set to a path, the store loads and validates `next_id` and records from that JSON file (a missing file starts empty), saves after `create`, `update` and `destroy` through a temp file in the same folder renamed over the target, answers `500 {"error":"core store: <detail>"}` for an unreadable or invalid file (bytes untouched) or a failed save (previous records and `next_id` restored in memory), refuses `create` with `500 {"error":"core store: record id space is exhausted"}` when `next_id` is already `i64::MAX`, and leaves no temp file behind. `cargo test -p iron-up`: 32 pass (8 emitter tests, including the durable store code); `cargo test -p core-studio`: 7 pass (restart keeps records and `next_id`; corrupt, empty, wrongly typed and inconsistent files plus a directory path answer 500 and keep their bytes; a failed save rolls back create, update and destroy; an exhausted id space answers 500 without a change); `iron core sync --check` ok; `bash examples/core-studio/smoke.sh` pass. Shapes and limits are in [`CORE_STUDIO.md`](CORE_STUDIO.md#durable-json-store). |
| Docs and site | Pass locally | `cd site && bun run docs && bun run check:docs` regenerates and checks the committed HTML (page count below); `bun run check:links` checks the published site; the home page, docs registry and 2.0 board card list Core Studio, the story and the Phase 2 plan. README, CHANGELOG, KANBAN, ROADMAP_2.0, BATTERIES and `crates/up/REPORT.md` are updated. |
| Release provenance | Refreshed on a clean source commit | After the source and docs commits, `bun scripts/release-provenance.mjs` and `bun scripts/release-artifacts.mjs --build` are run on the clean tree, committed as a records-only follow-up, and both `--check` commands are run on the branch HEAD. Open items are unchanged: unsigned records, no crate tarballs, no reproducible-build proof and no external signing. |

## Core Studio Phase 2 evidence (2026-12-21 pass)

CS-03 to CS-07 shipped on the integrated tree; the closure record is in
[`CORE_STUDIO_2.md`](CORE_STUDIO_2.md#phase-2-closure-2026-12-21).

| Card | Result | Command or report |
|---|---|---|
| CS-03 guard in `update` | Pass locally | `ActionKind::Update(Option<Condition>)` shares `Condition` with `destroy`; the guard prints and parses in all four forms, runs in the interpreter and emitted Rust after the record lookup and body parse and before validation, appears as `condition.<Controller>.update` in concepts, and is covered by the random generator and the `article`/`catalog` demos. `cargo test -p iron-up`: 44 pass (6 unit including OpenAPI request-schema tests, 9 behavior, 3 demo, 12 Iron emitter, 6 refusals, 8 round-trip). |
| CS-04 `length` rule | Pass locally | `Model.validation` holds zero to two rules in declared order (at most one `presence` and one `length min N max M` on string fields, `min >= 1`, `max >= min`, untrimmed Unicode scalar count); both runtimes return the first failing message (`is too short (minimum is N characters)` / `is too long (maximum is M characters)`); a third rule, two rules on one field and wrong bounds are refused in every form. |
| CS-05 many resources | Pass locally | One to three units per program, each with its own model, segment, controller, store, `next_id` and `resources_only` line; duplicate names or segments and cross-resource constructs are refused; the `catalog` demo has two units and the generator emits one, two and three units. `iron core sync --check` passes on the example and on the starter. |
| CS-06 deploy shape | Pass locally; Docker build not run | `iron deploy:init` detects `core/app.up` and sets `IRON_CORE_DATA=/app/db/core.json` (single) or `/app/db/core` (multi) in `deploy.json` and the Dockerfile; `iron new NAME --core` writes a synced starter; `iron smoke` sets a temporary store, checks `/health`, `/ready` and one route and checks `GET /<segment>` (200, JSON array, `x-iron-core-revision`) per resource. `cargo test -p iron-cli --test deploy_smoke`: 3 pass, including a core starter from `iron new --core`; `iron smoke` in `examples/core-studio` passes 4 checks. Docker is not installed on this host, so the generated image is not built. |
| CS-07 behavior replay and tools | Pass locally | `iron core script` prints the script as JSON; `iron core verify --base URL` replays it over HTTP against the example and prints `ok: 22 steps match core/app.up (revision 13a449ecf83c)`, and fails a step on a wrong status or body, a wrong `x-iron-core-revision` header or a missing header (proved against a loopback stub server); `iron core openapi` and MCP `get_core_openapi` return the OpenAPI 3.1 document whose request bodies use an input schema without `id`; `preview_core_edit` validates a candidate in memory and writes nothing; `--dry-run` lists files a sync would change; refusals carry `hint`; superseded views are reported. `cargo test -p iron-cli --bin iron`: 313 pass (26 core tests, 13 MCP tests); `cargo test -p iron-cli --test dev_core_process`: 3 pass; `cargo test -p iron-cli --test dev_mcp_process`: 1 pass (eight-tool list and `core_unavailable` for `get_core_state`, `get_core_openapi` and `preview_core_edit`). |
| `examples/core-studio` | Pass locally | Same blog app and revision `13a449ecf83c`; `cargo test -p core-studio`: 9 pass (views, generated file, HTTP parity with the revision header, restart persistence, corrupt-file 500s and recovery after the file is fixed, failed write, two-process lock, exhausted id space, `limit`/`offset` pagination and bad queries); `sh examples/core-studio/smoke.sh`: pass (sync checks, `--dry-run`, crate tests, live CRUD, `iron core verify`, revision header). |
| Docs and site | Pass locally | `CORE_STUDIO.md`, `CORE_STUDIO_2.md`, `DEV_MCP.md`, `examples/core-studio/README.md`, `README.md`, `CHANGELOG.md`, `KANBAN.md`, `ROADMAP_2.0.md`, `BATTERIES.md`, `crates/up/REPORT.md`, docs registry and generated site docs are updated; `cd site && bun run docs && bun run check:docs` passes. |

Open after this pass: core v0 limits (one to three units, zero to two rules per
model, one optional update guard and one destroy guard per unit; stores are in
memory by default or JSON files when `IRON_CORE_DATA` is set; every store use
reloads the file and writes wait at most 2 s for the lock; views are exact
printings; `--check` cannot be combined with `--from` or `--dry-run`; Docker
image builds not run).

## Core Studio CS-08 and follow-up guards evidence (2026-12-21 pass)

CS-08 shipped on the integrated tree; the closure record is in
[`CORE_STUDIO_2.md`](CORE_STUDIO_2.md).

| Item | Result | Command or report |
|---|---|---|
| CS-08 minimal rollback | Pass locally | `SyncReport.app_up` carries the canonical UP bytes; `CoreState::new(root)` loads `.iron/core-history/<revision>.up` newest first, removes snapshots whose bytes do not match the file name, keeps 5 and deletes the rest; `record_synced` writes the snapshot, moves the revision to the front and prunes, and a failed snapshot write never fails the sync (an unkept revision is then not listed); `record_refused` leaves history alone; `get_core_state.history` lists `{revision, sha256, current}` newest first. `iron core restore <revision>` checks 12 lowercase hex digits, reads the snapshot, refuses unknown revisions (listing the kept revisions or saying none are kept), mismatched hashes, unparseable or non-canonical snapshots with the file and a hint, and writes nothing on any refusal; a good restore parses, validates and prints the snapshot and writes through the sync plan path (`ok: restored <rev>; models ...; resources ...; five actions each`, or `ok: already at revision <rev>` when nothing differs). A running `iron dev` rebuilds and serves the restored revision. `.iron/` is in the generated and repository `.gitignore`. |
| Rollback and guard tests | Pass locally | `cargo test -p iron-cli --bin iron`: 322 pass (34 core tests: 8 new history/restore tests plus the `.gitignore`/`restore` CLI parse checks; 14 MCP tests including the `DEV_MCP.md` tool-list doc guard). `cargo test -p iron-cli --test dev_core_process`: 3 pass; the real-app test runs `iron core restore <first revision>` while `iron dev` is up and checks the restored `409` guard, a new serving generation, `history` order and the `ok: already at revision` line. |
| Store fresh reads and bounded lock | Pass locally | The emitted store reloads its JSON file on every use when `IRON_CORE_DATA` is set (a read sees another process's save; a missing file reloads as empty), and `core_lock` uses `try_lock` every 10 ms for up to 2 s, answering `500 {"error":"core store: <file>: the store lock is still held after 2000 ms; try again"}` without writing. `cargo test -p iron-up`: 44 pass (12 emitter tests, including the reload condition and `try_lock` wait). `cargo test -p core-studio`: 10 pass (fresh cross-process reads with locked writes; held-lock timeout then success; failed write leaves file and reads unchanged). |
| Contract guards | Pass locally | `site/render-docs.mjs` lints Markdown sources before rendering (unclosed code fences and literal `\\n` / `\\"` escapes outside inline code fail both `docs` and `check:docs`). A `dev::mcp::tests` guard pins the `### ` tool headings in `DEV_MCP.md` to `TOOL_NAMES`/`tools/list` order. `iron smoke` for a core app runs the full `iron core verify` script after the route checks (5 checks on `examples/core-studio`: 22 steps match, revision `13a449ecf83c`); `deploy_smoke`: 3 pass. Sync `--check`, `--dry-run` and MCP preview share `plan_from_program` + `plan_changes` (`changed_files`), so they list the same files in the same order; `stale_refusal` keeps the `--check` wording. `sh examples/core-studio/smoke.sh` and `cd site && bun run docs && bun run check:docs` pass. |

Open after CS-08: rollback is the code tree only (store records are never
rolled back), CLI only (the MCP bridge stays read-only), exact 12-hex revision
only, revisions synced only with `iron core sync` outside `iron dev` are not
recorded, history keeps 5 revisions, and the store lock wait is 2 s.

### Open items after the 2.0 pass

- **A2-05 and A2-20 (canonical Go scopes and Go passkey parity):** blocked on
  owner writes to the separate `Bindles/ironauth` repository. Rechecked
  2026-12-20: public main `d58f4f5` passes `go test ./...` and `go vet ./...`
  (63 pass, 0 fail, 1 skip) in a temp clone, but has no scopes code; the sync
  test fails against this workspace's `vectors.json`. Its `DECISIONS.md`
  ADR-001 keeps passkeys/WebAuthn out of scope for 1.x. In-repo Go scoped auth
  passes the shared cases; canonical GSC-00..GSC-30, `go/v1.0.0` and Go passkey
  parity remain open.
- **A2-19 follow-ups:** GO-04, GO-05 and GO-06 shipped in-repo; the canonical
  `Bindles/gohotreload` brief returned 404, so actual library benchmarking,
  compile-inclusive timings, Linux/macOS trials and GO-RELOAD-01 implementation
  remain open. No 270 ms Go reload claim is made.
- **A2-21 records:** the checked-in source snapshot (1,311 artifacts; generated
  release records excluded) and built-artifact record (executable plus
  474-component SBOM) are regenerated on a clean source commit, committed as a
  records-only follow-up and record `dirty: false`. Both `--check` commands pass
  on the current branch HEAD and accept a recorded commit equal to `HEAD` or one
  records-only follow-up commit whose parent is the recorded commit and that
  changes only the four generated release records; they reject `dirty: true`
  records and uncommitted source changes outside generated records. Shared git
  checks live in `scripts/release-records.mjs` and pass 3 tests with
  `bun test scripts/release-records.test.mjs`. Both records are unsigned. Crate
  tarballs are not covered, and a reproducible-build proof and external
  signing are not claimed.
- **Existing external or environment items:** live S3 (I-25), external security
  review (D10), external adopters (H17) and Docker image build on a host with
  Docker. The full `cargo test --workspace` and `cargo clippy --workspace
  --all-targets` passed in live CI run `50629977150` at commit `f4d513c`, and
  Test passed again in CI run `50632354673` at commit `ef7e5fc` (20m05s);
  strict `-D warnings` clippy was run for `iron-auth-core` and `iron-auth-axum`
  in live run `50629977168`, not for the whole workspace. All seven pull-request
  workflows passed at commit `ef7e5fc`: Passkey ceremony `50632354672`, CI
  `50632354673`, auth-core `50632354683`, Bench `50632354686`, Browser gate
  `50632354738`, Supply chain `50632354719` and Astra `50632354695`.
- **Signing:** no signing keys exist in this workspace; provenance is an
  unsigned in-repo record only.

## 1. Clean checkout

- [ ] `git status --short` prints nothing, and `git log -1` names the commit to
      release.
- [ ] The checkout is not on a detached HEAD: `git branch --show-current` names
      the release branch.

## 2. Toolchain

- [ ] `rustc --version` is 1.89 or newer; the workspace `rust-version` is
      `1.89`.
- [ ] `cargo --version` is from the same toolchain.
- [ ] `bun --version` works; the site checks need Bun.

## 3. Format and lints

- [x] `cargo fmt --all -- --check` prints nothing and exits 0. **Ran on the
      2.0 working tree on 2026-12-20: exit 0 (after formatting
      `crates/iron-health/src/lib.rs`).**
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` exits 0. This
      takes several minutes; run it on the final tree, not while another
      change is in flight. **Live CI run `50629977150` passed `cargo clippy
      --workspace --all-targets` without `-D warnings` at commit `f4d513c`;
      strict `-D warnings` passed for `iron-auth-core` and `iron-auth-axum` in
      run `50629977168`. The whole-workspace strict pass has not been run.**

## 4. Tests

- [x] `cargo test -p iron-auth-core --features testing` exits 0. **Ran on the
      1.0.0 tree: 56 lib tests and every integration target passed.**
- [ ] `cargo test -p iron --lib auth` exits 0. **1.0.0 record: 32 passed; not
      rerun on the 2.0 tree.**
- [ ] `cargo test -p iron --test auth_migrations` exits 0. **1.0.0 record: 2
      passed; not rerun on the 2.0 tree.**
- [ ] `cargo test -p iron --test auth_iron_store` exits 0. **1.0.0 record: 7
      passed; not rerun on the 2.0 tree.**
- [ ] `cargo test -p iron-cli auth_generator` exits 0. **1.0.0 record: 2
      passed; not rerun on the 2.0 tree.**
- [x] `cargo test -p iron-auth-api-fixture` exits 0. **Ran on 2026-12-20:
      1 passed after adding the missing `AuthConfig` fields (`views_dir`,
      `modules`, `email_rules`) to the stale test initializer.**
- [x] `cargo check --workspace --all-targets --locked` exits 0. **Ran on
      2026-12-20: exit 0 with warnings only after fixing the stale
      `AuthConfig` initializer in `iron-auth-api-fixture/tests/api.rs`.**
- [x] `cargo test --workspace` exits 0. **Passed in live CI run `50629977150`
      (Test job, commit `f4d513c`, 2026-12-20, 18m32s); the same run passed
      `cargo fmt --all --check`, `cargo build --workspace --all-targets` and
      `cargo clippy --workspace --all-targets`.**
- [x] Go port and shared conformance exit 0. **Ran on 2026-12-20 for the 2.0
      tree: `go test ./...` and `go vet ./...` pass in `go/`; iron and Go pass
      100/100 with `--level all` (99/99 core) at fixture spec 11 and the same
      `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`; the legacy
      `TestSharedVectors/scopes-sign-in-and-logout-isolation` passes in Go.**

## 5. Docs and site

- [x] `cd site && bun run docs` regenerates the pages. **Ran on 2026-12-20:
      wrote 39 documentation pages plus `robots.txt`, `sitemap.xml`
      and `llms.txt`; `bun run check:docs` then reported the pages, sitemap and
      llms.txt are current.**
- [x] `cd site && bun run check:docs` exits 0. **Ran: current on 2026-12-20.
      `check:links` still crawls the deployed site and passes only after a
      redeploy; it was not used as a pass for this working tree.**
- [x] The new 2.0 docs are linked from the site registry and `/llms.txt`:
      `METRICS.md`, `DEPLOY.md`, `DEV_MCP.md`, `GO_RELOAD_SPIKE.md`,
      `conformance/README.md` and `release/README.md`. **Ran in the 2026-12-20
      docs check.** `AUTH_THREAT_MODEL.md` and `AUTH_LAYERS.md` remain
      repository-only files.
- [x] `bun scripts/release-provenance.mjs --check` exits 0 and confirms the
      unsigned provenance files match the recorded artifacts. **Ran on
      2026-12-20: the full source snapshot matched (1,311 artifacts; generated
      release records excluded), the record has `signed: false` and
      `dirty: false`, the working tree is clean outside generated records, and the
      recorded commit is followed only by the single records-only commit;
      `--check` passed on the branch HEAD.**
- [x] `bun scripts/release-artifacts.mjs --check` exits 0 and confirms the
      built-artifact checksum record. **Ran on 2026-12-20 after `cargo build
      --release -p iron-cli --locked`: the record covers `target/release/iron.exe`
      and `target/sbom.cdx.json` (474 components), recorded in
      `release/built-artifacts.json` and `release/BUILT_ARTIFACTS.sha256` with
      `signed: false`, `dirty: false` and host `x86_64-pc-windows-gnu`; the
      check passed, required fields and names/kinds are validated, and
      `--check --build` is rejected. The artifacts are local and not
      committed.**

## 6. Demo smoke test

- [ ] `cargo run -p auth-demo`, then open the URL the log prints (it is not
      always port 3000). Expect: `/` 200, `/auth/register` 200 with a CSRF
      token, a registration redirects, `/auth/account` 200 while signed in and
      303 to `/auth/login` when signed out, `/auth/session` returns JSON.
      The five auth migrations apply on the first boot, ending with
      `20261214000001 add_auth_totp_last_used_step`.

## 7. Upgrade from the previous schema

- [ ] Copy a database created by the previous release, point the app at the
      copy, and run `app.migrate()`. Expect exactly one applied migration,
      `20261214000001 add_auth_totp_last_used_step`.
- [ ] `auth_totp` still has its `secret` and `enabled_at` for every existing
      row, and `last_used_step` is NULL.
- [ ] Sign in with an account whose stored hash used older Argon2id
      parameters. Expect one successful sign-in, the same session version and
      token set, and a rewritten hash on the next read. A store without
      `rehash_password` skips this step instead of failing.
- [ ] A TOTP account can sign in with a current code once; presenting the same
      code again is refused and costs a challenge attempt.

The empty-database test (`auth_migrations`) does not cover existing rows; this
section is the manual check for a real upgrade.

## 8. Changelog and version

- [x] `CHANGELOG.md` has one entry per user-visible change since the last tag,
      under `## Unreleased` for the 2.0 slice, with the 1.0.0 section dated
      2026-12-18 below it. **Updated 2026-12-20 for the 2.0 work.**
- [x] The version in `Cargo.toml` is the intended release version. It is
      `1.0.0`; workspace crates, path dependency requirements and `Cargo.lock`
      resolve at `1.0.0`. The 2.0 slice is additive and unreleased; no 2.0
      version, tag or publish is claimed.

## 9. Tag and publish (owner only)

- [x] The owner approves the version and the tag name. **The owner asked to
      finish the roadmap to 1.0 in chat on 2026-12-18; version `1.0.0` and tag
      `v1.0.0` are used.**
- [x] `git tag -a <tag> -m "<message>"` on the verified commit. **Ran: local
      annotated tag `v1.0.0` created on the 1.0.0 release commit; not pushed.**
- [ ] `git push origin <tag>`.
- [ ] Publish the crates in dependency order and confirm the docs site serves
      the new pages.

No item in this section is run by an agent. Rebuild the release CLI, commit
the source tree, then regenerate `release/provenance.json`,
`release/SHA256SUMS`, `release/built-artifacts.json` and
`release/BUILT_ARTIFACTS.sha256` on that clean commit (the artifact script also
regenerates the SBOM) and commit the four records as a records-only follow-up
before tagging. Run both checks: `bun scripts/release-artifacts.mjs --check`
and `bun scripts/release-provenance.mjs --check`. Generated release records are
excluded from the source snapshot and do not count as dirty files, so the two
records are independent. Both checks reject a record with `dirty: true` and any
uncommitted source change outside the four generated records.
