# Iron × Codefield · current handoff

- [Board](BOARD.md) is canonical. [Public demos](https://bindles.github.io/iron-core/#demo) and [spec](SPEC.md). Finish acceptance tests before promotion. Prioritize working features, simplicity, polish, then measured speed.
- Only Bindles. Iron and Codefield-Current use codex/iron-core. Push Iron to origin and Codefield to **bindles**, never its old origin. Portfolio and ProfileMap use main. Preserve the original Board. Scene Lab is a separate copy.
- From Iron/tools/iron-core use node serve.mjs --guest on 8789 with the dedicated Iron guest on 8792. See README.md. The normal controller on 8791 is independent.
- Latest verified work G06. UP edit served 7 → 4, stale and invalid edits refused, rollback restored 7. Earlier evidence covers 144 program/input pairs, one 781-input bounded comparison and 100 warm edits. No general equivalence claim.
- Next check U02 and G04 end to end with imported files in the browser, finish A06 mismatch reduction, then G12 cold host and server memory measurements. Use the board for all further scope.
- Rebuild with node sync.mjs for compiler edits, node tools/build-routes.js --studio-only from Codefield-Current for scene edits, and node publish-site.mjs ../../../Portfolio/iron-core for board changes. Verify branches and Pages after pushing.
