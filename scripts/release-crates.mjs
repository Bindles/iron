#!/usr/bin/env bun
// Build or check deterministic source tarballs for every publishable
// workspace crate.
//
//   bun scripts/release-crates.mjs            # write target/crates/*.crate + manifest + sums
//   bun scripts/release-crates.mjs --check    # rebuild in memory and verify every byte
//
// Each `.crate` is a gzip-compressed ustar archive with one root folder
// `<name>-<version>/`, sorted paths, fixed mode 0644, uid/gid 0, mtime 0 and a
// gzip header with mtime 0 and OS 255. The manifest and sums contain no
// timestamps, so the same source tree gives the same bytes on the same host.
//
// This is a reproducible source snapshot of every publishable workspace crate,
// not a `cargo publish` normalized package: path dependencies are kept as
// written and cargo publishing/tagging stays owner-only. Crates whose path
// dependencies are not published yet cannot pass `cargo package`; the manifest
// records their path dependencies so the gap is visible.
//
// Options:
//   --out DIR    output folder (default target/crates)
//   --check      verify instead of write (cannot be combined with writes)
//   -h, --help

import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  writeFileSync,
} from "node:fs";
import { dirname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { deflateRawSync } from "node:zlib";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const defaultOut = "target/crates";
const MANIFEST = "manifest.json";
const SUMS = "CRATES.sha256";
const SKIP_DIRS = new Set([".git", "target", "node_modules", "__pycache__", ".iron"]);

function parseArgs(argv) {
  const options = { check: false, out: defaultOut };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--check") {
      options.check = true;
    } else if (arg === "--out") {
      index += 1;
      if (!argv[index]) throw new Error("--out needs a folder");
      options.out = argv[index];
    } else if (arg === "-h" || arg === "--help") {
      console.log("usage: bun scripts/release-crates.mjs [--check] [--out DIR]");
      process.exit(0);
    } else {
      throw new Error(`unknown argument: ${arg}`);
    }
  }
  return options;
}

export function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function commandOutput(command, args) {
  return execFileSync(command, args, {
    cwd: root,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    maxBuffer: 128 * 1024 * 1024,
  });
}

function workspacePackages() {
  const metadata = JSON.parse(
    commandOutput("cargo", ["metadata", "--format-version", "1", "--no-deps"]),
  );
  return metadata.packages
    .filter((pkg) => pkg.publish === null || (Array.isArray(pkg.publish) && pkg.publish.length > 0))
    .map((pkg) => ({
      name: pkg.name,
      version: pkg.version,
      dir: dirname(pkg.manifest_path),
      manifest: pkg.manifest_path,
      pathDependencies: [
        ...new Set(
          pkg.dependencies
            .filter((dependency) => dependency.path)
            .map((dependency) => dependency.name),
        ),
      ].sort(),
    }))
    .sort((left, right) => left.name.localeCompare(right.name));
}

function collectFiles(directory, base = directory, found = []) {
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const full = join(directory, entry.name);
    if (entry.isDirectory()) {
      if (SKIP_DIRS.has(entry.name)) continue;
      collectFiles(full, base, found);
    } else if (entry.isFile()) {
      found.push(relative(base, full).replaceAll("\\", "/"));
    }
  }
  return found;
}

function writeString(buffer, offset, length, text) {
  const bytes = Buffer.from(text, "utf8");
  if (bytes.length > length) throw new Error(`tar field too long: ${text}`);
  bytes.copy(buffer, offset, 0, bytes.length);
}

function splitTarPath(name) {
  const bytes = Buffer.byteLength(name, "utf8");
  if (bytes <= 100) return { name, prefix: "" };
  for (let index = name.lastIndexOf("/"); index > 0; index = name.lastIndexOf("/", index - 1)) {
    const prefix = name.slice(0, index);
    const rest = name.slice(index + 1);
    if (
      Buffer.byteLength(prefix, "utf8") <= 155 &&
      Buffer.byteLength(rest, "utf8") <= 100 &&
      rest.length > 0
    ) {
      return { name: rest, prefix };
    }
  }
  throw new Error(`tar path cannot be split into ustar name/prefix: ${name}`);
}

function tarHeader(name, size) {
  const { name: shortName, prefix } = splitTarPath(name);
  const header = Buffer.alloc(512, 0);
  writeString(header, 0, 100, shortName);
  writeString(header, 100, 8, "0000644\0");
  writeString(header, 108, 8, "0000000\0");
  writeString(header, 116, 8, "0000000\0");
  writeString(header, 124, 12, `${size.toString(8).padStart(11, "0")}\0`);
  writeString(header, 136, 12, "00000000000\0");
  writeString(header, 148, 8, "        ");
  writeString(header, 156, 1, "0");
  writeString(header, 257, 6, "ustar\0");
  writeString(header, 263, 2, "00");
  if (prefix) writeString(header, 345, 155, prefix);
  let checksum = 0;
  for (const byte of header) checksum += byte;
  writeString(header, 148, 8, `${checksum.toString(8).padStart(6, "0")}\0 `);
  return header;
}

export function deterministicTar(files) {
  const chunks = [];
  for (const file of files) {
    const path = Buffer.byteLength(file.name, "utf8");
    const header = tarHeader(file.name, file.data.length);
    chunks.push(header, file.data);
    const pad = (512 - (file.data.length % 512)) % 512;
    if (pad > 0) chunks.push(Buffer.alloc(pad, 0));
    if (path === 0) throw new Error("empty tar path");
  }
  chunks.push(Buffer.alloc(1024, 0));
  return Buffer.concat(chunks);
}

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[n] = c >>> 0;
  }
  return table;
})();

export function crc32(bytes) {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc = CRC_TABLE[(crc ^ byte) & 0xff] ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

export function deterministicGzip(bytes) {
  // Header: gzip, deflate, no flags, mtime 0, extra flags 0, OS 255 (unknown).
  const header = Buffer.from([0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]);
  const body = deflateRawSync(bytes, { level: 9 });
  const trailer = Buffer.alloc(8);
  trailer.writeUInt32LE(crc32(bytes), 0);
  trailer.writeUInt32LE(bytes.length >>> 0, 4);
  return Buffer.concat([header, body, trailer]);
}

function buildCrateBytes(pkg) {
  const relativeFiles = collectFiles(pkg.dir).sort((left, right) =>
    left < right ? -1 : left > right ? 1 : 0,
  );
  const rootFolder = `${pkg.name}-${pkg.version}`;
  const files = relativeFiles.map((relativePath) => ({
    name: `${rootFolder}/${relativePath}`,
    data: readFileSync(join(pkg.dir, relativePath)),
  }));
  return {
    bytes: deterministicGzip(deterministicTar(files)),
    fileCount: files.length,
    relativeFiles,
  };
}

export function buildCrateSet({ packages = workspacePackages(), build = buildCrateBytes } = {}) {
  const crates = [];
  const bytesByName = new Map();
  for (const pkg of packages) {
    const built = build(pkg);
    const file = `${pkg.name}-${pkg.version}.crate`;
    const digest = sha256(built.bytes);
    bytesByName.set(file, built.bytes);
    crates.push({
      name: pkg.name,
      version: pkg.version,
      file,
      bytes: built.bytes.length,
      sha256: digest,
      files: built.fileCount,
      path_dependencies: pkg.pathDependencies,
      cargo_package_note:
        pkg.pathDependencies.length > 0
          ? "source tarball only until these path dependencies are published; cargo publish is owner-only"
          : "source tarball; publish remains owner-only",
    });
  }
  const manifest = {
    schemaVersion: 1,
    kind: "crate-source-tarballs",
    archive_format: "ustar+gzip",
    deterministic: true,
    reproducer: "bun scripts/release-crates.mjs",
    checker: "bun scripts/release-crates.mjs --check",
    archive_flags: {
      entries: "sorted relative paths under <name>-<version>/",
      mode: "0644",
      uid: 0,
      gid: 0,
      mtime: 0,
      gzip_mtime: 0,
      gzip_os: 255,
      compression: "deflate level 9",
    },
    claim:
      "Deterministic source tarballs for every publishable workspace crate. Path dependencies are not rewritten; this is not a cargo publish or cross-host reproducibility claim.",
    crates,
  };
  const sums = `${crates.map((crate) => `${crate.sha256}  ${crate.file}`).join("\n")}\n`;
  return { manifest, manifestText: `${JSON.stringify(manifest, null, 2)}\n`, sums, bytesByName };
}

function renderSums(manifest) {
  return `${manifest.crates.map((crate) => `${crate.sha256}  ${crate.file}`).join("\n")}\n`;
}

function resolveOut(out) {
  return isAbsolute(out) ? out : resolve(root, out);
}

function displayOut(out) {
  const absolute = resolveOut(out);
  const rel = relative(root, absolute).replaceAll("\\", "/");
  return rel.startsWith("..") ? absolute : rel;
}

export function writeCrates({ out = defaultOut } = {}) {
  const { manifest, manifestText, sums, bytesByName } = buildCrateSet();
  const directory = resolveOut(out);
  mkdirSync(directory, { recursive: true });
  for (const crate of manifest.crates) {
    writeFileSync(join(directory, crate.file), bytesByName.get(crate.file));
  }
  writeFileSync(join(directory, MANIFEST), manifestText);
  writeFileSync(join(directory, SUMS), sums);
  return { manifest, directory };
}

export function checkCrates({ out = defaultOut } = {}) {
  const directory = resolveOut(out);
  const manifestPath = join(directory, MANIFEST);
  const sumsPath = join(directory, SUMS);
  if (!existsSync(manifestPath)) throw new Error(`${displayOut(out)}/${MANIFEST} is missing; run the script without --check first`);
  if (!existsSync(sumsPath)) throw new Error(`${displayOut(out)}/${SUMS} is missing; run the script without --check first`);
  const recordedText = readFileSync(manifestPath, "utf8");
  const recorded = JSON.parse(recordedText);
  const problems = [];
  const { manifest: expected, manifestText, sums, bytesByName } = buildCrateSet();
  if (recorded.schemaVersion !== 1) problems.push("schemaVersion is not 1");
  if (recorded.kind !== "crate-source-tarballs") problems.push("kind is not crate-source-tarballs");
  if (recorded.deterministic !== true) problems.push("deterministic must be true");
  if (recordedText !== manifestText) problems.push(`${MANIFEST} does not match the deterministic manifest for this source tree`);
  if (readFileSync(sumsPath, "utf8") !== sums) problems.push(`${SUMS} does not match the manifest crate list`);
  const recordedCrates = Array.isArray(recorded.crates) ? recorded.crates : [];
  const expectedByName = new Map(expected.crates.map((crate) => [crate.name, crate]));
  if (recordedCrates.length !== expected.crates.length) {
    problems.push(`manifest lists ${recordedCrates.length} crates, expected ${expected.crates.length}`);
  }
  for (const crate of recordedCrates) {
    const wanted = expectedByName.get(crate.name);
    if (!wanted) {
      problems.push(`unexpected crate in manifest: ${crate.name}`);
      continue;
    }
    if (crate.version !== wanted.version) problems.push(`${crate.name} version ${crate.version} != ${wanted.version}`);
    if (crate.file !== wanted.file) problems.push(`${crate.name} file ${crate.file} != ${wanted.file}`);
    if (crate.sha256 !== wanted.sha256) problems.push(`${crate.name} recorded sha256 ${crate.sha256} != rebuilt ${wanted.sha256}`);
    if (crate.bytes !== wanted.bytes) problems.push(`${crate.name} recorded bytes ${crate.bytes} != rebuilt ${wanted.bytes}`);
    const full = join(directory, crate.file);
    if (!existsSync(full)) {
      problems.push(`crate tarball is missing: ${crate.file}`);
      continue;
    }
    const bytes = readFileSync(full);
    const digest = sha256(bytes);
    if (bytes.length !== crate.bytes) problems.push(`${crate.file} size mismatch (${crate.bytes} recorded, ${bytes.length} now)`);
    if (digest !== crate.sha256) problems.push(`${crate.file} sha256 mismatch (${crate.sha256} recorded, ${digest} now)`);
    const fresh = bytesByName.get(wanted.file);
    if (!bytes.equals(fresh)) problems.push(`${crate.file} bytes differ from a fresh deterministic rebuild`);
  }
  for (const wanted of expected.crates) {
    if (!recordedCrates.some((crate) => crate.name === wanted.name)) {
      problems.push(`missing crate in manifest: ${wanted.name}`);
    }
  }
  const extraFiles = existsSync(directory)
    ? readdirSync(directory).filter(
        (name) => name.endsWith(".crate") && !expected.crates.some((crate) => crate.file === name),
      )
    : [];
  for (const name of extraFiles) problems.push(`unexpected crate tarball in output folder: ${name}`);
  if (problems.length > 0) {
    for (const problem of problems) console.error(`crate check: ${problem}`);
    process.exit(1);
  }
  return { manifest: expected, directory };
}

function main() {
  try {
    const options = parseArgs(process.argv.slice(2));
    if (options.check) {
      const { manifest, directory } = checkCrates(options);
      console.log(
        `crate check passed: ${manifest.crates.length} deterministic source tarballs match ${displayOut(options.out)}/${MANIFEST} and ${SUMS} (including fresh byte-for-byte rebuilds)`,
      );
    } else {
      const { manifest, directory } = writeCrates(options);
      console.log(
        `wrote ${manifest.crates.length} deterministic crate source tarballs to ${displayOut(options.out)} with ${MANIFEST} and ${SUMS} (${manifest.crates.reduce((sum, crate) => sum + crate.bytes, 0)} bytes total)`,
      );
      console.log("source tarballs only; cargo publish/tagging stay owner-only");
    }
  } catch (error) {
    console.error(`release-crates: ${error.message}`);
    process.exit(1);
  }
}

if (import.meta.main) main();
