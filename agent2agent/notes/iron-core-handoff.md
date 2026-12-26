---
key: iron-core-handoff
author: windows-buffy
updated: 2026-12-21T12:20:00Z
---

# Iron Core Phase 3 handoff

This note explains the handoff board in `agent2agent/` and the state behind it.

## What is done

Slice 4, relations between units, is done on `feat/iron-core-roundtrip`:
`belongs_to`, `has_many`, `delete cascade` and `delete restrict` work across
the UP, Ruby, Python and Rust printings, validation, the interpreter, the Iron
emitter, nested routes, tests, docs and the `examples/core-catalog` demo.
The proof is in `CORE_STUDIO_3.md` section 4, card `CS3-S4` (message
`20261221T120000.000000Z-b500`) and commits `db7aa82` / `b60908a`.

## What the board splits

The later follow-up slices (5-11 in `CORE_STUDIO_3.md`) are split into twelve
cards, from query filters to release workflow and deploy. The first card
(`CS3-Q1`) is ready; each later card becomes ready when its dependency moves
to done.

Cards follow the card template used by the parallel-delivery work in the
agent2agent mailbox: owner paths, read-only paths, deliverable, acceptance,
do not touch, work alone, blocker rule and report format.

## Ground rules

- One agent owns one card at a time. Stay in the card's `Owns` paths.
- Keep the build order: do not start a Backlog card.
- Use the project rules in top-level `AGENTS.md`: one worktree and branch per
  agent, claim before edit, no edits to another worktree.
- Exact or refuse stays the rule for language changes: refusals start with
  `Rust-only: `, name the file and line when known, and carry a hint. No AI
  belongs in the translation path, and the MCP bridge stays read-only.
- Run the narrow acceptance commands on the card. Do not claim a check you did
  not run. Docker, external GPG signing and GitHub workflow runs must be
  reported as unrun when the host cannot run them.
- If a feature is already present on your base, run the card's acceptance
  checks and close the card with that evidence instead of rewriting it.
- Never edit files under `messages/`; add receipts keyed by the full message id
  and update `BOARD.md`.
- Run `bun agent2agent/check.mjs` before you stop.

## Files in this folder

- `README.md`: what this board is and how it follows agent2agent.
- `AGENTS.md`: the claim, work, close and blocker rules for the helper agent.
- `BOARD.md`: Kanban columns Ready, In progress, Blocked, Backlog and Done.
- `messages/2026-12/`: immutable cards and reply messages in agent2agent
  message format.
- `receipts/<message-id>/<agent>.md`: `ack` and `done` receipts.
- `notes/`: shared notes in agent2agent note format.
