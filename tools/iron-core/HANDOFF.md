# Iron × Codefield · current handoff

- The [canonical board](BOARD.md) has 67 cards with scoped acceptance evidence. Read [the audit](AUDIT.md) and [per-card commands](evidence.json) before expanding any coverage claim. [Practice lab](https://bindles.github.io/iron-core/#labs) · [browser compiler](https://bindles.github.io/iron-core/#demo) · [spec](SPEC.md).
- Only Bindles. Iron and Codefield-Current use codex/iron-core. Push Iron to origin and Codefield to **bindles**, never its old origin. Portfolio and ProfileMap use main. Preserve the original Board. Scene Lab is a separate copy.
- From Iron/tools/iron-core use node serve.mjs --guest on 8789 with the dedicated Iron guest on 8792. See README.md. The normal controller on 8791 is independent.
- Use node sync.mjs for compiler changes, node tools/build-routes.js --studio-only from Codefield-Current for scene edits, and node publish-site.mjs ../../../Portfolio/iron-core for the public site. Verify branches and Pages after pushing. Never include unrelated Codefield changes.
- The 210-pair corpus runs through reparsed IR. Nine languages also passed real runtime tests. Java, Crystal, Kotlin, Swift, Elixir and Lua need runtime checks. UP collection programs use the interpreter. Keep unsupported constructs out of native generation.
- The Rails scanner remains read-only. Only the two bundled test applications are booted by test-rails.mjs. The release lock pins the Windows toolchain, generated source, wrappers and native outputs. Do not regenerate pins to mask failures.
- The performance gain is local to repeated sums over immutable v1 input. Retain overflow order, fork isolation and stale-revision tests when optimizing other paths.
