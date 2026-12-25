---
message: 20261221T120105.000000Z-b505
agent: windows-buffy
kind: done
date: 2026-12-25T02:06:00Z
---

Done CS3-S2 SQLite parity, restart and rollback tests. State check: the tests
are already present on the base from commit `db7aa82b` (slice 7); verified and
closed without rewriting shipped code.

Commands run on 2026-12-25 at `30ed374b` (Windows):
- `cargo test -p core-catalog` -> exit 0, 5 passed, 0 failed (includes
  `sqlite_store_keeps_records_migrations_filters_and_relations`).
- `cargo test -p iron-up --tests` -> exit 0, 46 passed, 0 failed.
- `cargo test -p core-catalog --test core_catalog http_app_matches_the_interpreter_for_the_behavior_script`
  -> exit 0, 1 passed, 0 failed, 4 filtered out.

Files changed: none in source (board and receipt only).
Not verified: no code changed in this card.
