import { test, expect } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const script = join(import.meta.dir, "perf-budget.mjs");
const budget = 7_815_552;
const request = [
  "dispatch GET / (prebuilt)   2400.0 ns/op",
  "axum plain GET /   1100.0 ns/op",
  "",
].join("\n");
const alloc = "dispatch GET / (prebuilt)   19.00 allocs/op   4800 bytes/op\n";

function tempDir() {
  return mkdtempSync(join(tmpdir(), "perf-budget-test-"));
}

function run(args, cwd) {
  return spawnSync(process.execPath, [script, ...args], { encoding: "utf8", cwd });
}

function savedInputs(dir) {
  const requestFile = join(dir, "request.txt");
  const allocFile = join(dir, "alloc.txt");
  writeFileSync(requestFile, request);
  writeFileSync(allocFile, alloc);
  return ["--request-file", requestFile, "--alloc-file", allocFile, "--skip-auth", "--skip-load"];
}

test("the binary budget passes at or under the ceiling", () => {
  const dir = tempDir();
  try {
    const binary = join(dir, "iron.exe");
    const json = join(dir, "budget.json");
    writeFileSync(binary, Buffer.alloc(budget));
    const result = run([...savedInputs(dir), "--binary", binary, "--json", json], dir);
    expect(result.status).toBe(0);
    expect(result.stdout).toContain("CLI release binary");
    const document = JSON.parse(readFileSync(json, "utf8"));
    expect(document.budgets.binaryBytes).toBe(budget);
    expect(document.measured.binary.bytes).toBe(budget);
    expect(document.measured.binary.sha256).toMatch(/^[0-9a-f]{64}$/);
    expect(document.passed).toBe(true);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("the binary budget fails one byte over the ceiling", () => {
  const dir = tempDir();
  try {
    const binary = join(dir, "iron.exe");
    const json = join(dir, "budget.json");
    writeFileSync(binary, Buffer.alloc(budget + 1));
    const result = run([...savedInputs(dir), "--binary", binary, "--json", json], dir);
    expect(result.status).toBe(1);
    expect(result.stdout).toContain("OVER");
    const document = JSON.parse(readFileSync(json, "utf8"));
    const check = document.checks.find((item) => item.name === "CLI release binary");
    expect(check.measured).toBe(budget + 1);
    expect(check.passed).toBe(false);
    expect(document.passed).toBe(false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a missing binary fails unless --skip-binary is passed", () => {
  const dir = tempDir();
  try {
    const missing = run(savedInputs(dir), dir);
    expect(missing.status).toBe(2);
    expect(missing.stderr).toContain("could not read the release CLI binary");
    const json = join(dir, "budget.json");
    const skipped = run([...savedInputs(dir), "--skip-binary", "--json", json], dir);
    expect(skipped.status).toBe(0);
    expect(skipped.stdout).toContain("binary budget: skipped");
    expect(JSON.parse(readFileSync(json, "utf8")).measured.binary).toBeNull();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
