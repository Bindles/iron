# Guides

Short, practical guides for putting the Go auth port into a real application.
The [README](README.md) is the reference; this file is the operator's view.

## Production checklist

Before the first real user:

- [ ] `BaseURL` is the public `https://` origin. Reset, confirmation, unlock and
      magic links use it.
- [ ] `SecureCookies` is true, or `Sessions.Secure` is set on the store.
- [ ] The store is durable. `MemoryStore` loses everything on restart.
- [ ] The mailer delivers. The default no-op mailer drops every message.
- [ ] The database has the unique indexes below.
- [ ] A trusted proxy sets `X-Forwarded-For`; otherwise the socket address is
      the client address.
- [ ] More than one process has a shared `SessionBackend` (the PostgreSQL
      example) or sticky sessions. The default session store is in memory.
- [ ] The login, reset and magic-link routes have edge rate limits as well as
      the package's per-email throttle.
- [ ] Logs do not contain passwords, tokens, session ids or mail bodies.
- [ ] `go test -race ./...` passes in CI.

## A SQL store

`Store` is a small interface, but four methods carry the concurrency rules:
`CreateUser`, `UpdateUser`, `UpdateUserFields` and `ConsumeToken`. The service
uses `UpdateUserFields` so a sign-in counter cannot overwrite a password reset
that landed while the request was in flight.

### PostgreSQL schema

```sql
create table auth_users (
    id                  bigserial primary key,
    email               text not null unique,
    password_hash       text not null,
    confirmed_at        timestamptz,
    failed_attempts     integer not null default 0,
    locked_at           timestamptz,
    sign_in_count       integer not null default 0,
    current_sign_in_at  timestamptz,
    last_sign_in_at     timestamptz,
    current_sign_in_ip  text,
    last_sign_in_ip     text,
    session_version     integer not null default 0,
    oauth_provider      text,
    oauth_subject       text,
    created_at          timestamptz not null,
    updated_at          timestamptz not null
);

-- A subject is unique per provider, and null/empty subjects do not collide.
create unique index auth_users_oauth_subject
    on auth_users (oauth_provider, oauth_subject)
    where oauth_subject is not null and oauth_subject <> '';

create table auth_tokens (
    id          bigserial primary key,
    user_id     bigint not null references auth_users (id) on delete cascade,
    purpose     text not null,
    digest      text not null unique,
    expires_at  timestamptz not null
);

create index auth_tokens_user_purpose on auth_tokens (user_id, purpose);
```

Store every timestamp in UTC. `time.Time` values from the package are UTC
except for values a caller supplies.

### ConsumeToken must be atomic

A reset link may only work once. In PostgreSQL, `DELETE ... RETURNING` is one
statement:

```go
func (s *SQLStore) ConsumeToken(ctx context.Context, digest, purpose string) (*auth.Token, error) {
	var token auth.Token
	err := s.db.QueryRowContext(ctx, `
		delete from auth_tokens
		where digest = $1 and purpose = $2
		returning id, user_id, purpose, digest, expires_at`,
		digest, purpose,
	).Scan(&token.ID, &token.UserID, &token.Purpose, &token.Digest, &token.ExpiresAt)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, auth.ErrNotFound
	}
	if err != nil {
		return nil, err
	}
	return &token, nil
}
```

On MySQL without `DELETE ... RETURNING`, use a transaction: `SELECT ... FOR
UPDATE`, then `DELETE`, then commit. A lookup followed by a separate delete is
a replay race.

### UpdateUserFields must be a whitelist

Never build a column name from a request. The package only sends the documented
snake_case names; reject anything else:

```go
var userFieldColumns = map[string]string{
	"email":               "email",
	"password_hash":       "password_hash",
	"confirmed_at":        "confirmed_at",
	"failed_attempts":     "failed_attempts",
	"locked_at":           "locked_at",
	"sign_in_count":       "sign_in_count",
	"current_sign_in_at":  "current_sign_in_at",
	"last_sign_in_at":     "last_sign_in_at",
	"current_sign_in_ip":  "current_sign_in_ip",
	"last_sign_in_ip":     "last_sign_in_ip",
	"session_version":     "session_version",
	"oauth_provider":      "oauth_provider",
	"oauth_subject":       "oauth_subject",
}

func (s *SQLStore) UpdateUserFields(ctx context.Context, id int64, fields map[string]any) error {
	if len(fields) == 0 {
		return nil
	}
	set := make([]string, 0, len(fields)+1)
	args := make([]any, 0, len(fields)+1)
	position := 1
	for key, value := range fields {
		column, ok := userFieldColumns[key]
		if !ok {
			return fmt.Errorf("auth: unknown user field %q", key)
		}
		set = append(set, fmt.Sprintf("%s = $%d", column, position))
		args = append(args, value)
		position++
	}
	set = append(set, "updated_at = now()")
	args = append(args, id)
	_, err := s.db.ExecContext(ctx,
		"update auth_users set "+strings.Join(set, ", ")+" where id = $"+strconv.Itoa(position),
		args...)
	if isUniqueViolation(err) {
		return auth.ErrConflict
	}
	return err
}
```

The same `ErrConflict` mapping is required in `CreateUser` and `UpdateUser`.
A duplicate normalized email or a duplicate provider subject must not become a
500. `UpdateUser` saves the whole row but must still enforce both unique rules.

### Normalize before a lookup or write

`Auth` normalizes the addresses it receives. A store should also normalize
before an insert or lookup, so another caller cannot create
`Ada@Example.com` next to `ada@example.com`:

```go
email = auth.NormalizeEmail(email)
```

Add a unique index on the normalized column. `MemoryStore` uses the map key as
the normalized address.

### Do not expose the private columns

`PublicUser` is the JSON-safe view and deliberately omits `PasswordHash`,
`OAuthSubject` and `SessionVersion`. Do not serialize `User` to a client.
`User.PasswordHash` and `User.OAuthSubject` have `json:"-"`, but an explicit
view is clearer.

## Mail delivery

`Mailer` is one method:

```go
type MailerFunc func(context.Context, auth.Email) error

func (f MailerFunc) Deliver(ctx context.Context, mail auth.Email) error {
	return f(ctx, mail)
}
```

That adapter is enough for any provider SDK, a queue client or a test:

```go
cfg.Mailer = auth.MailerFunc(func(ctx context.Context, mail auth.Email) error {
	return provider.Send(ctx, provider.Message{
		To:      mail.To,
		Subject: mail.Subject,
		Text:    mail.Body,
	})
})
```

The body is plain text and contains the action link. Send it as `text/plain`.
The link is a credential: do not log the body in production, and do not put it
in an analytics event or an error report. The auth service deliberately
discards a delivery error, so a mail outage cannot become an account-existence
signal; the mailer should log or record its own failures.

For local development, `auth.NewMemoryMailer()` records messages and
`MemoryMailer.Last(auth.PurposeReset)` returns the most recent reset message.

## Reverse proxies and client IP

`clientIP` uses, in order:

1. the first address in `X-Forwarded-For`;
2. `X-Real-IP`;
3. the socket peer.

Only trust the headers behind a proxy that **overwrites** them. A client that
can send its own `X-Forwarded-For` can choose the IP recorded in
`current_sign_in_ip`. If the application is directly exposed, strip both
headers at the edge.

## Sessions across processes

`SessionStore` owns the cookie policy and the request lifecycle. The records
live in a `SessionBackend`. The default `MemorySessionBackend` is a mutex-guarded
map; each process has its own sessions.

For more than one process, pass a shared backend:

```go
sessions := auth.NewSessionStoreWithBackend(
	"_app_session",
	30*time.Minute,
	authpostgres.NewSessionBackend(db),
)
cfg.Sessions = sessions
```

The PostgreSQL example uses this table ([full setup](auth/postgres/README.md)):

```sql
create table auth_sessions (
    id           text primary key,
    csrf_token   text not null,
    data         jsonb not null default '{}'::jsonb,
    last_seen_at timestamptz not null,
    expires_at   timestamptz
);

create index auth_sessions_expires_at on auth_sessions (expires_at);
```

`Save` must retire the old ids and upsert the current record atomically. The
PostgreSQL adapter does both in one transaction, so a crash cannot leave a
pre-login cookie usable after rotation. `Load` returns
`auth.ErrSessionNotFound` for an unknown or expired row. `SessionStore.Commit`
returns an error on a backend failure and does not write a new cookie; the auth
handler answers 503. Application handlers should make the same check.

Run cleanup on a schedule with a bounded context:

```go
err := sessions.PruneExpired(ctx)
```

The memory backend and the PostgreSQL example implement `SessionPruner`. A
custom backend can skip it and run its own cleanup job.

Two requests that load the same session both write their own copy; the last
commit wins. Keep session writes per request, or lock at the application level
when two writes must be ordered.

## JSON clients and CSRF

A JSON client needs two steps:

1. `GET <prefix>/session` with a cookie jar. The response contains
   `csrf_token` and sets the session cookie.
2. Send `X-CSRF-Token: <token>` on every `POST`.

```bash
curl -s -c cookies.txt -H 'Accept: application/json' \
  http://localhost:3000/auth/session

curl -s -b cookies.txt -c cookies.txt \
  -H 'Accept: application/json' -H 'Content-Type: application/json' \
  -H 'X-CSRF-Token: <token>' \
  -d '{"email":"ada@example.com","password":"correct horse battery staple"}' \
  http://localhost:3000/auth/login
```

JSON requests are detected from `Accept: application/json` or
`Content-Type: application/json`. A JSON sign-in returns the user and
`"remember": true|false`; the session is in `Set-Cookie`. Errors are
`{"error":{"message":"…","fields":{…}}}`.

The login and register HTML pages are HTML; `GET /auth/session` is the JSON
entry point.

## Testing

Use the real handler, `httptest` and a cookie jar. The package's own tests do
this, so they exercise cookies, CSRF and redirects rather than a mock:

```go
cfg := auth.DefaultConfig()
cfg.BaseURL = "http://example.test"
mailer := auth.NewMemoryMailer()
cfg.Mailer = mailer
a, err := auth.New(cfg)
if err != nil {
	t.Fatal(err)
}
srv := httptest.NewServer(a.Handler())
defer srv.Close()

jar, _ := cookiejar.New(nil)
client := &http.Client{Jar: jar, CheckRedirect: func(*http.Request, []*http.Request) error {
	return http.ErrUseLastResponse
}}
```

`CheckRedirect` keeps a `303` visible so the test can assert the `Location`
header. To test expiry without sleeping, set `Config.Now` to a fixed clock
before `auth.New`.

A test for a reset link:

```go
mail, ok := mailer.Last(auth.PurposeReset)
if !ok {
	t.Fatal("no reset mail")
}
// mail.Body ends with the absolute link, including ?token=…
```

The raw token is in the mail body by design. That is why the mailer seam is
the boundary to a real provider and why tests use the memory mailer.

## Devise mapping

| Devise | Go port |
|---|---|
| `database_authenticatable` | `Auth.SignIn`, Argon2id |
| `registerable` | `Auth.Register` |
| `recoverable` | `RequestPasswordReset`, `ResetPassword` |
| `rememberable` | remember cookie, `Auth.Resume` |
| `trackable` | `SignInCount`, current/last time and IP |
| `validatable` | unique normalized email, password length |
| `confirmable` | `Confirm`, `ResendConfirmation` |
| `lockable` | failed attempts, lockout, `Unlock` |
| `timeoutable` | `Config.Timeout` and the session store |
| `omniauthable` | optional Google one-click; `GoogleExchanger` is the seam |
| magic links | `RequestMagicLink`, `MagicSignIn` |

`registerable` means account creation; editing an existing account is not
shipped. The shared `auth_tokens` table replaces Devise's per-purpose columns
(`reset_password_token`, `confirmation_token`, `unlock_token`): one table hashes
every token, records its purpose and expiry, and deletes it on use.

## Security checklist

- Serve auth over HTTPS. `SecureCookies` only marks cookies; it does not
  provide TLS.
- Use a durable store with the unique indexes and the atomic `ConsumeToken`.
- Set `BaseURL` to the public origin. A localhost base URL mails broken links.
- Use a real mailer, and keep message bodies out of logs.
- Put a rate limit in front of `/auth/login`, `/auth/password/forgot`,
  `/auth/magic` and `/auth/register`. The per-email throttle is not a
  replacement for an edge limit.
- Do not trust `X-Forwarded-For` unless your proxy overwrites it.
- Rotate the session on any privilege change. Sign-in, reset and
  `Regenerate` already do.
- Review the lockout trade-off. Lockout blocks password guessing but also lets
  someone lock a known account for `UnlockIn`; the unlock mail is the recovery
  path.
- Treat reset, confirmation, unlock and magic links as passwords. They are
  single-use, expiring and hashed at rest, but they are still credentials in an
  inbox.
- Keep the package and `golang.org/x/crypto` current.
