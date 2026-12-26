# iron-orm

An ActiveRecord-shaped ORM for Rust. It is the persistence layer under
[iron](https://github.com/Bindles/iron), and it works without the web framework.

```rust
use iron_orm::{Database, Model};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, Model)]
#[model(crate = "iron_orm")]
struct Post {
    id: Option<i64>,
    title: String,
    published: bool,
}

#[tokio::main]
async fn main() -> iron_orm::Result<()> {
    let db = Database::memory();
    let mut post = Post {
        title: "Rewriting Rails in Rust".to_string(),
        published: true,
        ..Post::default()
    };
    post.save(&db).await?;

    let published = Post::query(&db)
        .where_eq("published", true)
        .order_desc("id")
        .all()
        .await?;
    assert_eq!(published.len(), 1);
    Ok(())
}
```

The example needs `tokio` with the `macros` and `rt-multi-thread` features.

`#[model(crate = "iron_orm")]` is needed outside the `iron` crate: it tells the
derive where to find `Model`, `FieldMeta` and the error types. Inside `iron`,
`#[derive(Model)]` uses the default path.

## Plain Axum

`iron-orm` has no `iron` dependency, so an ordinary Axum app can use it. With
the `Post` model above, the database is normal Axum state and the handler calls
the model directly:

```rust
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use iron_orm::{Database, Model};

pub fn app(db: Database) -> Router {
    Router::new().route("/posts", get(list)).with_state(db)
}

async fn list(State(db): State<Database>) -> Json<Vec<Post>> {
    let posts = Post::query(&db)
        .order_desc("id")
        .all()
        .await
        .expect("the memory adapter does not fail a read");
    Json(posts)
}
```

The complete app, with its own `pub` model, `main` and a test, is in
`examples/orm-axum`. The test calls the router with `tower::ServiceExt::oneshot`,
so it opens no socket. Run it with `cargo test -p orm-axum`, or serve it with
`cargo run -p orm-axum`.

## Features

| Feature | Adapter | Notes |
|---|---|---|
| none | memory, JSON file | The default. Scans rows in memory; fine for tests and small files. |
| `sqlite` | SQLite | Real SQL, real indexes, one writer. |
| `postgres` | PostgreSQL | Needs a live server. |
| `mysql` | MySQL | Needs a live server. |

No driver is on by default, so a memory or file application does not link a SQL
client. `iron` turns all three on for its own default feature set.

## What it does

- `Model` derive: table name, columns, primary key, timestamps and `FIELDS`,
  plus lifecycle callbacks (`after_find`, `after_initialize`, `before_save`,
  `after_save`, `after_commit`, `after_rollback` and their siblings).
- Query builder: `where_eq`, `where_any`, `or`, ordering, paging, `find_each`,
  `in_batches`, aggregates, `pluck`, `update_all`, `delete_all`, `sole`,
  `create_or_find_by`, `insert_all`, `upsert_all`.
- ActiveRecord helpers: `active_record::with_database` and the `ar!`, `find!`,
  `where_!`, `create!`, `update!` and `destroy!` macros.
- Optimistic locking through `Tracked` and a `lock_version` column.
- Associations: `has_many`, `has_one`, `belongs_to`, `has_many_through`,
  `has_and_belongs_to_many`, `preload` and nested attributes.
- Migrations: `create_table`, column changes, `add_index`, `remove_index`,
  named and unique indexes, schema dump/restore, rollback.
- Transactions: `save_with_nested` writes a parent and its children together;
  `transaction` rolls back on error or panic and nests savepoints.
- Validation is a separate `Validate` trait (including `Uniqueness` and
  `ValidationContext`): `save` does not run it, so the caller checks
  `validate()` first.
- Query observers (`observer::set`) let a host trace ORM queries; a standalone
  user pays one pointer check per query.

## Limits

- The memory and file adapters scan every row for a query. They are not a
  database replacement.
- `save` does not validate. With `Validate` in scope, call `post.validate()`
  and check `Validation::is_empty()` before saving untrusted input.
- PostgreSQL and MySQL do not negotiate TLS. Put the server behind a tunnel or
  a proxy that terminates TLS when the network is not trusted.
- The PostgreSQL and MySQL live tests need a server. Set `IRON_POSTGRES_URL` or
  `IRON_MYSQL_URL`; the tests are `--ignored` by default.
- `update_all` uses one statement on SQLite, PostgreSQL and MySQL. The memory
  and JSON file adapters use a correct row loop.
- No polymorphic associations, counter cache, single-table inheritance, enums
  or association proxy.
- `uniqueness` is not a validation: declare a unique index.
- Foreign keys are not created by `has_many`; add them in a migration.
- The JSON file adapter is single-host and not compacted.

## Workspace

- `cargo test -p iron-orm --features sqlite` runs the SQL suite.
- `cargo test -p iron-orm --no-default-features` runs memory and file only.
