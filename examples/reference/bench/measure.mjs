#!/usr/bin/env bun
// Measure the four published numbers for examples/reference:
//   1. clean build        — `cargo build --release` into a fresh target directory
//   2. cold start         — spawn the release binary with a fresh SQLite database,
//                           wait for the first HTTP 200 whose body is the seeded page
//   3. requests per second— keep-alive `GET /` from Bun's HTTP client on loopback
//   4. save-to-screen     — `iron dev --refresh`, real Chromium (Playwright), save a
//                           Rust edit and wait until the new edition text is painted
//
// Run from the repository root:
//   bun examples/reference/bench/measure.mjs --playwright-dir /path/to/dir-with-node_modules
//
// Progress goes to stderr; the raw result object goes to stdout and, with
// `--out FILE`, to that file. `README.md` explains the method and the published
// results live in `bench/results/`.

import { spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import http from "node:http";
import { createRequire } from "node:module";
import net from "node:net";
import os from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const appDir = resolve(__dirname, "..");
const repoRoot = resolve(appDir, "..", "..");
const exeName = process.platform === "win32" ? "reference.exe" : "reference";
const ironExeName = process.platform === "win32" ? "iron.exe" : "iron";
const workspaceTarget = resolve(process.env.CARGO_TARGET_DIR ?? join(repoRoot, "target"));
const HOME_RS = join(appDir, "src", "controllers", "home.rs");
const EDITION_LINE = /pub const EDITION: &str = "[^"]*";/;
const ORIGINAL_MARKER = readFileSync(HOME_RS, "utf8").match(EDITION_LINE)?.[0] ?? null;
const ORIGINAL_EDITION = ORIGINAL_MARKER?.match(/"([^"]*)"/)?.[1] ?? null;
const READY_TITLE = "Write the release notes";

function log(message) {
  process.stderr.write(`[measure] ${message}\n`);
}

function round(value, digits = 1) {
  const factor = 10 ** digits;
  return Math.round(value * factor) / factor;
}

function sleep(ms) {
  return new Promise((resolvePromise) => setTimeout(resolvePromise, ms));
}

function sleepSync(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  if (sorted.length === 0) return null;
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1
    ? sorted[middle]
    : (sorted[middle - 1] + sorted[middle]) / 2;
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: repoRoot,
    encoding: "utf8",
    windowsHide: true,
    ...options,
  });
  return {
    status: result.status,
    stdout: (result.stdout ?? "").trim(),
    stderr: (result.stderr ?? "").trim(),
    error: result.error ? result.error.message : null,
  };
}

function parseArgs(argv) {
  const options = {
    playwrightDir: process.env.PLAYWRIGHT_DIR ?? null,
    out: null,
    binary: null,
    skipCleanBuild: false,
    skipRuntime: false,
    skipSaveToScreen: false,
    skipPrebuild: false,
    keepCleanTarget: false,
    trialsClean: 1,
    trialsCold: 7,
    trialsRps: 3,
    rpsSeconds: 5,
    rpsWarmupSeconds: 2,
    rpsConcurrency: 32,
    trialsSave: 5,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = () => {
      if (i + 1 >= argv.length) throw new Error(`${flag} needs a value`);
      i += 1;
      return argv[i];
    };
    const number = () => {
      const n = Number(value());
      if (!Number.isFinite(n) || n <= 0) throw new Error(`${flag} needs a positive number`);
      return n;
    };
    switch (flag) {
      case "--help":
      case "-h":
        console.log(`Measure the four examples/reference numbers.

Usage: bun examples/reference/bench/measure.mjs [options]

  --playwright-dir DIR     directory holding node_modules/playwright (for save-to-screen)
  --out FILE               write the raw JSON result to FILE
  --binary PATH            use PATH for cold start and requests per second
                           (only with --skip-clean-build)
  --skip-clean-build       reuse --binary instead of building a fresh target directory
  --skip-runtime           skip cold start and requests per second
  --skip-save-to-screen    skip the Chromium save-to-screen measurement
  --skip-prebuild          do not run cargo build -p iron-cli -p reference first
  --keep-clean-target      keep the temporary clean-build target directory
  --trials-clean N         clean builds to run (default 1)
  --trials-cold N          cold-start trials (default 7)
  --trials-rps N           throughput phases (default 3)
  --rps-seconds N          seconds per throughput phase (default 5)
  --rps-warmup-seconds N   warmup seconds before throughput phases (default 2)
  --rps-concurrency N      keep-alive clients (default 32)
  --trials-save N          save-to-screen trials (default 5)`);
        process.exit(0);
        break;
      case "--playwright-dir":
        options.playwrightDir = resolve(value());
        break;
      case "--out":
        options.out = resolve(value());
        break;
      case "--binary":
        options.binary = resolve(value());
        break;
      case "--skip-clean-build":
        options.skipCleanBuild = true;
        break;
      case "--skip-runtime":
        options.skipRuntime = true;
        break;
      case "--skip-save-to-screen":
        options.skipSaveToScreen = true;
        break;
      case "--skip-prebuild":
        options.skipPrebuild = true;
        break;
      case "--keep-clean-target":
        options.keepCleanTarget = true;
        break;
      case "--trials-clean":
        options.trialsClean = Math.floor(number());
        break;
      case "--trials-cold":
        options.trialsCold = Math.floor(number());
        break;
      case "--trials-rps":
        options.trialsRps = Math.floor(number());
        break;
      case "--rps-seconds":
        options.rpsSeconds = number();
        break;
      case "--rps-warmup-seconds":
        options.rpsWarmupSeconds = number();
        break;
      case "--rps-concurrency":
        options.rpsConcurrency = Math.floor(number());
        break;
      case "--trials-save":
        options.trialsSave = Math.floor(number());
        break;
      default:
        throw new Error(`unknown option: ${flag}`);
    }
  }
  if (!options.skipRuntime && options.skipCleanBuild && !options.binary) {
    const fallback = join(workspaceTarget, "release", exeName);
    if (existsSync(fallback)) options.binary = fallback;
  }
  return options;
}

function machineInfo() {
  const cpus = os.cpus();
  return {
    os: `${os.type()} ${os.release()}`,
    version: typeof os.version === "function" ? os.version() : null,
    platform: process.platform,
    arch: process.arch,
    cpu: cpus[0]?.model?.trim() ?? "unknown",
    logical_cores: cpus.length,
    memory_gib: round(os.totalmem() / 1024 ** 3, 1),
  };
}

function toolchainInfo(playwrightDir) {
  const runtime = process.versions.bun
    ? `bun ${process.versions.bun}`
    : `node ${process.version}`;
  let playwright = null;
  if (playwrightDir) {
    try {
      const pkg = JSON.parse(
        readFileSync(join(playwrightDir, "node_modules", "playwright", "package.json"), "utf8"),
      );
      playwright = pkg.version ?? null;
    } catch {
      playwright = null;
    }
  }
  return {
    rustc: run("rustc", ["--version"]).stdout || null,
    cargo: run("cargo", ["--version"]).stdout || null,
    runtime,
    playwright,
  };
}

function gitInfo() {
  const commit = run("git", ["rev-parse", "HEAD"]).stdout || null;
  const branch = run("git", ["rev-parse", "--abbrev-ref", "HEAD"]).stdout || null;
  const status = run("git", ["status", "--porcelain"]).stdout;
  const dirtyFiles = status ? status.split(/\r?\n/).filter(Boolean) : [];
  return { commit, branch, dirty: dirtyFiles.length > 0, dirty_files: dirtyFiles.slice(0, 20) };
}

function freePort() {
  return new Promise((resolvePromise, reject) => {
    const server = net.createServer();
    server.unref();
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => resolvePromise(port));
    });
  });
}

function startChild(binary, args, env, logs) {
  const child = spawn(binary, args, {
    cwd: appDir,
    env,
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
  });
  const record = (chunk) => {
    for (const line of chunk.toString().split(/\r?\n/)) {
      if (!line.trim()) continue;
      logs.push(line);
      if (logs.length > 400) logs.shift();
    }
  };
  child.stdout.on("data", record);
  child.stderr.on("data", record);
  child.on("error", (error) => logs.push(`spawn error: ${error.message}`));
  return child;
}

function killTree(child) {
  if (!child || child.exitCode !== null) return;
  if (process.platform === "win32") {
    spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
    });
  } else {
    try {
      child.kill("SIGKILL");
    } catch {
      // Already gone.
    }
  }
}

function removeDbFiles(dbPath) {
  for (const suffix of ["", "-wal", "-shm", "-journal"]) {
    try {
      rmSync(`${dbPath}${suffix}`, { force: true });
    } catch {
      // Best effort.
    }
  }
}

function httpGet(port, path, options = {}) {
  const { timeoutMs = 2000, agent = false } = options;
  return new Promise((resolvePromise, reject) => {
    const request = http.request(
      {
        host: "127.0.0.1",
        port,
        path,
        method: "GET",
        agent,
        headers: { Connection: agent ? "keep-alive" : "close" },
      },
      (response) => {
        const chunks = [];
        response.on("data", (chunk) => chunks.push(chunk));
        response.on("end", () => {
          resolvePromise({
            status: response.statusCode,
            headers: response.headers,
            body: Buffer.concat(chunks).toString("utf8"),
          });
        });
      },
    );
    request.setTimeout(timeoutMs, () => request.destroy(new Error("request timeout")));
    request.on("error", reject);
    request.end();
  });
}

// ---------------------------------------------------------------------------
// 1. Clean build
// ---------------------------------------------------------------------------

function measureCleanBuild(options) {
  if (options.skipCleanBuild) {
    log("clean build skipped");
    return { result: null, binary: options.binary, cleanup: null, targetDir: null };
  }
  const cleanTarget = mkdtempSync(join(os.tmpdir(), "iron-reference-clean-"));
  log(`clean build: cargo build --release -p reference (fresh target ${cleanTarget})`);
  const env = { ...process.env };
  delete env.CARGO_TARGET_DIR;
  const trials = [];
  for (let trial = 0; trial < options.trialsClean; trial += 1) {
    const targetDir =
      options.trialsClean === 1 ? cleanTarget : join(cleanTarget, `trial-${trial + 1}`);
    const started = performance.now();
    const build = spawnSync(
      "cargo",
      ["build", "--locked", "--release", "-p", "reference", "--target-dir", targetDir],
      {
        cwd: repoRoot,
        env,
        encoding: "utf8",
        windowsHide: true,
        maxBuffer: 64 * 1024 * 1024,
      },
    );
    const seconds = (performance.now() - started) / 1000;
    if (build.status !== 0) {
      const tail = `${build.stdout ?? ""}\n${build.stderr ?? ""}`.trim().split(/\r?\n/).slice(-25).join("\n");
      throw new Error(`clean build failed (exit ${build.status}):\n${tail}`);
    }
    log(`clean build trial ${trial + 1}: ${round(seconds, 2)} s`);
    trials.push(round(seconds, 2));
  }
  const binary = join(
    options.trialsClean === 1 ? cleanTarget : join(cleanTarget, `trial-${options.trialsClean}`),
    "release",
    exeName,
  );
  if (!existsSync(binary)) {
    throw new Error(`clean build did not produce ${binary}`);
  }
  const cleanup = () => {
    if (options.keepCleanTarget) {
      log(`keeping clean target ${cleanTarget}`);
      return;
    }
    try {
      rmSync(cleanTarget, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    } catch (error) {
      log(`could not remove ${cleanTarget}: ${error.message}`);
    }
  };
  return {
    result: {
      seconds: trials[trials.length - 1],
      median_seconds: round(median(trials) ?? 0, 2),
      trials,
      target_dir: "fresh temporary directory per build",
      command: "cargo build --locked --release -p reference",
    },
    binary,
    cleanup,
    targetDir: cleanTarget,
  };
}

// ---------------------------------------------------------------------------
// 2. Cold start
// ---------------------------------------------------------------------------

async function waitForListeningBanner(child, logs, timeoutMs = 5000) {
  const deadline = performance.now() + timeoutMs;
  while (performance.now() < deadline) {
    if (logs.some((line) => line.includes("listening http://"))) return true;
    if (child.exitCode !== null) return false;
    await sleep(1);
  }
  return false;
}

async function measureColdStartTrial(binary, trial, tempRoot) {
  const port = await freePort();
  const dbPath = join(tempRoot, `cold-${trial}.sqlite3`);
  const logs = [];
  const env = {
    ...process.env,
    PORT: String(port),
    HOST: "127.0.0.1",
    IRON_ENV: "production",
    IRON_DATABASE: `sqlite:${dbPath}`,
  };
  const started = performance.now();
  const child = startChild(binary, [], env, logs);
  try {
    // Waiting for the banner avoids connecting to a closed port on Windows,
    // where a refused localhost connect can stall for a second. The banner is
    // printed just before serve(), so the timer still covers the first request.
    await waitForListeningBanner(child, logs);
    const deadline = Date.now() + 60_000;
    let last = "no response";
    while (Date.now() < deadline) {
      if (child.exitCode !== null) {
        throw new Error(
          `server exited early (code ${child.exitCode}): ${logs.slice(-8).join(" | ")}`,
        );
      }
      try {
        const response = await httpGet(port, "/", { timeoutMs: 1000 });
        if (
          response.status === 200 &&
          response.body.includes("Reference notes") &&
          response.body.includes(READY_TITLE)
        ) {
          return round(performance.now() - started, 1);
        }
        last = `HTTP ${response.status}`;
      } catch (error) {
        last = error.message;
      }
      await sleep(1);
    }
    throw new Error(`cold start timed out (${last}): ${logs.slice(-8).join(" | ")}`);
  } finally {
    killTree(child);
    await sleep(150);
    removeDbFiles(dbPath);
  }
}

async function measureColdStart(binary, options, tempRoot) {
  const trials = [];
  for (let trial = 0; trial < options.trialsCold; trial += 1) {
    const ms = await measureColdStartTrial(binary, trial, tempRoot);
    trials.push(ms);
    log(`cold start trial ${trial + 1}/${options.trialsCold}: ${ms} ms`);
  }
  const sorted = [...trials].sort((a, b) => a - b);
  return {
    median_ms: round(median(trials) ?? 0, 1),
    min_ms: round(sorted[0] ?? 0, 1),
    max_ms: round(sorted[sorted.length - 1] ?? 0, 1),
    trials_ms: trials,
    fresh_database_per_trial: true,
    ready_condition: "first HTTP 200 on GET / with seeded notes in the body",
  };
}

// ---------------------------------------------------------------------------
// 3. Requests per second
// ---------------------------------------------------------------------------

async function startRuntimeServer(binary, tempRoot, name) {
  const port = await freePort();
  const dbPath = join(tempRoot, `${name}.sqlite3`);
  const logs = [];
  const env = {
    ...process.env,
    PORT: String(port),
    HOST: "127.0.0.1",
    IRON_ENV: "production",
    IRON_DATABASE: `sqlite:${dbPath}`,
  };
  const child = startChild(binary, [], env, logs);
  const deadline = Date.now() + 60_000;
  let last = "no response";
  try {
    while (Date.now() < deadline) {
      if (child.exitCode !== null) {
        throw new Error(
          `server exited early (code ${child.exitCode}): ${logs.slice(-8).join(" | ")}`,
        );
      }
      try {
        const response = await httpGet(port, "/", { timeoutMs: 1000 });
        if (
          response.status === 200 &&
          response.body.includes("Reference notes") &&
          response.body.includes(READY_TITLE)
        ) {
          return { child, port, logs, dbPath };
        }
        last = `HTTP ${response.status}`;
      } catch (error) {
        last = error.message;
      }
      await sleep(25);
    }
    throw new Error(`server did not become ready (${last}): ${logs.slice(-8).join(" | ")}`);
  } catch (error) {
    killTree(child);
    removeDbFiles(dbPath);
    throw error;
  }
}

async function loadPhase(port, concurrency, durationSeconds) {
  const agent = new http.Agent({
    keepAlive: true,
    maxSockets: concurrency,
    maxFreeSockets: concurrency,
  });
  let requests = 0;
  let errors = 0;
  let bytes = 0;
  const started = performance.now();
  const endAt = started + durationSeconds * 1000;
  const worker = async () => {
    while (performance.now() < endAt) {
      try {
        const response = await httpGet(port, "/", { agent, timeoutMs: 10_000 });
        if (response.status === 200 && response.body.includes("Reference notes")) {
          requests += 1;
          bytes += response.body.length;
        } else {
          errors += 1;
        }
      } catch {
        errors += 1;
      }
    }
  };
  await Promise.all(Array.from({ length: concurrency }, () => worker()));
  const seconds = (performance.now() - started) / 1000;
  agent.destroy();
  return {
    requests,
    errors,
    seconds: round(seconds, 3),
    rps: round(requests / seconds, 1),
    response_bytes_mean: requests > 0 ? Math.round(bytes / requests) : 0,
  };
}

async function measureRps(binary, options, tempRoot) {
  const server = await startRuntimeServer(binary, tempRoot, "rps");
  try {
    if (options.rpsWarmupSeconds > 0) {
      log(
        `requests per second: warmup ${options.rpsWarmupSeconds}s at concurrency ${options.rpsConcurrency}`,
      );
      const warmup = await loadPhase(
        server.port,
        options.rpsConcurrency,
        options.rpsWarmupSeconds,
      );
      if (warmup.errors > 0) {
        throw new Error(`warmup saw ${warmup.errors} request errors`);
      }
      log(`warmup: ${Math.round(warmup.rps)} req/s`);
    }
    const phases = [];
    for (let phase = 0; phase < options.trialsRps; phase += 1) {
      const result = await loadPhase(server.port, options.rpsConcurrency, options.rpsSeconds);
      if (result.errors > 0) {
        throw new Error(`throughput phase ${phase + 1} saw ${result.errors} request errors`);
      }
      phases.push(result);
      log(`requests per second phase ${phase + 1}/${options.trialsRps}: ${result.rps} req/s`);
      if (phase + 1 < options.trialsRps) await sleep(250);
    }
    const rpsValues = phases.map((phase) => phase.rps);
    return {
      median_rps: round(median(rpsValues) ?? 0, 1),
      min_rps: round(Math.min(...rpsValues), 1),
      max_rps: round(Math.max(...rpsValues), 1),
      concurrency: options.rpsConcurrency,
      phase_seconds: options.rpsSeconds,
      warmup_seconds: options.rpsWarmupSeconds,
      keep_alive: true,
      client: "Bun node:http on 127.0.0.1 (same machine)",
      route: "GET /",
      phases,
    };
  } finally {
    killTree(server.child);
    await sleep(200);
    removeDbFiles(server.dbPath);
  }
}

// ---------------------------------------------------------------------------
// 4. Save-to-screen
// ---------------------------------------------------------------------------

async function loadPlaywright(directory) {
  const require = createRequire(resolve(directory, "reference-bench-loader.cjs"));
  let entry;
  try {
    entry = require.resolve("playwright");
  } catch (error) {
    throw new Error(
      `playwright is not installed under ${resolve(directory, "node_modules")}: ${error.message}`,
    );
  }
  const module = await import(pathToFileURL(entry).href);
  const playwright = module.chromium ? module : (module.default ?? module);
  if (!playwright.chromium) {
    throw new Error(`the playwright module at ${entry} has no chromium export`);
  }
  return playwright;
}

function atomicWrite(path, contents) {
  const temporary = `${path}.bench-${process.pid}-${randomUUID()}.tmp`;
  writeFileSync(temporary, contents, "utf8");
  for (let attempt = 0; ; attempt += 1) {
    try {
      renameSync(temporary, path);
      return;
    } catch (error) {
      if (attempt >= 20) {
        try {
          rmSync(temporary, { force: true });
        } catch {
          // Ignore cleanup failure; the original error matters.
        }
        throw error;
      }
      sleepSync(50);
    }
  }
}

async function prebuildDev(_options) {
  log("prebuild: cargo build --locked -p iron-cli -p reference");
  const started = performance.now();
  const build = spawnSync(
    "cargo",
    ["build", "--locked", "-p", "iron-cli", "-p", "reference"],
    {
      cwd: repoRoot,
      env: { ...process.env, CARGO_TARGET_DIR: workspaceTarget },
      encoding: "utf8",
      windowsHide: true,
      maxBuffer: 64 * 1024 * 1024,
    },
  );
  if (build.status !== 0) {
    const tail = `${build.stdout ?? ""}\n${build.stderr ?? ""}`.trim().split(/\r?\n/).slice(-25).join("\n");
    throw new Error(`prebuild failed (exit ${build.status}):\n${tail}`);
  }
  log(`prebuild done in ${round((performance.now() - started) / 1000, 1)} s`);
  return join(workspaceTarget, "debug", ironExeName);
}

async function waitForDevReady(url, logs, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  let last = "no response";
  while (Date.now() < deadline) {
    try {
      const response = await fetch(url, { redirect: "manual" });
      const body = await response.text();
      if (response.status === 200 && body.includes("Reference notes") && body.includes("__hotreload.js")) {
        return;
      }
      last = `HTTP ${response.status}`;
    } catch (error) {
      last = error.message;
    }
    await sleep(250);
  }
  throw new Error(`iron dev did not serve the page (${last}): ${logs.slice(-12).join(" | ")}`);
}

async function waitForEdition(page, expected, logs, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  let last = "no value";
  while (Date.now() < deadline) {
    try {
      const value = await page.evaluate(() => {
        const element = document.querySelector("#edition");
        return element ? (element.textContent ?? "").trim() : null;
      });
      if (value === expected) {
        // Wait until the new text has gone through two animation frames, so the
        // measured end is a painted frame and not just an updated DOM node.
        await page.evaluate(
          () =>
            new Promise((resolvePromise) => {
              requestAnimationFrame(() => requestAnimationFrame(() => resolvePromise(null)));
            }),
        );
        return;
      }
      last = `edition=${JSON.stringify(value)}`;
    } catch (error) {
      // A reload replaces the execution context; retry until the new page is ready.
      last = error.message.split("\n")[0];
    }
    await sleep(5);
  }
  throw new Error(
    `edition did not become ${JSON.stringify(expected)} (${last}): ${logs.slice(-12).join(" | ")}`,
  );
}

async function measureSaveToScreen(options, tempRoot) {
  if (options.skipSaveToScreen) {
    log("save-to-screen skipped");
    return null;
  }
  if (!ORIGINAL_EDITION) {
    throw new Error(`could not find the EDITION marker in ${HOME_RS}`);
  }
  if (!options.playwrightDir) {
    throw new Error("save-to-screen needs --playwright-dir (or PLAYWRIGHT_DIR)");
  }
  const originalSource = readFileSync(HOME_RS, "utf8");
  if (!EDITION_LINE.test(originalSource)) {
    throw new Error(`the EDITION marker is missing from ${HOME_RS}`);
  }
  const sourceWithEdition = (value) =>
    originalSource.replace(EDITION_LINE, `pub const EDITION: &str = "${value}";`);

  const ironBinary = options.skipPrebuild
    ? join(workspaceTarget, "debug", ironExeName)
    : await prebuildDev(options);
  if (!existsSync(ironBinary)) {
    throw new Error(`iron CLI binary is missing at ${ironBinary}; run cargo build -p iron-cli`);
  }

  const playwright = await loadPlaywright(options.playwrightDir);
  const port = await freePort();
  const dbPath = join(tempRoot, "dev.sqlite3");
  const baseUrl = `http://127.0.0.1:${port}`;
  const devLogs = [];
  const dev = startChild(
    ironBinary,
    ["dev", "--refresh"],
    {
      ...process.env,
      PORT: String(port),
      HOST: "127.0.0.1",
      CARGO_TARGET_DIR: workspaceTarget,
      IRON_DATABASE: `sqlite:${dbPath}`,
    },
    devLogs,
  );

  let browser = null;
  const trials = [];
  let warmupMs = null;
  let restored = false;
  const restore = () => {
    if (restored) return;
    restored = true;
    try {
      atomicWrite(HOME_RS, originalSource);
      log(`restored ${HOME_RS}`);
    } catch (error) {
      console.error(`[measure] could not restore ${HOME_RS}: ${error.message}`);
    }
  };

  try {
    log(`starting iron dev --refresh on ${baseUrl}`);
    await waitForDevReady(baseUrl, devLogs, 180_000);

    browser = await playwright.chromium.launch({ headless: true });
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
    page.setDefaultTimeout(10_000);
    await page.goto(baseUrl, { waitUntil: "domcontentloaded" });
    const hasClient = await page.evaluate(
      () => Boolean(document.querySelector('script[src*="__hotreload.js"]')),
    );
    if (!hasClient) {
      throw new Error("the page does not load the hot reload client");
    }
    await waitForEdition(page, ORIGINAL_EDITION, devLogs, 15_000);

    // Warm up cargo and the browser with one unmeasured save-and-reload cycle.
    log("save-to-screen warmup (not measured)");
    const warmupStarted = performance.now();
    atomicWrite(HOME_RS, sourceWithEdition("reference-warmup"));
    await waitForEdition(page, "reference-warmup", devLogs, 180_000);
    warmupMs = round(performance.now() - warmupStarted, 1);
    log(`warmup reload: ${warmupMs} ms`);
    atomicWrite(HOME_RS, originalSource);
    await waitForEdition(page, ORIGINAL_EDITION, devLogs, 180_000);

    for (let trial = 0; trial < options.trialsSave; trial += 1) {
      const value = `reference-bench-${trial + 1}`;
      log(`save-to-screen trial ${trial + 1}/${options.trialsSave}`);
      const started = performance.now();
      atomicWrite(HOME_RS, sourceWithEdition(value));
      await waitForEdition(page, value, devLogs, 180_000);
      const ms = round(performance.now() - started, 1);
      trials.push(ms);
      log(`save-to-screen trial ${trial + 1}/${options.trialsSave}: ${ms} ms`);
    }

    const sorted = [...trials].sort((a, b) => a - b);
    return {
      median_ms: round(median(trials) ?? 0, 1),
      min_ms: round(sorted[0] ?? 0, 1),
      max_ms: round(sorted[sorted.length - 1] ?? 0, 1),
      trials_ms: trials,
      warmup_ms: warmupMs,
      browser: "Chromium (Playwright), headless, 1280x800",
      editor: "examples/reference/src/controllers/home.rs EDITION literal",
      reload_command: "iron dev --refresh",
      start_event: "start of atomic save of the Rust source file",
      end_event: "two animation frames after #edition shows the new text",
    };
  } finally {
    restore();
    if (browser) await browser.close().catch(() => {});
    killTree(dev);
    await sleep(250);
    removeDbFiles(dbPath);
  }
}

// ---------------------------------------------------------------------------

async function main() {
  const options = parseArgs(process.argv.slice(2));
  if (!ORIGINAL_MARKER || !ORIGINAL_EDITION) {
    throw new Error(`could not read the EDITION marker from ${HOME_RS}`);
  }
  const tempRoot = mkdtempSync(join(os.tmpdir(), "iron-reference-bench-"));
  let clean = null;
  try {
    const startedAt = new Date().toISOString();
    const machine = machineInfo();
    const toolchain = toolchainInfo(options.playwrightDir);
    const git = gitInfo();
    log(`commit ${git.commit ?? "unknown"}${git.dirty ? " (dirty tree!)" : " (clean tree)"}`);
    log(`machine: ${machine.cpu}, ${machine.logical_cores} logical cores, ${machine.memory_gib} GiB, ${machine.os}`);

    clean = measureCleanBuild(options);
    let runtimeBinary = clean.binary;
    if (!options.skipRuntime && !runtimeBinary) {
      if (!options.binary || !existsSync(options.binary)) {
        throw new Error(
          "no runtime binary: pass --binary or build target/release/reference first",
        );
      }
      runtimeBinary = options.binary;
    }

    let measurements = {
      clean_build: clean.result,
      cold_start_ms: null,
      requests_per_second: null,
      save_to_screen_ms: null,
    };

    if (!options.skipRuntime) {
      log(`cold start: ${options.trialsCold} trials with a fresh database each`);
      measurements.cold_start_ms = await measureColdStart(runtimeBinary, options, tempRoot);
      log(
        `cold start median: ${measurements.cold_start_ms.median_ms} ms ` +
          `(min ${measurements.cold_start_ms.min_ms}, max ${measurements.cold_start_ms.max_ms})`,
      );
      log("requests per second: keep-alive GET /");
      measurements.requests_per_second = await measureRps(runtimeBinary, options, tempRoot);
      log(`requests per second median: ${measurements.requests_per_second.median_rps} req/s`);
    }
    measurements.save_to_screen_ms = await measureSaveToScreen(options, tempRoot);

    const result = {
      schema: 1,
      app: "examples/reference",
      measured_at: startedAt,
      commit: git.commit,
      branch: git.branch,
      dirty: git.dirty,
      dirty_files: git.dirty_files,
      machine,
      toolchain,
      workload: {
        route: "GET /",
        database: "SQLite, one notes table, one migration, 12 idempotent seed notes",
        page: "ERB layout + home view + one CSS file; one ORM list query, one count query",
        release_profile: "workspace [profile.release]: thin LTO, codegen-units = 1, debug line-tables-only, strip symbols",
        access_logs: false,
        runtime_env: "IRON_ENV=production, HOST=127.0.0.1, IRON_DATABASE=sqlite:<fresh temp file>",
      },
      measurements,
    };

    const json = `${JSON.stringify(result, null, 2)}\n`;
    if (options.out) {
      mkdirSync(dirname(options.out), { recursive: true });
      writeFileSync(options.out, json, "utf8");
      log(`raw result written to ${options.out}`);
    }
    process.stdout.write(json);
  } finally {
    if (clean?.cleanup) clean.cleanup();
    try {
      rmSync(tempRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    } catch (error) {
      log(`could not remove ${tempRoot}: ${error.message}`);
    }
  }
}

main().catch((error) => {
  console.error(`[measure] FAILED: ${error.message}`);
  process.exitCode = 1;
});
