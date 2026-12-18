# Auth build log

The public creation record for the multi-framework auth product. One entry per
working day. Each entry names what changed, what passed and what is next. A day
with no code still gets an entry.

The plan is [AUTH_MULTI_FRAMEWORK.md](AUTH_MULTI_FRAMEWORK.md). The current
manual is [AUTH.md](AUTH.md).

## Rules

- A green commit and push each working day.
- No empty commit. Docs, tests or a build-log entry count.
- A red check is fixed or reverted before the next push.
- The entry names the exact command and result.
- A "not checked" item stays "not checked"; it does not become a claim.

## Day 1 — December 10, 2026

**Status:** Week 0. Spec, first core slice and review corrections.

**Changed**

- Added the product spec and 26-week map.
- Added the kickoff blog.
- Added this log.
- Added `crates/iron-auth-core` as the first slice: models, the `AuthStore`
  contract, the `Session` contract, schema data, neutral HTTP values and an
  in-memory store.
- Added atomic `change_email`: the address update and the revocation of reset,
  confirmation, unlock and magic-link tokens happen in one store operation.
- Aligned the core schema with the iron migrations: Rails index names and the
  current nullable columns. Added `crates/iron/tests/auth_schema_parity.rs` to
  compare every table, column, type, key and index.
- Added the `.github/workflows/auth-core.yml` CI gate for fmt, clippy, core
  tests, the 45 iron auth tests and generated docs.
- Added the spec, kickoff blog and build log to the site; updated the landing
  page and the docs status.

**Checks**

- `cargo test -p iron-auth-core` — 26 passed, 0 failed.
- `cargo test -p iron --features auth --test auth_schema_parity` — 1 passed,
  0 failed.
- `cargo clippy -p iron-auth-core --all-targets -- -D warnings` — clean.
- `cargo fmt --all -- --check` — clean.
- `cargo test -p iron --features auth,oauth auth::` — 45 passed, 0 failed.
- `cargo test -p iron --no-default-features --features auth auth::tests` —
  25 passed, 0 failed.
- `bun run docs` and `bun run check:docs` — current.
- The landing page and `/docs/auth-multi-framework` rendered in the local
  preview.
- The current 45 auth tests were not modified.
- Full `cargo test --workspace` was not run in this slice; the package suites
  above are the evidence. The README total is package arithmetic, not a new
  full-workspace run.

**Push**

- The first push was rejected because `origin/main` had newer admin work. I
  rebased the auth slice on top, resolved the combined docs and lockfile, and
  reran the targeted checks. Both products' changes are in the tree.
- Pushed to `origin/main`. The new CI workflow was not watched in this session.

**Decisions**

- Phase 1 is six weeks: core, Axum and iron. SQLx moves to Phase 2, where the
  schema and store contract can be tested against real backends.
- The core schema uses the iron/Rails index names. The parity test, not a second
  naming convention, is the contract.
- `change_email` is one store operation. A loop of single-purpose deletes leaves
  a window where an old reset link still works.

**Next**

- Phase 1 Week 1: implement `Auth` and the core service tests over
  `MemoryStore` + `MemorySession`.
- Then the Axum adapter and the external API fixture.
- Push this green commit and keep the build log current.

## Day 2 — December 10, 2026

**Status:** Week 1. The first vertical slice of Phase 1: core service, Axum
adapter and a runnable demo.

**Changed**

- Added the neutral `Auth` service: registration, Argon2id hashing, sign-in,
  sign-out, current-user reads, remember-me resume, session versioning,
  lockout, throttling, absolute timeout and the shared HTTP state machine.
- Added neutral `AuthConfig`, `TotpConfig`, `CookieConfig` and `AuthError`.
- Added the shared HTML pages for sign-in, registration, account and errors.
- Added `iron-auth-axum`: the router, `tower-sessions` bridge, persistent CSRF,
  form/JSON parsing, the 64 KiB body cap, remember-cookie handling and response
  mapping. `current_user(&Auth, &Session)` is the application-route helper.
- Added `examples/auth-axum`, a memory-store demo on `127.0.0.1:3000` with a
  dashboard and the six preview routes.
- Made the core `Session` trait `Send + Sync`; the Axum handler future needs it.
- Fixed the two issues the external flow tests exposed: JSON sign-in now sets
  the remember cookie, and JSON error/status replies now carry the security
  headers. `GET /session` now always returns JSON, including for browsers.
- Bounded the in-memory throttle map so random-email floods cannot grow it
  without limit.
- Moved auth timestamps to the canonical `YYYY-MM-DD HH:MM:SS` UTC format that
  iron writes, with an RFC 3339/Unix parser and a `auth_timestamp_parity` test.
  Registration now sets `created_at` and `updated_at`; the memory store stamps
  rows on insert and update.
- Bound remember tokens to the session version, so a version bump stops a
  remembered browser from resuming. `current_user` is now read-only on the Axum
  side; it no longer creates a session just to read one.
- Rejected `confirmable = true` until confirmation delivery exists, instead of
  creating an account that cannot sign in.
- Added the timeout and wrong-CSRF flow tests, and adapter JSON-registration
  coverage.
- Added `AUTH_AXUM.md`, the Axum docs page, the landing-page preview note, and
  updated the core/Axum/iron design and the multi-framework map.

**Checks**

- `cargo test -p iron-auth-core` — 38 unit tests and 9 external flow tests
  passed, 0 failed.
- `cargo test -p iron-auth-axum` — 7 passed, 0 failed.
- `cargo test -p iron --test auth_timestamp_parity` — 1 passed, 0 failed.
- `cargo check -p auth-axum` — pass.
- `cargo clippy -p iron-auth-core -p iron-auth-axum --all-targets -- -D warnings`
  — clean.
- `cargo fmt --all -- --check` — clean.
- `cargo test -p iron --features auth,oauth auth::` — 45 passed, 0 failed.
- `cargo test -p iron --features auth --test auth_schema_parity` — 1 passed.
- `bun run docs` and `bun run check:docs` — current.
- The demo ran at `http://127.0.0.1:3000`. I created an account, signed in,
  opened the account page and signed out in the local browser. The dashboard
  showed `ada@example.com` and `Sign-ins: 1`.
- Full `cargo test --workspace` was not run. The package suites above are the
  evidence; the README total remains package arithmetic.
- Not checked: Actix-web, Poem and Rocket adapters, SQLx stores, the iron
  compatibility wrapper, or any deployment.

**Push**

- Pushed to `origin/main` after rebasing over the newer admin work. The remote
  accepted the Phase 1 vertical; CI was not watched in this session.

**Decisions**

- Phase 1 ships the vertical before the breadth: one core, one host, one demo,
  one set of tests. SQLx and the other hosts stay in their planned phases.
- The session trait is `Send + Sync` because Axum's handler future is `Send`.
- The core never knows about `tower-sessions`; the adapter owns the bridge.
- Remember-token rotation was a follow-up in this preview. It set, expired,
  revoked and version-bound the token, but did not rotate it on resume.
  (Superseded 2026-12-14: `resume` now rotates the token; see `CHANGELOG.md`.)

**Next**

- Add the iron compatibility wrapper over `IronStore` and run the 45 tests
  through it.
- Add the HTTP parity fixture for the Axum and iron routers.
- Then Phase 2: SQLx stores, SeaORM and the remaining hosts.

## Day 3 — December 10, 2026

**Status:** Week 1. Executor hardening for the Phase 1 vertical.

**Changed**

- Moved Argon2 password hashing and verification onto tokio's blocking pool.
  A slow hash no longer occupies an async worker. The unknown-email dummy hash
  is built and verified inside the blocking task too.
- Capped concurrent password tasks at eight with a tokio semaphore. Argon2
  needs about 19 MiB per hash, so without the cap a login burst could start
  hundreds of blocking threads and consume gigabytes. A request now waits for
  a permit before it hashes.
- A failed blocking task is now an internal error on every password path, not
  a wrong password. A runtime failure can no longer count toward a lockout.
- Added two deterministic tests: a thread-id probe proves registration hashing
  and sign-in verification run off the async thread, and a permit test proves
  registration waits when all eight permits are held. This replaced the timing
  test, so the suite got faster as well as stronger.
- Added `tokio` to the core dependencies with the `rt` and `sync` features. The
  core still has no web-framework, SQL or iron types.
- Updated `AUTH_AXUM.md`, `AUTH_CRATES.md`, the core crate docs, the README and
  landing-page totals (2,214) and the Phase 1 status line.

**Checks**

- `cargo test -p iron-auth-core` — 40 unit tests and 9 external flow tests
  passed, 0 failed.
- `cargo test -p iron-auth-axum` — 7 passed, 0 failed.
- `cargo clippy -p iron-auth-core --all-targets -- -D warnings` — clean.
- `cargo fmt --all -- --check` — clean.
- `cargo check -p auth-axum` — pass.
- `bun run docs` and `bun run check:docs` — current.
- `bun run check:links` inspected 24 deployed pages and 750 internal links. The
  five Phase 1 auth pages return 404 because the deployment is behind this
  commit. Local render and internal links are current; the deploy is pending.

**Decisions**

- The core calls `tokio::task::spawn_blocking` directly. Every planned host is
  tokio-based, and a second runtime abstraction would add a seam without a
  second runtime to serve.
- The cap is eight because Argon2 uses about 19 MiB per hash and eight keeps
  the hash memory near 150 MiB on a small host. The queue waits asynchronously;
  it does not hold an async worker.
- A password-task failure fails closed as a 500. It is not a credential answer
  and must not advance the lockout counter.

**Next**

- Add the iron compatibility wrapper over `IronStore` and run the 45 tests
  through it.
- Add the HTTP parity fixture for the Axum and iron routers.

---

## Day 4 — December 10, 2026

**Status:** Week 5. The iron compatibility wrapper and the Axum/iron HTTP
parity harness.

**Changed**

- Added `IronStore`, the core `AuthStore` over iron's `Database`. The rare
  all-or-nothing writes (insert, email change, password change, token
  replace/consume, TOTP upsert) run in one database transaction. Sign-in,
  lockout and below-threshold failed attempts use single-row or ordered writes
  with compensation instead, because `Database::transaction` snapshots the
  whole database. Stored RFC 3339 model timestamps are converted to the core's
  canonical database spelling at the store boundary.
- Added `IronSession`, the core `Session` over iron's session type.
- Added `IronAuth`, which builds the core service over `IronStore` and iron
  sessions and mounts the six preview routes. It uses the same `Auth::handle`
  as the Axum adapter. The old `iron::auth::Auth` and its full route set are
  untouched.
- Re-exported `iron::auth::{IronAuth, IronSession, IronStore}`.
- Added `crates/iron/tests/auth_iron_store.rs`: six store contract tests for
  users, duplicate emails, password-patch rejection, token consume-once,
  sign-in tracking, password and lockout revocation, email-change revocation,
  TOTP upsert and a SQLite duplicate-digest rollback.
- Added `crates/iron/tests/auth_http_parity.rs`: the same HTML and JSON flows
  against `iron-auth-axum` + `tower-sessions` + `MemoryStore` and `IronAuth` +
  iron `SessionStore` + `IronStore`. It compares statuses, redirects, JSON,
  session and remember cookie flags, remember `Max-Age`, the four security
  headers, HEAD bodies, anonymous redirects, remember-cookie resume, the
  404/405 answers and the 64 KiB body cap.
- Added `iron-auth-axum` and `tower-sessions` as dev-dependencies. `iron` now
  depends on `iron-auth-core` behind the existing `auth` feature.
- Updated `AUTH_CRATES.md`, `AUTH_AXUM.md`, the multi-framework status, the
  README and landing-page totals (2,222).

**Checks**

- `cargo test -p iron --features auth,oauth auth::` — 45 passed, 0 failed.
- `cargo test -p iron --features auth --test auth_schema_parity` — 1 passed.
- `cargo test -p iron --test auth_timestamp_parity` — 1 passed.
- `cargo test -p iron --features auth --test auth_iron_store --test
  auth_http_parity` — 6 store tests and 2 parity tests passed, 0 failed.
- `cargo test -p iron-auth-core` — 40 unit and 9 flow tests passed.
- `cargo test -p iron-auth-axum` — 7 passed, 0 failed.
- `cargo clippy -p iron --features auth,oauth --all-targets -- -D warnings` —
  clean.
- `cargo check -p iron --no-default-features --features auth` — pass.
- `cargo fmt --all -- --check` — clean.
- `bun run docs` and `bun run check:docs` — current.
- Not run this slice: `bun run check:links`. The deployment was already behind
  the Phase 1 pages.

**Decisions**

- The compatibility wrapper is a parallel path. Replacing the old `Auth` in
  one step would drop reset, confirmation, magic-link, account and TOTP
  routes that the core does not have yet. The 45 tests stay as the behaviour
  gate until those slices land.
- The session cookie's `SameSite` flag belongs to the host. iron's store
  defaults to `Lax`; the parity test configures `tower-sessions` to `Lax` so
  the two hosts agree.
- `Database::transaction` is a snapshot transaction. It is exact for the
  memory and file adapters and serialises writers; the SQL stores will use
  their own transactions when they land.
- Canonical timestamps are a core public shape. The iron store converts at its
  boundary instead of leaking RFC 3339 into the JSON response.

**Audit follow-up**

- The first pass used `Database::transaction` for every compound write. That
  snapshots the whole database on every sign-in and every failed password.
  Sign-in now inserts the remember token, updates the user, and deletes the
  token if the update fails; lockout revokes remember tokens before it records
  the lock; `update_user` is a single-row write. Rare writes keep the
  transaction.
- `update_user`, `change_email`, `record_sign_in` and `lock_account` now reject
  an `encrypted_password` patch. Only `set_password` may write a hash, so a
  direct store call cannot change a password without revoking remember tokens.
- Added the SQLite duplicate-digest rollback test, remember-cookie resume over
  HTTP, HEAD body parity, anonymous `/auth` and `/auth/account` redirects,
  remember `Max-Age`, and positive security-header assertions.
- Documented that the wrapper serves HTTP only and does not replace
  `install_auth`, `ctx.current_user` or the old service methods yet.

**Next**

- Add the external API fixture for the public `iron::auth` surface.
- Swap `iron::auth` onto the core while keeping the 45 cases and assertions.
- Rotate remember tokens on resume.

---

## Day 5 — December 10, 2026

**Status:** Week 6. Phase 1 core parity.

**Changed**

- Added the full neutral `Auth` service over `AuthStore` and `Session`: mailer
  and Google provider seams, password reset, confirmation, resend, unlock,
  magic links, TOTP enrollment and sign-in, recovery codes, account email and
  password editing, Google one-click, and the matching pages and routes.
- Added `Mailer`, `MemoryMailer`, `NoopMailer`, `GoogleOAuth`, `GoogleApi`,
  RFC 6238 TOTP and the recovery/token helpers as core modules.
- Ported the 45 iron auth behaviours to the core: 25 password/session tests in
  `tests/iron_parity.rs`, 17 Google tests in `tests/google_parity.rs`, one
  credential-race unit test and the two TOTP unit tests. They use only public
  core APIs over `MemoryStore` and `MemorySession`.
- Registration now signs a normal account in and returns 201 over JSON; with
  `confirmable = true` it shows a confirmation message instead. A sign-in may
  replace an existing session, which restores the stale-remember account
  switch. The old iron suite is not edited.
- Google email rehome now goes through `AuthStore::change_email`, so old-address
  reset, confirmation, unlock and magic tokens are revoked in the same write.
  A configured Google client without an injected provider is rejected.
- Extended the TOTP remember test with a fresh post-enrollment token, so it
  proves that `resume` itself refuses a TOTP account.
- Updated the core, crates, Axum and product-map docs and the test totals.

**Checks**

- `cargo test -p iron-auth-core` — 42 unit, 17 Google, 25 password/session and
  9 flow tests passed.
- `cargo test -p iron --features auth,oauth auth::` — 45 passed, 0 failed.
- `cargo test -p iron --features auth --test auth_http_parity` — 2 passed.
- `cargo test -p iron-auth-axum` — 7 passed.
- `cargo test --workspace` — 2,266 (1,080 tests + 1,186 doc examples).
- `cargo clippy -p iron-auth-core --all-targets -- -D warnings` — clean.
- `cargo fmt --all -- --check` — clean.
- `bun run docs` and `bun run check:docs` — current.

**Decisions**

- The core owns the neutral behavior and injects delivery and Google through
  traits; no HTTP client or SMTP client enters the core.
- The iron compatibility wrapper still sets `google: None` and keeps the old
  `iron::auth` paths until the swap. The 45 old tests remain the gate.
- Account sign-in after registration is a route decision; `register` itself
  still has no session argument and remains usable without a browser.

**Next**

- Swap `iron::auth` onto the full core while keeping the 45 cases unchanged.
- Add the SQLx store and the remaining framework adapters.
- Rotate remember tokens on resume.

---

## Day 6 — December 10, 2026

**Status:** Week 6. Phase 1 complete.

**Changed**

- Swapped `iron::auth::Auth` onto the neutral core. The public constructors,
  accessors, seven method groups and return types stay. `Auth` now holds the
  core service, iron's `Database`, the `SessionStore`, the normalized config
  and one `IronStore`.
- Deleted the duplicate iron service and router (`compat.rs` and `account.rs`)
  and the dead implementations in `oauth.rs`, `totp.rs` and `token.rs`.
  `Auth::router` now dispatches every route through the core `handle`,
  including the query parameters on the Google callback.
- Kept the 45 tests unchanged. They drive the real router, cookies, sessions,
  Google seam, TOTP, recovery codes, account editing and the credential race.
- Made the core `finish_sign_in` public for the iron test seam and for a custom
  provider. The wrapper still checks the current user and maps core errors.
- Fixed the Axum adapter to merge the query string into `RequestData::params`,
  as the iron adapter already did. A reset, confirmation, unlock, magic-link or
  Google callback GET now carries its token instead of rendering an empty field.
  Added an adapter test for the reset link.
- Added `crates/iron-auth-api-fixture`, an external crate that uses only the
  public `iron::auth` surface: it destructures both migrations, builds an
  exhaustive `AuthConfig`, calls every method group and type-checks the
  `oauth` paths. It is the signature gate the 45 in-crate tests cannot be.
- Added `AUTH_DEMO.md`, which was linked but missing, and updated the manual,
  crates page, Axum page, product map, landing page and build log.
- Review pass: cut the test-only iron page copy from about 480 lines to the one
  account helper the 45 tests use, removed the extra `IronStore` field from
  `Auth`, reduced the test-only token enum to its one used case, and collapsed
  the duplicate query/form decoding in both HTTP adapters.

**Checks**

- `cargo test -p iron --features auth,oauth auth::` — 45 passed, 0 failed.
- `cargo test -p iron --features auth --test auth_http_parity` — 2 passed.
- `cargo test -p iron --features auth --test auth_iron_store` — 6 passed.
- `cargo test -p iron --features auth --test auth_schema_parity` — 1 passed.
- `cargo test -p iron --features auth --test auth_timestamp_parity` — 1 passed.
- `cargo test -p iron-auth-core` — 42 unit, 17 Google, 25 password/session and
  9 flow tests passed.
- `cargo test -p iron-auth-axum` — 8 passed.
- `cargo test -p iron-auth-api-fixture` and with `--features oauth` — 1 passed
  each; the `oauth` build type-checks the Google surface.
- `cargo clippy -p iron --features auth,oauth --all-targets -- -D warnings` and
  the core/Axum clippy runs — clean.
- `cargo check -p iron --no-default-features --features auth` — pass.
- `cargo fmt --all -- --check` — clean.
- `cargo run -p auth-demo` with curl: register 303 to `/dashboard`, dashboard
  200 with the email, session JSON 200, logout 303, dashboard 302 to login and
  the session user `null`.
- `cargo run -p auth-axum` with curl: register 303 to `/`, home 200 with the
  email, session JSON 200, logout 303, home 200 with the signed-out message and
  the session user `null`.
- `cargo test --workspace --lib --tests` — 1,082 passed, 0 failed.
- `bun run docs` and `bun run check:docs` — current.
- `bun run check:links` — before deploy: 5 failures, because the live site
  returned 404 for `/docs/auth-axum`, `/docs/auth-crates`,
  `/docs/auth-multi-framework`, `/docs/auth-multi-framework-blog` and
  `/docs/auth-build-log`.
- Added the missing `AUTH_AXUM.md` rewrite to `site/render-docs.mjs`. The
  link checker found three rendered links that still pointed at the Markdown
  file instead of `/docs/auth-axum`.
- Deployed `site/public` to the preview and production sites. Production is
  published at `https://iron.freebuff.site`.
- `bun run check:links` after deploy — 24 pages, 1,079 internal links and 13
  external links pass. The five auth pages return 200, and `auth-crates`
  shows `Phase 1 complete`.
- The 1,186 doctests were not rerun in this session. The README total is
  `1,082 + 1,186 = 2,268`; no doc example changed.

**Decisions**

- No second public wrapper named `IronAuth`. The existing `Auth` is the iron
  adapter, so there is one public service and one set of tests. The temporary
  `IronAuth` / `IronSession` names from Day 4 are gone.
- The API fixture enables `oauth` only in its own feature build. The default
  workspace gate keeps the count at the non-oauth surface; the oauth run is a
  separate command in the fixture's test file.
- The temporary `#[cfg(test)]` seams stay crate-private. The fixture proves the
  public surface; it does not call test-only methods.

**Next**

- Add the SQLx store and the remaining framework adapters in Phase 2.
- Rotate remember tokens on resume.

---

## Day 7 — December 10, 2026

**Status:** Week 1. Phase 1 complete. Performance and release polish.

**Changed**

- `Params` now keeps each level in one sorted vector instead of a tree node
  per key, and promotes a level above 32 keys to a `BTreeMap` so wide forms
  stay logarithmic. A simple four-field form allocates 229 bytes, down from 669
  (-66%);
  a nested form allocates 1,466 bytes, down from 3,666 (-60%). Parsing time
  fell 24% for the simple form and 13% for the nested form.
- Empty sessions share one immutable empty data map, and a disabled request log
  no longer allocates a buffer. An anonymous routed request drops from 30 to 27
  allocations.
- Dispatch reuses the method, normalized path and format it already parsed,
  and moves route parameters into the request instead of cloning them.
  A prebuilt routed `GET /` fell from 4.52 to 3.34 µs (-26%); an existing-session
  request fell from 4.45 to 3.49 µs (-21%).
- Release and bench builds use one codegen unit and thin LTO. A 40,000-request
  load phase measured 85,001 requests/s with logging off (from 76,179), and a
  working set of 11.5 MiB (from 19.8 MiB). The client and server shared the host.
- Fresh-eye auth docs pass fixed the `Referrer-Policy` value, query-string
  merging, fixture scope, `current_user` helper name, TOTP/mail dependency and
  release-only store claims.
- Marketing copy, doctrine counts and the site performance panel now use
  1,085 tests, 1,186 doc examples and 2,271 total.

**Checks**

- `cargo test --workspace` — 1,085 tests and 1,186 doc examples pass.
- `cargo test -p iron --features auth,oauth auth::` — 45 pass.
- `cargo test -p iron --features auth --test auth_http_parity` — 2 pass.
- `cargo test -p iron-auth-api-fixture --features oauth` — pass.
- `cargo clippy -p iron --all-targets -- -D warnings` — pass.
- `cargo bench -p iron --bench request`, `--bench alloc`, `--bench load` — completed.
- `bun run check:docs` — current.

**Decisions**

- The 50% aim was met for form-parse allocation bytes (60–66% lower) and nearly
  met for load working set (42% lower). Routed request time fell 26%, not 50%.
  The copy states the measured number instead of the target.
- Release builds take longer because of LTO. The served binary is faster; the
  debug and test profiles are unchanged.

**Next**

- Add the SQLx store and the remaining framework adapters in Phase 2.
- Rotate remember tokens on resume.

---

## Day 8 — December 11, 2026

**Status:** Week 1. Devise hot paths measured and optimized, matching the
hot-reload work.

**Changed**

- API-token auth targets one `last_used_at` write per minute per token, not
  one per successful request. Concurrent first requests can race on that
  write. The digest, expiry, revocation and account state are still checked
  each time. The response keeps the real TOTP status and recovery-code count.
- The recovery-code count is queried only when TOTP is enabled.
- Added a test that API-token auth returns the real TOTP status and recovery-code
  count.
- Added `crates/iron-auth-core/benches/auth.rs` and the `auth` bench target.
  Removed the ignored `tests/bench_evidence.rs`; the benchmark is now the
  evidence.
- Go `MemoryStore` reads use `sync.RWMutex`; session ids and versions use
  `strconv.FormatInt`. Added sequential and parallel `CurrentUser` benchmarks.
- `AUTH.md`, `AUTH_PORTS.md`, `README.md`, the Go manuals and the site now use
  the measured numbers and name the in-repo Go v0.1 scope.

**Checks**

- `cargo test -p iron-auth-core` — pass, including the TOTP projection test.
- `cargo bench -p iron-auth-core --bench auth` — three runs: sign-in 35–41 ms
  p50; `current_user` 1.7–2.3 µs; API-token auth 2.1–3.4 µs.
- `go test ./...` and `go test -race ./...` — pass.
- `go vet ./...` — pass.
- `go test ./auth -run '^$' -bench . -benchmem` — `CurrentUser` 571–589 ns/op,
  2 allocs; parallel 438–461 ns/op; sign-in 43.7 ms/op, 66 allocs.
- `cargo fmt --all -- --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — 2,332 passed (1,146 tests and 1,186 doc
  examples), 0 failed, 43 ignored. The final unit and integration rerun after
  the last code change was `cargo test --workspace --lib --tests`: 1,146
  passed, 0 failed, 2 ignored; the doc examples were unchanged.
- `cargo test -p iron --features auth,oauth auth::` — pass.
- `cargo test -p iron-auth-api-fixture --features oauth` — pass.
- `bun run docs`, `bun run check:docs` and `bun run check:links` — pass; 24
  pages and 1,080 internal links checked.

**Decisions**

- Sign-in stays Argon2id-bound. No cost parameter changed. It is slower than a
  session check because that is the security property.
- The API-token win comes from removing a write per request, not from skipping
  token verification.
- The in-repo Go copy stays v0.1. It has no TOTP, API tokens or account editing.
  Account editing and TOTP are in `ironauth` v0.2.2. API tokens are Rust-only;
  no Go release ships them. The local benchmark measures the session path only.
- The first full workspace run failed 29 doc tests at the linker because `C:`
  was full, not because of the code. I removed Cargo's incremental cache, then reran the
  `iron` docs and the full workspace; both passed.

**Next**

- Add the SQLx store and the remaining framework adapters in Phase 2.
- Keep the auth bench in the release gate.

## Day 9 — December 13, 2026

**Status:** Week 1. Auth request path and documentation.

**Changed**

- Dispatcher: load the current user only when a remember cookie exists. A
  public request that never asks for the user does no auth read.
- `Context::current_user`: cache the answer for one request. `session_mut()`
  clears the cache because the session may change.
- `AuthStore::find_user_with_totp`: read the account and TOTP row together.
  `MemoryStore` takes one lock; a SQL store can use one join; the default
  keeps the old two calls for other stores.
- `Auth::remember_cookie_name`: build the name once and return `&str`. This is a
  breaking return-type change from `String`.
- Updated `README.md`, `AUTH.md`, `AUTH_BLOG.md`, `AUTH_CRATES.md`,
  `AUTH_PORTS.md`, the performance budget and the generated site pages.

**Checks**

- `cargo test -p iron-auth-core` — pass.
- `cargo test -p iron --lib` — 650 pass after the new cache test.
- `cargo test -p iron --test auth_http_parity --test auth_iron_store` — pass.
- `cargo test -p iron-auth-axum -p iron-auth-actix` — pass.
- `cargo clippy -p iron-auth-core -p iron --all-targets -- -D warnings` and the
  two adapter crates — clean.
- Seven interleaved benchmark rounds, 2,000 samples per path: median
  `current_user` 0.73 → 0.61 µs; API-token auth 1.53 → 1.35 µs; sign-in 16.9 →
  17.4 ms, which is noise.
- `bun run docs` and `bun run check:docs` — pass. `bun run check:links` still
  reports three existing 404s for conformance JSON and `DOCTRINE_TASKS.md`.

**Decisions**

- No order-of-magnitude claim. Sign-in is Argon2id-bound and stays there.
- Quote the seven-round medians, not the first single run.

**Next**

- Add the SQLx store and the remaining framework adapters in Phase 2.

## 2026-12-14: the generated auth setup, measured

**Status:** Run on this machine (Windows, Git Bash). Fresh app, fresh target
directory, warm Cargo registry. No step was shortened.

```bash
iron new demo --iron-path <repo>/crates/iron
cd demo
iron generate auth                          # under 1 s
CARGO_TARGET_DIR=<tmp>/target cargo build   # 78 s
./target/debug/demo.exe
```

The development server picks a free port and prints it
(`listening http://127.0.0.1:51033`); read the port from that line. A fresh
app has no `/dashboard`, so the protected page is `/auth/account`.

| Step | Result |
|---|---|
| `GET /` | 200 |
| `GET /auth/account`, signed out | 303 to `/auth/login` |
| `GET /auth/register` | 200, 32-character CSRF token |
| `POST /auth/register` | 303 to `/`, signed in |
| `GET /auth/account`, signed in | 200, "Your account" |
| `GET /auth/api-tokens` | 200 |
| `GET /auth/session` (`Accept: application/json`) | 200, JSON user |

**Elapsed:** 80 s from `iron generate auth` to the signed-in account page,
78 s of it the first build. A cold Cargo registry adds its download time. The
first boot applied all five auth migrations to `db/development.json`, including
`20261214000001 add_auth_totp_last_used_step`.

**Before deploying:** set `base_url`, switch to `install_auth_with_mailer`
(the default discards mail), decide `confirmable`, and give sessions and
throttles a shared store for more than one process.

## 2026-12-18: 1.0.0 closure, reload pass 15 and the revised 2.0 plan

**Status:** iron workspace at 1.0.0 with a local annotated tag; 1.0 board at
36 of 38 cards shipped.

**Changed**

- 1.0.0 freeze (D8): version 1.0.0 across the workspace, `VERSIONING.md`,
  `CHANGELOG.md` and `UPGRADING.md`; 83/83 shared conformance cases pass on
  iron and the in-repo Go host with matching `cases_hash`.
- Reload pass 15: binary-search PE export lookup and route payloads that omit
  unchanged action objects once action slots are confirmed; compile-flag probes
  rejected.
- Site and docs refresh: homepage at v1.0.0, `tasks.html` reads
  `roadmap-1.0.json` directly, `/roadmap-2.0` renders the 19-card board, and
  `ROADMAP_2.0.md` / `roadmap-2.0.json` cap three waves at five active cards
  (A2-14 merged into A2-11; A2-18 deferred out of 2.0).

**Checks**

- Clean controller gate at `109abf9`: 4.0 / 2.1 / 1.6 / 10.0 ms, total
  30.3 ms; all five gate rows and both safety checks pass (local Windows
  reference host, not CI).
- Route run at `0511ae3` (code `109abf9`): 148.0 ms total vs 531.8 ms fallback.
- Soak at `1a95111` (code `109abf9`): nine phases pass, 3,635 concurrent
  requests with 0 bad responses.
- `cargo test --locked -p iron-cli --bin iron dev::` (101 tests) and
  `bun test benchmarks/reload/gate.test.mjs` (11 tests) passed before this
  docs pass; `bun run check:docs` and the local link crawl pass on this tree.

**Open**

- H17 (two external adopters) and D10 (external security review) remain open
  on the 1.0 board.
- The live reload CI job has landed but has not run; A2-08 closes on its first
  green live run.
- The full workspace suite was not re-run on the 1.0.0 tree; the last full run
  was 3,971 tests in 145 suites on 2026-12-14.
- Canonical site deployment is blocked in this workspace: the Sites backend
  returned `environment_not_found` for site id
  `5baa04af-eb1e-4d83-899a-8e64fd23b6c4`, so `https://iron.freebuff.site` still
  serves build `1218d47481fb` (16 December) until the site is deployed from an
  account that owns it.

## 2026-12-18: reload pass 16 (worker lifecycle, multi-controller, memory and idle)

**Status:** iron workspace at 1.0.0; 2.0 board still 3 shipped of 19; local
Windows reference-host evidence updated to pass 16 (`8b7d1d1`).

**Changed**

- Worker policy moved into `WorkerSession` and PE parsing into
  `rustc_worker_pe.rs`; a failed controller hot compile reports the real
  compiler error without retrying the full plugin while keeping the hot plan
  and prestarted replacement worker.
- Hot slices cover every simple controller listed in `src/controllers/mod.rs`
  with fixed shared action slots (up to 256), keep controllers outside the shape compiled
  in the base crate, and re-export app controllers so routes still work.
- The guarded literal fast path accepts decoded same-length plain, escaped and
  raw `str` literals; byte/C strings, raw CR/LF, length changes and
  compile-time uses still compile.
- Worker priority defaults to above-normal (`IRON_DEV_WORKER_PRIORITY`
  overrides) and idle workers stop after `IRON_DEV_WORKER_IDLE_MS` (default
  300000 ms). The soak samples host and both workers, checks no full-plugin
  retry on failed controller edits, and records idle stop/restart.
- Windows E2E test runs two real compiles on one worker PID, checks
  compile-error fallback and prestarted replacement recovery, and checks the
  missing/corrupt-driver-DLL fallback (a corrupt DLL that spawns then exits 2
  on `LoadLibraryW` falls back to normal rustc through the session).

**Checks**

- `cargo test -p iron-cli --bin iron dev::` — 106 passed (includes the Windows
  E2E worker lifecycle test and hot-slice tests).
- Clean ten-phase soak at `8b7d1d1` (default above-normal): 15 unloaded
  controller reloads median 157 ms (rebuild 152.0 ms, compile 149.8 ms), 15
  literal patches median 6 ms, failed controller edit 884 ms with no full
  plugin retry and 241 ms recovery on the prestarted worker, route add/remove
  161/147 ms, 3,095 concurrent requests with 0 bad responses through 8 hot
  compiles (201.8 ms loaded vs 149.8 ms unloaded, ratio 1.35) and 7 literal
  patches, 30-generation combined host+worker memory +3.62 / +2.49 MiB with
  same worker PIDs, idle stop/restart at 10 s (8.8 s observed) with the page
  still 200 and the next edit 225 ms on a new worker; raw
  `benchmarks/reload/results/soak-8b7d1d1.json`.
- Clean normal-priority comparison at `8b7d1d1`: 186.8 ms loaded vs 131.8 ms
  unloaded (ratio 1.42), 3,562 requests, 0 bad; raw
  `benchmarks/reload/results/soak-normal-8b7d1d1.json`.
- Clean route run at `8b7d1d1`: detect 3.0, rebuild 139.1 (compile 138.0),
  swap 1.4, request 4.0 ms, total 147.5 ms against 545.9 ms fallback, all 7
  trials hot; raw `benchmarks/reload/results/routes-8b7d1d1.json`.
- A temporary two-controller app verified controller edits on the hot slice
  (~154 ms and ~145 ms), a same-length literal edit in 1.6 ms, and a route edit
  in 142 ms; the temporary app was removed.
- `bun run docs` and `bun run check:docs` pass on this tree.

**Open**

- Live reload CI job has landed but has not run; A2-08 closes on its first
  green live run.
- Canonical site deployment remains blocked in this workspace as recorded in
  the pass 15 section.

---

<!--
Template:

## Day N — Month DD, YYYY

**Status:** Week N. Phase N.

**Changed**

- ...

**Checks**

- `command` — pass/fail, N tests.

**Decisions**

- ...

**Next**

- ...
-->
