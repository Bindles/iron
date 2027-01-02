# Iron open pull requests (read-only pass)

Date: 2027-01-02. Repo: `Bindles/iron` (checkout: `C:\Project\ironruby\iron-hotreload`, worktrees under `work\`). Base: `origin/main` `b041588e`. No build, no tests, no merge, no deploy.

## Waiting on Nick

- **D1–D4 for #8:** created-time stamp (`22e9a89d`), `bytes::Bytes` bodies, i18n `translate_in` signature, branch history cleanup (`plans/iron-branch-cleanup.md`). Answers are in the old plan file; #8 still waits on these four choices.
- **#3:** fix the 3 red checks (Agent safety scripts, Generated project reloads (chromium), Hello hot reload example (chromium)) and merge, or close. It now has 0 conflicts vs `main`.
- **#7 or #9:** pick one. #9 (`fix/hotreload-csp-rebased`) is the rebased #7, 0 conflicts, 1 red check. Close #7 (still 4 conflicting files) or rebase it.
- **#6:** 0 conflicts; needs the 3 red checks green (Kani pure kernels; Hot-reload swap macos; Swap and auth macos), then your yes.
- **#13:** 0 conflicts, all checks green; one yes.
- **#10 then #11:** 0 conflicts each; both have 1 red check. #11 must merge after #10 (shared add of `plans/iron-open-prs.md`).
- **#12:** 0 conflicts; rebased #4; needs the 4 red checks green and a review.
- **Merge order:** #13, #6, #10, #11, then #9 or #12.

## Open PRs vs `origin/main` (`b041588e`)

Conflicts from `git merge-tree --write-tree`. Checks from `gh pr checks` on 2027-01-02.

| Branch | PR | Draft | Conflicts | Checks | One action left |
|---|---|---|---|---|---|
| `fix/up-demo-line-endings` | #13 | no | 0 | green (31 pass) | Nick's yes; merge first. |
| `feat/hotreload-html` | #6 | no | 0 | red (3 fail, 2 skip) | Fix red checks, then Nick's yes. Overlaps #8 in `HOT_RELOAD.md` and `site/public/docs/hot-reload.html`. |
| `fix/docs-render-stale` | #10 | yes | 0 | red (1 fail: Generated project reloads chromium) | Fix red check, Nick's yes; merge before #11. |
| `docs/batch-changelog` | #11 | yes | 0 | red (1 fail: Reload gate) | Fix red check, Nick's yes; merge after #10. |
| `fix/hotreload-csp-rebased` | #9 | no | 0 | red (1 fail: Hello hot reload example chromium) | Fix red check; Nick picks #9 or #7. |
| `feat/hotreload-plan-rebased` | #12 | no | 0 | red (4 fail) | Fix red checks (Auth core x2, Docs, Hello hot reload) and review. |
| `fix/iron-review-batch` | #8 | no | 0 | red (5 fail) | Nick answers D1–D4, then fix red checks. |
| `feat/iron-dev-classify` | #7 | no | 4 files: `TESTING.md`, `verification/kani/Cargo.lock`, `verification/kani/Cargo.toml`, `verification/kani/src/lib.rs` | red (2 fail) | Close it and use #9, or rebase. |
| `feat/contract-spec-kani` | #3 | no | 0 | red (3 fail) | Fix the 3 red checks and merge, or close. |

No PR has a conflict with `main` except #7. Conflicts between PRs after merge: #10 and #11 both add `plans/iron-open-prs.md` and both change `scripts/hello-hot-reload-gate.mjs`; #6 and #8 both change `HOT_RELOAD.md` and `site/public/docs/hot-reload.html`.

## Merge order

1. **#13** — green, clean. Merge first.
2. **#6** — after its red checks are green.
3. **#10** — before #11. Keep #10's `plans/iron-open-prs.md`; #10 also carries the shared `scripts/hello-hot-reload-gate.mjs` wait fix.
4. **#11** — after #10; keep #11's `plans/iron-open-prs.md` on the add/add conflict (or this file if this docs branch lands first).
5. **#9** (if Nick picks it over #7), then **#12** after its red checks are fixed.
6. **#8** — last, only after Nick's D1–D4 answers and red checks are fixed; rebase its docs over #6.

No command here merges or pushes. All checks above were read-only.
