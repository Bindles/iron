#!/usr/bin/env sh
# Fail when this branch does not contain the current origin/main.
# Run it before you start work and again before you push.
set -eu

git fetch origin --prune --tags

branch=$(git rev-parse --abbrev-ref HEAD)
if [ "$branch" = "HEAD" ]; then
  echo "agent-sync: detached HEAD. Check out a branch first." >&2
  exit 1
fi

if ! git merge-base --is-ancestor origin/main HEAD; then
  echo "agent-sync: $branch does not contain origin/main." >&2
  echo "  Merge it before you work or push:" >&2
  echo "    git merge origin/main" >&2
  exit 1
fi

if [ -n "$(git status --porcelain)" ]; then
  echo "agent-sync: warning: uncommitted changes:" >&2
  git status --short >&2
fi

echo "agent-sync: $branch contains origin/main ($(git rev-parse --short origin/main))."
