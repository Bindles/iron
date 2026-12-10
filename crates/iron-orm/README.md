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

- `Model` derive: table name, columns, primary key, timestamps and `FIELDS`.
- Query builder: `where_eq`, `where_any`, `or`, ordering, paging, `find_each`,
  aggregates, `pluck`, `update_all`, `delete_all`.
- Associations: `has_many`, `belongs_to`, `preload`, `preload_has_one`.
- Migrations: `create_table`, column changes, `add_index`, `remove_index`,
  named and unique indexes, rollback.
- Transactions: `save_with_nested` writes a parent and its children together.
- Validation is a separate `Validate` trait, called by the controller.

## Limits

- The memory and file adapters scan every row for a query. They are not a
  database replacement.
- PostgreSQL and MySQL are not tested on this host: there is no server here.
  Their SQL is rendered and compiled. The live tests take
  `IRON_POSTGRES_URL` or `IRON_MYSQL_URL` and are `--ignored` by default.
- `update_all` uses one statement on SQLite, PostgreSQL and MySQL. The memory
  and JSON file adapters use a correct row loop.
- No polymorphic associations, counter cache, single-table inheritance,
  optimistic locking, enums or association proxy.
- `uniqueness` is not a validation: declare a unique index.
- Foreign keys are not created by `has_many`; add them in a migration.
- The JSON file adapter is single-host and not compacted.

## Workspace

- `examples/orm-axum` is a plain Axum app with no `iron` dependency.
- `cargo test -p iron-orm --features sqlite` runs the SQL suite.
- `cargo test -p iron-orm --no-default-features` runs memory and file only.
