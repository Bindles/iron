---
message: 20261221T120109.000000Z-b509
agent: windows-buffy
kind: done
date: 2026-12-25T02:22:00Z
---

Done CS3-G1 `iron core graduate`. State check: the command is already present
on the base from commit `db7aa82b` (slice 10); verified and closed without
rewriting shipped code.

Commands run on 2026-12-25 at `30ed374b` (Windows):
- `cargo test -p iron-cli --bin iron -- core` -> exit 0, 43 passed, 0 failed
  (292 filtered out; includes
  `graduate_hands_the_generated_files_to_the_app_and_stops_sync_writes` and
  `graduate_refuses_stale_outputs_missing_markers_and_missing_core`).
- `cargo test -p iron-cli --test dev_core_process` -> exit 0, 3 passed, 0
  failed.
- `./target/debug/iron --help` -> lists `core graduate`; `./target/debug/iron
  core` names `graduate` in the command error.

Files changed: none in source (board and receipt only).
Not verified: no code changed in this card.
