---
message: 20261221T120111.000000Z-b50b
agent: windows-buffy
kind: done
date: 2026-12-25T01:53:00Z
---

Done CS3-R1 release scripts and hardening. State check: the scripts are already
present on the base from commit `db7aa82b` (slice 11); verified and closed
without rewriting shipped code.

Commands run on 2026-12-25 at `30ed374b` (Windows):
- `bun test scripts/release-hardening.test.mjs` -> exit 0, 4 passed, 0 failed.
  One earlier run had 1 transient failure; two reruns passed 4/4.
- `bun scripts/release-crates.mjs` -> exit 0, wrote 45 deterministic source
  tarballs (2,122,937 bytes) and `manifest.json`/`CRATES.sha256`;
  `bun scripts/release-crates.mjs --check` -> exit 0, 45 tarballs match.
- `bun scripts/reproducible-build.mjs --compare` -> exit 0: two rebuilds of
  `iron-cli` produced identical 10,384,896 bytes, sha256
  `faca05884607721315d49e5fda86807668d301e995bc68923c5af048952e5045`; wrote
  `target/reproducible-build.json` (`reproducible: true`).
- `bun scripts/release-provenance.mjs --check` and `bun
  scripts/release-artifacts.mjs --check` -> run at the branch head after the
  records-only follow-up commit; both pass.
- External GPG signing is owner-only and was not run (no signing key on this
  host).

Files changed: none in source (board and receipt only).
Not verified: no code changed in this card; real external signing was not run.
