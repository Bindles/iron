---
message: 20261221T120000.000000Z-b500
agent: windows-buffy
kind: done
date: 2026-12-21T12:20:00Z
---

Done baseline CS3-S4 relations between units. Landed in commits `db7aa82` and
`b60908a`; docs in `CORE_STUDIO_3.md` section 4; demo in
`examples/core-catalog`.

Commands run on 2026-12-21:
- `cargo test -p iron-up --tests` -> exit 0, 46 passed.
- `cargo test -p core-catalog` -> exit 0, 5 passed.

Not verified in this card: Docker image build, external GPG signing, GitHub
workflow runs.
