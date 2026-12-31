# AnTT-only experiment

This folder is a small standalone AnTT proof experiment. The AnTT checker is
not part of the cargo test suite, Kani, or the Linux CI jobs. It checks two
things in AnTT:

1. the hot-reload client decision table `changePlan` from
   `crates/hotreload-axum/src/live.js`;
2. one correction-step lemma for money allocation.

The recorded proof effort is in [RESULTS.md](RESULTS.md).

## Source of the table

`src/ChangePlan.antt` models `changePlan(change, options)` from
`crates/hotreload-axum/src/live.js`, mirrored into this worktree from
`work/iron-auth-mail` on branch `feat/iron-core-roundtrip` at `9b4052c`;
`live.js` last changed in commit
`f034d2ce58c6d091cd741f9139381be03eae2626` ("Fix overlapping stylesheet swaps
and hold save bursts for a quiet window"). The function body is unchanged.

One shared fixture at
`crates/hotreload-axum/tests/fixtures/change-plan-cases.json` holds every case,
the expected outcomes and the source pins. It drives both the real `live.js`
Bun test and the Bun check that evaluates the AnTT table from
`verification/antt/src/ChangePlan.antt`.

## Files

| File | Purpose |
|---|---|
| `src/Lib.antt` | Root module that names the two child modules. |
| `src/ChangePlan.antt` | `changePlan` model, source pin and safety lemmas. |
| `src/MoneyAllocation.antt` | `boost-total` correction lemma and a smoke test. |
| `../../crates/hotreload-axum/tests/fixtures/change-plan-cases.json` | Shared exhaustive JS and AnTT fixture with source pins. |
| `antt-project.json` | Project file; enables the `nat` extension. It mounts `std` at `lib`. |
| `run-linux.sh` | POSIX `sh` runner for Linux or WSL. |
| `RESULTS.md` | Recorded environment, timings, step counts and fix cycles. |

## What is proved

`ChangePlan.antt` defines `changePlan : Change → Options → Outcome` with the
same branches and order as `live.js`:

- style: reload `style-unavailable` if `styleSwappable` is `flag-off`, else
  action `styles`;
- markup-style: swappable check, route skip to `styles`, DOM check, baseline
  check, baseline reason, else action `markup-style`;
- markup: route skip to `skip`, DOM check, baseline check, baseline reason,
  else action `markup`;
- build: DOM check, baseline check, baseline reason, else action `markup`;
- asset: reload `asset`;
- anything else: reload `unknown-change`.

The checked lemmas are:

- `markup-patch-safe`: if the outcome is a markup patch, then `hasDom ≡
  flag-on`, `hasBaseline ≡ flag-on`, and `baselineReason ≡ br-none`.
- `route-skipped-markup-style`: if the stylesheet is swappable and the route
  is skipped, a markup-style change swaps styles only.
- `style-unavailable`: if the stylesheet is not swappable, style and
  markup-style changes reload with `style-unavailable`.
- `unknown-change-never-patches` and `asset-change-never-patches`: these
  changes cannot produce a markup patch.
- `build-patches`: with default options, a build change patches markup.

`MoneyAllocation.antt` models the positive correction step of largest-remainder
allocation. `boost k` adds one unit to each of the first `k` parts. The lemma
`boost-total` proves:

```text
(k : ℕ) (xs : Parts) → k ≤ count xs → total (boost k xs) ≡ total xs + k
```

Thus, if the floor shares sum to `total - k`, the corrected shares sum to
`total`. `smoke-100` checks the concrete case `33 + 33 + 33` plus one unit
equals `100`.

## Limits

- `Options` holds normalized flags (`flag-on`/`flag-off`) and a normalized
  baseline reason. The JavaScript defaulting and truthiness rules
  (`options || {}`, `!== false`, truthy strings) are not modeled inside AnTT
  itself; the Bun fixture test checks them against real `live.js` and maps the
  normalized result into the AnTT options.
- The table proof covers the decision result only. Fetching, DOM patching,
  stylesheet swapping and baseline generation are not modeled.
- The money proof covers only `ℕ` and the positive `+1` correction. Floor
  division, remainder sorting, negative totals, signed correction, currency
  rounding and `i64` overflow are not modeled.
- `boost` drops excess units when `k > count xs`; `boost-total` assumes
  `k ≤ count xs`.

## Shared fixture Bun comparison

From the repository root:

```sh
bun test crates/hotreload-axum/tests/live_client.test.mjs
```

The `changePlan shared fixture against live.js and AnTT` tests read
`crates/hotreload-axum/tests/fixtures/change-plan-cases.json`. They run the real
`changePlan` from `crates/hotreload-axum/src/live.js` over all 288
change × option matrix cases and 31 defaulting/truthiness cases, then evaluate
the table equations parsed from `src/ChangePlan.antt` for the same inputs. The
fixture pins the SHA-256 of the `changePlan` function and of `ChangePlan.antt`,
so a branch or source change fails the test until the fixture, expected cases
and AnTT source pin are updated together. The Bun test runs in the `live-client`
CI job; the standalone AnTT check below is still separate.

## Run on Linux or WSL

Requirements: Linux or WSL with POSIX `sh`, and AnTT (upstream commit
`3237c1496` was used). Point `ANTT_LIB` at AnTT's `lib/` folder.

```sh
ANTT_BIN=/path/to/antt ANTT_LIB=/path/to/antt/lib \
  sh verification/antt/run-linux.sh
```

Set `ANTT_OUT_DIR=/tmp/antt-out` to keep the check log and the two JSON reports.
Set `ANTT_NO_MEASURE=1` to skip timing and peak-RSS sampling. The runner writes a
temporary project with an absolute `std` mount, runs `antt check --no-cache src`,
a cache-writing check, a cached check, and `antt report` for both files.

For a direct `antt check src` from this folder, put or symlink AnTT's `lib/` at
`verification/antt/lib`; the committed `antt-project.json` mounts `lib` there.
Do not commit the standard library.

On the original Windows host, WSL was installed but `wsl.exe` hung and no
distribution was registered. The recorded run therefore used Alpine Linux under
QEMU TCG; see [RESULTS.md](RESULTS.md).
