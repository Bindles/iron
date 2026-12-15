#!/usr/bin/env bun
// Keep work safe when several agents share one repository.
//
//   bun scripts/agents.mjs status            every worktree, branch and risk
//   bun scripts/agents.mjs check             fail on uncommitted work here
//   bun scripts/agents.mjs snapshot          save this worktree as a git ref
//   bun scripts/agents.mjs snapshot --all    save every worktree
//   bun scripts/agents.mjs backup            snapshot all, bundle every ref
//   bun scripts/agents.mjs list              saved snapshots and bundles
//   bun scripts/agents.mjs restore <ref>     check a snapshot out in a new folder
//   bun scripts/agents.mjs install-hooks     point git at .githooks
//
// A snapshot is a commit built from the worktree with a temporary index, so it
// includes tracked and untracked files and does not touch the real index or the
// files. It is kept under refs/agents/, which a normal push does not send.
//
// A backup is a git bundle of every ref plus a manifest and a SHA-256 file. It
// is written next to the checkout in `agent-backups/`, not in the repository.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const scriptRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const commonDir =
  gitOrNull(scriptRoot, ["rev-parse", "--path-format=absolute", "--git-common-dir"]) ??
  gitOrNull(scriptRoot, ["rev-parse", "--git-common-dir"]);
// Use the main worktree, not the worktree the script was copied into, so the
// backup folder and the worktree list are the same from every checkout.
const root = commonDir ? resolve(scriptRoot, dirname(commonDir)) : scriptRoot;
const argv = process.argv.slice(2);
const command = argv[0] ?? "status";
const options = parseOptions(argv.slice(1));

function parseOptions(list) {
  const parsed = { rest: [] };
  for (let index = 0; index < list.length; index += 1) {
    const item = list[index];
    if (item === "--out" || item === "--worktree" || item === "--minutes") {
      parsed[item.slice(2)] = list[index + 1];
      index += 1;
    } else if (item === "--all" || item === "--quiet" || item === "--json") {
      parsed[item.slice(2)] = true;
    } else {
      parsed.rest.push(item);
    }
  }
  return parsed;
}

function git(cwd, args, extra = {}) {
  return execFileSync("git", args, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    maxBuffer: 256 * 1024 * 1024,
    ...extra,
  }).trim();
}

function gitOrNull(cwd, args, extra = {}) {
  try {
    return git(cwd, args, extra);
  } catch {
    return null;
  }
}

function stamp() {
  return new Date().toISOString().replace(/[:.]/g, "-");
}

function slug(text) {
  const cleaned = String(text)
    .replace(/[^A-Za-z0-9._-]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return cleaned || "worktree";
}

function worktrees() {
  const text = git(root, ["worktree", "list", "--porcelain"]);
  const blocks = text.split(/\r?\n\r?\n/).filter(Boolean);
  return blocks.map((block) => {
    const lines = block.split(/\r?\n/);
    const path = lines.find((line) => line.startsWith("worktree "))?.slice(9);
    const head = lines.find((line) => line.startsWith("HEAD "))?.slice(5) ?? "";
    const branchLine = lines.find((line) => line.startsWith("branch "));
    const branch = branchLine ? branchLine.slice("branch refs/heads/".length) : null;
    return { path, head, branch };
  });
}

function describe(worktree) {
  const { path, head, branch } = worktree;
  const status = gitOrNull(path, ["status", "--porcelain"]) ?? "";
  const dirty = status ? status.split(/\r?\n/).filter(Boolean) : [];
  const upstream = gitOrNull(path, [
    "rev-parse",
    "--abbrev-ref",
    "--symbolic-full-name",
    "@{u}",
  ]);
  let ahead = 0;
  let behind = 0;
  if (upstream) {
    const counts = (gitOrNull(path, ["rev-list", "--left-right", "--count", `HEAD...${upstream}`]) ?? "0 0")
      .split(/\s+/)
      .map(Number);
    ahead = counts[0] ?? 0;
    behind = counts[1] ?? 0;
  } else if (gitOrNull(path, ["rev-parse", "--verify", "origin/main"])) {
    ahead = Number(gitOrNull(path, ["rev-list", "--count", "origin/main..HEAD"]) ?? 0);
    behind = Number(gitOrNull(path, ["rev-list", "--count", "HEAD..origin/main"]) ?? 0);
  }
  return {
    path,
    head,
    branch,
    dirty,
    upstream,
    ahead,
    behind,
    last: gitOrNull(path, ["log", "-1", "--format=%h %ad %s", "--date=short"]) ?? "",
  };
}

function currentWorktree() {
  const top = gitOrNull(process.cwd(), ["rev-parse", "--show-toplevel"]);
  return top ?? root;
}

function printStatus() {
  const rows = worktrees().map(describe);
  const headers = ["Worktree", "Branch", "Head", "Dirty", "Ahead", "Behind", "Upstream"];
  const table = [
    headers,
    ...rows.map((row) => [
      row.path,
      row.branch ?? "(detached)",
      row.head.slice(0, 7),
      String(row.dirty.length),
      String(row.ahead),
      String(row.behind),
      row.upstream ?? "(none)",
    ]),
  ];
  const widths = headers.map((_, column) =>
    Math.max(...table.map((line) => line[column].length)),
  );
  for (const line of table) {
    console.log(
      line
        .map((cell, column) => cell.padEnd(widths[column]))
        .join("  ")
        .trimEnd(),
    );
  }

  const risky = rows.filter(
    (row) => row.dirty.length > 0 || row.ahead > 0,
  );
  if (risky.length > 0) {
    console.log("");
    for (const row of rows) {
      if (row.dirty.length > 0) {
        console.log(`! ${row.path}: ${row.dirty.length} uncommitted file(s)`);
        for (const line of row.dirty.slice(0, 5)) console.log(`    ${line}`);
        if (row.dirty.length > 5) console.log(`    ... ${row.dirty.length - 5} more`);
      }
      if (row.ahead > 0) {
        const where = row.upstream ? `not on ${row.upstream}` : "not on any remote";
        console.log(`! ${row.branch ?? "(detached)"}: ${row.ahead} commit(s) ${where}`);
      }
    }
  }
  console.log("");
  console.log(
    `${rows.length} worktree(s), ${risky.length} with work that is not on a remote.`,
  );
  if (risky.length > 0) {
    console.log("Run `bun scripts/agents.mjs snapshot` and `... backup` before you stop.");
  }
}

function printJson() {
  console.log(JSON.stringify(worktrees().map(describe), null, 2));
}

function check() {
  const path = resolve(options.worktree ?? currentWorktree());
  const known = worktrees().find(
    (item) => resolve(item.path).toLowerCase() === path.toLowerCase(),
  );
  if (!known) {
    console.error(`agents: ${path} is not a worktree of this repository.`);
    process.exit(1);
  }
  const row = describe(known);
  let failed = false;
  if (row.dirty.length > 0) {
    console.error(`agents: ${row.path} has ${row.dirty.length} uncommitted file(s).`);
    for (const line of row.dirty.slice(0, 10)) console.error(`  ${line}`);
    console.error("  Commit them, or run `bun scripts/agents.mjs snapshot` to save them.");
    failed = true;
  }
  if (row.ahead > 0) {
    const where = row.upstream ? `not on ${row.upstream}` : "not on any remote";
    console.warn(`agents: warning: ${row.ahead} commit(s) are ${where}.`);
    console.warn("  Push the branch, or run `bun scripts/agents.mjs backup`.");
  }
  if (failed) process.exit(1);
  console.log(
    `agents: ${row.branch ?? "(detached)"} has no uncommitted files.` +
      (row.ahead > 0 ? ` ${row.ahead} commit(s) still need a push or a backup.` : ""),
  );
}

function snapshotOne(worktree, quiet = false) {
  const { path, branch, head } = worktree;
  if (!head) {
    console.error(`snapshot: ${path} has no commit to snapshot.`);
    return null;
  }
  const name = slug(branch ?? `detached-${head.slice(0, 8)}`);
  const time = stamp();
  // Not gitOrNull: a broken worktree must fail the snapshot, not look clean.
  const status = git(path, ["status", "--porcelain"]);
  let commit = head;
  let files = 0;
  if (status) {
    files = status.split(/\r?\n/).filter(Boolean).length;
    const temp = mkdtempSync(join(tmpdir(), "iron-agent-snapshot-"));
    const index = join(temp, "index");
    const env = { ...process.env, GIT_INDEX_FILE: index };
    try {
      git(path, ["read-tree", "HEAD"], { env });
      git(path, ["add", "-A"], { env });
      const tree = git(path, ["write-tree"], { env });
      commit = git(path, ["commit-tree", tree, "-p", head, "-m", `agent snapshot ${time}`], {
        env,
      });
    } finally {
      rmSync(temp, { recursive: true, force: true });
    }
  }
  git(path, ["update-ref", `refs/agents/snapshots/${name}/${time}`, commit]);
  git(path, ["update-ref", `refs/agents/latest/${name}`, commit]);
  if (!quiet) {
    const note = files > 0 ? `${files} changed file(s)` : "clean";
    console.log(`snapshot: ${branch ?? "(detached)"} -> ${commit.slice(0, 7)} (${note})`);
  }
  return { name, commit, files, path };
}

function snapshot() {
  const targets = options.all
    ? worktrees()
    : [
        {
          path: options.worktree ? resolve(options.worktree) : currentWorktree(),
          head: "",
          branch: null,
        },
      ];
  const prepared = targets.map((target) => {
    if (!target.head) {
      const head = gitOrNull(target.path, ["rev-parse", "--verify", "HEAD"]) ?? "";
      const branch = gitOrNull(target.path, ["rev-parse", "--abbrev-ref", "HEAD"]);
      return {
        path: target.path,
        head,
        branch: branch === "HEAD" || !branch ? null : branch,
      };
    }
    return target;
  });
  let failed = false;
  for (const target of prepared) {
    if (!target.head) {
      console.error(`snapshot: ${target.path} is not a git worktree with a commit.`);
      failed = true;
      continue;
    }
    snapshotOne(target, Boolean(options.quiet));
  }
  if (failed) process.exit(1);
}

function list() {
  const refs = gitOrNull(root, [
    "for-each-ref",
    "--sort=-committerdate",
    "--count=20",
    "--format=%(refname) %(objectname:short) %(committerdate:short) %(contents:subject)",
    "refs/agents/snapshots",
    "refs/agents/pre-rebase",
  ]);
  console.log("Snapshots (newest first):");
  console.log(refs ? refs : "  none yet");
  const backupDir = defaultBackupDir();
  if (existsSync(backupDir)) {
    const bundles = readdirSync(backupDir)
      .filter((name) => name.endsWith(".bundle"))
      .map((name) => ({
        name,
        time: statSync(join(backupDir, name)).mtime,
      }))
      .sort((left, right) => right.time - left.time)
      .slice(0, 5);
    console.log("");
    console.log(`Bundles in ${backupDir} (newest first):`);
    if (bundles.length === 0) console.log("  none yet");
    for (const bundle of bundles) {
      console.log(`  ${bundle.name}  ${bundle.time.toISOString().slice(0, 16).replace("T", " ")}`);
    }
  }
}

function restore() {
  const ref = options.rest[0];
  if (!ref) {
    console.error("usage: bun scripts/agents.mjs restore <ref> [directory]");
    process.exit(1);
  }
  const target =
    options.rest[1] ??
    resolve(root, "../../agent-restores", `restore-${stamp()}`);
  if (existsSync(target)) {
    console.error(`restore: ${target} already exists; choose another directory.`);
    process.exit(1);
  }
  mkdirSync(dirname(target), { recursive: true });
  git(root, ["worktree", "add", "--detach", target, ref]);
  console.log(`restore: ${ref} checked out in ${target}`);
  console.log("  It is a separate detached worktree. Copy what you need; do not restore over a live one.");
}

function defaultBackupDir() {
  return resolve(root, "../../agent-backups");
}

function backup() {
  const out = options.out ? resolve(options.out) : defaultBackupDir();
  mkdirSync(out, { recursive: true });

  console.log("Taking a snapshot of every worktree first:");
  let failed = false;
  for (const target of worktrees()) {
    try {
      if (!snapshotOne(target, false)) failed = true;
    } catch (error) {
      console.error(`backup: cannot snapshot ${target.path}: ${String(error.message ?? error)}`);
      failed = true;
    }
  }
  if (failed) {
    console.error("backup: a worktree could not be snapshotted; no bundle was written.");
    process.exit(1);
  }

  const time = stamp();
  const bundle = join(out, `iron-all-${time}.bundle`);
  const bundleName = basename(bundle);
  try {
    git(root, ["bundle", "create", bundle, "--all"]);
    git(root, ["bundle", "verify", bundle]);
  } catch (error) {
    rmSync(bundle, { force: true });
    console.error("backup: the bundle could not be created or does not verify; it was removed.");
    console.error(String(error.stderr ?? error.message));
    process.exit(1);
  }
  const bytes = readFileSync(bundle);
  const sha = createHash("sha256").update(bytes).digest("hex");
  writeFileSync(`${bundle}.sha256`, `${sha}  ${bundleName}\n`);

  const rows = worktrees().map(describe);
  const snapshots = gitOrNull(root, [
    "for-each-ref",
    "--sort=-committerdate",
    "--format=%(refname) %(objectname:short)",
    "refs/agents",
  ]);
  const manifest = [
    `# Iron agent backup — ${new Date().toISOString()}`,
    "",
    `Bundle: \`${bundleName}\` (${(bytes.length / 1024 / 1024).toFixed(2)} MB)`,
    `SHA-256: \`${sha}\``,
    `Repository: \`${root}\``,
    "",
    "## Worktrees at backup time",
    "",
    "| Worktree | Branch | Head | Uncommitted | Unpushed |",
    "|---|---|---|---:|---:|",
    ...rows.map(
      (row) =>
        `| \`${row.path}\` | ${row.branch ?? "(detached)"} | ${row.head.slice(0, 7)} | ${row.dirty.length} | ${row.ahead} |`,
    ),
    "",
    "## Restore",
    "",
    "```sh",
    `git clone "${bundleName}" iron-restored`,
    "git -C iron-restored fetch origin 'refs/agents/*:refs/agents/*'",
    "git -C iron-restored worktree add --detach ../iron-restore-snapshot refs/agents/latest/<branch>",
    "git -C iron-restored log --all --oneline",
    "```",
    "",
    "The clone checks out the default branch of the bundle. Every branch and",
    "snapshot is inside it. Copy files from the clone; do not restore over a",
    "live worktree.",
    "",
    "**This bundle is on one disk.** Copy it to another drive or a private",
    "remote. A bundle on the same disk does not survive a disk failure.",
    "",
    "## Snapshot refs",
    "",
    "```text",
    snapshots ?? "none",
    "```",
    "",
  ].join("\n");
  const manifestFile = join(out, `iron-backup-${time}.md`);
  writeFileSync(manifestFile, manifest);

  console.log("");
  console.log(`backup: ${bundle}`);
  console.log(`backup: ${manifestFile}`);
  console.log(`backup: ${(bytes.length / 1024 / 1024).toFixed(2)} MB, sha256 ${sha.slice(0, 16)}...`);
}

function installHooks() {
  const missing = [".githooks/pre-push", ".githooks/pre-rebase"].filter(
    (file) => !existsSync(join(root, file)),
  );
  if (missing.length > 0) {
    console.error(`install-hooks: missing ${missing.join(", ")}`);
    process.exit(1);
  }
  const common = resolve(
    root,
    git(root, ["rev-parse", "--path-format=absolute", "--git-common-dir"]),
  );
  const hooksDir = join(common, "hooks");
  mkdirSync(hooksDir, { recursive: true });
  const marker = "# installed by scripts/agents.mjs";
  for (const name of ["pre-push", "pre-rebase"]) {
    const wrapper = [
      "#!/bin/sh",
      marker,
      "common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || exit 0",
      'main=$(dirname "$common")',
      `hook="$main/.githooks/${name}"`,
      '[ -f "$hook" ] || exit 0',
      'exec sh "$hook" "$@"',
      "",
    ].join("\n");
    const dest = join(hooksDir, name);
    if (existsSync(dest) && !readFileSync(dest, "utf8").includes(marker)) {
      if (process.env.AGENTS_FORCE_HOOKS !== "1") {
        console.error(`install-hooks: ${dest} exists and was not written by this tool.`);
        console.error("  Move it away, or set AGENTS_FORCE_HOOKS=1 to replace it.");
        process.exit(1);
      }
    }
    writeFileSync(dest, wrapper, { mode: 0o755 });
    try {
      chmodSync(dest, 0o755);
    } catch {
      // Windows has no executable bit; git for Windows runs the shell script.
    }
  }
  // The shared hooks are used when core.hooksPath is unset.
  gitOrNull(root, ["config", "--unset", "core.hooksPath"]);
  console.log(`install-hooks: shared hooks in ${hooksDir}`);
  console.log("  every worktree of this clone is covered");
  console.log("  pre-push refuses a non-fast-forward update or a branch delete");
  console.log("  pre-rebase saves the old tip and takes a snapshot");
}

function watch() {
  const minutes = Number(options.minutes ?? 10);
  if (!Number.isFinite(minutes) || minutes <= 0) {
    console.error("watch: --minutes must be a positive number.");
    process.exit(1);
  }
  let stopping = false;
  // Do not exit in the handler: a git call may be running. Finish it, then
  // leave after the tick so the last snapshot is complete.
  process.on("SIGINT", () => {
    stopping = true;
  });
  process.on("SIGTERM", () => {
    stopping = true;
  });
  const tick = () => {
    for (const target of worktrees()) {
      if (stopping) break;
      try {
        snapshotOne(target, false);
      } catch (error) {
        console.error(`watch: snapshot failed for ${target.path}: ${String(error.message ?? error)}`);
      }
    }
    if (stopping) process.exit(0);
  };
  console.log(`agents: snapshotting every ${minutes} minute(s); press Ctrl+C to stop.`);
  tick();
  if (stopping) process.exit(0);
  setInterval(tick, minutes * 60 * 1000);
}

function usage() {
  console.log(`usage: bun scripts/agents.mjs <command>

  status                 list every worktree, its dirty files and unpushed work
  check                  fail when this worktree has uncommitted files
  snapshot [--all]       save this worktree (or all) as a git ref
  watch [--minutes N]    snapshot every worktree every N minutes
  backup [--out DIR]     snapshot all, bundle every ref, write a manifest
  list                   show saved snapshots and bundles
  restore <ref> [dir]    check a snapshot out in a new detached worktree
  install-hooks          point git at .githooks (once per clone)`);
}

switch (command) {
  case "status":
    options.json ? printJson() : printStatus();
    break;
  case "check":
    check();
    break;
  case "snapshot":
    snapshot();
    break;
  case "watch":
    watch();
    break;
  case "backup":
    backup();
    break;
  case "list":
    list();
    break;
  case "restore":
    restore();
    break;
  case "install-hooks":
    installHooks();
    break;
  default:
    usage();
    process.exit(command === "help" || command === "--help" ? 0 : 1);
}
