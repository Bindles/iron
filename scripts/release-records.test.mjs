import { test, expect } from "bun:test";
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gitState, recordsOnlyFollowUp } from "./release-records.mjs";

function git(root, ...args) {
  return execFileSync("git", args, {
    cwd: root,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();
}

function tempRepo() {
  const dir = mkdtempSync(join(tmpdir(), "iron-release-records-"));
  git(dir, "init", "-q");
  git(dir, "config", "user.email", "test@example.com");
  git(dir, "config", "user.name", "Test");
  mkdirSync(join(dir, "release"), { recursive: true });
  writeFileSync(join(dir, "README.md"), "one\n");
  return dir;
}

function commitAll(dir, message) {
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "-m", message);
  return git(dir, "rev-parse", "HEAD");
}

test("gitState ignores generated release records and counts source changes", () => {
  const dir = tempRepo();
  try {
    const base = commitAll(dir, "base");
    expect(gitState(dir)).toEqual({
      commit: base,
      branch: expect.any(String),
      dirty: false,
      dirty_file_count: 0,
    });
    writeFileSync(join(dir, "release/provenance.json"), "{}\n");
    expect(gitState(dir).dirty).toBe(false);
    writeFileSync(join(dir, "README.md"), "two\n");
    const state = gitState(dir);
    expect(state.dirty).toBe(true);
    expect(state.dirty_file_count).toBe(1);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("recordsOnlyFollowUp accepts one records-only child and rejects a chain", () => {
  const dir = tempRepo();
  try {
    const base = commitAll(dir, "base");
    writeFileSync(join(dir, "release/provenance.json"), "{}\n");
    const records = commitAll(dir, "records");
    expect(recordsOnlyFollowUp(dir, base, records).ok).toBe(true);

    writeFileSync(join(dir, "release/SHA256SUMS"), "x\n");
    const secondRecords = commitAll(dir, "records again");
    const chainRelation = recordsOnlyFollowUp(dir, base, secondRecords);
    expect(chainRelation.ok).toBe(false);
    expect(chainRelation.detail).toContain("not the parent");
    expect(recordsOnlyFollowUp(dir, records, secondRecords).ok).toBe(true);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("recordsOnlyFollowUp rejects a child that changes source files", () => {
  const dir = tempRepo();
  try {
    const base = commitAll(dir, "base");
    writeFileSync(join(dir, "README.md"), "two\n");
    const source = commitAll(dir, "source");
    const relation = recordsOnlyFollowUp(dir, base, source);
    expect(relation.ok).toBe(false);
    expect(relation.detail).toContain("non-release files changed");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
