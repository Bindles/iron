import { test, expect } from "bun:test";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  buildCrateSet,
  checkCrates,
  writeCrates,
} from "./release-crates.mjs";
import {
  gpgEnv,
  gpgToolPath,
  signFiles,
  verifyFiles,
} from "./release-sign.mjs";
import {
  buildPlan,
  verifyManifest,
  writeManifest,
} from "./reproducible-build.mjs";

const repoRoot = join(import.meta.dir, "..");
const bun = process.execPath;

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function tempDir(prefix) {
  return mkdtempSync(join(tmpdir(), prefix));
}

test("crate source tarballs are deterministic and checkable", () => {
  const first = buildCrateSet();
  const second = buildCrateSet();
  expect(first.manifestText).toBe(second.manifestText);
  expect(first.sums).toBe(second.sums);
  expect(first.manifest.crates.length).toBeGreaterThan(30);
  for (const crate of first.manifest.crates) {
    const left = first.bytesByName.get(crate.file);
    const right = second.bytesByName.get(crate.file);
    expect(left.equals(right)).toBe(true);
    // Fixed gzip header: magic, deflate, no flags, mtime 0, OS 255.
    expect([...left.subarray(0, 10)]).toEqual([0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]);
  }
  // Publishable crates are included; publish=false examples are not.
  expect(first.manifest.crates.some((crate) => crate.name === "iron-up")).toBe(true);
  expect(first.manifest.crates.some((crate) => crate.name === "core-studio")).toBe(false);
  const framework = first.manifest.crates.find((crate) => crate.name === "iron-framework");
  expect(framework.path_dependencies).toContain("abi-fingerprint");
  expect(framework.cargo_package_note).toContain("path dependencies");
  const up = first.manifest.crates.find((crate) => crate.name === "iron-up");
  expect(up.path_dependencies).toEqual([]);

  const directory = tempDir("iron-crates-test-");
  try {
    writeCrates({ out: directory });
    const checked = checkCrates({ out: directory });
    expect(checked.manifest.crates.length).toBe(first.manifest.crates.length);
    expect(existsSync(join(directory, "manifest.json"))).toBe(true);
    expect(existsSync(join(directory, "CRATES.sha256"))).toBe(true);
    // A tampered tarball fails the CLI check.
    const victim = join(directory, first.manifest.crates[0].file);
    writeFileSync(victim, Buffer.concat([readFileSync(victim), Buffer.from("x")]));
    const failed = spawnSync(bun, ["scripts/release-crates.mjs", "--check", "--out", directory], {
      cwd: repoRoot,
      encoding: "utf8",
    });
    expect(failed.status).not.toBe(0);
    expect(failed.stderr).toContain("sha256 mismatch");
    expect(failed.stderr).toContain("bytes differ");
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("detached GPG signing verifies with an isolated temporary key and rejects tampering", () => {
  const directory = tempDir("iron-sign-test-");
  const gpgHome = join(directory, "gnupg");
  mkdirSync(gpgHome, { recursive: true, mode: 0o700 });
  const env = { ...gpgEnv(gpgHome), LC_ALL: "C" };
  const sums = join(directory, "SHA256SUMS");
  const built = join(directory, "BUILT_ARTIFACTS.sha256");
  writeFileSync(sums, `${"a".repeat(64)}  alpha\n`);
  writeFileSync(built, `${"b".repeat(64)}  beta\n`);
  try {
    const generated = spawnSync(
      "gpg",
      [
        "--batch",
        "--no-tty",
        "--pinentry-mode",
        "loopback",
        "--passphrase",
        "",
        "--quick-generate-key",
        "Iron Release Test <release-test@example.invalid>",
        "ed25519",
        "sign",
        "0",
      ],
      { env, encoding: "utf8" },
    );
    expect(generated.status, generated.stderr).toBe(0);
    const listed = spawnSync(
      "gpg",
      ["--batch", "--with-colons", "--list-secret-keys"],
      { env, encoding: "utf8" },
    );
    expect(listed.status, listed.stderr).toBe(0);
    const fingerprint = listed.stdout
      .split("\n")
      .map((line) => line.split(":"))
      .find((fields) => fields[0] === "fpr")[9];
    expect(fingerprint).toMatch(/^[0-9A-F]{40}$/);

    // The default (no key) stays unsigned and check refuses missing signatures.
    expect(() => signFiles({ sums, built })).toThrow(/IRON_RELEASE_GPG_KEY/);
    expect(() => verifyFiles({ sums, built, gpgHome })).toThrow(/unsigned/);

    const signed = signFiles({ sums, built, key: fingerprint, gpgHome });
    expect(signed.map((entry) => entry.signature)).toEqual([
      expect.stringContaining("SHA256SUMS.asc"),
      expect.stringContaining("BUILT_ARTIFACTS.sha256.asc"),
    ]);
    expect(readFileSync(`${sums}.asc`, "utf8")).toContain("BEGIN PGP SIGNATURE");
    const verified = verifyFiles({ sums, built, key: fingerprint, gpgHome });
    expect(verified.map((entry) => entry.fingerprint)).toEqual([fingerprint, fingerprint]);

    // A wrong requested key is refused.
    expect(() =>
      verifyFiles({ sums, built, key: "0".repeat(40), gpgHome }),
    ).toThrow(/not the requested key/);
    // Tampering with the record breaks the signature.
    writeFileSync(sums, `${"c".repeat(64)}  changed\n`);
    expect(() => verifyFiles({ sums, built, key: fingerprint, gpgHome })).toThrow(/gpg failed/);
    // Signing only the source checksum record writes one signature.
    const onlySums = join(directory, "only-sums.txt");
    writeFileSync(onlySums, "only\n");
    signFiles({ sums: onlySums, noBuilt: true, key: fingerprint, gpgHome });
    expect(existsSync(`${onlySums}.asc`)).toBe(true);
    expect(verifyFiles({ sums: onlySums, noBuilt: true, key: fingerprint, gpgHome })).toEqual([
      expect.objectContaining({ fingerprint }),
    ]);
  } finally {
    spawnSync("gpgconf", ["--homedir", gpgToolPath(gpgHome), "--kill", "all"], {
      env,
      stdio: "ignore",
    });
    rmSync(directory, { recursive: true, force: true });
  }
});

test("reproducible-build plan records deterministic flags and manifest checks catch drift", () => {
  const plan = buildPlan({ epoch: 1234567890, targetDir: "target" });
  expect(plan.locked).toBe(true);
  expect(plan.args).toContain("--locked");
  expect(plan.args).toContain("--release");
  expect(plan.args).toContain("iron-cli");
  expect(plan.env.SOURCE_DATE_EPOCH).toBe("1234567890");
  expect(plan.env.RUSTFLAGS).toContain("--remap-path-prefix=");
  expect(plan.env.RUSTFLAGS).toContain("=/iron");
  expect(plan.env.RUSTFLAGS).toContain("=/cargo");
  expect(plan.env.CARGO_INCREMENTAL).toBe("0");
  expect(plan.env.LC_ALL).toBe("C");
  expect(plan.env.TZ).toBe("UTC");
  expect(plan.flags.locked).toBe(true);
  expect(plan.flags.source_date_epoch).toBe(1234567890);

  const cliPlan = spawnSync(bun, ["scripts/reproducible-build.mjs", "--plan"], {
    cwd: repoRoot,
    encoding: "utf8",
  });
  expect(cliPlan.status, cliPlan.stderr).toBe(0);
  const parsed = JSON.parse(cliPlan.stdout);
  expect(parsed.package).toBe("iron-cli");
  expect(parsed.locked).toBe(true);
  expect(parsed.env.RUSTFLAGS).toContain("--remap-path-prefix=");

  const directory = tempDir("iron-repro-test-");
  try {
    const binary = join(directory, "iron.bin");
    const bytes = Buffer.from("deterministic fake binary\n");
    writeFileSync(binary, bytes);
    const record = {
      schemaVersion: 1,
      kind: "reproducible-build-check",
      mode: "single-build",
      reproducible: null,
      plan: {
        package: plan.package,
        profile: plan.profile,
        locked: plan.locked,
        env: plan.env,
        flags: plan.flags,
        target_dir: plan.target_dir,
        artifact_path: plan.artifact_path,
      },
      subject: { name: "iron" },
      toolchain: { rustc: "test", cargo: "test", host: "test" },
      artifacts: [
        {
          path: plan.artifact_path,
          bytes: bytes.length,
          sha256: sha256(bytes),
        },
      ],
      comparison: null,
    };
    expect(verifyManifest(record, { binaryPath: binary, plan })).toEqual([]);
    expect(
      verifyManifest(record, { binaryPath: binary, plan, requireProof: true }),
    ).toEqual([expect.stringContaining("reproducible=true")]);

    const badHash = structuredClone(record);
    badHash.artifacts[0].sha256 = "0".repeat(64);
    expect(verifyManifest(badHash, { binaryPath: binary, plan })).toEqual([
      expect.stringContaining("sha256 mismatch"),
    ]);

    const badFlags = structuredClone(record);
    badFlags.plan.env.RUSTFLAGS = "--remap-path-prefix=/elsewhere=/iron";
    expect(verifyManifest(badFlags, { binaryPath: binary, plan })).toEqual([
      expect.stringContaining("RUSTFLAGS"),
    ]);

    const compared = structuredClone(record);
    compared.mode = "two-build-compare";
    compared.reproducible = true;
    compared.comparison = {
      equal: true,
      builds: [
        { path: plan.artifact_path, bytes: bytes.length, sha256: sha256(bytes) },
        { path: plan.artifact_path, bytes: bytes.length, sha256: sha256(bytes) },
      ],
    };
    expect(
      verifyManifest(compared, { binaryPath: binary, plan, requireProof: true }),
    ).toEqual([]);
    const different = structuredClone(compared);
    different.comparison.builds[1].sha256 = "f".repeat(64);
    expect(verifyManifest(different, { binaryPath: binary, plan })).toContain(
      "recorded rebuild hashes differ",
    );

    // CLI --check validates a manifest with an explicit --binary override.
    const current = buildPlan();
    const cliRecord = {
      ...record,
      plan: {
        ...record.plan,
        env: current.env,
        flags: current.flags,
        target_dir: current.target_dir,
        artifact_path: current.artifact_path,
      },
      artifacts: [
        {
          path: current.artifact_path,
          bytes: bytes.length,
          sha256: sha256(bytes),
        },
      ],
    };
    const manifestPath = join(directory, "reproducible.json");
    writeFileSync(manifestPath, `${JSON.stringify(cliRecord, null, 2)}\n`);
    const cliCheck = spawnSync(
      bun,
      [
        "scripts/reproducible-build.mjs",
        "--check",
        "--out",
        manifestPath,
        "--binary",
        binary,
      ],
      { cwd: repoRoot, encoding: "utf8" },
    );
    expect(cliCheck.status, cliCheck.stderr).toBe(0);
    expect(cliCheck.stdout).toContain("reproducible-build check passed");
    const proofRequired = spawnSync(
      bun,
      [
        "scripts/reproducible-build.mjs",
        "--check",
        "--require-proof",
        "--out",
        manifestPath,
        "--binary",
        binary,
      ],
      { cwd: repoRoot, encoding: "utf8" },
    );
    expect(proofRequired.status).not.toBe(0);
    expect(proofRequired.stderr).toContain("reproducible=true");
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("release workflow and Docker image cover the hardened paths", () => {
  const workflow = readFileSync(join(repoRoot, ".github/workflows/release.yml"), "utf8");
  expect(workflow).toContain("bun scripts/release-provenance.mjs --check");
  expect(workflow).toContain("bun scripts/release-artifacts.mjs --check");
  expect(workflow).toContain("bun scripts/release-crates.mjs --check");
  expect(workflow).toContain("bun scripts/reproducible-build.mjs --compare");
  expect(workflow).toContain("bun scripts/release-sign.mjs --sign");
  expect(workflow).toContain("bun scripts/release-sign.mjs --check");
  expect(workflow).toContain("docker build -f docker/core-studio.Dockerfile");
  const dockerfile = readFileSync(join(repoRoot, "docker/core-studio.Dockerfile"), "utf8");
  expect(dockerfile).toContain("cargo build --release -p core-studio --locked");
  expect(dockerfile).toContain("IRON_CORE_DATA=/app/db/core.json");
  expect(dockerfile).toContain("HEALTHCHECK");
  const ci = readFileSync(join(repoRoot, ".github/workflows/ci.yml"), "utf8");
  expect(ci).toContain("bun test scripts/release-hardening.test.mjs");
});
