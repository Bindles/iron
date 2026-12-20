#!/usr/bin/env bun
// Write or check in-repo release provenance.
//
//   bun scripts/release-provenance.mjs           # write release/provenance.json and release/SHA256SUMS
//   bun scripts/release-provenance.mjs --check   # verify the recorded checksums
//
// This is unsigned, in-repo provenance. It records SHA-256 checksums of the
// full release source snapshot (every tracked and untracked non-ignored file,
// except the generated release records) and honest metadata about the
// working tree. The four generated release records do not count as dirty
// source files, so a clean commit can record dirty=false and the records can
// be committed as a records-only follow-up; --check accepts that follow-up
// while only release records changed after the recorded commit. It does not sign anything and makes no Sigstore, GPG, key-based
// or external attestation claim. Publication and tags stay owner-only (see
// RELEASE.md).
//
// Set GO=/path/to/go if the Go toolchain is not on PATH and you want its
// version recorded. Verification never depends on toolchain versions.

import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const defaultManifest = "release/provenance.json";
const defaultSums = "release/SHA256SUMS";

const explicitInputs = [
  "Cargo.toml",
  "Cargo.lock",
  "rust-toolchain.toml",
  "LICENSE",
  "README.md",
  "AUTH.md",
  "AUTH_SCOPES.md",
  "GO-PARITY.md",
  "RELEASE.md",
  "VERSIONING.md",
  "CHANGELOG.md",
  "conformance/fixture/spec.json",
  "conformance/vectors.json",
  "conformance/schema/case.schema.json",
  "conformance/schema/report.schema.json",
  "conformance/schema/describe.schema.json",
  "go/go.mod",
  "go/go.sum",
  "site/public/llms.txt",
  "site/public/sitemap.xml",
  "scripts/sbom.mjs",
];

function parseArgs(argv) {
  let check = false;
  let manifest = defaultManifest;
  let sums = defaultSums;
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--check") {
      check = true;
    } else if (arg === "--out") {
      index += 1;
      if (!argv[index]) throw new Error("--out needs a path");
      manifest = argv[index];
    } else if (arg === "--sums") {
      index += 1;
      if (!argv[index]) throw new Error("--sums needs a path");
      sums = argv[index];
    } else if (arg === "-h" || arg === "--help") {
      console.log(
        "usage: bun scripts/release-provenance.mjs [--check] [--out PATH] [--sums PATH]",
      );
      process.exit(0);
    } else {
      throw new Error(`unknown argument: ${arg}`);
    }
  }
  return { check, manifest, sums };
}

function walkManifests(directory, found = []) {
  const full = join(root, directory);
  if (!existsSync(full)) return found;
  for (const entry of readdirSync(full, { withFileTypes: true })) {
    if (entry.name === "target" || entry.name === "node_modules" || entry.name === ".git") {
      continue;
    }
    const path = `${directory}/${entry.name}`;
    if (entry.isDirectory()) {
      walkManifests(path, found);
    } else if (entry.isFile() && entry.name === "Cargo.toml") {
      found.push(path);
    }
  }
  return found;
}

// Generated release records are excluded from the source snapshot so the
// source and built-artifact records never invalidate each other.
const provenanceOutputs = new Set([
  "release/provenance.json",
  "release/SHA256SUMS",
  "release/built-artifacts.json",
  "release/BUILT_ARTIFACTS.sha256",
]);

function gitSourceFiles() {
  const output = commandOutput("git", ["ls-files", "--cached", "--others", "--exclude-standard"]);
  return output ? output.split(/\r?\n/).filter(Boolean) : [];
}

function artifactPaths() {
  const paths = new Set([
    ...explicitInputs,
    ...walkManifests("crates"),
    ...walkManifests("examples"),
    ...gitSourceFiles(),
  ]);
  for (const output of provenanceOutputs) paths.delete(output);
  return [...paths]
    .filter((path) => {
      const full = resolve(root, path);
      return existsSync(full) && statSync(full).isFile();
    })
    .sort();
}

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function workspaceVersion() {
  const cargo = readFileSync(join(root, "Cargo.toml"), "utf8");
  const workspace = cargo.match(/\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m);
  return workspace ? workspace[1] : "0.0.0";
}

function commandOutput(command, args) {
  try {
    return execFileSync(command, args, {
      cwd: root,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
  } catch {
    return null;
  }
}

function optionalVersion(command, args) {
  const output = commandOutput(command, args);
  return output ? output.split(/\r?\n/)[0] : null;
}

function gitState() {
  const commit = commandOutput("git", ["rev-parse", "HEAD"]);
  const branch = commandOutput("git", ["branch", "--show-current"]) || null;
  let statusLines = [];
  try {
    statusLines = execFileSync("git", ["status", "--porcelain=v1", "--untracked-files=normal"], {
      cwd: root,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    })
      .split(/\r?\n/)
      .filter(Boolean);
  } catch {
    statusLines = [];
  }
  const dirtyFiles = statusLines
    .map((line) => line.slice(3).replaceAll("\\", "/"))
    .filter((path) => !provenanceOutputs.has(path));
  return {
    commit,
    branch,
    dirty: dirtyFiles.length > 0,
    dirty_file_count: dirtyFiles.length,
  };
}

function recordsOnlyDescendant(recorded, head) {
  if (commandOutput("git", ["merge-base", "--is-ancestor", recorded, head]) === null) {
    return { ok: false, detail: "recorded commit is not an ancestor of HEAD" };
  }
  const changed = commandOutput("git", ["diff", "--name-only", recorded, head]);
  const files = changed
    ? changed
        .split(/\r?\n/)
        .filter(Boolean)
        .map((path) => path.replaceAll("\\", "/"))
    : [];
  if (files.length === 0) {
    return { ok: false, detail: "no file changes between recorded commit and HEAD" };
  }
  const outside = files.filter((path) => !provenanceOutputs.has(path));
  if (outside.length > 0) {
    return { ok: false, detail: `non-release files changed: ${outside.join(", ")}` };
  }
  return { ok: true, files };
}

function buildArtifacts(paths = artifactPaths()) {
  return paths.map((path) => {
    const full = resolve(root, path);
    if (!existsSync(full)) {
      throw new Error(`release input does not exist: ${path}`);
    }
    const bytes = readFileSync(full);
    return { path, bytes: bytes.length, sha256: sha256(bytes) };
  });
}

function renderSums(artifacts) {
  return `${artifacts
    .map((artifact) => `${artifact.sha256}  ${artifact.path}`)
    .join("\n")}\n`;
}

function writeProvenance({ manifest, sums }) {
  const paths = artifactPaths();
  const artifacts = buildArtifacts(paths);
  const goVersion = optionalVersion(process.env.GO || process.env.GO_BIN || "go", ["version"]);
  const document = {
    schemaVersion: 1,
    kind: "in-repo-provenance",
    signed: false,
    signing_statement:
      "Unsigned in-repo provenance. No Sigstore, GPG, key-based or external attestation is claimed.",
    subject: {
      name: "iron",
      version: workspaceVersion(),
      ...gitState(),
    },
    generated_at_utc: new Date().toISOString(),
    toolchain: {
      bun: optionalVersion("bun", ["--version"]),
      node: process.version,
      rustc: optionalVersion("rustc", ["--version"]),
      cargo: optionalVersion("cargo", ["--version"]),
      go: goVersion,
    },
    artifact_set:
      "Full release source snapshot: every tracked and untracked non-ignored repository file (crate sources and tests, docs, manifests, lockfile, conformance contract and cases, Go sources, scripts, generated site docs and CI workflows) except generated release records (release/provenance.json, release/SHA256SUMS, release/built-artifacts.json and release/BUILT_ARTIFACTS.sha256). Built binaries, the SBOM, crate tarballs and vendored dependencies are not included; the four release records may be committed as a records-only follow-up to the recorded commit. This is an unsigned source-snapshot provenance on the recorded commit and dirty state, not an external attestation.",
    reproduce: [
      "bun scripts/release-provenance.mjs",
      "bun scripts/release-provenance.mjs --check",
    ],
    artifacts,
  };

  const manifestPath = resolve(root, manifest);
  const sumsPath = resolve(root, sums);
  mkdirSync(dirname(manifestPath), { recursive: true });
  mkdirSync(dirname(sumsPath), { recursive: true });
  writeFileSync(manifestPath, `${JSON.stringify(document, null, 2)}\n`);
  writeFileSync(sumsPath, renderSums(artifacts));
  console.log(
    `wrote ${relative(root, manifestPath)} and ${relative(root, sumsPath)} (${artifacts.length} artifacts, dirty=${document.subject.dirty})`,
  );
  console.log("unsigned in-repo provenance; no external signing claim");
}

function checkProvenance({ manifest, sums }) {
  const manifestPath = resolve(root, manifest);
  const sumsPath = resolve(root, sums);
  if (!existsSync(manifestPath)) {
    throw new Error(`${manifest} is missing; run the script without --check first`);
  }
  if (!existsSync(sumsPath)) {
    throw new Error(`${sums} is missing; run the script without --check first`);
  }
  const document = JSON.parse(readFileSync(manifestPath, "utf8"));
  const problems = [];
  const head = commandOutput("git", ["rev-parse", "HEAD"]);
  let recordsFollowUp = false;
  if (document.subject?.commit && head && document.subject.commit !== head) {
    const relation = recordsOnlyDescendant(document.subject.commit, head);
    if (relation.ok) {
      recordsFollowUp = true;
    } else {
      problems.push(
        `recorded commit ${document.subject.commit} does not match HEAD ${head} or a records-only child commit; regenerate provenance for this commit (${relation.detail})`,
      );
    }
  }
  if (document.schemaVersion !== 1) problems.push("schemaVersion is not 1");
  if (document.kind !== "in-repo-provenance") problems.push("kind is not in-repo-provenance");
  if (document.signed !== false) problems.push("signed must be false");
  if (typeof document.signing_statement !== "string" || !/unsigned/i.test(document.signing_statement)) {
    problems.push("signing_statement must state that provenance is unsigned");
  }
  if (!Array.isArray(document.artifacts) || document.artifacts.length === 0) {
    problems.push("artifacts must be a non-empty list");
  }

  const artifacts = Array.isArray(document.artifacts) ? document.artifacts : [];
  const seen = new Set();
  for (const artifact of artifacts) {
    if (!artifact || typeof artifact.path !== "string") {
      problems.push("artifact entry has no path");
      continue;
    }
    if (seen.has(artifact.path)) problems.push(`duplicate artifact path: ${artifact.path}`);
    seen.add(artifact.path);
    const full = resolve(root, artifact.path);
    if (!existsSync(full)) {
      problems.push(`missing artifact: ${artifact.path}`);
      continue;
    }
    const bytes = readFileSync(full);
    if (statSync(full).isDirectory()) {
      problems.push(`artifact is a directory: ${artifact.path}`);
      continue;
    }
    if (bytes.length !== artifact.bytes) {
      problems.push(`size mismatch: ${artifact.path} (${artifact.bytes} recorded, ${bytes.length} now)`);
    }
    const digest = sha256(bytes);
    if (digest !== artifact.sha256) {
      problems.push(`sha256 mismatch: ${artifact.path}`);
    }
  }

  const expectedPaths = artifactPaths();
  for (const path of expectedPaths) {
    if (!seen.has(path)) problems.push(`artifact not recorded: ${path}`);
  }

  const expectedSums = renderSums(artifacts);
  const actualSums = readFileSync(sumsPath, "utf8");
  if (actualSums !== expectedSums) {
    problems.push(`${sums} does not match the manifest artifact list`);
  }

  if (problems.length > 0) {
    for (const problem of problems) console.error(`provenance check: ${problem}`);
    process.exit(1);
  }
  console.log(
    `provenance check passed: ${artifacts.length} artifacts match ${manifest} and ${sums} (recorded commit ${document.subject?.commit}${recordsFollowUp ? " with release records committed after it" : " at HEAD"}, recorded dirty=${document.subject?.dirty}, no signing claim)`,
  );
}

try {
  const options = parseArgs(process.argv.slice(2));
  if (options.check) {
    checkProvenance(options);
  } else {
    writeProvenance(options);
  }
} catch (error) {
  console.error(`release-provenance: ${error.message}`);
  process.exit(1);
}
