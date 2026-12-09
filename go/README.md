# iron auth for Go

A batteries-included, Devise-shaped authentication layer for Go's `net/http`.
It is the Go web-ecosystem port of `crates/iron/src/auth`: registration,
Argon2id passwords, server-side sessions, CSRF, password recovery,
confirmation, lockout, throttling, remember-me, tracking and magic links.
One-click Google auth is **optional**; the default configuration is simple
password auth with no provider dependency. The repository's shared
[`AUTH_GOOGLE_SETUP.md`](../AUTH_GOOGLE_SETUP.md) has a free setup brief for a
human or coding agent; this directory's [`GOOGLE_SETUP.md`](GOOGLE_SETUP.md) is
the Go-specific checklist.

```bash
cd go
go test ./...
go vet ./...
```

Module path: `iron.dev/iron`, package `iron.dev/iron/auth` (the module lives in
this directory; use a `replace` or publish it under your own module path).

## Quick start

```go
package main

import (
	"log"
	"net/http"

	"iron.dev/iron/auth"
)

func main() {
	cfg := auth.DefaultConfig()
	cfg.BaseURL = "http://localhost:3000" // set to the public origin in production
	cfg.Mailer = auth.NewMemoryMailer()   // replace with a real delivery adapter

	a, err := auth.New(cfg)
	if err != nil {
		log.Fatal(err)
	}
	http.Handle("/", a.Handler()) // the handler owns PathPrefix (default /auth)
	log.Fatal(http.ListenAndServe(":3000", nil))
}
```

The handler writes a `HttpOnly`, `SameSite=Lax` session cookie. Put the rest of
your application behind the same `SessionStore`:

```go
sess := a.Sessions().Load(r)
user, err := a.CurrentUser(r.Context(), sess)
// ... render / authorize ...
a.Sessions().Commit(sess, w)
```

For a controller framework, mount `a.Handler()` and use the service API from
middleware. The package does not import a web framework, ORM or template
engine.

## Service API

The HTTP layer is a thin adapter over these methods. `ctx` is a
`context.Context`; `sess` is `*Session` from `a.Sessions().Load(r)`.

```go
a.Register(ctx, email, password, confirmation) (PublicUser, error)
a.SignIn(ctx, email, password, remember, ip, sess) (*SignIn, error)
a.CurrentUser(ctx, sess) (*PublicUser, error)
a.Resume(ctx, rememberToken, sess) (*PublicUser, error)
a.SignOut(ctx, user, sess) error
a.RequestPasswordReset(ctx, email) error
a.ResetPassword(ctx, token, password, confirmation, sess) (PublicUser, error)
a.Confirm(ctx, token) (PublicUser, error)
a.ResendConfirmation(ctx, email) error
a.RequestUnlock(ctx, email) error
a.Unlock(ctx, token) (PublicUser, error)
a.RequestMagicLink(ctx, email) error
a.MagicSignIn(ctx, token, sess) (*SignIn, error)
a.GoogleStart(sess) (string, error)          // only when Google is configured
a.GoogleCallback(ctx, code, state, ip, sess) (*SignIn, error)
```

Mount `a.Handler()` for the browser/JSON surface, or use these methods from your
own handlers. `Session` is explicit so the same request can carry application
state and auth state through one cookie.

## Routes

Routes live under `Config.PathPrefix` (default `/auth`) and serve HTML and
JSON from one implementation. Send `Accept: application/json`, or a JSON body
with `Content-Type: application/json`, for JSON.

| Methods | Path | Purpose |
|---|---|---|
| `GET` | `/auth/` | Redirect to sign-in or home |
| `GET`, `POST` | `/auth/login` | Sign-in page and action |
| `GET`, `POST` | `/auth/register` | Registration page and action |
| `POST` | `/auth/logout` | Revoke the session and remember token |
| `GET`, `POST` | `/auth/password/forgot` | Request a reset link |
| `GET`, `POST` | `/auth/password/reset` | Reset page and action |
| `GET`, `POST` | `/auth/confirmation` | Confirm with `?token=`, resend without |
| `GET`, `POST` | `/auth/unlock` | Unlock with `?token=`, request without |
| `GET`, `POST` | `/auth/magic` | Magic-link page, request and sign-in |
| `GET` | `/auth/session` | Current user and CSRF token |
| `GET` | `/auth/oauth/google/start` | Optional Google consent redirect |
| `GET` | `/auth/oauth/google/callback` | Optional Google callback |

The two OAuth routes are registered **only** when `Config.Google` is non-nil.

JSON session response:

```json
{"user":{"id":1,"email":"ada@example.com","confirmed":true,"locked":false},"csrf_token":"…"}
```

Errors use `{"error":{"message":"…","fields":{"email":"…"}}}`. Mutations require
`authenticity_token` in the form or `X-CSRF-Token`.

## Configuration

`DefaultConfig()` is the simple, safe profile:

| Field | Default |
|---|---|
| `BaseURL` | `http://localhost:3000` (set the public origin in production) |
| `PathPrefix` | `/auth` |
| `Timeout` | 30 minutes, absolute |
| `RememberFor` | 30 days |
| `ResetWithin` / `MagicWithin` | 15 minutes |
| `ConfirmationWithin` | 3 days |
| `UnlockIn` | 1 hour |
| `MaxAttempts` | 5 |
| `MinPasswordLength` / `MaxPasswordLength` | 12 / 128 |
| `ProtectFromForgery` | on |
| `Confirmable` | off |
| `Google` | `nil` |

`Config.Now` is injectable for tests. `Config.Store` defaults to
`NewMemoryStore()`; `Config.Sessions` defaults to
`NewSessionStore("_iron_session", Timeout)`.

## Store and Mailer seams

```go
type Store interface {
	CreateUser(context.Context, *User) error
	UpdateUser(context.Context, *User) error
	UpdateUserFields(context.Context, int64, map[string]any) error
	UserByID(context.Context, int64) (*User, error)
	UserByEmail(context.Context, string) (*User, error)
	UserByOAuthSubject(context.Context, string, string) (*User, error)
	CreateToken(context.Context, *Token) error
	Token(context.Context, string, string) (*Token, error)
	ConsumeToken(context.Context, string, string) (*Token, error)
	DeleteToken(context.Context, string) error
	DeleteTokens(context.Context, int64, string) error
}
```

`UpdateUserFields` must update only the named columns and apply the same
unique-email/subject checks as `UpdateUser`; auth uses it so a concurrent reset
or sign-in counter is not overwritten by a whole-row save. `ConsumeToken` must
atomically look up and delete, so a reset link cannot be replayed by two
requests. A SQL adapter should add unique indexes on
`(digest)`, `(email)`, and the nullable `(oauth_subject)` (plus a lookup by
provider + subject), store times in UTC, and keep the password hash and OAuth
subject out of JSON responses. `MemoryStore` enforces the same unique subject
rule. It is included for tests and prototypes.

`Mailer` has one method, `Deliver(context.Context, Email) error`.
`MemoryMailer` records messages; production applications plug in their own
provider.

## Optional one-click Google auth

Google auth costs nothing beyond a Google account. OAuth consent and web
client creation are free; the API calls used here are Google's OpenID userinfo
and token endpoints, not a paid API.

1. Create a Google Cloud project and configure the OAuth consent screen
   (External, Testing is fine for development; add yourself as a test user).
2. Create an OAuth client of type **Web application**.
3. Add `http://localhost:3000/auth/oauth/google/callback` and your production
   `https://your-app.example/auth/oauth/google/callback` as authorized redirect
   URIs.
4. Set the credentials in the environment and enable the provider:

```go
cfg.Google = &auth.GoogleConfig{
	ClientID:     os.Getenv("GOOGLE_CLIENT_ID"),
	ClientSecret: os.Getenv("GOOGLE_CLIENT_SECRET"),
	// RedirectURL can be omitted; it defaults to BaseURL + PathPrefix +
	// "/oauth/google/callback".
}
```

The login page then shows **Continue with Google**. The flow uses OAuth 2.0
authorization code + PKCE S256, keeps state and the verifier in the server-side
session, verifies `email_verified`, and stores the Google subject as the stable
identity. It does not adopt an existing password account from a matching
address: an anonymous callback whose verified email already belongs to a local
account is refused (409) and the user is told to sign in with the password, or
reset it if unknown, and connect Google from that account. A signed-in user may
connect Google only when
the Google address matches the current account. A new address creates a
confirmed account. If Google changes the address of a linked account, the local
email moves to the new address when it is unused and reset, confirmation,
unlock and magic links for the old address are revoked; a collision with
another account is refused. Google's verified email satisfies confirmation; a
locked account never receives a session. If Google returns
`email_verified: false`, sign-in is refused.

To connect Google explicitly, a signed-in user opens
`{PathPrefix}/oauth/google/start`; the account page shows **Connect Google**
when the provider is configured and the account is not linked, and shows when
it is connected. A refused anonymous callback's error page links to password
reset, because a victim of email pre-registration may not know the password.

See `GOOGLE_SETUP.md` for a copy-paste brief for a free coding agent to walk a
human through the console and verify the callback.

## Security model

- Argon2id (19 MiB, 2 iterations), random salt, 12-character minimum.
- Opaque server-side sessions; id and CSRF token rotate on sign-in and reset.
  Regeneration retires the old store entry.
- CSRF on every state-changing route, in form body or `X-CSRF-Token`.
- One-time tokens are random, expiring, single-use and stored as SHA-256
  digests. Remember tokens are hashed, reusable until expiry, and revoked by
  sign-out, password reset and lockout.
- Generic credential errors, dummy-hash verification for unknown emails, and
  generic reset/confirmation/unlock/magic responses. Google's stable subject is
  the identity; an anonymous Google callback never adopts a password account
  from a matching email. Explicit linking requires a signed-in account and a
  matching address; an unknown subject still creates a new account.
- Per-email throttling and account lockout. Lockout increments the session
  version and revokes remember tokens, so existing sessions stop working.
- HTML responses set `Cache-Control: no-store`, `Referrer-Policy: no-referrer`,
  `X-Frame-Options: DENY` and a restrictive CSP.
- IP tracking uses `X-Forwarded-For`, `X-Real-IP` or the socket peer. Only trust
  forwarding headers behind a proxy that overwrites them.

## Not implemented

WebAuthn/passkeys, TOTP, administrator UI, account/email editing, a provider
table beyond Google, durable SQL/session adapters, background mail queues and a
built-in mail transport. The interfaces and `Config` are the seams for those.
