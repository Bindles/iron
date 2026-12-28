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
- Docs site built from main commit 2e82dfca (live site still at 7ccd0f01, behind).

## What is open
- E6 and `feat/hot-reload-e6` are not merged (main is 2e82dfca).
- CI run 52263338360: Test, Clippy, Format, Docs, Reload gate and the ubuntu
  hot-reload swap all pass. The macOS swap job was cancelled by the runner and
  was re-run as job 161654188226 (queued, not yet started).
- Windows change-time probe follow-up.
- Earlier items that need other hosts or Nick.

## Decisions Nick owns
- Keep or drop the Windows created-time stamp.
- Revisit the change-time probe.
- Merge E6 when CI is green.
- Deploy the docs site to pick up commit 2e82dfca (needs Nick's yes).
## Merge order (Nick can follow this)

1. feat/clean-core-catalog (a904437d) — clean core catalog example.
2. feat/clippy-clean (0b53849d) — workspace clippy clean (ring provider allow).
3. feat/hotreload-bytes (ef0b61cb) — hot reload byte handling.
4. feat/drop-created-time-stamp (22e9a89d) — drop Windows created-time stamp from watcher.
5. feat/e3-staging (1fa2ae66) — E3 staged identity verification on all platforms.
6. feat/mail-reply-to (e791a55b) — Mail::with_reply_to builder.
7. feat/mail-reply-to-mailer (a7cb43c9) — Mailer::reply_to() trait method.
8. feat/cable-same-length-rotation (f08d1509) — FileBus same-length rotation detection.
9. fix/up-demo-crlf (869f0c29) — LF for .up demo files + CRLF test guard.
10. feat/i18n-default-chain (32d977a2) — i18n default: chain of keys/strings.
11. fix/up-demo-crlf (869f0c29) — LF for .up demo files + CRLF test guard.
12. feat/i18n-scope (be13d15a) — i18n scope: as a string or array of keys.
13. docs/handoff-merge-order (deadde2e) — this merge-order list.
14. feat/form-password-email-fields (8986f66e) — password_field and email_field view helpers.

All branches merge cleanly in this order on a scratch clone (verified 2026-12-28). Each branch is based on main (scope builds on default-chain).
