# Iron × Codefield · current handoff

- [Board](BOARD.md) is canonical. [Public demos](https://bindles.github.io/iron-core/#demo) and [spec](SPEC.md). Finish acceptance tests before promotion. Prioritize working features, simplicity, polish, then measured speed.
- Only Bindles. Iron and Codefield-Current use codex/iron-core. Push Iron to origin and Codefield to **bindles**, never its old origin. Portfolio and ProfileMap use main. Preserve the original Board. Scene Lab is a separate copy.
- From Iron/tools/iron-core use node serve.mjs --guest on 8789 with the dedicated Iron guest on 8792. See README.md. The normal controller on 8791 is independent.
- The board has 36 verified cards. [Evidence](evidence.json) and [commands](README.md) distinguish generated syntax, interpreter round trips and runtime tests. All 210 directed pairs passed the four-method source corpus. Nine languages ran 144 cases each. Java, Crystal, Kotlin, Swift, Elixir and Lua still need runtime checks.
- Browser evidence covers UP import and rollback, task recovery after a file move, 17 editable views and 20 layout checks. Use the review export before moving files. The local Ruby worker is a trusted GET-only fixture. No imported Rails project has been booted.
- Next focus on A05 and B05. The isolated Ruby fixture covers heap identity, laziness and dynamic dispatch. Portable values, collection operations and heap graphs are still missing. E03, F04, F06 and G08 have verified prerequisites. Keep all other scope on the board.
- Rebuild with node sync.mjs for compiler edits, node tools/build-routes.js --studio-only from Codefield-Current for scene edits, and node publish-site.mjs ../../../Portfolio/iron-core for board changes. Verify branches and Pages after pushing.
