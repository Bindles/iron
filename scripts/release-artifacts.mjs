#!/usr/bin/env bun
// Write or check in-repo checksums for the built Iron CLI release binary.
//
//   bun scripts/release-artifacts.mjs --build   # cargo build --release -p iron-cli, then write the record
//   bun scripts/release-artifacts.mjs           # write the record for already built target artifacts
//   bun scripts/release-artifacts.mjs --check   # verify the built executable, SBOM and recorded checksums
//
// This is unsigned, in-repo evidence for locally built release artifacts: the
// release CLI executable and the CycloneDX SBOM. They stay under target/ and
// are not committed. It makes no Sigstore, GPG, key-based or external
// attestation claim, and it is not a reproducible-build proof. Generated
// release records do not count as dirty source files, so a clean commit can
// record dirty=false and the records can be committed as a records-only
// follow-up; --check accepts that follow-up while only release records changed
// after the recorded commit.
//
// Usage options:
//   --build          run `cargo build --release -p iron-cli --locked` first (--check cannot combine with it)
//   --binary PATH    check or record a different executable path
//   --out PATH       manifest path (default release/built-artifacts.json)
//   --sums PATH      sha256sum-style path (default release/BUILT_ARTIFACTS.sha256)
//   --check          verify instead of write

import { createHash } from "node:crypto";
import { execFileSync, spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const defaultManifest = "release/built-artifacts.json";
const defaultSums = "release/BUILT_ARTIFACTS.sha256";
const buildArguments = ["build", "--release", "-p", "iron-cli", "--locked"];
const buildCommand = `cargo ${buildArguments.join(" ")}`;
const generatedRecords = new Set([
  "release/provenance.json",
  "release/SHA256SUMS",
  "release/built-artifacts.json",
  "release/BUILT_ARTIFACTS.sha256",
]);

function parseArgs(argv) {
  const options = {
    check: false,
    build: false,
    binary: null,
    manifest: defaultManifest,
    sums: defaultSums,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--check") {
      options.check = true;
    } else if (arg === "--build") {
      options.build = true;
    } else if (arg === "--binary" || arg === "--out" || arg === "--sums") {
      index += 1;
      if (!argv[index]) throw new Error(`${arg} needs a path`);
      const key = arg === "--binary" ? "binary" : arg === "--out" ? "manifest" : "sums";
      options[key] = argv[index];
    } else if (arg === "-h" || arg === "--help") {
      console.log(
        "usage: bun scripts/release-artifacts.mjs [--build] [--check] [--binary PATH] [--out PATH] [--sums PATH]",
      );
      process.exit(0);
    } else {
      throw new Error(`unknown argument: ${arg}`);
    }
  }
  if (options.check && options.build) {
    throw new Error("--check cannot be combined with --build; run --build first, then --check");
  }
  return options;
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

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function cargoTargetDirectory() {
  const metadata = JSON.parse(
    commandOutput("cargo", ["metadata", "--format-version", "1", "--no-deps"]) ||
      "{}",
  );
  return metadata.target_directory || join(root, "target");
}

function defaultBinaryPath() {
  const suffix = process.platform === "win32" ? ".exe" : "";
  return join(cargoTargetDirectory(), "release", `iron${suffix}`);
}

function rustHost() {
  const output = commandOutput("rustc", ["-vV"]);
  const match = output?.match(/^host:\s*(\S+)/m);
  return match ? match[1] : null;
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
    .filter((path) => !generatedRecords.has(path));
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
  const outside = files.filter((path) => !generatedRecords.has(path));
  if (outside.length > 0) {
    return { ok: false, detail: `non-release files changed: ${outside.join(", ")}` };
  }
  return { ok: true, files };
}

function recordedPath(binary) {
  const absolute = isAbsolute(binary) ? binary : resolve(root, binary);
  if (existsSync(absolute)) {
    return relative(root, absolute).replaceAll("\\", "/");
  }
  return binary.replaceAll("\\", "/");
}

function artifactPath(binary) {
  if (isAbsolute(binary)) return binary;
  return resolve(root, binary);
}

function renderSums(record) {
  return (
    record.artifacts
      .map((artifact) => `${artifact.sha256}  ${artifact.path}`)
      .join("\n") + "\n"
  );
}

function runBuild() {
  const result = spawnSync("cargo", buildArguments, { cwd: root, stdio: "inherit" });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`cargo build failed with exit code ${result.status}`);
  }
}

function runSbom() {
  mkdirSync(join(root, "target"), { recursive: true });
  const result = spawnSync(process.execPath, ["scripts/sbom.mjs", "target/sbom.cdx.json"], {
    cwd: root,
    stdio: "inherit",
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`SBOM generation failed with exit code ${result.status}`);
  }
}

function writeRecord(options) {
  if (options.build) runBuild();
  const binary = artifactPath(options.binary || defaultBinaryPath());
  if (!existsSync(binary) || statSync(binary).isDirectory()) {
    throw new Error(
      `built binary is missing: ${binary}; run \`${buildCommand}\` first or pass --build`,
    );
  }
  runSbom();
  const sbom = join(root, "target/sbom.cdx.json");
  if (!existsSync(sbom)) throw new Error("SBOM generation did not write target/sbom.cdx.json");
  const binaryBytes = readFileSync(binary);
  const sbomBytes = readFileSync(sbom);
  const record = {
    schemaVersion: 1,
    kind: "built-artifact-checksums",
    signed: false,
    signing_statement:
      "Unsigned in-repo checksums for locally built release artifacts. No Sigstore, GPG, key-based or external attestation is claimed.",
    subject: {
      name: "iron",
      binary: "iron",
      ...gitState(),
    },
    generated_at_utc: new Date().toISOString(),
    toolchain: {
      rustc: commandOutput("rustc", ["--version"]),
      cargo: commandOutput("cargo", ["--version"]),
      host: rustHost(),
    },
    build_command: buildCommand,
    artifact_set:
      "Locally built release artifacts under target/ (not committed): the iron CLI executable and its CycloneDX 1.5 SBOM (scripts/sbom.mjs). Their SHA-256 and size are recorded for the working tree named in subject; this is not a reproducible-build proof, makes no external attestation claim, and does not include crate tarballs. The record can be generated on a clean commit and committed as a records-only follow-up; external signing and reproducible-build proof stay open.",
    reproduce: [
      buildCommand,
      "bun scripts/release-artifacts.mjs",
      "bun scripts/release-artifacts.mjs --check",
    ],
    artifacts: [
      {
        name: "iron",
        kind: "executable",
        path: recordedPath(binary),
        bytes: binaryBytes.length,
        sha256: sha256(binaryBytes),
      },
      {
        name: "iron-sbom",
        kind: "sbom",
        path: "target/sbom.cdx.json",
        bytes: sbomBytes.length,
        sha256: sha256(sbomBytes),
      },
    ],
  };
  const manifestPath = resolve(root, options.manifest);
  const sumsPath = resolve(root, options.sums);
  mkdirSync(dirname(manifestPath), { recursive: true });
  mkdirSync(dirname(sumsPath), { recursive: true });
  writeFileSync(manifestPath, `${JSON.stringify(record, null, 2)}\n`);
  writeFileSync(sumsPath, renderSums(record));
  console.log(
    `wrote ${relative(root, manifestPath)} and ${relative(root, sumsPath)} (iron ${binaryBytes.length} bytes ${record.artifacts[0].sha256}; SBOM ${sbomBytes.length} bytes ${record.artifacts[1].sha256}; dirty=${record.subject.dirty})`,
  );
  console.log("unsigned in-repo built-artifact checksums; no external signing claim");
}

function checkRecord(options) {
  const manifestPath = resolve(root, options.manifest);
  const sumsPath = resolve(root, options.sums);
  if (!existsSync(manifestPath)) {
    throw new Error(`${options.manifest} is missing; run the script without --check first`);
  }
  if (!existsSync(sumsPath)) {
    throw new Error(`${options.sums} is missing; run the script without --check first`);
  }
  const record = JSON.parse(readFileSync(manifestPath, "utf8"));
  const problems = [];
  if (record.schemaVersion !== 1) problems.push("schemaVersion is not 1");
  if (record.kind !== "built-artifact-checksums") problems.push("kind is not built-artifact-checksums");
  if (record.signed !== false) problems.push("signed must be false");
  if (typeof record.signing_statement !== "string" || !/unsigned/i.test(record.signing_statement)) {
    problems.push("signing_statement must state that the checksums are unsigned");
  }
  if (record.build_command !== buildCommand) {
    problems.push(`build_command must be \`${buildCommand}\``);
  }
  if (typeof record.generated_at_utc !== "string" || Number.isNaN(Date.parse(record.generated_at_utc))) {
    problems.push("generated_at_utc must be a timestamp string");
  }
  const head = commandOutput("git", ["rev-parse", "HEAD"]);
  let recordsFollowUp = false;
  const subject = record.subject;
  if (!subject || typeof subject !== "object") {
    problems.push("subject is required");
  } else {
    if (typeof subject.commit !== "string" || !subject.commit) {
      problems.push("subject.commit is required");
    } else if (head && subject.commit !== head) {
      const relation = recordsOnlyDescendant(subject.commit, head);
      if (relation.ok) {
        recordsFollowUp = true;
      } else {
        problems.push(
          `recorded commit ${subject.commit} does not match HEAD ${head} or a records-only child commit; rebuild and regenerate the artifact record for this commit (${relation.detail})`,
        );
      }
    }
    if (typeof subject.dirty !== "boolean") problems.push("subject.dirty must be a boolean");
  }
  const host = rustHost();
  if (!record.toolchain || typeof record.toolchain !== "object") {
    problems.push("toolchain is required");
  } else {
    if (typeof record.toolchain.host !== "string" || !record.toolchain.host) {
      problems.push("toolchain.host is required");
    } else if (host && record.toolchain.host !== host) {
      problems.push(
        `recorded target host ${record.toolchain.host} does not match this rustc host ${host}`,
      );
    }
    if (typeof record.toolchain.rustc !== "string" || !record.toolchain.rustc) {
      problems.push("toolchain.rustc is required");
    }
    if (typeof record.toolchain.cargo !== "string" || !record.toolchain.cargo) {
      problems.push("toolchain.cargo is required");
    }
  }
  const expected = new Map([
    ["iron", "executable"],
    ["iron-sbom", "sbom"],
  ]);
  if (!Array.isArray(record.artifacts) || record.artifacts.length !== expected.size) {
    problems.push("artifacts must contain exactly the executable and SBOM entries");
  }
  const artifacts = Array.isArray(record.artifacts) ? record.artifacts : [];
  const seenPaths = new Set();
  const seenNames = new Map();
  for (const artifact of artifacts) {
    if (!artifact || typeof artifact.path !== "string" || !artifact.path) {
      problems.push("artifact entry has no path");
      continue;
    }
    if (seenPaths.has(artifact.path)) problems.push(`duplicate artifact path: ${artifact.path}`);
    seenPaths.add(artifact.path);
    if (!expected.has(artifact.name)) {
      problems.push(`unexpected artifact name: ${artifact.name}`);
    } else {
      if (seenNames.has(artifact.name)) problems.push(`duplicate artifact name: ${artifact.name}`);
      seenNames.set(artifact.name, artifact.kind);
      if (artifact.kind !== expected.get(artifact.name)) {
        problems.push(`artifact ${artifact.name} must have kind ${expected.get(artifact.name)}`);
      }
    }
    if (artifact.name === "iron-sbom" && artifact.path !== "target/sbom.cdx.json") {
      problems.push("SBOM artifact path must be target/sbom.cdx.json");
    }
    if (artifact.name === "iron" && options.binary && recordedPath(options.binary) !== artifact.path) {
      problems.push(`--binary ${options.binary} does not match recorded path ${artifact.path}`);
      continue;
    }
    if (typeof artifact.bytes !== "number" || !Number.isInteger(artifact.bytes) || artifact.bytes < 0) {
      problems.push(`artifact ${artifact.path} has invalid bytes`);
    }
    if (typeof artifact.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(artifact.sha256)) {
      problems.push(`artifact ${artifact.path} has invalid sha256`);
    }
    const full = artifactPath(artifact.path);
    if (!existsSync(full)) {
      problems.push(
        `built artifact is missing: ${artifact.path}; run \`${buildCommand}\` first and regenerate the record`,
      );
      continue;
    }
    if (statSync(full).isDirectory()) {
      problems.push(`artifact is a directory: ${artifact.path}`);
      continue;
    }
    const bytes = readFileSync(full);
    if (bytes.length !== artifact.bytes) {
      problems.push(`size mismatch: ${artifact.path} (${artifact.bytes} recorded, ${bytes.length} now)`);
    }
    const digest = sha256(bytes);
    if (digest !== artifact.sha256) {
      problems.push(
        `sha256 mismatch: ${artifact.path} (recorded ${artifact.sha256}, now ${digest})`,
      );
    }
  }
  for (const name of expected.keys()) {
    if (!seenNames.has(name)) problems.push(`missing artifact entry: ${name}`);
  }
  const sumsComparable = artifacts.every(
    (artifact) => artifact && typeof artifact.path === "string" && typeof artifact.sha256 === "string",
  );
  if (!sumsComparable || renderSums(record) !== readFileSync(sumsPath, "utf8")) {
    problems.push(`${options.sums} does not match the manifest artifact list`);
  }
  if (problems.length > 0) {
    for (const problem of problems) console.error(`artifact check: ${problem}`);
    process.exit(1);
  }
  const summary = artifacts
    .map((artifact) => `${artifact.path} sha256 ${artifact.sha256}`)
    .join("; ");
  console.log(
    `artifact check passed: ${artifacts.length} artifacts match ${options.manifest} and ${options.sums} (${summary}; recorded commit ${subject?.commit}${recordsFollowUp ? " with release records committed after it" : " at HEAD"}, recorded dirty=${record.subject.dirty}, no signing claim)`,
  );
}

try {
  const options = parseArgs(process.argv.slice(2));
  if (options.check) {
    checkRecord(options);
  } else {
    writeRecord(options);
  }
} catch (error) {
  console.error(`release-artifacts: ${error.message}`);
  process.exit(1);
}
