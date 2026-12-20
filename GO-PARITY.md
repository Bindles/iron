# Go parity plan

**Status:** recovered from the 2026-12-15 Freebuff chats and merged into
`Bindles/iron` on 2026-12-15. Checked on 2026-12-15 against canonical
`Bindles/ironauth` main `00e0ee1` (v0.2.2 plus unreleased API-token/throttle/
conformance work) and `Bindles/iron` main `579de68`. **Rechecked 2026-12-20:**
the canonical repository is public at
`https://github.com/Bindles/ironauth`; main is
`d58f4f59d4cd017f397223e688f5fa2212706e4f` (last push 2026-12-16; the `v0.2.2`
tag points at `e828523f931d05958c2449b2550e65b207a63ae3`). On that commit
`go test ./...` and `go vet ./...` pass (63 tests pass, 0 fail, 1 skip; Go
1.27.5 windows/amd64), and the drift test fails against this workspace's
`conformance/vectors.json` because main has the four legacy cases while this
copy adds `scopes-sign-in-and-logout-isolation`.

**A2-05 is in review on canonical PR [#1](https://github.com/Bindles/ironauth/pull/1)**
(branch `feat/scopes`, head `63afe8ae91ac76ea38407e7a66cc210f349a5b00`, five
commits from base `main` `d58f4f5`: shared-vector `3fed8a0`, port `04e59f5`,
benchmarks/tests `f06bc1b`, docs `da15527`, follow-up `63afe8a`; opened 2026-12-20, open and
mergeable clean, **not merged**; `go/v1.0.0` is **not tagged**). The branch
adds scoped auth (`auth/scopes.go` with strict `auth.v2` envelope,
duplicate-key rejection, 16 KiB bound, legacy `user` migration, per-scope
CSRF/rotation/sign-out/stale cleanup and mail/OAuth/TOTP keys), registry and
prefix collision checks, scope config resolution, scoped API-token and
remember-token isolation, default `MinPasswordLength` 15 (breaking change from
12), one-use TOTP replay (`Store.ConsumeTOTPStep`, `User.TOTPLastUsedStep`,
atomic `MemoryStore` compare-and-set, reset on Begin/Disable), the `auth.scopes`
vector and drift sync, scoped conformance runner, and updated docs/site.
Default Go cookies stay `_iron_session` / `_iron_session_remember` for the
`user` scope (named scope `_iron_auth_<scope>_session`), documented against Rust
`_iron_auth_session` in canonical `PARITY.md`. Local Go 1.27.5 windows/amd64
checks pass: `go vet ./...`, `go test ./...`, `go test -race ./...`,
`go test ./conformance` (including `scopes-sign-in-and-logout-isolation`) and
`go test -count=1 -run TestFixtureMatchesRustCheckout -v ./conformance` against
this workspace's vectors; canonical docs/site checks pass. PR check `test` is
success at `63afe8a` (also green at `04e59f5` and `da15527`).
The `63afe8a` follow-up moves the `BenchmarkAPITokenAuthenticate` comment back
above its function, marks the 2026-12-11 reproduction commands as historical,
and references the Rust per-mount throttle test.

`f06bc1b` adds two-scope benchmarks in `auth/bench_evidence_test.go`
(`BenchmarkScopedCurrentUser`, `BenchmarkScopeEnvelopeRead`,
`BenchmarkScopeEnvelopeParse`, `BenchmarkScopeEnvelopeEncode`) and scoped
throttle tests (`TestScopedThrottleAccountBudgetsAreSeparate`,
`TestScopedThrottleIPBudgetIsPerMount`). `da15527` records the 5-run medians in
canonical `PERFORMANCE.md` (Go 1.27.5 windows/amd64, i5-11400: `CurrentUser`
2,741 ns/op, 3,184 B/op, 44 allocs/op; two-scope `ScopedCurrentUser` 3,880
ns/op, 3,888 B/op, 63 allocs/op; envelope read 3,652 ns/op; parse 3,701 ns/op;
encode 1,707 ns/op), states the per-scope throttle behavior shared with Rust in
`PARITY.md`, adds a matching Rust per-mount throttle test
(`t12_scoped_throttle_budgets_are_per_mount` in
`crates/iron-auth-core/tests/scopes.rs` in this workspace branch), and adds
SQLite/Postgres rollback and upgrade notes in `GUIDES.md`. No speedup is claimed.

Still open on A2-05: PR #1 has not merged and `go/v1.0.0` is not tagged;
GSC-25 records the shared session backend as an explicit non-goal for this
release (canonical and branch remain in-memory `SessionStore` only); GSC-24
(scoped throttle tests in Go and Rust) and GSC-27 (scoped benchmarks with recorded machine,
commit and numbers) are done on the PR #1 branch; GSC-28 has legacy-session
upgrade tests and new SQLite/Postgres migration/rollback notes, but no SQL
adapter test exists in the Go module; GSC-29 legacy in-repo `go/` v0.1 copy
reconciliation decision not made; GSC-30 release tag/board closeout pending. **A2-20** stays blocked on the A2-05 merge/tag and on an owner decision
to change `DECISIONS.md` ADR-001, which keeps passkeys/WebAuthn out of scope
for 1.x. The chat plan used card IDs **GSC-00..GSC-30**. The canonical public port contract is
[Bindles/ironauth/PARITY.md](https://github.com/Bindles/ironauth/blob/main/PARITY.md);
the longer public scope design is
[Bindles/iron/AUTH_SCOPES.md](https://github.com/Bindles/iron/blob/main/AUTH_SCOPES.md);
the session envelope spec is
[auth-v2-session-envelope.md](auth-v2-session-envelope.md).

**Two Go copies exist.** The parity target is the canonical
`Bindles/ironauth` package. The older in-repo `Bindles/iron/go/` copy is legacy
v0.1: it predates TOTP and API tokens, already defaults
`MinPasswordLength` to 15, and contains an unpublished `SessionBackend` seam
plus a Postgres reference adapter in `go/auth/postgres/`. The plan below is
checked against canonical `ironauth`; GSC-25 and GSC-29 reconcile the legacy
copy rather than treating it as the target.

**Update 2026-12-18 (GO-AUTH-01, in-repo copy only).** The legacy in-repo
`Bindles/iron/go/` copy now implements scoped auth: `Scope` config,
`DefaultConfigForScope`, `Registry`/`NewRegistry` with startup collision
checks, the `auth.v2` envelope with fail-closed reads, legacy `user`
migration, per-scope CSRF and cookies, the Go fixture's `/admin/auth` scope,
and scope-isolated sign-in, rotation and sign-out. The legacy `auth.scopes`
vector and the new shared case
`conformance/cases/auth/scopes_sign_in_and_logout_isolation.json` pass in Go
and Rust (shared kit 83/83, hash
`3b6db8b7b37837e31140b378b9ea3cfbc29730da9fc27565a67ce6e02dd47004`); `go test
./...` and `go vet ./...` pass. Canonical `Bindles/ironauth` was not edited or
tagged in this pass, so GSC-00..GSC-30 below remained open against it; the
scope-wipe fix lived in the in-repo copy only until the 2026-12-20 PR #1
(`feat/scopes` at `63afe8a`, open, unmerged) ported it to the canonical branch; `63afe8a` fixes the benchmark comment and docs notes. **Update 2026-12-20 (2.0 pass:
A2-04, A2-10, A2-11, A2-12, A2-15, A2-19, GO-04..GO-06).** The shared kit adds
six trace cases, the `devise_for :admins` admin-scope case, three storage cases,
the shared route-check and host HTTP semantics cases and the ORM depth shared
case. Iron and in-repo Go pass at fixture spec 11: 100 cases, 0 failed, 0 skipped
(99 core), with the same `cases_hash`
`e50c85b1d99b928fbd92ef16f3667b7a8fe865e6f2fc1c02df62e3cc75c1ce4a`. The
in-repo Go fixture includes the local disk storage adapter
(`go/conformance/fixture/storage.go`), the static route-check adapter
(`go/conformance/fixture/routecheck.go`) and the reusable `go/host` HTTP router,
request context, JSON error shape and trace middleware (`go/host/*.go`); the
Rust fixture has matching storage, route-check, JSON content type, fallback,
method-not-allowed, request-id echo and trace failure semantics. Shared ORM
cases `orm.validation_contexts_scoped_uniqueness` and
`orm.transaction_callbacks` pass on both hosts; the shared route-check case
`http.route_check` and host semantics case `http.host_semantics` pass on both
hosts; `http.host_semantics` pins exact `Allow` order for `/posts/:id`, and
shared `storage.blob.put_get_delete_and_round_trip` pins `PUT,GET,HEAD,DELETE`
for `/storage/blobs/*` plus bare-wildcard 404. GO-04 (Go HTTP request core parity), GO-05 (Go trace middleware parity)
and GO-06 (shared HTTP/trace negative cases) shipped in-repo on 2026-12-20.
Direct Go and Rust fixture tests also pin `Allow` ordering (`GET,HEAD,PATCH,DELETE`
for `/posts/:id`, `PUT,GET,HEAD,DELETE` for `/storage/blobs/*`), bare wildcard
paths to 404, HEAD trace response bytes to the GET body length, and the table
jobs routes `POST /jobs/run` and `GET /__conformance/jobs`. GO-07 adds Go
remember-token rotation: `Resume` returns `*Resumed` with a replacement token,
the HTTP handler renews the cookie on resume, and the shared rememberable case
checks rotated-token resume and old-token refusal. The Go fixture's
single `featureRouteSpecs()` registry in `routes.go` owns registration,
handlers and trace metadata and is checked two-way against every route in
`conformance/fixture/spec.json` (only `/auth` and `/admin/auth` are approved
root aliases); `trace.go` derives controller, query and route labels from that
registry, and 405 traces keep the route label when the table sets one, with
router fallback labels. Direct Go and Rust fixture tests pin `/auth` and
`/admin/auth` root redirects and the JSON 404 response on trailing-slash
paths; a Go fixture test pins each entry's handler and trace metadata.

**A2-19 Go reload spike (spike only).** A stdlib harness measured restart on
the same port against readiness-gated handoff on a prebuilt Go conformance
fixture (7 trials, Windows amd64, Go 1.27.5): restart had a 70.430 ms median
failed window and 3,109 failed requests; handoff had a 65.508 ms median first
new-generation request and 0 failed requests across 5,143 load requests, with
7/7 held in-flight `POST /files` requests completing with 201 from the old
generation. Verdict: go for process readiness-gated handoff, no-go for
shared-library/in-process Go hot slicing for 2.0. The canonical
`Bindles/gohotreload` repository returned HTTP 404 on 2026-12-20, so no
external library was imported or benchmarked and only the in-repo brief was
reviewed. Cards GO-04, GO-05 and GO-06 are shipped in-repo; GO-RELOAD-01 stays
open pending the canonical repo and GO-RELOAD-02 is parked no-go. No Go
hot-reload implementation is claimed. See [`GO_RELOAD_SPIKE.md`](GO_RELOAD_SPIKE.md)
and `go/spike/results.json`.
`New` and `NewRegistry` share one scope-field resolver that matches Rust
`resolve_scope_fields`: setting `Scope` on `DefaultConfig()` derives
`/<scope>/auth` for a named scope and keeps an explicit non-default prefix
(`TestDefaultConfigWithNamedScopeDerivesPrefixAndCookie`).

**Provenance of the cards:** the session summary preserved the GSC-00..GSC-30
range, the "add `auth.scopes` vectors first" rule, the Go `SignOut` scope-wipe
gap, the `MinPasswordLength` mismatch, the defaults to check, test IDs T1/T3/T7,
and HTTP-only conformance. Cards that directly cover those recorded facts are
GSC-00, GSC-02, GSC-03, GSC-08, GSC-20, GSC-22 and GSC-26. All other card titles
and acceptance lines are proposals to reach the recorded parity goal, not
recovered chat wording. GSC-25 and GSC-27 in particular are derived additions
from the later repo check, and GSC-25 is reconciled below with the legacy
in-repo session backend.

## Goal

Bring Go auth to parity with Rust `iron::auth` under AUTH-01 (`auth.v2`), using
the same shared HTTP conformance cases. Auth cases are HTTP-only; Rust and Go
may use different storage shapes. A feature is supported only when both ports
pass the same case files.

## Scope of this plan

- **Primary:** Go auth parity with Rust scopes: GSC-00..GSC-30.
- **Board gate:** `GO-AUTH-01` on [`KANBAN.md`](KANBAN.md) is the scoped-auth
  claim gate; GSC cards are its working plan in the canonical `Bindles/ironauth`
  repo. The shared vector card `CONFORMANCE-AUTH` on the iron board is the same
  edit as GSC-02 (both copies of `conformance/vectors.json`).
- **Reference:** Rust AUTH-01 subcards `AUTH-01/C-01..C-06` and the `auth.v2`
  spec in [`auth-v2-session-envelope.md`](auth-v2-session-envelope.md). Go work
  follows the fixed Rust contract and shared vectors; do not let Go invent a
  different rule set.
- **Not in this file:** the Go host track (GO-00..GO-03, GO-AUTH-01) and the
  `Bindles/gohotreload` worker rule are recorded in [`KANBAN.md`](KANBAN.md) and
  [`SUBDOCTRINE.md`](SUBDOCTRINE.md). Auth parity uses the existing auth vector
  kit now; it does not wait for the wider conformance kit I-12/I-13/I-21/I-22.

## Recovered facts and current gaps

Checked against canonical `Bindles/ironauth` main `d58f4f5` unless marked
PR #1; PR #1 (`feat/scopes` at `63afe8a`) is **open and unmerged**, so main
rows stay as checked and the PR column/notes mark branch behavior.

| Item | Rust reference | Go on main `d58f4f5` | PR #1 branch / action |
|---|---|---|---|
| Session timeout | 30 min | 30 min | keep aligned; locked by test on PR #1 |
| Remember me | 30 days | 30 days | keep aligned; locked by test on PR #1 |
| Max attempts | 5 | 5 | keep aligned; locked by test on PR #1 |
| Password length | 15–128 | min 12, max 128 | PR #1 raises default minimum to 15 (breaking change noted in CHANGELOG/README); legacy in-repo v0.1 already defaults to 15 but is not the target (GSC-29) |
| Login throttle | 10 per 5 min; IP budget 4× wider | 10 per 5 min; IP budget 4× wider | defaults locked by `TestDefaultConfigMatchesRustParity`; both ports keep one throttle map per `Auth` service/mount, so each scope has separate account and IP budgets. `TestScopedThrottleAccountBudgetsAreSeparate` and `TestScopedThrottleIPBudgetIsPerMount` cover this on PR #1; a shared IP budget across mounts needs an edge limiter |
| TOTP defaults | 30 s, skew 1, 6 digits, 10 recovery codes, 5 min challenge | same | keep aligned; scoped challenge keys on PR #1 |
| Session scopes | AUTH-01 target (`auth.v2`) | absent | PR #1 implements strict `auth.v2` envelope, legacy `user` migration, per-scope entries/CSRF/sign-out/links and registry collision checks; merged claim waits on PR #1 |
| Sign-out | must touch one named scope | destroys whole session; revokes account remember tokens | PR #1 removes only the acting scope's entry, pending challenge and remember tokens (T3/T7 tests); pending merge |
| CSRF | per scope inside envelope | one token per session | PR #1 uses a per-scope token inside `auth.v2` (T6 and HTTP prefix tests); pending merge |
| Legacy flat session keys | `auth.user_id`, `auth.session_version`, `auth.signed_in_at` | same names, one flat map | PR #1 reads as `user` and migrates on next write; pending merge |
| API tokens | hashed, scoped by AUTH-01 | hashed, issue/list/revoke/guard exist, no scope binding | PR #1 scopes token issue/authenticate/guard/revoke to the acting scope (user token fails admin guard; password change/reset revokes only that scope's tokens); pending merge |
| Shared session store | host-supplied seam | canonical `ironauth`: in-memory only, seam not shipped; legacy in-repo v0.1: unpublished `SessionBackend` seam + `go/auth/postgres` example | GSC-25 records shared session backend as an explicit non-goal for this release (documented in canonical README/PARITY/PORTING/GUIDES); legacy seam/copy decision stays in GSC-29 |
| TOTP one-use replay | atomic step consume in Rust; five replay tests | open gap on main: code reusable in ±1 window; legacy v0.1 predates TOTP | PR #1 adds required `Store.ConsumeTOTPStep` + `User.TOTPLastUsedStep`, atomic `MemoryStore` compare-and-set, reset on Begin/Disable, one-use enforcement on sign-in/disable/recovery regeneration and replay tests; pending merge |
| Shared conformance | `conformance/vectors.json` auth cases: four core + `auth.scopes`, all five pass | main: four cases; drift test fails against workspace vectors | PR #1 adds matching `vectors.json` and scoped conformance runner; `go test ./conformance` and `TestFixtureMatchesRustCheckout` pass locally on `da15527` and PR CI `test` is green; canonical `main` stays `go: absent` until merge/tag |
| Legacy in-repo `go/` v0.1 copy | Rust is host one | predates API tokens and TOTP; has unpublished `SessionBackend` + Postgres adapter and min password 15 | GSC-29 still decides sync to canonical or replace with pointer; GSC-25 non-goal covers the shared store seam |

Known Go gaps recorded in the chat were `SignOut` destroying the whole session
(scope-wipe risk under `auth.v2`) and `MinPasswordLength` 12 vs Rust 15. Both
are addressed on PR #1 pending merge. Timeout, remember duration, max attempts
and max password length were already aligned. The gofmt/vet/race suite is the
release check. On PR #1, GSC-24 has Go tests plus a Rust per-mount throttle test
in `crates/iron-auth-core/tests/scopes.rs` (`t12_scoped_throttle_budgets_are_per_mount`),
and GSC-27 benchmarks are recorded in canonical `PERFORMANCE.md` at `f06bc1b`.
SQL adapter upgrade/rollback tests (GSC-28; docs notes added) and the
legacy-copy decision (GSC-29) remain open. The legacy in-repo v0.1 copy's
15-character default and unpublished session backend do not close the canonical
parity gaps.

## Card plan — GSC-00..GSC-30

### Phase 0 — baseline and contract (GSC-00..GSC-03)

| ID | Card | Depends | Done when |
|---|---|---|---|
| GSC-00 | Baseline and gap report | — | Record `Bindles/ironauth` and `Bindles/iron` commit SHAs; run `go test ./...`, `go test -race ./...`, `go test ./conformance` and the Rust auth reference commands; write a checklist mapping every Rust feature/gap to Go. Record the legacy in-repo `go/` v0.1 copy's status for GSC-29. No code change. |
| GSC-01 | Scope config types and validation | GSC-00 | Add scope name, table prefix, per-scope cookie name and route prefix config (or a `ScopeConfig` wrapper); default `user` preserves current behavior; slug/reserved/duplicate validation has unit tests; duplicate scope names, cookie names or prefixes fail at startup. |
| GSC-02 | Shared `auth.scopes` vectors | GSC-00 | Add the scope cases to both copies of `conformance/vectors.json` (canonical `ironauth` copy and matching `Bindles/iron` copy); same edit as board card `CONFORMANCE-AUTH`; drift test (`conformance/sync_test.go`) compares both; both runners execute the cases and fail before implementation. Do not weaken cases to make them pass. |
| GSC-03 | Defaults alignment | GSC-00 | Raise canonical Go `MinPasswordLength` default from 12 to 15 and keep max 128; lock timeout 30m, remember 30d, max attempts 5, throttle 10/5m with IP budget 4×, and TOTP defaults with a Rust/Go parity test; add release note for the default change. Note legacy in-repo v0.1 already defaults to 15; it is not the parity target. |

### Phase 1 — `auth.v2` envelope and session isolation (GSC-04..GSC-10)

| ID | Card | Depends | Done when |
|---|---|---|---|
| GSC-04 | `auth.v2` envelope codec | GSC-01 | Parse and serialize one JSON string `{ "v": 2, "scopes": { name: { user_id, session_version, csrf, started_at } } }` with strict field/type validation, 16 KiB maximum size, canonical decimal string user id, non-negative version, non-empty csrf and integer started_at; malformed, missing fields, wrong types, duplicate keys and unsupported versions fail closed. Tests U1–U10, U17. |
| GSC-05 | Legacy read and migration | GSC-04 | When `auth.v2` is absent, read `auth.user_id`, `auth.session_version`, `auth.signed_in_at` and legacy CSRF as `user`; when `auth.v2` is present but malformed, never fall back to legacy keys; next auth write emits `auth.v2` only and removes legacy keys; non-auth session keys stay untouched. Tests U11–U13, T9. |
| GSC-06 | Scope-aware session helpers | GSC-04 | Add scope read/write/remove/CSRF helpers backed by the envelope; existing default-scope helpers map to `user`; app session values stay outside the envelope; envelope is parsed once per request and committed atomically. Unit tests cover helper isolation. |
| GSC-07 | Per-scope rotation | GSC-06 | Rotate session id and only the acting scope's CSRF/started_at; snapshot and restore the complete envelope if regeneration drops data; other scopes remain byte-stable. Tests U14, U16, T4. |
| GSC-08 | Scope-only sign-out and stale cleanup | GSC-06 | Replace destructive `SignOut` with a scope-aware operation that removes only the named scope entry, clears only that scope's remember cookie/tokens and does not destroy the whole session or revoke other scopes' tokens; `ClearStale` cleans only the stale scope; last sign-out leaves an empty valid envelope. Tests U15, T3, T7. |
| GSC-09 | Per-scope cookies and prefixes | GSC-01, GSC-06 | Cookie names are `_iron_auth_session` for `user` and `_iron_auth_<scope>_session` for named scopes (remember names derived); route prefix is `/auth` for `user` and `/<scope>/auth` for named scopes; duplicate names/prefixes fail startup; all redirects, forms, account links and mail links use the scope prefix. Tests T2, T10. |
| GSC-10 | Per-scope CSRF enforcement | GSC-06 | CSRF token lives in each scope entry; forms and JSON requests validate against the acting scope; a token from the user mount fails on the admin mount; `/session` and scoped endpoints return the acting scope's token. Tests U17, T6. |

### Phase 2 — scope operations and storage (GSC-11..GSC-19)

| ID | Card | Depends | Done when |
|---|---|---|---|
| GSC-11 | Scope registry and multi-mount service | GSC-01, GSC-09 | A registry holds one `Auth` per scope, each with its own store, mailer, config, cookies and route prefix; existing `auth.New` / handler behavior maps to `user`; unknown scope is a startup error; two scopes mount and register/sign in independently in one server; existing single-scope handler behavior is unchanged. |
| GSC-12 | Scoped store contract and memory store | GSC-01, GSC-11 | Bind each scope to its own store/table prefix; memory store isolates scopes; document SQL prefix rule (`<scope>_` for every table and index; default `user` keeps current names) and migration example in GUIDES; tests prove the same email has separate accounts in two scopes. Tests T8. |
| GSC-13 | Scoped sign-in, current user and resume | GSC-07, GSC-11, GSC-12 | Password, magic, Google, TOTP and reset sign-in paths write only the acting scope entry; `CurrentUser` reads only the requested scope; `Resume` uses the scope's remember cookie/token/version; a cookie from another scope cannot authenticate. Tests T1, T2, T4, T8. |
| GSC-14 | Scoped API tokens | GSC-11, GSC-12, GSC-13 | Issue/list/revoke and `AuthenticateAPIToken`/`RequestGuard` bind to a scope; wrong-scope token returns 401, not 403; per-scope token tables; password change/reset revokes only that scope account's tokens. Tests T5. |
| GSC-15 | Scoped TOTP state | GSC-06, GSC-13 | TOTP challenge keys and pending state are scoped; enrollment, confirm, sign-in, disable and recovery-code regeneration only touch the acting scope; remember-cookie refusal when TOTP is on remains per scope. Tests cross-scope challenge isolation. |
| GSC-16 | Scoped recovery, confirmation, unlock, magic and mail | GSC-09, GSC-11, GSC-12 | Tokens and account lookups are scope-bound; mail links use the scope's BaseURL/path prefix; same email can reset/confirm in each scope independently; enumeration-safe answers remain identical. Tests T10 and link-prefix assertions. |
| GSC-17 | Scoped Google OAuth | GSC-11, GSC-13 | OAuth state/verifier live inside the acting scope; callback path and client config are per scope; linking only uses accounts in that scope; nil Google config removes routes for that scope; no cross-scope adoption. Tests both scopes. |
| GSC-18 | Scoped account editing and deletion | GSC-11, GSC-13, GSC-14 | Email/password/Google-disconnect/TOTP management acts only on the scope's account; when Rust AUTH-18 account-deletion contract lands, require password and revoke only that scope's sessions, remember tokens, API tokens and TOTP; other scope account untouched. Tests isolation. |
| GSC-19 | Remember-token isolation | GSC-08, GSC-09, GSC-13 | Remember cookies/tokens are per scope; issuing a new token retires only the previous token for that account in that scope; sign-out clears only the acting scope's remember token; TOTP-enabled refusal is per scope; stale cookie never affects another scope. Tests T3, T7, T10. |

### Phase 3 — conformance, hardening and release (GSC-20..GSC-30)

| ID | Card | Depends | Done when |
|---|---|---|---|
| GSC-20 | `auth.scopes` conformance green | GSC-02..GSC-19 | All shared scope vectors pass in Go and in the Rust reference; runners report per-case results; drift test passes; no case is weakened or skipped. `go test ./conformance` and Rust conformance pass. |
| GSC-21 | Docs and feature matrix | GSC-20 | Update `PARITY.md` feature matrix (Go scopes pass, remaining gaps named), README, GUIDES (scoped schema/migration), PORTING, CHANGELOG and site docs; keep HTTP-only and storage-difference notes. Doc link checks pass. |
| GSC-22 | Cross-scope security sweep | GSC-20 | Consolidate negative tests for sessions, CSRF, API tokens, remember cookies, reset/confirm links, OAuth state, TOTP challenges and legacy migration; include a server-side `session_version` bump and timeout in one scope leaving the other scope signed in (T4 both directions); map T1–T10 to tests; `go test -race ./...` passes. |
| GSC-23 | Fail-closed robustness and fuzz | GSC-04, GSC-20 | Table/fuzz tests for malformed, truncated, oversized, duplicate-key and unsupported-version envelopes; no panic, no partial auth, no legacy fallback; concurrent sign-in/sign-out writes preserve other scopes; the 16 KiB envelope bound is enforced. |
| GSC-24 | Per-scope throttles | GSC-11, GSC-13 | Scope account throttle keys so the same email in two scopes has separate account budgets; agree and test the IP-budget scope behavior with Rust so a second mount cannot reset an attacker's budget without a decision; race tests pass. |
| GSC-25 | Shared session store seam (proposed) | GSC-06 | Add a `SessionBackend` persistence interface behind canonical `SessionStore` with one reference shared backend (for example a SQL/Postgres example) that passes expiry, rotation, atomic envelope write and save-failure rollback tests. The legacy in-repo `go/auth` v0.1 copy already has an unpublished `SessionBackend` seam and `go/auth/postgres` reference adapter; GSC-29 decides whether to port/reuse it or replace the legacy copy. If deferred, record it as an explicit non-goal and leave the gap open in `PARITY.md`; do not mark the card done by docs alone. |
| GSC-26 | TOTP one-use replay parity | GSC-15, GSC-20 | Implement the Go change from `PARITY.md`: add `TOTPLastUsedStep`, atomic `ConsumeTOTPStep`, step return from verification, reset on begin/disable, helper used by sign-in/disable/recovery regeneration, memory store + SQL schema/docs updates; add the seven tests named in PARITY.md; tests fail before the fix and pass after; close the gap in PARITY.md. |
| GSC-27 | Scoped performance check | GSC-20 | Benchmark `CurrentUser` and the scoped envelope path with `go test ./auth -run '^$' -bench . -benchmem`; record machine, commit and numbers in PERFORMANCE.md; do not claim a speedup without measurement. |
| GSC-28 | Upgrade and rollback tests | GSC-05, GSC-20 | Prove an existing flat session reads as `user` and migrates on next write with no forced logout; single-scope apps keep tables, routes and cookies; new-scope migration/rollback only touches that scope's tables and indexes; document both SQLite and Postgres notes. |
| GSC-29 | Cross-repo sync and drift removal | GSC-20 | Decide the older `Bindles/iron/go/auth` v0.1 copy: sync it to canonical `Bindles/ironauth` or replace it with a pointer and remove stale duplicate tests; account for its unpublished `SessionBackend`/`go/auth/postgres` seam when choosing; ensure both copies of `conformance/vectors.json` stay identical via drift test; point iron docs at the canonical Go module. |
| GSC-30 | Release, evidence and board close-out | GSC-20..GSC-29 | Tag the next `ironauth` release; update CHANGELOG, PARITY.md, README, GUIDES, site; record commands and exit codes; update `Bindles/iron` `KANBAN.md` `GO-AUTH-01`, `AUTH_SCOPES.md`, `BATTERIES.md` and `CONFORMANCE.md` to show Go scope parity and the remaining explicit gaps. |

## Suggested order and gates

1. Do not start Go envelope/adapters before GSC-01 contract review agrees with
   Rust `AUTH-01/C-01..C-06` and GSC-02 vectors exist.
2. The GSC-02 `auth.scopes` vectors are in both copies and pass in Rust
   AUTH-01; they stay red in Go until GSC-20. Red is honest evidence, not a
   failure to hide.
3. Land envelope core (GSC-04..GSC-10) before scope operations; keep shared
   files serial within each wave.
4. Auth parity uses the existing `conformance/vectors.json` auth kit now; it
   does not wait for wider conformance kit cards I-12, I-13, I-21 or I-22.
5. Run full `go test ./...`, `go test -race ./...`, `go test ./conformance`
   plus Rust reference commands after integration and record exit codes.
6. Keep the one-owner-per-file, waves-of-at-most-six rule from `KANBAN.md`.

## Verification commands

```bash
# Go (canonical ironauth)
cd path/to/ironauth
go test ./...
go test -race ./...
go test ./conformance

# Rust reference (iron)
cd path/to/iron
cargo test -p iron-auth-core
cargo test -p iron-auth-core --test conformance
```

A contract change is not complete until both ports have a test that fails
before the change and passes after it. A new case that only one port runs is a
parity gap, not a feature.

## Related Go host work (not part of this auth plan)

The Go host cards (GO-00..GO-03), the public board gate GO-AUTH-01, and the Go
hot-reload worker rule (`Bindles/gohotreload`; one `Worker` interface, process
and shared-library backends, default by measurement, same 270 ms reload bar) are
recorded in [`SUBDOCTRINE.md`](SUBDOCTRINE.md) and [`KANBAN.md`](KANBAN.md).
GO-00 (Go runner) and GO-01 (Go fixture) landed on 2026-12-16, GO-02 (one
battery in Go) landed on 2026-12-17 and GO-03 (trace events and the fixture
`trace` capability) landed on 2026-12-17, and the AUTH-14 Devise test wave
added 13 Devise-sourced auth cases with Go `mail` capability support on
2026-12-18; AUTH-14 positive unlock added a 14th case under fixture spec v10
with `auth.maximum_attempts` 2 and unlock clearing the account login throttle,
AUTH-14 timeoutable added a 15th case under fixture spec v10 with the
Rust `Auth::with_clock` host clock seam in the core and fixture (Go uses
`Config.Now`), and AUTH-14 positive confirmation added a 16th case at fixture
spec v11 with `auth.confirmable: false`, the `POST /__conformance/auth/confirmable`
control route, confirmation mail token capture and sign-in after confirmation.
The O-02 first Rails ORM wave added 14 Rails ActiveRecord
8.1.4.1-sourced or adapted ORM cases on 2026-12-18, and the in-repo Go scoped
auth work landed on 2026-12-18. The shared fixture now covers 100 cases (auth,
ORM, audit, flags, tenancy, webhooks, media, storage, jobs, six trace cases,
HTTP route check and host semantics, and the ORM depth cases) and all 100 pass
on Go and iron at fixture spec 11 (99 core, 100 with `--level all`, same
`cases_hash` `e50c85b1d99b928fbd92ef16f3667b7a8fe865e6f2fc1c02df62e3cc75c1ce4a`). GO-07
lands Go remember-token rotation parity: `Resume` consumes the presented
token, issues one replacement token and returns `*Resumed`; the HTTP handler
sends the rotated cookie once; the shared rememberable case proves rotated
resume and old-token refusal on both hosts. AUTH-14 stays partial because
the real Rails/Devise suite remains open; the shared positive unlock,
timeoutable and positive confirmation cases and `devise_for :admins`
admin-scope case pass on both hosts. O-02 stays partial because only the
first 14 shared Rails ORM cases are ported or adapted, the second wave (31
direct `iron::orm` Rails tests in `crates/iron/tests/rails_orm_port.rs`) is
Rust-only and the wider Rails suite and direct-runner gaps remain open; the
A2-11 slice adds direct memory/SQLite tests and a shared ORM case. The in-repo
Go copy passes both `auth.scopes` vectors under `GO-AUTH-01`; the canonical
`Bindles/ironauth` scoped port is in review on PR #1 (branch `feat/scopes` at
`63afe8a`, five commits from base `d58f4f5`; open, mergeable, not merged and `go/v1.0.0` not
tagged). PR #1 passes local `go vet ./...`, `go test ./...`, `go test -race
./...`, `go test ./conformance` and the drift test against this workspace's
vectors, and PR check `test` is green at `63afe8a`. GSC-25 is an explicit
non-goal (in-memory sessions only); GSC-24 (Go and Rust scoped throttle tests) and GSC-27
(benchmarks recorded in canonical `PERFORMANCE.md` at `f06bc1b`) are done on
the branch, while GSC-28 (SQL adapter tests still absent; notes added), GSC-29
and GSC-30 (merge/tag) remain open. See [`go/conformance/README.md`](go/conformance/README.md) and
canonical [PR #1](https://github.com/Bindles/ironauth/pull/1). GSC-00..GSC-30
cover auth parity only. GSC-29 covers cross-repo cleanup of the older
`Bindles/iron/go/auth` v0.1 copy. The A2-19 spike defines Go host HTTP/trace
parity cards GO-04..GO-06 (shipped in-repo on 2026-12-20) and the
process-handoff cards GO-RELOAD-01/02 (GO-RELOAD-01 open pending the canonical
repo, GO-RELOAD-02 parked), and no Go passkey claim is made (A2-20 is blocked
on A2-05 merge/tag and an ADR-001 owner decision).

## What was not preserved

The session summary did not keep the original titles or detailed acceptance
lines for GSC-00..GSC-30. This file restates them from the known gaps, the
Rust/Go code at the commits named above, and the shared conformance rules.
Treat the IDs and phases as the recovered plan; treat the per-card text as the
written plan to refine when the work starts.
