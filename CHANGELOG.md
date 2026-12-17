# Changelog

All notable changes to the iron authentication work are recorded here. The
format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). The
workspace version is still 0.1.0, so these entries are **Unreleased**; no date
or release number is claimed until an owner cuts the tag.

## Unreleased

### Added

- Blog proof app mail (PR-02): `examples/blog` exposes `build_with_mailer` and
  `build_in_memory_with_mailer`, and `tests/mail.rs` drives the forgot and reset
  pages through `iron_mail::AuthMailer`. It checks the reset link in text and
  HTML, the security notice and sign-in with the new password.
- Auth mail templates and i18n (AUTH-11): reset, confirmation, unlock, magic
  link and security notices now come from `iron-auth-core/templates/auth/*`
  with built-in `iron-i18n` catalogs for English and Polish. Every auth mail
  carries a plain-text `body` and an HTML `html` body; `AuthConfig::locale`
  selects the language and an unsupported locale falls back to English.
  `Auth::with_mail_translations` reads only `auth.mail.*`, merges it over the
  built-ins by language subtag (`fr-CA` under `fr`), and ignores other app
  messages. It can add a locale or replace built-in keys; a locale without auth
  mail messages adds no language, and missing keys fall back to the built-in
  catalog, then English. `iron_mail::AuthMailer` sends both bodies as a
  `multipart/alternative` message.
- `iron generate auth`: writes `src/auth.rs` and `AUTH_SETUP.md`, calls the
  generated module from `src/main.rs`, and refuses to overwrite existing files
  without `--force`. The module calls `install_auth`, so routes and migrations
  are not copied.
- `iron-auth-core` `testing` feature: `TestApp` and helpers for a confirmed
  user, a signed-in session, the password and TOTP steps, the last mail and the
  last one-time link token. The helpers use the public service and skip no
  check.
- Audit queries and metrics: `AuditFilter`, `AuditCounters` and the
  `AuditQuery` trait, implemented by `MemoryAuditSink` and iron's
  `IronAuditSink`. Filters cover account, action, result and a time range;
  counters cover success, failure, lockout and reset.
- Google link and unlink audit events: `auth.google_link` and
  `auth.google_unlink`, with a safe `reason` label on a refusal and no address,
  subject, token or password in the metadata.
- `AUTH_THREAT_MODEL.md`: assets, actors, deployment assumptions, the main
  threats with a mitigation and evidence, and the accepted risks for 1.x.
- Session inventory: `GET /auth/sessions` lists each active session with its
  last-seen time and client address, `POST /auth/sessions/{id}/revoke` ends one
  session owned by the account, and `POST /auth/sessions/revoke-others` ends
  the rest. The core trait is `SessionDirectory`; `SessionStore` implements it.
- `AUTH_LAYERS.md`: the extend/replace/leave decision for storage, hashing,
  sessions, tokens, mail, HTTP and authorization, with a rollback plan for
  every `replace`.
- `AUTH_TENANCY.md`: the tenancy decision record for 1.x.
- `AUTH_OIDC.md`: the Google-only decision record for 1.x, with the checks a
generic OpenID Connect provider must add in 2.x.

### Changed

- `AuthConfig` has a new `locale` field (default `en`), and `Email` has a new
  `html` field (default `None` when built by hand). Constructors that use
  `..AuthConfig::default()` and mailers that read `Email` need no change.
- Password hashes are rehashed on a successful sign-in when the stored Argon2id
  parameters are older than the current ones. The write is a compare-and-set on
  the verified hash, so a concurrent password reset is not overwritten; it does
  not change the session version and revokes no token.
- The auth set is now **five** migrations. `install_auth` adds
  `20261214000001 add_auth_totp_last_used_step` after the four existing ones.
- Two-factor management requires the current password on all four account
  routes; a password-less account needs a sign-in in the last five minutes.
  This stops a stolen session from enrolling its own authenticator.
- A remember sign-in or resume leaves exactly one live remember token. A resume
  deletes the cookie it was given, stores a replacement and writes the new
  value; a reused old cookie does not resume. Covered by
  `a_resume_rotates_the_remember_cookie_and_a_reused_token_fails` in
  `crates/iron-auth-core/tests/phase1_flows.rs` and
  `a_resume_rotates_the_remember_token_and_reuse_fails` in
  `crates/iron/src/auth/tests.rs`.
- `iron generate auth` and the test helpers are documented in `AUTH.md`; the
  migration count is corrected in `AUTH.md`, `AUTH_BLOG.md`, `AUTH_DEMO.md`,
  `AUTH_PORTS.md`, `AUTH_MULTI_FRAMEWORK.md`, `AUTH_CRATES.md` and `README.md`.

### Security

- A valid TOTP code can no longer sign in twice inside its clock window. The
  matched step is recorded on the `auth_totp` row before the session starts; a
  replay is answered like a wrong code and spends a challenge attempt. Two
  concurrent replays have one winner. The migration is forward-only; an
  existing row starts with `last_used_step` NULL and the first accepted code
  sets it.
- One-time token properties are now tested for reset, confirmation and magic
  links: accepted exactly once, refused after expiry, refused across purposes,
  and two concurrent consumes have one winner.
- A random mutation harness for the auth parsers ran for 300 seconds against
  the same invariants as the libFuzzer target: 96,904,185 iterations, no crash.
  The libFuzzer target itself does not build on the Windows GNU host in this
  workspace (no sanitizer runtime and no MSVC/Clang); `fuzz/README.md` records
  the blocker and the command a Linux or MSVC host should run.

### Fixed

- `crates/iron-auth-api-fixture/tests/api.rs` expected four migrations; it now
  expects five.
- The site documentation pages were regenerated after the doc changes.

### Not in this release

- Generic OAuth/OIDC providers beyond Google are not part of 1.x;
  `AUTH_OIDC.md` records the decision and the 2.x requirements. Multi-tenant
  isolation is decided for 1.x in `AUTH_TENANCY.md`.
