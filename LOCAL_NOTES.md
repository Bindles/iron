# Local notes

Worktree: `work/iron-auth-mail`, branch `feat/iron-core-roundtrip` (PR #2).
Remote: `origin` = `https://github.com/Bindles/iron.git`.
Base: `origin/main` `34cf2eb3`; pre-sync remote head `9b4052c1`.
Source of truth for status and the next card: [`ROADMAP.md`](ROADMAP.md).

## On this branch

- `f01787ee` Add earlier hot reload safeguards, manifest, journal and test kit (R04–R10 groundwork committed before R11)
- `b74ab5d0` R11 — client state machine fuzzer and two fixes
- `4bfe7b32` R12 — trace ring and replay tool
- `c281cc65` R13 — save-trace flow
- `34c3852c` R14 — conditional-list gate regression and focus restore on Cancel
- `7174b530` R15 — three-browser gate with a summary
- `e93cd9ce` R16 — local branch notes
- `9dc7c236` R17 — runnable `examples/hello-hot-reload` and example gate
- `005ed979` R18 — Windows verification, path/process fixes, `windows-hot-reload-tests` CI job
- `edd876df` R19 — reload after a server restart
- `03e8e1bb` R20 — two tabs on one app, trace reload ids
- `1f2bacfb` R21 — artifact identity and in-place rewrite rejection (roadmap card R13)
- `50b17266` — 2026-12-24 full sync: `ROADMAP.md`, README/LOCAL_NOTES/scripts/CHANGELOG/AGENTS updates and the current site build
- `e95df055` — Windows CI: Rust 1.101 `compiler_entrypoint` export; Core examples LF (release records `9395cbe2`)
- `eb80fb77` — Windows CI: hello example LF; reload benchmark two-build prebuild (release records `79c6699e`)

## R14 in-repo progress (2026-12-24)

Roadmap card R14 (adoption loop): the in-repo parts are done; the two external adopters stay open on Nick and external repositories.

- `ac44bba3` — `hotreload.toml` config: flat TOML subset, named file/line/key errors, `--config`, auto-discovery, paths resolved from the config folder, CLI overrides and list replacement; `examples/hot-reload/guest/hotreload.toml`.
- `cd6461bb` — `library` + `build_command` runs a custom build command in the config folder and loads the library it writes.
- `fe03af99` — `hotreload init [DIR] [--hotreload-path <crates-dir>]` scaffold with config, worker cdylib skeleton, `smoke.mjs` and README; refuses to overwrite.
- Docs: `HOT_RELOAD_ADOPTION.md` config and scaffold sections; `ROADMAP.md`, `CHANGELOG.md`, `KANBAN.md` and this file updated; site docs regenerated.

Checks on Windows 2026-12-24: `cargo test -p hotreload-cli` 35 pass, 0 fail; `cargo clippy -p hotreload-cli --all-targets` exit 0; `cargo fmt -p hotreload-cli` clean; generated scaffold smoke test booted, served generation one, swapped in 1439 ms and served generation two (`SMOKE_EXIT=0`; `node smoke.mjs --hotreload <hotreload.exe> --port 3199` with `--hotreload-path` to this checkout). Not done: two external adopters (needs Nick and external repositories).

## Sync and push (2026-12-24)

Nick approved a full sync: docs, site, Windows checks, commit, push the branch, inspect PRs #2–#7, publish the site preview and check the Windows CI job.

- Push: `feat/iron-core-roundtrip` fast-forwards on `origin` (no force push) through `79c6699e`; the docs update and its release-record follow-up are pushed after it. PR #2 tracks the branch head. PRs #3–#7 are left as they are: all are based on current `origin/main` `34cf2eb3` and need no rebase; `work/iron-verify` was not touched.
- Site (Nick's decision, 2026-12-24): **current live site** `https://iron-docs-hom6sa-preview.freebuff.site/` (site "Iron docs", id `8daaa0b8-a91e-4414-857c-43d2bee8407e`), serving the newest build on the branch. Production `https://iron-docs-hom6sa.freebuff.site/` is published from the same build and verified with `check:live`. The GitHub repository Homepage points to the current live site, and PR #2 has a Live site line at the top of its description. The **old host** `https://iron.freebuff.site` is stale: it belongs to site id `5baa04af-eb1e-4d83-899a-8e64fd23b6c4`, which this account cannot see; it served build `1218d474` from 2026-12-16. Do not link the old host as current. The home page "Roadmap" link and the docs roadmap page point to the living roadmap `/docs/roadmap`; `tasks.html` is marked as the 1.0 board archive. Both hosts serve the newest build on the branch; read `/build.json` on either host for the current commit.
- CI on `79c6699e`: Browser gate run `51644620519` passes all six jobs on attempt 2. The Windows job passes the cargo set (560 passed, 0 failed, 7 ignored), Bun tests (75 pass, 0 fail), Chromium browser gate (30/30) and hello example gate (5/5). Firefox failed once at `shape-changed-reload` on attempt 1 and passed on rerun attempt 2. CI run `51644620537` passes every job except `Hot-reload swap (macos-latest)`, cancelled by GitHub while queued; the Windows `Reload gate` passes (615 s cold prebuild, trials 10.9–14.3 ms).
- Checks: `cd site && bun run docs`, `bun run test:docs`, `bun run check:docs`, `bun run stamp`, `bun run check:live <preview-url>`; `bun run check:links <preview-url>` still exits 1 on the known external/CHANGELOG links (not caused by this sync).

## Last verification on Windows (2026-12-24)

- Bun: 75 pass, 0 fail across `live_client.test.mjs`, `live_fuzz.test.mjs`, `trace_replay.test.mjs`, `scripts/browser-gate.test.mjs`.
- Trace replay: both R11 fixtures exit 0 (`reloading bad=no`; `dropping bad=yes` as the expected closed-socket trace).
- Chromium browser gate: 30/30, 0 skipped, PASS (51.7 s).
- Firefox browser gate: 30/30, 0 skipped, PASS (35.3 s).
- WebKit browser gate: 30/30, 0 skipped, PASS (31.9 s).
- Hello example gate: 5/5, PASS (22.9 s; rerun alone after a cold-build timeout while cargo test held the build lock). Fresh-clone LF checkout also passes 5/5.
- Cargo test set: exit 0; 560 passed, 0 failed, 7 ignored.
- Clippy hot reload crates: exit 0. Clippy `iron-cli`: exit 0. `cargo fmt --all -- --check`: exit 0.
- Site docs: `bun run docs`, `bun run test:docs` (2 pass), `bun run check:docs` pass.
- GitHub Actions on `79c6699e`: results are listed in the sync section above.

Not run on this host: Linux and macOS checks, Kani proofs, Miri, fuzz, Docker.

## Next open card

**R14 — Close the adoption loop: `hotreload.toml`, scaffold, two external adopters.** The in-repo config, `build_command` and `hotreload init` scaffold are done (`ac44bba3`, `cd6461bb`, `fe03af99`). Remaining: two external adopters with live swap CI evidence, which needs Nick and external repositories. Details and the doc map are in [`ROADMAP.md`](ROADMAP.md).
