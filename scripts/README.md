# Scripts

These are the checks that need a real process or a real browser, so they live
outside `cargo test`.

## `agents.mjs`

Keeps work safe when several agents share the repository. It never edits a
file and never moves another agent's branch.

| Command | What it does |
|---|---|
| `status` | Lists every worktree with its branch, dirty files, ahead/behind counts and upstream. |
| `check` | Fails when the current worktree has uncommitted files or another agent's live claim. |
| `overlap` | Lists changed paths per worktree and marks a path changed in two or more. |
| `claim [--worktree PATH] [--agent NAME] [--minutes N]` | Takes or refreshes a worktree claim. `--check` only tests it. Main needs a live claim to merge or push. |
| `release [--worktree PATH]` | Drops your claim. |
| `doctor [--max-backup-hours N] [--max-watch-age N]` | Checks the hooks, `core.hooksPath`, guard, watch heartbeat, last successful snapshot per worktree, login task, backup age, bundle SHA, restore drill age, off-disk copy and free disk space. Exits 1 on a fault. |
| `guard -- [git] <args>` | Saves the target, then runs a destructive git command. Stops if the save fails. |
| `snapshot [--all] [--worktree PATH]` | Saves tracked and untracked files as a commit under `refs/agents/snapshots/<branch>/<time>`. |
| `snapshot --prune [--keep-days N]` | Deletes snapshot refs older than N days (default 14), only after a newer verified backup. |
| `watch [--minutes N]` | Snapshots every worktree every N minutes (default 10) and 30 seconds after a file change. It exits when another watch is alive. |
| `backup [--out DIR] [--copy-to DIR] [--keep N] [--push] [--remote NAME]` | Snapshots every worktree, writes a bundle of every ref, a manifest and a SHA-256 file, then verifies the bundle. A copy goes to DIR, and DIR is remembered. `--keep N` prunes older bundles and copies. `--push` sends `refs/agents/*` to a private remote. |
| `verify-backup [--bundle PATH]` | Clones a bundle into a temp folder and checks a snapshot ref and a known file for each worktree in the manifest. |
| `list` | Shows the newest snapshots and bundles. |
| `restore <ref> [dir]` | Checks a snapshot out in a new detached worktree. |
| `install-hooks` | Writes shared wrappers in `.git/hooks` that call `.githooks/`, so every worktree of the clone is covered. |
| `install-guard` | Writes a `git` shim in `.git/agents/bin` that guards this clone. |
| `install-watch [--remove]` | Registers a user-level Windows task that starts `watch` at login, and starts it now. `--remove` stops the task and its watch. |

The snapshot commit is built with a temporary index, so `git status` and the
files do not change. Ignored files are not included. A backup is written in
`agent-backups/` in the project folder; the bundle holds every branch, tag and
snapshot, including branches that are not on a remote. Run `backup --copy-to
DIR` once to write a checked copy on another disk; later backups use the same
destination. Set `AGENTS_BACKUP_COPY` to override it without changing the saved
value. `doctor` fails when the copy is missing, on the same disk, or has a bad
SHA-256. On Windows it compares physical disk numbers when Windows reports
them, and falls back to drive letters. A second partition on one physical disk
can otherwise pass as off-disk.

`backup` verifies the new bundle and its snapshots before it reports success.
`verify-backup` repeats the check from the bundle alone, including one snapshot ref for each worktree in the manifest. `backup --keep 7`
keeps the newest seven bundles and their copies. `snapshot --prune
--keep-days 14` deletes old snapshot refs only after a newer verified backup
exists. `backup --push --remote <private-remote>` pushes `refs/agents/*`; use
it only for a private repository. `doctor` also fails when the backup or copy
disk has less than 1 GB free.

The hooks in `.githooks/` block a non-fast-forward push and a branch delete,
and save the old tip before a rebase. The pre-merge-commit hook refuses a merge into `main` without a claim. `install-hooks` writes shared wrappers in
`.git/hooks`, so every worktree of the clone is covered. Install them once per
clone.

`watch` writes a time stamp to `.git/agents/watch.json` after every tick. The
file also records the last successful snapshot and the last error for each
worktree. `doctor` fails when the process is gone, the stamp is old, a worktree
has no recent save, or an error is newer than the last save. A second `watch`
exits when it finds a live heartbeat. `watch` also polls the worktrees and
takes a snapshot 30 seconds after the last file change. Set
`AGENTS_WATCH_SETTLE_SECONDS` and `AGENTS_WATCH_POLL_SECONDS` to change the
delay. The timer stays as the fallback.

`install-watch` registers a user-level Windows task that starts `watch` at
login and starts it now. `doctor` checks that the task is enabled, starts
PowerShell, runs `watch-at-login.ps1`, has a logon trigger, and does not stop
when the computer is idle. Its output goes to `.git/agents/watch.log`. On
macOS or Linux, use a login script.

`AGENTS.md` has the rules for agents.

## Claims and overlap

`claim` writes `.git/agents/claims/<worktree>.json` with the agent name and a
30-minute limit. `check` refuses a worktree with another agent's live claim.
Run `claim` again before the limit to refresh it, and `release` when you stop.
Main needs a live claim before a merge or push; the pre-push hook refuses a
push to `main` without one, and the pre-merge-commit hook and the guard refuse a merge into `main` without one.

`overlap` lists the changed paths in every worktree and marks a path changed in
two or more. Use it before a merge.

## `guard` and `install-guard`

`guard` saves the right target before a destructive Git command, then runs the
command. If the save fails, the command does not run.

| Command | Saved before it runs |
|---|---|
| `reset --hard` / `reset --merge` | The current worktree (tracked and untracked files). |
| `clean -f` (with `-d` or not) | The current worktree. |
| `checkout` (any form, including `checkout .`) | The current worktree. |
| `restore` | The current worktree. |
| `stash clear` / `stash drop` | Every stash commit under `refs/agents/stashes/`. |
| `branch -D` / `branch --delete` | The branch tip under `refs/agents/deleted-branches/`. |
| `worktree remove --force` | The target worktree. |

`clean -x` and `clean -X` are refused because snapshots do not include ignored
files. Set `AGENTS_ALLOW_IGNORED_CLEAN=1` only if you accept that loss.
`worktree remove --force` is refused when the target has ignored files; set
`AGENTS_ALLOW_IGNORED_REMOVE=1` only if you accept that loss. A merge into `main` is refused without a live claim; the guard covers `--no-commit` and a fast-forward.

For plain `git` commands, install the shim once and put it first in the shell:

```sh
bun scripts/agents.mjs install-guard
. scripts/guard-activate.sh
```

`git reset --hard` and the other commands above then run through the guard. The shim checks the repository and guards only this clone. Other repositories use
normal git. `doctor` checks that the shim is installed and warns when it is not
first in PATH.

## `browser-gate.mjs`

Runs the generated application in a real browser and proves the promises of
`iron dev --refresh` with no manual refresh:

The gate scaffolds a few extra routes into the generated app before it
starts: `/about`, `/csp` (`default-src 'none'`), `/csp-open`
(`default-src 'none'; style-src 'unsafe-inline'; connect-src 'self'`) and the
immutable-cached `/gate-immutable.js`. The controller additions go in a second
plain `impl HomeController` block, because the `#[iron::controller]` macro only
takes the REST action names.

| Step | What it proves |
|---|---|
| `initial-load` | `/` is up through the proxy, the client is injected with a generation stamp |
| `cache-headers` | HTML and an immutable public script both answer `no-store`; the script sends the old body |
| `script-setup` | the page script, `/gate-immutable.js` and inline `<style>` load; three clicks register |
| `route-scoped-notice` | a home-view edit sends `paths: ["/"]` so `/about` makes no HTML fetch and stays alive |
| `unchanged-markup-noop` | identical markup on a clean baseline is a no-op (no reload, marker stays) |
| `css-tall-setup` | a tall stylesheet rule makes the page scrollable |
| `css-swap` | a stylesheet-only edit swaps the link and keeps the marker, clicks and scroll |
| `asset-reload-form-restore` | the immutable asset edit reloads; the form values, focus, selection, scroll and new asset body return; the password value is never stored |
| `removed-field-ignored` | removing a field from the template reloads cleanly; restore ignores its missing selector and still restores the other fields, focus and selection |
| `combined-markup-style` | a template and CSS edit in one scan (`markup-style`) shows both while marker, clicks and scroll survive |
| `inline-style-patch` | an inline `<style>` text edit patches in place and keeps marker, clicks and scroll |
| `template-content-patch` | `<template>` content patches through `template.content` while page state survives |
| `conditional-list-patch` | a keyed conditional section and list insert in place; clicks, form values, focus, selection, scroll and node identity survive |
| `conditional-toggle-patch` | removing and re-adding a keyed conditional block keeps the section and list node identity and page state |
| `reordered-list-patch` | a keyed reorder moves existing list nodes without duplicates and keeps item state |
| `cancel-reload-mid-stream` | cancelling a held reload read leaves the page whole, and a fresh reload patches exactly once |
| `cancel-focus-restore` | clicking Cancel removes the progress badge and returns focus, selection and scroll to the form field; restoring the template converges without losing state |
| `script-changed-reload` | an inline script change reloads with reason `script-changed` |
| `head-changed-reload` | a layout `<head>` change reloads with reason `head-changed` |
| `shape-changed-reload` | an added element reloads with reason `shape-changed` |
| `silent-stream-watchdog` | an open but silent EventSource trips the freshness watchdog and the client polls status |
| `fuzz-replay-drop-late-change` | the shortest fuzzer failure sequence drops the stream and ignores a late change frame on the closed socket |
| `csp-policy` | strict CSP gets one client hash, one overlay style hash and connect paths, never `unsafe-inline`; `/csp-open` keeps its policy unchanged |
| `csp-strict-inline-style-reload` | a strict CSP inline-style edit reloads safely with reason `no-baseline` |
| `csp-strict-overlay` | a compile error on the strict-CSP page shows a styled overlay; Copy and Dismiss work; compile recovery clears it |
| `csp-open-inline-style` | the `style-src 'unsafe-inline'` page patches an inline `<style>` edit in place |
| `slow-baseline-race` | an immediate edit during a slow baseline fetch converges safely |
| `trace-save-replay` | one forced asset reload is saved with the Save trace button; replaying the saved trace ends in the same state as the live client |
| `dev-log-reload-reasons` | the `iron dev` log shows each reported `Browser reload: <reason> (generation N)` line |
| `two-tabs-same-app` | two tabs on one app each patch a template once, swap a style once and full reload once on an asset edit; each keeps its own form values, focus and selection, and both reports use the generation reload id |

It edits real files, so it restores them in a `finally` block, including on a
failure. `--keep-edits` leaves them in place for debugging. Replacement files
are written at the app root and renamed in, so the watcher never sees a
temporary file in `views/` or `public/` and takes the wrong refresh lane.

### Work round R14 conditional-list-patch regression

The R14 Chromium failure at `conditional-list-patch` was a stale gate
expectation, not a lost click or a batched patch. `script-setup` clicks the
counter three times, and `template-content-patch` clicks it three more times
before the keyed insert; the gate still expected `Clicked 3 times` instead of
the real `Clicked 6 times`. The step failed before it edited the keyed insert.
The fix compares against `tplBefore.count` and still requires exactly six
clicks. The capture is
`crates/hotreload-axum/tests/fixtures/gate-r14-conditional-list-patch.json`
(failing state, DOM patch log, trace and status). Run the regression test with
`bun test scripts/browser-gate.test.mjs`.

The subsequent `cancel-reload-mid-stream` step exposed a real client bug:
clicking **Cancel** focused the button, and removing the progress badge left
focus on `<body>`. The client now returns focus to the element that had focus
before the progress badge appeared. The dedicated `cancel-focus-restore` step
checks focus, selection and scroll after Cancel, then converges the page.

Selectors, file paths and the title literals are in one marked block at the
top of the file. Change that block when the scaffold changes.

### Run it

It needs an application generated by `iron new`, an `iron` binary, and a
pinned Playwright outside the repository:

```sh
cargo build -p iron-cli
target/debug/iron new gate /tmp/gate-app --iron-path "$PWD/crates/iron"

mkdir -p /tmp/gate-tools && cd /tmp/gate-tools && npm init -y
npm install playwright@1.55.0
./node_modules/.bin/playwright install chromium firefox webkit

cd - && node scripts/browser-gate.mjs \
  --app-dir /tmp/gate-app \
  --iron target/debug/iron \
  --playwright-dir /tmp/gate-tools \
  --artifacts-dir /tmp/gate-artifacts \
  --server-log /tmp/gate-artifacts/server.log \
  --browser chromium \
  --port 3100
```

`--browser` accepts `chromium`, `firefox` or `webkit`. To attach to a server
you started yourself, pass `--base-url http://127.0.0.1:3100` and start it with
`PORT=3100 iron dev --refresh`.

The script starts `iron dev --refresh` and stops it at the end. On Windows it
kills the whole process tree, because the app executable holds a file lock that
would block the next build. On Unix a `SIGKILL` does not let the CLI reap its
child, so a hard kill can leave the application on its private port; stop the
CLI with Ctrl+C instead.

Exit status is 0 only when every step passes. It writes
`browser-gate-report.json` in `--artifacts-dir` and, on failure, prints
`FAIL <step>`, the last 80 lines of the server log, the live
`/__hotreload/status` value and a screenshot. On failure it also writes
`browser-gate-failure.json` with the failing page state, the DOM patch log
(`hotreload:progress` events) and the `/__hotreload/trace` document. On
Windows, `--iron target/debug/iron` resolves `iron.exe`, and the server is
stopped with `taskkill /T /F` before the gate returns. CI runs the gate on
Chromium, Firefox and WebKit, runs the generated-app and example gates on
Windows Chromium, and uploads the report, screenshot and server log on failure.

At the end of a run the gate prints one summary line block with the browser,
result, steps passed, steps skipped (each with its reason), steps failed when
any, and total time taken:

```
Summary
  Browser: chromium
  Result: PASS
  Steps passed: 30
  Steps skipped: 0
  Time taken: 15.7 s
```

A skipped step prints `SKIP <step>: <reason>` when it is reached, and the
summary lists `- <step>: <reason>` under `Steps skipped`. No current step is
Chromium-only or skipped; all 30 steps run on all three browsers.

### Per-browser support

Local run on Windows with Playwright 1.55.0 (Chromium 140.0.7339.16, Firefox
141.0, WebKit 26.0). Times are the summary's warm-app gate time; the first
start of a newly generated app adds about 75 s for the app build before the
gate begins.

| Browser | Result | Steps passed | Steps skipped | Time (warm) | Notes |
|---|---|---|---|---|---|
| Chromium | PASS | 30 | 0 | 51.7 s | Clipboard permission granted; all steps pass |
| Firefox | PASS | 30 | 0 | 35.3 s | Uses the selection copy fallback; all steps pass |
| WebKit | PASS | 30 | 0 | 31.9 s | Uses the selection copy fallback; all steps pass |

No browser failed a step in this run, so there are no browser-specific skips
and no Chromium-only steps. All three browsers pass every step; the times vary
with host load. The run was on 2026-12-24 (Playwright 1.55.0, Windows).

### Limits

- The overlay carries the tail of the compiler output. The gate checks that
  the overlay has a non-empty message and styled layout; it does not assert an
  exact diagnostic, which rustc may reword between releases.
- The gate edits `views/home/index.html.erb` and
  `src/controllers/home_controller.rs` by exact text. A scaffold change must
  update the block at the top of the script.

## `hotreload-trace-replay.mjs`

Replays a saved trace file or a live `GET /__hotreload/trace` URL against the browser client state model and prints each transition plus a summary. It exits non-zero when the model forbids a transition, the URL cannot be read or the final state does not match `expected_final`. It also exports `replayTrace()`, `loadTrace()`, `formatReplay()`, `formatSummary()`, `eventTypeOf()` and `parseTraceTag()` for tests.

```sh
node scripts/hotreload-trace-replay.mjs crates/hotreload-axum/tests/fixtures/trace-r11-stale-generation.json
node scripts/hotreload-trace-replay.mjs http://127.0.0.1:3000/__hotreload/trace
```

The fixtures are `trace-r11-stale-generation.json` and `trace-r11-late-socket.json`. The Bun tests are in `crates/hotreload-axum/tests/trace_replay.test.mjs`; `HOT_RELOAD.md` has the tag format, the Save trace flow and limits.

## `hotreload-cli-gate.mjs`

Starts the generic `hotreload` CLI with `--library`, `--watch`, repeatable
`--markup` and `--refresh` lanes against `examples/hot-reload/guest`, then
opens `/page` in a real browser:

| Step | What it proves |
|---|---|
| `markup-edit-keeps-script-state` | a `--markup` template edit patches in place, keeps marker and clicks, and status `change` is `markup` |
| `refresh-edit-reloads-with-asset-change` | a `--refresh` asset edit reloads, status `change` is `asset`, and `last_reload.reason` is `asset` |

Build `cargo build -p hotreload-cli -p hotreload-demo-guest` first, then run:

```sh
node scripts/hotreload-cli-gate.mjs \
  --playwright-dir /tmp/gate-tools \
  --artifacts-dir /tmp/cli-gate-artifacts \
  --browser chromium
```

Options include `--hotreload PATH`, `--library PATH`, `--browser`, `--timeout`
and `--keep-temp`. It writes `cli-gate-report.json` and a screenshot on failure.

## `hello-hot-reload-gate.mjs`

Runs `examples/hello-hot-reload` through the same `iron dev --refresh` server
helper as `browser-gate.mjs` and checks the four edits the example asks a new
person to make:

| Step | What it proves |
|---|---|
| `initial-load` | the example page and refresh client load on `/` |
| `text-change` | a template text edit patches in place and keeps the form value and marker |
| `style-change` | a stylesheet edit swaps styles in place and changes the computed accent color |
| `keyed-insert` | adding a `data-key` list item keeps existing item nodes, item state and the form value |
| `form-reload` | a `public/` asset edit does a full reload, reruns the asset and restores the form value |

Build `iron` first, then run:

```sh
cargo build -p iron-cli
node scripts/hello-hot-reload-gate.mjs \
  --iron target/debug/iron \
  --playwright-dir /tmp/gate-tools \
  --artifacts-dir /tmp/example-gate-artifacts \
  --server-log /tmp/example-gate-artifacts/server.log \
  --browser chromium
```

It sets `CARGO_TARGET_DIR` to the repository `target` so `iron dev` finds the
example binary. It writes `hello-hot-reload-gate-report.json`, restores the
edited files in a `finally` block and accepts `--app-dir`, `--port` and
`--keep-edits`.

## `agent-sync.sh`

Fails when the current branch does not contain `origin/main`, and warns about
uncommitted files. Run it before work and before a push.

## Workflows

- `.github/workflows/browser-gate.yml` runs the browser gate on Chromium,
  Firefox and WebKit against a freshly generated app, runs the `hotreload-cli`
  markup lane, runs the `hello-hot-reload` example gate on Chromium, and runs
  `windows-hot-reload-tests` on `windows-latest` (cargo test set, the four Bun
  test files, the Chromium browser gate and the example gate).
- `.github/workflows/bench.yml` runs the worker-swap and auth benchmarks on
  Ubuntu, macOS and Windows, and uploads each output as an artifact.
- `.github/workflows/ci.yml` runs the `hotreload-cabi` staging, staged-load and
  swap tests on Ubuntu and macOS, including the source-path replacement test.
  It also runs `bun test scripts/agents.test.mjs`.

A benchmark job fails only when a benchmark exits non-zero. A slow machine
changes the numbers, not the result.
