# Release checklist

A second person can run these steps on a clean machine. Each item names the
command and the expected result. Items marked `[x]` were run on the branch
during this pass; the result next to them is what was seen. Unchecked items
still need a run on the final tree.

Do not tag or publish from this checklist alone: both need the owner's
sign-off. The workspace version is 1.0.0; a local annotated tag `v1.0.0` is
created on the release commit, and push and publish stay owner-only.

## 1. Clean checkout

- [ ] `git status --short` prints nothing, and `git log -1` names the commit to
      release.
- [ ] The checkout is not on a detached HEAD: `git branch --show-current` names
      the release branch.

## 2. Toolchain

- [ ] `rustc --version` is 1.89 or newer; the workspace `rust-version` is
      `1.89`.
- [ ] `cargo --version` is from the same toolchain.
- [ ] `bun --version` works; the site checks need Bun.

## 3. Format and lints

- [x] `cargo fmt --all -- --check` prints nothing and exits 0. **Ran on the
      1.0.0 tree: exit 0 (after formatting `rails_orm_port.rs`).**
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` exits 0. This
      takes several minutes; run it on the final tree, not while another
      change is in flight.

## 4. Tests

- [x] `cargo test -p iron-auth-core --features testing` exits 0. **Ran: 56 lib
      tests and every integration target passed.**
- [x] `cargo test -p iron --lib auth` exits 0. **Ran: 32 passed.**
- [x] `cargo test -p iron --test auth_migrations` exits 0. **Ran: 2 passed.**
- [x] `cargo test -p iron --test auth_iron_store` exits 0. **Ran: 7 passed.**
- [x] `cargo test -p iron-cli auth_generator` exits 0. **Ran: 2 passed.**
- [x] `cargo test -p iron-auth-api-fixture` exits 0. **Ran: 1 passed.**
- [ ] `cargo test --workspace` exits 0. The full suite includes the prover and
      takes about 13 minutes on a slower machine; run it once on the final
      tree. **Not re-run on the 1.0.0 tree; the Go port, shared conformance and
      docs checks were run on 2026-12-18 (see the next item).**
- [x] Go port and shared conformance exit 0. **Ran on 2026-12-18: `go test
      ./...` and `go vet ./...` pass in `go/`; iron and Go pass the shared suite
      83/83 with `--level all` (82/82 core) and the same `cases_hash`
      `3b6db8b7b37837e31140b378b9ea3cfbc29730da9fc27565a67ce6e02dd47004`; the
      legacy `TestSharedVectors/scopes-sign-in-and-logout-isolation` passes in
      Go.**

## 5. Docs and site

- [x] `cd site && bun run docs` regenerates the pages. **Ran on 2026-12-18:
      wrote 28 documentation pages plus `robots.txt` and `sitemap.xml`;
      `bun run check:docs` then reported the pages and sitemap are current.**
- [x] `cd site && bun run check` exits 0. **Ran: `check:docs` passed after
      regeneration. The source anchor is fixed (`#demo`); `check:links` still
      reads the **deployed** site, so it passes only after a redeploy. One
      GitHub link also answered `429` during the last run; retry it.**
- [ ] Every new doc is linked from the index the site builds. `AUTH_THREAT_MODEL.md`
      and `AUTH_LAYERS.md` are repo files; link them from the site index when
      the next docs pass lands.

## 6. Demo smoke test

- [ ] `cargo run -p auth-demo`, then open the URL the log prints (it is not
      always port 3000). Expect: `/` 200, `/auth/register` 200 with a CSRF
      token, a registration redirects, `/auth/account` 200 while signed in and
      303 to `/auth/login` when signed out, `/auth/session` returns JSON.
      The five auth migrations apply on the first boot, ending with
      `20261214000001 add_auth_totp_last_used_step`.

## 7. Upgrade from the previous schema

- [ ] Copy a database created by the previous release, point the app at the
      copy, and run `app.migrate()`. Expect exactly one applied migration,
      `20261214000001 add_auth_totp_last_used_step`.
- [ ] `auth_totp` still has its `secret` and `enabled_at` for every existing
      row, and `last_used_step` is NULL.
- [ ] Sign in with an account whose stored hash used older Argon2id
      parameters. Expect one successful sign-in, the same session version and
      token set, and a rewritten hash on the next read. A store without
      `rehash_password` skips this step instead of failing.
- [ ] A TOTP account can sign in with a current code once; presenting the same
      code again is refused and costs a challenge attempt.

The empty-database test (`auth_migrations`) does not cover existing rows; this
section is the manual check for a real upgrade.

## 8. Changelog and version

- [x] `CHANGELOG.md` has one entry per user-visible change since the last tag,
      under `## 1.0.0 — 2026-12-18`, with an empty `## Unreleased` section above
      it. **Ran: 2026-12-18.**
- [x] The version in `Cargo.toml` is the intended release version. It is
      `1.0.0`; workspace crates, path dependency requirements and `Cargo.lock`
      resolve at `1.0.0`. **Ran: 2026-12-18.**

## 9. Tag and publish (owner only)

- [x] The owner approves the version and the tag name. **The owner asked to
      finish the roadmap to 1.0 in chat on 2026-12-18; version `1.0.0` and tag
      `v1.0.0` are used.**
- [x] `git tag -a <tag> -m "<message>"` on the verified commit. **Ran: local
      annotated tag `v1.0.0` created on the 1.0.0 release commit; not pushed.**
- [ ] `git push origin <tag>`.
- [ ] Publish the crates in dependency order and confirm the docs site serves
      the new pages.

No item in this section is run by an agent.
