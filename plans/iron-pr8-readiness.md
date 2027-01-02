# PR #8 readiness check (read-only prep)

Date: 2026-12-29. Repo: `iron-hotreload/`. PR #8: `fix/iron-review-batch` -> `main`, tip `6bc25cee`.
Base `main` = `b041588e`. No cargo build, no test run, no merge, no branch edit in this check.
Checks used: full `git diff main...HEAD` (9 files), `git diff --check` (clean),
`bun render-docs.mjs --check` (passes), `git merge-tree` simulations (no merge run).

## 1. Files in PR #8 and the four checks

Each file is checked for: no new `unsafe`, no panic on a missing key, no changed public API without a doc line, docs match code.

- **`.gitattributes`** — adds `text eol=lf` for `site/public/robots.txt`, `sitemap.xml` and `llms.txt`.
  - no new unsafe: PASS (not code). no panic on missing key: PASS (not code). public API doc: PASS (not code).
  - docs match code: PASS. The three files exist and match `site/docs-registry.mjs`; `render-docs --check` passes.

- **`README.md`** — brings the batch README edits: i18n `scope:`/`default:` chain said supported, FileBus same-length rotation said detected, password never written back, `number_field` step.
  - no new unsafe: PASS (not code). no panic on missing key: PASS (not code). public API doc: PASS (password and `number_field` lines match the helper docs).
  - docs match code: **FAIL on this branch.** Branch code has old `iron-i18n` (`translate_in(..., default: Option<&str>)`) and no same-length rotation detection. Both claims are true only after `feat/iron-batch-1` merges.

- **`HOT_RELOAD.md`** — brings batch edits: `watch.rt` link; two Windows sections now say 2 s window without creation time; E4 cites `c9208893`; adds the E6/`Bytes` section marked "not merged".
  - no new unsafe: PASS (not code). no panic on missing key: PASS (not code). public API doc: PASS (the E6 section names the public type change and the `.into()` migration).
  - docs match code: **FAIL on this branch.** `crates/hotreload/src/watch.rs` still has `created: Option<SystemTime>` and the Windows created-time tests, while the edited paragraphs say creation time is not used. True only after the batch (which drops the stamp) merges.

- **`crates/iron-view/src/helpers.rs`** — adds dispatch entries and `password_field` (value never echoed), `email_field`, `number_field` with step, shared `typed_field`; adds tests; expands the `t` helper doc.
  - no new unsafe: PASS (0 added `unsafe` lines).
  - no panic on missing key: PASS. `translate_helper` still uses `?` and returns the missing marker; new helpers use `get` and `Option`, no indexing; `field_attributes` returns `None`; no `unwrap`/`expect` outside tests and doc tests.
  - public API doc: PASS. New `pub fn`s each have a doc line and doc test; `text_field` keeps its signature.
  - docs match code: **FAIL (partial, on purpose).** The `t` doc lists the optional sixth `scope` argument and the new `translate_in` slice form, but branch code reads five arguments and the old `default: Option<&str>`. The text is ready for either pick and is true after one is chosen, not against today's code.

- **`crates/iron/src/view/helpers.rs`** — same mirror changes as `iron-view` (dispatch, helpers, tests, `t` doc).
  - no new unsafe: PASS (0 added). no panic on missing key: PASS. public API doc: PASS.
  - docs match code: **FAIL (partial, on purpose)** for the same `t` doc reason.

- **`docs/HANDOFF.md`** — corrected 14-branch merge order, batch hash `df75fa9c`, check:docs state, demo re-checkout note, main hash `b041588e`, E4 wording.
  - no new unsafe: PASS (not code). no panic on missing key: PASS (not code). public API doc: PASS (not code).
  - docs match code: PASS. `check:docs` passes here; the demo re-checkout note matches the batch guard in `crates/up/tests/demo_files.rs`.

- **`site/public/docs/hot-reload.html`** — regenerated from `HOT_RELOAD.md`.
  - no new unsafe: PASS (not code). no panic on missing key: PASS (not code). public API doc: PASS (not code).
  - docs match code: **FAIL** — matches its source page (good) but inherits the `HOT_RELOAD.md` created-time mismatch on this branch.

- **`site/public/docs/readme.html`** — regenerated from `README.md`.
  - no new unsafe: PASS (not code). no panic on missing key: PASS (not code). public API doc: PASS (not code).
  - docs match code: **FAIL** — matches its source page (good) but inherits the `README.md` i18n/rotation mismatch on this branch.

- **`site/public/docs/roadmap-2.html`** — regenerated; diff is indentation only (42 lines each way).
  - no new unsafe: PASS (not code). no panic on missing key: PASS (not code). public API doc: PASS (not code).
  - docs match code: PASS. Matches its source; `render-docs --check` passes.

**Result:** unsafe PASS for all 9 files. Panic on missing key PASS for all. Public API doc PASS for all. "Docs match code" has 6 fails, all from one cause: PR #8 carries batch docs (and two regenerated pages) while its code is `main`'s code. They become true when `feat/iron-batch-1` lands; do not merge PR #8 to `main` alone and deploy those docs before the batch.

## 2. Merge steps for Nick (copy these in order)

Simulated with `git merge-tree` on 2026-12-29: `main` + `feat/iron-batch-1` is clean; `main` + `fix/iron-review-batch` is clean; the two together conflict in 5 files (listed in step 5). Not run here.

**Step 0 — prepare (clean tree)**
```sh
git fetch origin
git status --short          # expect: no output
git switch main
git pull --ff-only origin main
git switch -c land/iron-batch-1
```
Expect: `Switched to a new branch 'land/iron-batch-1'`.

**Step 1 — merge the integration branch (one merge, clean)**
```sh
git merge --no-ff origin/feat/iron-batch-1 -m "Merge feat/iron-batch-1"
git status --short          # expect: no output
```
Expect: `Merge made by the 'ort' strategy.` No conflict. If Git reports a conflict, stop and send the file list.

**Step 2 — fix the demo CRLF problem now, before any build or test**
The batch adds `*.up text eol=lf` and `crates/up/demo/** text eol=lf`, but an existing autocrlf checkout keeps the four unchanged demo files as CRLF. Re-checkout them:
```sh
git checkout -- crates/up/demo
git ls-files --eol crates/up/demo
```
Expect: four lines, each with `i/lf` and `w/lf`. If any line shows `w/crlf`, stop: the batch `.gitattributes` rule is missing (`git show HEAD:.gitattributes`).
Quick guard check:
```sh
cargo test -p iron-up --test demo_files
```
Expect: `test result: ok. 2 passed; 0 failed` (tests `demo_files_match_canonical_printing`, `demo_coverage_is_measured_and_complete_for_the_demo`).

**Step 3 — merge PR #8**
```sh
git merge --no-ff origin/fix/iron-review-batch -m "Merge PR #8: batch review fixes"
```
Expect conflicts in exactly these 5 files: `HOT_RELOAD.md`, `docs/HANDOFF.md`, `site/public/docs/readme.html`, `crates/iron-view/src/helpers.rs`, `crates/iron/src/view/helpers.rs`. `README.md`, `.gitattributes` and `hot-reload.html` auto-merge.

Keep PR #8's docs:
```sh
git checkout --theirs -- HOT_RELOAD.md docs/HANDOFF.md site/public/docs/readme.html
```
Expect: no output (`--theirs` is PR #8 during this merge).

**Step 4 — resolve the two helper files by hand**
Open each of `crates/iron-view/src/helpers.rs` and `crates/iron/src/view/helpers.rs`, remove the conflict markers, and keep:
- from the batch: `url_field`, `tel_field` functions and their two dispatch lines `"url_field"` / `"tel_field"`;
- from PR #8: `typed_field` with `echo_value` (password value empty), `password_field`, `email_field`, `number_field` with `step`, and the new `t` doc.

Check the result:
```sh
grep -n 'fn url_field\|fn tel_field\|echo_value\|"url_field"\|"tel_field"' crates/iron-view/src/helpers.rs crates/iron/src/view/helpers.rs
```
Expect: each file shows both functions, both dispatch lines, and `echo_value`.
```sh
git add HOT_RELOAD.md docs/HANDOFF.md site/public/docs/readme.html crates/iron-view/src/helpers.rs crates/iron/src/view/helpers.rs
git merge --continue
git status --short          # expect: no output
```
Expect: merge commit made; `git log --oneline -3` shows the PR #8 merge, its parent, and the batch merge.

**Step 5 — docs check and fix any generated page**
```sh
cd site
bun install
bun run check:docs
```
Expect: `documentation pages, sitemap and llms.txt are current`. If it names a stale page:
```sh
bun run docs
bun run check:docs
git add public/docs
git commit -m "docs: regenerate site pages after merge"
```
Expect: same "are current" line and an empty `git status --short`.

**Step 6 — full checks, then push**
```sh
cd ..
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace -j 2
```
Expect: fmt no diff; clippy no warning; test lines end `0 failed`.
```sh
git push -u origin land/iron-batch-1
```
Expect: new branch pushed; open a PR from `land/iron-batch-1` to `main` (or push `main` directly only if you work on `main`).

Note: merging PR #8 first (`git merge --no-ff origin/fix/iron-review-batch`) is also clean from current `main`. If you do that, do steps 2, 3 (conflicts the same, sides swapped: PR #8 is "ours", batch is "theirs"), and 4 after the batch merge, and do not deploy docs until both are in.

## 3. The 4 decisions Nick still owes

1. **Created-time stamp (review item 2, batch commit `22e9a89d`).**
   Choice: keep main's Windows creation-time stamp and its three tests, or merge the batch as it stands and drop it.
   Keep: an atomic replace with a restored old mtime is still caught on Windows; `22e9a89d` and its test deletions must come out of the batch. Drop: batch merges unchanged; an old-mtime atomic replace is missed again on Windows.

2. **E6 / `Bytes` body type (review item 7, batch bytes commits).**
   Choice: accept the public type change (`Request.body`, `Response.body`, stream bodies `Vec<u8>` -> `bytes::Bytes`) and update the docs, or keep `Vec<u8>` and drop the bytes commits.
   Accept: callers add `.into()` / `Bytes::from` and `.to_vec()`; `HOT_RELOAD.md` and HANDOFF must say E6 is merged. Keep old: no caller breaks; drop the bytes commits and keep "E6 not merged".

3. **i18n `translate_in` public API (review item 8, batch commits `2ce1006a`, `be13d15a`).**
   Choice: take the new signature `defaults: &[&str]` plus `scopes: &[&str]`, or keep `default: Option<&str>` and add separate functions for chain and scope.
   New: external callers update (`&[default]` or `&[]`, scopes `&[]`). Old: no caller breaks, but chain and scope move to new functions, and README/I18N need that split.

4. **Branch history cleanup (review item 12; details and commands in `plans/iron-branch-cleanup.md`).**
   Choice: rewrite `feat/clippy-clean` (drop duplicate `ad84e37e` on `e54cc0eb`) and `fix/iron-mail-clippy` (rebase on `main` to drop four stray merges), or leave history and merge as is or cherry-pick `0fbae110`.
   Rewrite: clean single-commit history, but needs `--force-with-lease`, new hashes in HANDOFF/batch, and a batch rebuild. Leave: merging `fix/iron-mail-clippy` as it stands pulls the created-time drop and the E6 bytes commits early; safe only if merged last or replaced by cherry-pick.
