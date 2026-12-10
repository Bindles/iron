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
