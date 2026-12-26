#!/usr/bin/env bun
// Route-table data reload benchmark for examples/reference.
//
// It drives the real `iron dev --refresh` loop and toggles one route in
// examples/reference/routes.iron:
//
//   add    get /about HomeController index
//   remove the route again
//
// Each trial alternates add/remove so every save changes the route table.
// A route edit is loaded as data, parsed and swapped into the live table by
// the thin host, with no compiler or plugin generation. The run records
// save -> detect (`Restarting: route data changed`), load/swap
// (`Routes loaded in`), load/swap -> first `GET /about` with the expected
// status (200 after add, 404 after remove), and the total. It also checks
// that `GET /` keeps serving the reference page with its edition unchanged
// and runs one models/mod.rs edit through the full plugin fallback for
// comparison.
//
// Run from the repository root:
//   bun benchmarks/reload/routes.mjs --out benchmarks/results/<name>.json
//
// Progress goes to stderr; the raw result object goes to stdout and --out.
// `--skip-prebuild` reuses target/debug.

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
import net from "node:net";
import os from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(__dirname, "..", "..");
const appDir = join(repoRoot, "examples", "reference");
const workspaceTarget = resolve(process.env.CARGO_TARGET_DIR ?? join(repoRoot, "target"));
const ironExeName = process.platform === "win32" ? "iron.exe" : "iron";
const ROUTES_DATA = join(appDir, "routes.iron");
const MODELS_RS = join(appDir, "src", "models", "mod.rs");
const ORIGINAL_ROUTES = readFileSync(ROUTES_DATA, "utf8");
const ORIGINAL_MODELS = readFileSync(MODELS_RS, "utf8");
const ORIGINAL_MARKER = "root HomeController index";
const ORIGINAL_EDITION = "reference-v1";
const HOT_LINE = "routes hot rebuild:";

if (!ORIGINAL_ROUTES.includes(ORIGINAL_MARKER)) {
  throw new Error(`could not find the root route marker in ${ROUTES_DATA}`);
}

function log(message) {
  process.stderr.write(`[routes] ${message}\n`);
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
    out: null,
    trials: 7,
    skipPrebuild: false,
    warmup: true,
    timeoutMs: 180_000,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = () => {
      if (i + 1 >= argv.length) throw new Error(`${flag} needs a value`);
      i += 1;
      return argv[i];
    };
    const positive = () => {
      const number = Number(value());
      if (!Number.isFinite(number) || number <= 0) {
        throw new Error(`${flag} needs a positive number`);
      }
      return number;
    };
    switch (flag) {
      case "--help":
      case "-h":
        console.log(`Measure route-table hot reload on examples/reference.

Usage: bun benchmarks/reload/routes.mjs [options]

Options:
  --out PATH             write the raw JSON result to PATH
  --trials N             measured trials (default 7)
  --skip-prebuild        reuse target/debug binaries
  --no-warmup            skip the unmeasured warmup reloads
  --timeout-ms N         per-reload timeout in ms (default 180000)`);
        process.exit(0);
        break;
      case "--out":
        options.out = resolve(value());
        break;
      case "--trials":
        options.trials = Math.floor(positive());
        break;
      case "--skip-prebuild":
        options.skipPrebuild = true;
        break;
      case "--no-warmup":
        options.warmup = false;
        break;
      case "--timeout-ms":
        options.timeoutMs = Math.floor(positive());
        break;
      default:
        throw new Error(`unknown option ${flag}`);
    }
  }
  return options;
}

function machineInfo() {
  const cpu = os.cpus()[0]?.model ?? null;
  return {
    os: `${os.type()}_${os.release()}`,
    version: os.version?.() ?? null,
    platform: os.platform(),
    arch: os.arch(),
    cpu,
    logical_cores: os.cpus().length,
    memory_gib: round(os.totalmem() / 1024 ** 3, 1),
  };
}

function toolchainInfo() {
  let runtime = null;
  try {
    runtime = `bun ${Bun.version}`;
  } catch {
    // Not running under Bun.
  }
  return {
    rustc: run("rustc", ["--version"]).stdout || null,
    cargo: run("cargo", ["--version"]).stdout || null,
    runtime,
  };
}

function gitInfo() {
  const commit = run("git", ["rev-parse", "HEAD"]).stdout || null;
  const branch = run("git", ["rev-parse", "--abbrev-ref", "HEAD"]).stdout || null;
  const status = run("git", ["status", "--porcelain"]).stdout;
  const dirtyFiles = status ? status.split(/\r?\n/).filter(Boolean) : [];
  return {
    commit,
    branch,
    dirty: dirtyFiles.length > 0,
    dirty_files: dirtyFiles.slice(0, 20),
  };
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

function startDev(ironBinary, port, dbPath, logs) {
  const child = spawn(ironBinary, ["dev", "--refresh"], {
    cwd: appDir,
    env: {
      ...process.env,
      PORT: String(port),
      HOST: "127.0.0.1",
      CARGO_TARGET_DIR: workspaceTarget,
      IRON_DATABASE: `sqlite:${dbPath}`,
      IRON_DEV_TIMING: "1",
    },
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
  });
  const attach = (stream, name) => {
    let pending = "";
    stream.setEncoding("utf8");
    stream.on("data", (chunk) => {
      pending += chunk;
      let match;
      while ((match = /\r?\n/.exec(pending)) !== null) {
        const line = pending.slice(0, match.index);
        pending = pending.slice(match.index + match[0].length);
        if (!line.trim()) continue;
        logs.push({ n: logs.length, at: Date.now(), stream: name, text: line });
      }
    });
  };
  attach(child.stdout, "stdout");
  attach(child.stderr, "stderr");
  child.on("error", (error) => {
    logs.push({
      n: logs.length,
      at: Date.now(),
      stream: "spawn",
      text: `spawn error: ${error.message}`,
    });
  });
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
  const { timeoutMs = 2000 } = options;
  return new Promise((resolvePromise, reject) => {
    const request = http.request(
      {
        host: "127.0.0.1",
        port,
        path,
        method: "GET",
        headers: { Connection: "close" },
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

function recentLogs(logs) {
  return logs
    .slice(-12)
    .map((entry) => entry.text)
    .join(" | ");
}

function atomicWrite(path, contents) {
  const temporary = `${path}.reload-bench-${process.pid}-${randomUUID()}.tmp`;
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

function routesWithAbout() {
  return `${ORIGINAL_ROUTES.replace(/\s*$/, "")}\nget /about HomeController index\n`;
}

function routesWithoutAbout() {
  return `${ORIGINAL_ROUTES.replace(/\s*$/, "")}\n`;
}

async function prebuild() {
  const cargoArgs = ["build", "--locked", "-p", "iron-cli", "-p", "reference"];
  log(`prebuild: cargo ${cargoArgs.join(" ")}`);
  const started = performance.now();
  const build = spawnSync("cargo", cargoArgs, {
    cwd: repoRoot,
    env: { ...process.env, CARGO_TARGET_DIR: workspaceTarget },
    encoding: "utf8",
    windowsHide: true,
    maxBuffer: 64 * 1024 * 1024,
  });
  if (build.status !== 0) {
    const tail = `${build.stdout ?? ""}\n${build.stderr ?? ""}`
      .trim()
      .split(/\r?\n/)
      .slice(-25)
      .join("\n");
    throw new Error(`prebuild failed (exit ${build.status}):\n${tail}`);
  }
  log(`prebuild done in ${round((performance.now() - started) / 1000, 1)} s`);
  return join(workspaceTarget, "debug", ironExeName);
}

async function waitForLog(logs, fromIndex, predicate, timeoutMs, description) {
  let cursor = fromIndex;
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    while (cursor < logs.length) {
      const entry = logs[cursor];
      cursor += 1;
      if (predicate(entry.text)) return entry;
    }
    await sleep(2);
  }
  throw new Error(
    `timed out waiting for ${description} (${timeoutMs} ms): ${recentLogs(logs)}`,
  );
}

const isDetectLine = (line) => line.includes("Restarting: Rust source changed");
const isBuiltLine = (line) => /^Built in [\d.]+ ms$/.test(line);
const isReadyLine = (line) => /^Ready in [\d.]+ ms$/.test(line);
const isDataDetectLine = (line) => line.includes("Restarting: route data changed");
const isDataLoadedLine = (line) => /^Routes loaded in [\d.]+ ms$/.test(line);

async function waitDataReload(logs, cursor, timeoutMs) {
  const detected = await waitForLog(
    logs,
    cursor,
    isDataDetectLine,
    timeoutMs,
    "the watcher to detect the route data save",
  );
  const loaded = await waitForLog(
    logs,
    detected.n + 1,
    isDataLoadedLine,
    timeoutMs,
    "the thin host to load and swap the route data",
  );
  return {
    detected,
    loaded,
    hot_path: true,
    hot_compile_ms: null,
    load_swap_ms: logMs(loaded.text, "Routes loaded in"),
  };
}

function logMs(line, prefix) {
  const match = line.match(new RegExp(`^${prefix} ([\\d.]+) ms$`));
  if (!match) throw new Error(`could not read milliseconds from ${JSON.stringify(line)}`);
  return Number(match[1]);
}

async function waitReload(logs, cursor, timeoutMs) {
  const detected = await waitForLog(
    logs,
    cursor,
    isDetectLine,
    timeoutMs,
    "the watcher to detect the save",
  );
  const built = await waitForLog(
    logs,
    detected.n + 1,
    isBuiltLine,
    timeoutMs,
    "the build to finish",
  );
  const ready = await waitForLog(
    logs,
    built.n + 1,
    isReadyLine,
    timeoutMs,
    "the new generation to answer its first request",
  );
  const hotLine = findHotLine(logs, detected.n + 1);
  return {
    detected,
    built,
    ready,
    hot_path: Boolean(hotLine),
    hot_compile_ms: hotCompileMs(hotLine),
    rebuild_ms: logMs(built.text, "Built in"),
    swap_warm_first_request_ms: logMs(ready.text, "Ready in"),
  };
}

function findHotLine(logs, fromIndex) {
  return logs
    .slice(fromIndex)
    .find((entry) => entry.text.startsWith("[iron dev timing]") && entry.text.includes(HOT_LINE));
}

function hotCompileMs(hotLine) {
  if (!hotLine) return null;
  const match = hotLine.text.match(/compile ([\d.]+) ms/);
  return match ? Number(match[1]) : null;
}

// Timing lines go to stderr while `Built in` and `Ready in` go to stdout.
// Separate pipes can deliver the stderr line after stdout. Check again after
// the measured request (so the wait cannot inflate request_ms or total_ms) and
// give a late stderr line a short grace window before calling it a fallback.
async function settleHotEvidence(reload, logs) {
  if (reload.hot_path) return;
  const deadline = Date.now() + 50;
  for (;;) {
    const hotLine = findHotLine(logs, reload.detected.n + 1);
    if (hotLine) {
      reload.hot_path = true;
      reload.hot_compile_ms = hotCompileMs(hotLine);
      return;
    }
    if (Date.now() >= deadline) return;
    await sleep(2);
  }
}

async function waitForPage(port, logs, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  let last = "no response";
  while (Date.now() < deadline) {
    try {
      const response = await httpGet(port, "/", { timeoutMs: 1500 });
      if (
        response.status === 200 &&
        response.body.includes("Reference notes") &&
        response.body.includes(ORIGINAL_EDITION) &&
        response.body.includes("__hotreload.js")
      ) {
        return response;
      }
      last = `HTTP ${response.status}`;
    } catch (error) {
      last = error.message;
    }
    await sleep(10);
  }
  throw new Error(`iron dev did not serve the reference page (${last}): ${recentLogs(logs)}`);
}

async function waitForAboutStatus(port, expectedStatus, logs, timeoutMs, startedAt = null) {
  const deadline = Date.now() + timeoutMs;
  let last = "no response";
  while (Date.now() < deadline) {
    try {
      const response = await httpGet(port, "/about", { timeoutMs: 1500 });
      if (response.status === expectedStatus) {
        return { at: Date.now(), response };
      }
      last = `HTTP ${response.status}`;
    } catch (error) {
      last = error.message;
    }
    await sleep(2);
  }
  throw new Error(
    `GET /about did not return ${expectedStatus} within ${timeoutMs} ms (${last})${
      startedAt === null ? "" : ` from ${startedAt}`
    }: ${recentLogs(logs)}`,
  );
}

// One models/mod.rs comment edit goes through the full plugin fallback path.
// It runs after the measured trials because it retires the hot plan for the
// session. It gives a same-run baseline for the route hot slice.
async function runFallback(port, logs, options, expectedAboutStatus) {
  const source = `${ORIGINAL_MODELS.replace(/\s*$/, "")}\n\n// reload routes benchmark: models fallback\n`;
  const cursor = logs.length;
  const saveAt = Date.now();
  atomicWrite(MODELS_RS, source);
  const reload = await waitReload(logs, cursor, options.timeoutMs);
  const detectMs = round(reload.detected.at - saveAt, 1);
  const totalMs = round(
    detectMs + reload.rebuild_ms + reload.swap_warm_first_request_ms,
    1,
  );
  const page = await httpGet(port, "/", { timeoutMs: 2000 });
  const pageIntact =
    page.status === 200 &&
    page.body.includes("Reference notes") &&
    page.body.includes(ORIGINAL_EDITION);
  const about = await httpGet(port, "/about", { timeoutMs: 2000 });
  const status = JSON.parse((await httpGet(port, "/__hotreload/status")).body);
  const clean = status.building === false && !status.error;
  if (!pageIntact || about.status !== expectedAboutStatus || !clean) {
    throw new Error(
      `full plugin fallback check failed: pageIntact=${pageIntact} ` +
        `about=${about.status} expected=${expectedAboutStatus} ` +
        `building=${status.building} error=${status.error}: ${recentLogs(logs)}`,
    );
  }
  return {
    edit: "models/mod.rs comment (full plugin fallback)",
    hot_path: reload.hot_path,
    detect_ms: detectMs,
    rebuild_ms: round(reload.rebuild_ms, 1),
    swap_warm_first_request_ms: round(reload.swap_warm_first_request_ms, 1),
    total_ms: totalMs,
    page_intact: pageIntact,
    about_status: about.status,
    generation: status.generation,
  };
}

async function runEdit(port, logs, options, _comment, expectedStatus) {
  const source = expectedStatus === 200 ? routesWithAbout() : routesWithoutAbout();
  const cursor = logs.length;
  const saveAt = Date.now();
  atomicWrite(ROUTES_DATA, source);
  const reload = await waitDataReload(logs, cursor, options.timeoutMs);
  const visible = await waitForAboutStatus(port, expectedStatus, logs, 30_000, saveAt);
  const detectMs = round(reload.detected.at - saveAt, 1);
  const requestMs = round(visible.at - reload.loaded.at, 1);
  const totalMs = round(detectMs + reload.load_swap_ms + Math.max(requestMs, 0), 1);
  const page = await httpGet(port, "/", { timeoutMs: 2000 });
  const pageIntact =
    page.status === 200 &&
    page.body.includes("Reference notes") &&
    page.body.includes(ORIGINAL_EDITION);
  if (!pageIntact) {
    throw new Error(
      `GET / was not the unchanged reference page after ${comment}: HTTP ${page.status}: ${recentLogs(logs)}`,
    );
  }
  const status = JSON.parse((await httpGet(port, "/__hotreload/status")).body);
  if (status.building !== false || status.error) {
    throw new Error(
      `reload status was not clean after ${comment}: ${JSON.stringify({
        building: status.building,
        error: status.error,
      })}`,
    );
  }
  return {
    edit: expectedStatus === 200 ? "add /about" : "remove /about",
    expected_about_status: expectedStatus,
    data_path: true,
    hot_path: reload.hot_path,
    detect_ms: detectMs,
    load_swap_ms: round(reload.load_swap_ms, 1),
    request_ms: requestMs,
    total_ms: totalMs,
    page_intact: pageIntact,
    generation: status.generation,
  };
}

function summarize(key, trials) {
  const values = trials.map((trial) => trial[key]).filter((value) => value !== null);
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  return {
    budget_ms: null,
    median_ms: round(median(values), 1),
    min_ms: round(sorted[0], 1),
    max_ms: round(sorted[sorted.length - 1], 1),
    within_budget: null,
    trials_ms: values,
  };
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const startedAt = new Date().toISOString();
  const machine = machineInfo();
  const toolchain = toolchainInfo();
  const git = gitInfo();
  log(`commit ${git.commit ?? "unknown"}${git.dirty ? " (dirty tree!)" : " (clean tree)"}`);
  log(
    `machine: ${machine.cpu}, ${machine.logical_cores} logical cores, ` +
      `${machine.memory_gib} GiB, ${machine.os}`,
  );

  const ironBinary = options.skipPrebuild
    ? join(workspaceTarget, "debug", ironExeName)
    : await prebuild();
  if (!existsSync(ironBinary)) {
    throw new Error(`iron CLI binary is missing at ${ironBinary}; run cargo build -p iron-cli`);
  }
  if (
    !existsSync(
      join(workspaceTarget, "debug", process.platform === "win32" ? "reference.exe" : "reference"),
    )
  ) {
    throw new Error("the reference binary is missing; run cargo build -p reference first");
  }

  const tempRoot = mkdtempSync(join(os.tmpdir(), "iron-reload-routes-"));
  const dbPath = join(tempRoot, "dev.sqlite3");
  const port = await freePort();
  const logs = [];
  let dev = null;
  let restored = false;
  let restoreError = null;
  const restore = () => {
    if (restored) return;
    restored = true;
    for (const [path, original] of [
      [ROUTES_DATA, ORIGINAL_ROUTES],
      [MODELS_RS, ORIGINAL_MODELS],
    ]) {
      try {
        atomicWrite(path, original);
        if (readFileSync(path, "utf8") !== original) {
          throw new Error("the restored source does not match the original");
        }
        log(`restored ${path}`);
      } catch (error) {
        restoreError = error;
        console.error(`[routes] could not restore ${path}: ${error.message}`);
      }
    }
  };

  try {
    log(`starting iron dev --refresh on 127.0.0.1:${port}`);
    dev = startDev(ironBinary, port, dbPath, logs);
    await waitForPage(port, logs, 180_000);
    await waitForAboutStatus(port, 404, logs, 30_000);
    log("initial state: GET / 200 reference-v1, GET /about 404");

    let warmup = null;
    if (options.warmup) {
      log("warmup route edits (not measured)");
      const added = await runEdit(port, logs, options, "warmup add", 200);
      const removed = await runEdit(port, logs, options, "warmup remove", 404);
      warmup = {
        add: added,
        remove: removed,
      };
      log(
        `warmup: add ${added.total_ms} ms (load/swap ${added.load_swap_ms} ms), ` +
          `remove ${removed.total_ms} ms (load/swap ${removed.load_swap_ms} ms)`,
      );
    }

    const trials = [];
    for (let trial = 1; trial <= options.trials; trial += 1) {
      const add = trial % 2 === 1;
      const edit = await runEdit(
        port,
        logs,
        options,
        `trial ${trial} ${add ? "add" : "remove"}`,
        add ? 200 : 404,
      );
      const row = { trial, ...edit };
      trials.push(row);
      log(
        `trial ${trial} ${row.edit}: detect ${row.detect_ms} ms, load/swap ${row.load_swap_ms} ms, ` +
          `request ${row.request_ms} ms, total ${row.total_ms} ms, data path ${row.data_path}`,
      );
    }

    const hotTrials = trials.filter((trial) => trial.hot_path).length;
    const check = {
      passed: hotTrials === trials.length && trials.every((trial) => trial.page_intact),
      data_path_trials: hotTrials,
      total_trials: trials.length,
      page_intact_in_all_trials: trials.every((trial) => trial.page_intact),
      route_toggles: trials.map((trial) => ({
        edit: trial.edit,
        expected_about_status: trial.expected_about_status,
      })),
    };
    if (!check.passed) {
      throw new Error(`route hot path check failed: ${JSON.stringify(check)}`);
    }

    log("full plugin fallback edit (models/mod.rs comment) for comparison");
    const lastTrial = trials[trials.length - 1];
    const fallback = await runFallback(port, logs, options, lastTrial.expected_about_status);
    log(
      `fallback: detect ${fallback.detect_ms} ms, rebuild ${fallback.rebuild_ms} ms, ` +
        `swap ${fallback.swap_warm_first_request_ms} ms, total ${fallback.total_ms} ms, ` +
        `hot path ${fallback.hot_path}`,
    );

    const measurements = {
      detect_ms: summarize("detect_ms", trials),
      load_swap_ms: summarize("load_swap_ms", trials),
      request_ms: summarize("request_ms", trials),
      total_ms: summarize("total_ms", trials),
    };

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
        app: "examples/reference",
        route: "GET /about (404 before, 200 after add) and GET /",
        save_target: "examples/reference/routes.iron: add/remove `get /about HomeController index`",
        reload_command: "iron dev --refresh",
        timing_env: "IRON_DEV_TIMING=1",
        watcher_poll_ms: 40,
        database: "fresh temporary SQLite file per run",
        reload_model:
          "thin-plugin host: routes.iron is read as data, parsed and swapped into the live RouteTable by the host with no compiler, no link and no plugin generation; one models/mod.rs edit at the end runs the full plugin fallback for comparison",
      },
      methodology: {
        start_event: "start of the atomic save of routes.iron",
        detect_end: "watcher prints `Restarting: route data changed`",
        load_swap_end: "`Routes loaded in <n> ms` printed after the host swaps the new table",
        request_end: "first GET /about on loopback with the expected status (200 after add, 404 after remove)",
        data_path_evidence: "the routes.iron save takes the route data lane with no `Built in` or `routes hot rebuild` compile line",
        total: "detect + load/swap + request stage times",
      },
      checks: {
        route_data_path: check,
      },
      warmup,
      measurements,
      trials,
      full_plugin_fallback: fallback,
    };

    const json = `${JSON.stringify(result, null, 2)}\n`;
    if (options.out) {
      mkdirSync(dirname(options.out), { recursive: true });
      writeFileSync(options.out, json, "utf8");
      log(`raw result written to ${options.out}`);
    }
    process.stdout.write(json);
  } finally {
    if (dev) killTree(dev);
    await sleep(300);
    try {
      restore();
    } finally {
      removeDbFiles(dbPath);
      try {
        rmSync(tempRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
      } catch (error) {
        log(`could not remove ${tempRoot}: ${error.message}`);
      }
    }
    if (restoreError) {
      throw new Error(`could not restore ${ROUTES_DATA}: ${restoreError.message}`);
    }
  }
}

main().catch((error) => {
  console.error(`[routes] FAILED: ${error.message}`);
  process.exitCode = 1;
});
