# Release provenance

Iron records **unsigned, in-repo provenance** for its release source inputs and
checksums for locally built release artifacts: the CLI executable and its
CycloneDX SBOM. It does not sign artifacts and makes no Sigstore, GPG,
key-based or external attestation claim. Tags, crate publication and any
external signing stay owner-only (see [`RELEASE.md`](../RELEASE.md)).

## Files

- `release/provenance.json` — schema-1 metadata: commit, branch, dirty state,
  timestamp, toolchain versions, source file sizes and SHA-256 checksums.
- `release/SHA256SUMS` — the same source checksums in `sha256sum` format.
- `scripts/release-provenance.mjs` — the dependency-free Bun/Node generator and
  `--check` verifier for the source snapshot.
- `release/built-artifacts.json` — schema-1 record for the locally built `iron`
  release executable and its CycloneDX SBOM: paths, sizes, SHA-256, build
  command, target host, toolchain and working-tree state.
- `release/BUILT_ARTIFACTS.sha256` — the executable and SBOM checksums in
  `sha256sum` format.
- `scripts/release-artifacts.mjs` — generator and `--check` verifier for the
  built-artifact record. It regenerates the SBOM with `scripts/sbom.mjs` before
  writing; `--build` runs the release build first, and `--check` cannot be
  combined with `--build`.

The source artifact set is the **full source snapshot**: every tracked and
untracked non-ignored repository file (crate sources and tests, docs,
manifests, lockfile, conformance contract and cases, Go sources, scripts,
generated site docs and CI workflows), except the four generated release
records themselves (`release/provenance.json`, `release/SHA256SUMS`,
`release/built-artifacts.json` and `release/BUILT_ARTIFACTS.sha256`).
Excluding generated records means the source and built-artifact records never
invalidate each other, so they can be regenerated in either order. The four
generated records also do not count as dirty source files. On a clean source
commit, both generators record `dirty: false` and that commit. Commit the four
record files as a separate records-only commit. `--check` requires the record
to have `dirty: false` and the working tree to have no uncommitted changes
outside the four generated records. It accepts `HEAD` when it equals the
recorded commit or when `HEAD` is one records-only commit whose parent is the
recorded commit and that changes only the four generated release records; any
other commit fails. The shared git rules live in `scripts/release-records.mjs`
and are tested by `bun test scripts/release-records.test.mjs`.

The built record covers `target/release/iron.exe` and `target/sbom.cdx.json`
on the host that ran the build; neither file is committed. `scripts/sbom.mjs`
generates the CycloneDX 1.5 SBOM (473 components on the recorded tree). Crate
tarballs and vendored dependencies are not included. The checked-in records
are generated on a clean source commit and committed as a records-only
follow-up; both `--check` commands pass on the current branch HEAD. Regenerate
both on any later source commit before tagging.

## Reproduce and verify

```bash
# Build the release CLI (or use an existing target/release/iron.exe), then
# regenerate the SBOM and write and verify the built-artifact checksum record
cargo build --release -p iron-cli --locked
bun scripts/release-artifacts.mjs
bun scripts/release-artifacts.mjs --check

# Or build and write the record in one step
bun scripts/release-artifacts.mjs --build

# Regenerate the source snapshot record (generated release records excluded)
bun scripts/release-provenance.mjs

# Verify every recorded source size and SHA-256 against the working tree
bun scripts/release-provenance.mjs --check

# Test the shared release-record git checks
bun test scripts/release-records.test.mjs

# Clean-commit workflow: commit the source tree first, then regenerate both
# records on that clean commit and commit the four record files as a separate
# records-only follow-up commit
bun scripts/release-provenance.mjs
bun scripts/release-artifacts.mjs
git add release/provenance.json release/SHA256SUMS release/built-artifacts.json release/BUILT_ARTIFACTS.sha256
git commit -m "Refresh release provenance records"
bun scripts/release-provenance.mjs --check
bun scripts/release-artifacts.mjs --check
```

Set `GO=/path/to/go` if the Go toolchain is not on `PATH` and you want its
version recorded in the source provenance. `release-artifacts.mjs --check`
accepts a recorded commit equal to `HEAD` or one records-only follow-up commit
whose parent is the recorded commit and that changes only the four generated
release records, rejects `dirty: true` records and uncommitted source changes,
and requires the recorded rustc host to match this host. It reads both
`target/release/iron.exe` and `target/sbom.cdx.json`; a missing artifact fails
with the build command to run. Passing `--check` with `--build` is rejected so a check cannot silently
skip or repeat the build.

## What the records do and do not claim

- They record the working tree honestly. The checked-in records are generated
  on a clean source commit with `dirty: false` and committed as a records-only
  follow-up; both `--check` commands pass on the current branch HEAD. Any later
  source commit needs new records before tagging. `--check` accepts `HEAD`
  when it equals the recorded commit or when `HEAD` is one records-only commit
  whose parent is the recorded commit and that changes only the four generated
  release records, and rejects `dirty: true` records and uncommitted source
  changes.
- The current built record covers two artifacts: `target/release/iron.exe`
  built with `cargo build --release -p iron-cli --locked` on
  `x86_64-pc-windows-gnu` with rustc 1.100.1; and `target/sbom.cdx.json`, 473
  components, generated by `scripts/sbom.mjs`. Sizes and SHA-256 are recorded
  in `release/built-artifacts.json` and `release/BUILT_ARTIFACTS.sha256`;
  `bun scripts/release-artifacts.mjs --check` passes on both artifacts. This is
  a checksum record of one local build, not a reproducible-build proof, and the
  SBOM does not cover crate tarballs.
- Source `--check` reads raw file bytes and fails on a changed size, a changed
  SHA-256, a missing artifact, an unrecorded release input, a malformed
  manifest, a `SHA256SUMS` mismatch, a record without `dirty: false`, an
  uncommitted source change outside generated records, or a recorded commit
  that is neither `HEAD` nor the parent of a records-only `HEAD` commit. Built
  `--check` fails on a missing executable or SBOM, a size or SHA-256 mismatch, a
  record without `dirty: false`, an uncommitted source change outside generated
  records, a recorded commit that is neither `HEAD` nor the parent of a
  records-only `HEAD` commit, a different rustc host, missing or malformed
  required fields, an unexpected artifact name, kind or SBOM path, or a
  `BUILT_ARTIFACTS.sha256` mismatch.
- Neither record is a signature, transparency-log entry, reproducible-build
  proof or statement that the artifacts were published. No external keys exist
  in this workspace and none are claimed.
- The canonical Go repository, live S3 and external security review remain
  open as listed in [`RELEASE.md`](../RELEASE.md); live CI passed for A2-06 and
  A2-08 at commit `f4d513c`.
