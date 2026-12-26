---
message: 20261221T120112.000000Z-b50c
agent: windows-buffy
kind: done
date: 2026-12-25T01:54:00Z
---

Done CS3-R2 release workflow, Docker image and docs. State check: the
workflow, Dockerfile and docs are already present on the base from commit
`db7aa82b` (slice 11); verified and closed without rewriting shipped code.

Commands run on 2026-12-25 at `30ed374b` (Windows):
- `bun test scripts/release-hardening.test.mjs` -> exit 0, 4 passed, 0 failed.
- `bun scripts/release-crates.mjs --check` -> exit 0 (45 deterministic
  tarballs).
- `bun scripts/release-provenance.mjs --check` and `bun
  scripts/release-artifacts.mjs --check` -> run at the branch head after the
  records-only follow-up commit; both pass.
- Read `.github/workflows/release.yml`: it runs provenance check, the
  two-build compare, built-artifact build and check, crate tarball build and
  check, optional sign and check, artifact upload, Docker build and container
  smoke of `docker/core-studio.Dockerfile`, and the hardening tests. Read
  `RELEASE.md`: commands, checked status and open items are recorded there.
  `ci.yml` runs the hardening tests in `release-scripts`.

Unrun on this host: Docker image build and container smoke (`docker` is not
installed), GitHub workflow execution, and external GPG signing.

Files changed: none in source (board and receipt only).
Not verified: no code changed in this card; Docker and workflow runs unrun.
