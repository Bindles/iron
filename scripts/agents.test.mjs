import { describe, expect, test } from "bun:test";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import {
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const source = resolve(import.meta.dir, "agents.mjs");
const sourceRepo = resolve(import.meta.dir, "..");

function git(cwd, args, env = {}) {
  return execFileSync("git", args, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    env: { ...process.env, ...env },
  }).trim();
}

function gitResult(cwd, args, env = {}) {
  const result = spawnSync("git", args, {
    cwd,
    encoding: "utf8",
    env: { ...process.env, ...env },
  });
  return {
    status: result.status,
    stdout: result.stdout ?? "",
    stderr: result.stderr ?? "",
  };
}

function makeRepo() {
  const dir = mkdtempSync(join(tmpdir(), "agents-test-"));
  const repo = join(dir, "repo");
  mkdirSync(join(repo, "scripts"), { recursive: true });
  copyFileSync(source, join(repo, "scripts", "agents.mjs"));
  cpSync(join(sourceRepo, ".githooks"), join(repo, ".githooks"), { recursive: true });
  git(repo, ["init", "-b", "main"]);
  git(repo, ["config", "user.email", "test@example.com"]);
  git(repo, ["config", "user.name", "Test"]);
  git(repo, ["config", "core.autocrlf", "false"]);
  writeFileSync(join(repo, "README.md"), "one\n");
  writeFileSync(join(repo, "AGENTS.md"), "rules\n");
  git(repo, ["add", "."]);
  git(repo, ["commit", "-m", "init"]);
  return { dir, repo };
}

function run(repo, args, env = {}) {
  const result = spawnSync(process.execPath, [join(repo, "scripts", "agents.mjs"), ...args], {
    cwd: repo,
    encoding: "utf8",
    env: {
      ...process.env,
      AGENTS_BACKUP_DIR: join(dirname(repo), "backups"),
      AGENTS_BACKUP_COPY: "",
      ...env,
    },
  });
  return {
    status: result.status,
    stdout: result.stdout ?? "",
    stderr: result.stderr ?? "",
  };
}

function runAt(cwd, repo, args, env = {}) {
  const result = spawnSync(process.execPath, [join(repo, "scripts", "agents.mjs"), ...args], {
    cwd,
    encoding: "utf8",
    env: {
      ...process.env,
      AGENTS_BACKUP_DIR: join(dirname(repo), "backups"),
      AGENTS_BACKUP_COPY: "",
      ...env,
    },
  });
  return {
    status: result.status,
    stdout: result.stdout ?? "",
    stderr: result.stderr ?? "",
  };
}

function snapshotRefs(repo) {
  const text = git(repo, ["for-each-ref", "--format=%(refname)", "refs/agents/snapshots"]);
  return text ? text.split(/\r?\n/).filter(Boolean) : [];
}

function heartbeat(repo) {
  return join(repo, ".git", "agents", "watch.json");
}

function startWatch(repo) {
  const child = spawn(
    process.execPath,
    [join(repo, "scripts", "agents.mjs"), "watch", "--minutes", "1"],
    {
      cwd: repo,
      env: {
        ...process.env,
        AGENTS_BACKUP_DIR: join(dirname(repo), "backups"),
        AGENTS_BACKUP_COPY: "",
        AGENTS_WATCH_SETTLE_SECONDS: "1",
        AGENTS_WATCH_POLL_SECONDS: "1",
      },
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  child.stdout.resume();
  child.stderr.resume();
  return child;
}

async function waitFor(check, timeout = 8000) {
  const until = Date.now() + timeout;
  while (Date.now() < until) {
    if (check()) return true;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  return false;
}

async function stopWatch(child) {
  if (child.exitCode !== null) return child.exitCode;
  child.kill("SIGTERM");
  return await new Promise((resolve) => {
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      resolve(null);
    }, 10000);
    child.on("exit", (code) => {
      clearTimeout(timer);
      resolve(code);
    });
  });
}

function cleanup(dir) {
  rmSync(dir, { recursive: true, force: true });
}

describe("agent safety", () => {
  test("snapshot saves tracked and untracked files, and restore checks them out", () => {
    const { dir, repo } = makeRepo();
    try {
      writeFileSync(join(repo, "README.md"), "two\n");
      writeFileSync(join(repo, "note.txt"), "note\n");
      const snap = run(repo, ["snapshot"]);
      expect(snap.status).toBe(0);
      const ref = git(repo, ["for-each-ref", "--format=%(refname)", "refs/agents/latest"])
        .split(/\r?\n/)[0];
      expect(ref).toContain("refs/agents/latest/");
      const restore = join(dir, "restore");
      const result = run(repo, ["restore", ref, restore]);
      expect(result.status).toBe(0);
      expect(readFileSync(join(restore, "README.md"), "utf8")).toBe("two\n");
      expect(readFileSync(join(restore, "note.txt"), "utf8")).toBe("note\n");
    } finally {
      cleanup(dir);
    }
  }, 30000);

  test("snapshot rejects a worktree path that is not in the repository", () => {
    const { dir, repo } = makeRepo();
    try {
      const result = run(repo, ["snapshot", "--worktree", join(dir, "missing")]);
      expect(result.status).toBe(1);
      expect(result.stderr).toContain("not a git worktree");
    } finally {
      cleanup(dir);
    }
  }, 30000);

  test("backup writes no bundle when a worktree cannot be snapshotted", () => {
    const { dir, repo } = makeRepo();
    try {
      const broken = join(dir, "broken");
      git(repo, ["worktree", "add", "--detach", broken, "HEAD"]);
      rmSync(join(broken, ".git"), { force: true });
      const result = run(repo, ["backup"]);
      expect(result.status).toBe(1);
      expect(result.stderr).toContain("no bundle was written");
      const backups = join(dir, "backups");
      const bundles = existsSync(backups)
        ? readdirSync(backups).filter((name) => name.endsWith(".bundle"))
        : [];
      expect(bundles.length).toBe(0);
    } finally {
      cleanup(dir);
    }
  }, 30000);

  test("hooks block a force push, a branch delete and a merge without a claim", () => {
    const { dir, repo } = makeRepo();
    try {
      const remote = join(dir, "remote.git");
      git(dir, ["init", "--bare", remote]);
      git(repo, ["remote", "add", "origin", remote]);
      expect(run(repo, ["install-hooks"]).status).toBe(0);
      expect(run(repo, ["claim", "--agent", "test"]).status).toBe(0);
      const env = { AGENTS_AGENT: "test" };
      const first = gitResult(repo, ["push", "-u", "origin", "main"], env);
      expect(first.status).toBe(0);

      expect(run(repo, ["release", "--agent", "test"], env).status).toBe(0);
      writeFileSync(join(repo, "README.md"), "two\n");
      git(repo, ["add", "README.md"]);
      git(repo, ["commit", "-m", "two"]);
      const noClaim = gitResult(repo, ["push", "origin", "main"], env);
      expect(noClaim.status).not.toBe(0);
      expect(noClaim.stderr).toContain("needs a live claim");

      expect(run(repo, ["claim", "--agent", "test"], env).status).toBe(0);
      git(repo, ["reset", "--hard", "HEAD~1"]);
      git(repo, ["commit", "--amend", "-m", "init2"]);
      const force = gitResult(repo, ["push", "--force", "origin", "main"], env);
      expect(force.status).not.toBe(0);
      expect(force.stderr).toContain("non-fast-forward");

      const remove = gitResult(repo, ["push", "origin", "--delete", "main"], env);
      expect(remove.status).not.toBe(0);
      expect(remove.stderr).toContain("refused to delete");

      expect(run(repo, ["release", "--agent", "test"], env).status).toBe(0);
      git(repo, ["checkout", "-b", "feature"]);
      writeFileSync(join(repo, "feature.txt"), "feature\n");
      git(repo, ["add", "feature.txt"]);
      git(repo, ["commit", "-m", "feature"]);
      git(repo, ["checkout", "main"]);
      const merge = gitResult(repo, ["merge", "--no-ff", "feature"], env);
      expect(merge.status).not.toBe(0);
      expect(merge.stderr).toContain("needs a live claim");
    } finally {
      cleanup(dir);
    }
  }, 30000);

  test("watch stops cleanly and removes its heartbeat", async () => {
    const { dir, repo } = makeRepo();
    const child = startWatch(repo);
    try {
      const file = heartbeat(repo);
      expect(await waitFor(() => existsSync(file))).toBe(true);
      const code = await stopWatch(child);
      expect(code === 0 || code === null).toBe(true);
      if (process.platform !== "win32") {
        expect(existsSync(file)).toBe(false);
      }
    } finally {
      await stopWatch(child);
      cleanup(dir);
    }
  }, 30000);

  test("watch snapshots a worktree after a file change", async () => {
    const { dir, repo } = makeRepo();
    const child = startWatch(repo);
    try {
      expect(await waitFor(() => existsSync(heartbeat(repo)))).toBe(true);
      const before = snapshotRefs(repo).length;
      writeFileSync(join(repo, "README.md"), "changed\n");
      expect(await waitFor(() => snapshotRefs(repo).length > before)).toBe(true);
    } finally {
      await stopWatch(child);
      cleanup(dir);
    }
  }, 30000);

  test("overlap marks a path changed in two worktrees", () => {
    const { dir, repo } = makeRepo();
    try {
      const other = join(dir, "other");
      git(repo, ["worktree", "add", "-b", "other", other]);
      writeFileSync(join(repo, "README.md"), "main\n");
      writeFileSync(join(other, "README.md"), "other\n");
      const result = run(repo, ["overlap"]);
      expect(result.status).toBe(0);
      expect(result.stdout).toContain("README.md");
      expect(result.stdout).toContain(repo.replaceAll("\\", "/"));
      expect(result.stdout).toContain(other.replaceAll("\\", "/"));
      expect(result.stdout).toContain("Shared changed paths:");
    } finally {
      cleanup(dir);
    }
  }, 30000);

  test("a live claim blocks another agent, and main needs a claim", () => {
    const { dir, repo } = makeRepo();
    try {
      const alice = { AGENTS_AGENT: "alice" };
      const bob = { AGENTS_AGENT: "bob" };
      expect(run(repo, ["check"], alice).status).toBe(1);
      expect(run(repo, ["claim", "--agent", "alice"], alice).status).toBe(0);
      expect(run(repo, ["check"], alice).status).toBe(0);
      expect(run(repo, ["check"], bob).status).toBe(1);
      expect(run(repo, ["claim", "--agent", "bob"], bob).status).toBe(1);
      expect(run(repo, ["claim", "--check", "--agent", "alice"], alice).status).toBe(0);
      expect(run(repo, ["release", "--agent", "alice"], alice).status).toBe(0);
      expect(run(repo, ["check"], alice).status).toBe(1);
    } finally {
      cleanup(dir);
    }
  }, 30000);

  test("a stale claim does not block another agent", () => {
    const { dir, repo } = makeRepo();
    try {
      const other = join(dir, "other");
      git(repo, ["worktree", "add", "-b", "other", other]);
      expect(runAt(other, repo, ["claim", "--agent", "alice"], { AGENTS_AGENT: "alice" }).status).toBe(0);
      const claimsDir = join(repo, ".git", "agents", "claims");
      const file = join(claimsDir, readdirSync(claimsDir)[0]);
      const data = JSON.parse(readFileSync(file, "utf8"));
      data.expires = new Date(Date.now() - 60000).toISOString();
      data.heartbeat = new Date(Date.now() - 31 * 60000).toISOString();
      writeFileSync(file, `${JSON.stringify(data, null, 2)}\n`);
      expect(runAt(other, repo, ["check"], { AGENTS_AGENT: "bob" }).status).toBe(0);
      expect(runAt(other, repo, ["claim", "--agent", "bob"], { AGENTS_AGENT: "bob" }).status).toBe(0);
    } finally {
      cleanup(dir);
    }
  }, 30000);

  test("overlap marks the old path of a rename", () => {
    const { dir, repo } = makeRepo();
    try {
      const other = join(dir, "other");
      git(repo, ["worktree", "add", "-b", "other", other]);
      git(repo, ["mv", "README.md", "GUIDE.md"]);
      writeFileSync(join(other, "README.md"), "other\n");
      const result = run(repo, ["overlap"]);
      expect(result.status).toBe(0);
      expect(result.stdout).toContain("README.md");
      expect(result.stdout).toContain("GUIDE.md");
      expect(result.stdout).toContain("Shared changed paths:");
    } finally {
      cleanup(dir);
    }
  }, 30000);

  test("verify-backup checks a snapshot ref for each worktree", () => {
    const { dir, repo } = makeRepo();
    try {
      const other = join(dir, "other");
      git(repo, ["worktree", "add", "-b", "other", other]);
      writeFileSync(join(other, "note.txt"), "other\n");
      const backup = run(repo, ["backup"]);
      expect(backup.status).toBe(0);
      const manifest = readdirSync(join(dir, "backups")).find((name) => name.endsWith(".md"));
      const text = readFileSync(join(dir, "backups", manifest), "utf8");
      expect(text).toContain("refs/agents/latest/main");
      expect(text).toContain("refs/agents/latest/other");
      const verify = run(repo, ["verify-backup"]);
      expect(verify.status).toBe(0);
      expect(verify.stdout).toContain("2 worktree(s)");
    } finally {
      cleanup(dir);
    }
  }, 60000);

  test("two detached worktrees at one commit keep separate snapshots", () => {
    const { dir, repo } = makeRepo();
    try {
      const one = join(dir, "one");
      const two = join(dir, "two");
      git(repo, ["worktree", "add", "--detach", one, "HEAD"]);
      git(repo, ["worktree", "add", "--detach", two, "HEAD"]);
      writeFileSync(join(one, "one.txt"), "one\n");
      writeFileSync(join(two, "two.txt"), "two\n");
      const backup = run(repo, ["backup"]);
      expect(backup.status).toBe(0);
      const refs = git(repo, ["for-each-ref", "--format=%(refname)", "refs/agents/latest"])
        .split(/\r?\n/)
        .filter((ref) => ref.includes("detached-"));
      expect(refs.length).toBe(2);
      expect(new Set(refs).size).toBe(2);
      expect(run(repo, ["verify-backup"]).status).toBe(0);
    } finally {
      cleanup(dir);
    }
  }, 60000);

  test("backup verifies, copies, keeps the newest bundle and prunes snapshots", () => {
    const { dir, repo } = makeRepo();
    try {
      const copy = join(dir, "copy");
      const first = run(repo, ["backup", "--copy-to", copy]);
      expect(first.status).toBe(0);
      expect(first.stdout).toContain("verify-backup:");
      const copyFiles = readdirSync(copy);
      expect(copyFiles.some((name) => name.endsWith(".bundle"))).toBe(true);
      expect(copyFiles.some((name) => name.endsWith(".bundle.sha256"))).toBe(true);
      expect(copyFiles.some((name) => name.endsWith(".md"))).toBe(true);

      const verify = run(repo, ["verify-backup"]);
      expect(verify.status).toBe(0);
      expect(verify.stdout).toContain("OK");

      const second = run(repo, ["backup", "--keep", "1"]);
      expect(second.status).toBe(0);
      const backups = join(dir, "backups");
      expect(readdirSync(backups).filter((name) => name.endsWith(".bundle")).length).toBe(1);
      expect(readdirSync(copy).filter((name) => name.endsWith(".bundle")).length).toBe(1);

      const prune = run(repo, ["snapshot", "--prune", "--keep-days", "0"]);
      expect(prune.status).toBe(0);
      expect(prune.stdout).toContain("pruned");
      expect(snapshotRefs(repo).length).toBe(0);
    } finally {
      cleanup(dir);
    }
  }, 60000);
});
