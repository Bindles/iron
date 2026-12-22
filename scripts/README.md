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

| Step | What it does | What it proves |
|---|---|---|
| `initial-load` | opens `/` and waits for the heading | the app is up through the refresh proxy and the client was injected |
| `template-edit` | appends a marker to `views/home/index.html.erb` | a template edit reaches the page |
| `script-setup` | appends a counter button, an inline page script and a copy element | the page script loads and counts three clicks |
| `script-template-patch` | changes only the copy element's text | the text patches in place; the click count and page marker survive, so there was no reload |
| `script-asset-reload` | edits a non-CSS file under `public/` | the page reloads and its script starts over even though the HTML is unchanged |
| `script-structure-reload` | appends another element | the page reloads; the new element shows and the script starts over |
| `css-scroll-setup` | appends a tall rule, scrolls to 300 px | the page is scrollable, so the next check means something |
| `css-swap` | clicks the counter three times, then appends a background rule | the new style applies, the stylesheet link is rewritten, the page object, click count and scroll position survive, so there was no reload |
| `script-patch-after-css` | changes only the copy element's text again | the text patches in place after a CSS swap; the click count, page marker and scroll position survive |
| `rust-edit` | changes the title literal in `src/controllers/home_controller.rs` | a Rust edit reaches the page after the child restarts |
| `compile-error` | appends a syntax error | the overlay appears and the old page keeps serving |
| `compile-recovery` | restores every file | the overlay clears and the page reloads |

It edits real files, so it restores them in a `finally` block, including on a
failure. `--keep-edits` leaves them in place for debugging. Replacement files
are written at the app root and renamed in, so the watcher never sees a
temporary file in `views/` or `public/` and takes the wrong refresh lane.

Selectors, file paths and the two title literals are in one marked block at the
top of the file. Change that block when the scaffold changes.

### Run it

It needs an application generated by `iron new`, an `iron` binary, and
Playwright outside the repository:

```sh
cargo build -p iron-cli
target/debug/iron new gate /tmp/gate-app --iron-path "$PWD/crates/iron"

npm --prefix /tmp/gate-tools install playwright
/tmp/gate-tools/node_modules/.bin/playwright install chromium

node scripts/browser-gate.mjs \
  --app-dir /tmp/gate-app \
  --iron target/debug/iron \
  --playwright-dir /tmp/gate-tools \
  --port 3100
```

To attach to a server you started yourself:

```sh
cd /tmp/gate-app && PORT=3100 iron dev --refresh
node scripts/browser-gate.mjs --app-dir /tmp/gate-app --base-url http://127.0.0.1:3100 --playwright-dir /tmp/gate-tools
```

The script starts `iron dev --refresh` and stops it at the end. On Windows it
kills the whole process tree, because the app executable holds a file lock that
would block the next build. On Unix a `SIGKILL` does not let the CLI reap its
child, so a hard kill can leave the application on its private port; stop the
CLI with Ctrl+C instead.

Exit status is 0 only when every step passes. A failure prints `FAIL <step>`,
the last 80 lines of the server log, the live `/__hotreload/status` value and
a screenshot under `--artifacts-dir`.

### Limits

- The overlay carries the tail of the compiler output. The gate checks that
  the overlay has a non-empty message; it does not assert an exact diagnostic,
  which rustc may reword between releases.
- The gate edits `views/home/index.html.erb` and
  `src/controllers/home_controller.rs` by exact text. A scaffold change must
  update the block at the top of the script.

## `agent-sync.sh`

Fails when the current branch does not contain `origin/main`, and warns about
uncommitted files. Run it before work and before a push.

## Workflows

- `.github/workflows/browser-gate.yml` runs the script on `ubuntu-latest`
  against a freshly generated app.
- `.github/workflows/bench.yml` runs the worker-swap and auth benchmarks on
  Ubuntu, macOS and Windows, and uploads each output as an artifact.
- `.github/workflows/ci.yml` runs the `hotreload-cabi` staging, staged-load and
  swap tests on Ubuntu and macOS, including the source-path replacement test.
  It also runs `bun test scripts/agents.test.mjs`.

A benchmark job fails only when a benchmark exits non-zero. A slow machine
changes the numbers, not the result.
