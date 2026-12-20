# The ORM scorecard

iron's ORM is scored against ActiveRecord 8.1.4.1 on one machine, one schema
and one set of workloads. The score is 100 at parity and 110 when iron is 10%
ahead. The method, the weights and the fairness rules are in
`conformance/orm/README.md`; the raw reports are `conformance/orm/rails.json`
and `conformance/orm/iron.json`.

## Result

Measured on Windows x86_64. The performance reports are stamped December 14,
2026 (iron) and December 12, 2026 (Rails), UTC; the capability matrix includes
the A2-11 constraints and callbacks slice (2026-12-20):

| Part | Weight | Score |
|---|---:|---:|
| Capability | 60% | 86.8 / 100 (target 80) |
| Performance | 40% | 295.7 / 100 |
| **Total** | **100%** | **170.3 / 100** |

**Verdict: iron reached 86.8% capability parity and surpassed ActiveRecord by
70.3% on the total scorecard.** The targets were 80% capability and 10% total.
By item, 85 of 105 are full, 5 are partial and 15 are missing; the weighted
score is higher than the raw count because heavily used features carry more
weight. The capability score is below 100, so this does not claim
feature-for-feature parity: it claims that the supported features plus the
measured speed are ahead on the expanded core-ORM matrix.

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

## Measured throughput

`ratio` is iron throughput divided by ActiveRecord throughput. The
performance score is the weighted geometric mean, not an average of the ratios.

| Scenario | Ratio | ActiveRecord ops/s | iron ops/s |
|---|---:|---:|---:|
| `update` | 0.80x | 2,431 | 2,061 |
| `delete_all` | 0.80x | 772,314 | 628,903 |
| `sum` | 1.00x | 2,972 | 2,875 |
| `insert` | 1.00x | 1,831 | 1,916 |
| `destroy` | 1.40x | 1,375 | 1,932 |
| `count` | 1.50x | 4,650 | 6,953 |
| `find_by_id` | 2.20x | 16,499 | 36,776 |
| `find_each` | 2.50x | 325,849 | 814,056 |
| `where_in` | 2.90x | 2,705 | 7,976 |
| `update_all` | 3.10x | 7,461 | 23,497 |
| `where_limit` | 3.10x | 5,182 | 16,037 |
| `pluck` | 3.30x | 4,179 | 13,614 |
| `exists` | 3.90x | 8,231 | 32,198 |
| `preload` | 6.10x | 977 | 5,935 |
| `upsert_all` | 8.60x | 9,476 | 81,787 |
| `transaction_insert` | 9.70x | 2,841 | 27,456 |
| `bulk_insert` | 11.20x | 10,051 | 112,442 |

The two slow rows are named on purpose. The `update` scenario uses `Tracked`,
iron's dirty-aware path, so it writes only the changed columns; a plain
`Model::save` writes the whole row. The single `DELETE` of 10,000 rows was
16 ms against 13 ms. `SUM` is within 3% (348 ms against 337 ms). The large
gains are structurally explainable: multi-row statements inside one savepoint
for a bulk write, one `BEGIN`/`COMMIT` for a transaction, and two queries for
eager loading instead of one per parent.

## What this pass added

The score does not come from tuning alone. These are new, tested surfaces:

- **Bulk writes:** `insert_all` and `upsert_all`, with multi-row
  `INSERT ... ON CONFLICT` chunks on SQLite and a per-row fallback on the
  memory and file adapters. The chunks run inside one savepoint, so a failure
  in a later chunk leaves no earlier chunk behind. Every row in one call must
  share its column list, and a filtered builder is refused.
- **Native transactions:** SQLite now runs `BEGIN IMMEDIATE`/`COMMIT` and uses
  `SAVEPOINT` for a nested transaction, so a transaction no longer copies the
  database. A rollback clears the schema and statement caches. If a request
  deadline drops the transaction future, a drop guard rolls back, so the
  connection stays usable.
- **Projection:** `pluck_many` returns several columns in one projected SQL
  statement; `pluck` is the one-column case.
- **Distinct:** `distinct()` makes `count()` count distinct rows and
  `pluck`/`pluck_many` collapse duplicate values.
- **Aggregates in SQL:** `sum`, `average`, `minimum` and `maximum` push down to
  `SUM`, `AVG`, `MIN` and `MAX` on SQLite, including a limit or offset, and
  `minimum`/`maximum` order text and timestamps as well as numbers.
- **Chain surgery:** `unscope(column)`, `unscope_where()`, `except_where()`,
  `unscope_order()` and `unscope_limit()` strip conditions from a built query.
  `merge(other)` ANDs another builder, with a documented refusal for OR groups.
- **Schema dump:** `schema_dump()` returns every table and index as JSON, and
  `restore_schema()` recreates them without dropping data, idempotently.
- **Raw SQL:** `SqliteAdapter::select_raw(sql, params)` binds parameters and
  returns named columns. It is the one deliberate escape hatch from the query
  builder.
- **Load hooks:** `after_find` then `after_initialize` run after a row is
  deserialized, declared as `#[model(after_find = "method", after_initialize =
  "other")]`. `Model::initialize_new` runs `after_initialize` for a new record, and `save` calls it on insert.
- **Exactly-one reads:** `sole` and `find_sole_by` are a 404 for zero and a 409
  for more than one.
- **Find-or-build:** `find_or_initialize_by` returns the unsaved model;
  `create_or_find_by` inserts first and reads only on a conflict.
- **Batching:** `in_batches` hands over a `Vec` per batch; `find_each` is the
  per-row form.
- **Existence:** `exists` stops after the first match, and `any`/`none` name
  the collection question.
- **Direct writes:** `Model::touch` writes only `updated_at`;
  `Model::update_columns` writes only the named columns. Neither runs a
  callback.
- **Optimistic locking:** a `lock_version` column is checked and incremented in
  the same `UPDATE`; a stale `save` returns an error that starts with
  `stale object`. `update_columns` and `touch` stay unchecked, as in Rails.
- **Dirty methods:** `Tracked::attribute_was` and `restore_attributes`.
- **Validations:** `absence` and `acceptance`.
- **Constraints and callbacks (A2-11):** `Validate::validate_in` adds
  create/update/named validation contexts; `Database::validate_uniqueness`
  checks scoped uniqueness with self-exclusion for updates;
  `Model::after_commit`/`after_rollback` (derive attributes included) are
  deferred per transaction and savepoint and run only after the outcome;
  direct tests cover memory and SQLite in `crates/iron/tests/orm_constraints.rs`,
  and the `orm.validation_contexts_scoped_uniqueness` and
  `orm.transaction_callbacks` shared cases cover the same contract on iron and
  Go under fixture spec v11 (100/100 cases, 99 core, same `cases_hash`).
- **Query safety:** bulk writes reject an unknown column and a mixed column
  list before the backend sees them.

## What is still missing

The matrix marks each of these 0 or 0.5, with a one-sentence reason:

- full `merge` of builders with OR groups (the subset refuses them)
- partial-column models (`select`)
- polymorphic associations, counter caches, `inverse_of`, association touch
- around callbacks and action-specific commit hooks (generic `after_commit` and
  `after_rollback` exist)
- pessimistic locking
- foreign keys in migrations
- a query cache, raw SQL on the memory and file adapters
- per-model connection switching, upsert timestamps and a non-id conflict
  target
- declarative `dependent: :destroy` (the explicit call exists)
- enums and single-table inheritance
- `normalizes`, custom serialization, composite primary keys, strict loading

These are real gaps. The 86.8 is not produced by leaving them out: the matrix
includes them, and the score is a claim that the supported features plus the
measured speed are ahead of the 80% capability target.

## Reproduce

```bash
ruby conformance/orm/rails_bench.rb --out conformance/orm/rails.json
cargo run --release -p iron-framework --example orm_bench -- --out conformance/orm/iron.json
bun scripts/orm-score.mjs --check
```

Run the two benchmarks one after the other, not at the same time. The
checked-in numbers came from one small warm-up and one timed pass per side.

The next-step research and roadmap — typed rows, schema and statement caches,
native transactions, pools, crate split and Axum integration — is in
[`ORM_NEXT.md`](ORM_NEXT.md).
