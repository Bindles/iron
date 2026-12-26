// Shared release-record paths and git checks for the provenance scripts.
//
// The four generated release records are excluded from the source snapshot and
// do not count as dirty source files. A clean source commit can therefore
// record dirty=false, and the four record files can be committed as one
// records-only follow-up commit. Verification accepts HEAD equal to the
// recorded commit or one records-only commit whose parent is the recorded
// commit.

import { execFileSync } from "node:child_process";

export const GENERATED_RELEASE_RECORDS = new Set([
  "release/provenance.json",
  "release/SHA256SUMS",
  "release/built-artifacts.json",
  "release/BUILT_ARTIFACTS.sha256",
]);

function git(root, args) {
  return execFileSync("git", args, {
    cwd: root,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
}

function gitOutput(root, args) {
  try {
    return git(root, args).trim();
  } catch {
    return null;
  }
}

/// Porcelain status lines without trimming the leading status column.
export function statusLines(root) {
  return git(root, ["status", "--porcelain=v1", "--untracked-files=all"])
    .split(/\r?\n/)
    .filter(Boolean);
}

/// Git subject metadata. Throws when HEAD or status cannot be read.
export function gitState(root) {
  const commit = gitOutput(root, ["rev-parse", "HEAD"]);
  if (!commit) throw new Error("git rev-parse HEAD failed; run inside a git checkout");
  const branch = gitOutput(root, ["branch", "--show-current"]) || null;
  const dirtyFiles = statusLines(root)
    .map((line) => line.slice(3).replaceAll("\\", "/"))
    .filter((path) => !GENERATED_RELEASE_RECORDS.has(path));
  return {
    commit,
    branch,
    dirty: dirtyFiles.length > 0,
    dirty_file_count: dirtyFiles.length,
  };
}

/// Whether HEAD is the recorded commit or one records-only child of it.
export function recordsOnlyFollowUp(root, recorded, head) {
  if (!recorded || !head) {
    return { ok: false, detail: "recorded commit or HEAD is unavailable" };
  }
  const parent = gitOutput(root, ["rev-parse", `${head}^`]);
  if (parent !== recorded) {
    return { ok: false, detail: "recorded commit is not the parent of HEAD" };
  }
  const changed = gitOutput(root, ["diff", "--name-only", recorded, head]);
  if (changed === null) {
    return { ok: false, detail: "could not diff the recorded commit and HEAD" };
  }
  const files = changed
    .split(/\r?\n/)
    .filter(Boolean)
    .map((path) => path.replaceAll("\\", "/"));
  if (files.length === 0) {
    return { ok: false, detail: "no file changes between the recorded commit and HEAD" };
  }
  const outside = files.filter((path) => !GENERATED_RELEASE_RECORDS.has(path));
  if (outside.length > 0) {
    return { ok: false, detail: `non-release files changed: ${outside.join(", ")}` };
  }
  return { ok: true, files };
}
