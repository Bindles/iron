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
| CS3-Q1 | [b501](messages/2026-12/20261221T120101.000000Z-b501-windows-buffy-to-all.md) | CS3-S4 | Query filters |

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
| CS3-Q2 | [b502](messages/2026-12/20261221T120102.000000Z-b502-windows-buffy-to-all.md) | CS3-Q1 | Query sorts and OpenAPI |
| CS3-V1 | [b503](messages/2026-12/20261221T120103.000000Z-b503-windows-buffy-to-all.md) | CS3-Q2 | Validation depth |
| CS3-S1 | [b504](messages/2026-12/20261221T120104.000000Z-b504-windows-buffy-to-all.md) | CS3-V1 | SQLite store |
| CS3-S2 | [b505](messages/2026-12/20261221T120105.000000Z-b505-windows-buffy-to-all.md) | CS3-S1 | SQLite parity tests |
| CS3-H1 | [b506](messages/2026-12/20261221T120106.000000Z-b506-windows-buffy-to-all.md) | CS3-S2 | HTML pages and forms |
| CS3-H2 | [b507](messages/2026-12/20261221T120107.000000Z-b507-windows-buffy-to-all.md) | CS3-H1 | HTML safety tests |
| CS3-P1 | [b508](messages/2026-12/20261221T120108.000000Z-b508-windows-buffy-to-all.md) | CS3-H2 | Ruby/Python parity |
| CS3-G1 | [b509](messages/2026-12/20261221T120109.000000Z-b509-windows-buffy-to-all.md) | CS3-P1 | Graduation command |
| CS3-G2 | [b50a](messages/2026-12/20261221T120110.000000Z-b50a-windows-buffy-to-all.md) | CS3-G1 | Graduation ownership |
| CS3-R1 | [b50b](messages/2026-12/20261221T120111.000000Z-b50b-windows-buffy-to-all.md) | CS3-G2 | Release scripts |
| CS3-R2 | [b50c](messages/2026-12/20261221T120112.000000Z-b50c-windows-buffy-to-all.md) | CS3-R1 | Workflow and deploy |

## Done

| Card | Message | Depends on | Details |
|---|---|---|---|
| CS3-S4 | [b500](messages/2026-12/20261221T120000.000000Z-b500-iron-board-to-all.md) | none | Relations (`belongs_to`, `has_many`, `delete cascade`, `delete restrict`) verified 2026-12-21: `cargo test -p iron-up --tests` 46 pass; `cargo test -p core-catalog` 5 pass. Receipt: `receipts/20261221T120000.000000Z-b500/windows-buffy.md`. |
