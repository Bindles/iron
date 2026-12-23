# Agent rules

Read this before you change the tree. These rules keep every agent on the
current code and keep every agent's work.

The living status is in [ROADMAP.md](ROADMAP.md): what iron is now, the
finished rounds, the next open card and the doc map. Every finished round
updates `ROADMAP.md` and `LOCAL_NOTES.md` in the same turn.

## Several agents, one repo

Every agent gets its own worktree and branch. Claim it before you edit. Never
check out, reset, clean or edit files in another agent's worktree. Never edit a
worktree claimed by another agent. Never delete a branch or worktree you did
not create. Never force-push a branch someone else may use. Run reset, clean,
checkout --, restore, stash clear/drop, branch -D and worktree remove --force
through the guard (below).

Run these from the repo root:

| When | Command |
|---|---|
| Before you start and before you stop | `bun scripts/agents.mjs status` |
| Before you edit a worktree | `bun scripts/agents.mjs claim` |
| Before you merge or push to main | `bun scripts/agents.mjs claim` then `check` |
| Before a merge | `bun scripts/agents.mjs overlap` |
| Before a merge, rebase or checkout | `bun scripts/agents.mjs snapshot` |
| Before a destructive git command | `bun scripts/agents.mjs guard -- git reset --hard` |
| If the login task is not available (macOS/Linux) | `bun scripts/agents.mjs watch` |
| Before you stop | `bun scripts/agents.mjs backup` |
| To see saved work | `bun scripts/agents.mjs list` |
| To recover saved work | `bun scripts/agents.mjs restore <ref>` |
| To check the system | `bun scripts/agents.mjs doctor` |

`snapshot` saves tracked and untracked files as a git ref under `refs/agents/`.
It uses a temporary index, so it does not change the index or the files.
`watch` saves every worktree on a timer and again 30 seconds after a file
change, so a reset cannot outrun the last save by more than about a minute.
The timer is the fallback. `backup` also writes a bundle of every branch and
snapshot to `agent-backups` in the project folder, with a SHA-256 file.
Ignored files are not saved; do not keep work only in an ignored file. A
backup is on one disk by default. Run this once to write a checked copy on
another drive; later backups copy there again:

```sh
bun scripts/agents.mjs backup --copy-to D:/ironruby-agent-backups
```

Set `AGENTS_BACKUP_COPY` to use a different destination without changing the
saved one. `doctor` fails when the copy is missing, on the same disk, or has a
bad SHA-256.

`backup` verifies the new bundle and its snapshots before it reports success.
`verify-backup` repeats the check from the bundle alone, including one snapshot ref for each worktree in the manifest. `backup --keep 7`
keeps the newest seven bundles and their copies; `snapshot --prune
--keep-days 14` deletes old snapshot refs only after a newer verified backup
exists. `backup --push --remote <private-remote>` pushes `refs/agents/*` to a
private remote; use it only for a private repository.

Install the hooks once per clone and the login task once per user:

```sh
bun scripts/agents.mjs install-hooks
bun scripts/agents.mjs install-guard
bun scripts/agents.mjs install-watch
```

`install-watch` registers a user-level Windows task that starts `watch` at
login, and starts it now. On macOS or Linux, add
`bun scripts/agents.mjs watch` to your login script instead. The task runs one
`watch`. Do not start a second one; `watch` exits when it finds a live
heartbeat.

The hooks live in the shared `.git/hooks` folder and call `.githooks/`, so
every worktree of this clone is covered, including worktrees made earlier. The
pre-push hook blocks a non-fast-forward push and a branch delete, so no agent
can overwrite another branch by accident in this clone. For your own unshared
branch, set `AGENTS_ALLOW_FORCE=1` for that one push. The pre-rebase hook saves
the old tip under `refs/agents/pre-rebase/` and takes a snapshot first. The pre-merge-commit hook refuses a merge into `main` without a live claim.

## Check the system

Run `bun scripts/agents.mjs doctor` before you trust the backup. It prints
`OK` or `FAIL` for each check and exits 1 on a fault. It checks:

- the shared hooks, and that `core.hooksPath` is unset;
- the destructive-command guard is installed;
- the watch heartbeat, the last successful snapshot in each worktree, and the
  login task;
- the login task does not stop when the computer is idle;
- the age of the last backup;
- the bundle SHA-256 and that the bundle verifies, and the last restore drill is under 7 days old;
- the off-disk copy and its SHA-256;
- free space on the backup and copy disks.

`watch` writes a time stamp (a heartbeat) to `.git/agents/watch.json` after
every tick. If the process is gone or the time stamp is old, `doctor` fails.
The login task writes its output to `.git/agents/watch.log`.

## Claims and overlap

A claim is a small file in `.git/agents/claims` with the agent name and a time
limit. Claim your worktree before you edit:

```sh
bun scripts/agents.mjs claim
```

`check` refuses a worktree with another agent's live claim. A claim expires 30
minutes after its last heartbeat; run `claim` again to refresh it. Release it
when you stop:

```sh
bun scripts/agents.mjs release
```

Main is special. Claim the main worktree before you merge or push to main. The
pre-push hook refuses a push to `main` without a live claim by you, and the pre-merge-commit hook refuses a merge into `main`. The guard also refuses a merge into `main` without a claim, which covers `--no-commit` and a fast-forward.

Run `overlap` before a merge. It lists the changed paths in every worktree and
marks a path changed in two or more. Two agents on one file is a conflict that
snapshots cannot fix; move one agent to another file or wait.

## Guard destructive git commands

The guard saves the target before the command, then runs the command. If the
snapshot fails, the command does not run.

```sh
bun scripts/agents.mjs guard -- git reset --hard
bun scripts/agents.mjs guard -- git clean -fd
bun scripts/agents.mjs guard -- git worktree remove --force <path>
```

It covers `reset --hard`, `clean -f`, `checkout` (any form, including `.`),
`restore`, `stash clear`/`drop`, `branch -D`, `worktree remove --force` and `merge` into `main` (claim check).

- `reset`, `clean`, `checkout` and `restore`: saves the current worktree.
- `stash clear`/`drop`: saves every stash commit under `refs/agents/stashes/`.
- `branch -D`: saves the branch tip under `refs/agents/deleted-branches/`.
- `worktree remove --force`: saves the target worktree first. Refused when the
  target has ignored files. Set `AGENTS_ALLOW_IGNORED_REMOVE=1` only if you
  accept that loss.
- `clean -x`/`-X`: refused, because snapshots do not include ignored files. Set
  `AGENTS_ALLOW_IGNORED_CLEAN=1` only if you accept that loss.

To use plain `git`, install the shim once and activate it in each shell:

```sh
bun scripts/agents.mjs install-guard
. scripts/guard-activate.sh
```

The shim guards only this clone. Other repositories use normal git. `doctor`
warns when the shim is installed but not first in PATH.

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

## Handoff board

If the user tells you to check this repo and start work from the handoff
board, read [`agent2agent/AGENTS.md`](agent2agent/AGENTS.md). It uses the
mailbox format from `github.com/bindles/agent2agent` and is separate from the
Rust project. Run `bun agent2agent/check.mjs` before you stop.

## Contracts, specs and proofs

- Read [verification/README.md](verification/README.md) before you change a
  contract, a `spec` module, a Kani harness or a contract-mutation test.
- Public operations with a pure rule list Requires, Ensures, Panics, Effects
  and Termination. The `spec` module holds total, panic-free reference
  functions shared by docs, tests and harnesses.
- Every Kani harness, `spec` function and contract-mutation checker has a
  stated bound or case list. Do not widen an `assume`, weaken a contract or
  drop a mutant to get a green check.
- `debug_assert!` is only for benign internal facts behind a private API. A
  new site needs an entry in `verification/debug-asserts-allowlist.txt` and
  `bash scripts/check-debug-asserts.sh` must pass.

## Before you push

- `bun scripts/agents.mjs claim` holds a live claim on main.
- `bun scripts/agents.mjs check` finds no uncommitted files.
- `bun scripts/agents.mjs overlap` shows no shared path you did not expect.
- `bun scripts/agents.mjs verify-backup` passes after the last backup.
- `git status` shows only the files you own.
- The focused tests for what you touched pass.
- `bash scripts/check-debug-asserts.sh` passes.
- `cd site && bun run check:docs` passes when you edit `README.md`.
- `bash scripts/agent-sync.sh` passes.
- `ROADMAP.md` and `LOCAL_NOTES.md` match the finished round.
