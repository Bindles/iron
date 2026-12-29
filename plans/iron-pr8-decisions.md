# Iron PR #8 decisions for Nick

- [ ] Created-time stamp: keep Windows creation-time stamp or drop it. Pick: keep. Why: catches an old-mtime atomic replace on Windows. Cost of drop: that replace is missed again.
- [ ] E6 body type: accept bytes::Bytes or keep Vec<u8>. Pick: accept. Why: matches hot reload bodies. Cost of keep: drop the bytes commits and keep "E6 not merged".
- [ ] i18n translate_in: new signature (defaults + scopes) or keep old. Pick: new. Why: one call covers chain and scope. Cost of old: split into new functions.
- [ ] Branch history: rewrite feat/clippy-clean and fix/iron-mail-clippy or leave as is. Pick: leave. Why: avoids a force push. Cost of rewrite: force-with-lease plus a rebuild.