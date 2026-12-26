# iron-auth-sqlx

SQLx stores for `iron-auth-core`.

Each backend implements `AuthStore` with hand-written SQL because placeholders,
upserts and locking differ:

| Feature | Store | Pool |
|---|---|---|
| `sqlite` (default) | `SqliteStore` | `sqlx::SqlitePool` |
| `postgres` | `PostgresStore` | `sqlx::PgPool` |
| `mysql` | `MySqlStore` | `sqlx::MySqlPool` |

```toml
[dependencies]
iron-auth-sqlx = { version = "1.0", features = ["postgres"] }
sqlx = "0.9.1"
```

```rust
use iron_auth_sqlx::postgres::{PostgresStore, MIGRATOR};

MIGRATOR.run(&pool).await?;
let store = PostgresStore::new(pool);
```

The application runs the migrations with its own `sqlx::migrate::Migrator` (or
copies `migrations/<backend>/*.sql`); constructing a store never touches the
database schema. The five tables are the same as the iron auth migrations:
`users`, `auth_tokens`, `auth_api_tokens`, `auth_totp` and `audit_events`.

The crate uses SQLx 0.9.1 and needs Rust 1.94. The workspace patches
`sqlx-sqlite` only to accept the same `libsqlite3-sys` 0.41 that `rusqlite` 0.44
uses; see `vendor/sqlx-sqlite/README.md`.
