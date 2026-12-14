# ORM typed-row spike — 2026-12-13

This is the first measured cut at removing the per-row JSON boundary from
SQLite `find` and `where`.

## What changed

- `Model` has a hidden, default `from_sql_row`. The default still builds the
  JSON object and calls `from_row`, so every existing derived model keeps the
  old behavior.
- A model can override `from_sql_row` and read `rusqlite::Row` directly.
- `Database::sqlite` and `Database::sqlite_memory` keep the concrete SQLite
  adapter. `Model::find` uses its direct primary-key path, and
  `QueryBuilder::all`/`first`/`last` use it for the typed path. A handle built
  from an arbitrary `Arc<dyn Adapter>` keeps the JSON path.
- `after_find` and `after_initialize` still run on the typed path.
- Public `find`, `where_eq`, `all`, `first` and `last` signatures are unchanged.

The spike is opt-in. `#[derive(Model)]` does not generate a typed decoder yet;
those models use the default JSON path. The benchmark's `TypedPost` is the
model that overrides the seam.

## Benchmark

`crates/iron/benches/orm.rs` (PASS, `[[bench]] name = "orm"`):

- 1,000 posts in an in-memory SQLite database.
- `find` reads id 500.
- `where` reads the 500 rows with `published = true`.
- The raw baseline uses a second in-memory `rusqlite::Connection` with the
  same rows and prepared statements. It builds the same `TypedPost` directly,
  so the comparison keeps the model construction and removes the ORM path.
- Allocations are counted with a global counting allocator.
- Throughput is the median of five single-threaded wall-time samples. ORM paths
  include the current-thread Tokio runtime and the prepared-statement cache.
  The typed `find` uses the adapter's direct primary-key path; the JSON
  baseline and both `where` queries go through the query builder.

Command:

```text
cargo bench -p iron --bench orm
```

## Results

| Operation | Allocs/op | Bytes/op | Ops/s | Rows/s |
|---|---:|---:|---:|---:|
| find typed | 5.00 | 91.0 | 713,799 | 713,799 |
| find JSON boundary | 13.00 | 773.0 | 409,444 | 409,444 |
| find raw SQL | 2.00 | 25.0 | 1,269,132 | 1,269,132 |
| where typed (500 rows) | 954.00 | 102,078.0 | 4,448 | 2,223,804 |
| where JSON boundary (500 rows) | 4,854.00 | 441,279.0 | 1,589 | 794,521 |
| where raw SQL (500 rows) | 908.00 | 100,461.0 | 4,762 | 2,380,856 |

## Reading

- `find` typed vs JSON: 61.5% fewer allocations, 88.2% fewer bytes, 74-85%
  higher throughput across two full runs.
- `where` typed vs JSON: 80.3% fewer allocations, 76.9% fewer bytes, 2.7-2.8x
  higher throughput.
- `where` typed vs raw SQL: 5.1% more allocations, 1.6% more bytes and 5-7%
  lower throughput. The remaining gap is the ORM call path, not JSON decoding.
- `find` typed vs raw SQL: 1.7-1.8x slower, with 5 allocations versus 2. The
  raw path has no runtime and no ORM call; that remains the next target.

This meets the ORM-01 exit test: under 10 allocations per row and within 2x of
raw typed SQL for both `find` and `where`.

These numbers are machine-dependent. Two full runs gave closely matching
allocations and a small throughput range; run the same command on the target
machine before using them as a budget.

## Next

1. Generate the typed decoder from `#[derive(Model)]`, including `Option`,
   booleans, timestamps, JSON columns and fallback for unsupported shapes.
2. Measure a file-backed SQLite database and a wider row.
3. Remove the hidden `Model` hook once the derive can generate the decoder and
   the model abstraction no longer needs to know about SQLite.
