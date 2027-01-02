# Iron open pull requests on GitHub (read-only)

Date: 2026-12-29. Repo: `Bindles/iron` (`https://github.com/Bindles/iron`).
Source: GitHub API list for `state=open` plus each PR's commits and merge state.
No build, no tests, no merge, no branch edits.

Open PRs: 4 (#3, #6, #7, #8).

| PR | Branch | Last commit (UTC) | State |
|---|---|---|---|
| #3 | `feat/contract-spec-kani` | 2026-12-24 02:09 | **Stale.** Based on old main `34cf2eb`; conflicts with `main` in `deep-checks.yml`, `AGENTS.md`, `TESTING.md`, `crates/hotreload/src/loader.rs` and more. Idle since Dec 23. Needs a rebase (and Linux Kani run) or close. |
| #6 | `feat/hotreload-html` | 2026-12-28 22:16 | **Ready to merge.** Rebased on current main `b041588e`; GitHub says mergeable and clean. Touches `HOT_RELOAD.md` and `hot-reload.html`, which PR #8 also touches, so the second of the two needs a small rebase. |
| #7 | `feat/iron-dev-classify` | 2026-12-28 16:22 | **Not ready: needs rebase.** Conflicts with `main` in `TESTING.md`, `verification/kani/Cargo.lock`, `verification/kani/Cargo.toml`, `verification/kani/src/lib.rs` after the CSP merge on main. Recent work, not stale; small rebase then ready. |
| #8 | `fix/iron-review-batch` | 2026-12-29 12:20 | **Waits on Nick.** Branch is clean vs `main`; carries batch docs, and 4 decisions are open (created-time stamp, E6/Bytes, i18n `translate_in`, branch cleanup). See `plans/iron-pr8-readiness.md`. |

## Which is which

- **Ready to merge:** #6 (`feat/hotreload-html`). Clean against current `main`; only overlap is `HOT_RELOAD.md` / generated `hot-reload.html` with PR #8.
- **Waits on a decision:** #8 (`fix/iron-review-batch`) waits on Nick's 4 choices listed in `plans/iron-pr8-readiness.md` (created-time stamp, E6/Bytes body type, i18n `translate_in` signature, branch history cleanup).
- **Stale / needs rebase:** #3 (`feat/contract-spec-kani`) is stale (old base, conflicts, idle since Dec 23) — rebase or close. #7 (`feat/iron-dev-classify`) is recent but conflicts with current `main` after the CSP merge — needs a small rebase, not a close.

## Overlap with PR #8 and the review batch

- #6 and #8 both edit `HOT_RELOAD.md` and `site/public/docs/hot-reload.html`; whichever lands second needs a small rebase. No content decision needed.
- #8 and the batch (`feat/iron-batch-1`) overlap in the helper files and docs; #8 is the review fixes for the batch (see `plans/iron-pr8-readiness.md`).
- #3 and #7 both touch `verification/kani/`, `TESTING.md` and workflow files, so they compete with each other and with the CSP core already on `main`; merge them after a rebase.


## Open PRs now (3-line summary)

- #6 ready to merge; #9 draft rebased copy of #7, ready for review.
- #8 waits on Nick's 4 decisions; #10 draft, docs only (stale roadmap-2.html).
- #3 stale; #7 replaced by #9, stays open until Nick closes it.
