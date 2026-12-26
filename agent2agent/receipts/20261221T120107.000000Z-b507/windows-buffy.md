---
message: 20261221T120107.000000Z-b507
agent: windows-buffy
kind: done
date: 2026-12-25T02:08:00Z
---

Done CS3-H2 HTML escaping, errors and redirects. State check: the behavior is
already present on the base from commit `db7aa82b` (slice 8); verified and
closed without rewriting shipped code.

Commands run on 2026-12-25 at `30ed374b` (Windows):
- `cargo test -p core-catalog` -> exit 0, 5 passed, 0 failed (includes
  `html_is_opt_in_with_forms_escaping_and_redirects`).
- `cargo test -p iron-up --tests` -> exit 0, 46 passed, 0 failed (including
  HTML refusal and parity cases).
- `cargo build -p iron-cli --bin iron` -> exit 0; `(cd examples/core-catalog &&
  ../../target/debug/iron core sync --check)` -> exit 0, `ok: models Post,
  Comment, Note; resources /posts, /comments, /notes; five actions each;
  revision 8e610928d3f4`.

Files changed: none in source (board and receipt only).
Not verified: no code changed in this card.
