# Iron open pull requests on GitHub (read-only)

Date: 2026-12-29. Repo: `Bindles/iron`. Source: GitHub API (`state=open`, 7 PRs) plus prior `git merge-tree` checks. No build, no tests, no merge, no branch edits.

## PR #8: the 4 open decisions (Nick answers here)

1. **Created-time stamp (`22e9a89d`)**: keep main's Windows creation-time stamp and its 3 tests, or merge the batch as is and drop it?
   Keep = catches old-mtime atomic replace on Windows, remove `22e9a89d` from the batch. Drop = batch unchanged, old-mtime atomic replace is missed again on Windows.
2. **E6 / `Bytes` body type (bytes commits)**: accept the public change (`Request.body`, `Response.body`, stream bodies `Vec<u8>` -> `bytes::Bytes`) and update the docs, or keep `Vec<u8>` and drop the bytes commits?
   Accept = callers add `.into()` / `Bytes::from` / `.to_vec()`; docs must say E6 is merged. Keep old = no caller breaks; docs keep "E6 not merged".
3. **i18n `translate_in` API (`2ce1006a`, `be13d15a`)**: take the new signature `defaults: &[&str]` plus `scopes: &[&str]`, or keep `default: Option<&str>` and add separate functions for chain and scope?
   New = external callers update (`&[default]` or `&[]`, scopes `&[]`). Old = no caller breaks; chain and scope move to new functions, README/I18N need that split.
4. **Branch history cleanup (`plans/iron-branch-cleanup.md`)**: rewrite `feat/clippy-clean` (drop duplicate `ad84e37e`) and `fix/iron-mail-clippy` (rebase to drop 4 stray merges), or leave history and merge as is / cherry-pick `0fbae110`?
   Rewrite = clean history, needs `--force-with-lease`, new hashes in HANDOFF/batch, batch rebuild. Leave = merging `fix/iron-mail-clippy` as is pulls the created-time drop and E6 bytes early; safe only if merged last or cherry-picked.

## Every open PR (7)

| PR | Branch | State | Waits on |
|---|---|---|---|
| #3 | `feat/contract-spec-kani` | Open, not draft, stale (base `34cf2eb`, idle since 2026-12-24) | Rebase onto current `main` (conflicts in `deep-checks.yml`, `AGENTS.md`, `TESTING.md`, `crates/hotreload/src/loader.rs` and more) plus a Linux Kani run; or close it. |
| #6 | `feat/hotreload-html` | Open, not draft, ready; clean vs `main` `b041588e` | Nothing; merge. Only overlap is `HOT_RELOAD.md` / `hot-reload.html` with PR #8, so the second of the two needs a small rebase. |
| #7 | `feat/iron-dev-classify` | Open, not draft, needs rebase | Rebase onto current `main` (conflicts in `TESTING.md`, `verification/kani/Cargo.lock`, `Cargo.toml`, `src/lib.rs` after the CSP merge); or close it and use draft #9 instead. |
| #8 | `fix/iron-review-batch` | Open, not draft, clean vs `main` `b041588e` | Nick's answers to the 4 decisions at the top of this file, then the merge steps in `plans/iron-pr8-readiness.md`. |
| #9 | `fix/hotreload-csp-rebased` | Open, draft, ready for review; rebased on `main` `b041588e`, conflicts resolved | Review, and Nick's choice between #9 and #7 (same commits; #7 stays open until then). |
| #10 | `fix/docs-render-stale` | Open, draft, docs only; regenerates stale `roadmap-2.html` | Nothing; mark ready and merge. |
| #11 | `docs/batch-changelog` | Open, draft, docs only; batch changelog + regenerated `changelog.html` | Nothing; mark ready and merge. |

## Can merge with no risk (ready now)

- **#6**: clean against `main`; only the known small doc rebase with #8 after it lands.
- **#10**: docs only; fixes the one stale rendered page (`roadmap-2.html`) so `render-docs --check` passes on `main`.
- **#11**: docs only; adds the batch changelog entry and updates `changelog.html`; no code change.

Not yet safe: #9 (draft, needs review and the #7 decision), #8 (waits on 4 decisions), #7 and #3 (conflict with `main`).

## Check result (2026-12-29)

`cd site && bun render-docs.mjs --check` exits 1 with only: `stale: site/public/docs/roadmap-2.html` (1 generated file stale). All other pages, sitemap and `llms.txt` are current. PR #10 fixes it. `changelog.html` is current on branch `docs/batch-changelog` (PR #11).

## Overlap notes

- #6 and #8 both edit `HOT_RELOAD.md` and `site/public/docs/hot-reload.html`; whichever lands second needs a small rebase. No content decision needed.
- #8 and batch `feat/iron-batch-1` overlap in the two helper files and docs; #8 is the review fixes for the batch (see `plans/iron-pr8-readiness.md`).
- #3 and #7 both touch `verification/kani/`, `TESTING.md` and workflow files, and compete with the CSP core on `main`; merge after a rebase.
