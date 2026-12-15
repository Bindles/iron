# Iron × Codefield · current handoff

## Start here for the 2026–27 plan

Read the [product specification](PRODUCT-SPEC.md) sections 1–3, run `node tools/iron-core/roadmap.mjs` from Iron, then claim one Ready row in [KANBAN.md](KANBAN.md). The original [67-card board](BOARD.md) is the baseline. Keep its evidence intact. The plan proposes future behavior. Check today's actual support in [AUDIT.md](AUDIT.md). Leave Iron and UP names, package identifiers and repository locations unchanged pending a user decision. Speech belongs to an external engine.

### First session

1. Check `git status -sb`, `git remote -v`, `git branch -vv` and the current commit in each affected checkout. Preserve existing edits. Coordinate shared files before changing them. Use the checked-out branch for the plan or a dedicated codex/ branch for implementation.
2. From Iron run the following baseline. Record Node and OS versions, the command and any pre-existing failure in the card note. Read the [runbook](README.md) for host-specific prerequisites.

```powershell
node tools/iron-core/roadmap.mjs
Set-Location tools/iron-core
node --version
node --test test/*.test.mjs ../../up/test/*.test.mjs
node matrix.mjs
node check-site.mjs
```

3. Use the smallest reproducer below. Commit tests with the fix. Recheck relevant baseline commands. The site and engine mirrors have separate publishing steps below. Inspect generated diffs before staging. Keep credentials, customer data and local paths out of evidence.

### First three assignments

**P01 · QA and replay.** Start in `test/portable.test.mjs`. In `portable.mjs`, replayTest currently combines result and trace equality into passed. Two equal truncated prefixes can hide differences. A count mismatch can also invent a first changed step. Capture current CLI output and exit codes before changing the contract. Find every replayTest consumer including the browser and document compatibility for iron-case/1.

| Reproducer | Required observation |
| --- | --- |
| Identical complete events and output | Match with no changed step |
| Same output with one changed intermediate value | Equal result, different trace, exact one-based first difference |
| Only expected output changed | Result mismatch, unchanged trace, no invented step |
| Equal captured prefixes with either side truncated | Incomplete evidence, no full match or guessed divergence |
| Known difference before truncation | Report observed difference despite incomplete tail |
| Missing event in a complete shorter trace | First missing position, identify which side ended |

Run `node --test test/portable.test.mjs` and exercise CLI replay in a subprocess. Assert the JSON fields and exit codes. Preserve success for a complete match and failure for a known mismatch. Document and test the incomplete outcome before changing downstream behavior. Show the difference in the replay UI using plain language. Hand the fixtures and compatibility note to P04.

**P02 · QA and coverage.** From the same base revision run matrix twice without --record. Compare deterministic cases and outcomes separately from timing. List the four methods, 36 inputs, language versions, seeds or fixed vectors, and corpus hashes. Explain 15 × 14 × 4 × 36 per path. Use `node verify.mjs --extended` on a provisioned host for the independent runtime inventory. Record missing tools as skips. Hand runner gaps to P08, P09 and P11 and the read-only fixture boundary to P24.

**P03 · UI and measurement.** Start `node preview.mjs` in tools/iron-core. In another terminal there run `node check-showcase.mjs`. Follow the first-minute script in the product spec. Mark unavailable future steps explicitly. Record cold and warm samples separately for the profiles in section 8. Check keyboard navigation, spoken status from a screen reader and narrow layouts. Keep the baseline harness independent of P01 UI changes by recording the tested commit. Send the slowest measured phase and raw data to P19.

### At each transfer

Run the queue checker again after updating state. Reviewers reproduce the example from a clean checkout and link their result. For a failed check, give the smallest input and return the card to Active or Blocked. At P05, P30 and P55 review remaining capacity and move dates if necessary. P50 requires explicit authorization for the named staging project. Keep local rehearsals separate from that approval.

Copy this into the card's linked evidence note.

```text
Card, owner, branch, base and reviewed commits
User-visible change and three steps to see it
Fixture, tool versions, commands and observed results
Failure path, skipped environments and remaining limits
Before and after metrics with sample count and raw data
Changed repos, mirror hashes and rollback instructions
Reviewer, review date and decision
Next unlocked IDs, open decisions and suggested first file
```

## Existing environment and release notes

- Start with [Write Ruby. Run Rust.](https://bindles.github.io/iron-core/#showcase), [UP](https://bindles.github.io/iron-core/#up), the [standalone language](../../up/README.md) and [goals beyond the fixed corpus](VISION.md). Run node preview.mjs for live native checks on loopback port 8793. Run node check-showcase.mjs with it open. Assets on the static site use actual precompiled Rust WebAssembly for exact matches.
- The [canonical board](BOARD.md) has 67 cards with scoped acceptance evidence. Read [the audit](AUDIT.md) and [per-card commands](evidence.json) before expanding any coverage claim. [Practice lab](https://bindles.github.io/iron-core/#labs) · [browser compiler](https://bindles.github.io/iron-core/#demo) · [spec](SPEC.md).
- Only Bindles. Iron and Codefield-Current use codex/iron-core. Push Iron to origin and Codefield to **bindles**, never its old origin. Portfolio and ProfileMap use main. Preserve the original Board. Scene Lab is a separate copy.
- From Iron/tools/iron-core use node serve.mjs --guest on 8789 with the dedicated Iron guest on 8792. See README.md. The normal controller on 8791 is independent.
- Use node sync.mjs for compiler changes, node tools/build-routes.js --studio-only from Codefield-Current for scene edits, and node publish-site.mjs ../../../Portfolio/iron-core ../../../Codefield-Current/app/iron-engine for the public site and Codefield. Use node build-showcase.mjs after emitter changes and node check-up.mjs to validate the downloadable language package. Verify branches and Pages after pushing. Never include unrelated Codefield changes.
- The 210-pair corpus runs through UP and pseudocode separately, with 30,240 checks per path. Nine languages also passed real runtime tests. Java, Crystal, Kotlin, Swift, Elixir and Lua need runtime checks. UP collection programs use the interpreter. Keep unsupported constructs out of native generation.
- The Rails scanner remains read-only. Only the two bundled test applications are booted by test-rails.mjs. The release lock pins the Windows toolchain, generated source, wrappers and native outputs. Do not regenerate pins to mask failures.
- The performance gain is local to repeated sums over immutable v1 input. Retain overflow order, fork isolation and stale-revision tests when optimizing other paths.
