# Iron: has the repo lost work? (read-only check)

Date: 2026-12-29. Machine: LegionPC. Repo: `C:\Project\ironruby\iron-hotreload`
(worktree sharing refs with `C:\Project\ironruby\ironruby\1403ac42-...`).
Remote: `origin` = `https://github.com/Bindles/iron.git`.
No cargo build, no tests, no fetch, no merge, no branch edit, no deletion.

How "on remote" was checked: `git ls-remote --heads origin` for the live GitHub
head list (41 heads), then `git rev-list <all remote head hashes>` compared with
`git rev-list --branches`. This uses the real GitHub tips, not stale remote-tracking refs.

## Answer in one line

No work is lost on LegionPC. 8 commits are only local by hash, on 3 branches
that have older copies of the same work on GitHub under the same branch names.
7 branch names differ (1 local-only, 6 remote-only).

## 1. Every local branch and its commit (36 local branches)

"Tip on remote" = the tip commit is reachable from a GitHub branch head.
"Local-only" = commits on this branch that no GitHub branch head reaches.
Every commit on a branch is on GitHub unless its local-only count is above 0.

| Branch | Tip | Tip on remote | Local-only commits |
|---|---|---|---|
| auth/mail-templates | 701f08c2 | yes | 0 |
| docs/fix-dead-link | 17631bb0 | yes | 0 |
| docs/handoff-merge-order | 8578f220 | yes | 0 |
| feat/cable-same-length-rotation | f08d1509 | yes | 0 |
| feat/clean-core-catalog | a904437d | yes | 0 |
| feat/clippy-clean | 0b53849d | yes | 0 |
| feat/contract-spec-kani | 94eb67ea | yes | 0 |
| feat/drop-created-time-stamp | 22e9a89d | yes | 0 |
| feat/e3-staging | 1fa2ae66 | yes | 0 |
| feat/form-password-email-fields | 8986f66e | yes | 0 |
| feat/hot-reload-e1 | 21afd2b2 | yes | 0 |
| feat/hot-reload-e2 | 8e9ef172 | yes | 0 |
| feat/hot-reload-e3 | 6d8ec942 | yes | 0 |
| feat/hot-reload-e4 | c9208893 | yes | 0 |
| feat/hot-reload-e5 | 800ed40b | yes | 0 |
| feat/hot-reload-e6 | d541ccc5 | yes | 0 |
| feat/hot-reload-e8 | 9954047a | yes | 0 |
| feat/hotreload-bytes | ef0b61cb | yes | 0 |
| feat/hotreload-csp | f29fa6c5 | **no** | **3** |
| feat/hotreload-html | cebb7f43 | **no** | **3** |
| feat/hotreload-plan | e38b56e0 | yes | 0 |
| feat/i18n-default-chain | 32d977a2 | yes | 0 |
| feat/i18n-scope | be13d15a | yes | 0 |
| feat/iron-batch-1 | df75fa9c | yes | 0 |
| feat/iron-core-roundtrip | 6408bae7 | yes | 0 |
| feat/iron-dev-classify | 410992ac | **no** | **2** |
| feat/mail-reply-to | e791a55b | yes | 0 |
| feat/mail-reply-to-mailer | a7cb43c9 | yes | 0 |
| fix/iron-mail-clippy | 0fbae110 | yes | 0 |
| fix/iron-review-batch | 656d2d41 | yes | 0 |
| fix/up-demo-crlf | 869f0c29 | yes | 0 |
| hot-reload/behold | 17f3512c | yes | 0 |
| iron-auth/v1 | 9b4f16f0 | yes | 0 |
| main | b041588e | yes | 0 |
| preserve/codex-merge-2026-12-13 | 0487c4b1 | yes | 0 |
| test/spec-admin-merge | 5f1f3180 | yes | 0 |

## 2. Commits that exist only on this PC (8)

All 8 are on 3 branches whose GitHub branch of the same name has newer commits
for the same subjects (the GitHub branches were re-created on a newer base; the
local ones sit on old base `34cf2eb3`). The GitHub versions are larger (for
example `crates/hotreload-csp/src/lib.rs` is 752 lines there vs 631 locally;
`crates/iron-dev-plan/src/lib.rs` is 225 vs 192), so the local commits are older
copies of that work, not extra work.

| Branch | Commit | On remote | Subject | Same subject on GitHub |
|---|---|---|---|---|
| feat/hotreload-csp | 4956c048 | no | feat(hotreload): extract the CSP policy record into a pure crate | 936b897c |
| feat/hotreload-csp | 021c051e | no | test(verification): add bounded Kani harnesses for the CSP policy core | 82dc99ca |
| feat/hotreload-csp | f29fa6c5 | no | docs(site): regenerate hot-reload page for the CSP core | b886d8d6 |
| feat/hotreload-html | a05b53e8 | no | feat(hotreload): extract HTML scanning and response guard into a pure crate | d9f572f9 |
| feat/hotreload-html | f7b2ec5e | no | test(verification): add bounded Kani harnesses for the HTML helpers | c9b0a0ca |
| feat/hotreload-html | cebb7f43 | no | docs(site): regenerate hot-reload page for the HTML scanner | aa5a754a |
| feat/iron-dev-classify | 90e11a6a | no | Extract iron dev change classification into iron-dev-plan | 8c73d67a |
| feat/iron-dev-classify | 410992ac | no | Add Kani harnesses and docs for iron dev classification | c41c2e66 |

## 3. Branch names: local vs GitHub

Local: 36 branches. GitHub: 41 branches. Same names: 33 (plus 3 with the same
name but a different tip, listed above). Names differ on 7 branches.

- Only local: `auth/mail-templates` (tip 701f08c2). Its commits are already on
  GitHub through other branches (reachable from `origin/main` and others); only
  the branch name is missing on GitHub.
- Only remote: `ci/publish` (f9362d07), `codex/iron-core` (2216f870),
  `fix/windows-pipe-connect` (27941ede), `spec/admin` (dd157a78),
  `work/admin-fail-closed` (7d83a868), `work/batteries-doctrine` (85372b14).

## 4. Commands to push the local-only commits (do NOT run without Nick's yes)

These back up the 8 local-only commits to new GitHub branch names. They do not
overwrite the existing 3 GitHub branches.

```sh
cd C:/Project/ironruby/iron-hotreload

# Back up the 8 local-only commits under new remote branch names.
git push origin feat/hotreload-csp:backup/legionpc-feat-hotreload-csp
git push origin feat/hotreload-html:backup/legionpc-feat-hotreload-html
git push origin feat/iron-dev-classify:backup/legionpc-feat-iron-dev-classify
```
Expect for each: `* [new branch] feat/... -> backup/legionpc-feat-...` and
`branch 'backup/legionpc-feat-...' set up to track 'origin/backup/legionpc-feat-...'`.

The local-only branch name (its commits are already on GitHub):
```sh
git push -u origin auth/mail-templates
```
Expect: `* [new branch] auth/mail-templates -> auth/mail-templates`.

Plain `git push origin feat/hotreload-csp` (same for html and iron-dev-classify)
is rejected as non-fast-forward, because GitHub has different commits on those
names. Do not force-push over the newer GitHub copies:
```sh
# NOT advised: overwrites the newer GitHub branch tips.
# git push --force-with-lease origin feat/hotreload-csp
# git push --force-with-lease origin feat/hotreload-html
# git push --force-with-lease origin feat/iron-dev-classify
```
Only if Nick decides the local old base is wanted, use force-with-lease and
check the branch hashes on GitHub after. Otherwise, after the backup above, the
local branches can be moved to the GitHub tips (not done here):
```sh
# git branch -f feat/hotreload-csp origin/feat/hotreload-csp
# git branch -f feat/hotreload-html origin/feat/hotreload-html
# git branch -f feat/iron-dev-classify origin/feat/iron-dev-classify
```

Optional, to get the 6 remote-only branches locally:
```sh
git fetch origin
git switch -c ci/publish origin/ci/publish
# repeat for codex/iron-core, fix/windows-pipe-connect, spec/admin,
# work/admin-fail-closed, work/batteries-doctrine
```
