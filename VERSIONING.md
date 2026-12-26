# Versioning

Iron follows [Semantic Versioning 2.0.0](https://semver.org/) for the Rust
workspace and the Go module in `go/`.

## Current version

The 1.0.0 release is dated 2026-12-18. The Rust workspace version is `1.0.0`
(`Cargo.toml` `[workspace.package]`), and every workspace crate inherits it or
names it in its path dependency requirement. The in-repo Iron 2.0 work is
unreleased and additive in this working tree; it does not change the workspace
version or cut a tag. The Go module keeps its own tag sequence with the Go
module prefix, `go/vX.Y.Z`; the in-repo `go/` copy stays at `go/v0.1.0` until a
new Go tag is cut.

## What the version covers

- The public API of every crate published from this workspace: `iron-framework`
  (package `iron`), the `iron-*` crates, `hotreload*` crates, `abi-fingerprint`,
  `iron-derive`, `iron-cli` and `rust-anything`.
- The documented behaviour of that API, including the framework's promise
  ledger in [`DOCTRINE.md`](DOCTRINE.md).
- The shared HTTP conformance contract in `conformance/` for the behaviours it
  covers.
- The Go auth module surface under `go/auth` when tagged as `go/vX.Y.Z`.

Private items, `#[doc(hidden)]` items, the fixture application in
`examples/conformance`, examples, benchmarks, fuzz targets and test helpers are
not part of the stable surface. Changing them is not a breaking change.

## Rules

- **MAJOR** (`X`) changes for any breaking change to the public API or to a
  documented default: removing or renaming an item, changing a signature,
  adding a required struct field, changing an observable default, raising the
  MSRV, or changing a documented guarantee.
- **MINOR** (`Y`) changes for additive public API, new features and
  deprecations. Existing code must keep compiling and behaving the same.
- **PATCH** (`Z`) changes for backwards-compatible bug fixes, documentation
  fixes and internal improvements. No new public API.
- Before 1.0.0, minor releases could contain breaking changes. From 1.0.0 on,
  the rules above apply.
- One version number spans the workspace. Crates release together so the
  dependency graph stays consistent.
- Each release has a dated section in [`CHANGELOG.md`](CHANGELOG.md) and any
  source-compatibility actions in [`UPGRADING.md`](UPGRADING.md).

## MSRV

The minimum supported Rust version is **1.89**, declared as
`rust-version = "1.89"` in the workspace and inherited by every crate. The
MSRV follows the same rules as the rest of the public surface: raising it is a
breaking change and needs at least a minor release. The CI workflows currently
use the stable Rust toolchain, so 1.89 is declared and checked by hand, not
CI-verified by a dedicated MSRV job. A patch release never raises it.

## Deprecation

1. Mark the item with `#[deprecated(since = "X.Y.Z", note = "...")]`, naming
   its replacement.
2. Keep it working for at least one minor release after the release that
   introduced the deprecation.
3. Add an entry to [`UPGRADING.md`](UPGRADING.md) with the action to take.
4. Remove it only in a major release, or in a later minor release after the
   advertised window has passed.

Documentation-only promises can be deprecated the same way: mark the section
deprecated, name the replacement, and record the action in `UPGRADING.md`.

## Release provenance

[`release/provenance.json`](release/README.md) and `release/SHA256SUMS` record
SHA-256 checksums of the release source inputs plus the commit, branch, dirty
state, timestamp and toolchain versions that produced them. The record is
unsigned in-repo provenance: it uses no Sigstore, GPG, key-based or external
attestation, and makes no such claim. Reproduce or verify it with:

```bash
bun scripts/release-provenance.mjs
bun scripts/release-provenance.mjs --check
```

Regenerate the provenance on the clean release commit before tagging. The
checked-in snapshot may honestly say `dirty: true` while work is uncommitted.

## Tagging and publishing

Release tags are annotated `vX.Y.Z` (for example `v1.0.0`) and point at the
release commit on `main`. Go module tags use `go/vX.Y.Z` and point at the
commit that contains that module state. Tags and crates are pushed and
published by the owner; see [`RELEASE.md`](RELEASE.md).
