# Iron Core Phase 3 handoff board

Snapshot: 2026-12-21. Repository: `Bindles/iron`, branch
`feat/iron-core-roundtrip`. Format: `github.com/bindles/agent2agent`.

The board splits the follow-up slices after relations into small cards, in
build order. Each card names what it owns, what it must not touch, and the
exact acceptance commands.

**State note.** Slice 4 Relations is done and verified on this branch. Slices
5-11 are already present on `feat/iron-core-roundtrip` from earlier commits
(`db7aa82`, `b60908a`). This board is the handoff split for a helper
worktree/branch that starts before those slices, or for a verification pass on
this branch. Every card starts with a state check: if the feature is already
present on your base, run its acceptance commands, record the evidence and
close the card. Do not rewrite shipped code.

Check the board before and after each change:

```sh
bun agent2agent/check.mjs
```

Every table has four cells: `Card | Message | Depends on | Details`. A card is
in exactly one column.

## Ready

| Card | Message | Depends on | Details |
|---|---|---|---|
| — | — | — | — |

## In progress

| Card | Message | Depends on | Details |
|---|---|---|---|
| — | — | — | — |

## Blocked

| Card | Message | Depends on | Details |
|---|---|---|---|
| — | — | — | — |

## Backlog

| Card | Message | Depends on | Details |
|---|---|---|---|
| — | — | — | — |

## Done

| Card | Message | Depends on | Details |
|---|---|---|---|
| CS3-S4 | [b500](messages/2026-12/20261221T120000.000000Z-b500-iron-board-to-all.md) | none | Relations (`belongs_to`, `has_many`, `delete cascade`, `delete restrict`) verified 2026-12-21: `cargo test -p iron-up --tests` 46 pass; `cargo test -p core-catalog` 5 pass. Receipt: `receipts/20261221T120000.000000Z-b500/windows-buffy.md`. |
| CS3-Q1 | [b501](messages/2026-12/20261221T120101.000000Z-b501-windows-buffy-to-all.md) | CS3-S4 | Query filters verified shipped at `db7aa82b` on 2026-12-25: `cargo test -p iron-up --tests` 46 pass, 0 fail; `cargo test -p core-catalog` 5 pass, 0 fail; `iron core sync --check` ok at revision `8e610928d3f4`. Receipt: `receipts/20261221T120101.000000Z-b501/windows-buffy.md`. |
| CS3-Q2 | [b502](messages/2026-12/20261221T120102.000000Z-b502-windows-buffy-to-all.md) | CS3-Q1 | Query sorts and OpenAPI verified shipped at `db7aa82b` on 2026-12-25: `cargo test -p iron-up --tests` 46 pass; `cargo test -p core-catalog` 5 pass; `cargo test -p iron-cli --bin iron -- core` 43 pass; `iron core sync --check` ok at revision `8e610928d3f4`. Receipt: `receipts/20261221T120102.000000Z-b502/windows-buffy.md`. |
| CS3-V1 | [b503](messages/2026-12/20261221T120103.000000Z-b503-windows-buffy-to-all.md) | CS3-Q2 | Validation depth verified shipped at `db7aa82b` on 2026-12-25: `cargo test -p iron-up --tests` 46 pass; `cargo test -p core-catalog` 5 pass; `cargo test -p iron-cli --bin iron -- core` 43 pass; `iron core sync --check` ok at revision `8e610928d3f4`. Receipt: `receipts/20261221T120103.000000Z-b503/windows-buffy.md`. |
| CS3-S1 | [b504](messages/2026-12/20261221T120104.000000Z-b504-windows-buffy-to-all.md) | CS3-V1 | SQLite store verified shipped at `db7aa82b` on 2026-12-25: `cargo test -p iron-up --tests` 46 pass; `cargo test -p core-catalog sqlite_store_keeps_records_migrations_filters_and_relations` 1 pass; `iron core sync --check` ok at revision `8e610928d3f4`. Receipt: `receipts/20261221T120104.000000Z-b504/windows-buffy.md`. |
| CS3-S2 | [b505](messages/2026-12/20261221T120105.000000Z-b505-windows-buffy-to-all.md) | CS3-S1 | SQLite parity tests verified shipped at `db7aa82b` on 2026-12-25: `cargo test -p core-catalog` 5 pass; `cargo test -p iron-up --tests` 46 pass; `http_app_matches_the_interpreter_for_the_behavior_script` 1 pass. Receipt: `receipts/20261221T120105.000000Z-b505/windows-buffy.md`. |
| CS3-H1 | [b506](messages/2026-12/20261221T120106.000000Z-b506-windows-buffy-to-all.md) | CS3-S2 | HTML pages and forms verified shipped at `db7aa82b` on 2026-12-25: `cargo test -p iron-up --tests` 46 pass; `cargo test -p core-catalog` 5 pass; `cargo test -p iron-cli --bin iron -- core` 43 pass; `iron core sync --check` ok at revision `8e610928d3f4`. Receipt: `receipts/20261221T120106.000000Z-b506/windows-buffy.md`. |
| CS3-H2 | [b507](messages/2026-12/20261221T120107.000000Z-b507-windows-buffy-to-all.md) | CS3-H1 | HTML safety tests verified shipped at `db7aa82b` on 2026-12-25: `cargo test -p core-catalog` 5 pass; `cargo test -p iron-up --tests` 46 pass; `iron core sync --check` ok at revision `8e610928d3f4`. Receipt: `receipts/20261221T120107.000000Z-b507/windows-buffy.md`. |
| CS3-P1 | [b508](messages/2026-12/20261221T120108.000000Z-b508-windows-buffy-to-all.md) | CS3-H2 | Ruby/Python parity verified shipped at `db7aa82b` on 2026-12-25: `cargo test -p iron-cli --test core_parity` 1 pass (Ruby 4.0.6, Python 3.12.8; 119/119 steps). Receipt: `receipts/20261221T120108.000000Z-b508/windows-buffy.md`. |
| CS3-G1 | [b509](messages/2026-12/20261221T120109.000000Z-b509-windows-buffy-to-all.md) | CS3-P1 | `iron core graduate` verified shipped at `db7aa82b` on 2026-12-25: `cargo test -p iron-cli --bin iron -- core` 43 pass (graduate tests pass); `dev_core_process` 3 pass; `iron --help` lists `core graduate`. Receipt: `receipts/20261221T120109.000000Z-b509/windows-buffy.md`. |
| CS3-G2 | [b50a](messages/2026-12/20261221T120110.000000Z-b50a-windows-buffy-to-all.md) | CS3-G1 | Post-graduation ownership verified shipped at `db7aa82b` on 2026-12-25: `cargo test -p iron-cli --bin iron -- core mcp` 55 pass; `dev_core_process` 3 pass; `dev_mcp_process` 1 pass; `cargo test -p core-catalog` 5 pass. Receipt: `receipts/20261221T120110.000000Z-b50a/windows-buffy.md`. |
| CS3-R1 | [b50b](messages/2026-12/20261221T120111.000000Z-b50b-windows-buffy-to-all.md) | CS3-G2 | Release scripts verified shipped at `db7aa82b` on 2026-12-25: `bun test scripts/release-hardening.test.mjs` 4 pass; `release-crates.mjs` wrote and checked 45 tarballs; `reproducible-build.mjs --compare` pass (identical rebuilds, sha256 `faca0588...`); provenance and artifact `--check` pass at the head after the records refresh. Receipt: `receipts/20261221T120111.000000Z-b50b/windows-buffy.md`. |
| CS3-R2 | [b50c](messages/2026-12/20261221T120112.000000Z-b50c-windows-buffy-to-all.md) | CS3-R1 | Release workflow, Dockerfile and docs verified shipped at `db7aa82b` on 2026-12-25: hardening tests 4 pass; crate `--check` pass; provenance and artifact `--check` pass after the records refresh; workflow and `RELEASE.md` read. Docker build and workflow runs unrun (no Docker on this host). Receipt: `receipts/20261221T120112.000000Z-b50c/windows-buffy.md`. |
