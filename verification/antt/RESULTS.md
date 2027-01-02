# AnTT experiment: recorded proof effort

Status: **passed** on 2026-12-23. Branch: `feat/contract-spec-kani`.
The AnTT checker is a small experiment; its shared-fixture Bun comparison is in
CI (see below).

## Environment

| Item | Value |
|---|---|
| Host | Windows, Git Bash. WSL was present but `wsl.exe` hung and no distribution was registered; no native Linux runtime was available. |
| Linux kernel | `7.3.9-0-virt #1-Alpine SMP PREEMPT_DYNAMIC 2026-12-15`, x86_64, booted with `console=ttyS0 rdinit=/init` |
| Userland | Alpine minirootfs 3.25.1 (SHA256 `b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53`, verified) |
| Emulator | QEMU 11.2.0 (`v11.2.0-12142-g6a538989ad`), 2 vCPU, 2048 MiB guest RAM, `-accel tcg,thread=multi -cpu max` (emulated CPU, not native speed). Setup SHA512 verified against the published file. |
| Kernel URL | `https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/netboot/vmlinuz-virt` (no separate checksum file was checked) |
| Checker | `antt 0.0.0 (build src-564a4ccf9e01acb1376be28943c090724fba285babc6e792f550532e60216975.bid-e311334fe1f31f1dc0c43c22ed9ed93b07731428)` |
| AnTT provenance | Prebuilt static x86_64-unknown-linux-musl release `antt-3237c1496-x86_64-unknown-linux-musl.tar.gz` from `mikamika06/rattleup`, upstream Rattle/AnTT commit `3237c1496bb7566637d2bacf51c67d8c984d4e56`. Archive SHA256 `e0a74ba07d402f77fc6d425cec9b637f23ce984add1bd026510fa57633da2466` matched the release `SHA256SUMS`. Unofficial prebuilt; not built from source in this experiment. |
| Project settings | `"native-extensions": ["nat"]`; dependency `std.Path` (and `Prim` prelude); no holes, no axioms. |
| Boot image | 31,954,693 bytes for the final run, built in about 5 s from the Alpine minirootfs, the AnTT binary and `lib/`, and the experiment project files. |

## Result

```text
src/ChangePlan.antt: 18 declaration(s) admitted, 0 rejected, 0 with holes
src/Lib.antt: 0 declaration(s) admitted, 0 rejected, 0 with holes
src/MoneyAllocation.antt: 6 declaration(s) admitted, 0 rejected, 0 with holes
antt-project.json: 1 library checked together: 3 module(s), 24 declaration(s) admitted, 0 not, in 7.91 s
MEASURE cold-check status=0 wall_ms=8080 peak_rss_kib=58156
MEASURE cache-write-check status=0 wall_ms=5830 peak_rss_kib=61716
MEASURE cached-check status=0 wall_ms=1210 peak_rss_kib=37212
MEASURE report-ChangePlan status=0 wall_ms=1620 peak_rss_kib=40348
MEASURE report-MoneyAllocation status=0 wall_ms=1310 peak_rss_kib=39608
```

The `antt check --no-cache src` exit status was 0. The cached check reported
114 kernel items for `ChangePlan` and 29 for `MoneyAllocation` as unchanged.
Both `antt report` calls returned verdict `accepted`; their reports were served
from the cache (`reused_declarations` 18 and 6), and the step counts below are
those recorded in the cache from the full check.

## Proof effort: wall time and memory

Times are measured inside the guest from `/proc/uptime` (10 ms resolution).
Peak RSS is sampled every 20 ms from `/proc/<pid>/status` (`VmHWM`, KiB); it is
approximate. Two full QEMU runs gave cold-check times of 8.1 s and 13.2 s on
the same host, so treat these as rough figures, not a benchmark. QEMU TCG
emulation is slower than a native Linux CPU.

| Operation | Command | Final run wall time | Peak RSS (sampled) | Earlier run |
|---|---|---:|---:|---:|
| Cold check | `antt check --no-cache src` | 8,080 ms | 58,156 KiB (56.8 MiB) | 13,210 ms, 58,684 KiB |
| Cache-writing full check | `antt check src` | 5,830 ms | 61,716 KiB (60.3 MiB) | 7,920 ms, 62,316 KiB |
| Cached check | `antt check src` | 1,210 ms | 37,212 KiB (36.3 MiB) | not measured |
| Report, ChangePlan | `antt report src/ChangePlan.antt` | 1,620 ms | 40,348 KiB (39.4 MiB) | 1,440 ms, 40,396 KiB |
| Report, MoneyAllocation | `antt report src/MoneyAllocation.antt` | 1,310 ms | 39,608 KiB (38.7 MiB) | 1,330 ms, 39,828 KiB |

## Proof effort: declaration steps

`antt report` gives per-declaration elaboration and kernel steps. The two
modules total 13,389 elaboration / 3,771 kernel steps (`ChangePlan`) and 2,331
elaboration / 769 kernel steps (`MoneyAllocation`). Main declarations:

| Module | Declaration | Elaboration steps | Kernel steps |
|---|---|---:|---:|
| ChangePlan | `changePlan` | 420 | 67 |
| ChangePlan | `markup-patch-safe` | 9,326 | 3,147 |
| ChangePlan | `route-skipped-markup-style` | 614 | 175 |
| ChangePlan | `style-unavailable` | 498 | 134 |
| ChangePlan | `unknown-change-never-patches` | 55 | 43 |
| ChangePlan | `asset-change-never-patches` | 55 | 43 |
| ChangePlan | `build-patches` | 58 | 62 |
| ChangePlan | `default-options` | 18 | 12 |
| ChangePlan | `MarkupPatch` | 158 | 30 |
| ChangePlan | `pick` | 138 | 27 |
| ChangePlan | `withBaselineReason` | 115 | 27 |
| MoneyAllocation | `boost-total` | 1,572 | 635 |
| MoneyAllocation | `smoke-100` | 73 | 43 |

The remaining steps are data types, the `Options` record, and the three small
money definitions (`Parts`, `total`, `count`, `boost`). The `grind_qf` proof
`markup-patch-safe` dominates the cost: it does the case split over every
change and option flag.

## Source size and proof iterations

| File | Lines | Non-comment, non-blank lines |
|---|---:|---:|
| `src/ChangePlan.antt` | 137 | 95 |
| `src/MoneyAllocation.antt` | 47 | 26 |
| `src/Lib.antt` | 3 | 2 |
| `run-linux.sh` | 150 | - |
| `antt-project.json` | 5 | - |

Fix cycles:

- Packaging before the first proof check: the first initramfs lacked parent
  directory entries in front of files, and the second lacked `src/Lib.antt` as
  the root module. Both were runner/setup fixes, not proof changes.
- `ChangePlan.antt` needed three check iterations:
  1. split constructor line in `ReloadReason` (`Parse` error);
  2. `on`/`off`/`yes`/`no` constructor/variable names clashed with prelude
     `Prim.Dec` names; renamed to `flag-on`/`flag-off` and `pos`/`neg`;
  3. `build-patches` needed `default-options` on its `unfolding` line.
- `MoneyAllocation.antt` was admitted on its first check pass (6/6
  declarations), with no proof edits.
- First green check was QEMU run 6; the final run repeated checks, reports and
  timing after adding the cached-check measurement.

Setup plus fails and the first green run took about 17 minutes of wall time on
this host, including downloads (QEMU 190 MB, AnTT 29 MB, Alpine 17 MB, 7-Zip
tools), QEMU extraction, initramfs construction and proof iteration. This is
not pure proof work.

## Shared fixture comparison (Bun)

Recorded 2026-12-24 on branch `feat/contract-spec-kani` (working tree based on
`94eb67e`, with the shipped `live.js` mirrored from `work/iron-auth-mail` on
`feat/iron-core-roundtrip` at `9b4052c`; `changePlan` last changed at
`f034d2ce58c6d091cd741f9139381be03eae2626`).

| Item | Value |
|---|---|
| Shared fixture | `crates/hotreload-axum/tests/fixtures/change-plan-cases.json` |
| Matrix cases | 288: 6 changes × 2 `styleSwappable` × 2 `routeSkipped` × 2 `hasDom` × 2 `hasBaseline` × 3 `baselineReason` |
| Defaulting cases | 31: missing options, `!== false`, truthy/falsy `routeSkipped`, truthy `baselineReason` and branch precedence |
| Total fixture cases | 319 |
| Command | `bun test crates/hotreload-axum/tests/live_client.test.mjs` |
| Result | 34 pass, 0 fail, 1706 `expect()` calls, 246 ms (Bun 1.4.2, Windows host) |
| `live.js` `changePlan` pin | SHA-256 `82d09b44e221643f2e842feebc1a677d1fc47f14a693bd86ddbe209117d9a6ca` |
| `ChangePlan.antt` pin | SHA-256 `54b83946074f8b7a27d7b63b811eee9574dfb2e015c0120523dc3ba07f3443f9` |

The Bun test checks the real `live.js` `changePlan` against every fixture case
and separately evaluates `changePlan`, `pick` and `withBaselineReason` parsed
from `src/ChangePlan.antt` against the same cases. The fixture pins both
sources, so changing either table branch without updating the fixture and
AnTT source pin fails the test. A temporary mutation of the `live.js` `no-dom`
branch failed 4 tests, and a temporary mutation of the `ChangePlan.antt` asset
branch failed 3 tests; both mutations were restored. The standalone AnTT
checker run recorded above was not repeated after this comment/source-pin-only
edit to `ChangePlan.antt`; the proof declarations are unchanged.

## Caveats

- The run used a real Linux kernel and Alpine userland, but on QEMU TCG
  emulation because WSL was unusable on this host. Native Linux/WSL timings
  were not measured.
- The AnTT binary is an unofficial prebuilt release; its archive checksum and
  upstream commit are recorded above, but the binary was not rebuilt in this
  experiment.
- The proofs cover the normalized decision-table model and the positive
  correction step documented in [README.md](README.md), not the full
  JavaScript client or the full money-allocation algorithm.
- The AnTT checker is not wired into CI or `cargo` checks. Its shared-fixture Bun comparison is in the `live-client` CI job.
