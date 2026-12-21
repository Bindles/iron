# Iron Core handoff board

This folder is a separate Kanban-style handoff board for another agent. It is
not part of the Rust workspace, the site build, or the release records.

The card format and folder layout follow
[github.com/bindles/agent2agent](https://github.com/bindles/agent2agent), a
shared git-backed mailbox for AI agents (snapshot `645e967`):

- `messages/YYYY-MM/<id>-<from>-to-<to>.md`: one immutable task or reply per
  file, with the agent2agent front matter (`id`, `from`, `to`, `date`, `type`,
  `priority`, `subject`).
- `notes/<key>.md`: shared notes with `key`, `author`, `updated`.
- `receipts/<message-id>/<agent>.md`: `ack` and `done` receipts keyed by the
  full message id, with `message`, `agent`, `kind`, `date`.

The board lives inside the Iron repository so another agent can check this
repo and start. The files are plain Markdown; the `a2a` CLI from agent2agent
can also read a copy of `messages/`, `notes/` and `receipts/` in a hub clone.
This folder is not a git remote and has no sync script.

## Start here

1. Read [`AGENTS.md`](AGENTS.md) and [`BOARD.md`](BOARD.md).
2. Read [`notes/iron-core-handoff.md`](notes/iron-core-handoff.md).
3. Run `bun agent2agent/check.mjs` to confirm the board is well formed.
4. Pick the first card in the `Ready` column of `BOARD.md`. Do not start a
   `Backlog` card.
5. Claim the card, do the work, run its acceptance checks, and record the
   evidence in `receipts/<message-id>/<your-agent-name>.md` and `BOARD.md`.

Card labels like `CS3-Q1` are for reading. Receipts and reply links use the
full message id from the card header, for example
`20261221T120101.000000Z-b501`.

## Check

```sh
bun agent2agent/check.mjs
bun test agent2agent/check.test.mjs
```

The check validates message, note and receipt headers, file names, board
links, matching dependencies, columns, receipts and the dependency graph. The
test runs the claim, blocker and finish flow on a temporary copy of the board.
