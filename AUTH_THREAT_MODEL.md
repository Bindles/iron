# Auth threat model

*As of 2026-12-14 · iron:auth*

This is the threat model for the Rust auth layer: `iron-auth-core`, the
`iron::auth` adapter and the five auth tables. The Go port shares the route and
security contract; where it differs, `AUTH_PORTS.md` says so. The model names
the threat, the mitigation in the tree and the risk that remains. A mitigation
without a path or a test name is not a mitigation.

## Assets

| Asset | Where it lives | Why it matters |
|---|---|---|
| Passwords | Argon2id hash in `users.encrypted_password` | Reuse across sites |
| Sessions | Server-side `SessionStore` entry, opaque id in a cookie | Full account access |
| One-time links | SHA-256 digest in `auth_tokens`, purpose and expiry | Reset, confirmation, unlock, magic sign-in |
| Remember tokens | SHA-256 digest in `auth_tokens`, purpose `remember` | Sign-in without a password |
| TOTP secret | `auth_totp.secret` in plaintext | Generates valid codes |
| Recovery codes | SHA-256 digest in `auth_tokens`, purpose `totp_recovery` | One-use fallback factor |
| API tokens | SHA-256 digest in `auth_api_tokens`, scopes and expiry | Bearer access outside a browser |
| Audit log | `audit_events` rows | Detection and forensics |

## Actors

| Actor | Can do | Cannot do |
|---|---|---|
| Anonymous | Register, sign in, request recovery, use a one-time link | Read another account |
| Signed-in user | Account page, TOTP, API tokens, sign out | Revoke another account's session or token |
| Administrator | Host-owned; may call `admin_request_password_reset` | Set a password, bypass TOTP |
| Attacker | Network, stolen cookie, stolen database, hostile email | Guess Argon2id, a 128-bit session id or a 256-bit token |

## Deployment assumptions

1. **TLS terminates in front of the app.** `base_url` is the public `https`
   origin. Mail links use it, and a wrong value sends users to the wrong host.
2. **Cookies are host-only.** The session cookie has no `Domain`, uses
   `Path=/`, `HttpOnly` and `SameSite=Lax`. The host sets `Secure` on the
   session store (`SessionStore::secure(true)`) and the remember cookie
   (`secure_cookies`). The `__Host-` prefix is a host choice; it needs `Path=/`
   and `Secure` and is not set by default.
3. **Email leaves through a real `Mailer`.** `iron-mail`'s `AuthMailer` over
   STARTTLS, or another implementation. The default mailer discards messages.
4. **One process, or sticky sessions.** `SessionStore` and both login
   throttles live in memory. A multi-process deployment needs a shared session
   store (not shipped) and an edge rate limit.
5. **One tenant.** The tables have no tenant key. A host that serves several
   tenants must add one and scope every query; that work is not in 1.x.

## Threats

| Threat | How it shows up | Mitigation | Evidence | Residual risk |
|---|---|---|---|---|
| Credential stuffing | Many addresses, few passwords | Argon2id; per-account throttle (10 per 5 min); per-IP throttle (4 times wider); lockout after 5 failures | `crates/iron-auth-core/src/service.rs`, `crates/iron-auth-core/src/config.rs`; `lockout_rejects_the_correct_password` in `crates/iron-auth-core/tests/phase1_flows.rs` | A slow, distributed attack stays under the IP budget |
| Session theft | Stolen cookie used elsewhere | `HttpOnly`, `SameSite=Lax`, id rotation on sign-in, session version, idle and absolute timeout; an inventory lists each session and revokes one or all others | `crates/iron/src/session.rs`, `crates/iron-auth-core/src/session.rs` (`SessionDirectory`), `crates/iron-auth-core/src/service.rs`; `timeout_expires_a_session`, `session_version_change_invalidates_the_session` in `crates/iron-auth-core/tests/phase1_flows.rs`; `sessions.rs`, `crates/iron/tests/auth_sessions.rs` | A stolen cookie is a session until it expires or the owner revokes it |
| TOTP enrollment from a stolen session | Attacker adds their own authenticator and locks the owner out | The four management routes ask for the current password (`422` without it); a password-less account needs a sign-in in the last five minutes | `crates/iron-auth-core/src/service.rs` (`totp_management_allowed`), `crates/iron-auth-core/src/page.rs`; `starting_totp_without_the_current_password_is_refused` in `crates/iron-auth-core/tests/totp_routes.rs` | A host that calls the service directly must authorize the call itself |
| Session fixation | Attacker sets a pre-login id | `regenerate` on sign-in and reset retires the old store entry | `crates/iron-auth-core/src/session.rs`; `html_register_login_session_account_logout_flow` in `crates/iron-auth-core/tests/phase1_flows.rs` | None known |
| One-time link replay | Same reset or magic link twice, or across purposes | Random 256-bit value, SHA-256 at rest, purpose bound, atomic consume, expiry | `crates/iron-auth-core/src/recovery.rs` (`digest`), `crates/iron-auth-core/src/store.rs` (`consume_token`); `a_reset_token_is_accepted_exactly_once`, `a_token_is_bound_to_its_purpose`, `two_concurrent_consumes_have_one_winner` in `crates/iron-auth-core/tests/token_properties.rs` | Mailbox compromise still wins |
| TOTP code replay | Same six-digit code twice in its window | Matched clock step recorded before the session starts; a replay is answered like a wrong code and costs an attempt | `crates/iron-auth-core/src/totp_service.rs`, `crates/iron-auth-core/src/store.rs`; `the_same_code_cannot_sign_in_twice`, `two_concurrent_replays_have_one_winner` in `crates/iron-auth-core/tests/totp_replay.rs` | A relay phishing attack still works |
| Account enumeration | Different answers for known and unknown addresses | One credential error (and the same for a locked account); a dummy hash on the unknown path; one answer for reset, confirmation, unlock and magic | `crates/iron-auth-core/src/service.rs`, `crates/iron-auth-core/src/error.rs`; `duplicate_email_and_bad_password_do_not_reveal_an_account` in `crates/iron-auth-core/tests/phase1_flows.rs`, `sign_in_tracks_the_user_and_resists_enumeration` in `crates/iron-auth-core/tests/iron_parity.rs` | Timing differences outside the hash path |
| CSRF | A third-party form posts to `/auth` | Session token in the form or `X-CSRF-Token`, constant-time compare, every state-changing route | `crates/iron-auth-core/src/service.rs`, `crates/iron-auth-core/src/http.rs`; `missing_or_wrong_csrf_is_forbidden` in `crates/iron-auth-core/tests/phase1_flows.rs` | A same-site XSS bypasses CSRF |
| XSS | Script reads page data or sends requests | Pages carry no JavaScript; session cookie is `HttpOnly` | `crates/iron-auth-core/src/page.rs`; `success_replies_have_security_headers` in `crates/iron-auth-core/tests/phase1_flows.rs` | CSP is host-owned; a host XSS can act as the user |
| Mail interception | Reset link seen in transit or in a mailbox | Short lifetimes (reset 15 min, magic 15 min), single use, hashed at rest | `crates/iron-auth-core/src/config.rs`; `an_expired_token_is_refused` in `crates/iron-auth-core/tests/token_properties.rs` | Mailbox or relay compromise |
| OAuth mix-up | State swapped, code used twice, wrong redirect | State and PKCE verifier in the session per provider, S256 challenge, verified email, subject is the identity. Google, GitHub and Microsoft share one seam; generic OIDC is not included (`AUTH_OIDC.md`) | `crates/iron-auth-core/src/provider.rs`; `crates/iron-auth-core/tests/google_parity.rs` and `oauth_providers.rs` (state replay, wrong-session state, unverified email, email rules) | Google itself, and a relay phishing the code |
| TOTP phishing | Real-time code relay | None beyond the attempt budget; recovery codes exist | `DECISIONS.md` ADR-001 in the ironauth repository; `a_replay_costs_a_challenge_attempt` in `crates/iron-auth-core/tests/totp_replay.rs` | Accepted: TOTP is not phishing-resistant |
| API bearer theft | Token copied from a client | SHA-256 at rest, scopes, expiry, last-used time, revoke on password change or reset | `crates/iron-auth-core/src/api_token.rs`, `crates/iron-auth-core/src/recovery.rs` (`digest`); `token_routes_validate_csrf_expiry_and_ownership`, `scoped_tokens_require_an_exact_scope_and_legacy_tokens_stay_unrestricted` in `crates/iron-auth-core/tests/api_token_routes.rs` | A stolen bearer token works until it expires |
| Remember-cookie reuse | A copied remember cookie resumes an account | Only the newest remember token is live: sign-in replaces it, and each resume deletes the presented token, stores a replacement and writes the new cookie. A reused old cookie does not resume | `crates/iron-auth-core/src/service.rs` (`resume`, `handle`), `crates/iron/src/application.rs`; `a_resume_rotates_the_remember_cookie_and_a_reused_token_fails` in `crates/iron-auth-core/tests/phase1_flows.rs`, `a_resume_rotates_the_remember_token_and_reuse_fails` in `crates/iron/src/auth/tests.rs` | A copied cookie works at most once, before the owner's next resume or sign-in |
| Database dump | A copy of the tables | Argon2id for passwords; hashed one-time, remember and API tokens | `crates/iron-auth-core/src/service.rs`, `crates/iron-auth-core/src/recovery.rs` (`digest`); `an_empty_database_gets_the_five_auth_tables` in `crates/iron/tests/auth_migrations.rs` | TOTP secrets are plaintext, so the dump generates codes |
| Lockout as denial of service | Many bad passwords for one victim | The lock expires after `unlock_in` (1 hour); the public answer is generic; the IP budget is wider | `crates/iron-auth-core/src/service.rs`; `lockout_issues_one_unlock_link_and_unlock_restores_sign_in` in `crates/iron-auth-core/tests/iron_parity.rs` | An attacker can keep an account locked |
| Audit gap or tampering | Sink fails; DB user edits rows | Writes are best effort and never change the auth answer; events carry no secrets | `crates/iron-auth-core/src/audit.rs`; `register_sign_in_sign_out_and_failure_emit_redacted_events` in `crates/iron-auth-core/tests/audit.rs` | No append-only store or external shipping |
| Tenant escape | One tenant reads another's rows | None in 1.x: no tenant key or scope | `AUTH.md` states that tenant isolation is not included | Accepted only for single-tenant deployments |

## Accepted risks

- **TOTP phishing.** A relay can use a code in real time. WebAuthn is out of
  scope by decision; see ADR-001 in the ironauth repository's `DECISIONS.md`.
- **Plaintext TOTP seeds.** A database copy can mint codes. Treat the database
  as sensitive; encrypting the secret column is host work.
- **Audit durability.** The sink is not append-only and has no external
  shipping. A database administrator can change or delete rows.
- **Host CSP.** The Rust pages send no CSP header; the host owns it.
- **Shared limits.** Sessions and throttles are per process.
- **Single tenant.** Tenant isolation is not in 1.x. A host that serves several
  tenants adds the key, the scope and the review; see `AUTH_TENANCY.md`.

## Out of scope for 1.x

WebAuthn and passkeys in the router (ADR-001), an administrator UI, a provider
table beyond Google, SMS or push factors, a SQL store for non-iron hosts, a
shared session store, a background mail queue inside the auth crates, and an
independent security audit claim. `AUTH_MULTI_FRAMEWORK.md` keeps the same
list.

## Keeping this model honest

Every mitigation above names a path or a test. When one changes, change this
table in the same commit. A new threat needs a row and either a mitigation or
an explicit accepted risk; an empty row is a bug. The next review is due when
a card adds a factor, a provider, a store or a tenant key.
