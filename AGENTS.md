# Agent rules

Read this before you change the tree. These rules keep every agent on the
current code.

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

- `git status` shows only the files you own.
- The focused tests for what you touched pass.
- `cd site && bun run check:docs` passes when you edit `README.md`.
- `bash scripts/agent-sync.sh` passes.
