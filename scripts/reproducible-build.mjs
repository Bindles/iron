#!/usr/bin/env bun
// Reproducible-build plan, single deterministic build, two-build compare and
// manifest check for the Iron CLI release executable.
//
//   bun scripts/reproducible-build.mjs --plan       # print the exact flags and command (no build)
//   bun scripts/reproducible-build.mjs --build      # one deterministic-flags build + manifest
//   bun scripts/reproducible-build.mjs --compare    # rebuild the CLI twice and compare hashes
//   bun scripts/reproducible-build.mjs --check      # verify a recorded manifest and artifact
//
// Deterministic inputs: `--locked`, a fixed `SOURCE_DATE_EPOCH` (derived from
// the HEAD commit time unless SOURCE_DATE_EPOCH is set), `CARGO_INCREMENTAL=0`,
// `LC_ALL=C`, `TZ=UTC`, and `RUSTFLAGS` with `--remap-path-prefix` for the
// workspace root and Cargo home. `--compare` builds the `iron-cli` package,
// cleans only that package, and builds it again in the same target folder so
// dependency artifacts stay cached; it compares the two executables byte for
// byte. This proves same-host/same-target rebuild determinism for the CLI, not
// cross-host or cross-toolchain reproducibility.
//
// Options:
//   --plan            print the build plan as JSON; builds nothing
//   --build           run the deterministic build once and write a manifest
//   --compare         run two CLI builds and compare their output hashes
//   --check           verify the manifest at --out and the built artifact
//   --require-proof   with --check: fail unless the manifest records reproducible=true
//   --out PATH        manifest path (default target/reproducible-build.json)
//   --target-dir DIR  Cargo target folder (default target)
//   --binary PATH     with --check: verify another binary path
//   -h, --help

import { createHash } from "node:crypto";
import { execFileSync, spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gitState } from "./release-records.mjs";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const defaultOut = "target/reproducible-build.json";
const defaultTargetDir = "target";
const PACKAGE = "iron-cli";
const PROFILE = "release";

function parseArgs(argv) {
  const options = {
    mode: null,
    out: defaultOut,
    targetDir: defaultTargetDir,
    binary: null,
    requireProof: false,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--plan" || arg === "--build" || arg === "--compare" || arg === "--check") {
      const mode = arg.slice(2);
      if (options.mode && options.mode !== mode) {
        throw new Error(`--${options.mode} cannot be combined with --${mode}`);
      }
      options.mode = mode;
    } else if (arg === "--require-proof") {
      options.requireProof = true;
    } else if (arg === "--out" || arg === "--target-dir" || arg === "--binary") {
      index += 1;
      if (!argv[index]) throw new Error(`${arg} needs a path`);
      const key = arg === "--out" ? "out" : arg === "--target-dir" ? "targetDir" : "binary";
      options[key] = argv[index];
    } else if (arg === "-h" || arg === "--help") {
      console.log(
        "usage: bun scripts/reproducible-build.mjs [--plan|--build|--compare|--check] [--out PATH] [--target-dir DIR] [--binary PATH] [--require-proof]",
      );
      process.exit(0);
    } else {
      throw new Error(`unknown argument: ${arg}`);
    }
  }
  if (options.requireProof && options.mode !== "check") {
    throw new Error("--require-proof is only valid with --check");
  }
  if (!options.mode) options.mode = "plan";
  return options;
}

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function commandOutput(command, args, cwd = root) {
  try {
    return execFileSync(command, args, {
      cwd,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
  } catch {
    return null;
  }
}

function resolveFromRoot(path) {
  return isAbsolute(path) ? path : resolve(root, path);
}

function displayPath(path) {
  const absolute = resolve(path);
  const rel = relative(root, absolute).replaceAll("\\", "/");
  return rel.startsWith("..") ? absolute.replaceAll("\\", "/") : rel;
}

function sourceDateEpoch() {
  const configured = process.env.SOURCE_DATE_EPOCH;
  if (configured !== undefined) {
    if (!/^\d+$/.test(configured)) {
      throw new Error("SOURCE_DATE_EPOCH must be a non-negative integer");
    }
    return Number(configured);
  }
  const commitTime = commandOutput("git", ["log", "-1", "--format=%ct"]);
  return commitTime && /^\d+$/.test(commitTime) ? Number(commitTime) : 0;
}

export function buildPlan({
  targetDir = defaultTargetDir,
  rootPath = root,
  epoch = sourceDateEpoch(),
  cargoHome = process.env.CARGO_HOME,
  prefixes = null,
} = {}) {
  const resolvedTarget = isAbsolute(targetDir) ? targetDir : resolve(rootPath, targetDir);
  const prefixList =
    prefixes ||
    remapPrefixesWithCargoHome(rootPath, cargoHome || process.env.CARGO_HOME || join(homedir(), ".cargo"));
  const rustflags = prefixList
    .map((entry) => `--remap-path-prefix=${entry.from}=${entry.to}`)
    .join(" ");
  const binaryName = process.platform === "win32" ? "iron.exe" : "iron";
  const binaryPath = join(resolvedTarget, PROFILE, binaryName);
  const args = [
    "build",
    "--release",
    "-p",
    PACKAGE,
    "--locked",
    "--target-dir",
    resolvedTarget,
  ];
  return {
    schemaVersion: 1,
    package: PACKAGE,
    profile: PROFILE,
    locked: true,
    command: `cargo ${args.join(" ")}`,
    args,
    target_dir: displayPath(resolvedTarget),
    artifact_path: displayPath(binaryPath),
    env: {
      SOURCE_DATE_EPOCH: String(epoch),
      RUSTFLAGS: rustflags,
      CARGO_INCREMENTAL: "0",
      LC_ALL: "C",
      TZ: "UTC",
    },
    remap_path_prefixes: prefixList.map((entry) => `${entry.from}=>${entry.to}`),
    flags: {
      locked: true,
      source_date_epoch: epoch,
      rustflags,
      remap_path_prefixes: prefixList.map((entry) => `${entry.from}=>${entry.to}`),
      cargo_incremental: "0",
      locale: "C",
      timezone: "UTC",
    },
    note:
      "Deterministic build inputs only. A plan does not build or prove reproducibility; cross-host reproducibility is not claimed.",
  };
}

function remapPrefixesWithCargoHome(rootPath, cargoHome) {
  const prefixes = [];
  const add = (from, to) => {
    if (!from) return;
    if (!prefixes.some((entry) => entry.from === from)) prefixes.push({ from, to });
  };
  const nativeRoot = resolve(rootPath);
  add(nativeRoot, "/iron");
  if (nativeRoot.includes("\\")) add(nativeRoot.replaceAll("\\", "/"), "/iron");
  add(resolve(cargoHome), "/cargo");
  if (cargoHome.includes("\\")) add(cargoHome.replaceAll("\\", "/"), "/cargo");
  return prefixes;
}

function toolchain() {
  return {
    rustc: commandOutput("rustc", ["--version"]),
    cargo: commandOutput("cargo", ["--version"]),
    host: commandOutput("rustc", ["-vV"])?.match(/^host:\s*(\S+)/m)?.[1] || null,
  };
}

function artifactRecord(binaryPath) {
  const bytes = readFileSync(binaryPath);
  return {
    path: displayPath(binaryPath),
    bytes: bytes.length,
    sha256: sha256(bytes),
  };
}

function buildEnv(plan) {
  const env = { ...process.env, ...plan.env };
  // Encoded flags would override RUSTFLAGS and break the plan.
  delete env.CARGO_ENCODED_RUSTFLAGS;
  return env;
}

function runBuild(plan, { quiet = false } = {}) {
  const env = buildEnv(plan);
  const result = spawnSync("cargo", plan.args, {
    cwd: root,
    env,
    stdio: quiet ? ["ignore", "pipe", "pipe"] : "inherit",
    encoding: "utf8",
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    const detail = quiet ? `\n${result.stderr || ""}` : "";
    throw new Error(`deterministic cargo build failed with exit code ${result.status}${detail}`);
  }
}

export function makeManifest({ plan, mode, comparison = null, reproducible = null }) {
  const binaryPath = resolveFromRoot(plan.artifact_path);
  if (!existsSync(binaryPath)) throw new Error(`built binary is missing: ${plan.artifact_path}`);
  const state = gitState(root);
  return {
    schemaVersion: 1,
    kind: "reproducible-build-check",
    mode,
    reproducible,
    claim:
      mode === "two-build-compare" && reproducible === true
        ? "Two same-host rebuilds of iron-cli with the recorded deterministic flags produced identical bytes. Cross-host and cross-toolchain reproducibility are not claimed."
        : "Single deterministic-flags build or comparison result. This is not a reproducible-build proof unless mode is two-build-compare and reproducible is true.",
    build_command: plan.command,
    plan: {
      package: plan.package,
      profile: plan.profile,
      locked: plan.locked,
      env: plan.env,
      flags: plan.flags,
      target_dir: plan.target_dir,
      artifact_path: plan.artifact_path,
    },
    subject: state,
    toolchain: toolchain(),
    artifacts: [artifactRecord(binaryPath)],
    comparison,
  };
}

export function writeManifest(manifest, out = defaultOut) {
  const path = resolveFromRoot(out);
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, `${JSON.stringify(manifest, null, 2)}\n`);
  return path;
}

export function verifyManifest(record, { binaryPath = null, plan = null, requireProof = false } = {}) {
  const problems = [];
  if (!record || typeof record !== "object") return ["manifest is not a JSON object"];
  if (record.schemaVersion !== 1) problems.push("schemaVersion is not 1");
  if (record.kind !== "reproducible-build-check") problems.push("kind is not reproducible-build-check");
  if (!record.plan || typeof record.plan !== "object") {
    problems.push("plan is required");
  } else {
    if (record.plan.package !== PACKAGE) problems.push(`package must be ${PACKAGE}`);
    if (record.plan.profile !== PROFILE) problems.push(`profile must be ${PROFILE}`);
    if (record.plan.locked !== true) problems.push("locked must be true");
    if (plan) {
      if (record.plan.env?.SOURCE_DATE_EPOCH !== plan.env.SOURCE_DATE_EPOCH) {
        problems.push(
          `SOURCE_DATE_EPOCH ${record.plan.env?.SOURCE_DATE_EPOCH} does not match current plan ${plan.env.SOURCE_DATE_EPOCH}`,
        );
      }
      if (record.plan.env?.RUSTFLAGS !== plan.env.RUSTFLAGS) {
        problems.push("RUSTFLAGS does not match the current deterministic plan");
      }
      if (record.plan.artifact_path !== plan.artifact_path) {
        problems.push(
          `artifact path ${record.plan.artifact_path} does not match current target ${plan.artifact_path}`,
        );
      }
    }
  }
  if (requireProof && record.reproducible !== true) {
    problems.push("manifest does not record reproducible=true (run --compare first)");
  }
  if (record.mode === "two-build-compare") {
    if (!record.comparison || Array.isArray(record.comparison.builds) === false || record.comparison.builds.length !== 2) {
      problems.push("two-build-compare manifest needs comparison.builds with two entries");
    } else if (record.comparison.equal !== true || record.reproducible !== true) {
      problems.push("two-build-compare manifest is not marked equal/reproducible");
    }
    if (record.comparison?.builds?.length === 2) {
      const [first, second] = record.comparison.builds;
      if (first.sha256 !== second.sha256 || first.bytes !== second.bytes) {
        problems.push("recorded rebuild hashes differ");
      }
    }
  } else if (record.mode === "single-build" && record.reproducible !== null) {
    problems.push("single-build manifest must leave reproducible as null");
  } else if (record.mode !== "single-build") {
    problems.push(`unknown manifest mode: ${record.mode}`);
  }
  const artifacts = Array.isArray(record.artifacts) ? record.artifacts : [];
  if (artifacts.length !== 1) {
    problems.push("artifacts must contain exactly one executable entry");
  }
  for (const artifact of artifacts) {
    if (!artifact || typeof artifact.path !== "string" || !artifact.path) {
      problems.push("artifact entry has no path");
      continue;
    }
    if (typeof artifact.bytes !== "number" || !Number.isInteger(artifact.bytes) || artifact.bytes < 0) {
      problems.push(`artifact ${artifact.path} has invalid bytes`);
    }
    if (typeof artifact.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(artifact.sha256)) {
      problems.push(`artifact ${artifact.path} has invalid sha256`);
    }
    const checkPath = binaryPath ? resolveFromRoot(binaryPath) : resolveFromRoot(artifact.path);
    if (!existsSync(checkPath)) {
      problems.push(`built artifact is missing: ${displayPath(checkPath)}`);
      continue;
    }
    if (statSync(checkPath).isDirectory()) {
      problems.push(`artifact is a directory: ${displayPath(checkPath)}`);
      continue;
    }
    const bytes = readFileSync(checkPath);
    if (bytes.length !== artifact.bytes) {
      problems.push(`size mismatch: ${displayPath(checkPath)} (${artifact.bytes} recorded, ${bytes.length} now)`);
    }
    const digest = sha256(bytes);
    if (digest !== artifact.sha256) {
      problems.push(`sha256 mismatch: ${displayPath(checkPath)} (recorded ${artifact.sha256}, now ${digest})`);
    }
  }
  return problems;
}

function checkManifestFile(options) {
  const manifestPath = resolveFromRoot(options.out);
  if (!existsSync(manifestPath)) {
    throw new Error(
      `${displayPath(manifestPath)} is missing; run \`bun scripts/reproducible-build.mjs --build\` or \`--compare\` first`,
    );
  }
  const record = JSON.parse(readFileSync(manifestPath, "utf8"));
  const plan = buildPlan({ targetDir: options.targetDir });
  const problems = verifyManifest(record, {
    binaryPath: options.binary,
    plan,
    requireProof: options.requireProof,
  });
  if (problems.length > 0) {
    for (const problem of problems) console.error(`reproducible-build check: ${problem}`);
    process.exit(1);
  }
  const artifact = record.artifacts[0];
  console.log(
    `reproducible-build check passed: ${artifact.path} sha256 ${artifact.sha256} matches ${displayPath(manifestPath)} (mode=${record.mode}, reproducible=${record.reproducible ?? "null"}, locked=true, SOURCE_DATE_EPOCH=${record.plan.env.SOURCE_DATE_EPOCH})`,
  );
  if (record.reproducible !== true) {
    console.log("note: no two-build reproducibility proof is recorded in this manifest");
  }
}

function runCompare(plan, options) {
  const binaryPath = resolveFromRoot(plan.artifact_path);
  const tempDir = mkdtempSync(join(tmpdir(), "iron-repro-compare-"));
  try {
    runBuild(plan);
    const firstPath = join(tempDir, "first.bin");
    copyFileSync(binaryPath, firstPath);
    const first = artifactRecordFrom(firstPath, plan.artifact_path);
    const cleanArgs = [
      "clean",
      "-p",
      PACKAGE,
      "--release",
      "--target-dir",
      resolveFromRoot(plan.target_dir),
    ];
    const clean = spawnSync("cargo", cleanArgs, {
      cwd: root,
      env: buildEnv(plan),
      stdio: ["ignore", "pipe", "pipe"],
      encoding: "utf8",
    });
    if (clean.error) throw clean.error;
    if (clean.status !== 0) {
      throw new Error(`cargo clean failed with exit code ${clean.status}\n${clean.stderr || ""}`);
    }
    runBuild(plan);
    const secondPath = join(tempDir, "second.bin");
    copyFileSync(binaryPath, secondPath);
    const second = artifactRecordFrom(secondPath, plan.artifact_path);
    const equal = first.sha256 === second.sha256 && first.bytes === second.bytes;
    const manifest = makeManifest({
      plan,
      mode: "two-build-compare",
      reproducible: equal,
      comparison: {
        equal,
        method:
          "cargo build --release -p iron-cli --locked --target-dir <dir>; cargo clean -p iron-cli --release --target-dir <dir>; build again in the same target (dependency artifacts cached); compare the two executables",
        builds: [first, second],
      },
    });
    writeManifest(manifest, options.out);
    if (!equal) {
      throw new Error(
        `two deterministic CLI rebuilds differ: ${first.sha256} (${first.bytes} bytes) vs ${second.sha256} (${second.bytes} bytes)`,
      );
    }
    console.log(
      `reproducible-build compare passed: two rebuilds produced identical ${second.bytes} bytes sha256 ${second.sha256}; wrote ${displayPath(resolveFromRoot(options.out))}`,
    );
  } finally {
    rmSync(tempDir, { recursive: true, force: true });
  }
}

function artifactRecordFrom(path, recordedPath) {
  const bytes = readFileSync(path);
  return {
    path: recordedPath,
    bytes: bytes.length,
    sha256: sha256(bytes),
  };
}

function main() {
  try {
    const options = parseArgs(process.argv.slice(2));
    if (options.mode === "plan") {
      const plan = buildPlan({ targetDir: options.targetDir });
      console.log(JSON.stringify(plan, null, 2));
      return;
    }
    if (options.mode === "check") {
      checkManifestFile(options);
      return;
    }
    const plan = buildPlan({ targetDir: options.targetDir });
    if (options.mode === "compare") {
      runCompare(plan, options);
      return;
    }
    runBuild(plan);
    const manifest = makeManifest({ plan, mode: "single-build", reproducible: null });
    writeManifest(manifest, options.out);
    console.log(
      `deterministic build wrote ${displayPath(resolveFromRoot(options.out))} for ${manifest.artifacts[0].path} (${manifest.artifacts[0].bytes} bytes sha256 ${manifest.artifacts[0].sha256}); run --compare for a two-build proof`,
    );
  } catch (error) {
    console.error(`reproducible-build: ${error.message}`);
    process.exit(1);
  }
}

if (import.meta.main) main();
