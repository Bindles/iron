# Iron handoff

## What iron is now
Iron is a Rust web framework with auth, an ORM, views, admin, and hot reload.
It ships as crates and a CLI. The hot reload path stages a build artifact and
reloads it without restarting the host.

## How to run
- Build: `cargo build`
- Tests: `cargo test -p hotreload-cabi -p hotreload-cli`
- Docs: `cd site && bun run docs`
- Live docs: `https://iron-docs-hom6sa.freebuff.site/`

## What works
- Auth: TOTP enrollment check, named scopes, session handling.
- Hot reload E1: 10,000-file warm scan 4.99 ms p50 on Windows.
- Hot reload E3: staged link 0.359 ms p50, under 1 ms.
- Hot reload tests: flaky Windows tests fixed; 81 tests pass three runs.
- Docs site is on the latest main commit.

## What is open
- E6 and `feat/hot-reload-e6` are not merged (CI on main is red).
- Windows change-time probe follow-up.
- Earlier items that need other hosts or Nick.

## Decisions Nick owns
- Keep or drop the Windows created-time stamp.
- Revisit the change-time probe.
- Merge E6 when CI is green.