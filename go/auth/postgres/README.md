# Shared PostgreSQL sessions

`auth/postgres` is the reference `auth.SessionBackend` for applications with
more than one process. Every process points at the same `auth_sessions` table,
so a cookie created by one process loads in another.

The package uses only `database/sql`. It does not import a PostgreSQL driver;
the application chooses one, such as `github.com/jackc/pgx/v5/stdlib`.

## Schema

Run this once with the application's normal migration path:

```sql
create table if not exists auth_sessions (
    id           text primary key,
    csrf_token   text not null,
    data         jsonb not null default '{}'::jsonb,
    last_seen_at timestamptz not null,
    expires_at   timestamptz
);

create index if not exists auth_sessions_expires_at
    on auth_sessions (expires_at);
```

`auth/postgres` exports the same SQL as `postgres.Schema`. The auth package
does not run migrations.

## Wire it up

```go
import (
    "database/sql"
    "time"

    "github.com/Bindles/iron/go/auth"
    authpostgres "github.com/Bindles/iron/go/auth/postgres"
    _ "github.com/jackc/pgx/v5/stdlib"
)

db, err := sql.Open("pgx", dsn)
if err != nil {
    log.Fatal(err)
}

sessions := auth.NewSessionStoreWithBackend(
    "_app_session",
    30*time.Minute,
    authpostgres.NewSessionBackend(db),
)

cfg := auth.DefaultConfig()
cfg.Sessions = sessions
cfg.SecureCookies = true
cfg.BaseURL = "https://app.example"
a, err := auth.New(cfg)
```

Mount `a.Handler()` as usual. Application handlers continue to use
`a.Sessions().Load(r)` and check the commit error:

```go
sess := a.Sessions().Load(r)
// ... use sess ...
if err := a.Sessions().CommitContext(r.Context(), sess, w); err != nil {
    http.Error(w, "session is unavailable", http.StatusServiceUnavailable)
    return
}
```

`Save` deletes retired ids and upserts the new record in one transaction, so a
crash cannot leave a pre-login session id usable after rotation. `Load` treats
an expired row as missing and returns `auth.ErrSessionNotFound`.

## Cleanup

Expired rows are ignored on read. Remove them on a schedule:

```go
if err := sessions.PruneExpired(ctx); err != nil {
    log.Printf("session cleanup: %v", err)
}
```

Use a bounded context for cleanup. A short interval, once a minute or once an
hour depending on traffic, is enough.

## Operational rules

- Every process must use the same table and the same cookie name.
- Set `SecureCookies` or `Sessions.Secure`; PostgreSQL does not make the cookie
  secure.
- Keep the database connection pool bounded.
- Do not put session rows in a different database from the user store unless
  you accept the extra failure mode.
- A session load or commit error fails closed: the auth handler answers 503.
  Application handlers should check `sess.Err()` and the error from `Commit`.
- `MaxAge` is the absolute record lifetime. `Config.Timeout` is the separate
  authenticated-session timeout; both must pass.

## Verification

```bash
cd go
go test ./...
go vet ./...
```

The default suite tests the backend seam with a shared `MemorySessionBackend`.
The live PostgreSQL tests are opt-in and need a **disposable** database:

```bash
AUTH_TEST_POSTGRES_DSN='postgres://user@127.0.0.1:5432/auth_test?sslmode=disable' \
  go test ./auth/postgres -v
```

The integration test opens two independent database handles and two HTTP
handlers. A session created through one handler loads through the other, then
rotates, destroys and expires through both handles. The test drops
`auth_sessions`; never point it at a database with real sessions.
