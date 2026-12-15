# Agent rules

Read this before you change the tree. These rules keep every agent on the
current code and keep every agent's work.

## Several agents, one repo

Every agent gets its own worktree and branch. Never check out, reset, clean or
edit files in another agent's worktree. Never delete a branch or worktree you
did not create. Never force-push a branch someone else may use.

Run these from the repo root:

| When | Command |
|---|---|
| Before you start and before you stop | `bun scripts/agents.mjs status` |
| Before a merge, rebase or checkout | `bun scripts/agents.mjs snapshot` |
| While you work, in a second terminal | `bun scripts/agents.mjs watch` |
| Before you stop | `bun scripts/agents.mjs backup` |
| To see saved work | `bun scripts/agents.mjs list` |
| To recover saved work | `bun scripts/agents.mjs restore <ref>` |

`snapshot` saves tracked and untracked files as a git ref under `refs/agents/`.
It uses a temporary index, so it does not change the index or the files.
`watch` does the same for every worktree on a timer, so a reset cannot outrun
the last save by more than a few minutes. `backup` also writes a bundle of
every branch and snapshot to `agent-backups` in the project folder, with a
SHA-256 file. Ignored files are not saved; do not keep work only in an ignored
file. The bundle is on one disk: copy it to another drive or a private remote.

Install the hooks once per clone:

```sh
bun scripts/agents.mjs install-hooks
```

The hooks live in the shared `.git/hooks` folder and call `.githooks/`, so
every worktree of this clone is covered, including worktrees made earlier. The
pre-push hook blocks a non-fast-forward push and a branch delete, so no agent
can overwrite another branch by accident in this clone. For your own unshared
branch, set `AGENTS_ALLOW_FORCE=1` for that one push. The pre-rebase hook saves
the old tip under `refs/agents/pre-rebase/` and takes a snapshot first.

If a worktree is lost, restore the newest snapshot into a new folder:

```sh
bun scripts/agents.mjs list
bun scripts/agents.mjs restore refs/agents/latest/<branch>
```

The restored folder is a separate detached worktree. Compare it, then copy the
files you need. Never restore over a live worktree.

If the whole checkout is gone, restore from the newest bundle:

```sh
git clone iron-all-<time>.bundle iron-restored
git -C iron-restored fetch origin 'refs/agents/*:refs/agents/*'
git -C iron-restored worktree add --detach ../iron-restore-snapshot refs/agents/latest/<branch>
```

Run the clone command inside `agent-backups`. The bundle has every branch and
snapshot, including branches that were never pushed.

## Start from current main

1. Run `git fetch origin --prune --tags` before you read or branch.
2. Branch from `origin/main`. Do not branch from an old local `main`.
3. If your branch already exists, merge `origin/main` into it before you start.
4. Run `bash scripts/agent-sync.sh`. It fails when your branch does not contain
   the current `origin/main`.
5. Fetch again before you push. If `origin/main` moved, merge it, then run the
   checks again.

Never force-push `main` or a shared branch. Never rewrite history that another
agent may have based work on.

## Keep branches short

Merge finished work into `main` the same day. A branch that lives for days
will drift. If a task is too large for one day, merge the safe part first.

## UP Lang has two copies

- `up/` is the standalone package. Its version is in `up/package.json`.
- `tools/iron-core/` is the Iron copy. Its guide is `tools/iron-core/UP.md`.
- A language or runtime change must update both copies and both test suites.
- `tools/iron-core/UP.md` and `up/README.md` must state the same version.

Run both suites before you push:

```sh
cd up && node --test test/*.test.mjs
cd ../tools/iron-core && node --test test/*.test.mjs
```

Rebuild `site/public/iron-core/up.tgz` with `node publish-site.mjs` when `up/`
changes. Run `bash scripts/check-up-archive.sh` or let the Astra workflow
compare the archive with the source.

## Before you push

- `bun scripts/agents.mjs check` finds no uncommitted files.
- `git status` shows only the files you own.
- The focused tests for what you touched pass.
- `cd site && bun run check:docs` passes when you edit `README.md`.
- `bash scripts/agent-sync.sh` passes.
