#!/usr/bin/env bun
// Local hot-reload soak for examples/reference.
//
// This drives the real `iron dev --refresh` loop through the failure and churn
// cases that the seven-trial budget harness does not cover. It is a local
// stability run, not the performance gate. It checks:
//
//   * failed build keeps the old generation serving and recovers
//   * 15 mixed length-changing (rustc) and same-length literal controller
//     reloads through concurrent GET / traffic
//   * 15 same-length literal controller reloads on the guarded fast path
//   * three rapid saves converge on the last edit
//   * route add/remove and a route edit after a controller edit
//   * 30 generations (15 hot compiles and 15 literal patches) with host memory
//   * a duplicate-route draw failure keeps the old generation and route table,
//     retires the hot plan, and recovers through the full plugin
//
// Run from the repository root:
//   bun benchmarks/reload/soak.mjs --out target/soak.json
//
// Progress goes to stderr; the result object goes to stdout and --out.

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
const workspaceTarget = resolve(
  process.env.CARGO_TARGET_DIR ?? join(repoRoot, "target"),
);
const ironExeName = process.platform === "win32" ? "iron.exe" : "iron";
const HOME_RS = join(appDir, "src", "controllers", "home.rs");
const ROUTES_DATA = join(appDir, "routes.iron");
const EDITION_LINE = /pub const EDITION: &str = "[^"]*";/;
const ORIGINAL_HOME = readFileSync(HOME_RS, "utf8");
const ORIGINAL_ROUTES = readFileSync(ROUTES_DATA, "utf8");
const ORIGINAL_MARKER = ORIGINAL_HOME.match(EDITION_LINE)?.[0] ?? null;
const ORIGINAL_EDITION =
  ORIGINAL_MARKER?.match(/"([^"]*)"/)?.[1] ?? null;
const READY_TITLE = "Write the release notes";
const ROUTE_MARKER = "root HomeController index";
const ABOUT_ROUTE = "get /about HomeController index";

function log(message) {
  process.stderr.write(`[soak] ${message}\n`);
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

function summary(values) {
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  return {
    count: values.length,
    median_ms: round(median(values), 1),
    min_ms: round(sorted[0], 1),
    max_ms: round(sorted[sorted.length - 1], 1),
    values_ms: values.map((value) => round(value, 1)),
  };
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
    skipPrebuild: false,
    workers: 16,
    workerPriority: "above",
    workerIdleMs: 10_000,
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
        console.log(`Run the local hot-reload soak on examples/reference.

Usage: bun benchmarks/reload/soak.mjs [options]

  --out FILE          write the JSON result to FILE
  --workers N         concurrent GET / workers during the mixed controller reloads (default 16)
  --worker-priority P worker process priority: idle, below, normal, above, high (default above)
  --worker-idle-ms N  stop idle workers after N ms during the idle lifecycle check (default 10000)
  --skip-prebuild     do not run cargo build --locked -p iron-cli -p reference first
  --timeout-ms N      timeout per build/reload step (default 180000)`);
        process.exit(0);
        break;
      case "--out":
        options.out = resolve(value());
        break;
      case "--workers":
        options.workers = Math.floor(positive());
        break;
      case "--worker-priority":
        options.workerPriority = value().trim().toLowerCase();
        if (!["idle", "below", "below-normal", "normal", "above", "above-normal", "high"].includes(options.workerPriority)) {
          throw new Error(`--worker-priority needs idle, below, normal, above or high`);
        }
        break;
      case "--worker-idle-ms":
        options.workerIdleMs = Math.floor(positive());
        break;
      case "--skip-prebuild":
        options.skipPrebuild = true;
        break;
      case "--timeout-ms":
        options.timeoutMs = Math.floor(positive());
        break;
      default:
        throw new Error(`unknown option: ${flag}`);
    }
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

function toolchainInfo() {
  return {
    rustc: run("rustc", ["--version"]).stdout || null,
    cargo: run("cargo", ["--version"]).stdout || null,
    runtime: process.versions.bun
      ? `bun ${process.versions.bun}`
      : `node ${process.version}`,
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

function startDev(ironBinary, port, dbPath, logs, options) {
  const child = spawn(ironBinary, ["dev", "--refresh"], {
    cwd: appDir,
    env: {
      ...process.env,
      PORT: String(port),
      HOST: "127.0.0.1",
      CARGO_TARGET_DIR: workspaceTarget,
      IRON_DATABASE: `sqlite:${dbPath}`,
      IRON_DEV_TIMING: "1",
      IRON_DEV_WORKER_PRIORITY: options.workerPriority,
      IRON_DEV_WORKER_IDLE_MS: String(options.workerIdleMs),
    },
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
  });
  const attach = (stream, name) => {
    let pending = "";
    stream.on("data", (chunk) => {
      pending += chunk.toString("utf8");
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
  const temporary = `${path}.reload-soak-${process.pid}-${randomUUID()}.tmp`;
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

function sourceWithEdition(edition) {
  return ORIGINAL_HOME.replace(EDITION_LINE, `pub const EDITION: &str = "${edition}";`);
}

function sourceWithRoutes(extraRouteLines = []) {
  if (!ORIGINAL_ROUTES.includes(ROUTE_MARKER)) {
    throw new Error(`could not find the root route marker in ${ROUTES_DATA}`);
  }
  if (extraRouteLines.length === 0) return ORIGINAL_ROUTES;
  const eol = ORIGINAL_ROUTES.includes("\r\n") ? "\r\n" : "\n";
  const suffix = extraRouteLines.map((line) => `${line}${eol}`).join("");
  return `${ORIGINAL_ROUTES.replace(/\s*$/, "")}${eol}${suffix}`;
}

function sameLengthVariant(value) {
  if (value.length < 2) throw new Error("cannot vary a short edition marker");
  const last = value.slice(-1);
  const replacement = last === "a" ? "b" : "a";
  return `${value.slice(0, -1)}${replacement}`;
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
const isHotTimingLine = (line) =>
  /^\[iron dev timing\] (routes )?hot rebuild:/.test(line);

function logMs(line, prefix) {
  const match = line.match(new RegExp(`^${prefix} ([\\d.]+) ms$`));
  if (!match) throw new Error(`could not read milliseconds from ${JSON.stringify(line)}`);
  return Number(match[1]);
}

function findHotLine(logs, fromIndex) {
  return logs.slice(fromIndex).find((entry) => isHotTimingLine(entry.text));
}

function parseHotTiming(hotLine) {
  if (!hotLine) {
    return {
      hot_path: false,
      hot_label: null,
      hot_compile_ms: null,
      literal_patch_ms: null,
    };
  }
  const routes = hotLine.text.startsWith("[iron dev timing] routes hot rebuild:");
  const compile = hotLine.text.match(/compile ([\d.]+) ms/);
  const literal = hotLine.text.match(/literal patch ([\d.]+) ms/);
  return {
    hot_path: true,
    hot_label: routes ? "routes" : "controller",
    hot_compile_ms: compile ? Number(compile[1]) : null,
    literal_patch_ms: literal ? Number(literal[1]) : null,
  };
}

async function settleHotEvidence(reload, logs) {
  if (reload.hot_path) return;
  const deadline = Date.now() + 50;
  for (;;) {
    const hotLine = findHotLine(logs, reload.detected.n + 1);
    if (hotLine) {
      Object.assign(reload, parseHotTiming(hotLine));
      return;
    }
    if (Date.now() >= deadline) return;
    await sleep(2);
  }
}

function reloadKind(reload) {
  if (reload.data_path) return "data-load";
  if (!reload.hot_path) return "fallback";
  return reload.literal_patch_ms > 0 ? "literal-patch" : "hot-compile";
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
    "the rebuild to finish",
  );
  const ready = await waitForLog(
    logs,
    built.n + 1,
    isReadyLine,
    timeoutMs,
    "the new generation to answer its first request",
  );
  return {
    detected,
    built,
    ready,
    ...parseHotTiming(findHotLine(logs, detected.n + 1)),
    rebuild_ms: logMs(built.text, "Built in"),
    swap_warm_first_request_ms: logMs(ready.text, "Ready in"),
  };
}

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
    data_path: true,
    hot_path: true,
    hot_label: "routes-data",
    hot_compile_ms: null,
    literal_patch_ms: null,
    load_swap_ms: logMs(loaded.text, "Routes loaded in"),
  };
}

async function waitForPage(port, expectedEdition, logs, timeoutMs, path = "/") {
  const deadline = Date.now() + timeoutMs;
  let last = "no response";
  while (Date.now() < deadline) {
    try {
      const response = await httpGet(port, path, { timeoutMs: 1500 });
      if (
        response.status === 200 &&
        response.body.includes("Reference notes") &&
        response.body.includes(READY_TITLE) &&
        response.body.includes(expectedEdition)
      ) {
        return response;
      }
      last = `HTTP ${response.status}`;
    } catch (error) {
      last = error.message;
    }
    await sleep(10);
  }
  throw new Error(
    `iron dev did not serve ${JSON.stringify(expectedEdition)} on GET ${path} (${last}): ${recentLogs(logs)}`,
  );
}

async function waitForStatus(port, description, timeoutMs, predicate, logs) {
  const deadline = Date.now() + timeoutMs;
  let last = null;
  while (Date.now() < deadline) {
    try {
      const response = await httpGet(port, "/__hotreload/status", { timeoutMs: 1500 });
      if (response.status === 200) {
        last = JSON.parse(response.body);
        if (predicate(last)) return last;
      }
    } catch {
      // The proxy can briefly refuse during a generation swap; keep polling.
    }
    await sleep(10);
  }
  throw new Error(
    `timed out waiting for ${description} (${timeoutMs} ms, status ${JSON.stringify(last)}): ${recentLogs(logs)}`,
  );
}

async function getJson(port, path) {
  const response = await httpGet(port, path, { timeoutMs: 2000 });
  if (response.status !== 200) {
    throw new Error(`GET ${path} returned HTTP ${response.status}`);
  }
  return JSON.parse(response.body);
}

function hostMemoryByPid(pid) {
  const script = `$p = Get-Process -Id ${pid} -ErrorAction SilentlyContinue | Select-Object -First 1; ` +
    `if ($null -eq $p) { 'null' } else { ConvertTo-Json -InputObject ([pscustomobject]@{ Id=$p.Id; Name=$p.ProcessName; WorkingSet64=$p.WorkingSet64; PrivateMemorySize64=$p.PrivateMemorySize64 }) -Compress }`;
  const result = spawnSync(
    "powershell.exe",
    ["-NoProfile", "-Command", script],
    { encoding: "utf8", windowsHide: true },
  );
  const text = (result.stdout ?? "").trim();
  if (!text || text === "null") return null;
  try {
    const value = JSON.parse(text);
    return {
      pid: value.Id,
      name: value.Name,
      working_set_bytes: value.WorkingSet64,
      private_bytes: value.PrivateMemorySize64,
    };
  } catch {
    return null;
  }
}

function findHostProcess(devPid) {
  const script = `$out = @(); ` +
    `try { ` +
    `  $children = Get-CimInstance Win32_Process -Filter "ParentProcessId = ${devPid}" -ErrorAction Stop; ` +
    `  foreach ($c in $children) { ` +
    `    if ($c.Name -like '.iron-dev-*' -or $c.Name -like 'iron_dev_host*') { ` +
    `      try { $p = Get-Process -Id $c.ProcessId -ErrorAction Stop; $out += [pscustomobject]@{ Id=$p.Id; Name=$p.ProcessName; WorkingSet64=$p.WorkingSet64; PrivateMemorySize64=$p.PrivateMemorySize64 } } catch {} ` +
    `    } ` +
    `  } ` +
    `} catch {}; ` +
    `if ($out.Count -eq 0) { '[]' } else { ConvertTo-Json -InputObject @($out) -Compress }`;
  const result = spawnSync(
    "powershell.exe",
    ["-NoProfile", "-Command", script],
    { encoding: "utf8", windowsHide: true },
  );
  const text = (result.stdout ?? "").trim();
  if (!text) return [];
  try {
    const value = JSON.parse(text);
    const list = Array.isArray(value) ? value : [value];
    return list.map((item) => ({
      pid: item.Id,
      name: item.Name,
      working_set_bytes: item.WorkingSet64,
      private_bytes: item.PrivateMemorySize64,
    }));
  } catch {
    return [];
  }
}

function findWorkerProcesses(devPid) {
  const script = `$out = @(); ` +
    `try { ` +
    `  $children = Get-CimInstance Win32_Process -Filter "ParentProcessId = ${devPid}" -ErrorAction Stop; ` +
    `  foreach ($c in $children) { ` +
    `    $cmd = [string]$c.CommandLine; ` +
    `    if ($cmd -match 'reference_hot_slice' -or $cmd -match 'reference_hot_routes') { ` +
    `      $role = if ($cmd -match 'reference_hot_slice') { 'controller' } elseif ($cmd -match 'reference_hot_routes') { 'routes' } else { 'unknown' }; ` +
    `      try { $p = Get-Process -Id $c.ProcessId -ErrorAction Stop; $out += [pscustomobject]@{ Id=$p.Id; Name=$p.ProcessName; Role=$role; WorkingSet64=$p.WorkingSet64; PrivateMemorySize64=$p.PrivateMemorySize64 } } catch {} ` +
    `    } ` +
    `  } ` +
    `} catch {}; ` +
    `if ($out.Count -eq 0) { '[]' } else { ConvertTo-Json -InputObject @($out) -Compress }`;
  const result = spawnSync(
    "powershell.exe",
    ["-NoProfile", "-Command", script],
    { encoding: "utf8", windowsHide: true },
  );
  const text = (result.stdout ?? "").trim();
  if (!text) return [];
  try {
    const value = JSON.parse(text);
    const list = Array.isArray(value) ? value : [value];
    return list
      .map((item) => ({
        pid: item.Id,
        name: item.Name,
        role: item.Role,
        working_set_bytes: item.WorkingSet64,
        private_bytes: item.PrivateMemorySize64,
      }))
      .sort((a, b) => a.pid - b.pid);
  } catch {
    return [];
  }
}

function workerMemorySummary(processes) {
  return {
    processes,
    count: processes.length,
    working_set_bytes: processes.reduce((sum, item) => sum + item.working_set_bytes, 0),
    private_bytes: processes.reduce((sum, item) => sum + item.private_bytes, 0),
    working_set_mib: round(
      processes.reduce((sum, item) => sum + item.working_set_bytes, 0) / 1024 ** 2,
      2,
    ),
    private_mib: round(
      processes.reduce((sum, item) => sum + item.private_bytes, 0) / 1024 ** 2,
      2,
    ),
  };
}

function memoryDelta(before, after) {
  return {
    before,
    after,
    delta_working_set_bytes: after.working_set_bytes - before.working_set_bytes,
    delta_private_bytes: after.private_bytes - before.private_bytes,
    delta_working_set_mib: round(
      (after.working_set_bytes - before.working_set_bytes) / 1024 ** 2,
      2,
    ),
    delta_private_mib: round(
      (after.private_bytes - before.private_bytes) / 1024 ** 2,
      2,
    ),
  };
}

// ---------------------------------------------------------------------------
// Soak phases
// ---------------------------------------------------------------------------

async function failedBuildCheck(port, logs, options, state, devPid) {
  const before = await getJson(port, "/__hotreload/status");
  const oldEdition = state.edition;
  const cursor = logs.length;
  const saveStarted = Date.now();
  const workersBefore = findWorkerProcesses(devPid);
  const broken = `${sourceWithEdition(oldEdition)}\ncompile_error!("reload-soak-check");\n`;
  atomicWrite(HOME_RS, broken);
  const failed = await waitForStatus(
    port,
    "the broken build to report its error",
    options.timeoutMs,
    (status) =>
      status.building === false &&
      typeof status.error === "string" &&
      status.error.includes("reload-soak-check"),
    logs,
  );
  const failureMs = Date.now() - saveStarted;
  const fullRetries = logs
    .slice(cursor)
    .filter((entry) => entry.text.includes("[iron dev timing] full rebuild:")).length;
  const workersAfterFailure = findWorkerProcesses(devPid);
  const controllerBefore = workersBefore.find((item) => item.role === "controller") ?? null;
  const controllerAfterFailure =
    workersAfterFailure.find((item) => item.role === "controller") ?? null;
  const page = await httpGet(port, "/", { timeoutMs: 2000 });
  const detail = {
    passed: false,
    failure_ms: round(failureMs, 1),
    generation_before: before.generation,
    generation_after: failed.generation,
    old_generation_status: page.status,
    old_generation_edition_served:
      page.status === 200 && page.body.includes(oldEdition),
    error_reported:
      typeof failed.error === "string" && failed.error.includes("reload-soak-check"),
    building: failed.building,
    full_plugin_retry: fullRetries > 0,
    full_plugin_retries: fullRetries,
    controller_worker_before: controllerBefore?.pid ?? null,
    controller_worker_after_failure: controllerAfterFailure?.pid ?? null,
    replacement_prestarted:
      controllerBefore !== null &&
      controllerAfterFailure !== null &&
      controllerBefore.pid !== controllerAfterFailure.pid,
  };
  detail.passed =
    detail.generation_after === detail.generation_before &&
    detail.old_generation_edition_served &&
    detail.error_reported &&
    detail.building === false &&
    !detail.full_plugin_retry &&
    detail.replacement_prestarted;
  if (!detail.passed) {
    throw new Error(`failed-build-keeps-old failed: ${JSON.stringify(detail)}`);
  }

  const recoveryEdition = `soak-recovered-${round(performance.now(), 0)}`;
  const recoveryCursor = logs.length;
  const recoverySave = Date.now();
  atomicWrite(HOME_RS, sourceWithEdition(recoveryEdition));
  const reload = await waitReload(logs, recoveryCursor, options.timeoutMs);
  await settleHotEvidence(reload, logs);
  await waitForPage(port, recoveryEdition, logs, 30_000);
  const after = await getJson(port, "/__hotreload/status");
  const workersAfterRecovery = findWorkerProcesses(devPid);
  const controllerAfterRecovery =
    workersAfterRecovery.find((item) => item.role === "controller") ?? null;
  detail.recovery = {
    edition: recoveryEdition,
    recovery_ms: round(reload.ready.at - recoverySave, 1),
    rebuild_ms: round(reload.rebuild_ms, 1),
    rebuild_path: reloadKind(reload),
    generation_after: after.generation,
    error_cleared: after.error === null,
    recovery_worker_pid: controllerAfterRecovery?.pid ?? null,
    used_prestarted_worker:
      controllerAfterRecovery !== null &&
      controllerAfterRecovery.pid === detail.controller_worker_after_failure,
  };
  detail.passed =
    detail.passed &&
    after.generation > failed.generation &&
    after.error === null &&
    reload.hot_path &&
    reload.hot_label === "controller" &&
    detail.recovery.used_prestarted_worker;
  if (!detail.passed) {
    throw new Error(`failed-build recovery failed: ${JSON.stringify(detail)}`);
  }
  state.edition = recoveryEdition;
  state.generation = after.generation;
  return detail;
}

function variedEdition(prefix, index) {
  const pad = String(index).padStart(2, "0");
  return `${prefix}-${pad}${index % 2 === 0 ? "-long" : ""}`;
}

async function controllerReloadsCheck(port, logs, options, state) {
  const before = await getJson(port, "/__hotreload/status");
  const rows = [];
  for (let index = 1; index <= 15; index += 1) {
    const edition = variedEdition("soak-ctl", index);
    const cursor = logs.length;
    const saveAt = Date.now();
    atomicWrite(HOME_RS, sourceWithEdition(edition));
    const reload = await waitReload(logs, cursor, options.timeoutMs);
    await settleHotEvidence(reload, logs);
    await waitForPage(port, edition, logs, 30_000);
    const kind = reloadKind(reload);
    if (kind !== "hot-compile" || reload.hot_label !== "controller" || !(reload.hot_compile_ms > 0)) {
      throw new Error(
        `controller reload ${index} did not take the rustc hot slice: ` +
          `${JSON.stringify({ kind, label: reload.hot_label, compile_ms: reload.hot_compile_ms, rebuild_ms: reload.rebuild_ms })}`,
      );
    }
    rows.push({
      edition,
      reload_ms: round(reload.ready.at - saveAt, 1),
      rebuild_ms: round(reload.rebuild_ms, 1),
      compile_ms: reload.hot_compile_ms,
      swap_warm_first_request_ms: round(reload.swap_warm_first_request_ms, 1),
      rebuild_path: kind,
    });
    state.edition = edition;
  }
  const after = await getJson(port, "/__hotreload/status");
  const detail = {
    passed: false,
    controller_reloads: rows.length,
    generation_before: before.generation,
    generation_after: after.generation,
    reload_ms: summary(rows.map((row) => row.reload_ms)),
    rebuild_ms: summary(rows.map((row) => row.rebuild_ms)),
    reload_paths: rows.map((row) => row.rebuild_path),
    raw_reloads: rows,
  };
  detail.passed =
    detail.generation_after === detail.generation_before + rows.length &&
    rows.every((row) => row.rebuild_path === "hot-compile");
  if (!detail.passed) {
    throw new Error(`controller reload check failed: ${JSON.stringify(detail)}`);
  }
  state.generation = after.generation;
  return detail;
}

async function concurrentRequestsCheck(port, logs, options, state) {
  const before = await getJson(port, "/__hotreload/status");
  const allowed = [state.edition];
  const stats = {
    requests: 0,
    failures: [],
    editions: new Map(),
  };
  const recordFailure = (entry) => {
    stats.requests += 1;
    if (stats.failures.length < 20) stats.failures.push(entry);
  };
  let running = true;
  const workers = Array.from({ length: options.workers }, async () => {
    while (running) {
      try {
        const response = await httpGet(port, "/", { timeoutMs: 2000 });
        if (response.status !== 200) {
          recordFailure({ status: response.status, reason: "non-200" });
          continue;
        }
        const edition = allowed.find((candidate) => response.body.includes(candidate));
        if (
          !edition ||
          !response.body.includes("Reference notes") ||
          !response.body.includes(READY_TITLE)
        ) {
          recordFailure({
            status: response.status,
            reason: "bad-body",
            edition: edition ?? null,
          });
          continue;
        }
        stats.requests += 1;
        stats.editions.set(edition, (stats.editions.get(edition) ?? 0) + 1);
      } catch (error) {
        recordFailure({ status: null, reason: error.message });
      }
    }
  });
  await sleep(50);

  const rows = [];
  for (let index = 1; index <= 15; index += 1) {
    const expectedKind = index % 2 === 1 ? "hot-compile" : "literal-patch";
    let edition;
    if (expectedKind === "hot-compile") {
      edition = variedEdition("soak-cc", index);
      while (edition.length === state.edition.length) edition += "z";
    } else {
      edition = sameLengthVariant(state.edition);
    }
    allowed.push(edition);
    const cursor = logs.length;
    const saveAt = Date.now();
    atomicWrite(HOME_RS, sourceWithEdition(edition));
    const reload = await waitReload(logs, cursor, options.timeoutMs);
    await settleHotEvidence(reload, logs);
    await waitForPage(port, edition, logs, 30_000);
    const kind = reloadKind(reload);
    const pathOk =
      kind === expectedKind &&
      reload.hot_label === "controller" &&
      (expectedKind === "hot-compile"
        ? reload.hot_compile_ms > 0
        : reload.literal_patch_ms > 0);
    if (!pathOk) {
      throw new Error(
        `concurrent reload ${index} did not take ${expectedKind}: ` +
          `${JSON.stringify({ kind, label: reload.hot_label, literal_ms: reload.literal_patch_ms, compile_ms: reload.hot_compile_ms, rebuild_ms: reload.rebuild_ms })}`,
      );
    }
    rows.push({
      edition,
      reload_ms: round(reload.ready.at - saveAt, 1),
      rebuild_ms: round(reload.rebuild_ms, 1),
      compile_ms: reload.hot_compile_ms,
      literal_patch_ms: reload.literal_patch_ms,
      swap_warm_first_request_ms: round(reload.swap_warm_first_request_ms, 1),
      rebuild_path: kind,
    });
    state.edition = edition;
  }
  running = false;
  await Promise.all(workers);

  const after = await getJson(port, "/__hotreload/status");
  const hotCompileCount = rows.filter((row) => row.rebuild_path === "hot-compile").length;
  const literalPatchCount = rows.filter((row) => row.rebuild_path === "literal-patch").length;
  const hotRows = rows.filter((row) => row.rebuild_path === "hot-compile");
  const literalRows = rows.filter((row) => row.rebuild_path === "literal-patch");
  const detail = {
    passed: false,
    reloads: rows.length,
    generation_before: before.generation,
    generation_after: after.generation,
    hot_compile_reloads: hotCompileCount,
    literal_patch_reloads: literalPatchCount,
    workers: options.workers,
    requests: stats.requests,
    bad_responses: stats.failures.length,
    sample_failures: stats.failures,
    editions_seen: stats.editions.size,
    counts_by_edition: Object.fromEntries(stats.editions),
    reload_ms: summary(rows.map((row) => row.reload_ms)),
    rebuild_ms: summary(rows.map((row) => row.rebuild_ms)),
    hot_compile_reload_ms: summary(hotRows.map((row) => row.reload_ms)),
    hot_compile_compile_ms: summary(hotRows.map((row) => row.compile_ms)),
    literal_reload_ms: summary(literalRows.map((row) => row.reload_ms)),
    raw_reloads: rows,
  };
  detail.passed =
    detail.generation_after === detail.generation_before + rows.length &&
    hotCompileCount === 8 &&
    literalPatchCount === 7 &&
    rows.every((row) => row.rebuild_path === "hot-compile" || row.rebuild_path === "literal-patch") &&
    stats.requests > 0 &&
    stats.failures.length === 0 &&
    stats.editions.size >= 2;
  if (!detail.passed) {
    throw new Error(`concurrent requests check failed: ${JSON.stringify(detail)}`);
  }
  state.generation = after.generation;
  return detail;
}

async function literalReloadsCheck(port, logs, options, state) {
  const before = await getJson(port, "/__hotreload/status");
  const rows = [];
  for (let index = 1; index <= 15; index += 1) {
    const edition = sameLengthVariant(state.edition);
    const cursor = logs.length;
    const saveAt = Date.now();
    atomicWrite(HOME_RS, sourceWithEdition(edition));
    const reload = await waitReload(logs, cursor, options.timeoutMs);
    await settleHotEvidence(reload, logs);
    await waitForPage(port, edition, logs, 30_000);
    const kind = reloadKind(reload);
    if (kind !== "literal-patch" || reload.hot_label !== "controller" || !(reload.literal_patch_ms > 0)) {
      throw new Error(
        `literal reload ${index} did not take the literal fast path: ` +
          `${JSON.stringify({ kind, label: reload.hot_label, literal_ms: reload.literal_patch_ms, compile_ms: reload.hot_compile_ms, rebuild_ms: reload.rebuild_ms })}`,
      );
    }
    rows.push({
      edition,
      reload_ms: round(reload.ready.at - saveAt, 1),
      rebuild_ms: round(reload.rebuild_ms, 1),
      literal_patch_ms: reload.literal_patch_ms,
      swap_warm_first_request_ms: round(reload.swap_warm_first_request_ms, 1),
      rebuild_path: kind,
    });
    state.edition = edition;
  }
  const after = await getJson(port, "/__hotreload/status");
  const detail = {
    passed: false,
    literal_reloads: rows.length,
    generation_before: before.generation,
    generation_after: after.generation,
    reload_ms: summary(rows.map((row) => row.reload_ms)),
    rebuild_ms: summary(rows.map((row) => row.rebuild_ms)),
    literal_patch_ms: summary(rows.map((row) => row.literal_patch_ms)),
    reload_paths: rows.map((row) => row.rebuild_path),
    raw_reloads: rows,
  };
  detail.passed =
    detail.generation_after === detail.generation_before + rows.length &&
    rows.every((row) => row.rebuild_path === "literal-patch");
  if (!detail.passed) {
    throw new Error(`literal fast-path check failed: ${JSON.stringify(detail)}`);
  }
  state.generation = after.generation;
  return detail;
}

async function rapidSavesCheck(port, logs, options, state) {
  const before = await getJson(port, "/__hotreload/status");
  const editionA = `soak-rapid-1-${state.edition.length % 2 === 0 ? "aa" : "aaaa"}`;
  const editionB = `soak-rapid-2-${state.edition.length % 2 === 0 ? "bbbbbb" : "b"}`;
  const editionC = `soak-rapid-3-final`;
  const started = Date.now();
  atomicWrite(HOME_RS, sourceWithEdition(editionA));
  await sleep(25);
  atomicWrite(HOME_RS, sourceWithEdition(editionB));
  await sleep(25);
  const lastSave = Date.now();
  atomicWrite(HOME_RS, sourceWithEdition(editionC));
  await waitForPage(port, editionC, logs, options.timeoutMs);
  const converged = await waitForStatus(
    port,
    "the rapid saves to settle",
    options.timeoutMs,
    (status) => status.building === false && status.error === null,
    logs,
  );
  const convergenceMs = Date.now() - lastSave;
  await sleep(250);
  const page = await httpGet(port, "/", { timeoutMs: 2000 });
  const after = await getJson(port, "/__hotreload/status");
  const detail = {
    passed: false,
    saves: 3,
    interval_ms: 25,
    editions: [editionA, editionB, editionC],
    converged_edition: editionC,
    convergence_ms: round(convergenceMs, 1),
    total_ms: round(Date.now() - started, 1),
    generation_before: before.generation,
    generation_after: after.generation,
    settled_edition_after_250_ms:
      page.status === 200 && page.body.includes(editionC) ? editionC : null,
    settled_building: after.building,
    error: converged.error,
  };
  detail.passed =
    detail.settled_edition_after_250_ms === editionC &&
    after.error === null &&
    after.building === false &&
    after.generation > before.generation;
  if (!detail.passed) {
    throw new Error(`rapid-saves check failed: ${JSON.stringify(detail)}`);
  }
  state.edition = editionC;
  state.generation = after.generation;
  return detail;
}

async function routeReload(port, logs, options, source, action) {
  const cursor = logs.length;
  const saveAt = Date.now();
  atomicWrite(ROUTES_DATA, source);
  const reload = await waitDataReload(logs, cursor, options.timeoutMs);
  const kind = reloadKind(reload);
  if (kind !== "data-load" || reload.hot_label !== "routes-data") {
    throw new Error(
      `route ${action} did not take the route data lane: ` +
        `${JSON.stringify({ kind, label: reload.hot_label, load_swap_ms: reload.load_swap_ms })}`,
    );
  }
  return {
    action,
    save_at: saveAt,
    reload,
    rebuild_path: kind,
    reload_ms: round(reload.loaded.at - saveAt, 1),
    rebuild_ms: round(reload.load_swap_ms, 1),
    compile_ms: null,
  };
}

async function routeAddRemoveCheck(port, logs, options, state) {
  const before = await getJson(port, "/__hotreload/status");
  const added = await routeReload(
    port,
    logs,
    options,
    sourceWithRoutes([ABOUT_ROUTE]),
    "add",
  );
  const about = await waitForPage(port, state.edition, logs, 30_000, "/about");
  const root = await waitForPage(port, state.edition, logs, 30_000, "/");
  const afterAdd = await getJson(port, "/__hotreload/status");

  const removed = await routeReload(
    port,
    logs,
    options,
    ORIGINAL_ROUTES,
    "remove",
  );
  const deadline = Date.now() + 10_000;
  let aboutGone = false;
  while (Date.now() < deadline) {
    const response = await httpGet(port, "/about", { timeoutMs: 2000 });
    if (response.status === 404) {
      aboutGone = true;
      break;
    }
    await sleep(10);
  }
  const rootAfter = await waitForPage(port, state.edition, logs, 30_000, "/");
  const afterRemove = await getJson(port, "/__hotreload/status");

  const detail = {
    passed: false,
    edition: state.edition,
    add: {
      reload_ms: added.reload_ms,
      rebuild_ms: added.rebuild_ms,
      compile_ms: added.compile_ms,
      rebuild_path: added.rebuild_path,
      about_status: about.status,
      about_served_edition: about.body.includes(state.edition),
      root_status: root.status,
      generation_after: afterAdd.generation,
    },
    remove: {
      reload_ms: removed.reload_ms,
      rebuild_ms: removed.rebuild_ms,
      compile_ms: removed.compile_ms,
      rebuild_path: removed.rebuild_path,
      about_gone: aboutGone,
      root_status: rootAfter.status,
      generation_after: afterRemove.generation,
    },
    generation_before: before.generation,
  };
  detail.passed =
    detail.add.about_status === 200 &&
    detail.add.about_served_edition &&
    detail.add.root_status === 200 &&
    detail.remove.about_gone &&
    detail.remove.root_status === 200 &&
    afterAdd.generation === before.generation + 1 &&
    afterRemove.generation === afterAdd.generation + 1;
  if (!detail.passed) {
    throw new Error(`route add/remove check failed: ${JSON.stringify(detail)}`);
  }
  state.generation = afterRemove.generation;
  return detail;
}

async function controllerThenRouteCheck(port, logs, options, state) {
  const before = await getJson(port, "/__hotreload/status");
  let edition = `soak-after-controller-${state.edition.length % 2 === 0 ? "longer" : "x"}`;
  while (edition.length === state.edition.length) edition += "z";
  const cursor = logs.length;
  const saveAt = Date.now();
  atomicWrite(HOME_RS, sourceWithEdition(edition));
  const reload = await waitReload(logs, cursor, options.timeoutMs);
  await settleHotEvidence(reload, logs);
  await waitForPage(port, edition, logs, 30_000);
  if (reloadKind(reload) !== "hot-compile" || reload.hot_label !== "controller") {
    throw new Error(
      `controller edit before route edit did not take the controller hot slice: ` +
        `${JSON.stringify({ kind: reloadKind(reload), label: reload.hot_label })}`,
    );
  }
  state.edition = edition;
  const afterController = await getJson(port, "/__hotreload/status");

  const added = await routeReload(
    port,
    logs,
    options,
    sourceWithRoutes([ABOUT_ROUTE]),
    "add-after-controller",
  );
  const about = await waitForPage(port, edition, logs, 30_000, "/about");
  const removed = await routeReload(
    port,
    logs,
    options,
    ORIGINAL_ROUTES,
    "remove-after-controller",
  );
  const deadline = Date.now() + 10_000;
  let aboutGone = false;
  while (Date.now() < deadline) {
    const response = await httpGet(port, "/about", { timeoutMs: 2000 });
    if (response.status === 404) {
      aboutGone = true;
      break;
    }
    await sleep(10);
  }
  const root = await waitForPage(port, edition, logs, 30_000, "/");
  const after = await getJson(port, "/__hotreload/status");
  const detail = {
    passed: false,
    edition,
    controller_edit: {
      reload_ms: round(reload.ready.at - saveAt, 1),
      rebuild_ms: round(reload.rebuild_ms, 1),
      rebuild_path: reloadKind(reload),
    },
    route_add: {
      reload_ms: added.reload_ms,
      rebuild_ms: added.rebuild_ms,
      compile_ms: added.compile_ms,
      rebuild_path: added.rebuild_path,
      about_status: about.status,
      about_served_edition: about.body.includes(edition),
    },
    route_remove: {
      reload_ms: removed.reload_ms,
      rebuild_ms: removed.rebuild_ms,
      compile_ms: removed.compile_ms,
      rebuild_path: removed.rebuild_path,
      about_gone: aboutGone,
      root_status: root.status,
    },
    generation_before: before.generation,
    generation_after_controller: afterController.generation,
    generation_after: after.generation,
  };
  detail.passed =
    detail.route_add.about_status === 200 &&
    detail.route_add.about_served_edition &&
    detail.route_remove.about_gone &&
    detail.route_remove.root_status === 200 &&
    afterController.generation === before.generation + 1 &&
    after.generation === afterController.generation + 2;
  if (!detail.passed) {
    throw new Error(`route-after-controller check failed: ${JSON.stringify(detail)}`);
  }
  state.generation = after.generation;
  return detail;
}

async function memorySoakCheck(port, logs, options, state, hostPid, devPid) {
  const phaseStarted = Date.now();
  const before = await getJson(port, "/__hotreload/status");
  const memoryBefore = hostMemoryByPid(hostPid);
  if (!memoryBefore) {
    throw new Error(`could not read memory for the thin host pid ${hostPid}`);
  }
  const workersBefore = findWorkerProcesses(devPid);
  const controllerWorker = workersBefore.find((item) => item.role === "controller");
  const routeWorker = workersBefore.find((item) => item.role === "routes");
  if (!controllerWorker || !routeWorker || workersBefore.length !== 2) {
    throw new Error(
      `expected two hot-slice workers (controller and routes) before the memory soak, found ${JSON.stringify(workersBefore)}`,
    );
  }
  const rows = [];
  for (let index = 1; index <= 15; index += 1) {
    let hotEdition = `soak-mem-${String(index).padStart(2, "0")}-hot`;
    while (hotEdition.length === state.edition.length) hotEdition += "z";
    {
      const cursor = logs.length;
      const saveAt = Date.now();
      atomicWrite(HOME_RS, sourceWithEdition(hotEdition));
      const reload = await waitReload(logs, cursor, options.timeoutMs);
      await settleHotEvidence(reload, logs);
      await waitForPage(port, hotEdition, logs, 30_000);
      const kind = reloadKind(reload);
      if (kind !== "hot-compile" || reload.hot_label !== "controller") {
        throw new Error(
          `memory generation ${rows.length + 1} did not take hot-compile: ${JSON.stringify({ kind, label: reload.hot_label })}`,
        );
      }
      rows.push({
        generation: rows.length + 1,
        edition: hotEdition,
        rebuild_path: kind,
        reload_ms: round(reload.ready.at - saveAt, 1),
        rebuild_ms: round(reload.rebuild_ms, 1),
        compile_ms: reload.hot_compile_ms,
        literal_patch_ms: reload.literal_patch_ms,
      });
      state.edition = hotEdition;
    }
    const literalEdition = sameLengthVariant(state.edition);
    {
      const cursor = logs.length;
      const saveAt = Date.now();
      atomicWrite(HOME_RS, sourceWithEdition(literalEdition));
      const reload = await waitReload(logs, cursor, options.timeoutMs);
      await settleHotEvidence(reload, logs);
      await waitForPage(port, literalEdition, logs, 30_000);
      const kind = reloadKind(reload);
      if (kind !== "literal-patch" || reload.hot_label !== "controller") {
        throw new Error(
          `memory generation ${rows.length + 1} did not take literal-patch: ${JSON.stringify({ kind, label: reload.hot_label })}`,
        );
      }
      rows.push({
        generation: rows.length + 1,
        edition: literalEdition,
        rebuild_path: kind,
        reload_ms: round(reload.ready.at - saveAt, 1),
        rebuild_ms: round(reload.rebuild_ms, 1),
        compile_ms: reload.hot_compile_ms,
        literal_patch_ms: reload.literal_patch_ms,
      });
      state.edition = literalEdition;
    }
  }
  await sleep(250);
  const memoryAfter = hostMemoryByPid(hostPid);
  if (!memoryAfter) {
    throw new Error(`thin host pid ${hostPid} disappeared during the memory soak`);
  }
  const after = await getJson(port, "/__hotreload/status");
  const workersAfter = findWorkerProcesses(devPid);
  const workersBeforeSummary = workerMemorySummary(workersBefore);
  const workersAfterSummary = workerMemorySummary(workersAfter);
  const workerDeltaWorking =
    workersAfterSummary.working_set_bytes - workersBeforeSummary.working_set_bytes;
  const workerDeltaPrivate =
    workersAfterSummary.private_bytes - workersBeforeSummary.private_bytes;
  const sameWorkerPids =
    workersBefore.length === workersAfter.length &&
    workersBefore.every((item) =>
      workersAfter.some(
        (afterItem) => afterItem.pid === item.pid && afterItem.role === item.role,
      ),
    );
  const maxDelta = 64 * 1024 * 1024;
  const memory = memoryDelta(memoryBefore, memoryAfter);
  const combined = {
    before_working_set_bytes:
      memoryBefore.working_set_bytes + workersBeforeSummary.working_set_bytes,
    after_working_set_bytes:
      memoryAfter.working_set_bytes + workersAfterSummary.working_set_bytes,
    before_private_bytes: memoryBefore.private_bytes + workersBeforeSummary.private_bytes,
    after_private_bytes: memoryAfter.private_bytes + workersAfterSummary.private_bytes,
    delta_working_set_bytes:
      memory.delta_working_set_bytes + workerDeltaWorking,
    delta_private_bytes: memory.delta_private_bytes + workerDeltaPrivate,
    delta_working_set_mib: round(
      (memory.delta_working_set_bytes + workerDeltaWorking) / 1024 ** 2,
      2,
    ),
    delta_private_mib: round(
      (memory.delta_private_bytes + workerDeltaPrivate) / 1024 ** 2,
      2,
    ),
  };
  combined.within_64_mib =
    Math.abs(combined.delta_working_set_bytes) <= maxDelta &&
    Math.abs(combined.delta_private_bytes) <= maxDelta;
  const hotCompileCount = rows.filter((row) => row.rebuild_path === "hot-compile").length;
  const literalPatchCount = rows.filter((row) => row.rebuild_path === "literal-patch").length;
  const workerRoles = workersBefore.map((item) => item.role).sort();
  const detail = {
    passed: false,
    duration_ms: round(Date.now() - phaseStarted, 1),
    generations: rows.length,
    generation_before: before.generation,
    generation_after: after.generation,
    hot_compile_count: hotCompileCount,
    literal_patch_count: literalPatchCount,
    same_host_and_hot_slot: {
      same_host_pid: memoryAfter.pid === memoryBefore.pid,
      all_hot_slot: rows.every((row) => row.rebuild_path !== "fallback"),
      note: "indirect evidence only: same host pid and every generation on the hot-slot path; the host does not log a direct scaffold cache hit",
    },
    host_pid: hostPid,
    host_workers: {
      roles: workerRoles,
      same_pids: sameWorkerPids,
      before: workersBeforeSummary,
      after: workersAfterSummary,
      delta_working_set_bytes: workerDeltaWorking,
      delta_private_bytes: workerDeltaPrivate,
      delta_working_set_mib: round(workerDeltaWorking / 1024 ** 2, 2),
      delta_private_mib: round(workerDeltaPrivate / 1024 ** 2, 2),
      within_64_mib:
        Math.abs(workerDeltaWorking) <= maxDelta &&
        Math.abs(workerDeltaPrivate) <= maxDelta,
    },
    combined_memory: combined,
    memory,
    memory_within_64_mib:
      Math.abs(memory.delta_working_set_bytes) <= maxDelta &&
      Math.abs(memory.delta_private_bytes) <= maxDelta,
    memory_reloads: summary(rows.map((row) => row.reload_ms)),
    raw_reloads: rows,
  };
  detail.passed =
    detail.generation_after === detail.generation_before + rows.length &&
    hotCompileCount === 15 &&
    literalPatchCount === 15 &&
    detail.same_host_and_hot_slot.same_host_pid &&
    detail.same_host_and_hot_slot.all_hot_slot &&
    detail.memory_within_64_mib &&
    sameWorkerPids &&
    detail.host_workers.within_64_mib &&
    combined.within_64_mib &&
    workerRoles.join(",") === "controller,routes" &&
    after.error === null;
  if (!detail.passed) {
    throw new Error(`memory soak failed: ${JSON.stringify(detail)}`);
  }
  state.generation = after.generation;
  return detail;
}

async function workerIdleCheck(port, logs, options, state, hostPid, devPid) {
  const phaseStarted = Date.now();
  const before = await getJson(port, "/__hotreload/status");
  const workersBefore = findWorkerProcesses(devPid);
  const workersBeforeSummary = workerMemorySummary(workersBefore);
  const controllerBefore =
    workersBefore.find((item) => item.role === "controller") ?? null;
  const idleStarted = Date.now();
  const idleDeadline = idleStarted + options.workerIdleMs + 6_000;
  let workersAfterIdle = workersBefore;
  while (Date.now() < idleDeadline) {
    workersAfterIdle = findWorkerProcesses(devPid);
    if (workersAfterIdle.length === 0) break;
    await sleep(100);
  }
  const idleStoppedMs = Date.now() - idleStarted;
  const workersAfterIdleSummary = workerMemorySummary(workersAfterIdle);
  const pageAfterIdle = await httpGet(port, "/", { timeoutMs: 2000 });
  const statusAfterIdle = await getJson(port, "/__hotreload/status");

  let edition = `soak-idle-${state.edition.length % 2 === 0 ? "longer" : "x"}`;
  while (edition.length === state.edition.length) edition += "z";
  const cursor = logs.length;
  const saveAt = Date.now();
  atomicWrite(HOME_RS, sourceWithEdition(edition));
  const reload = await waitReload(logs, cursor, options.timeoutMs);
  await settleHotEvidence(reload, logs);
  await waitForPage(port, edition, logs, 30_000);
  const afterRestart = await getJson(port, "/__hotreload/status");
  const workersAfterRestart = findWorkerProcesses(devPid);
  const controllerAfterRestart =
    workersAfterRestart.find((item) => item.role === "controller") ?? null;
  const beforeRoles = workersBefore.map((item) => item.role).sort().join(",");
  const detail = {
    passed: false,
    duration_ms: round(Date.now() - phaseStarted, 1),
    idle_timeout_ms: options.workerIdleMs,
    worker_roles_before: beforeRoles,
    workers_before: workersBeforeSummary,
    workers_after_idle: workersAfterIdleSummary,
    idle_stopped_ms: round(idleStoppedMs, 1),
    host_served_after_idle:
      pageAfterIdle.status === 200 && pageAfterIdle.body.includes(state.edition),
    host_pid_after_idle: hostPid,
    generation_after_idle: statusAfterIdle.generation,
    error_after_idle: statusAfterIdle.error,
    restart: {
      edition,
      reload_ms: round(reload.ready.at - saveAt, 1),
      rebuild_ms: round(reload.rebuild_ms, 1),
      compile_ms: reload.hot_compile_ms,
      rebuild_path: reloadKind(reload),
      hot_label: reload.hot_label,
      workers_after: workerMemorySummary(workersAfterRestart),
      new_controller_worker_pid: controllerAfterRestart?.pid ?? null,
      generation_after: afterRestart.generation,
      error_cleared: afterRestart.error === null,
    },
  };
  detail.restart.used_new_worker =
    controllerBefore !== null &&
    controllerAfterRestart !== null &&
    controllerAfterRestart.pid !== controllerBefore.pid;
  detail.passed =
    workersBefore.length === 2 &&
    beforeRoles === "controller,routes" &&
    workersBeforeSummary.working_set_mib > 0 &&
    workersAfterIdle.length === 0 &&
    detail.host_served_after_idle &&
    statusAfterIdle.generation === before.generation &&
    statusAfterIdle.error === null &&
    reloadKind(reload) === "hot-compile" &&
    reload.hot_label === "controller" &&
    reload.hot_compile_ms > 0 &&
    workersAfterRestart.length === 1 &&
    detail.restart.used_new_worker &&
    afterRestart.generation === before.generation + 1 &&
    afterRestart.error === null;
  if (!detail.passed) {
    throw new Error(`worker idle lifecycle check failed: ${JSON.stringify(detail)}`);
  }
  state.edition = edition;
  state.generation = afterRestart.generation;
  return detail;
}

async function duplicateRouteCheck(port, logs, options, state) {
  const before = await getJson(port, "/__hotreload/status");
  const oldEdition = state.edition;
  const duplicateSource = sourceWithRoutes([ABOUT_ROUTE, ABOUT_ROUTE]);
  const cursor = logs.length;
  const saveAt = Date.now();
  atomicWrite(ROUTES_DATA, duplicateSource);
  const failed = await waitForStatus(
    port,
    "the duplicate-route activation to fail",
    options.timeoutMs,
    (status) =>
      status.building === false &&
      typeof status.error === "string" &&
      status.error.length > 0,
    logs,
  );
  const failedAt = Date.now();
  const page = await httpGet(port, "/", { timeoutMs: 2000 });
  const about = await httpGet(port, "/about", { timeoutMs: 2000 });
  const hotFailureLogged = logs
    .slice(cursor)
    .some((entry) =>
      entry.text.includes("hot activation failed; rebuilding the full plugin") ||
      entry.text.includes("duplicate route"),
    );
  const detail = {
    passed: false,
    edition: oldEdition,
    generation_before: before.generation,
    generation_after: failed.generation,
    old_generation_status: page.status,
    old_generation_edition_served:
      page.status === 200 && page.body.includes(oldEdition),
    about_status: about.status,
    no_about_installed: about.status === 404,
    error_reported:
      typeof failed.error === "string" && failed.error.length > 0,
    error_sample: typeof failed.error === "string" ? failed.error.slice(0, 200) : null,
    hot_failure_logged: hotFailureLogged,
    failure_ms: round(failedAt - saveAt, 1),
  };
  detail.passed =
    detail.generation_after === detail.generation_before &&
    detail.old_generation_edition_served &&
    detail.no_about_installed &&
    detail.error_reported &&
    detail.hot_failure_logged;
  if (!detail.passed) {
    throw new Error(`duplicate-route failure check failed: ${JSON.stringify(detail)}`);
  }

  const recoveryCursor = logs.length;
  const recoverySave = Date.now();
  atomicWrite(ROUTES_DATA, ORIGINAL_ROUTES);
  const recovery = await waitDataReload(logs, recoveryCursor, options.timeoutMs);
  await waitForPage(port, oldEdition, logs, 30_000, "/");
  const recovered = await getJson(port, "/__hotreload/status");
  detail.recovery = {
    recovery_ms: round(recovery.loaded.at - recoverySave, 1),
    rebuild_ms: round(recovery.load_swap_ms, 1),
    rebuild_path: reloadKind(recovery),
    hot_path: recovery.hot_path,
    generation_after: recovered.generation,
    error_cleared: recovered.error === null,
  };
  detail.passed =
    detail.passed &&
    recovered.generation === before.generation + 1 &&
    recovered.error === null;
  if (!detail.passed) {
    throw new Error(`duplicate-route recovery failed: ${JSON.stringify(detail)}`);
  }

  const addCursor = logs.length;
  const addSave = Date.now();
  atomicWrite(ROUTES_DATA, sourceWithRoutes([ABOUT_ROUTE]));
  const addReload = await waitDataReload(logs, addCursor, options.timeoutMs);
  const aboutAfter = await waitForPage(port, oldEdition, logs, 30_000, "/about");
  const afterAdd = await getJson(port, "/__hotreload/status");
  detail.recovery.route_add_after_recovery = {
    reload_ms: round(addReload.loaded.at - addSave, 1),
    rebuild_ms: round(addReload.rebuild_ms, 1),
    rebuild_path: reloadKind(addReload),
    about_status: aboutAfter.status,
    about_served_edition: aboutAfter.body.includes(oldEdition),
    generation_after: afterAdd.generation,
  };
  detail.passed =
    detail.passed &&
    detail.recovery.route_add_after_recovery.about_status === 200 &&
    detail.recovery.route_add_after_recovery.about_served_edition &&
    afterAdd.generation > recovered.generation;
  if (!detail.passed) {
    throw new Error(`post-recovery route add failed: ${JSON.stringify(detail)}`);
  }
  state.generation = afterAdd.generation;
  return detail;
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

async function main() {
  const options = parseArgs(process.argv.slice(2));
  if (!ORIGINAL_MARKER || !ORIGINAL_EDITION || !EDITION_LINE.test(ORIGINAL_HOME)) {
    throw new Error(`could not read the EDITION marker from ${HOME_RS}`);
  }
  if (!ORIGINAL_ROUTES.includes(ROUTE_MARKER)) {
    throw new Error(`could not read the route marker from ${ROUTES_DATA}`);
  }

  const startedAt = new Date().toISOString();
  const startedMs = Date.now();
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
      join(
        workspaceTarget,
        "debug",
        process.platform === "win32" ? "reference.exe" : "reference",
      ),
    )
  ) {
    throw new Error("the reference binary is missing; run cargo build -p reference first");
  }

  const tempRoot = mkdtempSync(join(os.tmpdir(), "iron-reload-soak-"));
  const dbPath = join(tempRoot, "dev.sqlite3");
  const port = await freePort();
  const baseUrl = `http://127.0.0.1:${port}`;
  const logs = [];
  let dev = null;
  let restored = false;
  let restoreError = null;
  const restore = () => {
    if (restored) return;
    restored = true;
    try {
      atomicWrite(HOME_RS, ORIGINAL_HOME);
      atomicWrite(ROUTES_DATA, ORIGINAL_ROUTES);
      if (readFileSync(HOME_RS, "utf8") !== ORIGINAL_HOME) {
        throw new Error("the restored home source does not match the original");
      }
      if (readFileSync(ROUTES_DATA, "utf8") !== ORIGINAL_ROUTES) {
        throw new Error("the restored routes source does not match the original");
      }
      log("restored controllers/home.rs and routes.iron");
    } catch (error) {
      restoreError = error;
      console.error(`[soak] could not restore sources: ${error.message}`);
    }
  };

  let failure = null;
  const result = {
    schema: 1,
    kind: "local-soak",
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
      reload_command: "iron dev --refresh",
      watcher_poll_ms: 40,
      worker_priority: options.workerPriority,
      worker_idle_ms: options.workerIdleMs,
      database: "fresh temporary SQLite file per run",
      phases: [
        "failed build keeps the old generation without a full-plugin retry and recovers on the prestarted worker",
        "15 unloaded length-changing controller reloads",
        "15 same-length literal controller reloads on the guarded fast path",
        "15 mixed length-changing (rustc) and same-length literal controller reloads under concurrent GET /",
        "3 rapid saves 25 ms apart converge on the last edit",
        "route data add/remove parsed and swapped into the live table with no compiler",
        "route data add/remove after a controller edit",
        "30-generation memory soak (15 hot compiles, 15 literal patches), host and both workers",
        "idle timeout stops both workers while the page stays up; the next controller edit starts a new worker",
        "duplicate-route data rejection keeps old generation and route table; recovery through route data", 
      ],
    },
    checks: {},
  };

  try {
    log(`starting iron dev --refresh on ${baseUrl}`);
    dev = startDev(ironBinary, port, dbPath, logs, options);
    await waitForPage(port, ORIGINAL_EDITION, logs, options.timeoutMs);
    const initialStatus = await getJson(port, "/__hotreload/status");
    const state = {
      edition: ORIGINAL_EDITION,
      generation: initialStatus.generation,
    };
    const hosts = findHostProcess(dev.pid);
    if (hosts.length !== 1) {
      throw new Error(
        `expected exactly one thin host child of ${dev.pid}, found ${JSON.stringify(hosts)}`,
      );
    }
    const hostPid = hosts[0].pid;
    log(`initial generation ${state.generation}, thin host pid ${hostPid}`);

    log("checking failed build keeps the old generation...");
    result.checks.failed_build = await failedBuildCheck(
      port,
      logs,
      options,
      state,
      dev.pid,
    );
    log(
      `failed build kept generation ${result.checks.failed_build.generation_before} in ` +
        `${result.checks.failed_build.failure_ms} ms without a full-plugin retry; ` +
        `recovered in ${result.checks.failed_build.recovery.recovery_ms} ms ` +
        `(${result.checks.failed_build.recovery.rebuild_path}) on the prestarted worker`,
    );

    log("running 15 unloaded length-changing controller reloads...");
    result.checks.controller_reloads = await controllerReloadsCheck(
      port,
      logs,
      options,
      state,
    );
    log(
      `controller reloads: ${result.checks.controller_reloads.reload_ms.median_ms} ms median ` +
        `(${result.checks.controller_reloads.reload_ms.min_ms}-${result.checks.controller_reloads.reload_ms.max_ms} ms), ` +
        `rebuild ${result.checks.controller_reloads.rebuild_ms.median_ms} ms median`,
    );

    log("running 15 literal fast-path controller reloads...");
    result.checks.literal_reloads = await literalReloadsCheck(
      port,
      logs,
      options,
      state,
    );
    log(
      `literal reloads: ${result.checks.literal_reloads.reload_ms.median_ms} ms median ` +
        `(rebuild ${result.checks.literal_reloads.rebuild_ms.median_ms} ms, ` +
        `patch ${result.checks.literal_reloads.literal_patch_ms.median_ms} ms)`,
    );

    log("running 15 mixed length-changing and literal controller reloads with concurrent GET / requests...");
    result.checks.concurrent_requests = await concurrentRequestsCheck(
      port,
      logs,
      options,
      state,
    );
    const concurrent = result.checks.concurrent_requests;
    log(
      `concurrent requests: ${concurrent.requests} requests, ${concurrent.bad_responses} bad, ` +
        `${concurrent.editions_seen} editions seen (${concurrent.hot_compile_reloads} hot-compile, ` +
        `${concurrent.literal_patch_reloads} literal-patch); reload median ` +
        `${concurrent.reload_ms.median_ms} ms under load`,
    );

    log("checking three rapid saves converge...");
    result.checks.rapid_saves = await rapidSavesCheck(port, logs, options, state);
    log(
      `rapid saves converged to ${result.checks.rapid_saves.converged_edition} ` +
        `in ${result.checks.rapid_saves.convergence_ms} ms`,
    );

    log("checking route add/remove...");
    result.checks.route_add_remove = await routeAddRemoveCheck(
      port,
      logs,
      options,
      state,
    );
    log(
      `route add/remove: add ${result.checks.route_add_remove.add.reload_ms} ms, ` +
        `remove ${result.checks.route_add_remove.remove.reload_ms} ms`,
    );

    log("checking route edit after controller edit...");
    result.checks.controller_then_route = await controllerThenRouteCheck(
      port,
      logs,
      options,
      state,
    );
    log(
      `route after controller: add ${result.checks.controller_then_route.route_add.reload_ms} ms, ` +
        `remove ${result.checks.controller_then_route.route_remove.reload_ms} ms`,
    );

    log("running 30-generation memory soak (15 hot compiles, 15 literal patches)...");
    result.checks.memory = await memorySoakCheck(
      port,
      logs,
      options,
      state,
      hostPid,
      dev.pid,
    );
    const memory = result.checks.memory.memory;
    const workerMemory = result.checks.memory.host_workers;
    const combinedMemory = result.checks.memory.combined_memory;
    log(
      `memory across ${result.checks.memory.generations} generations: ` +
        `host working ${memory.delta_working_set_mib} MiB, private ${memory.delta_private_mib} MiB; ` +
        `workers working ${workerMemory.delta_working_set_mib} MiB, private ${workerMemory.delta_private_mib} MiB ` +
        `(${workerMemory.before.working_set_mib} -> ${workerMemory.after.working_set_mib} MiB); ` +
        `combined working ${combinedMemory.delta_working_set_mib} MiB, private ${combinedMemory.delta_private_mib} MiB`,
    );

    log("checking idle worker stop and restart on the next edit...");
    result.checks.worker_idle = await workerIdleCheck(
      port,
      logs,
      options,
      state,
      hostPid,
      dev.pid,
    );
    log(
      `idle workers stopped in ${result.checks.worker_idle.idle_stopped_ms} ms ` +
        `(timeout ${options.workerIdleMs} ms); next controller edit took ` +
        `${result.checks.worker_idle.restart.reload_ms} ms ` +
        `(compile ${result.checks.worker_idle.restart.compile_ms} ms) on a new worker`,
    );

    log("checking duplicate-route draw failure and recovery...");
    result.checks.duplicate_route = await duplicateRouteCheck(
      port,
      logs,
      options,
      state,
    );
    log(
      `duplicate route kept generation ${result.checks.duplicate_route.generation_after}; ` +
        `recovered in ${result.checks.duplicate_route.recovery.recovery_ms} ms; ` +
        `route add after recovery ${result.checks.duplicate_route.recovery.route_add_after_recovery.reload_ms} ms`,
    );
  } catch (error) {
    failure = error;
    result.error = error.message;
    log(`FAILED: ${error.message}`);
  } finally {
    if (dev) killTree(dev);
    await sleep(300);
    restore();
    removeDbFiles(dbPath);
    try {
      rmSync(tempRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    } catch (error) {
      log(`could not remove ${tempRoot}: ${error.message}`);
    }
  }

  if (restoreError && !failure) {
    failure = new Error(`could not restore sources: ${restoreError.message}`);
    result.error = failure.message;
  }
  result.elapsed_ms = Date.now() - startedMs;
  result.passed =
    !failure &&
    Object.keys(result.checks).length > 0 &&
    Object.values(result.checks).every((check) => check && check.passed);
  if (!result.passed && !failure) {
    result.error = "one or more soak checks did not pass";
  }
  const json = `${JSON.stringify(result, null, 2)}\n`;
  if (options.out) {
    mkdirSync(dirname(options.out), { recursive: true });
    writeFileSync(options.out, json, "utf8");
    log(`result written to ${options.out}`);
  }
  process.stdout.write(json);
  if (!result.passed) process.exitCode = 1;
}

main().catch((error) => {
  console.error(`[soak] FAILED: ${error.message}`);
  process.exitCode = 1;
});
