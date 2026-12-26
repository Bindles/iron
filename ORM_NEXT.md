# ORM_NEXT

Research report and roadmap for the next iron ORM: faster, lighter and more
stable on the wider Axum ecosystem.

Date: 2026-12-12; baseline refreshed 2026-12-14 (UTC). Status: research, with
one new diagnostic benchmark. This is not a claim that the work below is done.
The tax measurements below are the pre-pass baseline; the schema/statement
caches, bounded pools and typed-row SQLite path that later landed are recorded
in `benchmarks/results/2026-12-13-network-orm.md` and
`benchmarks/results/2026-12-13-orm-typed-row.md`. The remaining sections below
keep the original analysis and targets.

The starting point was the completed parity pass: **81.5 capability**, **295.7
performance**, **167.2 total** against ActiveRecord 8.1.4.1. The current pass,
after `Model::initialize_new`, optimistic locking, the connection-pool credit
and the A2-11 constraints/callbacks slice (validation contexts, scoped
uniqueness, `after_commit`/`after_rollback`), reports **86.8 capability** and
**170.3 total**. That result is real on the expanded matrix, but it is
measured on SQLite. It is not evidence for PostgreSQL or MySQL, and it does
not make iron the fastest ORM in Rust.

The thesis of this report is simple: the next large gains are not in more
features or clever SQL. They are in removing four structural taxes:

1. Every row crossed the adapter boundary as a `serde_json::Value`.
2. PostgreSQL and MySQL asked the catalogue for the schema on every read and
   most writes.
3. PostgreSQL and MySQL had no prepared-statement cache and no pool.
4. PostgreSQL and MySQL "transactions" copied every table instead of using
   `BEGIN`/`COMMIT`.

(These four are the pre-pass baseline this research targeted. The schema and
statement caches, bounded pools and typed-row SQLite path have since landed; see
`benchmarks/results/2026-12-13-network-orm.md` and
`benchmarks/results/2026-12-13-orm-typed-row.md`.)

Fix those four, split the ORM out of the web framework, and iron can compete on
speed, weight and stability at the same time. Leave them, and micro-optimising
the SQL builder will not matter.

## Contents

- [0. Executive summary](#0-executive-summary)
- [1. Where iron stands today](#1-where-iron-stands-today)
- [2. The seven taxes, with evidence](#2-the-seven-taxes-with-evidence)
- [3. State of the art](#3-state-of-the-art)
- [4. Target architecture](#4-target-architecture)
- [5. Roadmap](#5-roadmap)
- [6. Experiments and acceptance criteria](#6-experiments-and-acceptance-criteria)
- [7. Stability program](#7-stability-program)
- [8. Lightweight program](#8-lightweight-program)
- [9. Axum integration](#9-axum-integration)
- [10. Risks and non-goals](#10-risks-and-non-goals)
- [11. Decision log](#11-decision-log)
- [12. Sources](#12-sources)
- [Appendix A — the measured baseline](#appendix-a--the-measured-baseline)
- [Appendix B — scorecard categories](#appendix-b--scorecard-categories)
- [Appendix C — reproduce the row cost](#appendix-c--reproduce-the-row-cost)

---

## 0. Executive summary

### What is already good

- **SQLite batch writes.** `insert_all` is 11.2x Rails, `upsert_all` 8.6x,
  native transactions 9.7x. The multi-row + savepoint design is sound.
- **Read paths on SQLite.** `where_limit` 3.0x, `pluck` 3.2x, `find_each`
  2.4x, `preload` 5.8x.
- **Safety.** Values are bound on every SQL adapter. Identifiers are quoted.
  Bulk writes reject mixed columns. SQLite has a schema cache and a prepared
  statement cache.
- **Surface.** The capability matrix covers 105 items, with 85 full, 5
  partial and 15 missing. The conformance suite is broad.

### The four structural problems

| Problem | Where it is | What it costs |
|---|---|---|
| JSON row boundary | `adapter.rs`; `postgres/mod.rs::decode_row`; `mysql/mod.rs::decode_row`; `sqlite/rows.rs::row_from_sql` | 66 allocations and 2.7 KB per point read; about 8x slower than raw typed decode |
| Catalogue query per read and most writes | `postgres/rows.rs` and `mysql/rows.rs`: `table_exists` + `schema_of` in `find`, `select`, `count`; `schema_of` only in `insert`, `update` | Two extra round trips on a read, one on a write; this often dominates local latency |
| No network statement cache or pool | one `Client`, one `Mutex<Conn>`, one `Arc<Mutex<Connection>>` | Every PostgreSQL/MySQL statement is parsed again; one slow query blocks every request |
| Snapshot transactions | `transaction.rs::snapshot` selects every row of every table | Write transactions are O(database), not O(change); memory can explode |

Two more taxes make the picture worse:

- **Per-row bulk writes on PostgreSQL and MySQL.** No override of
  `Adapter::insert_many` was found, so they use the default loop of one
  `insert` per row; each insert again asks for the schema. `upsert_many` also
  has no override; the trait default finds, then updates or inserts.
- **The ORM is not separable.** `iron` depends on Axum, Tower, Brotli, Flate2
  and every default driver. A build with no SQL driver still has 66 crates. A
  SQLite build has 75; PostgreSQL 103; MySQL 132; the default 168. The ORM
  cannot be "lightweight for Axum" while it lives inside that default.

### What the row-boundary measurement says

A release-mode, in-memory, one-row, eight-column benchmark
(`crates/iron/examples/orm_row_cost.rs`), one representative run. Throughput
varies by roughly 10–15%; the allocation counts are stable.

| Path | ops/s | allocations/op | bytes/op |
|---|---:|---:|---:|
| `Post::find` (ORM end-to-end; SQL, schema, dispatch) | 200k–205k | 66 | 2,708 |
| raw SQLite, typed decode | 1.5M–1.7M | 4 | 75 |
| raw SQLite, build JSON + decode | 480k–500k | 30 | 1,597 |

The ORM path is **about 8x slower** than raw typed decoding. Building JSON
alone costs about **3.2x**; the remaining ORM layer (SQL construction, schema
lookup, dispatch) costs another **2.4x** over raw JSON. The file-backed
`find_by_id` benchmark is slower still: 36,776 ops/s, because each file
operation leaves the reactor for the blocking pool.

This is the strongest single argument for a typed row path. It is also a
warning: a faster SQL builder cannot recover an 8x decode gap.

### What "best" should mean

Not "the most features". Four measurable claims:

1. **Fastest point read and write** on a published, reproducible Axum +
   PostgreSQL/SQLite benchmark, including p99 under load.
2. **Lightest** ORM-only binary and dependency tree: under 2.5 MB and under 40
   crates for SQLite, under 70 for PostgreSQL.
3. **Most stable** under cancellation, pool exhaustion, network faults and
   schema drift: zero leaked connections in a 24-hour soak and in cancellation
   fuzzing.
4. **Best Axum integration**: `Db` state, explicit transactions, deadlines,
   graceful shutdown, read replicas and observability without a framework
   wrapper.

A credible "best ever" claim needs a public harness that runs Diesel, sqlx,
SeaORM and Toasty on the same schema and machine. Without it, "best" is a
marketing sentence. Add the harness in Phase 0 and publish the command.

---

## 1. Where iron stands today

### 1.1 Scorecard

| Part | Weight | Score |
|---|---:|---:|
| Capability | 60% | 86.8 / 100 (target 80) |
| Performance (geometric mean) | 40% | 295.7 / 100 |
| **Total** | **100%** | **170.3 / 100** |

The performance score is SQLite-only. PostgreSQL and MySQL have contract tests
that are ignored by default; they have no benchmark result. Any claim that iron
is fast on the "broader Axum ecosystem" is currently unproven for the two
network databases. Everything in the network sections below is code inference
until Phase 0 records a live baseline.

### 1.2 Measured throughput (SQLite, release, one machine)

Selected scenarios from `conformance/orm/iron.json`:

| Scenario | iron ops/s | Rails ops/s | Ratio |
|---|---:|---:|---:|
| `find_by_id` | 36,776 | 16,499 | 2.20x |
| `where_limit` | 16,037 | 5,182 | 3.10x |
| `count` | 6,953 | 4,650 | 1.50x |
| `pluck` | 13,614 | 4,179 | 3.30x |
| `find_each` | 814,056 | 325,849 | 2.50x |
| `insert` | 1,916 | 1,831 | 1.00x |
| `update` | 2,061 | 2,431 | 0.80x |
| `transaction_insert` | 27,456 | 2,841 | 9.70x |
| `bulk_insert` | 112,442 | 10,051 | 11.20x |
| `upsert_all` | 81,787 | 9,476 | 8.60x |
| `preload` | 5,935 | 977 | 6.10x |
| `delete_all` | 628,903 | 772,314 | 0.80x |

The weak spots are not mysterious:

- `update` is 0.80x. The scenario uses `Tracked`, iron's dirty-aware path, so
  it writes only changed columns, as Rails does; a plain `Model::save` still
  serialises the whole model and sends every column.
  A December 12 pass cut the local full-row `update` median from 614 ms to
  528 ms for 1,000 saves (three release runs) by caching the `UPDATE` and
  dropping `RETURNING *`. The tracked path measured 485 ms in this run; the
  remaining gap is the per-save change diff and the SQLite write.
- `insert` is at parity, not ahead. A single-row insert still pays the JSON
  serialisation, the schema cache lookup and the write lock.
- `delete_all` is 0.80x. Both sides run one `DELETE`; the difference is small
  and not structural.

### 1.3 Footprint

Measured on this Windows x86_64 machine, release profile, `cargo tree -p iron-framework
-e normal` unique crate names:

| Feature set | Crates |
|---|---:|
| no default features | 66 |
| SQLite only | 75 |
| PostgreSQL only | 103 |
| MySQL only | 132 |
| default (all three + auth) | 168 |

`Cargo.lock` has 290 package names. The `orm_bench` example binary is **4.2 MB**.
That is not a lightweight library; it is a web framework with an ORM inside.

### 1.4 The current hot path

A point read with `Model::find`:

1. `QueryBuilder::first` builds a `Query` and a `SELECT` string.
2. `Database::adapter()` dispatches through `Arc<dyn Adapter>`.
3. PostgreSQL/MySQL call `table_exists` and `schema_of` (two catalogue queries).
4. The adapter executes the statement re-parsed (no statement cache).
5. The row is decoded column by column into a `serde_json::Map`, with a
   `String` key for every column.
6. `Model::from_row` deserialises that map into the model, allocating again.
7. `from_row_loaded` runs `after_find` and `after_initialize`.

A write with `Model::save`:

1. `callbacks::save` takes the global write mutex.
2. It runs `before_save`/`before_create` or `before_update`.
3. `to_row` serialises every field to JSON.
4. `Adapter::insert`/`update` asks for the schema again on PostgreSQL/MySQL.
5. SQLite binds every JSON value and writes; PostgreSQL/MySQL coerce and bind.
6. The stored row is returned, re-decoded into JSON, and the model takes the
   id/timestamps.

A transaction on PostgreSQL/MySQL:

1. `Database::transaction` sees `supports_transactions() == false`.
2. `snapshot()` calls `tables()`.
3. For every table it calls `schema()`, `select()` (every row) and `indexes()`.
4. The work runs.
5. On error, `restore()` drops and rebuilds every table, reinserting every row.

This is exact, but it cannot be the transaction model for a network database.

---

## 2. The seven taxes, with evidence

### Tax 1: the JSON row boundary

`Adapter` returns `Vec<JsonMap<String, Json>>`. `decode_row` in PostgreSQL and
MySQL builds a map keyed by owned column names. SQLite does the same in
`row_from_sql`. The model derive then deserialises the map.

Cost measured above: 66 allocations and 2.7 KB per point read. The largest
components are:

- one `String` key per column in the map;
- one `String` per text column;
- the `serde_json::Value` enum for every value;
- the model's own `String`s after `from_value`.

The LLVM optimiser cannot remove these because the map is a public boundary
between the adapter and the model. Even if the eventual field is `&str`, the
intermediate `Value` forces an owned string.

This is the first thing to fix. It is also the hardest, because it changes the
adapter contract.

### Tax 2: catalogue queries on every read and most writes

`postgres/rows.rs::find` does:

```rust
if !table_exists(client, table).await? { return Ok(None); }
let Some(schema) = schema_of(client, table).await? else { return Ok(None); };
```

`select` and `count` do both; `insert` and `update` call only `schema_of`.
`schema_of` is a join over `information_schema.columns` and
`table_constraints`. On a local server that is two extra round trips for a read
and one for a write; over a network it can be most of a query's latency.

MySQL is the same shape. There is no schema cache in either adapter.

Iron already proved the fix in SQLite: `SchemaCache` reads `PRAGMA table_info`
once, verifies `PRAGMA schema_version` for file databases, and clears the cache
on DDL. Port that design to PostgreSQL/MySQL.

### Tax 3: no prepared-statement cache

PostgreSQL calls `client.query(&sql, ...)` with a fresh SQL string. The
`tokio-postgres` documentation says a statement may be prepared once and
executed repeatedly; this code never does that. Every query is parsed and
planned again. `deadpool-postgres` exists precisely to add a statement cache.

MySQL calls `conn.exec(&sql, params)`. That is the text protocol, not a
server-side prepared statement. `mysql_async` has a `stmt_cache_size` option
and a prepared-statement path; the adapter does not use either.

SQLite is ahead: `prepare_cached` is used for finds and projections.

Prepared statements are the largest single library-level lever in the published
evidence: Diesel's CI measured over 10% and up to 2–3x for SQLite; sqlx caches
100 named statements per connection; PgBouncer 1.21 added named statement
support specifically because the gain is large.

### Tax 4: one connection, no pool

- `PostgresAdapter` holds one `tokio_postgres::Client`.
- `MysqlAdapter` holds one `Conn` behind a `tokio::sync::Mutex`.
- `SqliteAdapter` holds one `Arc<Mutex<Connection>>`.

Consequences:

- A slow query blocks every request on that adapter.
- A request cannot run two queries in parallel on the same `Database`.
- There is no acquire queue, no pool wait metric, no network per-connection
  statement cache, and no way to size concurrency to the database.
- MySQL's mutex serialises even reads.
- SQLite is one writer *and* one reader; WAL supports many readers.

The fix is not "add a bigger mutex". It is a pool with a lease, a bounded
acquire, and a transaction that pins one lease.

### Tax 5: snapshot transactions on network databases

`Database::transaction` supports two protocols:

- native `BEGIN`/`COMMIT`/`SAVEPOINT` when the adapter says it supports them
  (SQLite does);
- a full-database snapshot when it does not (PostgreSQL and MySQL).

The snapshot copies every table, every schema and every index into JSON, then
rebuilds everything on failure. For a 10 GB database this is not a transaction;
it is a backup. It also cannot see writes from another process, so it gives a
false sense of isolation.

PostgreSQL and MySQL must use native transactions. The driver APIs support
them; the adapter seam does not expose them yet.

### Tax 6: per-row bulk writes on PostgreSQL and MySQL

`Adapter::insert_many` defaults to:

```rust
for row in rows {
    self.insert(table, row).await?;
}
```

No override of this method was found for PostgreSQL or MySQL. Every row is one
statement, one schema lookup and one round trip. `upsert_many` has no override
either; it uses the find-then-insert/update default. SQLite does override
`insert_many` with multi-row `INSERT` chunks inside a savepoint; that is why its
bulk numbers are strong.

For a 10,000-row import on PostgreSQL this is 10,000 statements instead of one
(or ten chunks). The fix is a multi-row `INSERT ... VALUES (...), (...)` with a
65535-parameter budget, `ON CONFLICT` for upserts, and a separate `COPY` API for
large loads.

### Tax 7: full-row updates and framework coupling

`callbacks::save` calls `model.to_row()` and sends every column on update. The
model has no way to know which fields changed; Rust fields have no setters.
`Tracked<M>` records changes against a baseline and has an `update_columns`
path. The fast path exists, but the default and the benchmark do not use it.

The second half of this tax is packaging: the ORM is a module inside `iron`,
whose default features include Axum, Tower, Brotli, Flate2, all three drivers
and auth. A user who wants only an Axum ORM cannot opt out of the web
framework without forking or vendoring.

---

## 3. State of the art

The numbers in this table are **reported** by the cited projects or independent
posts; they are not from one harness and cannot be ranked directly. Treat them
as orientation, not proof.

| Library | Model | Row decode | Pool / statements | Reported footprint | Reported single-row latency | Notes |
|---|---|---|---|---|---|---|
| **Diesel 2.4** | compile-time DSL checked against `schema.rs` | by index | r2d2/bb8/deadpool; libpq cache; updates may be uncached | 1.0 MB, 44 crates + libpq | ~50 µs | Sync; `diesel-async` adds async; compile cost grows with schema |
| **sqlx 0.9** | runtime query + optional compile-time `query!` | name lookup; index unchecked | own pool; 100 named statements per connection | 3.2 MB, 127 crates | ~47 µs | No ORM; excellent driver; compile-time checks cost ~88 ms/query |
| **SeaORM 2.0** | runtime entity + SeaQuery | model/`Value` mapping over sqlx | sqlx pool | 5.5 MB, 173 crates | ~104 µs | Stable Jul 2026; entity graph; heavier decode |
| **Toasty 0.11/0.12** | generated statements over an application schema; query engine rewrites | engine-mediated | own pool (per docs) | 402 KiB crate, 23K SLoC | no public benchmark found | Tokio project; SQL + DynamoDB; new, not proven |
| **cornucopia 1.0** | SQL-first codegen checked against a live DB | by index | deadpool/bb8; prepares | small, rust-postgres stack | close to raw `tokio-postgres` | No ORM; compile step outside cargo |
| **iron (today)** | runtime query builder | JSON map, then serde | one connection; no network cache | 4.2 MB, 168 crates default | 30.5k/s = 32.7 µs on file SQLite | Feature-rich; network paths unbenchmarked |

### What the evidence actually shows

1. **Round trips beat abstractions.** Prepared statements, no checkout health
   check and one `BEGIN` per transaction move throughput more than the choice
   between query builders. One 2026 PostgreSQL test found turning off the
   pool's checkout probe was worth 8–25%, more than the gap between sqlx,
   Diesel and SeaORM.
2. **Row mapping is the ORM tax.** SeaORM's ~104 µs versus diesel-async's ~41 µs
   on a one-row select is mostly the entity/`Value` layer, not the network.
   The same pattern appears in sqlx issue #2007: 9.4 s raw, 13.0 s mapped,
   29.2–29.8 s through sqlx's dynamic mapping on a large result.
3. **Prepared statements matter, especially on SQLite.** Diesel's CI measured
   >10% and up to 2–3x for SQLite. sqlx caps its per-connection cache at 100
   named statements. PgBouncer added protocol-level named statement tracking in
   1.21 (reported 15–250% in synthetic tests).
4. **Batching is not a helper, it is the default.** Multi-row `INSERT`, chunked
   under the parameter limit, and `COPY` for bulk load. PostgreSQL `COPY` is
   documented as faster than batched inserts; one benchmark reports 575k
   rows/s versus 80k for multi-row and 1.5k for one insert per transaction.
5. **Tail latency is a cancellation and pool problem.** Axum drops a handler
   future when the client disconnects. sqlx had a 2026 bug where cancelling
   `Pool::begin()` could return a connection with an open transaction; the pool
   then served poisoned sessions. A client timeout does not stop the server
   query; server-side `statement_timeout` is mandatory.
6. **Footprint separates libraries more than build time.** Diesel is 1.0 MB /
   44 crates; SeaORM is 5.5 MB / 173. A user choosing an ORM for an Axum
   service feels the dependency tree and the binary, not only the compile.
7. **Compile-time SQL checking is a feature, not a default.** It costs about
   88 ms per query and requires a live database or an offline cache. Make it
   opt-in.
8. **TechEmpower is not ORM evidence.** The fastest Axum entries use
   prepared-at-connect statements, one connection per thread, no TLS and
   shared-nothing runtimes. The idiomatic Axum + sqlx entry is much slower.
   Benchmark the ORM, not the marketing.

### Marketing filter

- Vendor benchmarks with one thread and an unnamed database are not evidence.
- Tables with ±20% error bars cannot support a 10–20% claim.
- "Zero overhead" claims need allocation counts and a reproducible harness.
- A faster SQL builder cannot fix a 3.4x row-mapping gap.
- A pool with more connections is not faster once the database is saturated;
  HikariCP's classic example cut 2,048 connections to 96 and response time from
  ~100 ms to ~2 ms.

---

## 4. Target architecture

```
Axum handler
  │
  ├─ Ctx { request_id, tenant, deadline }
  │
  ├─ Db (Clone) ──────────────┐
  │     ├─ Pool<Primary>      │  bounded, cancellable acquire
  │     └─ Pool<Read>         │  optional replica
  │            │
  │            └─ Lease ── Conn
  │                       ├─ statement LRU (per connection)
  │                       ├─ transaction depth / savepoints
  │                       └─ Driver (PG / MySQL / SQLite)
  │
  └─ Query<T> (AST) ── Compiler (dialect, cache key) ── TypedRow<T>
```

The important boundaries:

- **`Db` is a pool, not a connection.** Cloning it clones pool handles.
- **A lease is explicit.** A query checks out a connection for the duration of
  one operation; a transaction holds one lease for the whole closure.
- **The SQL compiler is separate from the driver.** It takes an AST, a dialect
  and a parameter list; it returns SQL and a cache key. The plan cache is keyed
  by the AST shape, not by a formatted string.
- **Rows are typed.** The driver decodes into a `Row`; the derived `FromRow`
  reads by index; `serde_json` is only used for a `Json` column or the dynamic
  memory/file adapters.
- **JSON stays at the edges.** Export/import, dynamic queries and the in-memory
  test adapter can keep JSON. The hot SQL path should not.

### 4.1 Typed values and rows

Introduce a small value type instead of `serde_json::Value` on the SQL path:

```rust
enum Value {
    Null,
    Bool(bool),
    I64(i64),
    F64(f64),
    Text(String),
    Bytes(Vec<u8>),
    Json(serde_json::Value), // only for a JSON column
}
```

Introduce a row trait:

```rust
trait Row {
    fn len(&self) -> usize;
    fn get<T: Decode>(&self, index: usize) -> Result<T>;
}
```

The derive emits:

```rust
impl FromRow for Post {
    fn from_row(row: &impl Row) -> Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            title: row.get(1)?,
            // ...
        })
    }
}
```

Rules:

- Always `SELECT` explicit columns in `COLUMNS` order.
- Decode by index, not by name; resolve names once per statement, not per row.
- Borrow text when the driver allows it (`&str`), with an owned fallback.
- Never build a map for a single model.
- Keep `Model::from_row(Json)` for dynamic/manual adapters and tests.

### 4.2 Schema cache

- One `Arc<SchemaCache>` per `Database`, not per operation.
- `HashMap<String, Arc<TableSchema>>`, plus a generation counter.
- Fill on first use; clear on `ensure_table`, `drop_table`, `create_index`,
  `drop_index` and a migration.
- `Database::refresh_schema()` for external DDL.
- Optional `schema_ttl` for development; no per-query catalogue read.
- On a cache miss, fetch once; if the table is absent, cache the absence for a
  short time only.

This removes two round trips from every PostgreSQL/MySQL operation. It is the
cheapest large win in the report.

### 4.3 Statement cache

- Per connection, LRU, default capacity 128 (PostgreSQL/MySQL) and the existing
  `prepare_cached` for SQLite.
- Key: SQL text plus parameter type signature.
- Prepare once; execute with the prepared handle. Do not `PREPARE` on every
  query.
- Cache writes and updates too. One 2026 comparison found diesel-async lost
  20–25% on writes because its updates were marked uncached.
- Off switch for PgBouncer/Supavisor/Neon transaction pooling and serverless
  HTTP drivers.
- Never cache DDL, `BEGIN`, `COMMIT` or `SET`.

### 4.4 Pools

Use driver-native pools rather than writing one:

- **PostgreSQL:** `deadpool-postgres` gives a pool, a per-connection statement
  cache, recycling policies and pool metrics.
- **MySQL:** `mysql_async::Pool` already exists; set `stmt_cache_size` and use a
  pooled connection. The current `Mutex<Conn>` disappears.
- **SQLite:** one writer connection plus N reader connections on WAL. Use
  `BEGIN IMMEDIATE` for write transactions and a bounded writer queue. Reads do
  not wait for the writer.

Defaults to defend, not to hide:

- `max_connections`: start at 8–16 per process, and keep
  `replicas × pool + admin < server max_connections`.
- `acquire_timeout`: 1 s, shorter than the request deadline.
- `max_lifetime`: 20–30 min with jitter, below NAT/idle timeouts.
- `idle_timeout`: 5 min.
- Health check: measured choice; a checkout probe costs a round trip and can
  drop a connection on cancellation. Prefer keepalive + short lifetime if the
  probe is not worth it.
- Expose `size`, `idle`, `in_use`, `wait_time`, `timeouts`, `use_time`.

#### 4.4.1 Transport security

The current PostgreSQL adapter uses `NoTls`; the MySQL driver is compiled without
a TLS feature. That is a production blocker for a network ORM, not an optional
extra.

- Use rustls for PostgreSQL and MySQL, with certificate verification on by
  default.
- Refuse plaintext for a non-local host unless the caller explicitly opts in
  for a test.
- Test against a TLS server and test a bad certificate path.
- Document pooler and serverless transport differences (PgBouncer, Supavisor,
  Neon, RDS Proxy).

### 4.5 Native transactions

For PostgreSQL/MySQL:

- `supports_transactions() == true`.
- `begin_transaction` checks out a lease, runs `BEGIN`, and returns a
  transaction-bound handle.
- Nested calls use `SAVEPOINT`.
- Commit/rollback run on the same lease; on an uncertain protocol state, close
  the connection instead of returning it to the pool.
- The closure receives a `Database` whose adapter is bound to the lease.
- A failed commit rolls back; a cancelled future has a drop guard that closes
  or recovers the connection.

Keep the snapshot path for memory/file only. It is exact and useful for tests;
it is not a network transaction.

### 4.6 SQLite

SQLite is the local/edge path and deserves its own design:

- WAL mode. Keep `synchronous=FULL` as the default; `synchronous=NORMAL` is an
  explicit opt-in that keeps integrity but can lose the last committed
  transactions on power loss. Do not present it as free performance.
- `busy_timeout` 5 s.
- `BEGIN IMMEDIATE` for writes so lock contention fails at the start, not at
  commit.
- One writer, many readers; readers use their own connections.
- Keep `prepare_cached` and the schema cache; add a plan cache keyed by AST.
- Batch writes in one transaction; keep the current multi-row chunks.
- Expose `synchronous`, `mmap_size`, `page_size`, `cache_size` as explicit
  options, not silent defaults.

### 4.7 Crate split and features

Target shape:

```
iron-orm-core      Value, Row, Query AST, Error, traits; no Axum, no auth
iron-orm           Model derive, Database, SQLite/Postgres/MySQL features
iron-orm-axum      Db/Tx extractors, deadline, graceful shutdown
iron              existing framework; re-exports the ORM
```

Features:

```toml
default = []
sqlite = ["rusqlite"]
postgres = ["deadpool-postgres", "tokio-postgres"]
mysql = ["mysql_async"]
json = ["serde_json"]       # memory/file/dynamic adapters
axum = ["dep:axum"]
checked = ["..."]           # optional compile-time SQL checking
```

An Axum app selects one driver. A test app can use `json` only. The ORM core
must not depend on the web framework.

**Migration path.** Keep `iron::orm` as a re-export of `iron_orm`, and keep
`iron::Model` and `iron::orm::Database` working. The derive stays in
`iron-derive`, shared by both crates. Publish `iron-orm` at the same version as
`iron`; `iron` enables it by default during the transition. Add
`iron-orm-axum` as an optional crate, then let applications depend on
`iron-orm` directly. No model struct or table changes.

### 4.8 Axum layer

```rust
#[derive(Clone)]
pub struct Db(pub iron_orm::Database);

impl FromRequestParts<AppState> for Db { /* clone the pool */ }

let app = Router::new()
    .route("/posts/{id}", get(show))
    .with_state(state)
    .layer(TimeoutLayer::new(Duration::from_secs(10)));
```

Rules:

- `Db` is cheap to clone and holds pools, not connections.
- `Db::tx(|tx| async { ... })` opens a transaction at the service boundary and
  commits before returning. Do not auto-commit on a 3xx response or a 200 with
  an error body.
- `Ctx` carries the deadline; every query clamps `statement_timeout` to it.
- A write that must survive a client disconnect runs in a tracked task with an
  idempotency key.
- Graceful shutdown: readiness false → drain Axum → close TaskTracker → close
  pools, each with a deadline.
- Read replicas: `Db::read()`/`Db::write()` at the repository boundary; never
  parse SQL to decide. Pin the primary after a write for read-your-writes.
- Multi-tenant: `SET LOCAL app.tenant_id` inside the transaction; never a
  session-level `SET` on a pooled connection.
- Observability: OTel `db.client.connection.wait_time`, pool counts, query
  latency, SQLSTATE; slow-query log.

---

## 5. Roadmap

Estimates assume one experienced Rust engineer, part-time review, and the
existing conformance suite as the safety net. They are estimates, not promises.

### Phase 0 — instrument the truth (1–2 weeks)

**Work**

- Add `orm_row_cost` to CI as a non-gating diagnostic; record ops/s,
  allocations and bytes.
- Add a query counter: a test PostgreSQL/MySQL adapter wrapper that counts
  catalogue queries; assert zero per operation after warm-up.
- Add p50/p95/p99 to the ORM benchmark; keep the existing geometric mean.
- Add `cargo tree`, binary-size and `cargo bloat` gates.
- Add a `pg_stat_statements` check to the live contract tests.
- Run the ignored PostgreSQL/MySQL contract tests in CI with service
  containers.
- Record a live PostgreSQL/MySQL baseline for `find`, `insert`, `update`,
  `insert_all` and a failed transaction; publish the raw report in
  `conformance/orm`.

**Exit gate**

The baseline is checked in, and a reviewer can reproduce every number in this
report with one command per line.

### Phase 1 — remove the network taxes (3–5 weeks)

**Work**

- PostgreSQL/MySQL schema cache, invalidated on DDL; no catalogue query on
  the hot path after warm-up.
- PostgreSQL statement cache (deadpool or an LRU over `prepare`); MySQL prepared
  statements + `stmt_cache_size`.
- Native `BEGIN`/`COMMIT`/`SAVEPOINT` for PostgreSQL/MySQL; snapshot only for
  memory/file.
- Multi-row `insert_all`/`upsert_all` for PostgreSQL/MySQL; chunk under the
  parameter limit.
- Switch MySQL to `mysql_async::Pool`; switch PostgreSQL to
  `deadpool-postgres`.
- Add rustls for PostgreSQL and MySQL with certificate verification and
  negative TLS tests.
- Keep SQLite's current native path; do not regress it.

**Expected impact**

- PostgreSQL/MySQL point reads: 2–3x fewer round trips, before decode.
- Writes: 10–30% from prepared statements; more on wide rows.
- Bulk writes: 10x+ from multi-row statements.
- Transactions: O(change) instead of O(database); memory stops scaling with the
  data set.

**Exit gate**

- The PostgreSQL/MySQL contract suites pass against live servers.
- TLS tests pass against a server with a valid certificate and fail with a bad
  one.
- A `find` after warm-up issues exactly one data query.
- A 10,000-row `insert_all` is a bounded number of statements (≤ 10 chunks).
- A failed transaction rolls back without copying a table.

### Phase 2 — typed fast path (4–6 weeks)

**Work**

- Add `Value`/`Row`/`FromRow`/`Param`.
- Derive `FromRow`; generate index-based decoders in `COLUMNS` order.
- Move `find`, `first`, `all`, `pluck_many` and association loads to the typed
  path.
- Add `query_as`/`query_one` for raw SQL with typed rows.
- Keep JSON for JSON columns, memory/file and dynamic escape hatches.
- Remove `serde_json` from the SQL hot path; make it optional.
- Add an allocation gate: ≤ 20 allocations per point read, ≤ 5 per scalar.

**Expected impact**

- Point reads: 3–5x (raw typed is about 8x faster than the current JSON path).
- Wide reads: larger, because every text field currently allocates twice.
- Memory: less garbage per request, lower RSS.

**Exit gate**

- `orm_row_cost` shows at least 3x over the current JSON path.
- All adapters return the same values; the conformance suite and doctests pass.
- A borrowed text model (or a documented owned fallback) is tested.

### Phase 3 — pool, Axum, stability (3–4 weeks)

**Work**

- Add `iron-orm-axum` with `Db`, `Tx`, deadline and graceful shutdown.
- Add pool metrics and OpenTelemetry spans.
- Add server-side timeouts (`statement_timeout`, `lock_timeout`,
  `idle_in_transaction_session_timeout`) at connection setup.
- Add cancellation tests at every await in acquire/begin/query/commit.
- Add retry classification for `40001`/`40P01`/connection errors; whole
  transaction, jitter, budget, idempotency key.
- Add SQLite writer/readers and `BEGIN IMMEDIATE`.
- Split the crate and features; measure the footprint.

**Expected impact**

- Concurrency: independent requests stop queueing behind one connection.
- Tail latency: pool wait and server timeouts become bounded.
- Weight: ORM-only builds drop from 168 crates to the target range.

**Exit gate**

- 24-hour soak at 80% pool utilisation: zero pool leaks, flat RSS.
- 10,000 cancellation iterations at each await: zero open transactions returned
  to the pool.
- p99 acquire wait ≤ 10 ms at the target load.
- Axum example runs with `Db`, `Tx`, timeout and graceful shutdown.

### Phase 4 — advanced and ecosystem (ongoing)

- PostgreSQL `COPY` (binary/CSV) and `COPY FROM STDIN` for bulk loads.
- Pipelining for independent statements (opt-in; not behind PgBouncer).
- Streaming rows/cursors inside a transaction.
- Read replicas and lag-aware routing.
- Multi-tenant RLS with `SET LOCAL`; dedicated pools for schema-per-tenant.
- Optional compile-time checked queries with an offline `.sqlx`-style cache.
- Turso/libSQL and PGlite/WASM backends as separate features.
- Public comparative benchmark against Diesel, sqlx, SeaORM and Toasty.

---

## 6. Experiments and acceptance criteria

### Experiment 1 — row boundary (already measured)

Run:

```bash
cargo run --release -p iron-framework --example orm_row_cost
```

Current result: about 200k ops/s, 66 allocations, 2.7 KB per ORM find; raw typed
about 1.5–1.7M ops/s, 4 allocations, 75 B. Gate for the typed path: at least 3x
the current path, ≤ 20 allocations per point read.

### Experiment 2 — catalogue query count

Wrap the PostgreSQL/MySQL adapter in a test proxy that counts SQL statements.
Warm up, then run one `find`, one `all`, one `count`, one `update`. Gate: one
data statement per operation, zero catalogue statements after warm-up.

### Experiment 3 — statement cache A/B

Run 20k identical `find_by_id` calls with and without the cache on a local
PostgreSQL and MySQL. Gate: at least 10% throughput, lower p99; no regression on
first execution.

### Experiment 4 — native transaction

Compare the snapshot path with native `BEGIN`/`COMMIT` on a 1M-row table. Gate:
native path completes in O(change), uses O(transaction) memory, and survives
cancellation at `BEGIN`, during the query and at `COMMIT` without leaking a
session.

### Experiment 5 — pool sizing

Use `oha` or `wrk2` at a fixed request rate against an Axum endpoint. Sweep
`max_connections` 2, 4, 8, 16, 32. Measure p50/p95/p99 and pool wait. Gate:
pick the smallest pool whose p99 wait is under 10% of hold time and whose
utilisation stays under 85%.

### Experiment 6 — bulk paths

Compare per-row, multi-row and `COPY` on 1M rows. Gate: multi-row at least 10x
per-row; `COPY` at least 2x multi-row; no unbounded memory.

### Experiment 7 — SQLite pragmas

Compare DELETE/FULL, WAL/FULL, WAL/NORMAL, WAL/OFF and `BEGIN IMMEDIATE` under
1, 4 and 16 writers. Gate: WAL/FULL at least 3x DELETE/FULL; WAL/NORMAL only as
an explicit opt-in because it can lose recently committed transactions on power
loss; zero `SQLITE_BUSY` with the chosen busy timeout.

### Experiment 8 — footprint

For each feature set, record `cargo tree` unique crates, clean build time,
binary size and idle RSS. Gate: SQLite ORM ≤ 40 crates, PostgreSQL ≤ 70, ORM
binary ≤ 2.5 MB, idle RSS ≤ 10 MB.

### Experiment 9 — cancellation chaos

Add a test server with Toxiproxy. Drop the client at every await; blackhole the
network; send RST; stall the server. Gate: zero leaked connections, zero open
transactions, and a health check that still passes.

### Experiment 10 — public comparison

Run iron, Diesel, sqlx, SeaORM and Toasty on the same schema and machine, with
the same SQL, warm-up, concurrency and durability settings. Publish hardware,
versions, commands and raw JSON. Gate: a reproducible command, not a chart.

---

## 7. Stability program

### Top failure modes to design for

| Failure | Why it happens | Design response |
|---|---|---|
| Permit leak on drop | returning a connection does unbounded I/O; a dead peer holds the slot forever | bounded release, detach on suspect sockets, permit accounting independent of I/O |
| Open transaction returned to pool | cancellation during `BEGIN` leaves the session in a transaction | claim depth before the round trip, validate transaction status, discard on doubt |
| Connection held across application awaits | HTTP/LLM call inside a transaction | acquire late, release early; transaction scope that cannot wrap arbitrary futures |
| Retry amplification | retries of lock conflicts or timeouts multiply load | classify SQLSTATE, jittered backoff, retry budget, idempotency key |
| Isolation/deadlock misclassification | `40001`/`40P01` treated as generic errors | explicit isolation, whole-transaction retry, bounded lock wait |
| Migration/schema drift | edited migration, stale metadata, old binary vs new schema | immutable migrations, checksum check, expand/contract, drift detection |
| Dual-write inconsistency | DB commit then publish, no atomicity | transactional outbox, saga/compensation, idempotent consumer |

### Iron-specific gaps to close

- No native transaction on PostgreSQL/MySQL; a snapshot can OOM.
- No pool; one slow query blocks all requests.
- No server-side timeouts; a query can run until the client gives up.
- No cancellation tests on network adapters.
- `save` and its callbacks are not atomic unless wrapped; the docs say so, but
  the API should make the safe path easy.
- Migrations are a sequence, not one transaction; a later failure leaves
  earlier operations applied.
- Schema cache exists only for SQLite.

### Test stack

- `loom` for pool permit accounting and lock-free structures.
- `turmoil` for network partitions, stalls, resets and latency.
- `proptest` for SQL builder invariants (placeholder order, bind order,
  round-trip AST).
- Differential SQL tests against SQLite/PostgreSQL/MySQL; fail on SQLSTATE
  disagreement where the contract says it should match.
- `dhat` for allocation regressions; `iai-callgrind` for deterministic
  instruction counts in CI.
- Toxiproxy for blackhole/RST; 24-hour soak at 80% pool.
- `pg_stat_activity` check for `idle in transaction` after every chaos run.

---

## 8. Lightweight program

### Current weight

- 66 crates with no driver; 75 SQLite; 103 PostgreSQL; 132 MySQL; 168 default.
- 4.2 MB benchmark binary.
- `async-trait` boxes a future for every adapter call.
- `Arc<dyn Adapter>` dispatches every operation.
- `serde_json` is a hard dependency of the hot row path.

### Target weight

| Build | Crates | Binary |
|---|---:|---:|
| ORM core + JSON/memory | ≤ 20 | ≤ 1.5 MB |
| ORM + SQLite | ≤ 40 | ≤ 2.5 MB |
| ORM + PostgreSQL | ≤ 70 | ≤ 3.0 MB |
| ORM + Axum + SQLite | ≤ 50 | ≤ 3.5 MB |

These are targets. Measure them, do not assume them.

### Techniques, in order

1. **Split the crate.** No Axum, Tower, Brotli, Flate2 or auth in
   `iron-orm-core`. One feature per driver.
2. **Remove `async-trait` from the hot path.** Use an internal `enum Backend`
   for the three drivers and `dyn` only at the user-extensible adapter edge.
   Diesel's `.into_boxed()` cut one project's compile from 5m44s to 2m45s; the
   reverse is also true, but the hot path should be monomorphic.
3. **Typed decode.** No intermediate `Value` tree; no per-column `String` key.
4. **Make `serde_json` optional.** Keep it for JSON columns and the memory/file
   adapters; the SQL typed path should not link it.
5. **Keep compile-time checks opt-in.** ~88 ms per checked query; an offline
   cache for CI.
6. **Profile flags for the app, not the library.** `strip = true`, thin LTO,
   `codegen-units = 1` for release; a `dist` profile with fat LTO and
   `panic = "abort"` if the app does not need unwinding. Do not force
   `panic = "abort"` on a library that uses `catch_unwind`.
7. **Allocator as an app feature.** `mimalloc` or `jemalloc` behind a feature;
   allocator choice is application-wide. Benchmarks show large RSS wins in some
   Axum services; measure, do not assume.
8. **CI gates.** `cargo tree` count, `cargo bloat --crates`, `cargo llvm-lines`,
   `cargo machete`, binary size, clean build time. Removing an unused dependency
   helps compile time more than binary size once LTO is on.

---

## 9. Axum integration

The ORM must be usable in a plain Axum app, not only inside iron.

### Shape

```rust
use axum::{extract::State, routing::get, Router};
use iron_orm::{Database, Model};

#[derive(Clone)]
struct AppState {
    db: Database,
}

async fn show(State(state): State<AppState>, Path(id): Path<i64>) -> Result<Json<Post>, AppError> {
    let post = Post::find(&state.db, id).await?;
    Ok(Json(post))
}

let app = Router::new()
    .route("/posts/{id}", get(show))
    .with_state(AppState { db });
```

### Rules

- **No hidden global pool.** `Db` is passed through `State` or a `FromRequestParts`
  extractor; tests can create one per test.
- **Transactions are explicit.** A `Tx` extractor is fine for convenience, but
  the happy path must call `commit()`. Do not commit on status code alone.
- **The request deadline is propagated.** `Ctx.deadline` clamps the query and
  transaction timeouts. A client timeout must not leave a server query running.
- **Writes that must survive a disconnect** run in a tracked task, not in the
  request future. Track them with `TaskTracker`; close the tracker before the
  pool.
- **Graceful shutdown has a deadline.** `axum::serve` waits for in-flight
  connections; a stuck query can hold it forever. Readiness false, drain, then
  force-close at the deadline.
- **Read replicas are a repository decision.** Do not sniff SQL. Pin the primary
  for the rest of a request after a write, or wait for replica replay.
- **Multi-tenant isolation uses `SET LOCAL`.** A session-level `SET` on a pooled
  connection leaks the tenant to the next request.
- **Pool metrics are first-class.** Expose wait time, in-use, idle, timeouts and
  discarded connections. Alert on p99 wait, not just on "pool full".
- **No N+1 by default.** A lazy relation that queries per row is a pool
  exhaustion generator. Require preload/join.

### Middleware ordering

`Router::layer` applies to routes added before it. Add the timeout layer after
the routes, or use `ServiceBuilder` on the whole router. Document the order;
this is a common Axum mistake.

---

## 10. Risks and non-goals

### Risks

- **The typed path is a large refactor.** It touches the adapter trait, the
  derive, every SQL adapter and the tests. Do it behind a feature flag and keep
  the JSON path for the memory/file adapters.
- **The pool changes cancellation semantics.** A pooled connection is not a
  local value; every await boundary becomes a possible leak. Build the chaos
  tests before the pool.
- **Driver-native pools add dependencies.** `deadpool-postgres` adds crates; the
  feature flag contains them. Measure the tree, do not assume.
- **Prepared statements can regress plans.** PostgreSQL may choose a generic
  plan; provide `prepare: false` and a per-query `EXPLAIN` escape hatch.
- **Schema caching can serve stale schemas.** External DDL is the failure mode;
  provide `refresh_schema()` and a TTL for dev.
- **NoTls is a production blocker.** A network ORM cannot ship without verified
  TLS. rustls is the default; plaintext is local-test only.
- **SQLite `NORMAL` is not durable.** It protects integrity, not the last
  committed transactions across a power loss. Keep `FULL` as the default.
- **Public benchmarks invite attacks.** Publish the harness, not only the chart.
  A fair loss is more useful than an unfair win.

### Non-goals

- Do not rewrite on sqlx by default. sqlx is 127 crates and 3.2 MB before your
  ORM; its cancellation history is still active. Use it only if the native
  driver work exceeds the maintenance budget, and only behind a feature.
- Do not build a custom pool if `deadpool-postgres` and `mysql_async::Pool`
  already meet the contract. The differentiator is the ORM, not the queue.
- Do not make compile-time checked SQL the default. It costs build time and a
  database at build time.
- Do not auto-cache query results. Invalidation is harder than the speedup.
- Do not add lazy loading. It creates N+1 and pool exhaustion.
- Do not hide SQL. Keep a typed raw escape hatch.
- Do not claim "fastest ever" without a public, reproducible harness.

---

## 11. Decision log

1. **Typed rows over JSON for the SQL hot path.** Measured ~8x gap; no
   micro-optimisation can close it.
2. **Driver-native pools over a custom pool.** Less code, better cancellation
   history, pool metrics included.
3. **Native transactions over snapshots for network databases.** Snapshot is
   O(database); native is O(change).
4. **Schema cache per database, invalidated on DDL.** Removes two catalogue
   queries per operation.
5. **Statement cache per connection, off switch for poolers.** The biggest
   library-level write win.
6. **Split `iron-orm-core` from the web framework.** The only path to a
   lightweight Axum ORM.
7. **Explicit transactions in Axum.** No status-code auto-commit; no transaction
   across external I/O.
8. **SQLite writer + readers, WAL, `BEGIN IMMEDIATE`.** One writer is a SQLite
   rule, not a design choice; readers should not wait for it.
9. **Public comparative benchmark.** The only credible route to "best".

---

## 12. Sources

### ORM landscape

- Diesel metrics and benches: <https://github.com/diesel-rs/metrics>,
  <https://bencher.dev/learn/case-study/diesel>
- Diesel compile-time discussion: <https://github.com/diesel-rs/diesel/discussions/4895>
- sqlx: <https://github.com/transact-rs/sqlx>,
  <https://docs.rs/sqlx/latest/sqlx/struct.Pool.html>
- sqlx compile-time cost: <https://github.com/transact-rs/sqlx/issues/1096>
- sqlx mapping benchmark: <https://github.com/launchbadge/sqlx/issues/2007>
- SeaORM 2.0: <https://www.sea-ql.org/blog/2026-07-27-sea-orm-2.0>,
  <https://www.sea-ql.org/SeaORM/docs/internal-design/architecture>
- Toasty: <https://tokio.rs/blog/2026-04-03-toasty-released>,
  <https://github.com/tokio-rs/toasty>,
  <https://docs.rs/toasty/latest/db/>
- cornucopia: <https://github.com/cornucopia-rs/cornucopia>
- Cross-library benchmark (single VM, reported): <https://tomcn.uk/news/2026-12-09-sqlx-vs-diesel-vs-seaorm-postgres-transactions-tested>
- Dependency/build comparison (reported): <https://www.rustfinity.com/blog/rust-orms>

### Pools, Axum and cancellation

- sqlx pool sizing and cancellation: <https://docs.rs/sqlx/latest/sqlx/struct.Pool.html>,
  <https://docs.rs/sqlx/latest/sqlx/pool/struct.PoolOptions.html>
- sqlx cancellation bugs: <https://github.com/transact-rs/sqlx/issues/4349>,
  <https://github.com/transact-rs/sqlx/issues/4393>,
  <https://github.com/transact-rs/sqlx/issues/4423>
- Transaction drop behaviour: <https://importstatic.com/rust/sqlx-transaction-drop-rollback>
- HikariCP pool sizing: <https://github.com/brettwooldridge/HikariCP/wiki/About-Pool-Sizing>
- PostgreSQL connection count: <https://wiki.postgresql.org/wiki/Number_Of_Database_Connections>
- PgBouncer features/config: <https://www.pgbouncer.org/features>,
  <https://www.pgbouncer.org/config>
- Supabase/Neon poolers: <https://supabase.com/docs/guides/database/connecting-to-postgres>,
  <https://neon.com/docs/connect/connection-pooling>
- Axum 0.8: <https://tokio.rs/blog/2025-01-01-announcing-axum-0-8-0>
- Axum/hyper cancellation: <https://github.com/hyperium/hyper/issues/2728>,
  <https://github.com/tokio-rs/axum/discussions/1094>
- OTel database metrics/spans: <https://opentelemetry.io/docs/specs/semconv/database/database-metrics>,
  <https://opentelemetry.io/docs/specs/semconv/database/database-spans>

### Protocols and databases

- PostgreSQL protocol: <https://www.postgresql.org/docs/current/protocol-overview.html>,
  <https://www.postgresql.org/docs/current/protocol-flow.html>
- PostgreSQL COPY and pipelining: <https://www.postgresql.org/docs/current/populate.html>,
  <https://www.postgresql.org/docs/current/libpq-pipeline-mode.html>
- PostgreSQL timeouts: <https://www.postgresql.org/docs/current/runtime-config-client.html>
- PostgreSQL isolation/retries: <https://www.postgresql.org/docs/current/transaction-iso.html>,
  <https://www.postgresql.org/docs/current/mvcc-serialization-failure-handling.html>
- SQLite WAL and pragmas: <https://www.sqlite.org/wal.html>,
  <https://www.sqlite.org/pragma.html>, <https://www.sqlite.org/lang_transaction.html>
- SQLite busy handling: <https://sqlite.org/c3ref/busy_timeout.html>
- MySQL prepared statements: <https://dev.mysql.com/doc/refman/en/sql-prepared-statements.html>
- mysql_async options: <https://docs.rs/mysql_async/latest/mysql_async/struct.Opts.html>
- deadpool-postgres statement cache: <https://docs.rs/deadpool-postgres/latest/deadpool_postgres>
- tokio-postgres client: <https://docs.rs/tokio-postgres/latest/tokio_postgres/struct.Client.html>

### Performance and weight

- TechEmpower critique: <https://kerkour.com/rust-techempower-benchmarks>
- SQLite WAL/synchronous measurements: <https://www.microsoft.com/en-us/research/wp-content/uploads/2021/10/apsys17-sqlite.pdf>
- Zero-copy row decoding: <https://crates.io/crates/penstock>
- Rust binary size: <https://shane-o.dev/articles/rust-binary-size>
- Compile-time monomorphisation: <https://nickb.dev/blog/the-dark-side-of-inlining-and-monomorphization>,
  <https://github.com/diesel-rs/diesel/issues/2453>
- Rust compiler speed: <https://nnethercote.github.io/2025/12/05/how-to-speed-up-the-rust-compiler-in-december-2025.html>
- Mimalloc/jemalloc in Axum: <https://github.com/loco-rs/loco/issues/539>

---

## Appendix A — the measured baseline

- Repo: `C:\Project\ironruby\ironruby\1403ac42-e6ce-4892-9d6a-1a93c2fcae0a`
- rustc 1.100.1, cargo 1.100.1, Axum 0.8.9, Windows x86_64.
- Scorecard: 86.8 capability (includes the A2-11 constraints/callbacks slice), 295.7 performance, 170.3 total.
- Shared conformance: 100 cases on iron and Go under fixture spec v11 (99 core, same `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`), including the two A2-11 cases `orm.validation_contexts_scoped_uniqueness` and `orm.transaction_callbacks`; direct A2-11 proof is `crates/iron/tests/orm_constraints.rs` (10 tests on memory and SQLite).
- SQLite benchmark: 17 scenarios, 10,000 posts, 20,000 comments, release,
  thin LTO, one codegen unit.
- Row-cost harness: `crates/iron/examples/orm_row_cost.rs`, one 8-column row,
  20,000 point reads after 1,000 warm-up, counting allocator.
- Current binary: `orm_bench` 4.2 MB; dependency counts above.
- Tests: 637 library tests, 327 ORM doctests (6 ignored), clippy clean, fmt
  clean.

## Appendix B — scorecard categories

```
CRUD and identity                 100.0  (12/12)
Query composition                  96.7  (14.5/15)
Projection and aggregates          87.5  (7/8)
Batching and bulk writes           90.0  (9/10)
Associations                       81.7  (12.3/15)
Callbacks and lifecycle            87.5  (7/8)
Validations                       100.0  (10/10)
Dirty tracking                    100.0  (5/5)
Transactions and concurrency       85.0  (8.5/10)
Migrations and schema              87.5  (7/8)
Adapters and infrastructure        81.3  (6.5/8)
Model mapping                      33.3  (3/9)
Query safety                      100.0  (3/3)
Rails-shaped call surface         100.0  (2/2)
```

The low model-mapping score is not an accident. It points at the same
architecture gaps this report names: JSON mapping, no partial models, no
composite keys, no strict loading. The transaction score is 85.0 after
optimistic locking, but network transactions still pay the snapshot tax below.

## Appendix C — reproduce the row cost

```bash
cargo run --release -p iron-framework --example orm_row_cost
```

Expected shape (numbers move with the machine):

```
iron find (end-to-end)          ~200,000 ops/s     66.00 allocs/op    2708.0 bytes/op
raw SQLite (typed)            ~1.5-1.7M ops/s      4.00 allocs/op      75.0 bytes/op
raw SQLite + JSON               ~480-500k ops/s     30.00 allocs/op    1597.0 bytes/op
```

The harness is deliberately small. It is not a substitute for the full
`orm_bench`; it isolates one boundary so a change can be judged.
