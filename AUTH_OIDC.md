# OpenID Connect in iron:auth

*Decision record · 2026-12-14 · status: updated 2026-12-17*

## Decision

`iron-auth-core` and the `iron::auth` adapter support **Google, GitHub and
Microsoft OAuth behind one provider seam** (AUTH-12); generic OpenID Connect
beyond those built-in providers is not included in 1.x. There is no generic
`id_token` verifier, issuer discovery or provider configuration table. The
user row keeps the existing `oauth_provider` and `oauth_subject` fields.

This closes card D4 as a scope decision, not as shipped generic OIDC support.

## What ships today

- Google OAuth 2.0 authorization code with PKCE S256 and a server-side
  `state` value.
- The host exchanges the code and reads Google's userinfo endpoint. The core
  accepts a `GoogleProfile` with a stable subject, an email and Google's
  `email_verified` flag.
- The account is bound by Google's subject. An email match alone never adopts
  a password account. A TOTP account still needs its second factor.
- No `id_token` is read, so there is no issuer, audience or nonce check to
  make. The flow relies on the TLS-protected token and userinfo endpoints of
  one known provider.

## Why not a generic provider in 1.x

- A generic OIDC login is only safe with a correct `id_token` verifier:
  signature from the provider's JWKS (with key rotation and cache), exact
  `iss`, `aud` that contains the client id, `exp` and `iat`, a `nonce` bound
  to the session, and a decision on `azp`. A partial verifier is an account
  takeover bug, not a missing feature.
- The core has no HTTP client and no JWT or JWKS dependency. The `oauth`
  feature of iron adds `reqwest` for Google; a JWT verifier is a new
  dependency and supply-chain decision. Card D4 needs that decision first.
- `AuthenticationMethod` has a `Google` variant and no generic provider name.
  A host that verified another provider itself would have to record the
  session as Google or another existing method, which would make the audit
  trail false. A new method name belongs with the verifier.
- A generic provider also needs per-provider configuration, routes, pages and
  tests. Shipping one provider with incomplete checks would look broader than
  it is.

## What a 2.x provider must do

1. Configure one provider with an exact `issuer`, `client_id`,
   `client_secret`, redirect URI and scopes. Configure the token endpoint and
   JWKS URI, or discover both once from `<issuer>/.well-known/openid-configuration`
   over HTTPS and cache them; require the discovered issuer to equal the
   configured one. Never take an endpoint or issuer from the request.
2. Use authorization code with PKCE S256, a server-side `state` and a
   server-side `nonce`. Store both once per attempt, delete each on first use,
   and compare in constant time before any token exchange.
3. Fetch the provider's JWKS over HTTPS and cache it; refresh on an unknown
   key id. Accept only asymmetric algorithms the provider declares; reject
   `none` and symmetric algorithms.
4. Verify the `id_token`: signature, exact `iss`, `aud` contains the client
   id (`azp` when there are several audiences), `exp` and `iat` with a small
   clock skew, and `nonce` equal to the session value.
5. Bind the account by `(issuer, subject)`. The current row stores a 32-char
   `oauth_provider` (`google`) and `oauth_subject`, but the unique index is on
   `oauth_subject` alone and `AuthStore::find_user_by_oauth_subject` takes only
   the subject. Two issuers with the same `sub` would collide. A 2.x provider
   needs the exact issuer in `oauth_provider` (widen the column to 255 and
   backfill `google` rows with `https://accounts.google.com`), a unique index
   on `(oauth_provider, oauth_subject)`, a provider-aware lookup in both
   stores, and a migration before the new index is created. Update
   `google_connected` and the link rules to compare the issuer. Apply the
   Google linking rules: never adopt an existing password account by email,
   require a verified email, and keep TOTP as a second factor.
6. Test with fixed keys and a fake JWKS: wrong issuer, wrong audience,
   expired token, bad signature, replayed nonce, unknown key id and a key
   rotation. A test that only decodes claims is not enough.
7. Add one `Oidc` variant to `AuthenticationMethod` (the enum is `Copy` and
   the session stores a fixed method name), keep `Google` for Google, and put
   the exact issuer in the `auth.sign_in` audit metadata. Do not store an
   issuer URL in the session method list.

## What would change this

An application that must accept Okta, Entra, Auth0, Keycloak or another
provider, or a compliance rule that forbids a Google-only login. That starts a
new card with the dependency review and the verifier tests above. It is not a
patch to the Google flow.

## Evidence

- `crates/iron-auth-core/src/oauth.rs`: `GoogleApi` returns a profile; no
  `id_token` type exists.
- `crates/iron-auth-core/src/google.rs`: state, PKCE, subject binding and
  `email_verified`.
- `crates/iron/src/auth/oauth.rs`: the optional Google HTTP exchange.
- `crates/iron-auth-core/src/store.rs` (`find_user_by_oauth_subject`),
  `crates/iron-auth-core/src/schema.rs` (unique index on `oauth_subject`) and
  `crates/iron/src/auth/migration.rs` (`oauth_provider` is 32 chars).
- `AUTH_THREAT_MODEL.md` "OAuth mix-up" and `SECURITY_REVIEW.md` scope.
