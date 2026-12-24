# AnTT-only experiment

This folder is a small, standalone proof experiment. It is not part of the
cargo test suite, Kani, or CI. It checks two things in AnTT:

1. the hot-reload client decision table `changePlan` from
   `crates/hotreload-axum/src/live.js`;
2. one correction-step lemma for money allocation.

The recorded proof effort is in [RESULTS.md](RESULTS.md).

## Source of the table

`src/ChangePlan.antt` models `changePlan(change, options)` from
`work/iron-auth-mail/crates/hotreload-axum/src/live.js` on branch
`feat/iron-core-roundtrip`, file commit
`f034d2ce58c6d091cd741f9139381be03eae2626` ("Fix overlapping stylesheet swaps
and hold save bursts for a quiet window"). No production file is changed.

## Files

| File | Purpose |
|---|---|
| `src/Lib.antt` | Root module that names the two child modules. |
| `src/ChangePlan.antt` | `changePlan` model and its safety lemmas. |
| `src/MoneyAllocation.antt` | `boost-total` correction lemma and a smoke test. |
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
  (`options || {}`, `!== false`, truthy strings) are not modeled.
- The table proof covers the decision result only. Fetching, DOM patching,
  stylesheet swapping and baseline generation are not modeled.
- The money proof covers only `ℕ` and the positive `+1` correction. Floor
  division, remainder sorting, negative totals, signed correction, currency
  rounding and `i64` overflow are not modeled.
- `boost` drops excess units when `k > count xs`; `boost-total` assumes
  `k ≤ count xs`.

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
