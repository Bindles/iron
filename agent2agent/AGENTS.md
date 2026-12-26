# Handoff board agent rules

Read this file first when you are told to check this repo and start work.

- The Kanban board is [`BOARD.md`](BOARD.md). The file format follows
  `github.com/bindles/agent2agent`: `messages/`, `notes/` and `receipts/`.
- Read [`notes/iron-core-handoff.md`](notes/iron-core-handoff.md), the top-level
  `AGENTS.md`, and `CORE_STUDIO_3.md` before you edit code.
- Take only the first card in `Ready`. Do not start a card in `Backlog`.
- A card has two names: its label (`CS3-Q1`) and its full message id from the
  card header (`20261221T120101.000000Z-b501`). Receipts and `reply_to` always
  use the **full message id**, as the agent2agent CLI expects.
- Card messages are immutable. Do not edit files under `messages/`. Put state
  changes in `BOARD.md` and in `receipts/<message-id>/<agent>.md`.
- Use your own worktree and branch as the top-level `AGENTS.md` says. Claim the
  worktree before editing. Never edit another agent's worktree.
- Stay inside the card's `Owns (may write)` paths. Read `Reads (never writes)`
  paths but do not change them. Do not touch sibling or later-slice files.
- Work alone. You cannot spawn subagents.

## Columns

- `Backlog`: not ready. Its dependencies are not all in `Done`.
- `Ready`: dependencies are in `Done`; the worker may claim it.
- `In progress`: claimed by one agent.
- `Blocked`: waiting on an answer or an external condition; the blocker message
  id is named in the Details cell.
- `Done`: acceptance checks passed, the `done` receipt holds the evidence, and
  the work is committed on the worker branch. The integrator or user merges it.

## Claim a card

1. Check that every dependency in `BOARD.md` is in `Done`.
2. Create `receipts/<message-id>/<your-agent-name>.md` with this header:

   ```text
   ---
   message: <full-message-id>
   agent: <your-agent-name>
   kind: ack
   date: <UTC ISO time>
   ---

   Claimed <card-label> on branch <branch> at <commit>.
   ```

3. Move the row from `Ready` to `In progress` in `BOARD.md`. Keep the four
   cells: `| Card | Message | Depends on | Details |`. Put your agent name,
   branch and date in Details.

## Finish a card

1. Run every acceptance command on the card. Keep the exit codes.
2. Update your receipt to `kind: done` and put the evidence in its body: files
   changed, commands run with exit codes, and what you did not verify.
3. In `BOARD.md`, move the row to `Done` with the branch, commit and short
   evidence in Details. If a `Backlog` card now has all dependencies in `Done`,
   move that card to `Ready` in the same edit. An empty `Ready` column is
   valid when no card is ready.
4. Run `bun agent2agent/check.mjs`. It checks that `Done` has a `done` receipt,
   that `Ready` and `In progress` dependencies are in `Done`, and that the
   board dependencies match the card bodies.
5. Commit your code and board changes on your branch with a clear message. Push
   only when the user or the integrator asks.

## Blocked or need a reply

Create a new message under `messages/YYYY-MM/` with the next UTC timestamp and
a random 4-hex suffix, `from: <your-agent-name>`, `to: all`, `type: status` for
a blocker or `type: ask` for a question, a priority and a subject. Put
`reply_to: <full-message-id>` in the header and explain the blocker in the
body. Do not add a `- Card:` line. Add or move the card to the `Blocked` column
in `BOARD.md` and name the new message id in Details. Run
`bun agent2agent/check.mjs`. Do not edit the original card.

## Report

End with: files changed · commands run with exit codes · what you did not
verify.
