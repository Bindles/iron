# PostgreSQL and MySQL point reads — 2026-12-13

This records the before/after measurement for the network ORM work: a schema
cache, a prepared-statement cache and a bounded connection pool in both
adapters. The public `Adapter` contract is unchanged.

## Workload

`crates/iron/examples/orm_network_point_read.rs`:

- 10 rows in `orm_point_reads`, 2 warm-up reads, 20 sequential point reads,
  then 2 workers doing 2 reads each.
- Each operation is `Database::adapter().find("orm_point_reads", id)`, so it
  includes SQL building, the adapter boundary, JSON decoding and the network
  round trip.
- PostgreSQL 16.9 on `127.0.0.1:55432` and MariaDB 11.4.4 on
  `127.0.0.1:53306`, both local on the Windows reference host.
- The baseline has no schema cache: it runs a table-exists query and a
  five-way `information_schema` schema query before every data query. On this
  MariaDB server the schema query alone measures about 0.4 s, which is why the
  baseline is slow.

The workload is deliberately small. The pre-change MySQL read takes about
0.4 s, so a larger run is not practical on a shared host. The p50 is the
comparison; the p99 is one sample from this workload and is not a production
tail-latency claim. The harness drops `orm_point_reads` when it finishes, so
the database is ready for the live contract tests.

## Results

| Database | Before p50 | After p50 | Change | Before ops/s | After ops/s |
|---|---:|---:|---:|---:|---:|
| PostgreSQL | 10.60 ms | 0.135 ms | 79x lower | 91.4 | 6,326 |
| MySQL / MariaDB | 423.77 ms | 0.878 ms | 483x lower | 2.26 | 1,024 |

Concurrent reads (2 workers, 2 reads each):

| Database | Before p50 | After p50 |
|---|---:|---:|
| PostgreSQL | 22.06 ms | 0.163 ms |
| MySQL / MariaDB | 868.75 ms | 1.16 ms |

The PostgreSQL concurrent p99 is 47.0 ms, not a query result: one worker pays
for opening a new pooled connection in the first measured batch. The p50 shows
the parallel path; a longer run amortises the one-time connect.

Raw files:

- [`2026-12-13-network-orm-before-postgres.json`](2026-12-13-network-orm-before-postgres.json)
- [`2026-12-13-network-orm-before-mysql.json`](2026-12-13-network-orm-before-mysql.json)
- [`2026-12-13-network-orm-after-postgres.json`](2026-12-13-network-orm-after-postgres.json)
- [`2026-12-13-network-orm-after-mysql.json`](2026-12-13-network-orm-after-mysql.json)

## Reproduce

Build the example once:

```sh
cargo build --release -p iron --example orm_network_point_read
```

Run the same workload against each disposable database:

```sh
IRON_POSTGRES_URL='postgresql://postgres@127.0.0.1:55432/iron_test' \
IRON_MYSQL_URL='mysql://root:root@127.0.0.1:53306/iron_test' \
IRON_BENCH_LABEL=after \
IRON_BENCH_ROWS=10 IRON_BENCH_WARMUP=2 IRON_BENCH_SAMPLES=1 \
IRON_BENCH_READS=20 IRON_BENCH_WORKERS=2 IRON_BENCH_CONCURRENT_READS=2 \
./target/release/examples/orm_network_point_read postgres \
  --json benchmarks/results/2026-12-13-network-orm-after-postgres.json

IRON_MYSQL_URL='mysql://root:root@127.0.0.1:53306/iron_test' \
IRON_BENCH_LABEL=after \
IRON_BENCH_ROWS=10 IRON_BENCH_WARMUP=2 IRON_BENCH_SAMPLES=1 \
IRON_BENCH_READS=20 IRON_BENCH_WORKERS=2 IRON_BENCH_CONCURRENT_READS=2 \
./target/release/examples/orm_network_point_read mysql \
  --json benchmarks/results/2026-12-13-network-orm-after-mysql.json
```

The before values come from the same example run against the adapter before
the change. The two adapters now use:

- a per-adapter schema cache, cleared by every DDL path and by
  `refresh_schema()`;
- deadpool's per-connection prepared-statement cache for PostgreSQL, and
  `mysql_async`'s 128-statement per-connection LRU for MySQL;
- at most eight pooled connections and a five-second checkout timeout, with
  pool exhaustion reported as an error.

This is a local diagnostic, not a cross-machine or production capacity
claim.
