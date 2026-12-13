# Iron × Codefield · current handoff

- Start with [Write Ruby. Run Rust.](https://bindles.github.io/iron-core/#showcase), [UP](https://bindles.github.io/iron-core/#up), the [standalone language](../../up/README.md) and [goals beyond the fixed corpus](VISION.md). Run node preview.mjs for live native checks on loopback port 8793. Run node check-showcase.mjs with it open. Assets on the static site use actual precompiled Rust WebAssembly for exact matches.
- The [canonical board](BOARD.md) has 67 cards with scoped acceptance evidence. Read [the audit](AUDIT.md) and [per-card commands](evidence.json) before expanding any coverage claim. [Practice lab](https://bindles.github.io/iron-core/#labs) · [browser compiler](https://bindles.github.io/iron-core/#demo) · [spec](SPEC.md).
- Only Bindles. Iron uses main. Codefield-Current uses codex/iron-core. Read [AGENTS.md](../../AGENTS.md) before you branch; merge current origin/main first. Push Iron to origin and Codefield to **bindles**, never its old origin. Portfolio and ProfileMap use main. Preserve the original Board. Scene Lab is a separate copy.
- From Iron/tools/iron-core use node serve.mjs --guest on 8789 with the dedicated Iron guest on 8792. See README.md. The normal controller on 8791 is independent.
- Use node sync.mjs for compiler changes, node tools/build-routes.js --studio-only from Codefield-Current for scene edits, and node publish-site.mjs ../../../Portfolio/iron-core ../../../Codefield-Current/app/iron-engine for local copies. The live lab is the `iron-core/` folder in `Bindles/bindles.github.io` on `main`: copy `site/public/iron-core`, commit and push. The docs site is the `ironrails — vision` Freebuff site, deployed from `site/deploy.json` with assets in `site/public`. Use node build-showcase.mjs after emitter changes and node check-up.mjs to validate the downloadable language package. Verify branches and Pages after pushing. Never include unrelated Codefield changes.
- The 210-pair corpus runs through UP and pseudocode separately, with 30,240 checks per path. Nine languages also passed real runtime tests. Java, Crystal, Kotlin, Swift, Elixir and Lua need runtime checks. UP collection programs use the interpreter. Keep unsupported constructs out of native generation.
- The Rails scanner remains read-only. Only the two bundled test applications are booted by test-rails.mjs. The release lock pins the Windows toolchain, generated source, wrappers and native outputs. Do not regenerate pins to mask failures.
- The performance gain is local to repeated sums over immutable v1 input. Retain overflow order, fork isolation and stale-revision tests when optimizing other paths.

## Last deploy (2026-12-13)

- Lab: `d52c894` in `Bindles/bindles.github.io`, build `29547a366daa`: https://bindles.github.io/iron-core/
- Docs: `b4a5cc3` (`iron-auth/v1`), production `ironrails — vision`: https://ironrails-vision-rhkd1q.freebuff.site/docs/readme
