# Iron PR #3 conflicts (feat/contract-spec-kani vs main)

Read-only analysis. No code changed. Total conflicts: 9 files, 25 hunks.

| File | Hunks | Clash (one line) | Smaller side to keep |
|---|---|---|---|
| .github/workflows/deep-checks.yml | 1 | both sides edited the same CI job lines | main (4 vs 6 changed lines) |
| AGENTS.md | 1 | both sides edited the same rules lines | main (12 vs 15) |
| TESTING.md | 1 | both sides edited the same test-doc lines | main (30 vs 50) |
| crates/hotreload/src/loader.rs | 3 | both sides edited the same loader lines | PR branch (170 vs 444) |
| crates/hotreload/src/reloader.rs | 8 | both sides edited the same reloader lines | PR branch (317 vs 1948) |
| crates/hotreload/src/staging.rs | 4 | both sides edited the same staging lines | PR branch (174 vs 760) |
| verification/kani/Cargo.lock | 4 | both sides added dependencies | main (36 vs 54) |
| verification/kani/Cargo.toml | 1 | both sides added dependencies | main (1 vs 5) |
| verification/kani/src/lib.rs | 2 | both sides edited the same harness lines | PR branch (222 vs 19) |

Notes:
- All 9 files existed in the merge base; every conflict is a content conflict, not an add/add or rename.
- The largest change is on main for the hotreload files; the PR branch changed less there.
- The PR branch changed more in verification/kani/src/lib.rs.