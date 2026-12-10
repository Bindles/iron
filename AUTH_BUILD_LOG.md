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
- Remember-token rotation is a follow-up. This preview sets, expires, revokes
  and version-binds the token, but does not rotate it on resume.

**Next**

- Add the iron compatibility wrapper over `IronStore` and run the 45 tests
  through it.
- Add the HTTP parity fixture for the Axum and iron routers.
- Then Phase 2: SQLx stores, SeaORM and the remaining hosts.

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
