# ListX polish and performance — 2026-12-13

This records the polish pass on the six new core crates and the health host
adapter. The paging baseline is the old full-materialization path: it built a
`Hit`, a document clone and highlights for every match before it applied the
page. The new path scores all matches, sorts references and builds hits only
for the returned page.

## Search paging

`crates/iron-search/examples/paging_bench.rs`:

- 20,000 documents; each has a title and a body with the query token.
- Query `needle`, page size 20, 2 warm-up runs and 7 measured runs.
- Three process runs on the Windows reference host, Rust release build. Each
  run is the median of 7 measured iterations. The table gives the median of
  the three runs, with the observed range in parentheses.
- The paged run starts after the full result is dropped, so it is not measured
  under the full result's memory.
- The full query and the paged query return the same first 20 ids and the
  same total.

| Path | Median | Relative |
|---|---:|---:|
| Full materialization (old behavior) | 51.36 ms (51.25–52.28) | 1.00x |
| Paged search (new) | 16.90 ms (16.39–17.22) | 3.04x faster (2.98–3.13) |

The paged path takes 32.9% of the full path's time. The full query still uses
the new candidate filter, so this is a conservative baseline: it does not count
the old path's separate lowercasing and token scan.

## Webhook retry delay

`crates/iron-webhooks/examples/retry_bench.rs`:

- `RetryPolicy::new(u32::MAX, 1, 60_000)`.
- 1,000 calls per attempt count, release build.
- The old implementation looped `failed_attempt - 1` times. At
  `u32::MAX - 1` that is 4,294,967,294 iterations for one call; the old case is
  not practical to run.
- The new implementation shifts once, then saturates and caps.

| Failed attempt | Before | After |
|---|---:|---:|
| 1 | 0 loop iterations | 1.1 ns/call |
| 16 | 15 iterations | 1.0 ns/call |
| 1,000 | 999 iterations | 1.0 ns/call |
| 1,000,000 | 999,999 iterations | 1.0 ns/call |
| 4,294,967,294 | 4,294,967,294 iterations | 1.0 ns/call |

## Review pass

The second review found two highlight defects in the new shared token walker.
The snippet end index dropped the last character of a short field, and the
start fell back to the beginning of a long field. A snippet is now a bounded
window of at most 40 characters before the first match and 80 after it, with a
test that covers both cases. The same pass removed a one-line `Status` wrapper
in `iron-health`, removed a duplicate capture layer in `mount_health`, built
the media key fingerprint without repeating its format string, and named
`NotReplayable` in the webhook delivery docs. The audit then found that a
stored media record could carry a key that did not match its fields and
checksum; decode now re-derives the key and rejects a mismatch. A host with a
port after a trailing dot (`acme.example.com.:443`) now resolves its tenant.
The benchmark now drops the full result before it times the paged query; the
table above is the median of three process runs with the observed range.

## Other changes

- Tenant host resolution no longer builds a lowercase host string and a
  suffix string on every request. It compares the suffix in place. The tests
  cover uppercase suffixes, ports and a leading-dot host.
- Search scoring and highlights now share one ASCII token walker instead of
  lowercasing each field and scanning it twice with separate rules.
- `MemoryFlags` evaluates from a borrowed flag on the hot path; it no longer
  clones the flag before evaluation.
- `MemoryAuditStore` keeps a subject index, so `for_subject` does not scan the
  full event log.
- Media accepts a content checksum through `Media::new_with_checksum`; the
  checksum becomes part of the storage key, so equal name, type and size no
  longer force a collision.

## Reproduce

```sh
cargo run --release -p iron-search --example paging_bench
cargo run --release -p iron-webhooks --example retry_bench
```
