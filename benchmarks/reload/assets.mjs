#!/usr/bin/env bun
// Template and stylesheet reload benchmark for examples/reference.
//
// It drives the real `iron dev --refresh` loop and edits two files:
//
//   views/home/index.html.erb   toggles the eyebrow text (markup lane)
//   public/app.css              toggles a marker comment (style lane)
//
// Both lanes run without a compiler, link or plugin generation. The run
// records save -> detect (the watcher line, printed after the status
// generation bump), detect -> first GET / with the new template markup or
// first GET /app.css with the new stylesheet bytes, and the total. It also
// checks that no `Restarting:`, `Built in` or `Ready in` line appears, that
// the status reports change=markup / change=style, and that the page keeps
// its live client.
//
// Run from the repository root:
//   bun benchmarks/reload/assets.mjs --out benchmarks/results/<name>.json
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
const VIEW_FILE = join(appDir, "views", "home", "index.html.erb");
const CSS_FILE = join(appDir, "public", "app.css");
const ORIGINAL_VIEW = readFileSync(VIEW_FILE, "utf8");
const ORIGINAL_CSS = readFileSync(CSS_FILE, "utf8");
const VIEW_MARKER_A = '<p class="eyebrow">iron reference</p>';
const VIEW_MARKER_B = '<p class="eyebrow">iron reference live</p>';
const CSS_MARKER = "/* iron reload bench: css */";

if (!ORIGINAL_VIEW.includes(VIEW_MARKER_A)) {
  throw new Error(`could not find the eyebrow marker in ${VIEW_FILE}`);
}
if (ORIGINAL_CSS.includes(CSS_MARKER)) {
  throw new Error(`${CSS_FILE} already contains the benchmark marker`);
}

const TEMPLATE_B = ORIGINAL_VIEW.replace(VIEW_MARKER_A, VIEW_MARKER_B);
const CSS_B = `${ORIGINAL_CSS.replace(/\s*$/, "")}\n${CSS_MARKER}\n`;

function log(message) {
  process.stderr.write(`[assets] ${message}\n`);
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
        console.log(`Measure template and stylesheet hot reload on examples/reference.

Usage: bun benchmarks/reload/assets.mjs [options]

Options:
  --out PATH             write the raw JSON result to PATH
  --trials N             measured trials per lane (default 7)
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

const isTemplateDetectLine = (line) =>
  line.includes("Template changed; the page patches changed markup in place.");
const isStyleDetectLine = (line) =>
  line.includes("Stylesheet changed; the page updates its styles without a reload.");
const isRestartOrBuildLine = (line) =>
  line.includes("Restarting:") || /^Built in [\d.]+ ms$/.test(line) || /^Ready in [\d.]+ ms$/.test(line);

async function getStatus(port, timeoutMs = 2000) {
  const response = await httpGet(port, "/__hotreload/status", { timeoutMs });
  if (response.status !== 200) {
    throw new Error(`GET /__hotreload/status returned HTTP ${response.status}`);
  }
  return JSON.parse(response.body);
}

async function waitForStatus(port, predicate, timeoutMs, description, logs) {
  const deadline = Date.now() + timeoutMs;
  let last = null;
  while (Date.now() < deadline) {
    try {
      const value = await getStatus(port);
      last = value;
      if (predicate(value)) return { at: Date.now(), value };
    } catch (error) {
      last = error.message;
    }
    await sleep(2);
  }
  throw new Error(
    `timed out waiting for ${description}: ${JSON.stringify(last)}: ${recentLogs(logs)}`,
  );
}

async function waitForBody(port, path, predicate, timeoutMs, description, logs) {
  const deadline = Date.now() + timeoutMs;
  let last = "no response";
  while (Date.now() < deadline) {
    try {
      const response = await httpGet(port, path, { timeoutMs: 1500 });
      if (response.status === 200 && predicate(response.body)) {
        return { at: Date.now(), response };
      }
      last = `HTTP ${response.status}`;
    } catch (error) {
      last = error.message;
    }
    await sleep(2);
  }
  throw new Error(
    `timed out waiting for ${description} (${last}): ${recentLogs(logs)}`,
  );
}

function assertNoRebuild(logs, fromIndex, lane) {
  const found = logs
    .slice(fromIndex)
    .find((entry) => isRestartOrBuildLine(entry.text));
  if (found) {
    throw new Error(
      `${lane} edit should not restart or rebuild; saw ${JSON.stringify(found.text)}`,
    );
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
        response.body.includes(VIEW_MARKER_A) &&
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

// One template edit: toggle the eyebrow text and wait for the new markup.
async function runTemplateEdit(port, logs, options, comment, toB, baselineGeneration) {
  const source = toB ? TEMPLATE_B : ORIGINAL_VIEW;
  const expectedMarker = toB ? VIEW_MARKER_B : VIEW_MARKER_A;
  const cursor = logs.length;
  const saveAt = Date.now();
  atomicWrite(VIEW_FILE, source);
  const detected = await waitForLog(
    logs,
    cursor,
    isTemplateDetectLine,
    options.timeoutMs,
    "the watcher to detect the template save",
  );
  const status = await waitForStatus(
    port,
    (value) =>
      value.generation === baselineGeneration + 1 &&
      value.change === "markup" &&
      value.building === false &&
      !value.error,
    5_000,
    `the template generation ${baselineGeneration + 1} with change=markup`,
    logs,
  );
  if (!Array.isArray(status.value.paths) || !status.value.paths.includes("/")) {
    throw new Error(
      `template status paths ${JSON.stringify(status.value.paths)} did not include "/": ${recentLogs(logs)}`,
    );
  }
  const visible = await waitForBody(
    port,
    "/",
    (body) => body.includes(expectedMarker) && body.includes("Reference notes"),
    30_000,
    "GET / with the new template markup",
    logs,
  );
  assertNoRebuild(logs, cursor, "template");
  const detectMs = round(detected.at - saveAt, 1);
  const requestMs = round(visible.at - detected.at, 1);
  const totalMs = round(visible.at - saveAt, 1);
  const page = await httpGet(port, "/", { timeoutMs: 2000 });
  const pageIntact =
    page.status === 200 &&
    page.body.includes("Reference notes") &&
    page.body.includes(expectedMarker) &&
    page.body.includes("__hotreload.js");
  if (!pageIntact) {
    throw new Error(
      `GET / was not intact after ${comment}: HTTP ${page.status}: ${recentLogs(logs)}`,
    );
  }
  return {
    lane: "template",
    edit: comment,
    to_b: toB,
    detect_ms: detectMs,
    request_ms: requestMs,
    total_ms: totalMs,
    status_generation: status.value.generation,
    status_change: status.value.change,
    status_mode: status.value.mode,
    status_paths: status.value.paths,
    page_intact: pageIntact,
    rebuilt: false,
  };
}

// One stylesheet edit: toggle the marker comment and wait for the new CSS.
async function runStyleEdit(port, logs, options, comment, toB, baselineGeneration) {
  const source = toB ? CSS_B : ORIGINAL_CSS;
  const cursor = logs.length;
  const saveAt = Date.now();
  atomicWrite(CSS_FILE, source);
  const detected = await waitForLog(
    logs,
    cursor,
    isStyleDetectLine,
    options.timeoutMs,
    "the watcher to detect the stylesheet save",
  );
  const status = await waitForStatus(
    port,
    (value) =>
      value.generation === baselineGeneration + 1 &&
      value.change === "style" &&
      value.mode === "styles" &&
      value.building === false &&
      !value.error,
    5_000,
    `the style generation ${baselineGeneration + 1} with change=style`,
    logs,
  );
  const visible = await waitForBody(
    port,
    "/app.css",
    (body) =>
      body.includes(":root {") && body.includes(CSS_MARKER) === toB && body.includes("--accent"),
    30_000,
    "GET /app.css with the new stylesheet bytes",
    logs,
  );
  assertNoRebuild(logs, cursor, "stylesheet");
  const detectMs = round(detected.at - saveAt, 1);
  const requestMs = round(visible.at - detected.at, 1);
  const totalMs = round(visible.at - saveAt, 1);
  const page = await httpGet(port, "/", { timeoutMs: 2000 });
  const pageIntact =
    page.status === 200 &&
    page.body.includes("Reference notes") &&
    page.body.includes(VIEW_MARKER_A) &&
    page.body.includes("__hotreload.js");
  if (!pageIntact) {
    throw new Error(
      `GET / was not intact after ${comment}: HTTP ${page.status}: ${recentLogs(logs)}`,
    );
  }
  return {
    lane: "style",
    edit: comment,
    to_b: toB,
    detect_ms: detectMs,
    request_ms: requestMs,
    total_ms: totalMs,
    status_generation: status.value.generation,
    status_change: status.value.change,
    status_mode: status.value.mode,
    status_paths: status.value.paths,
    page_intact: pageIntact,
    rebuilt: false,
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

  const tempRoot = mkdtempSync(join(os.tmpdir(), "iron-reload-assets-"));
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
      [VIEW_FILE, ORIGINAL_VIEW],
      [CSS_FILE, ORIGINAL_CSS],
    ]) {
      try {
        atomicWrite(path, original);
        if (readFileSync(path, "utf8") !== original) {
          throw new Error("the restored file does not match the original");
        }
        log(`restored ${path}`);
      } catch (error) {
        restoreError = error;
        console.error(`[assets] could not restore ${path}: ${error.message}`);
      }
    }
  };

  try {
    log(`starting iron dev --refresh on 127.0.0.1:${port}`);
    dev = startDev(ironBinary, port, dbPath, logs);
    await waitForPage(port, logs, 180_000);
    let generation = (await getStatus(port)).generation;
    log(`initial state: GET / 200 with the original template, generation ${generation}`);

    let warmup = null;
    if (options.warmup) {
      log("warmup template and stylesheet edits (not measured)");
      const templateB = await runTemplateEdit(port, logs, options, "warmup template B", true, generation);
      generation = templateB.status_generation;
      const templateA = await runTemplateEdit(port, logs, options, "warmup template A", false, generation);
      generation = templateA.status_generation;
      const styleB = await runStyleEdit(port, logs, options, "warmup style B", true, generation);
      generation = styleB.status_generation;
      const styleA = await runStyleEdit(port, logs, options, "warmup style A", false, generation);
      generation = styleA.status_generation;
      warmup = { template_b: templateB, template_a: templateA, style_b: styleB, style_a: styleA };
      log(
        `warmup: template ${templateB.total_ms} / ${templateA.total_ms} ms, ` +
          `style ${styleB.total_ms} / ${styleA.total_ms} ms`,
      );
    }

    const trials = [];
    log(`measured template trials: ${options.trials}`);
    for (let trial = 1; trial <= options.trials; trial += 1) {
      const toB = trial % 2 === 1;
      const row = await runTemplateEdit(
        port,
        logs,
        options,
        `template ${toB ? "A->B" : "B->A"}`,
        toB,
        generation,
      );
      generation = row.status_generation;
      trials.push({ trial, ...row });
      log(
        `template trial ${trial}: detect ${row.detect_ms} ms, request ${row.request_ms} ms, ` +
          `total ${row.total_ms} ms, change ${row.status_change}, paths ${JSON.stringify(row.status_paths)}`,
      );
    }
    if (options.trials % 2 === 1) {
      // Restore the original template after an odd trial count so the style
      // lane runs against the original page.
      const restoredTemplate = await runTemplateEdit(
        port,
        logs,
        options,
        "restore template A",
        false,
        generation,
      );
      generation = restoredTemplate.status_generation;
    }

    log(`measured stylesheet trials: ${options.trials}`);
    for (let trial = 1; trial <= options.trials; trial += 1) {
      const toB = trial % 2 === 1;
      const row = await runStyleEdit(
        port,
        logs,
        options,
        `style ${toB ? "add marker" : "remove marker"}`,
        toB,
        generation,
      );
      generation = row.status_generation;
      trials.push({ trial: trial + options.trials, ...row });
      log(
        `style trial ${trial}: detect ${row.detect_ms} ms, request ${row.request_ms} ms, ` +
          `total ${row.total_ms} ms, change ${row.status_change}, paths ${JSON.stringify(row.status_paths)}`,
      );
    }
    if (options.trials % 2 === 1) {
      const restoredStyle = await runStyleEdit(
        port,
        logs,
        options,
        "restore style",
        false,
        generation,
      );
      generation = restoredStyle.status_generation;
    }

    const templateTrials = trials.filter((trial) => trial.lane === "template");
    const styleTrials = trials.filter((trial) => trial.lane === "style");
    const templateCheck = {
      passed:
        templateTrials.length === options.trials &&
        templateTrials.every(
          (trial) =>
            trial.page_intact &&
            trial.rebuilt === false &&
            trial.status_change === "markup" &&
            trial.status_mode === "reload" &&
            Array.isArray(trial.status_paths) &&
            trial.status_paths.includes("/"),
        ),
      lane: "template",
      total_trials: templateTrials.length,
      hot_path_trials: templateTrials.filter((trial) => trial.rebuilt === false).length,
      status_change: "markup",
      status_paths: ["/"],
      page_intact_in_all_trials: templateTrials.every((trial) => trial.page_intact),
    };
    const styleCheck = {
      passed:
        styleTrials.length === options.trials &&
        styleTrials.every(
          (trial) =>
            trial.page_intact &&
            trial.rebuilt === false &&
            trial.status_change === "style" &&
            trial.status_mode === "styles",
        ),
      lane: "style",
      total_trials: styleTrials.length,
      hot_path_trials: styleTrials.filter((trial) => trial.rebuilt === false).length,
      status_change: "style",
      page_intact_in_all_trials: styleTrials.every((trial) => trial.page_intact),
    };
    if (!templateCheck.passed || !styleCheck.passed) {
      throw new Error(
        `template/style lane check failed: ${JSON.stringify({ templateCheck, styleCheck })}`,
      );
    }

    const measurements = {
      template: {
        detect_ms: summarize("detect_ms", templateTrials),
        request_ms: summarize("request_ms", templateTrials),
        total_ms: summarize("total_ms", templateTrials),
      },
      style: {
        detect_ms: summarize("detect_ms", styleTrials),
        request_ms: summarize("request_ms", styleTrials),
        total_ms: summarize("total_ms", styleTrials),
      },
      template_css_total_ms: summarize("total_ms", trials),
    };
    const allMedian = measurements.template_css_total_ms.median_ms;
    const templateMedian = measurements.template.total_ms.median_ms;
    const styleMedian = measurements.style.total_ms.median_ms;
    const target = {
      name: "Template/CSS update",
      budget_ms: 50,
      template_median_ms: templateMedian,
      style_median_ms: styleMedian,
      combined_median_ms: allMedian,
      met: templateMedian <= 50 && styleMedian <= 50 && allMedian <= 50,
      source: "RESEARCH_2027.md targets table",
    };
    if (!target.met) {
      throw new Error(`template/CSS target not met: ${JSON.stringify(target)}`);
    }
    log(
      `template median ${templateMedian} ms, style median ${styleMedian} ms, ` +
        `combined median ${allMedian} ms (target ${target.budget_ms} ms)`,
    );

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
        template: "GET / (toggle the eyebrow text in views/home/index.html.erb)",
        stylesheet: "GET /app.css (toggle a marker comment in public/app.css)",
        reload_command: "iron dev --refresh",
        timing_env: "IRON_DEV_TIMING=1",
        watcher_poll_ms: 40,
        database: "fresh temporary SQLite file per run",
        reload_model:
          "thin-plugin host: a view edit bumps the generation with change=markup (in-place markup patch lane) and a stylesheet edit bumps it with change=style (in-place style swap lane); neither runs a compiler, link or plugin generation",
      },
      methodology: {
        start_event: "start of the atomic save of the view or stylesheet file",
        detect_end:
          "watcher prints `Template changed; the page patches changed markup in place.` or `Stylesheet changed; the page updates its styles without a reload.` (printed after the status generation bump)",
        request_end:
          "first GET / (new template marker) or GET /app.css (new stylesheet marker) on loopback with the expected bytes",
        no_rebuild_evidence:
          "no `Restarting:`, `Built in` or `Ready in` line appears between save and the new request; status reports building=false and change=markup or change=style",
        total: "detect + request stage times (save to first request with the new bytes)",
      },
      checks: {
        template_lane: templateCheck,
        style_lane: styleCheck,
      },
      target,
      warmup,
      measurements,
      trials,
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
      throw new Error(`could not restore a benchmark file: ${restoreError.message}`);
    }
  }
}

main().catch((error) => {
  console.error(`[assets] FAILED: ${error.message}`);
  process.exitCode = 1;
});
