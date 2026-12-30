# Authentication

Rails without Devise means writing registration, password hashing, sessions,
password recovery, confirmation, lockout and remember-me yourself. iron ships
those as `iron::auth`, a Devise-shaped layer that works in an iron application
and in an axum service that mounts its router. `iron::auth` is not standalone:
the service still uses iron's database and session store. The `iron-auth-*`
crates (core, HTTP, Axum/Actix/Poem/Rocket adapters and SQLx stores) are the
standalone path.

It is a Rust implementation, not a Ruby compatibility layer. Passwords use
Argon2id, sessions live on the server, one-time tokens are stored as SHA-256
digests, and every mutation is CSRF-protected. The Rust and Go ports share one
core contract; this manual is the Rust side, and the
[canonical Go README](https://github.com/Bindles/ironauth) is the Go side.

> **Build status, December 25, 2026.** Phase 1 is complete and the framework
> adapters and SQLx stores are in the tree. `iron-auth-core` owns the full auth
> service, `iron-auth-http` is the neutral HTTP seam, `iron-auth-axum`,
> `iron-auth-actix`, `iron-auth-poem` and `iron-auth-rocket` mount it on their
> hosts, `iron-auth-sqlx` provides SQLite, PostgreSQL and MySQL stores over
> SQLx 0.9.1, and `iron::auth` is a thin wrapper over the same core with the 45
> old tests unchanged. The external API fixture is in the tree. The five auth
> migrations create five tables: `users`, `auth_tokens`, `auth_api_tokens`,
> `auth_totp` and `audit_events`; the SQLx crate ships the same tables as SQL
> files per backend. The iron adapter uses iron's own database adapters. This
> manual describes the current iron, Axum, Actix, Poem, Rocket and SQLx product.
> Read [the product map](AUTH_MULTI_FRAMEWORK.md),
> [the kickoff story](AUTH_MULTI_FRAMEWORK_BLOG.md) and
> [the build log](AUTH_BUILD_LOG.md).

**What ships today.** Registration and password sign-in/out; server-side
sessions with remember-me, an absolute timeout and sign-in tracking;
confirmation, password reset, unlock and lockout; magic links; TOTP with
one-use codes and one-use recovery codes; optional Google, GitHub and Microsoft
OAuth sign-in behind one provider seam; account email and password changes,
OAuth linking, account deletion and the account page; CSRF-protected forms and
a JSON session endpoint; scoped API tokens with rotation; and durable auth
audit events. Per-scope module selection, configurable email rules, built-in
HTML page overrides and optional WebAuthn passkey enrollment, sign-in and
step-up are available too. Passkeys use `iron-auth-passkey` behind the
non-default `passkey` feature and a pluggable store. The layer has no generic
OpenID Connect provider beyond the built-in seam, tenant isolation or role
model, and its throttles are in memory. Session inventory and audit queries
are in the tree.

Start with the [five-minute demo](AUTH_DEMO.md) if you want the running product
first. The [Rust vs Go comparison](AUTH_PORTS.md) explains the second
implementation, and the [auth blog](AUTH_BLOG.md) records why both exist.

## Install it

The `auth` feature is on by default.

```rust
use iron::prelude::*;

let mut app = Application::new("blog");
app.install_auth(AuthConfig::default())?;
```

`install_auth` adds the five auth migrations, `create_auth`,
`create_auth_totp`, `create_auth_api_tokens`, `create_auth_audit_events` and
`add_auth_totp_last_used_step`, and mounts `/auth`. `app.migrate().await?`
creates the tables. The plain method uses a discarding mailer, so recovery,
confirmation and magic-link messages are not delivered; for a real deployment
use the mailer form:

```rust
use std::sync::Arc;
use iron::auth::MemoryMailer;

let mailer = Arc::new(MemoryMailer::new());
app.install_auth_with_mailer(AuthConfig::default(), mailer.clone())?;
```

Any `Arc<dyn Mailer>` works. `Email` contains `to`, `subject`, a plain-text
`body` with the action link, an optional HTML `html` body, and a `purpose`
(`reset_password`, `confirmation`, `unlock`, `magic_link` or `security`). Auth
mail sets both `body` and `html` from the templates in
`iron-auth-core/templates/auth/` and the built-in `iron-i18n` catalogs
(`locales/auth/en.json` and `pl.json`). Set `AuthConfig::locale` to pick the
language; an unsupported locale falls back to English. An application can load
another locale or replace built-in keys with `Auth::with_mail_translations`
(use `iron::view::i18n::Translations` in iron or
`iron_auth_core::MailTranslations` in the core). The service reads only the
`auth.mail.*` subtree and merges it over the built-in catalogs. Other messages
are ignored, and locales merge by language subtag (`fr-CA` under `fr`), so a
view catalog can be passed unchanged. A locale with no auth mail messages adds
no language, and a missing key falls back to the built-in catalog for that
locale, then English. The locale belongs to one auth service, not to one
request or user; links use the configured `path_prefix`, including
`/admin/auth` for a named scope. Delivery failures are not
account-existence signals, so the service answers the same way when a message
cannot be sent.

The `iron-mail` crate provides the transport bridge, so one SMTP setup serves
application mail and auth mail:

```rust
use std::sync::Arc;
use iron_mail::{AuthMailer, SmtpTransport};

let transport = SmtpTransport::new("smtp.example.com:587")
    .starttls()
    .with_credentials("user", "secret");
let mailer = Arc::new(AuthMailer::new(transport, "Notes <notes@example.com>"));
app.install_auth_with_mailer(config, mailer)?;
```

`AuthMailer` accepts any `iron_mail::Transport`, including `MemoryTransport`
in tests.

### Add it to an existing app

`iron generate auth` writes `src/auth.rs`, calls it from `src/main.rs`, and
writes `AUTH_SETUP.md`. The generated module calls `install_auth`, so the
routes and the five migrations still come from iron, not from a copy:

```bash
iron generate auth
```

A second run refuses to overwrite the files; pass `--force` to replace them.

### Override the auth pages

`iron generate auth:views [Scope]` writes starter HTML templates under
`views/auth` (or `views/auth/<scope>`). The application passes its configured
`Config::views_path` to auth, so these files override the built-in pages
without extra configuration; a direct `Auth` core caller can set
`AuthConfig::views_dir`. A missing file falls back to the built-in page. A
file is named after the page: `login.html`, `register.html`, `forgot.html`,
`reset.html`, `magic.html`, `confirmation.html`, `unlock.html`,
`request_email.html`, `message.html`, `account.html`, `api_tokens.html`,
`sessions.html`, `totp_challenge.html`, `totp_setup.html` and
`recovery_codes.html`.

Templates use `{{ name }}` placeholders. `{{content}}` inserts the built-in
escaped inner markup; `{{title}}`, `{{app_name}}`, `{{page}}` and
`{{scope}}` are always available, and pages add values such as
`{{csrf_token}}`, `{{email}}`, `{{error}}`, `{{action}}` and action URLs. All
placeholders except `{{content}}` are HTML-escaped. Unknown placeholders stay
unchanged.

### Multiple scopes

A named scope has its own users, tokens, TOTP secrets, cookies, CSRF token,
route mount and mailer. The default `user` scope keeps the unprefixed tables
(`users`, `auth_tokens`, `auth_api_tokens`, `auth_totp`) and `/auth`. A named
scope such as `admin` derives `/admin/auth`, four prefixed tables
(`admin_users`, `admin_auth_tokens`, `admin_auth_api_tokens`, `admin_auth_totp`)
with prefixed indexes, and the `_iron_auth_<scope>_session` cookie store. Both
scopes can sign in together on one host session; sign-in, sign-out, timeout
and CSRF on one mount do not touch the other. The shared `audit_events` table
stays shared.

```rust
use std::sync::Arc;
use iron::auth::{AuthConfig, MemoryMailer};

app.install_auth(AuthConfig::default())?;
let mut admin = AuthConfig::for_scope("admin")?;
admin.base_url = "https://example.com".to_string();
admin.after_sign_in_path = "/admin".to_string();
app.install_auth_in("admin", admin, Arc::new(MemoryMailer::new()))?;
```

Call `install_auth_in` before `app.migrate()`. Each scope's migration is
idempotent; rollback drops only that scope's four tables. `app.auth_in("admin")`
returns the scope service and `app.auth_scopes()` iterates the installed
scopes. Duplicate scope names, table prefixes, path prefixes or cookie names
fail at startup. The default `install_auth` path is unchanged.

Or generate the module and setup notes:

```bash
iron generate auth admin
```

This writes `src/auth_admin.rs`, wires `install_auth_in` into `src/main.rs`,
creates `views/auth/admin/.keep` and writes `AUTH_SETUP_admin.md`. Replace the
generated discarding mailer with your real mailer before deployment. The
conformance fixture and `examples/reference` both mount `user` at `/auth` and
`admin` at `/admin/auth`.

Scope isolation passes in Rust and in the in-repo Go port (`go test` plus the
legacy `auth.scopes` vector and the shared `auth.scopes` case, GO-AUTH-01,
2026-12-18); canonical `Bindles/ironauth` stays `go: absent` until GSC-20. The
Actix, Poem and Rocket adapters now carry the full browser CSRF and session
flow in `scope(auth)` over `actix-session`, `route(auth)` over Poem's
`ServerSession`, and `routes(auth)` over Rocket private cookies and the
adapter's server-side `Fairing` store, and their bearer extractor/guard seams
carry `Principal.scope`; the Axum and iron paths keep the same scope rules.
<a id="standalone-axum"></a>

### Axum without the application layer

The router is axum, so an axum service can mount it without `Application`:

```rust
use std::sync::Arc;
use iron::auth::{Auth, AuthConfig};
use iron::orm::Database;
use iron::session::SessionStore;

let auth = Auth::new(
    Database::memory(),
    Arc::new(SessionStore::new("_app_session", 36_000)),
    AuthConfig::default(),
)?;
let router = auth.router(); // already nested under /auth
```

This is router-only use, not a standalone auth crate. `Auth::new` takes an
`iron::orm::Database` and an `Arc<iron::session::SessionStore>`. The handlers
read and write iron's `Session`, use iron's `Request`, `Response` and `Status`
types, and the five migrations are iron migrations. You skip the controller
pipeline and the `Application` container. You do not skip iron's storage or
session layer.

#### The standalone crates

The five pieces are in the tree:

1. **A store interface.** `iron_auth_core::AuthStore` covers users, one-time
   tokens, API tokens, TOTP rows and audit events. `iron::auth` implements it
   over iron's ORM, and `iron-auth-sqlx` implements it for SQLite, PostgreSQL
   and MySQL. `consume_token` is one atomic operation.
2. **A session interface.** `iron_auth_core::Session` has get, set, remove,
   regenerate and destroy; the host adapters bridge `tower-sessions`,
   `actix-session`, Poem's `ServerSession` and Rocket private-cookie sessions.
   The core keeps the CSRF rotation and the TOTP challenge keys.
3. **A neutral HTTP layer.** `iron-auth-http` owns status, headers, cookies,
   security headers and body bytes; `iron-auth-axum`, `iron-auth-actix`,
   `iron-auth-poem` and `iron-auth-rocket` parse forms, read cookies and render
   the shared `Reply`.
4. **Host-owned migrations.** `iron-auth-sqlx` ships
   `migrations/{sqlite,postgres,mysql}/{0001_auth,0002_totp_step}.sql` and a
   `sqlx::migrate::Migrator` per backend. The application runs it; the tables
   stay `users`, `auth_tokens`, `auth_api_tokens`, `auth_totp` and
   `audit_events`.
5. **Tests without iron.** The core, SQLx store, schema parity and adapter
   suites run without iron. `iron::auth` keeps its tests unchanged.

An Axum app can use a SQL database without iron:

```toml
iron-auth-core = "1.0"
iron-auth-axum = "1.0"
iron-auth-sqlx = { version = "1.0", features = ["postgres"] }
```

```rust
use std::sync::Arc;
use iron_auth_core::{Auth, AuthConfig, CookieConfig};
use iron_auth_sqlx::postgres::{PostgresStore, MIGRATOR};

MIGRATOR.run(&pool).await?;
let auth = Auth::new(
    Arc::new(PostgresStore::new(pool)),
    AuthConfig::default(),
    CookieConfig::default(),
)?;
```

`iron-auth-sqlx` uses SQLx 0.9.1 and needs Rust 1.94. The `sqlite` feature is the
default; `postgres` and `mysql` select the other stores, and `mysql` enables
`sqlx/mysql-rsa` for MySQL 8 accounts without TLS. See
[AUTH_AXUM.md](AUTH_AXUM.md) and [AUTH_CRATES.md](AUTH_CRATES.md). `iron::auth`
remains the iron-integrated path described above.

## Upgrade from 0.2

`install_auth` now adds five migrations. The new one is
`20261214000001 add_auth_totp_last_used_step`; run `app.migrate()` as usual and
expect exactly one applied migration on an existing database.

- **Existing TOTP rows keep their secret.** `last_used_step` is nullable, so
every row starts at NULL. The first accepted authenticator code records its
clock step; from then on the same code is refused inside its window. A row with
no accepted code since the upgrade behaves as before.
- **Old password hashes are rewritten once.** After a successful sign-in, a
hash whose Argon2id parameters are older than the current ones is replaced with
a current hash. The write compares the verified hash before it saves, so a
concurrent password reset is not overwritten. It changes no token, session or
session version. A custom store that does not implement `rehash_password`
skips this step and still signs in.
- **The schema upgrade adds no route.** This release does add the
`/auth/sessions` routes and asks for the current password before a two-factor
change; an existing page form or API client must send it. The five migrations
are forward-only, as the earlier four were; recover with a database backup and
the matching binary rather than by rolling a migration back.

## Routes

| Method | Path | Purpose |
|---|---|---|
| `GET` | `/auth` | Redirect to sign-in or the post-sign-in path |
| `GET`, `POST` | `/auth/login` | Sign-in page and action |
| `GET`, `POST` | `/auth/register` | Registration page and action |
| `POST` | `/auth/logout` | Destroy the session and revoke remember-me |
| `GET`, `POST` | `/auth/totp` | Second-factor challenge after a password, magic or OAuth sign-in |
| `GET` | `/auth/account` | Account page: email, password, OAuth link, TOTP and deletion |
| `POST` | `/auth/account/email` | Change the address, with the current password |
| `POST` | `/auth/account/password` | Change the password, with the current one |
| `POST`, `DELETE` | `/auth/account/delete` (or `DELETE /auth/account`) | Delete the account, with the current password |
| `POST` | `/auth/account/{provider}/disconnect` | Remove the linked Google, GitHub or Microsoft subject |
| `POST` | `/auth/account/totp/start` | Begin TOTP enrollment and show the secret, with the current password |
| `POST` | `/auth/account/totp/confirm` | Confirm a code and turn TOTP on, with the current password |
| `POST` | `/auth/account/totp/disable` | Turn TOTP off with a current code and the current password |
| `POST` | `/auth/account/totp/recovery` | Replace the unused recovery codes, with the current password |
| `GET` | `/auth/sessions` | List the account's active sessions (HTML page, or JSON with `Accept: application/json`) |
| `POST` | `/auth/sessions/{id}/revoke` | Revoke one session owned by the signed-in account |
| `POST` | `/auth/sessions/revoke-others` | Revoke every other session of the account |
| `GET`, `POST` | `/auth/password/forgot` | Request a reset link |
| `GET`, `POST` | `/auth/password/reset?token=…` | Choose a new password |
| `GET`, `POST` | `/auth/confirmation?token=…` | Confirm an address; POST resends |
| `GET`, `POST` | `/auth/unlock?token=…` | Unlock an account; POST requests a link |
| `GET`, `POST` | `/auth/magic?token=…` | Passwordless sign-in; POST requests a link |
| `GET` | `/auth/session` | Current user and CSRF token (JSON or HTML) |
| `GET` | `/auth/api-tokens` | Signed-in token page, or the account's token list as JSON |
| `POST` | `/auth/api-tokens` | Issue a token; the raw value is shown once |
| `POST` | `/auth/api-tokens/{id}/revoke` | Revoke one token owned by the signed-in account |
| `GET` | `/auth/oauth/{provider}/start` | Optional Google, GitHub or Microsoft consent redirect (`oauth` feature) |
| `GET` | `/auth/oauth/{provider}/callback` | Optional provider callback (`oauth` feature) |
| `GET` | `/auth/passkeys` | Passkey list and management page, or JSON with `Accept: application/json` (`passkey` feature) |
| `POST` | `/auth/passkeys/register/start` | Begin passkey enrollment (signed in, fresh authentication required) |
| `POST` | `/auth/passkeys/register/finish` | Finish enrollment with the credential JSON string in `credential` |
| `GET` | `/auth/passkeys/sign-in` | Passkey sign-in page |
| `POST` | `/auth/passkeys/sign-in/start` | Begin account-known passkey sign-in by email |
| `POST` | `/auth/passkeys/sign-in/finish` | Finish passkey sign-in and issue a session or TOTP challenge |
| `POST` | `/auth/passkeys/step-up/start` | Begin a fresh passkey verification for the signed-in account |
| `POST` | `/auth/passkeys/step-up/finish` | Finish step-up and record fresh authentication |
| `POST` | `/auth/passkeys/{id}/rename` | Rename one credential owned by the signed-in account |
| `POST` | `/auth/passkeys/{id}/remove` | Remove one credential after a freshness and last-factor check |

Every page is self-contained HTML with no JavaScript or asset pipeline. The
page GET routes always render HTML. The state-changing actions, `/auth/session`,
`/auth/account`, the TOTP actions, the session routes and the token routes also
accept `Accept: application/json` (or a JSON request body) and return JSON.
Passkey start and finish endpoints return JSON challenges and results. The
built-in HTML fallback shows the ceremony JSON and a form with the state id,
CSRF field, optional name and a `credential` textarea for the WebAuthn response
JSON; it includes no client-side JavaScript, so a browser integration must
call `navigator.credentials.create` or `navigator.credentials.get` itself. A
password-less account (OAuth
or passkey only) has no password to enter; its TOTP
management requires a sign-in in the last five minutes instead. A resumed
remember-only session must sign in again before any two-factor change, even if
it sends the password. A host that calls `begin_totp`, `confirm_totp`,
`disable_totp` or `regenerate_totp_recovery_codes` directly authorizes the call
itself. Successful JSON sign-ins return `{ "user": …, "remember": true|false, "totp_required":
false }`; the session is in the `Set-Cookie` header. An account with TOTP on
returns `totp_required: true` and no session until the second factor succeeds.
Errors use one shape:

```json
{ "error": { "message": "Invalid email or password.", "fields": {} } }
```

Validation failures add a field map, for example
`{"email":"has already been taken"}`.

## Configuration

`AuthConfig` has safe defaults; every field is public.

| Field | Default | Meaning |
|---|---|---|
| `app_name` | `"iron"` | Name in pages and mail |
| `base_url` | `http://localhost:3000` | Absolute origin for mail links; set this to the public origin in production |
| `scope` | `user` | Scope name; `admin` derives `/admin/auth` and `admin_` tables |
| `table_prefix` | empty | Table prefix; empty derives `<scope>_` for a named scope |
| `path_prefix` | `/auth` | Router mount point; a named scope derives `/<scope>/auth` |
| `confirmable` | `false` | Require email confirmation before sign-in |
| `allow_unconfirmed_access_for` | zero | Grace period for unconfirmed accounts |
| `reset_within` | 15 minutes | Reset-link lifetime |
| `confirmation_within` | 3 days | Confirmation-link lifetime |
| `unlock_in` | 1 hour | Unlock-link lifetime and lockout duration |
| `magic_within` | 15 minutes | Magic-link lifetime |
| `remember_for` | 30 days | Remember-cookie lifetime |
| `timeout` | 30 minutes | Absolute server-side session lifetime; zero disables |
| `maximum_attempts` | 5 | Bad passwords before lockout |
| `minimum_password_length` | 15 | Minimum, in characters; NIST single-factor floor |
| `maximum_password_length` | 128 | Maximum, in characters |
| `secure_cookies` | `false` | `Secure` on the remember cookie |
| `protect_from_forgery` | `true` | Verify the session authenticity token |
| `sign_in_after_reset` | `false` | Start a session after a reset |
| `after_sign_in_path` | `/` | HTML redirect after sign-in |
| `after_sign_out_path` | `/auth/login` | HTML redirect after sign-out |
| `throttle_attempts` | 10 | Failed-login attempts allowed per account in the window |
| `throttle_window` | 5 minutes | Cool-down window for the account and IP throttles |
| `trust_proxy_headers` | `false` | Trust `X-Forwarded-For` / `X-Real-IP` for the client address |
| `totp.issuer` | app name | Name an authenticator app shows |
| `totp.period` | 30 seconds | How long each code stays valid |
| `totp.skew` | 1 | Neighboring periods accepted for clock drift |
| `totp.digits` | 6 | Code length, 6 to 8 |
| `totp.recovery_codes` | 10 | One-time recovery codes, 0 to 32 |
| `totp.challenge_ttl` | 5 minutes | How long a pending second-factor challenge listens |
| `google` | `None` | Optional Google OAuth client; only with the `oauth` feature |
| `github` | `None` | Optional GitHub OAuth client; only with the `oauth` feature |
| `microsoft` | `None` | Optional Microsoft OAuth client; only with the `oauth` feature |
| `passkey` | `None` | Optional `PasskeySettings` (relying-party id, origin, name); only with the `passkey` feature |
| `views_dir` | derived | Directory of HTML page overrides; the facade fills it from `Config::views_path` |
| `modules` | all on | Per-scope `AuthModules` module selection |
| `email_rules` | standard | `EmailRules` presence and format policy |

Set `base_url` to the public origin before deploying. The default is the local
development origin, so reset, confirmation, unlock and magic links would
otherwise point at `localhost`. The session cookie's flags belong to the shared
`SessionStore`; set `SessionStore::secure(true)` there so auth and controllers
agree. The auth `secure_cookies` field controls only the separate remember
cookie.

### Modules per scope

Each scope has its own `AuthModules`. Every field defaults to `true`, so the
default behavior is unchanged. Disable a module with `AuthModules::all().set(
"registerable", false)` or construct the struct directly. A disabled module
answers its routes as `404`, removes its links and forms from the built-in
pages, and refuses its direct service calls. The fields match the Devise names:
`database_authenticatable`, `registerable`, `recoverable`, `rememberable`,
`trackable`, `validatable`, `confirmable`, `lockable`, `timeoutable`,
`omniauthable`, plus `magic_link`, `two_factor_authenticatable`, `api_tokens` and
`passkeys`. Clearing `modules.passkeys` returns `404` for passkey routes and
hides their links even when `AuthConfig::passkey` is set. Clearing
`modules.confirmable` also turns `confirmable` off during
normalization. Clearing `lockable` stops lockout and lock checks and removes the
unlock route. Clearing `timeoutable` ignores `timeout`; clearing `trackable`
leaves sign-in counters unchanged; clearing `rememberable` ignores remember
requests and stops `resume`. Clearing `validatable` skips the email format rule
while `email_rules.require_presence` still applies. Clearing
`two_factor_authenticatable` hides TOTP pages and refuses TOTP service calls,
but it never bypasses an existing TOTP enrollment: such an account gets `403`
on sign-in until the module is enabled again.

### Test clock

`Auth::with_clock(|| unix_seconds)` in `iron-auth-core`, and the same method on
`iron::auth::Auth`, replaces the system clock for auth. Session timeout,
lockout expiry, throttle windows, reset, confirmation, unlock, magic, remember,
TOTP and API-token expiry, and page/decision grace checks read that clock on
each call. The default is the system clock. A host with a test clock passes a
function that reads it; the conformance fixture does this so the shared
timeout case advances time without sleeping. Go uses `Config.Now` for the same
purpose.

### Email rules

`AuthConfig::email_rules` holds `require_presence` and an `EmailFormat`:
`Standard` (the original conservative shape check), `Any` (a non-empty address
up to 254 bytes), or `Pattern` (an anchored `*`/`?` glob over the normalized
address, such as `*@example.com`). An empty pattern or one longer than 254
bytes makes `normalized()` fail. Registration, email changes and OAuth provider
profile emails all use the same rules. A rejected address on a form path
returns `422` in the `email` field; an OAuth provider profile with an unusable
address is refused with `401`. Rules do not turn sign-in lookup into an
address-existence check; the unknown-account error stays generic.

### Passkeys

With the non-default `passkey` feature, set `AuthConfig::passkey` to a
`PasskeySettings` value built with `PasskeySettings::new(rp_id, rp_origin,
rp_name)`. The `rp_origin` must match the `rp_id` domain, and plain `http` is
accepted only for loopback hosts such as `http://localhost:3000`. Use
`with_challenge_ttl` and `with_step_up_within` to change the five-minute
ceremony lifetime or the freshness window for enrolling and removing
credentials. `Auth::with_passkey_store` replaces the default in-memory
`MemoryPasskeyStore`; `Auth::with_passkey_service` accepts a prebuilt
`PasskeyService` (the facade binds it to the scope). Credential records carry
their auth scope, so a shared `PasskeyStore` keeps two scopes apart even when
their numeric user ids match. Pending ceremony challenges stay in process
memory, so a multi-process deployment also needs sticky sessions or an external
challenge store (not shipped).

Enrollment is account-known and needs a fresh sign-in (the session start time
or a completed step-up must be inside `step_up_within`). The account page links
to `/passkeys`; `POST /passkeys/register/start` returns `state_id` and the
WebAuthn creation options, and `POST /passkeys/register/finish` accepts the
credential JSON string plus the name. Sign-in is account-known by email; an
unknown account or an account with no passkey gets the same `401` answer. The
passkey crate's WebAuthn flow verifies the user and updates the stored counter.
An account with TOTP enabled still receives its TOTP challenge after a
successful passkey ceremony, and a locked or unconfirmed account cannot bypass
those checks. Removal uses the step-up freshness check and refuses to delete
the last remaining sign-in factor (no password, no TOTP and only one passkey).
Passkey ceremony starts are throttled per account/email (and sign-in starts by
client IP); a successful passkey sign-in clears its account throttle. When a
passkey backend is mounted, account deletion attempts to remove that scope's
passkeys after deleting the account row; a cleanup failure is audited as
`auth.passkey_cleanup` and can leave orphaned credentials. The built-in ceremony
store is in memory; a durable store is the host's job. Username-less
discoverable sign-in is not part of this flow.

**Browser ceremony test (A2-06, 2026-12-20).** The reference app
(`examples/reference`) enables the `passkey` feature and `PasskeySettings` for
the `user` scope. Its relying-party origin defaults to `http://localhost:<port>`
with rp id `localhost`; `REFERENCE_ORIGIN` and `REFERENCE_PASSKEY_RP_ID`
override them for another host. The `admin` scope stays password-only.
`scripts/passkey-ceremony.mjs` starts the reference app and drives headless
Chromium (Playwright 1.55.0) through a CDP virtual authenticator: it enrolls a
passkey, signs out and signs in with the passkey. The local run on 2026-12-20
passed on Chromium 1187; the GitHub Actions Passkey ceremony workflow passed
live on 2026-12-20 in run `50629977190` (job `156226327986`, commit `f4d513c`,
`ubuntu-24.04`, Playwright 1.55.0 Chromium) with register, enroll, sign-out and
passkey sign-in all passing. The script takes
`--reference`, `--playwright-dir`, `--port` and optional artifact paths; see
`examples/reference/README.md` for the command and prerequisites.

### Account deletion

`POST /auth/account/delete` (also `DELETE /auth/account`) needs the current
password in `current_password` (or `password`) and the CSRF token. A missing or
wrong password returns `422` and deletes nothing. A successful delete removes
the user row and all of that account's credentials in one store operation:
remember and one-time tokens, API tokens, TOTP state and recovery codes.
The current scope session and remember cookie are cleared, and the host's
session inventory for the account is revoked when available. When a passkey
backend is registered, the account's passkeys in that scope are removed too
(best effort after the row delete; a cleanup failure is audited as
`auth.passkey_cleanup`). Other accounts and other scopes are untouched. The
built-in account page shows the form; a password-less OAuth-only account must
set a password before it can delete.

## Service API

The HTTP routes are a thin adapter over `Auth`. Controllers and tests can call
the service directly:

```rust
let user = auth.register("ada@example.com", password, password).await?;
let sign_in = auth.sign_in("ada@example.com", password, true, Some(ip), &mut session).await?;
let current = auth.current_user(&session).await?;
auth.sign_out(current.as_ref(), &mut session).await?;
```

`SignIn` has `user`, `remember_token` and `totp_required`. A resume returns
`Resumed { user, remember_token }`: it deletes the presented cookie and stores a
replacement, so a host that calls `resume` must write the new value. `handle`
writes it for an HTTP adapter. When TOTP is on,
`sign_in`, `magic_sign_in` and OAuth sign-in store a short-lived challenge in
the session and return `totp_required: true`; no user is signed in yet.
`sign_in_totp(code, ip, &mut session)` accepts an authenticator code or an
unused recovery code and finishes the sign-in. A password reset is also held at
the challenge until the second factor is given.

The application can start a reset for an administrator with
`auth.admin_request_password_reset(email)`. Authorize the administrator before
you call it. The method revokes the account's current sessions, API
credentials, the old password and other one-time links, sends the owner a
single-use reset link and a security notice, and takes no password. The owner
chooses the password through the normal reset flow, so the administrator
cannot set it, and a TOTP account still needs the second factor.

Account editing checks the current password, except that a Google-created
account may set its first local password without one:

```rust
auth.change_email(user_id, "new@example.com", current_password).await?;
auth.change_password(user_id, current_password, new_password, new_password).await?;
auth.disconnect_google(user_id).await?; // refused without a password
```

A changed address must not belong to another account. Reset, confirmation,
unlock and magic links for the old address are revoked, and a changed password
revokes every older session and remember cookie.

TOTP enrollment returns the secret and an `otpauth://` URI to show as a QR
code. Nothing is enforced until a valid code is confirmed:

```rust
let (secret, uri) = auth.begin_totp(user_id).await?;
let recovery_codes = auth.confirm_totp(user_id, &code).await?;
auth.regenerate_totp_recovery_codes(user_id, &code).await?;
auth.disable_totp(user_id, &code).await?;
```

The secret is shown once. Each recovery code carries 160 random bits and is
returned once; only a SHA-256 digest is stored in an individual `totp_recovery`
token row. That is above the 112-bit floor for an unsalted digest. Consuming one is a
single atomic delete, so concurrent requests cannot both spend it. Challenge
attempts are limited, and a challenge whose account changed or expired is
refused. The [Rust vs Go comparison](AUTH_PORTS.md#the-recovery-code-difference-is-real)
explains why the Go port uses a different storage shape for the same rule.

### API tokens

An API token is a separate credential from the browser session. The client
receives the raw value once; the database stores only its SHA-256 digest.

```rust
let issued = auth
    .issue_api_token(user_id, "cli", Duration::from_secs(30 * 24 * 60 * 60))
    .await?;
let user = auth.authenticate_api_token(&issued.raw).await?;
let tokens = auth.list_api_tokens(user_id).await?;
auth.revoke_api_token(user_id, issued.token.id.unwrap()).await?;

// A scoped token, and a rotation that keeps the old value alive for one hour.
let scoped = auth
    .issue_api_token_with_scopes(
        user_id,
        "deploy",
        Duration::from_secs(90 * 24 * 60 * 60),
        &["posts:read".to_string(), "posts:write".to_string()],
    )
    .await?;
let user = auth
    .authenticate_api_token_with_scope(&scoped.raw, "posts:write")
    .await?;
let replacement = auth
    .rotate_api_token(user_id, scoped.token.id.unwrap(), Duration::from_secs(90 * 24 * 60 * 60), Duration::from_secs(60 * 60))
    .await?;
```

`RequestGuard::user(&auth, &headers)` reads `Authorization: Bearer …` and
returns the account. Expired and revoked tokens return `None`; expired rows are
deleted. A locked account does not authenticate, and neither does an
unconfirmed one unless its grace window is on. A token has a name for the
application, an expiry and a last-used time. It does not create a session or
replace TOTP on the browser sign-in path.

A rotation creates a new token with the old name and scopes and gives the old
token an explicit overlap before it expires. `POST /auth/api-tokens` accepts an
optional `scopes` field, separated by commas or spaces; the JSON list returns
the normalised scopes. A password reset now also sends an owner security notice,
revokes browser and API credentials, and invalidates outstanding reset,
confirmation, unlock and magic links. Using a TOTP recovery code does the same
before the new session starts.

Changing or resetting a password revokes every API token for the account, as
it already revokes remember tokens. `last_used_at` is best effort and is
refreshed at most once a minute for a sequential client, so a busy client does
not write on every request; a simultaneous cold burst can write more than once.
Authentication is never sampled: the digest, expiry, revocation and account
state are checked each time. The returned account is the same safe view as
`current_user`, including the real TOTP status and remaining recovery-code
count when TOTP is on.

Signed-in users can manage tokens from `GET /auth/api-tokens`. The page lists
only that account's rows, offers an issue form, and has a revoke form per token.
`POST /auth/api-tokens` accepts `name` and `expires_in_days`; the raw value is
shown once in the response. `POST /auth/api-tokens/{id}/revoke` removes a token
only when it belongs to the signed-in account. The JSON list uses `id`, `name`,
`created_at`, `expires_at` and `last_used_at`; it never includes the digest or
the raw value.

The `auth_api_tokens` table is one of the five auth tables; `install_auth` adds its migration.

Recovery and confirmation:

```rust
auth.request_password_reset("ada@example.com").await?;
let user = auth.reset_password(&token, new_password, new_password, &mut session).await?;
auth.resend_confirmation("ada@example.com").await?;
let user = auth.confirm(&token).await?;
```

Lockout and passwordless:

```rust
auth.request_unlock("ada@example.com").await?;
let user = auth.unlock(&token).await?;
auth.request_magic_link("ada@example.com").await?;
let sign_in = auth.magic_sign_in(&token, false, None, &mut session).await?;
```

The in-process HTTP test client and the service share the same session:

```rust
let response = app.call(Request::get("/auth/session").header("accept", "application/json")).await;
assert_eq!(response.status, Status::OK);
```

For a signed-in controller, `Context::current_user()` loads the account and
`Context::auth()` returns the installed service. A filter can reject `None`
in the usual way.

## Performance

The two per-request hot paths have a repeatable benchmark:

```bash
cargo bench -p iron-auth-core --bench auth
cargo bench -p iron-auth-core --bench auth -- --smoke   # one pass
```

The harness creates real accounts and signs them in, then samples
`current_user` and `authenticate_api_token` 2,000 times each. It prints p50,
p95 and mean. The latest controlled A/B ran the parent and this change seven
times each, interleaved. Median p50:

| Path | Before | After | What dominates |
|---|---:|---:|---|
| Password sign-in | 16.9 ms | 17.4 ms | Argon2id; the difference is noise |
| `current_user` | 0.73 µs | 0.61 µs | one user and TOTP read, session |
| API-token auth | 1.53 µs | 1.35 µs | SHA-256 digest and one user read |

The sign-in difference is noise; no Argon2 parameter was reduced. Single-run
records from earlier passes are kept in the dated sections below, but this table
is the one to quote. The API-token path fell earlier because a successful
request no longer writes `last_used_at` every time.

### 2026-12-26: session check envelope fast path

Windows 11 x86_64, rustc/cargo 1.100.1, release bench profile, 2,000 samples
per path, commit `444f324a`, tree clean. Seven runs:

| Path | p50 median | Range across runs | How |
|---|---:|---:|---|
| `current_user` | 1.20 µs | 1.1–1.3 µs (one noisy run 2.4) | `cargo bench -p iron-auth-core --bench auth` |
| API-token auth | 1.80 µs | 1.7–2.0 µs | Same |
| Password sign-in | 20.6 ms | 20.0–22.4 ms | Argon2id; unchanged by this pass |

Before this pass three runs on the same host measured `current_user` 2.3–2.5 µs
and API-token auth 1.7–1.8 µs. The recorded Windows figures in
`AUTH_BUILD_LOG.md` were 1.7–2.3 µs and 2.1–3.4 µs. The host is shared, so one
of the seven runs was an outlier; the median is the value to quote. Raw file:
`benchmarks/results/2026-12-26-windows-auth-hot-path.txt`.

Two changes remove work from every signed-in request:

- **Canonical envelope scan.** `ScopeEnvelope::parse` now scans the compact
  JSON that `to_json` writes directly, borrowing strings from the input and
  building no `Value` tree. Any other valid shape (whitespace, escapes, a
  different key order, extra fields, duplicate keys) goes to a borrowed
  serde path and then the existing general parser, so the error variants and
  fail-closed validation stay the same. A dedicated test checks both the
  accepted canonical form and the fallbacks.
- **One scope only.** `current_user` calls `session_envelope::read_login`, which
  validates the whole envelope but returns only the acting scope's user id,
  session version and start time; it does not allocate the scope map or CSRF
  value. `ScopeEnvelope::parse` went from 1.0 µs to 0.2 µs p50 on this host and
  the full `current_user` check from 2.3–2.5 µs to 1.1–1.3 µs typical.

The API-token path is unchanged; it moved inside the 2.0 µs target on this host
and the seven-run median is 1.80 µs. These paths use an in-memory store; in a
database-backed deployment the store round trip dominates, so treat this as
per-request allocation and parsing hygiene, not a capacity claim. No password
hash parameter changed.

### 2026-12-17: auth mail composition

A release microbenchmark renders one reset link and one security notice
300,000 times in each of three rounds:

```bash
cargo test --release -p iron-auth-core --lib benchmark_auth_mail_render -- --ignored --nocapture
```

| Mail | Before | After |
|---|---:|---:|
| Reset link (text + HTML) | 3.06 µs | 2.00 µs |
| Security notice (text + HTML) | 2.35 µs | 1.70 µs |

The common path now borrows the normalized locale instead of building a
`String` for every message, escapes HTML only when a value contains markup
(the clean case borrows the input), and renders templates with borrowed values
and a pre-sized output buffer. The remaining cost is catalog lookup and
interpolation plus the owned `Email` fields. The benchmark is a manual test,
so it does not slow the normal test suite.

### 2026-12-13: two allocations off the hot paths

Reference run on Linux x86_64 in this workspace, release profile, 2,000
samples per path:

| Path | p50 | p95 |
|---|---:|---:|
| Password sign-in | 17.0 ms | 20.6 ms |
| `current_user` | 0.56 µs | 0.58 µs |
| API-token auth | 1.25 µs | 1.26 µs |

Two per-request allocations are gone:

- `current_user` compared the session version as a `String` it built with
  `to_string` on every request. It now parses the stored value once and compares
  integers.
- A scoped API-token check trimmed and lowercased the required scope into a new
  `String`. It now trims a borrowed slice and compares with
  `eq_ignore_ascii_case`, because stored scopes are already lowercase.

`current_user` p50 moved from 0.59 µs to 0.56 µs in the same session. The
API-token row did not move outside noise. These paths are already sub-microsecond
against an in-memory store; in a database-backed deployment the store round trips
dominate, so treat this as allocation hygiene, not a capacity claim.

### 2026-12-13: skip the check, then remember it

The request path used to load the current user on every request, before routing
to a controller, only to decide whether a remember cookie should be resumed.
That is two store reads (the user and the TOTP row) for a public page that never
asks who is signed in. The dispatcher now checks for the remember cookie first.
Without one there is nothing to resume, so the load is skipped, and a public
request that never calls `current_user` performs no auth read at all.

`Context::current_user` also remembers its answer for the rest of the request,
as Devise does. A layout, a policy and an action share one load instead of each
paying for a store lookup. Calling `session_mut()` clears the cached answer,
because that call can sign the user in, sign them out or rotate the session.
The remember cookie name is built once when the service is created, not on each
request.

The one check that is still needed used to read the user and then the TOTP row
in two separate store calls. `AuthStore::find_user_with_totp` now returns both,
and `MemoryStore` does it under one lock. A SQL store can override the default
with one join; a store that does nothing keeps the old two calls and still
compiles. The iron adapter uses that default. Across seven
interleaved rounds, median `current_user` p50 moved from 0.73 to 0.61 µs, and
API-token auth from 1.53 to 1.35 µs. Sign-in was 16.9 ms before and 17.4 ms
after; the difference is noise.

The gain is therefore in three places: many requests no longer make the check,
a request that asks twice makes it once, and a check that does run makes one
store read instead of two. In a database-backed deployment that is up to two
round trips saved, not a claim that a password hash became cheap. An
order-of-magnitude change to sign-in would mean weakening Argon2id, which this
project will not do.

## Optional OAuth sign-in

The default build is email/password only. Add the `oauth` feature and one or
more clients (`google`, `github`, `microsoft`) to turn on the provider routes
and the **Continue with …** buttons on the sign-in page:

```rust
use iron::auth::{GoogleOAuth, OAuthClient};
let config = AuthConfig {
    base_url: "https://app.example".to_string(),
    google: Some(GoogleOAuth::new(
        std::env::var("GOOGLE_CLIENT_ID")?,
        std::env::var("GOOGLE_CLIENT_SECRET")?,
    )),
    github: Some(OAuthClient::new(
        std::env::var("GITHUB_CLIENT_ID")?,
        std::env::var("GITHUB_CLIENT_SECRET")?,
    )),
    microsoft: Some(OAuthClient::new(
        std::env::var("MICROSOFT_CLIENT_ID")?,
        std::env::var("MICROSOFT_CLIENT_SECRET")?,
    )),
    ..AuthConfig::default()
};
```

Google, GitHub and Microsoft share one seam: `OAuthProvider` names the built-in
providers, `OAuthClient` holds client credentials, and `OAuthApi` exchanges an
authorization code and returns a normalized `OAuthProfile` (`subject`, `email`,
`email_verified`). The facade builds the default HTTP exchange for each
configured provider; core and facade callers can replace one with
`register_oauth_provider` or `with_oauth_provider` for tests or a custom HTTP
stack. `GoogleOAuth`, `GoogleApi`, `google_authorize_url`, `google_sign_in` and
`google_callback` remain compatible aliases on the same flow.

Set each provider's redirect URI to
`<base_url><path_prefix>/oauth/<provider>/callback`; override it with
`GoogleOAuth::redirect` or `OAuthClient::redirect` if the public origin differs
from the server bind. The flow uses authorization code + PKCE S256, binds state
and verifier to the server-side session per provider, and uses the provider's
scopes (`openid email profile` for Google and Microsoft; `read:user user:email`
for GitHub). The callback requires a verified email and a stable provider
subject. It never silently adopts an existing password account from a matching
provider address: an unsigned-in callback whose verified email already belongs
to a local account is refused, with instructions to sign in by password and
connect the provider from that account. A signed-in user may connect a provider
only when the provider address matches their current account and no other
provider is already linked; otherwise the callback is refused. A new OAuth
account creates a confirmed local account. When the subject matches but the
provider has changed the address, the local email is updated if no other
account owns the new address; reset, confirmation, unlock and magic links
issued for the old address are revoked. If another account owns the new
address, the callback is refused. A locked account stays locked and never
receives a session. A TOTP-enabled account receives a challenge after OAuth,
the same as after a password or magic link; OAuth is not a second-factor
bypass. Email format and presence rules apply to provider profiles too.

To connect a provider explicitly, a signed-in user opens
`<path_prefix>/oauth/<provider>/start`; the account page links it when the
provider is configured and the account is not connected, and shows when it is
connected. A refused anonymous callback links to the forgot-password page as
well as back to sign in.

The built-in seam covers Google, GitHub and Microsoft. A generic OpenID
Connect provider beyond them is not included; `AUTH_OIDC.md` lists the checks
it must add in 2.x. `AUTH_GOOGLE_SETUP.md` is a copy-paste brief for Google Cloud
console steps. No paid Google API is involved.

## Auth under hot reload

A development generation swap does not log users out. Users, sessions,
remember tokens, recovery tokens and TOTP rows live in the host-owned store, so
a new generation reads the same rows. A pending TOTP challenge, OAuth state
and CSRF token live in the session, which is also host-owned. The new
generation therefore sees a valid signed-in user and an in-progress second
factor.

The per-generation memory does not survive: the auth service's throttle map and
its Argon2 concurrency semaphore are rebuilt, and a new generation starts with
no pending in-memory attempt counts. That is acceptable for development and is
not a production mode. A host that runs auth behind a reload in a shared
environment should keep rate-limit counters in a shared store, as it would for
multiple production processes. The security rules that protect passwords,
tokens and sessions are unchanged by the reload.

For a hot-reloaded iron worker, keep the database, `SessionStore` and view
engine in `AppServices`; the router and controllers are the replaceable part.
That is the same host-owned-state rule as the rest of the reload seam.

An iron route-table or full-plugin generation swap replaces the live
`RouteTable` inside the built router instead of rebuilding axum, so the auth
routes and handlers update without a router rebuild; in-flight requests finish
on the old table and it then drops (`591f998b`). The same table swap is
available to a generic `hotreload-axum` worker through
`hotreload_axum::routes::RouteTable` and `guest::swap_route_table`.

The same live table can come from `routes.iron` data. `Application::apply_routes_data`
parses and validates the file into a fallible `RouteTable`, so an edit swaps auth
and host routes without compiling; a malformed file returns an error and the old
table keeps serving (`3073d93d`).

## Security model

- **Passwords:** Argon2id with a fresh random salt; a 15-character minimum and
  no composition rules. Unknown emails still verify a dummy hash, so the
  unknown-email and wrong-password paths cost roughly the same.
- **Sessions:** opaque, server-side, `HttpOnly`, `SameSite=Lax`. The session id
  regenerates on sign-in, so a fixated id never becomes authenticated. A
  password reset increments `session_version`, making every older session fail
  `current_user`, and removes confirmation, unlock and magic links. Sign-in and
  OAuth link writes re-check the password hash
  and session version before saving, and account mutations update only the
  columns they own, so a reset that lands mid-request is not overwritten.
- **OAuth linking:** the provider subject is the identity, not the address. An
  anonymous OAuth callback never adopts an existing password account, and a
  signed-in user can connect a provider only to their own account with a
  matching address. A changed provider address rehomes the account only when
  the new address is unused.
- **Second factor:** RFC 6238 TOTP over HMAC-SHA1, 30-second periods, one
  period of clock skew and constant-time comparison. An accepted code records
  its clock step on the `auth_totp` row before the sign-in finishes, so the
  same code cannot be used twice; a replay is answered like a wrong code and
  costs a challenge attempt. The secret is shown once
  and stored on the `auth_totp` row. Each recovery code has 160 random bits and
  only its SHA-256 digest is stored in its own `auth_tokens` row with the
  `totp_recovery` purpose; consuming one is
  an atomic delete, so two requests cannot spend the same code. Enrollment is
  inert until a code confirms it, and disabling or regenerating requires a
  current authenticator or recovery code. A remember cookie is one factor only:
  when TOTP is on, `resume` refuses it, revokes the account's remember tokens,
  and requires a new sign-in and challenge.
- **Account changes:** email and password changes require the current
  password. An OAuth-only account has no password hash, so it may set its first
  one; it cannot disconnect its provider until it does. Changing the email revokes
  one-time links for the old address and keeps the session version in step.
- **Passkeys (optional):** WebAuthn ceremonies use server-side, single-use,
  expiring challenge state and require user verification. Enrollment and
  removal require a fresh authentication (session start or passkey step-up
  inside `passkey_step_up_within`), ownership is re-checked for every rename or
  removal, the last factor cannot be removed, and records are filtered by auth
  scope inside a shared store. Pending ceremony state is bound to the acting
  account session, start attempts are throttled, and a passkey sign-in still
  runs lockout, confirmation and TOTP checks before a session is issued.
- **CSRF:** state-changing POSTs require the session's `authenticity_token`
  in the body or `X-CSRF-Token`. HTML forms embed it; JSON clients read it from
  `GET /auth/session`. Comparison is constant-time. One-time confirmation,
  unlock and magic GET links rely on their unguessable hashed token rather than
  a CSRF field, because mail clients open them directly.
- **One-time tokens:** reset, confirmation, unlock and magic links are random,
  expiring, single-use and stored only as SHA-256 digests. Remember-me tokens
  are also hashed and are revoked by sign-out or a password reset.
- **Lockout and throttling:** consecutive failures lock the account and make
  its existing sessions fail `current_user`; a per-account cool-down sits in
  front of password, magic-link, confirmation-resend and unlock requests.
  Login also has a per-IP window four times wider, so one client cannot spray
  many addresses while a shared office IP is not punished like one account.
  The IP is the socket peer unless `trust_proxy_headers` is on; turn that on
  only behind a proxy that overwrites the forwarded headers. Both counters are
  in memory and reset on a process restart, so a multi-instance deployment
  still needs a shared limiter.
- **One-click OAuth (optional):** Google, GitHub and Microsoft share one
  authorization-code + PKCE S256 flow, with per-provider state and verifier in
  the server-side session. The callback requires a verified provider email,
  looks up the provider subject before the normalized address, stores the
  subject under a unique index, refuses a mismatched linked subject, and never
  bypasses lockout.
- **Enumeration:** credential errors (including a locked account), reset
  requests, confirmation resends and magic-link requests answer the same way
  whether or not the account exists. Passkey sign-in start answers an unknown
  account and an account with no passkey with the same `401`. Signing in revokes
  the remember cookie the browser presented, so a stale cookie cannot resume an
  earlier account.
- **Headers:** auth responses send `Cache-Control: no-store`,
  `X-Content-Type-Options: nosniff`, `Referrer-Policy: same-origin` and
  `X-Frame-Options: DENY`. The host owns the Content-Security-Policy.

## Audit events

`iron::auth` records each security event through an `AuditSink`. The iron
adapter installs an `IronAuditSink` on `Auth::new`, `Auth::new_with_mailer` and
`Auth::new_with_google`, so `install_auth` writes the `audit_events` table. A
bare `iron-auth-core` service starts with `NoopAuditSink`; a host passes its own
sink to the core's `new_with_audit`, or the iron adapter's
`new_with_mailer_and_audit` (`new_with_google_and_audit` with `oauth`).

| Action | Result | Metadata |
|---|---|---|
| `auth.register` | success | `email` |
| `auth.sign_in` | success | `method` |
| `auth.sign_in` | failure | `reason` |
| `auth.logout` | success | — |
| `auth.lockout` | success | `reason`, `attempts` |
| `auth.password_reset` | success | `method` |
| `auth.confirm` | success | — |
| `auth.unlock` | success | — |
| `auth.totp_enable` | success | — |
| `auth.totp_disable` | success | — |
| `auth.session_revoke` | success | `reason` |
| `auth.google_link` | success | — |
| `auth.google_link` | failure | `reason` |
| `auth.google_unlink` | success | — |
| `auth.google_unlink` | failure | `reason` |
| `auth.{github,microsoft}_link` | success | — |
| `auth.{github,microsoft}_link` | failure | `reason`, `provider` |
| `auth.{github,microsoft}_unlink` | success | — |
| `auth.{github,microsoft}_unlink` | failure | `reason`, `provider` |
| `auth.account_deleted` | success | — |
| `auth.passkey_register` | success | — |
| `auth.passkey_remove` | success | — |
| `auth.passkey_step_up` | success | — |
| `auth.passkey_cleanup` | failure | — |

Each row stores the account id (or `NULL` when the account is unknown), the
action, `success` or `failure`, the client IP when known, a small JSON metadata
map and the time. The optional `user_agent` column is left empty by the built-in
flows; a custom sink may fill it. A sink never receives a password, a raw token,
a digest or a full session id. Delivery is best effort: a sink failure does not
change the auth answer.

The table has indexes on `(user_id, created_at)`, `(action, created_at)` and
`created_at`. The framework does not ship an admin page. `AuditQuery` reads the
events back by account, action, result and time range, and `AuditCounters`
returns the success, failure, lockout and reset totals; a host renders them.
`MemoryAuditSink` collects events in tests, and `NoopAuditSink` discards them.

## Devise mapping

| Devise | iron |
|---|---|
| `database_authenticatable` | `Auth::sign_in`, Argon2id |
| `registerable` | `Auth::register` |
| `recoverable` | `request_password_reset`, `reset_password` |
| `rememberable` | remember cookie, `Auth::resume` |
| `trackable` | `sign_in_count`, current/last time and IP; the IP is the socket peer, or `X-Forwarded-For` / `X-Real-IP` only when `trust_proxy_headers` is on |
| `validatable` | unique normalized email, password length |
| `confirmable` | `confirm`, `resend_confirmation` |
| `lockable` | failed attempts, lockout, `unlock` |
| `timeoutable` | `AuthConfig::timeout`, checked against the host clock (`Auth::with_clock`; Go `Config.Now`) |
| `omniauthable` | optional Google, GitHub and Microsoft OAuth behind one seam (`oauth` feature) |
| magic links | `request_magic_link`, `magic_sign_in` (modern addition) |
| `two_factor_authenticatable` | `begin_totp`, `confirm_totp`, `sign_in_totp`, `disable_totp`, recovery codes |
| passkeys (modern addition) | `passkey` feature with `PasskeySettings`, `/auth/passkeys*`, enroll/sign-in/step-up/remove |
| account editing | `change_email`, `change_password`, `delete_account`, `disconnect_oauth`, `disconnect_google`, `/auth/account` |
| audit events | `AuthAuditEvent`, `AuditSink`, `IronAuditSink` (no Devise module) |

## Laravel Rust auth, compared

Laravel Rust is the official Laravel stack for Rust. These are the differences
that matter:

| Area | Laravel Rust | iron |
|---|---|---|
| API auth | Request guards for bearer tokens | `RequestGuard` with hashed API tokens |
| Social login | Google, GitHub and Microsoft | Optional Google, GitHub and Microsoft |
| Policies | Policies | `iron-policy` |
| Built-in flows | The official guide has fewer second-factor, magic-link and lockout flows | TOTP, magic links, lockout and unlock are built in |

The `RequestGuard` seam and hashed API tokens are implemented. Google, GitHub
and Microsoft OAuth share one provider seam. See the
[Laravel Rust authentication
docs](https://laravel.com/rust/docs/authentication).

## What is not included

Passkeys are available behind the non-default `passkey` feature with the
account-known WebAuthn flow; username-less discoverable sign-in is not included,
and the Go port has no passkeys. The built-in pages contain no WebAuthn client
script. The reference app's browser ceremony test passes locally in Chromium
(`scripts/passkey-ceremony.mjs`) and in live CI (Passkey ceremony run
`50629977190`, job `156226327986`, commit `f4d513c`; again run `50632354672`,
job `156233818302`, commit `ef7e5fc`).
No passkey table is added to the core schema by default: the in-memory store is
for tests and single-process hosts, while a deployment supplies a shared
`PasskeyStore` and sticky sessions or an external challenge store. The
framework also has no generic
OpenID Connect provider beyond the built-in Google, GitHub and Microsoft seam,
no administrator UI and no background mail queue in the framework itself.
OAuth sign-in is optional (`oauth` feature, off by default). `iron-mail`'s
`AuthMailer` is the bridge to a real transport, and `QueuedAuthMailer` queues
auth mail through `iron-jobs` with an inline fallback; the `Mailer` trait is the
seam for anything else. TOTP covers one authenticator factor and recovery codes;
SMS and push are not part of it.

The shared `auth_tokens` table deliberately replaces Devise's per-purpose
columns (`reset_password_token`, `confirmation_token`, `unlock_token`,
`remember_created_at`): one table hashes every token, records its purpose and
expiry, and deletes it on use. TOTP recovery codes use the same table with the
`totp_recovery` purpose, so their one-use rule comes from one atomic delete.

## Prove it

```bash
cargo test -p iron-framework auth
cargo clippy -p iron-framework --all-targets -- -D warnings
cargo run -p rust-anything -- prove crates/iron
```

### Test helpers

`iron-auth-core` has a `testing` feature for application test suites. It builds
the real service over `MemoryStore` and a recording `MemoryMailer`; no check is
skipped:

```rust
use iron_auth_core::testing::TestApp;

let app = TestApp::confirmable()?;
let user = app.register_confirmed("ada@example.com", password).await?;
let (auth, session, signed_in) = app.signed_in("ada@example.com", password).await?;
let token = app.last_link_token("reset_password");
```

An account with TOTP on is refused by `signed_in`; call `password_step` and
`finish_totp` so the test still passes the second factor.

The auth tests cover registration, duplicate emails, sign-in tracking,
credential enumeration, CSRF rejection, lockout and unlock, reset replay and
expiry, session revocation, confirmation, remember-me, magic links, throttling,
timeouts, account email and password editing, TOTP enrollment and challenge,
recovery codes, concurrent recovery-code use, audit rows and redaction,
remember-cookie refusal when TOTP
is on, the migrations, the router mounted directly in axum, and
`Application::install_auth`. With `--features oauth` they also cover the Google
start URL, PKCE/state replay rejection, verified-email account creation, the
conditional login button, Google sign-in through TOTP and setting a first
password on a Google-created account. `iron-auth-core`'s `oauth_providers`
tests cover GitHub and Microsoft through the shared seam: start redirects,
account creation and linking, disconnect, email rules, unverified email, state
mismatch and disabled-module 404s. With `--features passkey` the facade and core
cover passkey pages and module gating, real `PasskeyService` challenge starts,
invalid credential rejection, custom stores, enrollment/rename/remove, passkey
sign-in with TOTP continuation, step-up freshness, last-factor refusal and
account-deletion cleanup; `iron-auth-passkey` covers scope isolation in a shared
store for two scopes with the same numeric user id; `iron-auth-core`'s
`passkey_routes` tests cover the full route flow with a scripted backend and
the HTML challenge form. A real browser WebAuthn ceremony passed locally in
Chromium via `scripts/passkey-ceremony.mjs`, and it passed in live CI (run
`50629977190`, commit `f4d513c`; run `50632354672`, commit `ef7e5fc`).
