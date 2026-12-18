# Security review — iron:auth

*2026-12-14 · independent review of the Rust auth layer*

## Scope

Reviewed: `iron-auth-core`, the `iron::auth` adapter, the five auth tables and
the auth routes. Base: commit `bdd8556` plus the uncommitted B2 (password
rehash), D5 (Google link audit) and F2 (audit query) cards and the new
`AUTH_THREAT_MODEL.md` and `AUTH_LAYERS.md`. The session-inventory card (F1)
was mid-edit during this review; its code is not assessed.

Not reviewed: the Go port in `Bindles/ironauth`, the Axum and Actix adapters,
the host's `SessionStore` internals beyond the cookie contract, dependency
supply chain, and anything behind a real TLS terminator or reverse proxy.

## Method

1. Read `AUTH_THREAT_MODEL.md` and walked every row against the code, not the
   comments. Each mitigation claim below cites a path and line.
2. Followed the high-risk paths end to end: sign-in, session start and resume,
   CSRF, every one-time token, TOTP enrollment and challenge, account changes,
   Google, audit, and the error path.
3. Ran the evidence tests the threat model cites at `bdd8556` in a clean
   worktree (`phase1_flows`, `totp_replay`, `token_properties`, `audit`): 27
   passed, 0 failed. The B2/D5/F2 card tests were read but not re-run, because
   the shared tree was mid-edit by a parallel card.
4. No live penetration test, no browser run, no external provider, no
   timing measurement beyond reading the code.

Severity: **critical** = remote takeover without a credential; **high** = full
account compromise from a realistic position; **medium** = account lockout,
persistence, or a bypass that needs a stolen session or another precondition;
**low** = defense in depth or a misconfiguration footgun; **info** = a note.

## Threat-by-threat

| Threat | Verdict | Evidence | Note |
|---|---|---|---|
| Credential stuffing | Mitigated, residual | `service.rs:2044` (`throttle_with_limit`), `service.rs:1713` (`record_failure`, lockout); `lockout_rejects_the_correct_password` | Per-account 10/5 min, per-IP 40/5 min, bounded map that fails closed. A slow distributed attack stays under both budgets. |
| Session theft | Mitigated, residual | `service.rs:1654` (`start_session`), `iron/src/session.rs:698` (idle), `service.rs:425` (`current_user`, absolute timeout); `session_version_change_invalidates_the_session`, `timeout_expires_a_session` | `HttpOnly`, `SameSite=Lax`, id rotation, version check. A stolen cookie is a session until idle or absolute expiry. No per-session IP/UA for detection (L5). |
| Session fixation | Mitigated | `iron/src/session.rs:350` (`regenerate` retires the old entry, new CSRF), `service.rs:1654`; `html_register_login_session_account_logout_flow` | None known. |
| One-time link replay | Mitigated | `store.rs` `consume_token`, `recovery.rs` (purpose + digest); `a_reset_token_is_accepted_exactly_once`, `a_token_is_bound_to_its_purpose`, `two_concurrent_consumes_have_one_winner` | The iron store consumes in a transaction; the memory store under one lock. |
| TOTP code replay | Mitigated | `totp_service.rs:229` (`sign_in_totp`), `totp_service.rs:512` (`consume_totp_step`), `iron/src/auth/store.rs:332`, `memory.rs:356`; `the_same_code_cannot_sign_in_twice`, `two_concurrent_replays_have_one_winner` | The step is recorded before the session starts; a replay costs an attempt. |
| Account enumeration | Mitigated | `error.rs:57` (`locked` = invalid credentials), `service.rs:376` (dummy verify); `duplicate_email_and_bad_password_do_not_reveal_an_account`, `sign_in_tracks_the_user_and_resists_enumeration` | An unconfirmed account gets a distinct message only after a correct password, which is not an enumeration oracle. |
| CSRF | Mitigated by default | `service.rs:1774` (`csrf_valid`), `service.rs:2138` (`mutation` covers every POST); `missing_or_wrong_csrf_is_forbidden` | Constant-time compare. GET links (`/confirmation`, `/unlock`, `/magic`, OAuth callback) rely on an unguessable token or `state`. A host can disable the check (L3). |
| XSS | Mitigated | `page.rs` uses `escape_html` on every user value; no JavaScript; `HttpOnly` cookie; `success_replies_have_security_headers` | The core sends no CSP; the host owns it (accepted). |
| Mail interception | Mitigated, residual | `config.rs` lifetimes; `an_expired_token_is_refused` | 15-minute reset and magic links, single use, hashed at rest. Mailbox or relay compromise still wins. |
| OAuth mix-up | Mitigated, residual | `google.rs:38` (`google_authorize_url`), `google.rs:68` (`google_sign_in`); `one_click_creates_a_verified_account_and_rejects_replay`, `signed_in_link_refuses_a_different_address` | State and PKCE verifier in the server session, S256, `email_verified`, stable subject. This is OAuth userinfo, not OIDC: there is no `nonce` or `id_token` audience check, because there is no `id_token`. |
| TOTP phishing | Accepted | `DECISIONS.md` ADR-001 in the ironauth repository; `a_replay_costs_a_challenge_attempt` | A relay works. Documented. |
| API bearer theft | Mitigated, residual | `api_token.rs`, `service.rs:893` (issue), `reset_password` revokes; `token_routes_validate_csrf_expiry_and_ownership` | A stolen bearer token works until expiry. A stolen *session* can mint one for up to 3650 days (L1). |
| Database dump | Mitigated, residual | Argon2id `service.rs:2073`, SHA-256 digests `recovery.rs`; `an_empty_database_gets_the_five_auth_tables` | TOTP seeds are plaintext by decision; a dump mints codes. |
| Lockout as DoS | Accepted, residual | `service.rs:1713`; `lockout_issues_one_unlock_link_and_unlock_restores_sign_in` | The lock expires after an hour; an attacker can keep it renewed. |
| Audit gap or tampering | Accepted, residual | `audit.rs` best-effort sink; `register_sign_in_sign_out_and_failure_emit_redacted_events` | No append-only store or shipping. The registration event stores the email address (I1). |
| Tenant escape | Accepted for 1.x | `AUTH.md`, `AUTH_THREAT_MODEL.md` | No tenant key. Single-tenant deployments only. |

## Findings

### M1 — TOTP enrollment needs only a session, so a stolen session can lock the owner out

- **Severity:** medium
- **Location:** `crates/iron-auth-core/src/service.rs:1251` (`Action::StartTotp`),
  `:1278` (`Action::ConfirmTotp`), `crates/iron-auth-core/src/totp_service.rs:56`
  (`begin_totp`), `:94` (`confirm_totp`); the account form at
  `crates/iron-auth-core/src/page.rs:251` carries no password field.
- **Attack:** an attacker with a stolen session cookie requests `/auth/session`
  for the CSRF token, posts to `/auth/account/totp/start`, adds the returned
  secret to their authenticator, then posts a code to `confirm`. The account now
  requires the attacker's factor. Recovery codes were shown only to the
  attacker. `disable_totp` needs a current code, and a password reset does not
  remove TOTP, so the owner cannot sign in again without operator help. This
  turns a temporary session compromise into a permanent account denial.
- **Fix:** require the current password (as `change_email` and
  `change_password` already do) for `begin_totp`, `confirm_totp` and
  `regenerate_totp_recovery_codes`; or require a recent login plus the password.
  Revoke the account's other sessions and send a security notice after the
  factor is confirmed. Add a test that a session alone cannot start enrollment.
- **Status:** fixed at the product surface on 2026-12-14. The four account
  routes ask for the current password before any change and answer `422`
  without it; a password-less account needs a sign-in in the last five minutes.
  Covered by `crates/iron-auth-core/tests/totp_routes.rs`. A resumed
  remember-only session is refused even when it sends the password, so the
  five-minute window cannot start from a copied cookie. Residual: the
  password check does not touch the login throttle, so a stolen full session
  can guess slowly and learn from the `422`. The service methods still trust a
  direct caller, so a host must authorize first (`AUTH.md`). Revoking other
  sessions and sending a notice after confirmation is not done.

### M2 — A remember token is not rotated on use, so a copied cookie stays valid

- **Severity:** medium
- **Location:** `crates/iron-auth-core/src/service.rs` (`resume`). It found
  the token, started a session and returned; it neither deleted nor replaced
  the presented token. `with_remember` wrote a cookie only on sign-in.
- **Attack:** a remember cookie copied from a backup, a shared machine, or a
  proxy log keeps working for `remember_for` (30 days by default), even after
  the legitimate browser has used it, and after the owner signs in again:
  sign-in adds another remember token instead of revoking the old ones
  (`record_sign_in` in `memory.rs:369` and `iron/src/auth/store.rs:356`).
  Reuse is silent: there is no way to detect that two clients present the same
  token. Multiple remembered devices are allowed by design, which makes
  rotation-on-use the only way to tell a copied cookie from the owner's.
- **Fix:** rotate on resume. Issue a new raw token, delete the old row, and
  return the new value so the adapter sets the cookie; on a token that was
  already consumed, answer as signed out. `resume` now returns
  `Option<Resumed>`, where `Resumed` carries the user and the replacement raw
  value. The shared `handle` writes the cookie, and the iron host writes it on
  the controller dispatch path.
- **Status:** fixed on 2026-12-14. A new remember sign-in deletes the account's
  previous token, and a resume consumes the presented token, stores one
  replacement and returns its raw value. A second request with the old cookie
  finds no token and gets no session. Covered by
  `a_resume_rotates_the_remember_cookie_and_a_reused_token_fails` in
  `crates/iron-auth-core/tests/phase1_flows.rs` and
  `a_resume_rotates_the_remember_token_and_reuse_fails` in
  `crates/iron/src/auth/tests.rs`. Residual: a failure after the consume and
  before the reply leaves the browser with a dead cookie; the owner signs in
  with the password. Owner: iron:auth maintainers. Card C3 is done.

### L1 — A session can mint a bearer token that outlives the session

- **Severity:** low
- **Location:** `service.rs:893` (`Action::IssueApiToken`), `:908` (expiry up to
  3650 days).
- **Attack:** a stolen session mints an API token with a ten-year expiry. Signing
  out does not revoke API tokens, so the token survives the session; only a
  password change or reset removes it. Combined with M1, the attacker can also
  lock the owner out.
- **Fix:** cap the maximum lifetime (for example 365 days), or require the
  current password or a recent login for a token longer than 30 days. Consider
  revoking the session's tokens on sign-out.
- **Status:** deferred. Owner: iron:auth maintainers. Target: 2026-12-31.

### L2 — The Google token exchange follows redirects

- **Severity:** low
- **Location:** `crates/iron/src/auth/oauth.rs:99` builds a `reqwest::Client`
  with a timeout and the default redirect policy.
- **Attack:** a 307 or 308 response from the fixed token endpoint would be
  followed with the form body, including `client_secret` and `code`, to the
  redirect target. The endpoint is a fixed HTTPS URL with certificate
  validation, so an attacker needs control of Google's DNS or a CA. The
  userinfo request carries a bearer token under the same policy.
- **Fix:** `.redirect(reqwest::redirect::Policy::none())` on both requests.
- **Status:** deferred. Owner: iron:auth maintainers. Target: 2026-12-31.

### L3 — One config switch disables CSRF everywhere

- **Severity:** low
- **Location:** `crates/iron-auth-core/src/config.rs:50`
  (`protect_from_forgery`), `service.rs:1774` (the check returns `true` when it
  is off).
- **Attack:** a host that sets `protect_from_forgery: false` (for a JSON-only
  API, for example) removes CSRF from the HTML routes too, and nothing warns.
  The default is on.
- **Fix:** keep the switch, but make the core refuse to serve HTML when it is
  off, or split it into per-route policy. Document it next to the flag.
- **Status:** deferred. Owner: iron:auth maintainers. Target: 2026-12-31.

### L4 — Cookie security flags depend on the host

- **Severity:** low
- **Location:** `crates/iron/src/session.rs:539` (`secure: false` by default),
  `config.rs:48` (`secure_cookies`, default false), `service.rs:1853`.
- **Attack:** a deployment that terminates TLS but forgets both switches sends
  the session and remember cookies without `Secure`, so a single plain-HTTP
  request leaks them. The `__Host-` prefix is not used, so a sibling subdomain
  that can set cookies can shadow the name.
- **Fix:** document a production checklist (already in `AUTH.md`) and consider
  a startup warning or a single `production()` config preset. `__Host-` needs
  `Secure` and `Path=/`, so it cannot be the default on plain HTTP.
- **Status:** deferred. Owner: iron:auth maintainers. Target: 2026-12-31.

### L5 — Sessions do not record the client address or user agent

- **Severity:** low
- **Location:** `service.rs:1654` (`start_session` stores user id, version,
  signed-in time, methods only).
- **Attack:** a stolen session is indistinguishable from the owner's in any
  listing; there is nothing to show the user, and a change of address or device
  cannot be flagged. The session-inventory card (F1) adds the listing but needs
  this data to be stored first.
- **Fix:** store `auth.ip` and `auth.user_agent` (when the host supplies one) at
  sign-in, and expose them through the directory.
- **Status:** deferred. Owner: F1 and iron:auth maintainers. Target: 2026-12-31.

### I1 — The registration audit event stores the email address

- **Severity:** info
- **Location:** `service.rs:334`.
- **Note:** the address is not a secret, and it is useful for support, but it is
  personal data in a log that the threat model says carries no secrets. Keep it
  if the retention policy allows it; otherwise store a stable account id only.

### I2 — The core pages send no CSP

- **Severity:** info
- **Location:** `service.rs:1876` (`finish` sets `no-store`, `nosniff`,
  `DENY`, `same-origin`).
- **Note:** accepted in the threat model; the host owns CSP. The pages use no
  JavaScript and no external assets, so the residual is small.

## Verdict

**No open high or critical finding.** M1 is fixed on the built-in routes and
M2 is fixed: a sign-in or resume leaves one live remember token, and a reused
old token does not resume. The remaining medium work needs a stolen session;
it is not a remote bypass. Card C3 is done.

Open count: 0 critical, 0 high, 2 medium, 5 low, 2 informational. All deferred
findings have an owner and a target date; none blocks a single-tenant
deployment over TLS with the documented configuration.

## Out of scope

Passkeys and WebAuthn (ADR-001), multi-tenant isolation (accepted for 1.x),
multi-provider OIDC (Google-only is decided for 1.x in `AUTH_OIDC.md`), a
shared or SQL session store, host CSP and reverse-proxy configuration, the Go
port, and dependency vulnerability scanning.

---

## Addendum — 2026-12-18: Go scoped auth second pass (internal, not external)

This addendum is an internal second-pass code review by the same workspace, not
an independent external review. The original review above stays the external
baseline; its finding counts (0 critical, 0 high, 2 medium fixed, 5 low, 2 info)
are unchanged for the Rust layer, and L3–L5 remain deferred to 2026-12-31.

### What was reviewed

- The new scoped auth in the in-repo `go/auth` package: `scopes.go` (scope name
  validation, `auth.v2` envelope parse/encode, effective-envelope read, legacy
  migration, `Registry`/`NewRegistry`, per-scope CSRF) and the edits to
  `auth.go`, `http.go`, `session.go` and `types.go`.
- The Go conformance fixture's second scope (`/admin/auth`).
- No new Rust auth code landed in this pass; the Rust reference in
  `iron-auth-core` was read for parity, not re-reviewed.

### What holds (with evidence)

| Check | Result | Evidence |
|---|---|---|
| Envelope fails closed | A malformed, oversized, wrong-version, wrong-type or one-bad-entry `auth.v2` signs out every scope and never falls back to legacy keys; CSRF falls back to the session token, matching Rust `ScopedSession`. | `go test ./auth -run 'TestScopeEnvelopeParseMatchesTheContract\|TestScopedSessionFailsClosed'` |
| Legacy migration | An absent `auth.v2` reads legacy flat keys as `user` only; the next write emits `auth.v2` only and removes all four legacy keys. | `TestScopedLegacyReadAndMigration` |
| Scope isolation | Sign-in, rotation and sign-out touch only the acting scope; other scope entries and CSRF tokens survive; a token from another scope is refused (403). | `TestScopedSessionIsolationAndRotation`; shared case `auth.scopes.sign_in_and_logout_isolation` on iron and Go |
| Scope-wipe fix | `SignOut` removes only the acting scope entry and its remember tokens; it no longer destroys the session or other scopes. | `TestScopedSessionIsolationAndRotation`; legacy vector `scopes-sign-in-and-logout-isolation` |
| Startup collisions | Duplicate scope name, route prefix, session cookie or derived `_remember` cookie fail `NewRegistry`. | `TestRegistryRejectsCollisions` |
| Cookies and CSRF | Session cookies are `HttpOnly`, `SameSite=Lax`, `Path=/`, `Secure` when configured; default names are `_iron_session` and `_iron_auth_<scope>_session`; CSRF tokens are 256-bit random values from `crypto/rand`. | `go/auth/session.go` (`cookie`), `go/auth/scopes.go` |
| Envelope write failure | `startSession` returns the `writeScopeEnvelope` error; `completeSignIn`, `Resume` and `ResetPassword` surface it instead of reporting a signed-in session that was not stored. | `go/auth/auth.go`; `TestScopeEnvelopeEncodeRejectsInvalidEntries` covers the 16 KiB rejection |

### Open, recorded honestly

- **No independent external review of the Go port exists.** This addendum is
  internal; D10's external criterion is still open.
- The in-repo `go/auth` copy still predates TOTP and API-token management in the
  auth package (the fixture implements API tokens separately); canonical
  `Bindles/ironauth` GSC-00..GSC-30 were not reviewed or changed here.
- Login throttling in the Go port uses an in-memory map; a multi-process
  deployment needs a shared throttle store (same class as the L3/L5 notes for
  Rust; not re-measured here).
- No live penetration test, browser pass, or timing measurement was run for
  the Go scoped auth code.
