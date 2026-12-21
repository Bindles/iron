# BATTERIES.md

**Tiny Iron · the complete batteries map**

Status: v1.0, 2026-12-14. Grounded in `origin/main` `08eaa9e`. The test counts
are the last full workspace gate: 3,971 passing, 0 failures in 145 suites,
2026-12-14.

**2026-12-20 Iron 2.0 pass:** the shared kit passes 100/100 cases on iron and
in-repo Go under fixture spec v11 (99/99 core, same `cases_hash`
`6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`);
storage, six trace cases, host HTTP semantics, route-check, ORM depth,
admin-scope and AUTH-14 positive unlock and timeoutable cases are covered. GO-04, GO-05 and GO-06 shipped in-repo in
`go/host`, and GO-07 shipped Go remember-token rotation and shared rememberable
rotation checks. The
passkey ceremony and reload gate pass locally and in live CI at commit
`f4d513c` on 2026-12-20 (Passkey ceremony run `50629977190`; CI Reload gate
job `156226328109` in run `50629977150`: 11 gate tests, live medians detect
1.0, rebuild 1.3, swap/warm 1.5, paint 10.0 ms, total 12.9 ms vs 270 ms, both
safety checks, `reload-live` artifact), deploy/smoke passes locally (Docker
build unverified), the Go reload spike is complete but the canonical brief
returned 404 (`GO_RELOAD_SPIKE.md`), and provenance is an unsigned full-source
snapshot plus built CLI checksums on clean-commit records with a records-only
follow-up (`release/README.md`).
A2-12 and A2-21 are shipped; A2-06 and A2-08 are shipped; A2-19 stays open on
the canonical brief. A2-05 is in review on canonical `Bindles/ironauth` PR #1
(branch `feat/scopes`, head `63afe8a`, five commits from base `main` `d58f4f5`:
`3fed8a0`, `04e59f5`, `f06bc1b`, `da15527`, `63afe8a`; open and mergeable, not merged,
`go/v1.0.0` not tagged): scoped auth, `auth.scopes` vectors/drift sync, default
`MinPasswordLength` 15, one-use TOTP replay, scoped throttle tests and scoped
benchmarks (`f06bc1b`), docs (`da15527`) and follow-up `63afe8a` pass local Go checks (full suite at `f06bc1b`, focused at `63afe8a`) and PR CI
`test` at `63afe8a` (also green at `da15527`); GSC-24 (Go tests plus Rust per-mount test `t12_scoped_throttle_budgets_are_per_mount` in `crates/iron-auth-core/tests/scopes.rs`, passing locally) and GSC-27 are done on the branch, GSC-25 is an
explicit non-goal (in-memory sessions only), GSC-28 has new SQL notes but no
SQL adapter test, and GSC-29/30 stay open. A2-20 stays blocked on A2-05
merge/tag and an ADR-001 owner decision that keeps passkeys out of scope for
1.x.

This file is the source of truth for what ships, what is missing, and what
"done" means. It is the batteries half of the doctrine. The product half is
[`SUBDOCTRINE.md`](SUBDOCTRINE.md); the work order is
[`KANBAN.md`](KANBAN.md).

**The one rule.** A battery is a capability an application can add or remove
without editing its own code. If adding it changes the app's architecture, it
is not a battery; it is part of the core.

---

## 0. What a battery is

A battery is one app capability. It has one crate, one import path, one
generator and one doc page. A generated app turns it on. You can remove it in
one line.

A battery is **not** the HTTP core, the view engine, the CLI, hot reload, the
model derive or the conformance kit. Those are infrastructure. They ship with
iron and are not optional.

**The difference that matters:** infrastructure is the shape every app has.
A battery is a shape an app may choose. Auth, mail, jobs and storage are
batteries. The router and the ORM are not.

## 1. Status legend

| Mark | Meaning |
|---|---|
| ● | The crate or module exists in the tree. Parity is not implied. |
| ◐ | It exists, but a named part is missing. |
| ○ | Not found. Planned or out of scope. |
| — | Infrastructure, not a battery. |

A `●` is a code fact. It is not a claim that the battery passes conformance,
has a generator, or appears in a proof app. Those are separate checks in the
contract below.

## 2. The battery contract

Every battery must meet all eight rules. The rules are the doctrine; the crate
is just the current implementation.

1. **One crate, one path.** `iron::auth`, `iron::mail`, `iron::storage`. The
   facade re-exports it behind a feature. A battery with two import paths is
   two batteries.
2. **One line to add, one line to remove.** No app code changes when it goes.
   The feature flag is the seam; the app names the capability, not the
   implementation.
3. **One generator.** `iron g auth`, `iron g scaffold`, `iron g mail`. A
   battery that needs hand-wiring in every app is not finished.
4. **One doc page.** It fits on one screen: what it does, one example, how to
   remove it, what it costs.
5. **Shared conformance cases.** If it has behaviour, it has cases in
   [`CONFORMANCE.md`](CONFORMANCE.md). A battery that only has unit tests has
   not proven the host contract.
6. **Trace events.** If it runs per request or per job, it shows in the trace
   defined by [`TRACE.md`](TRACE.md). A battery that hides its work breaks the
   "every request shows its path" promise.
7. **A dependency budget.** The crate lists its dependencies and why. A new
   dependency needs a line in the doc page, not a surprise in `Cargo.lock`.
8. **No hidden global state.** No surprise threads, no implicit singletons, no
   state that survives a hot reload unless the doctrine says the host owns it.

### Definition of done

| Check | Proof |
|---|---|
| Crate | `cargo build -p <crate>` |
| Path | `use iron::<name>` works with the feature on |
| Feature | On in the generated app; off in a minimal build |
| Generator | Creates a working example in a fresh app |
| Docs | One page, one example, one removal note |
| Cases | Runs in the conformance kit |
| Trace | Emits the agreed events |
| Removal | Delete the feature; the app still builds and tests pass |
| Reference app | Used by at least one proof app |
| Doctor | `iron doctor` reports its state |

A battery is not done because the crate compiles. It is done when the removal
test and the shared cases both pass.

## 3. The map

### 3.1 Data and models

| Battery | Path | Rails equal | Owns | State |
|---|---|---|---|---|
| `iron::orm` | `crates/iron/src/orm/`, `crates/iron-derive` | Active Record | models, queries, associations, validations, callbacks, transactions | ● |
| `iron::migrations` | `crates/iron/src/orm/migrations.rs` | ActiveRecord::Migration | schema changes, reversibility, rollback, status | ● |
| `iron::seeds` | `crates/iron-cli/src/seed.rs`, generated `src/db/seeds.rs` | `db/seeds.rb` | sample data, idempotent seed command | ● |
| `iron::pagination` | `crates/iron-pagination` | Kaminari | page, per, links, counts | ● |
| `iron::search` | `crates/iron-search` | Ransack, pg_search | filters, full text, ranking | ● |
| `iron::soft_delete` | `crates/iron-soft-delete` | Discard | `deleted_at`, default scope, restore | ● |
| `iron::state` | `crates/iron-state` | AASM | guarded transitions, history | ● |
| `iron::money` | `crates/iron-money` | money-rails | amount, currency, formatting | ● |
| `iron::slug` | `crates/iron-slug` | friendly_id | slug generation, history | ● |
| `iron::audit` | `crates/iron-audit` | PaperTrail | change log, who, when | ● |
| `iron::tenancy` | `crates/iron-tenancy` | acts_as_tenant | tenant scope, isolation | ● |

`iron::orm` and `iron::migrations` are modules of the `iron` crate, not separate
crates. That is deliberate: the derive and the query builder share types, and
splitting them before ORM-06 would duplicate the seam.

### 3.2 Identity and access

| Battery | Path | Rails equal | Owns | State |
|---|---|---|---|---|
| `iron::auth` | `crates/iron-auth-*`, facade in `crates/iron/src/auth.rs` | Devise | sessions, registration, reset, confirm, lock, remember, TOTP, magic links, API tokens | ◐ |
| `iron::policy` | `crates/iron-policy` | Pundit | policies, scopes, authorize | ● |
| `iron::throttle` | `crates/iron-throttle` | Rack::Attack | rate limits per key | ● |
| `iron::tokens` | inside `iron-auth-core/src/api_token.rs` | `has_secure_token` | hashed bearer tokens, scopes, rotation, last used | ● |

`iron::tokens` is not a separate battery. It ships inside auth and inherits the
auth feature. Do not split it: the token table and the user table share a
scope.

### 3.3 Delivery

| Battery | Path | Rails equal | Owns | State |
|---|---|---|---|---|
| views and assets | `crates/iron/src/view/` | Action View | templates, layouts, partials, assets | ● |
| `iron::mail` | `crates/iron-mail` | Action Mailer | messages, transports, templates | ● |
| `iron::notifications` | `crates/iron-notifications` | Noticed | in-app, mail, realtime notifications | ● |
| `iron::cable` | `crates/iron-cable` | Action Cable | websockets, channels, broadcast | ● |
| `iron::webhooks` | `crates/iron-webhooks` | — | outbound delivery, signatures, retries | ● |
| `iron::storage` | `crates/iron-storage` | Active Storage | disk, memory, S3 (SigV4), signed URLs, attachments | ◐ shared storage cases pass on both fixtures; live S3 bucket unverified (I-25) |
| `iron::media` | `crates/iron-media` | variants | image variants, metadata | ● |
| `iron::admin` | `crates/iron-admin` | ActiveAdmin | CRUD dashboard | ● |
| `iron::health` | `crates/iron-health` | `/up` | liveness, readiness | ● |
| `iron::i18n` | `crates/iron-i18n/` | rails-i18n | locales, catalogs, interpolation, plural rules, fallback | ● |

**Notifications ship (B-03).** `crates/iron-notifications` delivers one
`Notification` to an in-app `MemoryStore`, `iron-mail` and `iron-cable` with
per-channel outcomes, failure isolation, optional `iron-i18n` rendering and
`Notifier::notify_later` through `iron-jobs`; 22 tests and 52 doctests pass
(2026-12-17).

**i18n ships (B-01).** The shared engine is `crates/iron-i18n`, used through
`iron::view::i18n` and `iron_view::i18n`. Catalogs, interpolation (including
`%%`), nine plural rules and fallback are tested; the contract is
[`I18N.md`](I18N.md). Auth mail uses the same engine and ships English and
Polish catalogs plus text and HTML templates (AUTH-11, 2026-12-17); an
application can merge its own catalog over the built-ins with
`Auth::with_mail_translations`.

### 3.4 Work and scale

| Battery | Path | Rails equal | Owns | State |
|---|---|---|---|---|
| `iron::jobs` | `crates/iron-jobs` | Active Job + Sidekiq | enqueue, adapters, retries, run | ● |
| `iron::schedule` | `crates/iron-schedule` | cron | recurring jobs, cron syntax, one leader | ● |
| `iron::cache` | `crates/iron-cache` | `Rails.cache` | memory, file, fetch, expiry | ● |
| `iron::flags` | `crates/iron-flags` | Flipper | flags, actors, rollout | ● |
| `iron::guard` | `crates/iron-guard` | Rack::Attack core | token bucket, idempotency records | ● |

`iron-jobs` has jobs, queues, retries, durable `FileAdapter` records and the
`ScheduledJobHook` bridge. `iron-schedule` is its own battery (B-02, landed
2026-12-17): 5-field cron syntax, fixed and caller-supplied DST zones, a file
leader lease with fencing, atomic persisted cursors and explicit
`Skip`/`RunOnce`/`RunAll` missed-run reports. It depends on jobs through the
hook, not the other way around: 89 tests and 49 doctests pass. Audit hardening
at `05c5c0c` adds long `next_n`, lease renewal before each hook and save,
retry of failed occurrences and timezone-rule fingerprints.

### 3.5 The dev loop (tools, not batteries)

| Tool | State | Notes |
|---|---|---|
| `iron dev` | ● | Build and run, watch, template reload |
| Hot reload | ● | Generation swap; clean reference-host controller run at `109abf9` measured detect 4.0, rebuild 2.1 (literal-patch median; trial 1 worker rebuild 180.3 ms; trials 2-7 1.7-2.6 ms), swap/warm 1.6, paint 10.0 (two-frame diagnostic 25.0; detect outliers 53 and 67 ms), total 30.3 ms; all five gate rows and both safety checks pass. Route hot slice at `0511ae3` (code `109abf9`): 148.0 ms total vs 531.8 ms full-plugin fallback. Soak at `1a95111` (code `109abf9`) passed nine phases: 3,635 concurrent requests, 0 bad responses, +1.38 MiB working / +1.48 MiB private. Local Windows runs; 2026-12-20 local gate tests 11 pass and latest gate passes at 30.3 ms vs 270 ms; live CI Reload gate job 156226328109 in run 50629977150 passed on windows-latest at commit f4d513c (11 gate tests; live medians detect 1.0, rebuild 1.3, swap/warm 1.5, paint 10.0, total 12.9 ms vs 270 ms; both safety checks; reload-live artifact uploaded) |
| Trace and viewer | ● | V-01 to V-05 and V-04T: `iron-trace`, dev endpoint, viewer and `iron trace` |
| Error overlay | ◐ | Build errors shown; runtime error file/line is H-03 |
| Generators | ● | G1/G2 gaps; see the board |
| Console | ● | Typed command set, not a Rust REPL |
| Doctor and check | ○ | H-04 |
| Conformance kit | ◐ | Auth vectors exist; runner core (I-12), shared schemas/spec/cases (I-02), fixture shell (I-13), iron host adapter (I-21), full fixture (I-22), P-01 audit host adapter/fixture spec v2, P-02 flags host adapter/fixture spec v3, P-03 tenancy host adapter/fixture spec v4, P-04 webhooks host adapter/fixture spec v5, P-05 media host adapter/fixture spec v6, P-06 jobs host adapter/fixture spec v7, GO-00 Go runner, GO-01 Go fixture, GO-02 one battery in Go, GO-03 Go trace events, GO-04 Go HTTP host core, GO-05 Go trace middleware, GO-06 shared HTTP/trace negative cases, GO-07 Go remember-token rotation, AUTH-14 positive unlock, timeoutable and positive confirmation and the partial AUTH-14 Devise test wave and partial O-02 Rails ORM test waves landed (14 shared Rails cases plus 31 direct iron::orm Rails tests on memory and SQLite); the iron host passes 100/100 with `--level all` (99/99 core under fixture spec v11; including the four `vectors.json` auth cases ported to `conformance/cases/auth`, the scoped auth case, the `devise_for :admins` admin-scope case, 16 Devise-sourced auth cases for registerable, recoverable, confirmable, lockable, rememberable, trackable and timeoutable, six trace cases, three storage cases, the shared route-check and host HTTP semantics cases, two ORM depth cases (scoped uniqueness/contexts and transaction callbacks), 14 Rails ActiveRecord 8.1.4.1-sourced or adapted ORM cases (11 direct ports, 3 documented adaptations) for persistence, timestamps, queries, associations and validations, and five shared cases each for audit with `then.audit`, flags with `then.flags`, tenancy, webhooks, media and jobs); the Go runner loads the same files (same `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`) and its fixture passes all 100 shared cases (0 failed, 0 skipped), including the audit, flags, tenancy, webhooks, media and jobs adapters, the `mail` capability and mailbox routes, the `trace` capability and host middleware, the `/admin/auth` admin scope, the storage, route-check and host HTTP semantics adapters and auth users synced with the `users` table; canonical `Bindles/ironauth` GSC-00..GSC-30 (the in-repo `go/` port passes both scopes vectors under GO-AUTH-01, including the legacy auth.scopes vector), the open AUTH-14 part (real Rails/Devise suite), the wider O-02 Rails ORM suite and direct-iron gaps remain open |
| Deploy | ● | `iron deploy:init` and `iron smoke` landed 2026-12-20 (A2-17); generated-app smoke passes locally; Docker image build unverified |

### 3.6 Proof apps

| App | Proves | State |
|---|---|---|
| `examples/reference` | the four speed numbers | ● |
| `examples/blog` | ORM, auth, mail, storage, i18n | ● |
| `examples/saas` | tenancy, policy, jobs, schedule, webhooks | ● |
| `examples/api` | tokens, throttle, search, notifications, trace | ● |

`examples/blog` is the end-to-end proof of ORM, auth, mail, storage and i18n;
its `tests/mail.rs` runs the forgot and reset pages through
`iron_mail::AuthMailer` over `TestTransport` and checks the text and HTML mail
(PR-02, 2026-12-17). `examples/reference`
exists and publishes the four speed numbers with machine and commit in
[`examples/reference/README.md`](examples/reference/README.md) (PR-01). Its
save-to-screen number is the persistent thin-plugin `iron dev --refresh` path
(with the supervised restart fallback for edits outside the hot slices). The
reload bar on this app at commit `109abf9` measured detect 4.0 ms (within the
40 ms budget; raw 3-10 ms plus shared-host outliers at 53 and 67 ms), rebuild
2.1 ms median (within 200 ms; trial 1 was a length-changing controller edit on
the persistent worker at 180.3 ms and trials 2-7 were 1.7-2.6 ms same-length
literal patches; general non-literal controller compiles run warm on the worker
at about 130-150 ms, down from the earlier 180-210 ms fresh-rustc floor),
swap/warm 1.6 ms (within 10 ms) and paint 10.0 ms (within 20 ms, first-frame
probe after the frame's renderer paint; the old two-frame diagnostic is 25.0 ms),
total 30.3 ms (within 270 ms); all stages and total meet the budget, the gate
passes every row, and the old generation serves through builds and failed builds
under `iron dev --refresh`. Raw trials are in
`benchmarks/reload/results/109abf9.json`; hot-slice compile flags did not show a
clean win in pass 15 and were not changed. The local soak
(`benchmarks/reload/soak.mjs`, `results/soak-1a95111.json`) passed at `1a95111`
(code `109abf9`) in nine phases: 15 unloaded controller reloads median 150 ms
(rebuild 133.0 ms), 3,635 concurrent requests through 15 mixed reloads with 0
bad responses, failed-build and duplicate-route recovery, route edits after
controller edits, and 30 generations with same host pid/all-hot-slot indirect
evidence and +1.38 MiB working / +1.48 MiB private memory. The route-edit
benchmark at `0511ae3` (code `109abf9`, `benchmarks/reload/ROUTES.md`,
`results/routes-0511ae3.json`) measured 148.0 ms total (detect 3.0, rebuild
137.6, swap 1.4, request 4.0) against 531.8 ms for one full plugin fallback edit;
swap fell from 6.1 ms at `7a2b60d` after binary-search PE export lookup and route
payload action omission. These are local Windows reference-host runs, not CI;
`benchmarks/reload/README.md` and `PERFORMANCE_BUDGET.md` record the method and
history. The baseline at
`9f6ef8f` was 22.0 / 2,528.7 / 333.9 / 51.0 ms (total 2,927.3 ms).
All four proof apps now ship: `examples/saas` proves tenancy, policy, jobs,
schedule and webhooks together (PR-03, 6 integration tests), and `examples/api`
proves tokens, throttle, search, notifications and trace together (PR-04, 6
integration tests). Both landed at `902fc48` on 2026-12-17 with proof matrices
in their READMEs; audit hardening at `05c5c0c` generates the SaaS internal
token per process and gives each API app its own runtime services. A proof app
is not a demo: it is the workload the numbers come from.

## 4. Auth: current state and gaps

The facade exists. `iron::auth` is on by default (the `auth` feature) and
mounts with `app.install_auth(...)`. The crates are `iron-auth-core`,
`-axum`, `-actix`, `-http` and `-passkey`.

### 4.1 Devise audit

| Devise module | Iron | Status |
|---|---|---|
| `database_authenticatable` | `Auth::sign_in`, Argon2id | ✅ |
| `registerable` | `Auth::register`, account edit, account deletion | ✅ |
| `recoverable` | reset request and consume | ✅ |
| `rememberable` | remember cookie, resume, 30 days, hashed | ✅ |
| `trackable` | count, current and last time and IP | ✅ |
| `validatable` | unique email, 15–128 password, shape check | ✅ |
| `confirmable` | confirm, resend, grace window | ✅ |
| `lockable` | attempts, lock, unlock link | ✅ |
| `timeoutable` | `AuthConfig::timeout`, 30 minutes | ✅ |
| `omniauthable` | Google, GitHub and Microsoft behind one seam, optional `oauth` feature | ✅ |

Result: 10 complete, 0 partial. Passkey enrollment, account-known sign-in and
step-up are wired behind the non-default `passkey` feature (AUTH-13, 2026-12-17).
The AUTH-14 Devise test port landed a first wave of 13 shared cases on
2026-12-18 for registerable, recoverable, confirmable, lockable, rememberable
and trackable; the rememberable case checks the remember cookie and resume with
only that cookie, and the trackable case checks a second sign-in and
`last_sign_in_ip`. On 2026-12-20 the `devise_for :admins` admin-scope case
landed under `/auth` and `/admin/auth` (register, sign in, isolated sign-out,
cross-scope CSRF refusal), alongside three shared trace cases, and the positive
lockable case landed under fixture spec v10: two bad passwords reach the
fixture `maximum_attempts` 2, the unlock mail token unlocks the account and
sign-in succeeds again because unlock clears the account login throttle. The
timeoutable case landed under the same spec v10: the Rust core adds
`Auth::with_clock`, the Rust fixture reads the live test clock (Go already uses
`Config.Now`), a sign-in stays valid at 1,799 seconds and the session returns
`user: null` at exactly 1,800 seconds. The positive confirmation case landed at
fixture spec v11: `POST /__conformance/auth/confirmable` turns confirmation on
(seeded users stay confirmed, reset restores off), a new account registers, the
confirmation mail token is captured, unconfirmed sign-in is refused and sign-in
succeeds after confirmation. The port stays partial for the real Rails/Devise
suite (see 4.2). What remains in the auth track
is canonical `Bindles/ironauth` Go parity, the open AUTH-14 parts and
discoverable passkey sign-in.

### 4.2 Where it is not 1:1

Resolved in the 2026-12-17 auth wave: multiple scoped auth models and mounts
(AUTH-01), per-scope module selection (AUTH-02), configurable email presence and
format rules (AUTH-15), account deletion with password check and credential
revocation (AUTH-18), generated view overrides and `auth:views` (AUTH-10),
provider-neutral Google/GitHub/Microsoft OAuth (AUTH-12), queued auth mail with
inline fallback (AUTH-17) and passkey routes/pages (AUTH-13). The 2026-12-18
AUTH-14 wave added 13 Devise-sourced shared auth cases; the 2026-12-20
positive unlock wave added a 14th under fixture spec v10, the timeoutable
wave added a 15th under the same spec v10 with the Rust `Auth::with_clock`
host clock seam, and the positive confirmation wave added a 16th under fixture
spec v11 with `auth.confirmable` (default `false`), the fixture control route
and confirmation mail token capture. The 2026-12-20 A2-15 wave ported the
`devise_for :admins` admin-scope case.

Remaining gaps:

- **Devise test port is partial.** Sixteen shared cases cover registerable,
  recoverable, confirmable, lockable, rememberable, trackable and timeoutable,
  including the positive unlock, session timeout and positive confirmation
  cases: two bad passwords reach fixture `auth.maximum_attempts` 2, the unlock
  mail token is used, unlock clears the account login throttle and sign-in
  succeeds; the timeout case keeps a session valid at 1,799 seconds on the
  fixture test clock and proves it expires exactly at 1,800 seconds, with the
  Rust core and fixture driven by `Auth::with_clock` and Go by `Config.Now`;
  the positive confirmation case turns confirmation on through the fixture
  control route (seeded users stay confirmed, reset restores off), captures the
  confirmation mail token, proves unconfirmed sign-in is refused and signs in
  after confirmation. The `devise_for :admins` case covers two scopes on
  `/auth` and `/admin/auth` end to end. The real Rails/Devise suite was not run
  in this workspace. (AUTH-14)
- **Passkeys use an in-memory ceremony store by default and have no discoverable
  sign-in.** A multi-process host supplies a shared store. The real browser
  WebAuthn ceremony passes in Chromium via `scripts/passkey-ceremony.mjs`
  locally and in live CI (Passkey ceremony run `50629977190`, job
  `156226327986`, commit `f4d513c`).
- **Generic OIDC and Go scoped-auth parity** remain outside the built-in seam
  (`GO-AUTH-01`).

### 4.3 Where iron is ahead

Magic links, TOTP with recovery codes, hashed API tokens with scopes and
rotation, an account page, security notices, session version revocation,
constant-time CSRF, per-account throttling, enumeration-safe answers, and
remember-cookie refusal when TOTP is on. Users and sessions survive a hot
reload because the store is host-owned. Only in-memory throttle counters reset.

### 4.4 Auth cards

**Wave A — no shared files**

| Card | Scope | Files |
|---|---|---|
| AUTH-10 | Template lookup before built-in pages; `iron g auth:views` — landed 2026-12-17 | `page.rs`, new `iron-cli/src/auth_views.rs` |
| AUTH-11 | Mail templates, HTML and text, `iron::i18n` catalogs — landed 2026-12-17 | `mailer.rs`, `mail_templates.rs`, new `templates/auth/*`, locale files |
| AUTH-12 | Provider-neutral OAuth; Google, GitHub, Microsoft — landed 2026-12-17 | `oauth.rs`, `google.rs`, new `provider.rs` |
| AUTH-13 | Passkey sign-in, enrollment and step-up — landed 2026-12-17 behind the `passkey` feature | passkey crate, core `passkey.rs`, facade `auth/passkey.rs` |
| AUTH-17 | Queued auth mail through `iron::jobs`, inline fallback — landed 2026-12-17 | `iron-mail` bridge, new `auth_mail_job.rs` |

**Wave B — serial, shared files**

| Card | Scope |
|---|---|
| AUTH-01 | Scopes: more than one model, separate mounts and stores. Alone in its wave; split into `AUTH-01/C-01..C-06`. C-01..C-06 landed on iron on 2026-12-17 and in the in-repo Go port on 2026-12-18 (`GO-AUTH-01` partial; canonical `Bindles/ironauth` main still `go: absent`, with the scoped port in review on PR #1, `feat/scopes` at `63afe8a`, open and unmerged). |
| AUTH-02 | Per-model module selection, built on AUTH-01 — landed 2026-12-17. |
| AUTH-18 | Account deletion with password check and full credential revocation — landed 2026-12-17. |
| AUTH-15 | Configurable email format and presence rules — landed 2026-12-17. |
| AUTH-14 | Port the Devise test files as the proof, after the rest — partial 2026-12-20: 16 shared cases for seven modules and the `devise_for :admins` two-scope case pass on iron and Go (100/100 shared cases, 99/99 core); the positive unlock case reaches fixture `maximum_attempts` 2, captures the unlock mail token, unlocks and signs in again; the timeoutable case keeps a session valid at 1,799 seconds on the fixture test clock and proves it expires exactly at 1,800 seconds, with Rust using `Auth::with_clock` and Go using `Config.Now`; the positive confirmation case turns confirmation on through the fixture control route, captures the confirmation mail token, proves unconfirmed sign-in is refused and signs in after confirmation; the real Rails/Devise suite was not run here. The shared rememberable case checks rotated cookie issue, rotated-token resume and old-token refusal on iron and Go. |

`iron::i18n` landed first (B-01, the first battery card), and AUTH-11 followed
on 2026-12-17 with built-in English and Polish auth mail catalogs and an
application catalog that merges over them. `AUTH-01/C-01` and `AUTH-01/C-02`
and `AUTH-01/C-01..C-06` landed on iron on 2026-12-17: scope config/registry,
`auth.v2` envelope core, adapter bridge and facade scoping, per-scope
schema/generator, T1–T10 and facade isolation tests, the fifth shared
`auth.scopes` vector passing in Rust, and the reference app/fixture `admin`
scope. Scoped auth landed in the in-repo Go port on 2026-12-18 (`GO-AUTH-01`
partial; canonical `Bindles/ironauth` main still `go: absent`, with the scoped
port in review on PR #1, `feat/scopes` at `63afe8a`, open and unmerged).

### 4.5 AUTH-01 in one page

The full scope/mount design is [`AUTH_SCOPES.md`](AUTH_SCOPES.md); the normative
session value format is
[`auth-v2-session-envelope.md`](auth-v2-session-envelope.md); the Go work plan
is [`GO-PARITY.md`](GO-PARITY.md) (GSC-00..GSC-30 under `GO-AUTH-01`). A scope is
a named auth identity. It owns one user table set, one cookie pair, one route
prefix, one config and one mailer.

- **Tables:** one set per scope. Default `user` keeps `users`, `auth_tokens`,
  `auth_api_tokens` and `auth_totp`; `admin` gets `admin_users`,
  `admin_auth_tokens`, `admin_auth_api_tokens` and `admin_auth_totp`. Index
  names are prefixed too. No shared table with a `scope` column: a missing
  `WHERE` becomes a cross-scope login.
- **Routes:** default keeps `/auth`; a named scope uses `/<scope>/auth` by
  default. The prefix is config. Duplicate prefixes fail at startup.
- **Session:** one key `auth.v2` holds one JSON string
  `{ "v": 2, "scopes": { "user": {...}, "admin": {...} } }`. Each scope entry
  has `user_id`, `session_version`, `csrf` and `started_at`; the envelope is
  capped at 16 KiB. Malformed, missing-field, oversized or unsupported-version
  envelopes fail closed for every scope and never fall back to legacy keys. If
  `auth.v2` is absent, legacy flat keys read as `user`; writes emit `auth.v2`
  only. A stale version or timeout clears only that scope. Sign-in rotates the
  session id and replaces only that scope; sign-out removes only that scope and
  its remember cookie/token. CSRF is per scope.
- **Principal:** gains a scope. A token from one scope is a 401 on another
  route, never a 403.
- **Migration:** add config, add the registry, add the envelope, change
  regenerate and sign-out, add `install_auth_in`, add the generator, add
  isolation tests, add the second scope to the reference app and fixture. No
  data movement, no forced logout. The default scope keeps its tables, routes
  and cookies.
- **Conformance:** extend the existing `conformance/vectors.json` auth kit now.
  Both copies now include the `auth.scopes` vector; it passes in Rust and the
  in-repo Go port (2026-12-18) and fails in canonical `Bindles/ironauth` until
  GSC-20. Auth cases are HTTP-only; the canonical feature table stays
  `iron: pass, go: absent` until Go passes the same vectors on merged/tagged
  canonical code. Canonical PR #1 (`feat/scopes` at `63afe8a`) passes the
  vectors and drift test locally and in CI, but is open, not merged or tagged.
- **Cost:** 11–14 engineer-days, risk-adjusted 13–16. The hard part is session
  rotation; the schema is mechanical.
- **Risk:** the envelope core and adapter bridge landed on 2026-12-17; sign-in
  rotation and sign-out touch one scope only. Canonical Go main `SignOut` still
  has the same scope-wipe risk; PR #1 (`feat/scopes` at `63afe8a`) fixes it on
  the branch pending merge (GSC-08).

## 5. ORM: the Active Record checklist

A checked box means the file or API exists. An empty box is a target. An empty
box is **not** proof that the feature is absent; it means this board has not
confirmed it.

Known now: migrations exist, the call-site association API exists, the model
derive exists, and `has_many :through` exists at the call site. The derived
through association is missing (A11). Dirty tracking, nested attributes,
callbacks and validations exist.

### 5.1 Schema and migrations

- [x] Migration module exists (`orm/migrations.rs`)
- [x] Reversible change for every operation
- [x] Schema dump
- [ ] Schema load
- [x] Indexes and unique indexes
- [ ] Foreign keys and check constraints
- [x] Remove and rename a column; drop a table
- [ ] Rename a table
- [ ] Zero-downtime helpers: add index concurrently, backfill, swap
- [x] Schema version table and ordered history
- [x] Rollback of the last N migrations
- [ ] Rollback to a named version

### 5.2 Associations

- [x] Call-site association API (`orm/associations.rs`)
- [x] `has_many :through` at the call site
- [ ] Derived `has_many :through` (A11)
- [x] `belongs_to`, `has_one`, `has_many`
- [x] `has_and_belongs_to_many`
- [ ] Polymorphic `belongs_to` and `has_many :as`
- [x] `dependent: :destroy` and `:delete_all`
- [ ] `counter_cache:`
- [ ] `inverse_of:`
- [x] Nested attributes
- [ ] Autosave
- [x] Eager loading with includes and preload

### 5.3 Models and types

- [x] Table name convention, primary key, foreign key convention
- [ ] Single table inheritance
- [ ] Enums with predicates and scopes
- [ ] JSON and JSONB columns
- [x] Dirty tracking: changed?, was, changes
- [ ] Optimistic locking
- [x] `created_at` and `updated_at`
- [ ] `touch`
- [ ] Delegation and concerns
- [ ] Types: string, text, integer, bigint, float, decimal, boolean, date, time, datetime, binary, uuid, json, Postgres array

### 5.4 Queries

- [x] `where`, `order`, `limit`, `offset`
- [x] `joins`, `left_joins`, `includes`
- [x] `group`, `having`, aggregates
- [x] `pluck`, `pick`, `select`
- [x] `find`, `find_by`, `first`, `last`, `exists?`
- [x] `find_each`
- [ ] `in_batches`
- [ ] Named scopes and scope merging
- [ ] `or`, `not`, `merge`
- [ ] Subqueries and `where` with a relation
- [ ] `explain`
- [x] Raw SQL escape hatch with bind values

### 5.5 Writes and transactions

- [x] `save`, `save!`, `update`, `update!`, `destroy`
- [x] `update_all`, `delete_all`
- [x] `insert_all`, `upsert_all`
- [x] Transactions and savepoints
- [x] Validations: presence, uniqueness, length, format, numericality, inclusion, custom
- [x] Errors object with field and message
- [x] Callbacks: before and after save, create, update, destroy; around
- [ ] `after_commit` runs once per transaction

### 5.6 Safety and the trace

- [ ] Every query appears in the trace with its source line
- [ ] N+1 detection on by default in development
- [ ] Strict loading mode
- [ ] Slow query warning with a threshold
- [ ] Query count per request and per job

### 5.7 Multi-database

- [x] Connection pool with a size limit
- [x] SQLite and Postgres adapters
- [ ] Read replicas and a read/write split (after 1.0)
- [x] MySQL adapter exists; support is out of 1.0

### 5.8 The proof

The definition of 1:1 is not our opinion. Port the model, association, query
and persistence parts of the Rails ActiveRecord test suite. Run them in the
conformance kit. A feature is done when its Rails case passes.

That is O-02. First wave (2026-12-18): 14 shared ORM cases port or adapt the
first Rails ActiveRecord 8.1.4.1 tests for model persistence, timestamps,
queries, associations and validations (11 direct ports and 3 documented
adaptations; `conformance/cases/orm/rails_*.json`; source list in
`conformance/orm/README.md`). They pass on iron and Go; the shared kit is now
100/100 cases under fixture spec v11 (99/99 core).
Second wave (2026-12-18): 31 direct `iron::orm` Rails tests in
`crates/iron/tests/rails_orm_port.rs` cover persistence (4), timestamps (2),
relations (5), associations (4), validations (2), callbacks (8), dirty
tracking (4), nested attributes (1) and optimistic locking (1) on both memory
and SQLite; `cargo test -p iron-framework --test rails_orm_port` passes 31/31.
O-02 stays partial: the wider model, association, query and persistence suite,
callback variants (conditional/around), association
scopes/proxies and locking on destroy are not ported yet, and the shared
fixture model endpoint is a SQLite shim separate from `iron::orm`. "1:1 Rails
ORM" is still a direction, not a claim.

## 6. Packaging

One facade crate, `iron`. It re-exports each battery behind a feature: `auth`,
`orm`, `jobs`, `mail`, `storage`, `cache`, `admin`, `health`, `i18n`, and so
on.

A generated app enables the standard set, so it feels like Rails. A library user
enables only what they need, so it stays light. `auth` is default-on today. The
rest must match that rule or state why not.

Every battery must pass the removal test. A new dependency needs a line in the
battery's doc page: what it is and why it is there.

**The light rule.** A battery is small enough to read in one sitting and
remove in one line. If it needs a second crate, that crate is a core or a
separate battery, not a hidden dependency.

## 7. 1.0 scope and order

**In 1.0:** the auth gaps, the ORM slice, B-01 i18n, B-02 scheduler, B-03
notifications, B-04 seeds, the trace track, the reload budget, the Go host, and
the four proof apps.

**Out of 1.0:** deploy, GraphQL, CMS, MySQL, read replicas, provider-neutral
OAuth beyond GitHub and Microsoft, and passkey UI beyond sign-in and
enrollment.

**Order**

1. B-01 i18n contract and crate. Auth mail depends on it.
2. AUTH-10, AUTH-11, AUTH-12, AUTH-13, AUTH-17.
3. AUTH-01 alone. Then AUTH-02, AUTH-15, AUTH-18.
4. ORM slice O-01: associations, validations, callbacks. Then O-02: the Rails
   test port.
5. B-04 seeds. Then the blog proof app.
6. B-02 scheduler. Then the SaaS proof app.
7. B-03 notifications. Then the API proof app.
8. V-01 to V-05, the trace and viewer.
9. Go host, both backends behind one interface.
10. RC-01, the Lobsters count.

**Dependency graph**

| Battery | Needs |
|---|---|
| `iron::auth` | orm, mail, i18n |
| `iron::notifications` | mail, jobs, cable, i18n |
| `iron::schedule` | jobs |
| `iron::media` | storage |
| `iron::admin` | policy, orm |
| `iron::tenancy` | orm |

## 8. Gaps inside existing batteries

| Battery | Gap | Card |
|---|---|---|
| `iron::auth` | the remaining items in 4.2 | GO-AUTH-01 |
| `iron::auth` | AUTH-01/C-01..C-06 landed 2026-12-17: scoped core, Axum bridge, facade mounts/tables/migrations, generator, isolation tests, `auth.scopes` vector passing in Rust, reference app and fixture second scope; Go scope parity passes in the in-repo port (2026-12-18), canonical `ironauth` main `go: absent`, with PR #1 (`feat/scopes` at `63afe8a`, open, unmerged) in review | GO-AUTH-01, GSC-00..GSC-30 |
| `iron::auth` | in-repo Go scopes landed 2026-12-18; canonical PR #1 (`feat/scopes` at `63afe8a`) fixes scopes, `SignOut`, vectors and TOTP replay on the branch, but is open, not merged or tagged | GO-AUTH-01, GSC-00..GSC-30, GSC-08, GSC-26 |
| `iron::auth` | canonical Go main default `MinPasswordLength` 12 vs Rust 15 (legacy in-repo v0.1 defaults 15); PR #1 raises it to 15 on the branch, pending merge | GSC-03, GSC-29 |
| `iron::auth` | canonical Go main accepts a TOTP code twice within window (`ironauth/PARITY.md`); PR #1 adds atomic one-use replay and tests on the branch, pending merge | GSC-26 |
| `iron::auth` | canonical Go has an in-memory session store only; PR #1 records shared session backend as an explicit non-goal for this release; legacy in-repo v0.1 has unpublished `SessionBackend` + Postgres adapter | GSC-25, GSC-29 |
| `iron::orm` | derived `has_many :through` | A11 |
| `iron::orm` | the remaining Rails ORM test port/runner (first 14 Rails-sourced cases pass) | O-02 |
| `iron::storage` | live S3 bucket round trip | I-25 |
| generators | destroy, `--pretend`, file marker | G1 |
| generators | references wiring: `belongs_to` and select | G2 |
| trace | Production sampling config | V-02 sampling |

## 9. Infrastructure, not batteries

| Crate | Role |
|---|---|
| `iron` core | HTTP, router, views, ORM core, app services |
| `iron-cli` | generators, dev loop, console |
| `iron-derive` | model and association macros |
| `hotreload`, `hotreload-axum`, `hotreload-cli` | generation swap |
| `abi-fingerprint` | compiler and feature fingerprint |
| `rust-anything` | the prover |
| `iron-conformance` | runner core (I-12), shared schemas/cases (I-02), iron host adapter (I-21), audit adapter cases and `then.audit` assertion (P-01), flags adapter cases and `then.flags` assertion (P-02), tenancy adapter cases (P-03), webhooks adapter cases (P-04), media adapter cases (P-05), jobs adapter cases (P-06) |
| `go/conformance` | Go conformance runner and fixture over the shared cases (GO-00, GO-01, GO-02, GO-04, GO-05, GO-06, GO-07); fixture spec v11 with `http`, `model`, `clock`, `mail`, `jobs`, `trace`, `audit`, `flags`, `tenancy`, `webhooks`, `media` and `storage`, auth users synced with the `users` table, the `POST /__conformance/auth/confirmable` control route (confirmation off by default, seeded users stay confirmed, reset restores off), disk storage, route-check, table jobs routes (`POST /jobs/run`, `GET /__conformance/jobs`) and `go/host` HTTP/trace layers, all 100 shared cases including the two scoped auth cases, 16 Devise-sourced auth cases, six trace cases, three storage cases, the route-check and host HTTP semantics cases, two ORM depth cases and 14 Rails-sourced or adapted ORM cases |
| `iron-guard` | token bucket and idempotency; a neutral core |
| `iron-i18n` | shared i18n engine (B-01) |
| `iron-trace` | trace format, viewer and `iron trace` CLI |

## 10. Verification

Every battery with behaviour has cases in `conformance/`. Every battery that
runs per request or per job emits trace events. Every battery has a doctor
check. Every battery passes the removal test. Every battery appears in one
proof app.

No battery is called done on a README claim. A test run or a measurement
decides. The full gate is:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p rust-anything -- prove .
```

## 11. Decisions log

| Date | Decision | Reason |
|---|---|---|
| 2026-12-14 | The map has four battery families plus a dev loop and four proof apps | One page, one source of truth |
| 2026-12-14 | Tokens live inside auth, not as a separate battery | They already ship there |
| 2026-12-14 | 1.0 adds i18n, scheduler, notifications and seeds | The app-completing set |
| 2026-12-14 | SQLite and Postgres at 1.0; MySQL after | Zero-setup plus production |
| 2026-12-14 | ORM first slice is associations, validations, callbacks | The scaffold generator needs them |
| 2026-12-14 | Auth parity is defined by the Devise tests, not by opinion | The same rule as the ORM |
| 2026-12-14 | i18n lands before auth mail | It is on the critical path |
| 2026-12-14 | A battery is optional; infrastructure is not | The light rule |
| 2026-12-14 | Every battery has a removal test | A battery you cannot remove is a lock-in |
| 2026-12-15 | AUTH-01 session value is the versioned `auth.v2` envelope (16 KiB, fail closed); legacy flat keys migrate to `user` | Chat-recovered spec of record |
| 2026-12-15 | Extend existing `vectors.json` auth kit now; add `auth.scopes` to both copies first; HTTP-only | Auth conformance rule |
| 2026-12-15 | Go auth parity planned as GSC-00..GSC-30 under GO-AUTH-01; canonical target `Bindles/ironauth`; legacy in-repo `go/` v0.1 reconciled in GSC-29 | Chat-recovered Go plan |
| 2026-12-15 | Shared conformance schemas, fixture spec v1 and core ORM/`/posts` HTTP cases landed (I-02) | I-21 and I-22 need a fixed contract |
| 2026-12-15 | Iron host adapter and full fixture landed (I-21, I-22); shared core cases pass end to end (24/24 core, 25/25 with `--level all`); the four `vectors.json` auth cases are ported to `conformance/cases/auth` | The reference host now runs the shared kit, including the ported auth vectors |
| 2026-12-15 | P-01 audit host adapter landed under fixture spec v2: `/audit` record/list/restore/replay routes, `then.audit`, `audit` capability and five shared audit cases; iron passes 29/29 core and 30/30 with `--level all` | Audit cases pass in the fixture |
| 2026-12-16 | H-01/H-02 landed the reload bar baseline at commit `9f6ef8f`: detect 22.0 ms (within 40 ms budget), rebuild 2,528.7 ms, swap/warm 333.9 ms, paint 51.0 ms; old generation serves through builds and failed builds under `iron dev --refresh`; raw trials in `benchmarks/reload/results/9f6ef8f.json` | Reference-app reload bar measured |
| 2026-12-16 | P-02 flags host adapter landed under fixture spec v3: `/flags` list/upsert/evaluate routes, `/__conformance/flags` test routes, `then.flags`, `flags` capability and five shared flags cases; iron passes 34/34 core and 35/35 with `--level all` | Flags cases pass in the fixture; kill switch works |
| 2026-12-16 | Go fixture adds audit and flags adapters, syncs auth users with the `users` table and adds spawned fixture CLI tests; Go passes 35/35 shared cases with `--level all` (exit 0) | The second host now passes the full shared kit |
| 2026-12-16 | Direct in-memory hot-slice mapping at `0ed78dc` measured 8.0 / 173.7 / 3.5 / 27.0 ms medians (total 211.3 ms; detect, rebuild, swap and total inside budget, paint over 20 ms); 60 `dev::` tests passed; raw trials in `benchmarks/reload/results/0ed78dc.json` | Reload rebuild is under its 200 ms budget; paint remains the open stage |
| 2026-12-17 | AUTH-11 auth mail ships text and HTML templates with built-in `iron-i18n` catalogs for English and Polish; `AuthConfig::locale` selects the language, and `Auth::with_mail_translations` merges an application catalog over the built-ins | Auth mail is translated, accepts app languages, and has both parts without an app-side template dependency |
| 2026-12-17 | PR-02 blog proof app adds `build_with_mailer`/`build_in_memory_with_mailer` and an end-to-end auth mail test through `iron_mail::AuthMailer` (forgot/reset pages, text + HTML, security notice, sign-in with the new password) | The blog proof app now exercises ORM, auth, mail, storage and i18n together |
| 2026-12-17 | P-03 tenancy host adapter landed under fixture spec v4 at commit `ccf705b`: `/tenants`, `/tenancy/items` and `/t/:tenant/tenancy/items` routes over `iron_tenancy`, host-over-path resolution, `tenancy` capability and five shared tenancy cases; iron and Go pass the 40 shared cases at landing | Tenant isolation cases pass in both fixtures |
| 2026-12-17 | AUTH-01/C-01 and C-02 landed in `iron-auth-core` at commit `6a541d2`: scoped `AuthConfig` with per-scope cookie defaults and `AuthRegistry`, plus the strict fail-closed `auth.v2` envelope with legacy migration and rotation preservation; 100 core library tests pass (1 ignored), facade maps scope/table_prefix | Scoped auth contract has a tested core; adapters and mounts remain C-03..C-06 |
| 2026-12-17 | AUTH-01/C-03..C-06 landed: `ScopedSession` request wrapper, scoped metadata/TOTP keys and `Principal.scope`; Axum bridge scoped CSRF and rotation; facade `install_auth_in`/`auth_in`/`auth_scopes`, prefixed four-table adapter/migration with rollback, `iron generate auth <Scope>`; T1–T10 and facade isolation/schema tests; fifth `auth.scopes` vector passes in Rust; reference app and fixture mount `admin` at `/admin/auth` | Iron scope isolation is verified; Go parity stays `go: absent` under `GO-AUTH-01` |
| 2026-12-17 | P-04 webhooks host adapter landed under fixture spec v5 at commit `7cdb23e`: `/webhooks` signing, verification, replay guard, retry and delivery routes over `iron_webhooks`, `webhooks` capability and five shared cases; iron and Go pass 45/45 `--level all` with matching `cases_hash`; GO-02 one battery in Go done | Signed delivery, retry and replay pass in both fixtures |
| 2026-12-17 | P-05 media host adapter landed under fixture spec v6 at commit `9090193`: `/media` policy, asset, variant and signed-URL routes over `iron_media`, `media` capability and five shared cases; iron and Go pass 50/50 `--level all` (49/49 core) with matching `cases_hash` `2209624b31d165bde5d51f3ee3b7261cc79f7cb53b09b2b69531be8fd7a07ee0` | Upload, variant and signed URL pass in both fixtures; P-06 jobs is the remaining battery host |
| 2026-12-17 | P-06 jobs host adapter landed under fixture spec v7 at commit `093a93d`: `/jobs/queue/*` and `/scheduler/*` routes over `iron_jobs::FileAdapter` and `iron_schedule::Scheduler`, `jobs` capability and five shared cases; iron and Go pass 55/55 `--level all` (54/54 core) with matching `cases_hash` `8fcb8af4fadb761e0dc79a7698d4d1f96c7938698762ae74a9166afa9fb5b567` | Queue, retry, scheduler, tick and leader cases pass in both fixtures; all six battery host cards are closed |
| 2026-12-17 | Existing implementation and tests close I-23 (fixture seeds on reset) and ORM-05 (Changed-column updates; `Tracked` update benchmark 0.8477x Rails, above 0.70x); a combined ORM test (`orm::tests::slice`) plus `examples/blog` close O-01 (associations, validations and callbacks together) | Board cards reflect proven behavior, with caveats recorded in KANBAN |
| 2026-12-17 | B-02, B-03 and I-24 landed at `902fc48`: `iron-schedule` (cron, DST-capable zones, leader lease and fencing, explicit missed-run policies, atomic state), `iron-notifications` (in-app, mail, cable fan-out, jobs and i18n) and the `iron-jobs` `ScheduledJobHook`/`ScheduledJob` bridge; 86 + 22 + 27 crate tests and 47 + 52 + 52 doctests pass | The missing 1.0 delivery batteries are real crates, not job features; scheduler runs feed durable jobs and missed runs stay visible |
| 2026-12-17 | PR-03 and PR-04 landed at `902fc48`: `examples/saas` (tenancy, policy, jobs, schedule, webhooks; 6 integration tests) and `examples/api` (tokens, throttle, search, notifications, trace; 5 integration tests) | All four proof apps ship; remaining 1.0 work is auth scope/mounts, P-06 conformance, S3, ORM port and Go parity |
| 2026-12-17 | Audit hardening landed at `05c5c0c`: `next_n` past 400 years, lease renewal/validation before hooks and save, failed hooks keep occurrences due for retry, timezone-rule fingerprints, duplicate notification channels rejected, generated SaaS internal token, per-app API runtime; `iron-schedule` 89 tests + 49 doctests, `api` 6 integration tests | All audit findings fixed; focused clippy, tests and serial doctests pass |
| 2026-12-17 | AUTH-13 passkey routes and ST-01 S3 adapter landed: optional `passkey` feature adds `/passkeys*` enrollment, account-known sign-in, step-up, list/rename/remove, TOTP continuation and pages, with scope-filtered shared stores and throttled starts; `iron-storage` adds `S3Service` with SigV4, path/virtual addressing and offline bucket tests plus an ignored live-bucket test; existing ORM-01 typed-row and ORM-03 pool evidence closes those cards; ORM scorecard connection_pool now 1 (capability 84.3, total 168.9) | Passkey flows work in core/facade tests; S3 passes offline SigV4 tests; live bucket (I-25), real browser ceremony, O-02 and Go parity stay open |
| 2026-12-18 | AUTH-14 Devise test wave and Go fixture mail capability landed: 13 shared auth cases cover Devise registerable, recoverable, confirmable, lockable, rememberable and trackable; the rememberable case checks the remember cookie and resume with only that cookie, and the trackable case checks a second sign-in and `last_sign_in_ip`; the Go fixture adds the `mail` capability, `fixtureMailer` in `mail.go` writes reset, confirmation and unlock mail into the `mails` table, `/__conformance/mail` plus `/__conformance/mail/clear` expose and clear the mailbox, and its session cookie matches the shared `conformance_session` name; iron and Go pass 68/68 `--level all` (67/67 core) with matching `cases_hash` `4b427781b08961b5b34754d5d2c422c93419d3d90a61295381755f58dbc63b5c` | AUTH-14 stays partial: `devise_for :admins` waits on GO-AUTH-01, timeoutable is excluded because the Rust auth core uses the system clock, positive confirm/unlock token flows are not reachable in the shared fixture and the real Rails/Devise suite was not run here; shared storage/trace cases, I-25 live S3 bucket, O-02 Rails ORM test port and Go `auth.scopes` parity remain open |
| 2026-12-18 | O-02 first Rails ORM test wave landed: 14 shared ORM cases port or adapt Rails ActiveRecord 8.1.4.1 tests (11 direct ports and 3 documented adaptations: default association order, through association order and belongs_to lookup after a foreign-key change) covering persistence create/update/destroy, timestamp update, query order/limit/offset, descending order and hash where, has_many default order and hash where, has_many_through descending order, belongs_to after a foreign-key change, and presence, uniqueness and belongs_to validations; sources and adaptations in `conformance/orm/README.md`; iron and Go pass 82/82 `--level all` (81/81 core) with matching `cases_hash` `9197b90aa7e481f71169396c85a6880d7606a1522698ce38d4a3db8ed463f454` | O-02 stays partial: the wider Rails ActiveRecord model, association, query and persistence suite, callbacks and validation contexts are not ported, and the fixture model endpoint is a SQLite shim separate from `iron_orm` |
| 2026-12-18 | O-02 second Rails ORM wave adds a direct `iron::orm` runner in `crates/iron/tests/rails_orm_port.rs`: 31 Rails ActiveRecord 8.1.4.1 tests for persistence (4), timestamps (2), relations (5), associations (4), validations (2), callbacks (8), dirty tracking (4), nested attributes (1) and optimistic locking (1), each run on memory and SQLite; each test names its Rails source and records adaptations | `cargo test -p iron-framework --test rails_orm_port` passes 31/31; O-02 stays partial: the wider Rails suite, validation contexts, uniqueness validation, callback variants, association scopes/proxies and locking on destroy remain open, and the shared fixture is still a SQLite shim |
| 2026-12-18 | GO-AUTH-01 in-repo Go scoped auth landed: `go/auth` adds `Scope`, `DefaultConfigForScope`, `Registry`/`NewRegistry` with duplicate scope/prefix/cookie checks, the `auth.v2` envelope (fail-closed parse, legacy `user` migration, 16 KiB limit, per-scope CSRF), per-scope cookies (`_iron_session`, `_iron_auth_<scope>_session`) and sign-in/rotation/sign-out that touch only the acting scope; new `go/auth/scopes_test.go` covers the envelope contract, registry collisions and two-scope isolation; the Go fixture mounts an `admin` scope at `/admin/auth`; `conformance/cases/auth/scopes_sign_in_and_logout_isolation.json` is ported from the legacy vector | `go test ./...` and `go vet ./...` pass in `go/`; iron and Go pass 83/83 `--level all` (82/82 core) with matching `cases_hash` `3b6db8b7b37837e31140b378b9ea3cfbc29730da9fc27565a67ce6e02dd47004`; the legacy `TestSharedVectors/scopes-sign-in-and-logout-isolation` passes in Go; canonical `Bindles/ironauth` GSC-00..GSC-30 were not edited or tagged in this pass |
| 2026-12-20 | A2-04 adds three shared trace cases (`conformance/cases/trace/*.json`): an incoming `X-Request-Id` is echoed as `request_id`; a raw file download trace records status 200 and response bytes 11; `POST /__conformance/reset` leaves an empty trace ring. A2-15 adds the `devise_for :admins` admin-scope case (`conformance/cases/auth/devise_for_admins_scopes.json`) covering two Devise-style scopes on `/auth` and `/admin/auth`: register both, isolated sign-out, cross-scope CSRF refusal and explicit admin sign-in. The fixture spec stays v7 and its route table now names the already-mounted `/admin/auth/*` router, fixing the shared route check | `cargo test -p iron-conformance` (21 unit + 15 runner + 4 shared), `cargo test -p conformance-fixture` (all targets), `go test ./...` and `go vet ./...` pass; iron and Go both pass 87 shared cases (86 core, 87 with `--level all`, 0 failed, 0 skipped) with matching `cases_hash` `9ca20ec9e3d460776d63ad1f6358142aebce526cbf95df5a4f0cdf3c8f40970a`; AUTH-14 stays partial only for timeoutable, positive confirm/unlock, the real Rails/Devise suite and Go remember-token rotation |
| 2026-12-20 | Iron 2.0 roadmap pass: 16 of 19 cards shipped; A2-06 and A2-08 closed on live CI at commit f4d513c (Passkey ceremony run 50629977190; CI run 50629977150 Reload gate job 156226328109: 11 gate tests, live medians 1.0/1.3/1.5/10.0 ms, total 12.9 ms vs 270 ms, both safety checks) and stayed green at commit ef7e5fc (Passkey ceremony run 50632354672, job 156233818302; CI run 50632354673 Reload gate job 156233818414: 11 gate tests, live medians 1.0/2.5/1.9/9.0 ms, total 25.4 ms vs 270 ms, both safety checks, reload-live artifact), A2-19 spike complete but open pending canonical brief (404), and A2-05/A2-20 blocked on canonical `Bindles/ironauth`. A2-12 closed with one shared route-check contract in `iron-conformance/src/route_check.rs`, 2 contract tests, 11 MCP tests and a real `iron dev` process test (1 pass, 1.08 s; the probe app serves a trace so `get_request_trace` success is covered). A2-21 closed with docs, full-source provenance (generated release records excluded) and built-artifact checksums for the CLI executable plus its 473-component CycloneDX SBOM (`scripts/release-artifacts.mjs`, `release/built-artifacts.json`, `release/BUILT_ARTIFACTS.sha256`). Canonical `Bindles/ironauth` rechecked public at main `d58f4f5`: `go test ./...` and `go vet ./...` pass (63 pass, 0 fail, 1 skip), but no scopes code, sync test fails against workspace vectors, ADR-001 keeps passkeys out of scope for 1.x. Later on 2026-12-20, A2-05 moved to in review on canonical `Bindles/ironauth` PR #1 (`feat/scopes` at `63afe8a`; open, unmerged, `go/v1.0.0` not tagged). | Both real conformance CLIs pass 97/97 `--level all` (96/96 core) with the same `cases_hash` `735785142c60eb39bad9041b8d3c18d7cb828395d558191b509e32234324afda`; `cargo test -p iron-conformance route_check`, `cargo test -p iron-cli --bin iron mcp`, `cargo test -p iron-cli --test dev_mcp_process`, `cargo fmt --check` and docs check pass; provenance and built-artifact records were first generated on a dirty tree (source record at base `f4d513c`, built-artifact record at base `701f08c`) and later regenerated on a clean commit with a records-only follow-up (see the 2026-12-20 clean-commit row); Docker build, live S3, external review and canonical Go port/tag stay open (live CI for A2-06/A2-08 passed at `f4d513c` and `ef7e5fc`) |
| 2026-12-20 | GO-04, GO-05 and GO-06 ship in-repo: `go/host` adds a reusable router (params, wildcard, method routing, HEAD via GET with Content-Length, JSON 404/405 with Allow), JSON error/content type, request context and trace middleware (generated `req-N` fallback, failed-request `error` event, conformance-path skip, bounded concurrent ring with reset); the Rust fixture adds JSON fallback/method-not-allowed responses, X-Request-Id echo, failed-request `error` events and `Application::mount_with_fallback`; four shared cases (`http.host_semantics`, `trace.failed_requests_and_unmatched_routes`, `trace.request_id.generated`, `trace.conformance_paths_not_traced`) land; `http.host_semantics` extends with exact `Allow` order for `/posts/:id`, the storage blob shared case pins `/storage/blobs/*` `Allow` order and bare-wildcard 404, Go fixture `featureRouteSpecs()` is checked against every route in `spec.json`, dead method checks are removed from `/webhooks/test` and `/files`, and the single `featureRouteSpecs()` registry in `routes.go` now owns handlers and trace metadata checked two-way by fixture tests with only `/auth` and `/admin/auth` as approved root aliases (405 traces keep the route label when the table sets one, with router fallback labels; dead `/files/:id` guard removed; Go and Rust fixture tests pin `/auth` roots and the JSON 404 response on trailing-slash paths; the Go fixture registry is built once with a pattern index and tests pin duplicate-free registrations and unknown-pattern fallback) | iron and Go pass 97 shared cases (96 core, 97 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `735785142c60eb39bad9041b8d3c18d7cb828395d558191b509e32234324afda`; `go test ./...`, `go vet ./...`, `cargo test -p iron-conformance`, `cargo test -p conformance-fixture` and `cargo test -p iron-framework mount_with_fallback_router` pass; direct Go and Rust fixture tests also cover `Allow` order, bare-wildcard 404, HEAD trace bytes, table jobs routes and Go route-table coverage of `spec.json`, and `go/host` tests cover explicit auth roots, `Recorder.AddBytes` and the zero-value 50-entry ring bound; A2-19 stays open on the canonical `Bindles/gohotreload` brief (404), GO-RELOAD-01 open, GO-RELOAD-02 parked |
| 2026-12-18 | Reload pass 16: ten-phase soak at `8b7d1d1` passed (15 unloaded controller reloads median 157 ms, rebuild 152.0 ms; 15 literal patches median 6 ms; failed controller edit 884 ms with no full-plugin retry and 241 ms recovery on the prestarted worker; route add/remove 161/147 ms; 3,095 concurrent requests with 0 bad responses; host+worker memory +3.62 / +2.49 MiB; idle workers stopped after 10 s with the page still 200 and restarted on the next edit in 225 ms); clean route run at `8b7d1d1` measured 147.5 ms vs 545.9 ms fallback; hot slices cover every simple controller listed in `src/controllers/mod.rs`, decoded escaped/raw same-length literals patch, and worker policy/PE parsing are split into `WorkerSession` and `rustc_worker_pe.rs` | Local Windows reference-host runs pass (`benchmarks/reload/results/soak-8b7d1d1.json`, `soak-normal-8b7d1d1.json`, `routes-8b7d1d1.json`); live CI reload job landed; first green run passed 2026-12-20 (CI run `50629977150`) |
| 2026-12-18 | Reload pass 15 and roadmap closure: controller gate at `109abf9` measured 4.0 / 2.1 / 1.6 / 10.0 ms (total 30.3 ms), route run at `0511ae3` (code `109abf9`) measured 148.0 ms vs 531.8 ms fallback, and nine-phase soak at `1a95111` (code `109abf9`) passed with 3,635 concurrent requests and 0 bad responses; host activation uses binary-search PE export lookup and route payloads omit unchanged action objects once slots are confirmed; compile-flag probes rejected; 1.0 board is 36 of 38 shipped with H17 and D10 open; 2.0 board revised to 19 cards in three capped waves | Local Windows reference-host runs pass; live CI reload job landed; first green run passed 2026-12-20 (CI run `50629977150`) |

| 2026-12-20 | GO-07 lands Go remember-token rotation parity: `Resume` consumes the presented remember token atomically, issues one replacement token and returns `*Resumed` (user plus new raw token); expired, missing and blocked accounts get no replacement, and a session-start failure deletes the replacement. The Go HTTP handler validates CSRF before resuming, sends the rotated remember cookie on the resuming response and suppresses duplicate cookies; a sign-in, register, reset, magic or Google action revokes the rotated replacement before it replaces or clears the cookie, and a failed resume leaves the presented cookie untouched so it cannot clear a concurrent winner's fresh cookie. The shared `auth.rememberable.remember_flag` case now asserts the remember cookie on resume, captures the rotated token, proves the rotated token resumes in a fresh jar and proves the old token returns no user | `go test ./...` and `go vet ./...` pass; iron and Go pass 97/97 `--level all` (96/96 core, 0 failed, 0 skipped) with the same `cases_hash` `735785142c60eb39bad9041b8d3c18d7cb828395d558191b509e32234324afda`; `cargo test -p iron-conformance -p conformance-fixture` passes; AUTH-14 stays partial only for timeoutable, positive confirm/unlock flows and the real Rails/Devise suite |
| 2026-12-20 | A2-05 in review on canonical `Bindles/ironauth` PR #1 (branch `feat/scopes` at `63afe8a`, five commits from base `main` `d58f4f5`): scoped `auth.v2` port, matching `auth.scopes` vectors/drift sync, default `MinPasswordLength` 15, one-use TOTP replay (`Store.ConsumeTOTPStep`, `User.TOTPLastUsedStep`, atomic memory compare-and-set), docs and site; default cookies stay `_iron_session`/`_iron_session_remember` (named scope `_iron_auth_<scope>_session`), documented against Rust in canonical `PARITY.md` | Open and mergeable clean, **not merged**, `go/v1.0.0` **not tagged**. Local Go 1.27.5 windows/amd64 checks pass: `go vet ./...`, `go test ./...`, `go test -race ./...`, `go test ./conformance` (includes `scopes-sign-in-and-logout-isolation`) and `go test -count=1 -run TestFixtureMatchesRustCheckout -v ./conformance` against this workspace's vectors; canonical docs/site checks pass; PR check `test` is success at `63afe8a`. Rust per-mount test `t12_scoped_throttle_budgets_are_per_mount` in `crates/iron-auth-core/tests/scopes.rs` passes locally. GSC-24/27 are done on the branch; GSC-25 shared session backend is an explicit non-goal (in-memory only), GSC-28 has new SQL notes but no SQL adapter test, GSC-29 legacy in-repo Go copy decision and GSC-30 merge/tag/closeout stay open; A2-20 blocked on merge/tag and ADR-001 |

| 2026-12-20 | Canonical `Bindles/ironauth` PR #1 adds `f06bc1b` scoped benchmarks (`BenchmarkScopedCurrentUser`, `BenchmarkScopeEnvelopeRead/Parse/Encode`) and throttle-isolation tests (`TestScopedThrottleAccountBudgetsAreSeparate`, `TestScopedThrottleIPBudgetIsPerMount`); `da15527` records benchmark medians in `PERFORMANCE.md`, per-scope/per-mount throttle parity in `PARITY.md`, and SQLite/Postgres rollback and upgrade notes in `GUIDES.md` | Local Go 1.27.5 windows/amd64 at `f06bc1b`: `go vet ./...`, `go test ./...`, `go test -race ./...`, `go test ./conformance` and drift test pass. Docs/site checks pass at `63afe8a`; `63afe8a` fixes the benchmark comment, marks the old performance commands as historical, and references the Rust test; PR check `test` is success at `63afe8a` (also green at `da15527`), PR open and mergeable, head `63afe8a` (five commits from `d58f4f5`), not merged, `go/v1.0.0` not tagged. Medians at `f06bc1b` (5 runs, 1 s, in-memory store): `CurrentUser` 2,741 ns/op (3,184 B/op, 44 allocs/op), `ScopedCurrentUser` 3,880 ns/op (3,888 B/op, 63 allocs/op), envelope read 3,652, parse 3,701, encode 1,707 ns/op; no speedup is claimed. Rust per-mount test `t12_scoped_throttle_budgets_are_per_mount` added in `crates/iron-auth-core/tests/scopes.rs` and passes (`cargo test -p iron-auth-core --test scopes t12_scoped_throttle_budgets_are_per_mount`: 1 passed). GSC-24/27 done on branch; GSC-25 non-goal, GSC-28 SQL notes only (no SQL adapter test), GSC-29/30 open |

| 2026-12-20 | AUTH-14 positive unlock shared case lands under fixture spec v10: `conformance/fixture/spec.json` and both fixture hosts set `auth.maximum_attempts` 2, Rust `unlock()` and Go `Unlock()` clear the account `login:` throttle so sign-in succeeds, and `conformance/cases/auth/devise_lockable_positive_unlock.json` sends two bad passwords to reach lockout, captures the unlock mail token from the lockout mail, unlocks with `GET /auth/unlock?token=...` and signs in again | iron and Go pass 98 shared cases (97 core, 98 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `96147949b1264bd458520aaff5b0ad1eac5d10298e29027bffe0d30116285bd6`; `cargo test -p iron-auth-core --test iron_parity lockout_issues_one_unlock_link_and_unlock_restores_sign_in --locked` passes, both conformance CLIs pass 20/20 auth and 98/98 all, and `go test ./...` / `go vet ./...` pass; AUTH-14 stays partial for timeoutable, positive confirmation and the real Rails/Devise suite |

| 2026-12-20 | A2-21 clean-commit release provenance: generated release records no longer count as dirty source files in either generator; both `--check` scripts verify a recorded commit equal to `HEAD` or one records-only follow-up commit whose parent is the recorded commit and that changes only the four generated release records, and reject `dirty: true` records and uncommitted source changes. Records regenerated on a clean source commit (`dirty: false`) and committed as a records-only follow-up; shared git rules live in `scripts/release-records.mjs` and `bun test scripts/release-records.test.mjs` passes 3 tests; both unsigned, crate tarballs not covered | `bun scripts/release-provenance.mjs --check` and `bun scripts/release-artifacts.mjs --check` pass on the branch HEAD (1,285 source artifacts; built record covers the executable and 473-component SBOM; no external signing or reproducible-build claim). Next task list is in `KANBAN.md`: positive confirmation shared case, O-02 Rails ORM and real Rails/Devise suite remainder, plus owner/external/blocked items |

| 2026-12-20 | AUTH-14 timeoutable shared case lands at fixture spec v10: the Rust core adds `Auth::with_clock` and threads the host clock through session timeout, lockout expiry, throttle windows, reset/confirmation/unlock/magic/remember/TOTP/API-token expiry and page/decision grace checks; `iron::auth::Auth::with_clock` exposes the same seam and the Rust fixture reads the live test clock (Go already uses `Config.Now`); shared case `auth.timeoutable.session_timeout` signs in, keeps the session valid at 1,799 seconds and proves it expires exactly at 1,800 seconds without sleeping | iron and Go pass 99 shared cases (98 core, 99 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `99c7f1d6778ec21e5b86c927536cfd583e85dfeea2aa35ffcd9e6866ca4b6bda`; both conformance CLIs pass 21/21 auth, `cargo test -p iron-auth-core -p conformance-fixture -p iron-conformance --locked` passes (including `host_clock_drives_session_timeout_without_sleeping`), and `go test ./...` / `go vet ./...` pass; AUTH-14 stays partial for positive confirmation and the real Rails/Devise suite |

| 2026-12-20 | AUTH-14 positive confirmation shared case lands at fixture spec v11: `conformance/fixture/spec.json` and both fixtures add `auth.confirmable` (default `false`) and the `POST /__conformance/auth/confirmable` control route (exact boolean body, seeded users stay confirmed with no mail, reset restores off); Rust seeds users through a temporary confirmable-off facade and sets `confirmed_at`, Go sets `Config.Confirmable` for the user and admin scopes and rebuilds auth state; shared case `auth.confirmable.positive_confirmation` enables confirmation, registers a new account, captures the confirmation mail token, proves unconfirmed sign-in returns 401, confirms the account and signs in | iron and Go pass 100 shared cases (99 core, 100 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`; both conformance CLIs pass 22/22 auth, `cargo test -p conformance-fixture -p iron-conformance --locked` passes (including `auth_confirmable_toggle_validates_and_resets`), and `go test ./...` / `go vet ./...` pass; AUTH-14 stays partial for the real Rails/Devise suite |

**Next action:** B-01, B-04, PR-01..PR-04, I-02, I-21, I-22, P-01..P-06, I-23, ORM-05, O-01, H-01, H-02, AUTH-11, AUTH-01 C-01..C-06, B-02, B-03, I-24, AUTH-10, AUTH-12, AUTH-17, AUTH-02, AUTH-15, AUTH-18, GO-03, AUTH-13, ST-01, ORM-01 and ORM-03 landed, the AUTH-14 Devise test wave and the O-02 Rails ORM waves landed partially; the in-repo Go copy passes `auth.scopes`, and canonical A2-05 is in review on PR #1 (`feat/scopes` at `63afe8a`; merge and `go/v1.0.0` tag pending; GSC-24/27 done on branch, GSC-25 non-goal, GSC-28 SQL notes only, GSC-29/30 open); remaining cards include the open AUTH-14 part (real Rails/Devise suite), I-25 live S3 bucket, the remaining O-02 Rails ORM suite and direct-runner gaps, A2-20 passkey parity (blocked on A2-05 merge/tag and ADR-001), A2-19's canonical brief review and GO-RELOAD-01, and the release-time clean-commit provenance regeneration (an open release-checklist step, not a 2.0 card).
| 2026-12-21 | Iron Core Studio vertical slice verified on work/iron-auth-mail: iron-up one tree with exact UP/Ruby/Python/Rust printings (src/iron.rs emitter, ParseError source lines, reserved support names refused); iron core sync [--from VIEW] [--check]; iron dev watches core/, runs startup sync and rebuilds only when generated Rust or routes change, adopting the serving revision only when a build served it; MCP get_core_state and the get_errors core entry; examples/core-studio blog app at revision 13a449ecf83c with core/app.up and three checked-in views (blog.rb, blog.py, blog.rs) plus CS-01. Docs: CORE_STUDIO.md, CORE_STUDIO_BLOG.md, CORE_STUDIO_2.md, examples/core-studio/README.md, DEV_MCP.md, README, CHANGELOG, KANBAN, ROADMAP_2.0, RELEASE, crates/up/REPORT.md, site registry, home page and the 2.0 board card. | cargo test -p iron-up 31 pass (3 unit, 4 behavior, 3 demo, 6 refusals, 7 emitter, 8 round-trip); cargo test -p core-studio 3 pass; cargo test -p iron-cli --bin iron -- core mcp parses_core_sync 30 pass (17 core, 1 parse, 12 MCP); cargo test -p iron-cli --test dev_core_process 2 pass; cargo test -p iron-cli --test dev_mcp_process 1 pass; iron core sync --check ok; bash examples/core-studio/smoke.sh pass; site docs and links checks run in the publish pass. Core v0 limits stay named; Phase 2 CS-02..CS-07 planned in CORE_STUDIO_2.md. |

| 2026-12-21 | Core Studio Phase 2 CS-02 durable JSON store in `crates/up/src/iron.rs`: `emit_iron` generates a store selected by `IRON_CORE_DATA` at first use (unset or empty keeps the in-memory store); set to a path it loads and validates `next_id` and records from a JSON file (a missing file starts empty), saves after create/update/destroy through `.<name>.<pid>.tmp` in the same folder renamed over the target, answers `500 {"error":"core store: <detail>"}` on a load error (file untouched) or a failed save (previous records and `next_id` restored in memory), refuses `create` when `next_id` is already `i64::MAX` without changing memory or disk, and leaves no temp file. `examples/core-studio/src/generated_core.rs` regenerated from `core/app.up` (revision `13a449ecf83c`). Docs: `CORE_STUDIO.md`, `CORE_STUDIO_2.md` (CS-02 shipped), `examples/core-studio/README.md`, README, CHANGELOG, KANBAN, ROADMAP_2.0, RELEASE, site home page and generated site docs. | `cargo test -p iron-up` 32 pass (3 unit, 4 behavior, 3 demo, 6 refusals, 8 Iron emitter, 8 round-trip); `cargo test -p core-studio` 7 pass (3 app checks plus real-binary restart keeps records and `next_id`, corrupt/empty/wrongly typed/inconsistent files and a directory path answer 500 and keep the path untouched, failed save rolls back create/update/destroy, exhausted id space answers 500 and stays refused after a restart); `iron core sync --check` ok; `bash examples/core-studio/smoke.sh` pass; `cd site && bun run check:docs` pass. |
| 2026-12-21 | Core Studio dev smoke test extended to a real app: a third real-process test in `crates/iron-cli/tests/dev_core_process.rs` copies the `examples/core-studio` sources and `core/` folder into a temporary folder and builds it with `iron dev` in the shared workspace target folder on the plain `cargo build` path (`IRON_DEV_NO_FAST_LINKER=1`). Over HTTP the running app serves `POST /posts` `201` and `DELETE /posts/1` `409` (`Published posts cannot be deleted`); after a `core/views/blog.rb` edit changes the guard to `423` (`Published posts are locked`), `iron dev` syncs the view, rebuilds and restarts on a new serving generation, and the rebuilt app serves `DELETE /posts/1` `423` with the new message, `GET /posts/1` `200`, `PATCH` `200`, delete after unpublish `204` and `404`. The two probe-crate tests stay. Docs: `CORE_STUDIO.md`, `DEV_MCP.md`, `examples/core-studio/README.md`, README, CHANGELOG, KANBAN, ROADMAP_2.0, RELEASE and the 2.0 board card. | `cargo test -p iron-cli --test dev_core_process` 3 pass (10.90 s); `cargo test -p iron-cli --test dev_mcp_process` 1 pass; `cargo test -p iron-up` 32 pass (3 unit, 4 behavior, 3 demo, 6 refusals, 8 emitter, 8 round-trip); `cargo test -p core-studio` 7 pass; `cargo test -p iron-cli --bin iron -- core mcp parses_core_sync` 30 pass; `bash examples/core-studio/smoke.sh` pass; `cd site && bun run docs && bun run check:docs` pass (43 pages). |
| 2026-12-21 | Core Studio Phase 2 CS-03..CS-07 shipped: one tree holds one to three units, zero to two validation rules per model (`presence`, `length min N max M`), an optional `update` guard and a `destroy` guard, printed and parsed by UP, Ruby, Python and Rust, run by the interpreter and emitted Rust, covered by the random generator and the `article`/`catalog` demos. Emitted Rust adds per-unit stores behind `IRON_CORE_DATA` (file, or folder of `<segment>.json` for several units) with an OS lock on `.<name>.lock` and a fresh reload under the lock on every write, reload retry after a corrupt file is fixed, `limit`/`offset` list queries and the `x-iron-core-revision` header. CLI: `iron core sync --dry-run`, `iron core verify --base URL`, `iron core openapi`, `iron core script`, `iron new --core`; `iron deploy:init` and `iron smoke` detect core apps; MCP adds `get_core_openapi` and `preview_core_edit` (eight tools), list-shaped concepts, `superseded_views` and refusal `hint`. Docs: `CORE_STUDIO.md`, `CORE_STUDIO_2.md` (closure record), `DEV_MCP.md`, `examples/core-studio/README.md`, README, CHANGELOG, KANBAN, ROADMAP_2.0, RELEASE, `crates/up/REPORT.md`, site registry and generated docs. | `cargo test -p iron-up` 44 pass (6 unit, 9 behavior, 3 demo, 6 refusals, 12 emitter, 8 round-trip); `cargo test -p core-studio` 9 pass; `cargo test -p iron-cli --bin iron` 313 pass (26 core, 13 MCP tests); `cargo test -p iron-cli --test dev_core_process` 3 pass; `cargo test -p iron-cli --test dev_mcp_process` 1 pass; `cargo test -p iron-cli --test deploy_smoke` 3 pass; `iron smoke` in `examples/core-studio` 4 checks pass; `iron core verify --base URL` 22 steps match core/app.up (revision 13a449ecf83c); `sh examples/core-studio/smoke.sh` pass; `cd site && bun run docs && bun run check:docs` pass. Docker image build not run (Docker not installed). |
| 2026-12-21 | Core Studio CS-08 rollback and follow-up guards: CoreState keeps the canonical UP bytes of the last 5 distinct synced revisions in `.iron/core-history/<revision>.up` (loaded at dev startup, corrupt snapshots dropped, refusals never recorded, failed snapshot write never fails a sync) and `get_core_state.history` lists `{revision, sha256, current}` newest first; new `iron core restore <revision>` verifies the snapshot hash, parses, validates and prints it, writes through the sync path or prints `ok: already at revision <rev>`, and refuses unknown, malformed, corrupt or mismatched revisions without writing; a running `iron dev` rebuilds and serves the restored revision. The emitted store reloads its JSON file on every use (fresh cross-process reads) and waits at most 2 s for its write lock (500 `the store lock is still held after 2000 ms; try again`). `iron smoke` runs the full `iron core verify` script for core apps (5 checks on the example). Sync `--check`, `--dry-run` and MCP preview share one plan comparison; the docs renderer lints Markdown sources; `DEV_MCP.md` tool headings are pinned to `tools/list` order. Docs: `CORE_STUDIO.md`, `CORE_STUDIO_2.md` (CS-08 shipped), `DEV_MCP.md`, `examples/core-studio/README.md`, README, CHANGELOG, KANBAN, ROADMAP_2.0, RELEASE, `crates/up/REPORT.md`, site registry and generated site docs. | `cargo test -p iron-up` 44 pass; `cargo test -p core-studio` 10 pass; `cargo test -p iron-cli --bin iron` 322 pass (34 core, 14 MCP); `dev_core_process` 3 pass; `dev_mcp_process` 1 pass; `deploy_smoke` 3 pass; `iron smoke` in `examples/core-studio` 5 checks pass; `iron core sync --check` ok; `sh examples/core-studio/smoke.sh` pass; `cd site && bun run docs && bun run check:docs` pass. |
| 2026-12-21 | Core Studio Phase 3 (slices 4-11) shipped: relations (`belongs_to`/`has_many`, cascade/restrict, nested routes), query `filter`/`sort` with `400 invalid query: ...`, validation depth (`unique`, `range`, optional message, up to four rules per model), SQLite store (`IRON_CORE_DATA=sqlite://<path>`, schema v1, foreign keys, indexes, `BEGIN IMMEDIATE` via `iron::rusqlite`), opt-in HTML views (`respond html`, `new`/`edit`, escaped forms, 303 redirects), Ruby/Python behavior parity (`scripts/core-parity.{rb,py}`, 119 steps each), whole-app graduation (`iron core graduate`, `.iron/core-graduated.json`, ownership in `get_core_state`) and release hardening (`scripts/release-crates.mjs`, `scripts/reproducible-build.mjs`, `scripts/release-sign.mjs`, `scripts/release-hardening.test.mjs`, `.github/workflows/release.yml`, `docker/core-studio.Dockerfile`, `RELEASE.md`). New example `examples/core-catalog/` at revision `8e610928d3f4`; generated Rust compiles with zero warnings. Docs: `CORE_STUDIO_3.md`, `CORE_STUDIO.md`, `CORE_STUDIO_2.md`, `DEV_MCP.md`, README, CHANGELOG, KANBAN, ROADMAP_2.0, RELEASE, `crates/up/REPORT.md`, site registry and generated docs. | `cargo test -p iron-up --tests` 46 pass; `cargo test -p core-studio` 10 pass; `cargo test -p core-catalog` 5 pass; `cargo test -p iron-cli --test core_parity` 1 pass (Ruby and Python each 119/119 steps); Docker build, real external GPG signing and GitHub workflow execution stay unrun on this host. |
