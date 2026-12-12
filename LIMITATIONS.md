# Limitations index

This is an index, not a second manual. Each row points at the code that causes a
limit and at the prose that names it. The module doc or README sentence remains
the source of truth; this table exists so a user can find every named edge and
so a moved file or deleted sentence fails a test instead of drifting silently.

The doctrine's rule is in [`DOCTRINE.md`](DOCTRINE.md#5-honest-about-the-edges).
If a row's needle no longer exists, `crates/iron/tests/limit_index.rs` fails.
That check covers links, not the completeness of the prose; adding a new edge
still means writing it next to the code that causes it.

| ID | Limit | Code | Documented | Needle |
|---|---|---|---|---|
| L1 | Non-SQL transactions are snapshots, not MVCC | `crates/iron/src/orm/transaction.rs` | `crates/iron/src/orm/transaction.rs` | Neither path is MVCC |
| L2 | File writes are not durable across power loss | `crates/iron/src/orm/file.rs` | `DOCTRINE.md` | Durable file writes across power loss |
| L3 | SQLite WAL and busy timeout are requested, not guaranteed | `crates/iron/src/orm/sqlite/mod.rs` | `crates/iron/src/orm/sqlite/mod.rs` | five-second busy timeout is requested, not guaranteed |
| L4 | The ORM file adapter is one process, one writer | `crates/iron/src/orm/file.rs` | `crates/iron/src/orm/file.rs` | one process, one writer |
| L5 | Multipart bodies are read whole into memory; no disk spool | `crates/iron/src/multipart.rs` | `README.md` | Spooled uploads and per-route fallback caps |
| L6 | No image-processing library ships | `crates/iron-storage/src/lib.rs` | `README.md` | Image processing. |
| L7 | No mail broker behind `deliver_later` | `crates/iron-mail/src/lib.rs` | `README.md` | A mail broker. |
| L8 | No broker-backed cable adapter; `FileBus` is one host | `crates/iron-cable/src/lib.rs` | `README.md` | A broker-backed cable adapter. |
| L9 | i18n is nine plural rules and flat JSON, without `scope:` | `crates/iron/src/view/i18n.rs` | `README.md` | i18n beyond nine plural rules |
| L10 | `iron console` is a typed command set, not a code-evaluating REPL | `crates/iron-cli/src/project.rs` | `README.md` | rails console |
| L11 | No cross-framework benchmark ranking | `crates/iron/benches/request.rs` | `README.md` | A cross-framework benchmark ranking. |

## Why these are limits, not open cards

The doctrine distinguishes a missing feature from a boundary the design accepts.
Snapshot transactions are the fallback for the memory and file adapters;
SQLite uses native `BEGIN`/`COMMIT`, so the single-writer rule and the copy
cost apply to that fallback. `fsync` and multi-process file locking would be a
different storage engine; the mail and cable brokers need durable
infrastructure the layer-5 crates do not pretend to own. The README's [Not implemented](README.md#not-implemented)
section is the user-facing list; [`FALSIFIERS.md`](FALSIFIERS.md) records what
would falsify the promise that the list is honest.

If a limit moves, update the module doc or README first, then this row. The test
is deliberately boring: it checks that the path exists and the sentence is
still there, so the index cannot become a dead link.
