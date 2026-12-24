# Local notes

Worktree: `work/iron-auth-mail`, branch `feat/iron-core-roundtrip`.
Remote: `origin` = `https://github.com/Bindles/iron.git`.
Base: `9b4052c` (`Refresh release provenance records after audit fixes`), still at `origin/feat/iron-core-roundtrip`.

## On this branch

- `f01787e` Add earlier hot reload safeguards, manifest, journal and test kit (R04-R10 work that was uncommitted before R11)
- `b74ab5d` Add the client state machine fuzzer and its two fixes (R11)
- `4bfe7b3` Add the trace ring and replay tool (R12)
- `c281cc6` Add the save-trace flow (R13)
- `34c3852` Fix the conditional-list gate check and restore focus on cancel (R14)
- `7174b53` Run the browser gate on all three browsers with a summary (R15)

## Local only

All commits after `9b4052c` (the seven above and the notes commit) are local only and have not been pushed. No remote ref, PR or other worktree was changed. PR #2 still points at `9b4052c` on GitHub.

## Open PRs (not rebased)

As of 2026-12-24:

- #2 Iron 2.0 roadmap pass, Go parity, and hot-reload slices (`feat/iron-core-roundtrip`, this branch)
- #3 Contracts, spec views, Kani harnesses and mutation tests for five pure kernels (`feat/contract-spec-kani`)
- #4 feat(hotreload): pure status and client plan with Kani harnesses (`feat/hotreload-plan`)
- #5 feat(hotreload-csp): pure CSP policy core with contracts and Kani harnesses (`feat/hotreload-csp`)
- #6 feat(hotreload-html): pure HTML scanner and response guard with contracts and Kani harnesses (`feat/hotreload-html`)
- #7 Extract iron dev change classification into iron-dev-plan (`feat/iron-dev-classify`)

None was rebased or modified in R16. `work/iron-verify` was not touched.

## Push later (only when Nick says yes)

1. `cd /c/Project/ironruby/work/iron-auth-mail`
2. `git status --short` must print nothing.
3. `git fetch origin feat/iron-core-roundtrip`, then `git merge-base --is-ancestor origin/feat/iron-core-roundtrip HEAD` must exit 0.
4. `git push origin feat/iron-core-roundtrip`

This fast-forwards the existing branch and updates PR #2. Do not force-push, rebase or open a new PR. If step 3 fails, stop and inspect the new remote commits.
