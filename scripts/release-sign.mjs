#!/usr/bin/env bun
// Detached GPG signatures for release checksum records, using an external key.
//
//   bun scripts/release-sign.mjs --sign    # write <record>.asc for each record
//   bun scripts/release-sign.mjs --check   # verify every detached signature
//
// The key is never stored in this repository. --sign reads the key id from
// `IRON_RELEASE_GPG_KEY` (or --key) and uses the caller's GPG keyring, or the
// isolated keyring named by `IRON_RELEASE_GNUPGHOME` (or --gpg-home). --check
// reads the public key from that keyring and verifies the signature over the
// exact record bytes. The default release records stay unsigned unless a key
// is supplied; no `.asc` files are checked in unless the owner signs them with
// an external key.
//
// Options:
//   --sign                 write detached armored signatures
//   --check                verify detached armored signatures
//   --sums PATH            source checksum record (default release/SHA256SUMS)
//   --built PATH           built-artifact checksum record (default release/BUILT_ARTIFACTS.sha256)
//   --no-built             sign/check only the source checksum record
//   --key KEY              GPG key id/fingerprint (default env IRON_RELEASE_GPG_KEY)
//   --gpg-home DIR         isolated GNUPGHOME (default env IRON_RELEASE_GNUPGHOME, else caller's)
//   -h, --help

import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, statSync } from "node:fs";
import { isAbsolute, resolve } from "node:path";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const defaultSums = "release/SHA256SUMS";
const defaultBuilt = "release/BUILT_ARTIFACTS.sha256";

function parseArgs(argv) {
  const options = {
    mode: null,
    sums: defaultSums,
    built: defaultBuilt,
    noBuilt: false,
    key: process.env.IRON_RELEASE_GPG_KEY || null,
    gpgHome: process.env.IRON_RELEASE_GNUPGHOME || null,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--sign" || arg === "--check") {
      const mode = arg.slice(2);
      if (options.mode && options.mode !== mode) {
        throw new Error(`--${options.mode} cannot be combined with --${mode}`);
      }
      options.mode = mode;
    } else if (arg === "--no-built") {
      options.noBuilt = true;
    } else if (arg === "--sums" || arg === "--built" || arg === "--key" || arg === "--gpg-home") {
      index += 1;
      if (!argv[index]) throw new Error(`${arg} needs a value`);
      const key = {
        "--sums": "sums",
        "--built": "built",
        "--key": "key",
        "--gpg-home": "gpgHome",
      }[arg];
      options[key] = argv[index];
    } else if (arg === "-h" || arg === "--help") {
      console.log(
        "usage: bun scripts/release-sign.mjs --sign|--check [--sums PATH] [--built PATH] [--no-built] [--key KEY] [--gpg-home DIR]",
      );
      process.exit(0);
    } else {
      throw new Error(`unknown argument: ${arg}`);
    }
  }
  if (!options.mode) throw new Error("pass --sign or --check");
  return options;
}

function resolvePath(path) {
  return isAbsolute(path) ? path : resolve(root, path);
}

function displayPath(path) {
  const absolute = resolve(path);
  const rel = absolute.startsWith(resolve(root))
    ? absolute.slice(resolve(root).length + 1).replaceAll("\\", "/")
    : absolute;
  return rel;
}

export function gpgToolPath(path) {
  if (process.platform !== "win32") return path;
  // Git for Windows' gpg is an MSYS program: it expects /c/... paths, not
  // C:\\... paths, for both its home and file arguments.
  const converted = spawnSync("cygpath", ["-u", path], { encoding: "utf8" });
  if (converted.status === 0 && converted.stdout.trim()) return converted.stdout.trim();
  return path;
}

export function gpgEnv(gpgHome) {
  if (!gpgHome) return process.env;
  const home = resolvePath(gpgHome);
  mkdirSync(home, { recursive: true, mode: 0o700 });
  return { ...process.env, GNUPGHOME: gpgToolPath(home) };
}

function targets(options) {
  const list = [options.sums];
  if (!options.noBuilt) list.push(options.built);
  return list.map((path) => ({ file: resolvePath(path), display: displayPath(resolvePath(path)) }));
}

function runGpg(args, gpgHome) {
  try {
    return execFileSync("gpg", args, {
      env: gpgEnv(gpgHome),
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch (error) {
    const stderr = error.stderr ? String(error.stderr).trim() : String(error.message || error);
    throw new Error(`gpg failed: ${stderr}`);
  }
}

export function signFiles({ sums = defaultSums, built = defaultBuilt, noBuilt = false, key, gpgHome = null } = {}) {
  if (!key) {
    throw new Error(
      "IRON_RELEASE_GPG_KEY is not set; pass --key or set the external key id before signing",
    );
  }
  const options = { sums, built, noBuilt };
  const signed = [];
  for (const target of targets(options)) {
    if (!existsSync(target.file) || statSync(target.file).isDirectory()) {
      throw new Error(`release record is missing: ${target.display}`);
    }
    const signature = `${target.file}.asc`;
    runGpg(
      [
        "--batch",
        "--yes",
        "--armor",
        "--detach-sign",
        "--local-user",
        key,
        "--output",
        gpgToolPath(signature),
        gpgToolPath(target.file),
      ],
      gpgHome,
    );
    if (!existsSync(signature)) throw new Error(`gpg did not write ${displayPath(signature)}`);
    signed.push({ file: target.display, signature: displayPath(signature) });
  }
  return signed;
}

export function verifyFiles({ sums = defaultSums, built = defaultBuilt, noBuilt = false, key = null, gpgHome = null } = {}) {
  const options = { sums, built, noBuilt };
  const verified = [];
  for (const target of targets(options)) {
    if (!existsSync(target.file) || statSync(target.file).isDirectory()) {
      throw new Error(`release record is missing: ${target.display}`);
    }
    const signature = `${target.file}.asc`;
    if (!existsSync(signature)) {
      throw new Error(
        `no detached signature ${displayPath(signature)} for ${target.display}; the records are unsigned (run --sign with IRON_RELEASE_GPG_KEY)`,
      );
    }
    const output = runGpg(
      [
        "--batch",
        "--status-fd",
        "1",
        "--verify",
        gpgToolPath(signature),
        gpgToolPath(target.file),
      ],
      gpgHome,
    );
    const valid = output.match(/^\[GNUPG:\] VALIDSIG ([0-9A-Fa-f]+) /m);
    if (!valid) throw new Error(`gpg did not report a valid signature for ${target.display}`);
    const fingerprint = valid[1].toUpperCase();
    if (key) {
      const expected = key.replace(/^0x/i, "").toUpperCase();
      const matches = /^[0-9A-F]{40}$/.test(expected)
        ? fingerprint === expected
        : fingerprint.endsWith(expected) || fingerprint === expected;
      if (!matches) {
        throw new Error(
          `signature for ${target.display} is from ${fingerprint}, not the requested key ${key}`,
        );
      }
    }
    verified.push({ file: target.display, signature: displayPath(signature), fingerprint });
  }
  return verified;
}

function main() {
  try {
    const options = parseArgs(process.argv.slice(2));
    const params = {
      sums: options.sums,
      built: options.built,
      noBuilt: options.noBuilt,
      key: options.key,
      gpgHome: options.gpgHome,
    };
    if (options.mode === "sign") {
      for (const entry of signFiles(params)) {
        console.log(`signed ${entry.file} -> ${entry.signature}`);
      }
      console.log("detached armored signature written; verify with `bun scripts/release-sign.mjs --check`");
    } else {
      for (const entry of verifyFiles(params)) {
        console.log(`verified ${entry.file} with ${entry.signature} (fingerprint ${entry.fingerprint})`);
      }
      console.log("detached signature check passed");
    }
  } catch (error) {
    console.error(`release-sign: ${error.message}`);
    process.exit(1);
  }
}

if (import.meta.main) main();
