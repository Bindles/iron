# Spec 01 — ORM: a standalone `iron-orm`, model metadata, and the remaining gaps

Status: approved. The full set (O1–O10) is in scope.
Layer: 1 (persistence)
Depends on: nothing new
Blocks: 05-admin (`FIELDS`, `Validate`, `where_any`)

## Why this spec

`iron::orm` is already a full ActiveRecord-shaped layer: models, queries,
associations, eager loading, callbacks, dirty tracking, nested attributes,
transactions, validations and five adapters. It is not missing a foundation.

Two things stop it from being an ORM the Rust ecosystem can use:

1. **It lives inside `iron`.** `iron` depends on `axum`, `tower`, `flate2` and
   `brotli`. A CLI, a desktop app, a job worker or an Axum service that wants
   only the ORM must link the whole web stack.
2. **The derive hardcodes `::iron::`.** `iron-derive` emits `::iron::Result`,
   `::iron::Error` and `::iron::orm::Model`, so the ORM cannot move to its own
   crate without a path override.

The audit also found three real gaps that were not in the first draft:
`update_all` already exists but does N updates, `or()` cannot express
`base AND (a OR b)`, and the admin has no compile-time column types.

## Goals

- **G1** — An `iron-foundation` crate with the layer-0 vocabulary: `Error`,
  `Result`, `Status`, the `http` types, `inflect`, `time`. No Axum, no Tokio,
  no SQL driver. It may depend on `futures-util`, because `http::Response`
  carries a streaming body.
- **G2** — An `iron-orm` crate with the current `orm` module, the `Model`
  derive and optional SQL drivers. No Axum, no Tower, no compression.
- **G3** — `iron` re-exports both. Every existing path keeps working:
  `iron::orm::*`, `iron::Error`, `iron::Result`, `iron::http::*`.
- **G4** — `#[model(crate = "iron_orm")]` lets a non-Iron app derive `Model`.
  The default stays `::iron`.
- **G5** — A compile-time `Model::FIELDS` with each column's `ColumnType` and
  nullability, inferred by the derive. The admin uses it; no request path reads
  the live table schema.
- **G6** — A `Validate` trait, so generic code can validate a model without
  knowing an inherent method.
- **G7** — `where_any`, `find_each`, `preload_has_one`, `remove_index`, and an
  `update_all` that is one statement on SQL.
- **G8** — One example, `examples/orm-axum`, that uses `iron-orm` from a plain
  Axum app.

## Non-goals

- Polymorphic associations, counter cache, STI, optimistic locking, enums.
- `uniqueness` validation. `validate()` is synchronous and has no database
  handle; a declared unique index is the answer, and it already exists.
- An association proxy. `PORTING.md` says it would be a second association API.
- Database-level foreign keys and MVCC. D1 remains the documented limit.
- A second query builder or a second `Model` trait.

## Target crate graph

```text
iron-foundation  (no axum, no tokio)
  ├── iron-orm   (tokio, serde, serde_json, optional drivers)
  └── iron-view  (see 04-views.md)
        └── iron (axum, tower, compression)
              └── iron-admin (see 05-admin.md)
```

`iron-foundation` holds `http`, `error`, `inflect` and `time`. It is the current
layer 0 in `PORTING.md`, moved without behaviour changes.

`iron-orm` holds `orm/`, `iron-derive` and the tests that cover them. The
drivers stay optional features with the same names: `sqlite`, `postgres`,
`mysql`.

## Public API

No path changes for Iron users:

```rust
// iron/src/lib.rs
pub use iron_foundation::{error, http, inflect, time};
pub use iron_foundation::{Error, Result};
pub use iron_orm as orm;
pub use iron_view as view;
```

The standalone derive:

```rust
use iron_orm::Model;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, Model)]
#[model(crate = "iron_orm")]
pub struct Post {
    pub id: Option<i64>,
    pub title: String,
    pub published: bool,
    pub created_at: String,
    pub updated_at: String,
}
```

The metadata the derive adds:

```rust
pub struct FieldMeta {
    pub name: &'static str,
    pub kind: ColumnType,
    pub nullable: bool,
    pub primary_key: bool,
}

pub trait Model {
    const COLUMNS: &'static [&'static str];
    const FIELDS: &'static [FieldMeta] = &[];  // provided, so old impls compile
    // ...
}
```

The derive fills `FIELDS` with this mapping:

| Rust field | `ColumnType` | Nullable |
|---|---|---|
| `id: Option<i64>` | `BigInt` | yes, `primary_key = true` |
| `String` | `Text` | no |
| `Option<String>` | `Text` | yes |
| `bool` | `Boolean` | no |
| `i32` | `Integer` | no |
| `i64` | `BigInt` | no |
| `f64` | `Float` | no |
| `serde_json::Value` / `Json` | `Json` | no |
| `created_at` / `updated_at` (`String`) | `Timestamp` | no |
| anything else | `Json` (documented fallback) | from `Option` |

The new trait:

```rust
pub trait Validate {
    fn validate(&self) -> Validation;
}
```

The generated model implements it without recursion:

```rust
impl iron::orm::Validate for Post {
    fn validate(&self) -> iron::Validation { Post::validate(self) }
}
```

The new operations:

```rust
// where_any: base filters AND (title LIKE ? OR body LIKE ?)
let rows = Post::query(db)
    .where_eq("published", true)
    .where_any(&["title", "body"], "%rust%")
    .all()
    .await?;

// find_each: id-ordered batches; the query's order/limit are ignored
Post::query(db)
    .where_eq("published", true)
    .find_each(500, |post| {
        println!("{}", post.title);
        Ok(())
    })
    .await?;

// preload_has_one: one query for every parent, keyed by parent id
let profiles = db.preload_has_one::<Profile>("user_id", &user_ids).await?;

// remove_index: the inverse of add_index, on every adapter
schema.remove_index("posts", &["title"]);

// update_all keeps its existing signature; the card makes it one statement
let mut changes = serde_json::Map::new();
changes.insert("published".to_string(), json!(true));
let count = Post::query(db).where_eq("published", false).update_all(changes).await?;
```

## Cards

### O1 — Extract `iron-foundation`

**Files:** new `crates/iron-foundation/`; move
`crates/iron/src/{http,error,inflect,time}.rs`; `crates/iron/src/lib.rs`,
`prelude.rs`; every `use crate::{error,http,inflect,time}` import in `iron`.

**API:** `iron_foundation::error::{Error, Result}`, `iron_foundation::http::*`,
`iron_foundation::inflect`, `iron_foundation::time`. `iron` re-exports them
under the old names.

**Tests:** the existing suites move with mechanical path edits.
`cargo test -p iron-foundation`, and `cargo tree -p iron-foundation` with no
`axum`, `tokio` or `tower`.

**Done:** `iron::Error` is the same type as `iron_foundation::Error`; a function
that returns `iron::Result<T>` accepts `iron_foundation::Result<T>` with no
conversion.

### O2 — Derive: crate path and `FIELDS`

**Files:** `crates/iron-derive/src/lib.rs`; `crates/iron-orm/src/model.rs`,
`adapter.rs`, `lib.rs`; `crates/iron/tests/derive_model.rs`,
`crates/iron-orm/tests/derive_fields.rs`.

**API:** `#[model(crate = "iron_orm")]` changes every emitted path from
`::iron::` to the named crate. `Model::FIELDS` is emitted from the field types,
using the table above. The default is `&[]`, so a hand-written `impl Model`
keeps compiling.

**Tests:** a model without the option still compiles in `iron`. The path
substitution is proved with a fixture crate that aliases `iron` under another
name (`iron_fixture = { package = "iron", path = ".." }`) and derives
`#[model(crate = "iron_fixture")]`; O3 repeats the test with the real
`iron-orm`. `FIELDS` has the right kind, nullability and primary key for each
row of the table. The default `FIELDS` is empty. An unknown Rust type maps to
`Json`; that is documented on `FieldMeta`, not tested separately.

**Done:** the admin can render a form from `M::FIELDS` without a database.

### O3 — Extract `iron-orm` and forward the features

**Files:** new `crates/iron-orm/`; move `crates/iron/src/orm/`;
`crates/iron-derive/` stays a dependency; `crates/iron/Cargo.toml`,
`crates/iron/src/lib.rs`, `prelude.rs`.

**API:** `iron_orm::{Model, Database, QueryBuilder, Validation, FieldMeta,
ColumnType, ...}`. `iron` re-exports the module as `orm`.

**Features:** `iron`'s `sqlite`, `postgres` and `mysql` forward to
`iron-orm/sqlite`, `iron-orm/postgres` and `iron-orm/mysql`. Without forwarding,
the `iron` feature would compile nothing.

**Tests:** the ORM's tests move with mechanical path edits. Doctests that name
`iron` stay in `iron`; doctests in `iron-orm` name `iron_orm`. No assertion
changes. New: `cargo test -p iron-orm --no-default-features` proves the memory
and file adapters build without a SQL driver; `cargo tree -p iron-orm` proves
no `axum` or `tower`.

**Done:** `cargo test -p iron-framework` passes; `iron-orm` builds standalone; the three
feature names still select the three drivers through `iron`.

### O4 — `Validate` trait, and the generator emits it

**Files:** `crates/iron-orm/src/validation.rs`, `model.rs`, `mod.rs`;
`crates/iron/src/lib.rs`; `crates/iron-cli/src/templates.rs`;
`crates/iron-cli/src/tests`; `examples/blog/src/models/{post,comment}.rs`.

**API:** `pub trait Validate { fn validate(&self) -> Validation; }`. The
generated model implements it by calling the inherent `validate` through the
type path (`Post::validate(self)`), which avoids recursion.

**Tests:** a generic `fn check<M: Validate>(m: &M)` accepts a generated model;
the template test asserts the impl is in the generated source; the blog's
`Post` and `Comment` implement it.

**Done:** `iron-admin` can require `M: Validate` and compile against any
generated model.

### O5 — `update_all` becomes one statement on SQL

`update_all` already exists at `orm/query.rs` with the signature
`update_all(JsonMap<String, Json>) -> Result<u64>`. It refuses joins, which is
correct. It currently reads every row and calls `adapter.update` once per row.
This card keeps the API and changes the cost.

**Files:** `crates/iron-orm/src/query.rs`, `adapter.rs`, `memory.rs`, `file.rs`,
`sqlite/rows.rs`, `postgres/rows.rs`, `mysql/rows.rs`,
`crates/iron-orm/src/testing.rs`, `crates/iron-orm/src/tests/query.rs`.

**API:** unchanged. Each change is coerced through the column's `ColumnType`.
An unknown column or a bad value is a database error that names both. No
callbacks and no timestamps, as today. The bulk path is used only when the
query has no `limit` and no `offset`; otherwise the existing row loop runs, so
`limit(2).update_all(...)` still updates two rows. The bulk path calls
`enforce_limits` for every changed text value before the statement, so a
declared string limit still fails.

**Adapter:** a new `update_where(table, wheres, changes) -> Result<u64>`. The
default implementation selects the ids and updates each row (correct on memory
and file). SQL adapters override it with one `UPDATE ... WHERE`.

**Tests:** updates only matching rows; returns the count; leaves `updated_at`
alone; refuses a joined query; a bad value is an error; a `.limit(2)` query
updates two rows, not every match; a 141-character value on a 140-limit column
is an error on SQLite through `update_all`; the counting adapter shows one
`update_where` call and zero `update` calls on SQLite; the same answers on
memory, JSON file and SQLite.

**Done:** the counting adapter proves the SQL path is one statement, and the
memory/file path is unchanged.

### O6 — `where_any` and `Query.and_or_groups`

`or()` puts the base `wheres` on one side of the OR: `base.or(other)` is
`base OR other`. `base AND (title OR body)` cannot be expressed today. The
admin search needs exactly that shape.

**Files:** `crates/iron-orm/src/query.rs`, `adapter.rs`, `memory.rs`,
`sqlite/sql.rs`, `postgres/sql.rs`, `mysql/sql.rs`, `sqlite/tests.rs`,
`crates/iron-orm/tests/{postgres,mysql}.rs`,
`crates/iron-orm/src/tests/query.rs`.

**API:** `QueryBuilder::where_any(columns: &[&str], pattern: &str) -> Self`. It
pushes one `and_or_groups` entry with a `LIKE` condition per column. `Query`
gains `and_or_groups: Vec<Vec<Where>>`, rendered as
`wheres AND (g1a OR g1b) AND (...)`. `is_unrestricted` includes it.

**Tests:** `published = true` plus `where_any(&["title", "body"], "rust")`
returns only published rows with `rust` in either column. A row that is
unpublished and matches the title must not appear; that test fails if the
implementation degrades to `base OR search`. Two `where_any` calls AND together.
The same answers on memory, JSON file and SQLite. The adapter contract script
in `sqlite/tests.rs` covers `and_or_groups`; the ignored PostgreSQL and MySQL
suites run the same script, so the three renderers are not left to the live
tests alone.

**Done:** the admin's search is correct in the presence of an existing filter.

### O7 — `find_each`

**Files:** `crates/iron-orm/src/query.rs`, `crates/iron-orm/src/tests/query.rs`.

**API:** `QueryBuilder::find_each(batch: u32, f: impl FnMut(&M) -> Result<()>)`.
It orders by `id` ascending and pages with `id > last` + `limit(batch)`. It
stops on a short page. A batch of zero is an error. The query's own `order`,
`limit` and `offset` are documented as ignored.

**Tests:** 1,001 rows with batch 500 yields 1,001 calls in id order; each row
once; an error in the callback stops the walk; a filter is honoured; an empty
table calls nothing; the query count is `ceil(rows / batch)`.

**Done:** the walk does not load the table into memory.

### O8 — `preload_has_one`

**Files:** `crates/iron-orm/src/associations.rs`,
`crates/iron-orm/src/tests/associations.rs`.

**API:** `Database::preload_has_one::<Child>(foreign_key, &parent_ids) ->
Result<BTreeMap<i64, Child>>`, keyed by the parent id and ordered like
`preload`'s map. One query. A parent with no child is absent.

**Tests:** a counting adapter proves one query for three parents; duplicate
foreign keys keep the first, as `has_one` does; a stale id is absent; no ids
means no query. The same answers on memory and SQLite.

**Done:** N+1 is gone for `has_one`, with the query count asserted.

### O9 — `remove_index`

**Files:** `crates/iron-orm/src/migrations.rs`; each adapter's schema path;
`crates/iron-orm/src/tests/migrations.rs`.

**API:** `Schema::remove_index(table, columns)`. It removes the recorded index
and, on SQLite/PostgreSQL/MySQL, drops the real index by its generated name. A
missing index is an error that names it.

**Tests:** add then remove on memory, file and SQLite; the schema no longer lists
it; a unique index that is removed no longer rejects a duplicate; rollback of a
migration that removed an index puts it back.

**Done:** every `add_index` has a `remove_index`.

### O10 — The Axum example and the docs

**Files:** new `examples/orm-axum/`; `README.md`; workspace members.

**Example:** a plain `axum` app with one route that lists posts through
`iron_orm::Database` + `Post::query`. No `iron` dependency. The test uses
`tower::ServiceExt::oneshot`, so no socket.

**Docs:** the `iron-orm` README states the limits and the derive path option.

**Done:** `cargo test -p orm-axum` passes; `cargo tree -p orm-axum` has no
`iron` package.

## Exit test

```bash
cargo test -p iron-foundation -p iron-orm
cargo test -p iron-orm --no-default-features
cargo test -p iron-framework
cargo test -p orm-axum
cargo run -p rust-anything -- prove .
```

Plus the gate in `specs/README.md`. The count moves up; no existing assertion is
edited.

## Risks and open edges

- **`Query` gains a public field.** A full struct literal in a downstream
  adapter breaks. At 0.1 that is allowed with an `UPGRADING.md` entry; the
  alternative is a private field and a constructor, which is a larger break.
- **`update_all` changes a public trait.** Give `Adapter::update_where` a
  default implementation so a third-party adapter still compiles. The SQL
  override is an optimization with a counting test.
- **`FIELDS` is inferred, not declared.** A custom type maps to `Json`; the
  admin renders a textarea. A `Field` override can fix the widget. A wrong type
  is a display bug, not a data bug, because the adapter still uses serde.
- **`find_each` ignores order.** That is Rails' behaviour; Iron documents it.
- **`remove_index` needs the generated name.** Reuse the name rule in
  `add_index`; do not invent a second one.
- **The `iron` package name is taken on crates.io.** `iron-foundation` and
  `iron-derive` are free; `iron-orm`, `iron-view` and `iron-admin` are free.
  The code can keep `iron` in the workspace; a publish needs a new name (D7).
