#!/bin/sh
# Put the guarded git shim first in PATH for this shell.
# Install it once with: bun scripts/agents.mjs install-guard
common=$(git rev-parse --path-format=absolute --git-common-dir) || exit 1
bin="$common/agents/bin"
if command -v cygpath >/dev/null 2>&1; then
  bin=$(cygpath -u "$bin")
fi
if [ ! -x "$bin/git" ]; then
  echo "guard: run 'bun scripts/agents.mjs install-guard' first" >&2
  exit 1
fi
PATH="$bin:$PATH"
export PATH
echo "guard: guarded git is first in PATH" >&2
