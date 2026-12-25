---
message: 20261221T120101.000000Z-b501
agent: windows-buffy
kind: done
date: 2026-12-25T01:42:00Z
---

Done CS3-Q1 query filters across all four printings. State check: the feature
is already present on the base from commit `db7aa82b` (slice 5); verified and
closed without rewriting shipped code.

Commands run on 2026-12-25 at `30ed374b` (Windows):
- `cargo test -p iron-up --tests` -> exit 0, 46 passed, 0 failed (filter
  round trips, interpreter, emitted Rust and refusals: lib 6, behavior 11,
  demo_files 3, iron 12, refusals 6, roundtrip 8).
- `cargo test -p core-catalog` -> exit 0, 5 passed, 0 failed.
- `cargo build -p iron-cli --bin iron` -> exit 0; `(cd examples/core-catalog &&
  ../../target/debug/iron core sync --check)` -> exit 0, `ok: models Post,
  Comment, Note; resources /posts, /comments, /notes; five actions each;
  revision 8e610928d3f4`.

Files changed: none in source (board and receipt only).
Not verified: no code changed in this card.
