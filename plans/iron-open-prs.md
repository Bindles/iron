# Iron open pull requests (read-only)

Date: 2026-12-29. Repo: `Bindles/iron`. No build, no tests, no merge, no branch edits, no deploy.

## Waiting on Nick

- **D1 created-time stamp:** keep main's Windows stamp (A) or drop it (B)?
- **D2 E6 / `Bytes`:** accept `bytes::Bytes` bodies (A) or keep `Vec<u8>` (B)?
- **D3 i18n `translate_in`:** take the new signature (A) or keep the old one and add new functions (B)?
- **D4 branch history:** rewrite `feat/clippy-clean` and `fix/iron-mail-clippy` (A) or leave history as is (B)?
- **Merge #6 yes:** `feat/hotreload-html` — 0 conflicts vs `main` (`b041588e`).
- **Merge #13 yes:** `fix/up-demo-line-endings` — fixes the `iron-up` demo line-ending test: forces LF for `crates/up/demo/` files (`d849ff20`), 0 conflicts vs `main`; clean-clone tests pass.
- **Merge #10 yes:** `fix/docs-render-stale` — docs only, fixes stale `roadmap-2.html`, 0 conflicts; merge before #11.
- **Merge #11 yes:** `docs/batch-changelog` — docs only, batch changelog + `changelog.html`, 0 conflicts; merge after #10.
- **#3 close or fix:** rebase `feat/contract-spec-kani` (9 files conflict, 26 hunks) plus Linux Kani run, or close it.
- **#7 close or fix:** rebase `feat/iron-dev-classify` (4 files conflict, 7 hunks), or close it and use draft #9.

## PR #8: the 4 open decisions, with code outcome

1. **Created-time stamp (`22e9a89d`)**
   - **A — keep main's stamp:** the batch must drop `22e9a89d` and its test deletions; main's 3 Windows creation-time tests stay, and an old-mtime atomic replace is still caught on Windows.
   - **B — drop the stamp:** batch code lands as is; the 3 Windows tests and the creation-time code in `crates/hotreload/src/watch.rs` are deleted, and an old-mtime atomic replace is missed again on Windows.
2. **E6 / `Bytes` body type (bytes commits)**
   - **A — accept `bytes::Bytes`:** `Request.body`, `Response.body` and stream bodies become `bytes::Bytes`, `Response::new` takes `impl Into<Bytes>`; callers add `.into()` / `Bytes::from` / `.to_vec()`; docs must say E6 is merged.
   - **B — keep `Vec<u8>`:** the bytes commits are dropped, no caller changes; docs keep "E6 not merged".
3. **i18n `translate_in` API (`2ce1006a`, `be13d15a`)**
   - **A — new signature:** `defaults: &[&str]` and `scopes: &[&str]` land; external callers change to `&[default]` or `&[]` and scopes `&[]`; `iron-notifications` already calls the new form.
   - **B — keep old signature:** `default: Option<&str>` stays and chain/scope move to separate new functions; no caller breaks, but README, `I18N.md` and the batch i18n code need that split.
4. **Branch history cleanup (`plans/iron-branch-cleanup.md`)**
   - **A — rewrite:** drop duplicate `ad84e37e` from `feat/clippy-clean` and rebase `fix/iron-mail-clippy` to drop 4 stray merges; needs `--force-with-lease`, new hashes in HANDOFF/batch, and a batch rebuild.
   - **B — leave history:** merge as is or cherry-pick `0fbae110`; merging `fix/iron-mail-clippy` as it stands pulls the created-time drop and E6 bytes early, so it is safe only last or as a cherry-pick.

## Merge readiness vs current `main` (`b041588e`)

Read-only check with `git merge-tree` and `git merge-file` hunk count.

| Branch | Conflicts | Files | One action left |
|---|---|---|---|
| `feat/hotreload-html` (#6) | 0 | none | Nick says yes, then merge first. |
| `fix/docs-render-stale` (#10) | 0 | none | Nick says yes, then merge before #11. |
| `docs/batch-changelog` (#11) | 0 | none | Nick says yes, then merge after #10 and keep #11's `plans/iron-open-prs.md`. |

All three branches are based on current `main` (`b041588e`). Each one merges clean on its own. #11 must merge after #10 (see the add/add note below).

## Dry rebase check for #3 and #7 (read-only, against `main` `b041588e`)

- **#3 `feat/contract-spec-kani` (base `34cf2eb`, head `94eb67ea`): 9 files conflict, 26 hunks.**
  - `.github/workflows/deep-checks.yml` — 1 hunk
  - `AGENTS.md` — 1 hunk
  - `TESTING.md` — 1 hunk
  - `crates/hotreload/src/loader.rs` — 4 hunks
  - `crates/hotreload/src/reloader.rs` — 8 hunks
  - `crates/hotreload/src/staging.rs` — 5 hunks
  - `verification/kani/Cargo.lock` — 3 hunks
  - `verification/kani/Cargo.toml` — 1 hunk
  - `verification/kani/src/lib.rs` — 2 hunks
- **#7 `feat/iron-dev-classify` (base `3713204`, head `c41c2e66`): 4 files conflict, 7 hunks.**
  - `TESTING.md` — 2 hunks
  - `verification/kani/Cargo.lock` — 1 hunk
  - `verification/kani/Cargo.toml` — 1 hunk
  - `verification/kani/src/lib.rs` — 3 hunks

No scratch branch was made or pushed. `main` was not touched.

## Ready-now merge commands for Nick (order: #6, then #10, then #11)

Run from the repo root on `main` with a clean tree (`git switch main && git fetch origin`):

1. **#6:** `git merge --no-ff origin/feat/hotreload-html -m "Merge PR #6: hotreload-html scanner and response guard"`
2. **#10:** `git merge --no-ff origin/fix/docs-render-stale -m "Merge PR #10: regenerate stale roadmap-2 docs"`
3. **#11:** `git merge --no-ff origin/docs/batch-changelog -m "Merge PR #11: iron review batch changelog"`

**Add/add note — merge order matters:** **PR #11 must merge after #10.** Both #10 and #11 add `plans/iron-open-prs.md` with different content. Because #6 adds no plans file, #6 merges clean, then #10 adds its copy clean, then #11 hits an add/add conflict in that one file (1 hunk). Keep **#11's version** of `plans/iron-open-prs.md`:

`git checkout --theirs plans/iron-open-prs.md && git add plans/iron-open-prs.md && git commit --no-edit`

Then run `cd site && bun run docs && bun run check:docs`.

## Every open PR (8)

| PR | Branch | State | Waits on |
|---|---|---|---|
| #3 | `feat/contract-spec-kani` | Open, not draft, stale (base `34cf2eb`, idle since 2026-12-24) | Rebase (9 conflicting files, 26 hunks) plus a Linux Kani run, or close it. |
| #6 | `feat/hotreload-html` | Open, not draft, ready; clean vs `main` | Nick's merge yes. Only overlap is `HOT_RELOAD.md` / `hot-reload.html` with #8. |
| #7 | `feat/iron-dev-classify` | Open, not draft, needs rebase | Rebase (4 conflicting files, 7 hunks), or close it and use draft #9. |
| #8 | `fix/iron-review-batch` | Open, not draft, clean vs `main` | Nick's D1–D4 answers, then the steps in `plans/iron-pr8-readiness.md`. |
| #9 | `fix/hotreload-csp-rebased` | Open, draft, ready for review; rebased on `main` | Review, and Nick's choice between #9 and #7. |
| #10 | `fix/docs-render-stale` | Open, draft, docs only; fixes stale `roadmap-2.html` | Nick's merge yes. |
| #11 | `docs/batch-changelog` | Open, draft, docs only; batch changelog + `changelog.html` | Nick's merge yes. |
| #13 | `fix/up-demo-line-endings` | Open, not draft, ready; clean vs `main` | Waits on Nick: one yes. |

## Can merge with no risk (ready now)

- **#6:** clean against `main`; only the known small doc rebase with #8 after it lands.
- **#10:** docs only; fixes the one stale rendered page (`roadmap-2.html`); one add/add note with #11 in `plans/iron-open-prs.md`.
- **#11:** docs only; adds the batch changelog entry and updates `changelog.html`; no code change.

Not yet safe: #9 (draft, review and the #7 decision), #8 (waits on D1–D4), #7 and #3 (conflict with `main`).

## Last docs check

`bun render-docs.mjs --check` exits 1 with only: `stale: site/public/docs/roadmap-2.html` (1 file stale); everything else current. PR #10 fixes it. `changelog.html` is current on PR #11.
