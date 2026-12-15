#!/usr/bin/env bun
// Keep work safe when several agents share one repository.
//
//   bun scripts/agents.mjs status            every worktree, branch and risk
//   bun scripts/agents.mjs check             fail on uncommitted work or a foreign claim
//   bun scripts/agents.mjs overlap           changed paths shared by two worktrees
//   bun scripts/agents.mjs claim             take or refresh a worktree claim
//   bun scripts/agents.mjs release           drop your claim
//   bun scripts/agents.mjs snapshot          save this worktree as a git ref
//   bun scripts/agents.mjs snapshot --all    save every worktree
//   bun scripts/agents.mjs snapshot --prune  delete old snapshots after a verified backup
//   bun scripts/agents.mjs backup            snapshot all, bundle every ref
//   bun scripts/agents.mjs verify-backup     clone the newest bundle and check it
//   bun scripts/agents.mjs list              saved snapshots and bundles
//   bun scripts/agents.mjs restore <ref>     check a snapshot out in a new folder
//   bun scripts/agents.mjs guard -- git ...  snapshot, then run a destructive command
//   bun scripts/agents.mjs doctor            check hooks, watch, backup and copy
//   bun scripts/agents.mjs install-hooks     install shared hooks in .git/hooks
//   bun scripts/agents.mjs install-guard     install the guarded git shim
//   bun scripts/agents.mjs install-watch     start watch at login (Windows)
//
// A snapshot is a commit built from the worktree with a temporary index, so it
// includes tracked and untracked files and does not touch the real index or the
// files. It is kept under refs/agents/, which a normal push does not send.
//
// A backup is a git bundle of every ref plus a manifest and a SHA-256 file. It
// is written next to the checkout in `agent-backups/`, not in the repository.
// `backup --copy-to DIR` writes a checked copy on another disk and remembers
// DIR. `watch` writes a heartbeat so `doctor` can see that it is alive.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  renameSync,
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
// The guard passes git's own flags through; do not parse them as our options.
const options =
  command === "guard" ? { rest: argv.slice(1) } : parseOptions(argv.slice(1));

function parseOptions(list) {
  const parsed = { rest: [] };
  for (let index = 0; index < list.length; index += 1) {
    const item = list[index];
    const key = item.startsWith("--")
      ? item.slice(2).replace(/-([a-z])/g, (_, letter) => letter.toUpperCase())
      : null;
    if (
      item === "--out" ||
      item === "--worktree" ||
      item === "--minutes" ||
      item === "--copy-to" ||
      item === "--max-backup-hours" ||
      item === "--max-watch-age" ||
      item === "--keep-days" ||
      item === "--keep" ||
      item === "--agent" ||
      item === "--bundle" ||
      item === "--remote"
    ) {
      parsed[key] = list[index + 1];
      index += 1;
    } else if (
      item === "--all" ||
      item === "--quiet" ||
      item === "--json" ||
      item === "--remove" ||
      item === "--prune" ||
      item === "--push" ||
      item === "--check"
    ) {
      parsed[key] = true;
    } else {
      parsed.rest.push(item);
    }
  }
  return parsed;
}

function git(cwd, args, extra = {}) {
  return execFileSync(process.env.AGENTS_REAL_GIT || "git", args, {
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
  const agent = agentName();
  const claim = readClaim(path);
  if (claim && claim.agent !== agent && claimLive(claim)) {
    console.error(`agents: ${path} is claimed by ${claim.agent} until ${claim.expires}.`);
    console.error("  Do not edit it. Wait, or ask that agent to release the claim.");
    process.exit(1);
  }
  if (isMainWorktree(path) && (!claim || claim.agent !== agent || !claimLive(claim))) {
    console.error("agents: main is not claimed by you.");
    console.error("  Run `bun scripts/agents.mjs claim` before you merge or push to main.");
    process.exit(1);
  }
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

function agentName() {
  return process.env.AGENTS_AGENT || process.env.USERNAME || process.env.USER || "agent";
}

function isMainWorktree(path) {
  return resolve(path).toLowerCase() === resolve(root).toLowerCase();
}

function claimDir() {
  return join(commonPath(), "agents", "claims");
}

function claimKey(path) {
  const normalized = process.platform === "win32" ? resolve(path).toLowerCase() : resolve(path);
  return slug(normalized);
}

function claimFile(path) {
  return join(claimDir(), `${claimKey(path)}.json`);
}

function readClaim(path) {
  const file = claimFile(path);
  if (!existsSync(file)) return null;
  try {
    const data = JSON.parse(readFileSync(file, "utf8"));
    return data && typeof data === "object" ? data : null;
  } catch {
    return null;
  }
}

function claimLive(claim) {
  if (!claim) return false;
  const expires = Date.parse(claim.expires ?? "");
  if (Number.isFinite(expires)) return expires > Date.now();
  const heartbeat = Date.parse(claim.heartbeat ?? "");
  return Number.isFinite(heartbeat) && Date.now() - heartbeat < 30 * 60 * 1000;
}

function writeClaim(path, agent, minutes) {
  const file = claimFile(path);
  mkdirSync(dirname(file), { recursive: true });
  const now = new Date();
  const previous = readClaim(path);
  const data = {
    worktree: resolve(path),
    branch: gitOrNull(path, ["rev-parse", "--abbrev-ref", "HEAD"]) ?? null,
    agent,
    started: previous?.agent === agent ? previous.started : now.toISOString(),
    heartbeat: now.toISOString(),
    expires: new Date(now.getTime() + minutes * 60 * 1000).toISOString(),
    minutes,
  };
  writeFileSync(file, `${JSON.stringify(data, null, 2)}\n`);
  return data;
}

function claim() {
  const path = resolve(options.worktree ?? currentWorktree());
  const known = worktrees().find(
    (item) => resolve(item.path).toLowerCase() === path.toLowerCase(),
  );
  if (!known) {
    console.error(`claim: ${path} is not a worktree of this repository.`);
    process.exit(1);
  }
  const agent = options.agent ?? agentName();
  const minutes = Number(options.minutes ?? 30);
  if (!Number.isFinite(minutes) || minutes <= 0) {
    console.error("claim: --minutes must be a positive number.");
    process.exit(1);
  }
  const existing = readClaim(path);
  if (existing && existing.agent !== agent && claimLive(existing)) {
    console.error(`claim: ${path} is claimed by ${existing.agent} until ${existing.expires}.`);
    console.error("  Wait for it to expire, or ask that agent to release it.");
    process.exit(1);
  }
  if (options.check) {
    if (!existing || existing.agent !== agent || !claimLive(existing)) {
      console.error(`claim: ${path} has no live claim by ${agent}.`);
      process.exit(1);
    }
    console.log(`claim: ${path} is claimed by ${agent} until ${existing.expires}.`);
    return;
  }
  const data = writeClaim(path, agent, minutes);
  console.log(`claim: ${path} is claimed by ${agent} until ${data.expires}.`);
  console.log("  Run `claim` again before it expires to keep it.");
}

function releaseClaim() {
  const path = resolve(options.worktree ?? currentWorktree());
  const agent = options.agent ?? agentName();
  const existing = readClaim(path);
  if (!existing) {
    console.log(`release: ${path} has no claim.`);
    return;
  }
  if (existing.agent !== agent && claimLive(existing)) {
    console.error(`release: ${path} is claimed by ${existing.agent} until ${existing.expires}.`);
    process.exit(1);
  }
  rmSync(claimFile(path), { force: true });
  console.log(`release: removed the claim on ${path}.`);
}

function changedPaths(row) {
  const paths = [];
  for (const line of row.dirty) {
    // The first status line loses its leading space when git() trims.
    const text = line.replace(/^.{1,2}\s+/, "").trim();
    const arrow = text.indexOf(" -> ");
    // A rename touches both paths; another worktree may still change the old one.
    if (arrow >= 0) {
      paths.push(text.slice(0, arrow), text.slice(arrow + 4));
    } else {
      paths.push(text);
    }
  }
  return paths.filter(Boolean);
}

function overlap() {
  const rows = worktrees().map(describe);
  const byPath = new Map();
  for (const row of rows) {
    for (const file of changedPaths(row)) {
      if (!byPath.has(file)) byPath.set(file, []);
      byPath.get(file).push(row);
    }
  }
  console.log("Changed files by worktree:");
  let any = false;
  for (const row of rows) {
    const files = changedPaths(row);
    if (files.length === 0) continue;
    any = true;
    console.log(`  ${row.path} (${row.branch ?? "detached"}):`);
    for (const file of files) console.log(`    ${file}`);
  }
  if (!any) console.log("  none");
  const shared = [...byPath.entries()].filter(([, list]) => list.length > 1);
  console.log("");
  if (shared.length === 0) {
    console.log("No changed path is in two or more worktrees.");
    return;
  }
  console.log("Shared changed paths:");
  for (const [file, list] of shared) {
    console.log(`  ${file}`);
    for (const row of list) console.log(`    ${row.path} (${row.branch ?? "detached"})`);
  }
}

function snapshotName(worktree) {
  const { path, branch, head } = worktree;
  // Two detached worktrees can share a HEAD. The path hash keeps their
  // snapshots apart, so one does not overwrite the other.
  return slug(
    branch ??
      `detached-${head.slice(0, 8)}-${createHash("sha1").update(path).digest("hex").slice(0, 8)}`,
  );
}

function snapshotOne(worktree, quiet = false) {
  const { path, branch, head } = worktree;
  if (!head) {
    console.error(`snapshot: ${path} has no commit to snapshot.`);
    return null;
  }
  const name = snapshotName(worktree);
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
  if (options.prune) {
    pruneSnapshots();
    return;
  }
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
  return process.env.AGENTS_BACKUP_DIR
    ? resolve(process.env.AGENTS_BACKUP_DIR)
    : resolve(root, "../../agent-backups");
}

function commonPath() {
  return resolve(root, git(root, ["rev-parse", "--path-format=absolute", "--git-common-dir"]));
}

function heartbeatFile() {
  return join(commonPath(), "agents", "watch.json");
}

function copyDestinationFile() {
  return join(defaultBackupDir(), "copy-destination.txt");
}

function backupCopyDestination() {
  if (options.copyTo) return resolve(options.copyTo);
  if (process.env.AGENTS_BACKUP_COPY) return resolve(process.env.AGENTS_BACKUP_COPY);
  const file = copyDestinationFile();
  if (!existsSync(file)) return null;
  const saved = readFileSync(file, "utf8").trim();
  return saved ? resolve(saved) : null;
}

function backupBundles() {
  const dir = defaultBackupDir();
  if (!existsSync(dir)) return [];
  return readdirSync(dir)
    .filter((name) => /^iron-all-.*\.bundle$/.test(name))
    .map((name) => {
      const path = join(dir, name);
      return { name, path, mtime: statSync(path).mtimeMs };
    })
    .sort((left, right) => right.mtime - left.mtime);
}

function diskNumber(path) {
  if (process.platform !== "win32") return null;
  try {
    const escaped = String(path).replaceAll("'", "''");
    const script = [
      `$item = Get-Item -LiteralPath '${escaped}' -ErrorAction Stop`,
      "$drive = $item.PSDrive.Name",
      "(Get-Partition -DriveLetter $drive -ErrorAction Stop | Select-Object -First 1).DiskNumber",
    ].join("; ");
    const out = execFileSync(
      "powershell.exe",
      ["-NoProfile", "-Command", script],
      { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
    ).trim();
    return out || null;
  } catch {
    return null;
  }
}

function sameDisk(left, right) {
  const drive = (value) => /^[A-Za-z]:/.exec(resolve(value))?.[0]?.toUpperCase() ?? null;
  const leftDrive = drive(left);
  const rightDrive = drive(right);
  if (process.platform === "win32" && leftDrive && rightDrive) {
    const leftDisk = diskNumber(left);
    const rightDisk = diskNumber(right);
    if (leftDisk && rightDisk) return leftDisk === rightDisk;
    return leftDrive === rightDrive;
  }
  if (resolve(right).startsWith("\\\\")) return false;
  try {
    return statSync(left).dev === statSync(right).dev;
  } catch {
    return false;
  }
}

function ageText(ms) {
  const minutes = Math.round(ms / 60000);
  if (minutes < 1) return `${Math.max(1, Math.round(ms / 1000))} s`;
  if (minutes < 60) return `${minutes} min`;
  return `${(minutes / 60).toFixed(1)} h`;
}

function copyBackup({ bundle, bundleName, sha, manifestFile, destination }) {
  const dest = resolve(destination);
  if (dest.toLowerCase() === resolve(dirname(bundle)).toLowerCase()) {
    throw new Error("the copy destination is the backup folder; choose another disk");
  }
  mkdirSync(dest, { recursive: true });
  for (const file of [bundle, `${bundle}.sha256`, manifestFile]) {
    copyFileSync(file, join(dest, basename(file)));
  }
  const copy = join(dest, bundleName);
  const copiedSha = createHash("sha256").update(readFileSync(copy)).digest("hex");
  if (copiedSha !== sha) {
    throw new Error(`the copied bundle SHA-256 does not match (${copiedSha.slice(0, 16)}...)`);
  }
  const copiedManifest = join(dest, basename(manifestFile));
  const manifestSha = createHash("sha256").update(readFileSync(manifestFile)).digest("hex");
  if (
    !existsSync(copiedManifest) ||
    createHash("sha256").update(readFileSync(copiedManifest)).digest("hex") !== manifestSha
  ) {
    throw new Error("the copied manifest is missing or has a different SHA-256");
  }
  const copiedShaFile = join(dest, `${bundleName}.sha256`);
  if (
    !existsSync(copiedShaFile) ||
    readFileSync(copiedShaFile, "utf8").trim() !== readFileSync(`${bundle}.sha256`, "utf8").trim()
  ) {
    throw new Error("the copied SHA-256 file is missing or different");
  }
  console.log(`backup: off-disk copy ${dest} (bundle, manifest and SHA-256 checked)`);
  if (sameDisk(root, dest)) {
    console.warn("backup: warning: the copy is on the same disk as the repo.");
  }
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
  const copyTo = backupCopyDestination();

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
    `Off-disk copy: ${copyTo ? `\`${copyTo}\`` : "not configured"}`,
    `Snapshot push: ${options.push ? `\`${options.remote ?? "origin"}\`` : "not requested"}`,
    "",
    "## Worktrees at backup time",
    "",
    "| Worktree | Branch | Head | Uncommitted | Unpushed | Snapshot ref |",
    "|---|---|---|---:|---:|---|",
    ...rows.map(
      (row) =>
        `| \`${row.path}\` | ${row.branch ?? "(detached)"} | ${row.head.slice(0, 7)} | ${row.dirty.length} | ${row.ahead} | refs/agents/latest/${snapshotName(row)} |`,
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
    copyTo
      ? "`backup` writes a checked copy to the destination above. Run"
      : "**This bundle is on one disk.** Copy it to another drive or a private",
    copyTo
      ? "`bun scripts/agents.mjs doctor` to verify it."
      : "remote. A bundle on the same disk does not survive a disk failure.",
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
  if (copyTo) {
    try {
      copyBackup({ bundle, bundleName, sha, manifestFile, destination: copyTo });
      if (options.copyTo) writeFileSync(copyDestinationFile(), `${resolve(options.copyTo)}\n`);
    } catch (error) {
      console.error(
        `backup: the local bundle is complete, but the off-disk copy failed: ${String(error.message ?? error)}`,
      );
      process.exit(1);
    }
  } else {
    console.warn("backup: warning: no off-disk copy is configured.");
    console.warn("  Run `bun scripts/agents.mjs backup --copy-to D:/ironruby-agent-backups` once.");
  }
  try {
    verifyBackup(bundle);
  } catch (error) {
    console.error(`backup: the new bundle failed verification: ${String(error.message ?? error)}`);
    process.exit(1);
  }
  if (options.keep !== undefined) {
    const keep = Number(options.keep);
    if (!Number.isInteger(keep) || keep < 1) {
      console.error("backup: --keep must be a positive integer.");
      process.exit(1);
    }
    pruneBundles(keep, copyTo);
  }
  if (options.push) {
    const remote = options.remote ?? "origin";
    try {
      git(root, ["push", remote, "refs/agents/*:refs/agents/*"]);
      console.log(`backup: snapshot refs pushed to ${remote}`);
    } catch (error) {
      console.error(`backup: the bundle is safe, but the snapshot push to ${remote} failed.`);
      console.error(String(error.stderr ?? error.message).trim());
      process.exit(1);
    }
  }
}

function manifestForBundle(bundlePath) {
  const name = basename(bundlePath);
  const match = /^iron-all-(.+)\.bundle$/.exec(name);
  return match ? join(dirname(bundlePath), `iron-backup-${match[1]}.md`) : null;
}

function verifyBackup(bundlePath) {
  const bundle = bundlePath ? resolve(bundlePath) : backupBundles()[0]?.path;
  if (!bundle || !existsSync(bundle)) {
    throw new Error("no backup bundle to verify");
  }
  const shaFile = `${bundle}.sha256`;
  if (!existsSync(shaFile)) throw new Error(`missing ${shaFile}`);
  const expected = readFileSync(shaFile, "utf8").trim().split(/\s+/)[0].toLowerCase();
  const actual = createHash("sha256").update(readFileSync(bundle)).digest("hex");
  if (expected !== actual) throw new Error("the bundle SHA-256 does not match");
  git(root, ["bundle", "verify", bundle]);
  const manifest = manifestForBundle(bundle);
  if (manifest && !existsSync(manifest)) throw new Error(`missing ${manifest}`);
  const temp = mkdtempSync(join(tmpdir(), "iron-agent-verify-"));
  try {
    git(temp, ["init", "--quiet"]);
    git(temp, ["fetch", "--quiet", bundle, "refs/agents/*:refs/agents/*"]);
    const refs = git(temp, ["for-each-ref", "--format=%(refname)", "refs/agents/latest"])
      .split(/\r?\n/)
      .filter(Boolean);
    if (refs.length === 0) throw new Error("the bundle has no refs/agents/latest snapshot");
    const checkRef = (ref) => {
      git(temp, ["cat-file", "-e", `${ref}^{commit}`]);
      const files = git(temp, ["ls-tree", "-r", "--name-only", ref])
        .split(/\r?\n/)
        .filter(Boolean);
      if (files.length === 0) throw new Error(`${ref} has an empty tree`);
      const known = files.find((file) => file === "AGENTS.md" || file === "README.md") ?? files[0];
      git(temp, ["cat-file", "-e", `${ref}:${known}`]);
    };
    for (const ref of refs) checkRef(ref);
    // The manifest lists every worktree at backup time. Each one must have its
    // own snapshot in the bundle, not only a shared latest ref.
    const manifestRefs = new Set();
    if (manifest && existsSync(manifest)) {
      for (const line of readFileSync(manifest, "utf8").split(/\r?\n/)) {
        const match = /^\| `[^`]+` \| [^|]+ \| [^|]+ \| [^|]+ \| [^|]+ \| ([^|]+) \|$/.exec(line);
        if (!match) continue;
        const ref = match[1].trim().replaceAll("`", "");
        if (ref.startsWith("refs/agents/latest/")) manifestRefs.add(ref);
      }
    }
    for (const ref of manifestRefs) {
      if (!refs.includes(ref)) throw new Error(`the bundle has no snapshot for ${ref}`);
    }
    const lastVerify = join(defaultBackupDir(), "last-verify.json");
    mkdirSync(dirname(lastVerify), { recursive: true });
    writeFileSync(
      lastVerify,
      `${JSON.stringify({ bundle: basename(bundle), at: new Date().toISOString() }, null, 2)}\n`,
    );
    console.log(
      `verify-backup: ${basename(bundle)} OK (${refs.length} snapshot ref(s), ${manifestRefs.size} worktree(s), SHA-256 and bundle verified)`,
    );
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}

function newestVerifiedBackup() {
  for (const bundle of backupBundles()) {
    const shaFile = `${bundle.path}.sha256`;
    if (!existsSync(shaFile)) continue;
    const expected = readFileSync(shaFile, "utf8").trim().split(/\s+/)[0].toLowerCase();
    const actual = createHash("sha256").update(readFileSync(bundle.path)).digest("hex");
    if (expected !== actual) continue;
    try {
      git(root, ["bundle", "verify", bundle.path]);
      return bundle;
    } catch {
      // Try the next one.
    }
  }
  return null;
}

function pruneSnapshots() {
  const keepDays = Number(options.keepDays ?? 14);
  if (!Number.isFinite(keepDays) || keepDays < 0) {
    console.error("snapshot: --keep-days must be zero or a positive number.");
    process.exit(1);
  }
  const backup = newestVerifiedBackup();
  if (!backup) {
    console.error("snapshot: no verified backup exists; refusing to prune.");
    console.error("  Run `bun scripts/agents.mjs backup` first.");
    process.exit(1);
  }
  const cutoff = Date.now() - keepDays * 24 * 60 * 60 * 1000;
  const refs = git(root, [
    "for-each-ref",
    "--format=%(refname) %(committerdate:unix)",
    "refs/agents/snapshots",
  ])
    .split(/\r?\n/)
    .filter(Boolean);
  let removed = 0;
  for (const line of refs) {
    const [ref, seconds] = line.split(" ");
    const time = Number(seconds) * 1000;
    if (!Number.isFinite(time) || time >= cutoff) continue;
    if (time >= backup.mtime) continue;
    git(root, ["update-ref", "-d", ref]);
    removed += 1;
  }
  console.log(
    `snapshot: pruned ${removed} snapshot ref(s) older than ${keepDays} day(s); the newest verified backup is ${backup.name}.`,
  );
}

function pruneBundles(keep, copyTo) {
  const bundles = backupBundles();
  if (bundles.length <= keep) {
    console.log(`backup: ${bundles.length} bundle(s); nothing to prune (keep ${keep}).`);
    return;
  }
  const remove = bundles.slice(keep);
  for (const bundle of remove) {
    const manifest = manifestForBundle(bundle.path);
    for (const file of [bundle.path, `${bundle.path}.sha256`, manifest]) {
      if (file && existsSync(file)) rmSync(file, { force: true });
    }
    if (copyTo) {
      const dest = resolve(copyTo);
      for (const file of [
        bundle.name,
        `${bundle.name}.sha256`,
        manifest ? basename(manifest) : null,
      ]) {
        if (!file) continue;
        const copy = join(dest, file);
        if (existsSync(copy)) rmSync(copy, { force: true });
      }
    }
  }
  console.log(`backup: pruned ${remove.length} old bundle(s); kept ${keep}.`);
}

function formatBytes(bytes) {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
  return `${Math.round(bytes / 1024)} KB`;
}

function freeBytes(path) {
  try {
    if (process.platform === "win32") {
      const drive = /^[A-Za-z]:/.exec(resolve(path))?.[0];
      if (!drive) return null;
      const out = execFileSync(
        "powershell.exe",
        ["-NoProfile", "-Command", `(Get-PSDrive -Name '${drive[0]}').Free`],
        { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
      ).trim();
      const value = Number(out);
      return Number.isFinite(value) ? value : null;
    }
    const out = execFileSync("df", ["-k", path], { encoding: "utf8" })
      .trim()
      .split(/\r?\n/)
      .pop();
    const value = Number(out.split(/\s+/)[3]);
    return Number.isFinite(value) ? value * 1024 : null;
  } catch {
    return null;
  }
}

function guardKind(cmd, rest) {
  if (cmd === "reset") {
    return rest.some((arg) => arg === "--hard" || arg === "--merge") ? "tree" : null;
  }
  if (cmd === "clean") {
    const flags = rest.filter((arg) => arg.startsWith("-"));
    const force = flags.some(
      (arg) => arg === "--force" || (/^-[^-]/.test(arg) && arg.includes("f")),
    );
    if (!force) return null;
    const ignored = flags.some(
      (arg) => arg === "-X" || (/^-[^-]/.test(arg) && arg.includes("x")),
    );
    return ignored ? "clean-ignored" : "tree";
  }
  // Any checkout can replace working files: `checkout .`, a path, a branch
  // with -f. A snapshot is cheap and covers all forms.
  if (cmd === "checkout") return "tree";
  if (cmd === "restore") return "tree";
  if (cmd === "stash") {
    return rest[0] === "clear" || rest[0] === "drop" ? "stashes" : null;
  }
  if (cmd === "branch") {
    return rest.some((arg) => arg === "-D" || arg === "--delete") ? "branch" : null;
  }
  if (cmd === "worktree") {
    if (rest[0] !== "remove") return null;
    return rest.some((arg) => arg === "-f" || arg === "--force") ? "worktree" : null;
  }
  // A merge into main needs the main claim. The hook covers a merge commit,
  // but not --no-commit or a fast-forward.
  if (cmd === "merge") {
    return rest.some((arg) => arg === "--abort" || arg === "--continue" || arg === "--quit")
      ? null
      : "merge";
  }
  return null;
}

function saveGuardTree(top) {
  const head = gitOrNull(top, ["rev-parse", "--verify", "HEAD"]) ?? "";
  const branch = gitOrNull(top, ["rev-parse", "--abbrev-ref", "HEAD"]);
  const result = snapshotOne(
    { path: top, head, branch: branch === "HEAD" || !branch ? null : branch },
    false,
  );
  if (!result) throw new Error("the snapshot returned no result");
  console.log(`guard: snapshot saved at ${result.commit.slice(0, 7)}`);
}

function saveGuardStashes(top) {
  const list = git(top, ["stash", "list", "--format=%H"]);
  const hashes = list ? list.split(/\r?\n/).filter(Boolean) : [];
  if (hashes.length === 0) {
    console.log("guard: no stashes to save");
    return;
  }
  const time = stamp();
  hashes.forEach((sha, index) => {
    git(top, ["update-ref", `refs/agents/stashes/${time}/${index}`, sha]);
  });
  console.log(`guard: saved ${hashes.length} stash(es) at refs/agents/stashes/${time}`);
}

function saveGuardBranch(top, rest) {
  const names = rest.filter((arg) => !arg.startsWith("-"));
  let saved = 0;
  for (const name of names) {
    const tip = gitOrNull(top, ["rev-parse", "--verify", `refs/heads/${name}`]);
    if (!tip) continue;
    const ref = `refs/agents/deleted-branches/${slug(name)}/${stamp()}`;
    git(top, ["update-ref", ref, tip]);
    console.log(`guard: saved branch ${name} at ${ref}`);
    saved += 1;
  }
  if (saved === 0) console.log("guard: no matching branch to save; git will report it");
}

function saveGuardWorktree(cwd, rest) {
  const targetArg = rest.slice(1).find((arg) => !arg.startsWith("-"));
  if (!targetArg) {
    console.log("guard: no worktree path; no snapshot");
    return;
  }
  const target = resolve(cwd, targetArg);
  const targetTop = gitOrNull(target, ["rev-parse", "--show-toplevel"]);
  if (!targetTop) {
    console.log(`guard: ${target} is not a git worktree; no snapshot`);
    return;
  }
  const ignored = git(targetTop, ["status", "--ignored", "--porcelain"]);
  const hasIgnored = ignored.split(/\r?\n/).some((line) => line.startsWith("!!"));
  if (hasIgnored && process.env.AGENTS_ALLOW_IGNORED_REMOVE !== "1") {
    console.error(`guard: ${targetTop} has ignored files that snapshots do not include.`);
    console.error("  Remove them first, or set AGENTS_ALLOW_IGNORED_REMOVE=1 to continue.");
    process.exit(1);
  }
  saveGuardTree(targetTop);
  if (hasIgnored) {
    console.warn("guard: ignored files in the target are not in the snapshot.");
  }
  console.log(`guard: worktree ${targetTop} is saved`);
}

function guard() {
  process.env.AGENTS_GUARD_ACTIVE = "1";
  let raw = options.rest[0] === "--" ? options.rest.slice(1) : options.rest;
  // Accept both `guard -- reset --hard` and `guard -- git reset --hard`.
  if (raw[0] === "git") raw = raw.slice(1);
  if (raw.length === 0) {
    console.error("usage: bun scripts/agents.mjs guard -- [git] <command> [args]");
    process.exit(1);
  }
  let cwd = process.cwd();
  let index = 0;
  while (raw[index] === "-C" && raw[index + 1]) {
    cwd = resolve(cwd, raw[index + 1]);
    index += 2;
  }
  const cmd = raw[index];
  const rest = raw.slice(index + 1);
  const run = () => {
    try {
      execFileSync(process.env.AGENTS_REAL_GIT || "git", raw, {
        cwd: process.cwd(),
        stdio: "inherit",
        env: { ...process.env, AGENTS_GUARD_ACTIVE: "1" },
      });
    } catch (error) {
      process.exit(typeof error.status === "number" ? error.status : 1);
    }
  };
  const top = gitOrNull(cwd, ["rev-parse", "--show-toplevel"]);
  if (!top) {
    console.error("guard: not in a git worktree; the command was not guarded.");
    run();
    return;
  }
  const common = gitOrNull(cwd, ["rev-parse", "--path-format=absolute", "--git-common-dir"]);
  if (!common || resolve(common).toLowerCase() !== commonPath().toLowerCase()) {
    console.error("guard: this is not the Iron repository; the command was not guarded.");
    run();
    return;
  }
  const kind = guardKind(cmd, rest);
  if (kind === "clean-ignored" && process.env.AGENTS_ALLOW_IGNORED_CLEAN !== "1") {
    console.error("guard: clean -x/-X removes ignored files, and snapshots do not include them.");
    console.error("  Use `clean -fd` without -x, or set AGENTS_ALLOW_IGNORED_CLEAN=1 to continue.");
    process.exit(1);
  }
  try {
    if (kind === "tree" || kind === "clean-ignored") {
      saveGuardTree(top);
      console.log(`guard: snapshot saved before ${cmd}`);
    } else if (kind === "stashes") {
      saveGuardStashes(top);
    } else if (kind === "branch") {
      saveGuardBranch(top, rest);
    } else if (kind === "worktree") {
      saveGuardWorktree(cwd, rest);
    } else if (kind === "merge") {
      const branch = gitOrNull(cwd, ["rev-parse", "--abbrev-ref", "HEAD"]);
      if (branch === "main") {
        const agent = agentName();
        const claim = readClaim(top);
        if (!claim || claim.agent !== agent || !claimLive(claim)) {
          console.error("guard: a merge into main needs a live claim on main.");
          console.error("  Run `bun scripts/agents.mjs claim` first.");
          process.exit(1);
        }
      }
    }
  } catch (error) {
    console.error("guard: the snapshot failed; the command was NOT run.");
    console.error(String(error.message ?? error));
    process.exit(1);
  }
  run();
}

function posixShellPath(value) {
  if (process.platform !== "win32") return resolve(value);
  const normalized = resolve(value).replaceAll("\\", "/");
  return normalized.replace(/^([A-Za-z]):/, (_, drive) => `/${drive.toLowerCase()}`);
}

function shQuote(value) {
  return `'${String(value).replaceAll("'", "'\\''")}'`;
}

function findRealGit(bin) {
  try {
    if (process.platform === "win32") {
      const lines = execFileSync("where", ["git"], { encoding: "utf8" })
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter(Boolean);
      return (
        lines.find(
          (line) => !resolve(line).toLowerCase().startsWith(resolve(bin).toLowerCase()),
        ) ?? null
      );
    }
    const found = execFileSync("sh", ["-c", "command -v git"], { encoding: "utf8" }).trim();
    if (!found) return null;
    return resolve(found).toLowerCase().startsWith(resolve(bin).toLowerCase()) ? null : found;
  } catch {
    return null;
  }
}

function installGuard() {
  const bin = join(commonPath(), "agents", "bin");
  mkdirSync(bin, { recursive: true });
  const script = join(root, "scripts", "agents.mjs");
  const bun = process.execPath;
  const real = findRealGit(bin);
  const binPosix = posixShellPath(bin);
  const commonPosix = posixShellPath(commonPath());
  const scriptPosix = posixShellPath(script);
  const bunPosix = posixShellPath(bun);
  const fallback = real ? shQuote(posixShellPath(real)) : "''";
  const shim = [
    "#!/usr/bin/env bash",
    "# Installed by scripts/agents.mjs install-guard.",
    `bin=${shQuote(binPosix)}`,
    'if [ "${AGENTS_GUARD_ACTIVE:-}" = "1" ]; then',
    `  real=${fallback}`,
    '  exec "$real" "$@"',
    "fi",
    "# Find git without this folder in PATH.",
    'clean=""',
    "oldifs=$IFS",
    "IFS=:",
    "for p in $PATH; do",
    '  [ "$p" = "$bin" ] && continue',
    '  clean="${clean:+$clean:}$p"',
    "done",
    "IFS=$oldifs",
    `real=$(PATH="$clean" command -v git 2>/dev/null) || real=${fallback}`,
    `[ "$real" = "$bin/git" ] && real=${fallback}`,
    'if [ -z "$real" ]; then echo "guard: git not found" >&2; exit 127; fi',
    'args=("$@")',
    'cwd="$PWD"',
    "i=0",
    'while [ "${args[$i]:-}" = "-C" ] && [ -n "${args[$((i+1))]:-}" ]; do',
    '  cwd="${args[$((i+1))]}"',
    "  i=$((i + 2))",
    "done",
    'cmd="${args[$i]:-}"',
    `common=$("$real" -C "$cwd" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || exec "$real" "$@"`,
    `installed=${shQuote(commonPosix)}`,
    '[ "$(cd "$common" 2>/dev/null && pwd)" = "$(cd "$installed" 2>/dev/null && pwd)" ] || exec "$real" "$@"',
    "guarded=0",
    'case "$cmd" in',
    "  reset)",
    '    for a in "${args[@]}"; do case "$a" in --hard|--merge) guarded=1;; esac; done ;;',
    "  clean)",
    '    for a in "${args[@]}"; do',
    '      case "$a" in',
    "        --force) guarded=1 ;;",
    '        -*) case "$a" in *f*) guarded=1;; esac ;;',
    "      esac",
    "    done ;;",
    "  checkout) guarded=1 ;;",
    "  restore) guarded=1 ;;",
    "  merge) guarded=1 ;;",
    "  stash)",
    '    case "${args[$((i+1))]:-}" in clear|drop) guarded=1;; esac ;;',
    "  branch)",
    '    for a in "${args[@]}"; do case "$a" in -D|--delete) guarded=1;; esac; done ;;',
    "  worktree)",
    '    if [ "${args[$((i+1))]:-}" = "remove" ]; then',
    '      for a in "${args[@]}"; do case "$a" in -f|--force) guarded=1;; esac; done',
    "    fi ;;",
    "esac",
    'if [ "$guarded" = "1" ]; then',
    `  real_exec="$real"; command -v cygpath >/dev/null 2>&1 && real_exec=$(cygpath -w "$real")`,
    `  AGENTS_REAL_GIT="$real_exec" AGENTS_GUARD_ACTIVE=1 exec ${shQuote(bunPosix)} ${shQuote(scriptPosix)} guard -- "$@"`,
    "fi",
    'exec "$real" "$@"',
    "",
  ].join("\n");
  writeFileSync(join(bin, "git"), shim, { mode: 0o755 });
  try {
    chmodSync(join(bin, "git"), 0o755);
  } catch {
    // Windows has no executable bit.
  }
  if (process.platform === "win32" && real) {
    const cmdShim = [
      "@echo off",
      "rem Installed by scripts/agents.mjs install-guard.",
      'if "%AGENTS_GUARD_ACTIVE%"=="1" goto active',
      `set "AGENTS_REAL_GIT=${real}"`,
      'set "AGENTS_GUARD_ACTIVE=1"',
      `"${bun}" "${script}" guard -- %*`,
      "exit /b %errorlevel%",
      ":active",
      `"${real}" %*`,
      "exit /b %errorlevel%",
      "",
    ].join("\r\n");
    writeFileSync(join(bin, "git.cmd"), cmdShim);
  }
  console.log(`install-guard: shims in ${bin}`);
  console.log("  Activate in this shell: . scripts/guard-activate.sh");
  console.log("  Or run one command: bun scripts/agents.mjs guard -- git reset --hard");
  if (!real) console.warn("install-guard: warning: real git not found for the CMD shim.");
}

function installHooks() {
  const missing = [".githooks/pre-push", ".githooks/pre-rebase", ".githooks/pre-merge-commit"].filter(
    (file) => !existsSync(join(root, file)),
  );
  if (missing.length > 0) {
    console.error(`install-hooks: missing ${missing.join(", ")}`);
    process.exit(1);
  }
  const hooksDir = join(commonPath(), "hooks");
  mkdirSync(hooksDir, { recursive: true });
  const marker = "# installed by scripts/agents.mjs";
  for (const name of ["pre-push", "pre-rebase", "pre-merge-commit"]) {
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
  console.log("  pre-merge-commit needs a live claim on main");
}

function writeHeartbeat(intervalMinutes, startedAt, state) {
  const file = heartbeatFile();
  mkdirSync(dirname(file), { recursive: true });
  const data = {
    updated: new Date().toISOString(),
    started: startedAt,
    pid: process.pid,
    intervalMinutes,
    worktrees: worktrees().map((item) => ({
      path: item.path,
      lastOk: state.get(item.path)?.lastOk ?? null,
      lastError: state.get(item.path)?.lastError ?? null,
      errorAt: state.get(item.path)?.errorAt ?? null,
    })),
  };
  const temp = `${file}.${process.pid}.tmp`;
  writeFileSync(temp, `${JSON.stringify(data, null, 2)}\n`);
  renameSync(temp, file);
}

function watch() {
  const minutes = Number(options.minutes ?? 10);
  if (!Number.isFinite(minutes) || minutes <= 0) {
    console.error("watch: --minutes must be a positive number.");
    process.exit(1);
  }
  const settleSeconds = Number(process.env.AGENTS_WATCH_SETTLE_SECONDS ?? 30);
  const pollSeconds = Number(process.env.AGENTS_WATCH_POLL_SECONDS ?? 10);
  if (
    !Number.isFinite(settleSeconds) ||
    settleSeconds < 0 ||
    !Number.isFinite(pollSeconds) ||
    pollSeconds <= 0
  ) {
    console.error("watch: the settle and poll seconds must be positive numbers.");
    process.exit(1);
  }
  // One watch is enough. A second loop duplicates snapshots and can hide a
  // failing first loop behind a fresh heartbeat.
  try {
    const existing = JSON.parse(readFileSync(heartbeatFile(), "utf8"));
    if (Number.isInteger(existing.pid) && existing.pid !== process.pid) {
      try {
        process.kill(existing.pid, 0);
        console.error(`watch: another watch is already running (pid ${existing.pid}).`);
        console.error("  Stop it first, or run `bun scripts/agents.mjs install-watch` to replace it.");
        process.exit(1);
      } catch (error) {
        if (error.code !== "ESRCH") {
          console.error(`watch: another watch may be running (pid ${existing.pid}).`);
          process.exit(1);
        }
      }
    }
  } catch {
    // No heartbeat, or it is unreadable. Start.
  }
  let stopping = false;
  let inTick = false;
  const startedAt = new Date().toISOString();
  const state = new Map();
  const pending = new Map();
  const clearHeartbeat = () => {
    try {
      rmSync(heartbeatFile(), { force: true });
    } catch {
      // The file may already be gone.
    }
  };
  const stop = () => {
    stopping = true;
    if (!inTick) {
      clearHeartbeat();
      process.exit(0);
    }
  };
  const beat = () => {
    try {
      writeHeartbeat(minutes, startedAt, state);
    } catch (error) {
      console.error(`watch: cannot write the heartbeat: ${String(error.message ?? error)}`);
    }
  };
  const finishStop = () => {
    if (stopping) {
      clearHeartbeat();
      process.exit(0);
    }
  };
  // Do not exit in the handler: a git call may be running. Finish it, then
  // leave after the tick so the last snapshot is complete.
  process.on("SIGINT", stop);
  process.on("SIGTERM", stop);
  const saveTarget = (target) => {
    try {
      const result = snapshotOne(target, false);
      if (!result) throw new Error("no commit to snapshot");
      state.set(target.path, {
        lastOk: new Date().toISOString(),
        lastError: null,
        errorAt: null,
      });
    } catch (error) {
      const previous = state.get(target.path) ?? {};
      state.set(target.path, {
        ...previous,
        lastError: String(error.message ?? error),
        errorAt: new Date().toISOString(),
      });
      console.error(`watch: snapshot failed for ${target.path}: ${String(error.message ?? error)}`);
    }
    beat();
  };
  const tick = () => {
    inTick = true;
    try {
      for (const target of worktrees()) {
        if (stopping) break;
        const current = pending.get(target.path);
        if (current?.timer) clearTimeout(current.timer);
        pending.delete(target.path);
        saveTarget(target);
      }
      beat();
    } finally {
      inTick = false;
    }
    finishStop();
  };
  const fingerprint = (path) => gitOrNull(path, ["status", "--porcelain"]) ?? "";
  const schedule = (target, fp) => {
    const current = pending.get(target.path);
    if (current?.fingerprint === fp) return;
    if (current?.timer) clearTimeout(current.timer);
    const timer = setTimeout(() => {
      pending.delete(target.path);
      if (stopping) return;
      const now = fingerprint(target.path);
      if (!now) return;
      if (now !== fp) {
        schedule(target, now);
        return;
      }
      inTick = true;
      try {
        saveTarget(target);
      } finally {
        inTick = false;
      }
      finishStop();
    }, settleSeconds * 1000);
    pending.set(target.path, { fingerprint: fp, timer });
  };
  const poll = () => {
    for (const target of worktrees()) {
      if (stopping) break;
      const fp = fingerprint(target.path);
      if (fp) {
        schedule(target, fp);
      } else {
        const current = pending.get(target.path);
        if (current?.timer) clearTimeout(current.timer);
        pending.delete(target.path);
      }
    }
  };
  console.log(
    `agents: snapshotting every ${minutes} minute(s), and ${settleSeconds}s after a change; press Ctrl+C to stop.`,
  );
  beat();
  tick();
  if (stopping) process.exit(0);
  setInterval(tick, minutes * 60 * 1000);
  setInterval(poll, pollSeconds * 1000);
  poll();
}

const LOGIN_TASK = "IronRuby agents watch";

function loginTaskState() {
  try {
    const script = [
      `$t = Get-ScheduledTask -TaskName ${psQuote(LOGIN_TASK)} -ErrorAction Stop`,
      "$a = $t.Actions | Select-Object -First 1",
      "$g = $t.Triggers | Select-Object -First 1",
      "[pscustomobject]@{ state = \"$($t.State)\"; enabled = $t.Settings.Enabled; idleStop = $t.Settings.IdleSettings.StopOnIdleEnd; execute = \"$($a.Execute)\"; arguments = \"$($a.Arguments)\"; trigger = \"$($g.CimClass.CimClassName)\" } | ConvertTo-Json -Compress",
    ].join("; ");
    const out = execFileSync(
      "powershell.exe",
      ["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script],
      { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
    ).trim();
    return JSON.parse(out);
  } catch {
    return null;
  }
}

function stopProcess(pid) {
  try {
    process.kill(pid);
  } catch {
    return;
  }
  const until = Date.now() + 2500;
  const pause = () => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 100);
  while (Date.now() < until) {
    try {
      process.kill(pid, 0);
    } catch {
      return;
    }
    pause();
  }
  try {
    process.kill(pid, "SIGKILL");
  } catch {
    // The process is gone.
  }
  pause();
}

function psQuote(text) {
  return `'${String(text).replaceAll("'", "''")}'`;
}

function watchLogTail() {
  const log = join(commonPath(), "agents", "watch.log");
  if (!existsSync(log)) return [];
  const raw = readFileSync(log);
  // PowerShell 5 redirects to UTF-16LE; older logs must stay readable.
  const utf16 = (raw[0] === 0xff && raw[1] === 0xfe) || (raw.length > 1 && raw[1] === 0);
  const text = utf16 ? raw.toString("utf16le") : raw.toString("utf8");
  return text
    .replace(/^\uFEFF/, "")
    .trim()
    .split(/\r?\n/)
    .filter(Boolean)
    .slice(-3);
}

function installWatch() {
  if (process.platform !== "win32") {
    console.error("install-watch: this command uses Windows Task Scheduler.");
    console.error("  On macOS or Linux, add `bun scripts/agents.mjs watch` to your login script.");
    process.exit(1);
  }
  if (options.remove) {
    const before = loginTaskState();
    if (!before) {
      console.log(`install-watch: "${LOGIN_TASK}" is not installed.`);
      return;
    }
    const wasRunning = String(before.state).toLowerCase() === "running";
    try {
      execFileSync(
        "powershell.exe",
        [
          "-NoProfile",
          "-ExecutionPolicy",
          "Bypass",
          "-Command",
          `Stop-ScheduledTask -TaskName '${LOGIN_TASK}' -ErrorAction SilentlyContinue; Unregister-ScheduledTask -TaskName '${LOGIN_TASK}' -Confirm:$false -ErrorAction Stop`,
        ],
        { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
      );
      if (wasRunning) {
        try {
          const previous = JSON.parse(readFileSync(heartbeatFile(), "utf8"));
          if (Number.isInteger(previous.pid)) stopProcess(previous.pid);
        } catch {
          // The watch already stopped.
        }
      }
      console.log(
        `install-watch: removed "${LOGIN_TASK}"` +
          (wasRunning ? " and stopped the watch it started." : "."),
      );
    } catch (error) {
      console.error(`install-watch: could not remove "${LOGIN_TASK}".`);
      console.error(String(error.stderr ?? error.message).trim());
      process.exit(1);
    }
    return;
  }
  const dir = join(commonPath(), "agents");
  mkdirSync(dir, { recursive: true });
  const launcher = join(dir, "watch-at-login.ps1");
  const log = join(dir, "watch.log");
  const taskScript = join(dir, "watch-task.ps1");
  const script = join(root, "scripts", "agents.mjs");
  const launcherText = [
    "# Generated by scripts/agents.mjs install-watch. Run install-watch again after you move the repo.",
    "$ErrorActionPreference = 'Continue'",
    `Set-Location -LiteralPath ${psQuote(root)}`,
    `& ${psQuote(process.execPath)} ${psQuote(script)} watch *>> ${psQuote(log)}`,
    "",
  ].join("\r\n");
  writeFileSync(launcher, launcherText);
  const userName = process.env.USERDOMAIN
    ? `${process.env.USERDOMAIN}\\${process.env.USERNAME}`
    : process.env.USERNAME || "";
  const taskText = [
    "$ErrorActionPreference = 'Stop'",
    `$task = ${psQuote(LOGIN_TASK)}`,
    `$action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument ${psQuote(`-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File "${launcher}"`)}`,
    `$trigger = New-ScheduledTaskTrigger -AtLogOn -User ${psQuote(userName)}`,
    "$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Hours 0) -MultipleInstances IgnoreNew",
    "$settings.IdleSettings.StopOnIdleEnd = $false",
    "Stop-ScheduledTask -TaskName $task -ErrorAction SilentlyContinue",
    "Register-ScheduledTask -TaskName $task -Action $action -Trigger $trigger -Settings $settings -Description 'Starts the Iron agent watch loop at login.' -Force | Out-Null",
    "Start-ScheduledTask -TaskName $task",
    "Write-Output 'TASK_OK'",
    "",
  ].join("\r\n");
  writeFileSync(taskScript, taskText);
  // Stop the previous watch, then start the task now so the heartbeat is fresh.
  try {
    const previous = JSON.parse(readFileSync(heartbeatFile(), "utf8"));
    if (Number.isInteger(previous.pid)) stopProcess(previous.pid);
  } catch {
    // No previous heartbeat, or the process is already gone.
  }
  try {
    execFileSync(
      "powershell.exe",
      ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", taskScript],
      { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
    );
  } catch (error) {
    console.error("install-watch: could not install or start the login task.");
    console.error(String(error.stderr ?? error.stdout ?? error.message).trim());
    console.error(`  Task script: ${taskScript}`);
    process.exit(1);
  }
  console.log(`install-watch: "${LOGIN_TASK}" starts watch at login.`);
  console.log("install-watch: watch started now.");
  console.log(`  launcher: ${launcher}`);
  console.log(`  log:      ${log}`);
}

function doctor() {
  const problems = [];
  let warned = false;
  const ok = (text) => console.log(`OK   ${text}`);
  const fail = (text, hint = []) => {
    problems.push(text);
    console.error(`FAIL ${text}`);
    for (const line of hint) console.error(`     ${line}`);
  };
  const maxBackupHours =
    options.maxBackupHours === undefined ? 24 : Number(options.maxBackupHours);
  if (!Number.isFinite(maxBackupHours) || maxBackupHours <= 0) {
    console.error("doctor: --max-backup-hours must be a positive number.");
    process.exit(1);
  }
  const maxWatchAge =
    options.maxWatchAge === undefined ? null : Number(options.maxWatchAge);
  if (maxWatchAge !== null && (!Number.isFinite(maxWatchAge) || maxWatchAge <= 0)) {
    console.error("doctor: --max-watch-age must be a positive number of minutes.");
    process.exit(1);
  }
  const common = commonPath();
  const logHint = watchLogTail();

  const marker = "# installed by scripts/agents.mjs";
  const hookProblems = [];
  for (const name of ["pre-push", "pre-rebase", "pre-merge-commit"]) {
    const source = join(root, ".githooks", name);
    const wrapper = join(common, "hooks", name);
    if (!existsSync(source)) hookProblems.push(`missing ${source}`);
    else if (!existsSync(wrapper)) hookProblems.push(`missing ${wrapper}`);
    else if (!readFileSync(wrapper, "utf8").includes(marker)) {
      hookProblems.push(`${wrapper} was not written by install-hooks`);
    } else if (process.platform !== "win32" && (statSync(wrapper).mode & 0o111) === 0) {
      hookProblems.push(`${wrapper} is not executable`);
    }
  }
  if (hookProblems.length > 0) {
    fail("shared hooks are not ready", [
      ...hookProblems,
      "Run `bun scripts/agents.mjs install-hooks`.",
    ]);
  } else {
    ok("shared hooks are installed");
  }

  const guardShim = join(common, "agents", "bin", "git");
  if (
    !existsSync(guardShim) ||
    (process.platform !== "win32" && (statSync(guardShim).mode & 0o111) === 0)
  ) {
    fail("the destructive-command guard is not installed", [
      "Run `bun scripts/agents.mjs install-guard`.",
    ]);
  } else {
    ok("the destructive-command guard is installed");
    let active = false;
    try {
      const found = execFileSync("sh", ["-c", "command -v git"], {
        cwd: root,
        encoding: "utf8",
        stdio: ["ignore", "pipe", "pipe"],
      }).trim();
      active = found === posixShellPath(guardShim) || found.endsWith("/agents/bin/git");
    } catch {
      active = false;
    }
    if (active) {
      ok("the guard shim is first in PATH");
    } else {
      warned = true;
      console.warn("WARN the guard shim is installed but not first in this shell's PATH.");
      console.warn("     Run: . scripts/guard-activate.sh");
    }
  }

  const hooksPath = gitOrNull(root, ["config", "--get", "core.hooksPath"]);
  if (hooksPath) {
    fail(`core.hooksPath is set to ${hooksPath}; git skips the shared hooks`, [
      "Run `bun scripts/agents.mjs install-hooks`.",
    ]);
  } else {
    ok("core.hooksPath is unset");
  }

  const hbFile = heartbeatFile();
  let heartbeatOk = false;
  if (!existsSync(hbFile)) {
    fail("watch is not running: no heartbeat", [
      ...logHint,
      "Run `bun scripts/agents.mjs install-watch` for a login task,",
      "or `bun scripts/agents.mjs watch` in a second terminal.",
    ]);
  } else {
    try {
      const hb = JSON.parse(readFileSync(hbFile, "utf8"));
      const updated = Date.parse(hb.updated);
      const age = Date.now() - updated;
      const interval = Number(hb.intervalMinutes) || 10;
      const limitMinutes = maxWatchAge === null ? Math.max(interval * 3, 2) : maxWatchAge;
      const limit = limitMinutes * 60 * 1000;
      let alive = true;
      if (Number.isInteger(hb.pid)) {
        try {
          process.kill(hb.pid, 0);
        } catch (error) {
          if (error.code === "ESRCH") alive = false;
        }
      }
      if (!Number.isFinite(updated)) {
        fail("watch heartbeat is unreadable", logHint);
      } else if (!alive) {
        fail(`watch process ${hb.pid} is not running; the heartbeat is stale`, logHint);
      } else if (age > limit) {
        fail(`watch heartbeat is ${ageText(age)} old; the limit is ${ageText(limit)}`, [
          ...logHint,
          "Check the login task, or run `bun scripts/agents.mjs watch`.",
        ]);
      } else {
        ok(`watch is running (heartbeat ${ageText(age)} old, pid ${hb.pid})`);
        heartbeatOk = true;
      }

      const entries = Array.isArray(hb.worktrees) ? hb.worktrees : [];
      if (entries.length === 0) {
        fail("watch heartbeat has no worktree records", [
          "Restart watch: `bun scripts/agents.mjs install-watch`.",
        ]);
      } else if (!entries.every((entry) => entry && typeof entry === "object")) {
        fail("watch heartbeat is from an older watch", [
          "Restart watch: `bun scripts/agents.mjs install-watch`.",
        ]);
      } else {
        const startedAt = Date.parse(hb.started);
        const startupGrace =
          Number.isFinite(startedAt) && Date.now() - startedAt < 2 * 60 * 1000;
        const notSaved = [];
        const errors = [];
        let pending = false;
        for (const entry of entries) {
          const path = entry.path ?? "(unknown worktree)";
          if (!entry.lastOk) {
            if (startupGrace && !entry.errorAt) pending = true;
            else notSaved.push(`${path}: no successful snapshot yet`);
          } else {
            const savedAt = Date.parse(entry.lastOk);
            if (!Number.isFinite(savedAt)) {
              notSaved.push(`${path}: unreadable save time`);
            } else if (Date.now() - savedAt > limit) {
              notSaved.push(`${path}: last saved ${ageText(Date.now() - savedAt)} ago`);
            }
          }
          if (entry.errorAt) {
            const errorAt = Date.parse(entry.errorAt);
            const lastOk = Date.parse(entry.lastOk ?? "");
            if (!Number.isFinite(errorAt) || !Number.isFinite(lastOk) || errorAt > lastOk) {
              errors.push(`${path}: ${entry.lastError ?? "snapshot failed"}`);
            }
          }
        }
        if (notSaved.length > 0 || errors.length > 0) {
          fail("watch is not saving every worktree", [
            ...notSaved,
            ...errors,
            "Check `.git/agents/watch.log`, or run `bun scripts/agents.mjs install-watch`.",
          ]);
        } else if (pending) {
          if (heartbeatOk) ok("watch is taking its first snapshot");
        } else if (heartbeatOk) {
          ok(`all ${entries.length} worktree(s) have a recent snapshot`);
        }
      }
    } catch (error) {
      fail(`watch heartbeat is unreadable: ${String(error.message ?? error)}`, logHint);
    }
  }

  if (process.platform === "win32") {
    const task = loginTaskState();
    const launcher = join(commonPath(), "agents", "watch-at-login.ps1");
    if (!task) {
      fail("the login task is missing or unreadable", [
        "Run `bun scripts/agents.mjs install-watch`.",
      ]);
    } else {
      const issues = [];
      if (task.enabled === false || String(task.state).toLowerCase() === "disabled") {
        issues.push("the task is disabled");
      }
      if (!String(task.execute).toLowerCase().includes("powershell")) {
        issues.push("the task does not start PowerShell");
      }
      if (!String(task.arguments).includes("watch-at-login.ps1")) {
        issues.push("the task does not run watch-at-login.ps1");
      }
      if (!String(task.trigger).toLowerCase().includes("logon")) {
        issues.push("the task has no logon trigger");
      }
      if (task.idleStop === true) {
        issues.push("the task stops when the computer is idle");
      }
      if (!existsSync(launcher)) issues.push(`missing ${launcher}`);
      if (issues.length > 0) {
        fail("the login task is not ready", [
          ...issues,
          "Run `bun scripts/agents.mjs install-watch`.",
        ]);
      } else {
        ok(`login task is installed and enabled (${task.state})`);
      }
    }
  }

  const bundles = backupBundles();
  let newest = null;
  let localSha = null;
  if (bundles.length === 0) {
    fail("there is no backup bundle", [
      "Run `bun scripts/agents.mjs backup --copy-to D:/ironruby-agent-backups`.",
    ]);
  } else {
    newest = bundles[0];
    const age = Date.now() - newest.mtime;
    if (age > maxBackupHours * 60 * 60 * 1000) {
      fail(`the last backup is ${ageText(age)} old; the limit is ${maxBackupHours} h`, [
        "Run `bun scripts/agents.mjs backup`.",
      ]);
    } else {
      ok(`the last backup is ${ageText(age)} old (${newest.name})`);
    }
    localSha = createHash("sha256").update(readFileSync(newest.path)).digest("hex");
    const shaFile = `${newest.path}.sha256`;
    if (!existsSync(shaFile)) {
      fail(`the SHA-256 file is missing for ${newest.name}`, [
        "Run `bun scripts/agents.mjs backup` to make a new bundle.",
      ]);
    } else {
      const expected = readFileSync(shaFile, "utf8").trim().split(/\s+/)[0].toLowerCase();
      if (expected !== localSha) {
        fail(`the bundle SHA-256 does not match (${localSha.slice(0, 16)}...)`, [
          "Do not trust this bundle. Run `bun scripts/agents.mjs backup`.",
        ]);
      } else {
        try {
          git(root, ["bundle", "verify", newest.path]);
          ok("the bundle SHA-256 matches and the bundle verifies");
        } catch (error) {
          const first = String(error.stderr ?? error.message).trim().split(/\r?\n/)[0];
          fail("the bundle does not verify", [first]);
        }
      }
    }
  }

  const copyTo = backupCopyDestination();
  if (!copyTo) {
    fail("the off-disk copy is not configured", [
      "Run `bun scripts/agents.mjs backup --copy-to D:/ironruby-agent-backups` once.",
    ]);
  } else if (newest) {
    const copy = join(resolve(copyTo), newest.name);
    if (!existsSync(copy)) {
      fail(`the off-disk copy is missing: ${copy}`, ["Run `bun scripts/agents.mjs backup`."]);
    } else {
      const copySha = createHash("sha256").update(readFileSync(copy)).digest("hex");
      if (copySha !== localSha) {
        fail(`the off-disk copy SHA-256 does not match (${copySha.slice(0, 16)}...)`, [
          "Run `bun scripts/agents.mjs backup` again.",
        ]);
      } else if (sameDisk(root, copyTo)) {
        fail(`the off-disk copy is on the same disk (${copyTo})`, [
          "Choose a folder on another drive.",
        ]);
      } else {
        ok(`the off-disk copy is verified (${copyTo})`);
      }
    }
  }

  const verifyFile = join(defaultBackupDir(), "last-verify.json");
  if (!existsSync(verifyFile)) {
    fail("no restore drill has run", ["Run `bun scripts/agents.mjs verify-backup`."]);
  } else {
    try {
      const drill = JSON.parse(readFileSync(verifyFile, "utf8"));
      const at = Date.parse(drill.at ?? "");
      const age = Date.now() - at;
      if (!Number.isFinite(at)) {
        fail("the restore drill record is unreadable", ["Run `bun scripts/agents.mjs verify-backup`."]);
      } else if (age > 7 * 24 * 60 * 60 * 1000) {
        fail(`the last restore drill is ${ageText(age)} old; the limit is 7 days`, [
          "Run `bun scripts/agents.mjs verify-backup`.",
        ]);
      } else {
        ok(`the last restore drill is ${ageText(age)} old (${drill.bundle})`);
      }
    } catch (error) {
      fail(`the restore drill record is unreadable: ${String(error.message ?? error)}`);
    }
  }

  const freeTargets = [["backup", defaultBackupDir()]];
  if (copyTo) freeTargets.push(["off-disk copy", resolve(copyTo)]);
  for (const [label, path] of freeTargets) {
    const free = freeBytes(path);
    if (free === null) continue;
    if (free < 1024 ** 3) {
      fail(`the ${label} disk has only ${formatBytes(free)} free`, [
        "Free space on that disk, or move the backups.",
      ]);
    } else {
      ok(`the ${label} disk has ${formatBytes(free)} free`);
    }
  }

  console.log("");
  if (problems.length > 0) {
    console.error(`agents doctor: ${problems.length} fault(s). The system is not fully safe.`);
    process.exit(1);
  }
  console.log(`agents doctor: all checks passed${warned ? " (with a warning)" : ""}.`);
}

function usage() {
  console.log(`usage: bun scripts/agents.mjs <command>

  status                 list every worktree, its dirty files and unpushed work
  check                  fail on uncommitted files or another agent's live claim
  overlap                list changed paths and mark paths in two or more worktrees
  claim [--worktree PATH] [--agent NAME] [--minutes N]
                         take or refresh a worktree claim; main needs one to merge or push
  release [--worktree PATH]
                         drop your claim
  doctor                 check hooks, watch, backup, free space and the off-disk copy
  guard -- [git] <args>  snapshot, then run a destructive git command (merge on main needs a claim)
  snapshot [--all] [--prune --keep-days N]
                         save this worktree (or all), or prune old snapshots
  watch [--minutes N]    snapshot every worktree every N minutes and 30s after a change
  backup [--out DIR] [--copy-to DIR] [--keep N] [--push] [--remote NAME]
                         snapshot all, bundle every ref, verify, write a manifest
  verify-backup [--bundle PATH]
                         clone a bundle and check its snapshot refs
  list                   show saved snapshots and bundles
  restore <ref> [dir]    check a snapshot out in a new detached worktree
  install-hooks          install shared hooks in .git/hooks that call .githooks (once per clone)
  install-guard          install the guarded git shim (once per clone)
  install-watch [--remove]
                         start watch at login (Windows scheduled task)`);
}

switch (command) {
  case "status":
    options.json ? printJson() : printStatus();
    break;
  case "check":
    check();
    break;
  case "overlap":
    overlap();
    break;
  case "claim":
    claim();
    break;
  case "release":
    releaseClaim();
    break;
  case "doctor":
    doctor();
    break;
  case "guard":
    guard();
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
  case "verify-backup":
    try {
      verifyBackup(options.bundle);
    } catch (error) {
      console.error(`verify-backup: ${String(error.message ?? error)}`);
      process.exit(1);
    }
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
  case "install-guard":
    installGuard();
    break;
  case "install-watch":
    installWatch();
    break;
  default:
    usage();
    process.exit(command === "help" || command === "--help" ? 0 : 1);
}
