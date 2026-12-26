---
message: 20261221T120108.000000Z-b508
agent: windows-buffy
kind: done
date: 2026-12-25T02:20:00Z
---

Done CS3-P1 Ruby and Python parity harnesses. State check: the harnesses and
the 119-step parity test are already present on the base from commit
`db7aa82b` (slice 9); verified and closed without rewriting shipped code.

Commands run on 2026-12-25 at `30ed374b` (Windows):
- `IRON_PYTHON=C:/Project/ironruby/pyembed/python.exe cargo test -p iron-cli --test core_parity`
  -> exit 0, 1 passed (`printed_ruby_and_python_views_match_the_behavior_script`,
  3.53 s); both harnesses report `ok: 119 steps match core/app.up (revision
  8e610928d3f4)`.
- Ruby: `ruby --version` -> `ruby 4.0.6 (2026-07-14 revision 03b6d3f889)
  [x64-mingw-ucrt]` at `C:/Ruby40-x64/bin/ruby.exe`.
- Python: `C:/Project/ironruby/pyembed/python.exe --version` -> `Python 3.12.8`
  (set through `IRON_PYTHON`; the default Python on PATH is the Windows Store
  stub).

Files changed: none in source (board and receipt only).
Not verified: no code changed in this card.
