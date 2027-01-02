#!/usr/bin/env bun
// Reload budget harness for examples/reference.
//
// It drives the real `iron dev --refresh` loop over the reference app and
// measures the four stages from SUBDOCTRINE.md "The reload bar":
//
//   1. detect the save       — atomic save of the EDITION marker to the
//                              `Restarting:` line from the watcher (budget 40 ms)
//   2. rebuild               — app rebuild time reported as `Built in` (budget 200 ms;
//                              captured rustc replay for src-only edits, cargo otherwise)
//   3. swap, warm, first req — `Ready in` after the new generation answers its
//                              first HTTP probe on loopback (persistent thin
//                              host, or the new child on the restart fallback)
//                              (budget 10 ms)
//   4. paint the change      — SSE push after the swap until a 0 ms timer after
//                              the first animation frame following the new
//                              #edition text (after that frame's renderer paint;
//                              the old two-frame value is a diagnostic) (budget 20 ms)
//
// It also checks the H-01 safety properties: the old generation serves every
// request while the new one builds and swaps, and a failed build keeps the old
// generation serving with the compiler error in /__hotreload/status.
//
// Run from the repository root:
//   bun benchmarks/reload/measure.mjs --playwright-dir /path/to/gate-tools \
//     --out benchmarks/reload/results/<short-commit>.json
//
// Progress goes to stderr; the raw result object goes to stdout and --out.
// `--skip-checks` skips the old-generation probes, `--skip-paint` skips
// Chromium (paint is then null), and `--skip-prebuild` reuses target/debug.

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
import { BUDGETS } from "./budgets.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(__dirname, "..", "..");
const appDir = join(repoRoot, "examples", "reference");
const workspaceTarget = resolve(process.env.CARGO_TARGET_DIR ?? join(repoRoot, "target"));
const ironExeName = process.platform === "win32" ? "iron.exe" : "iron";
const HOME_RS = join(appDir, "src", "controllers", "home.rs");
const EDITION_LINE = /pub const EDITION: &str = "[^"]*";/;
const ORIGINAL_SOURCE = readFileSync(HOME_RS, "utf8");
const ORIGINAL_MARKER = ORIGINAL_SOURCE.match(EDITION_LINE)?.[0] ?? null;
const ORIGINAL_EDITION = ORIGINAL_MARKER?.match(/"([^"]*)"/)?.[1] ?? null;
const PAINT_EXPECTED_KEY = "__reload_budget_expected";
const PAINT_SEEN_KEY = "__reload_budget_seen";
const PAINT_AT_KEY = "__reload_budget_paint";
const PAINT_TWO_KEY = "__reload_budget_paint_two";
const READY_TITLE = "Write the release notes";

function log(message) {
  process.stderr.write(`[reload] ${message}\n`);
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
    trials: 7,
    skipPrebuild: false,
    skipChecks: false,
    skipPaint: false,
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
        console.log(`Measure the four reload stages on examples/reference.

Usage: bun benchmarks/reload/measure.mjs [options]

  --playwright-dir DIR   directory holding node_modules/playwright (needed for paint)
  --out FILE             write the raw JSON result to FILE
  --trials N             measured reload trials (default 7)
  --skip-prebuild        do not run the two prebuild cargo builds first
  --skip-checks          skip the old-generation-serves and failed-build checks
  --skip-paint           skip Chromium; paint_ms is null
  --no-warmup            skip the unmeasured warmup reload
  --timeout-ms N         timeout per build/reload step (default 180000)`);
        process.exit(0);
        break;
      case "--playwright-dir":
        options.playwrightDir = resolve(value());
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
      case "--skip-checks":
        options.skipChecks = true;
        break;
      case "--skip-paint":
        options.skipPaint = true;
        break;
      case "--no-warmup":
        options.warmup = false;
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

function sourceWithEdition(edition) {
  return ORIGINAL_SOURCE.replace(EDITION_LINE, `pub const EDITION: &str = "${edition}";`);
}

async function prebuild() {
  // `iron dev` builds the reference app alone, so iron-framework gets the
  // app's features (`sqlite`, `auth`, `passkey`). One cargo call for both
  // packages unifies features with the CLI's defaults, and the dev build then
  // recompiles the framework and its dependencies on a cold cache. Build the
  // two packages separately so their artifacts match the dev build; `iron
  // dev` still shares them because its fast linker applies to the app binary
  // only (cargo rustc extra args).
  const started = performance.now();
  for (const packageArgs of [["-p", "iron-cli"], ["-p", "reference"]]) {
    const cargoArgs = ["build", "--locked", ...packageArgs];
    log(`prebuild: cargo ${cargoArgs.join(" ")}`);
    const build = spawnSync(
      "cargo",
      cargoArgs,
      {
        cwd: repoRoot,
        env: { ...process.env, CARGO_TARGET_DIR: workspaceTarget },
        encoding: "utf8",
        windowsHide: true,
        maxBuffer: 64 * 1024 * 1024,
      },
    );
    if (build.status !== 0) {
      const tail = `${build.stdout ?? ""}\n${build.stderr ?? ""}`
        .trim()
        .split(/\r?\n/)
        .slice(-25)
        .join("\n");
      throw new Error(`prebuild failed (exit ${build.status}):\n${tail}`);
    }
  }
  log(`prebuild done in ${round((performance.now() - started) / 1000, 1)} s`);
  return join(workspaceTarget, "debug", ironExeName);
}

async function loadPlaywright(directory) {
  const require = createRequire(resolve(directory, "reload-bench-loader.cjs"));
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
const isHotTimingLine = (line) => line.startsWith("[iron dev timing] hot rebuild:");

function logMs(line, prefix) {
  const match = line.match(new RegExp(`^${prefix} ([\\d.]+) ms$`));
  if (!match) throw new Error(`could not read milliseconds from ${JSON.stringify(line)}`);
  return Number(match[1]);
}

function findHotLine(logs, fromIndex) {
  return logs.slice(fromIndex).find((entry) => isHotTimingLine(entry.text));
}

function parseHotTiming(hotLine) {
  if (!hotLine) return { hot_path: false, hot_compile_ms: null, literal_patch_ms: null };
  const compile = hotLine.text.match(/compile ([\d.]+) ms/);
  const literal = hotLine.text.match(/literal patch ([\d.]+) ms/);
  return {
    hot_path: true,
    hot_compile_ms: compile ? Number(compile[1]) : null,
    literal_patch_ms: literal ? Number(literal[1]) : null,
  };
}

// The timing line goes to stderr while `Built in`/`Ready in` go to stdout.
// Check again after the measured request with a short grace window, like the
// route benchmark, so pipe delivery order cannot hide the rebuild path.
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

async function waitForPage(port, expectedEdition, logs, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  let last = "no response";
  while (Date.now() < deadline) {
    try {
      const response = await httpGet(port, "/", { timeoutMs: 1500 });
      if (
        response.status === 200 &&
        response.body.includes("Reference notes") &&
        response.body.includes(READY_TITLE) &&
        response.body.includes(expectedEdition) &&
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
  throw new Error(
    `iron dev did not serve ${JSON.stringify(expectedEdition)} on GET / (${last}): ${recentLogs(logs)}`,
  );
}

// ---------------------------------------------------------------------------
// H-01 safety checks
// ---------------------------------------------------------------------------

async function checkOldGenerationServes(port, logs, timeoutMs, oldEdition, newEdition) {
  const polled = [];
  let polling = true;
  const pollPromise = (async () => {
    while (polling) {
      const at = Date.now();
      try {
        const response = await httpGet(port, "/", { timeoutMs: 1000 });
        // Record when the answer arrived, not when the request started: a
        // request that starts before the build ends but finishes after the
        // swap legitimately serves the new generation.
        const answeredAt = Date.now();
        let edition = null;
        if (response.body.includes(newEdition)) edition = newEdition;
        else if (response.body.includes(oldEdition)) edition = oldEdition;
        polled.push({ at, answeredAt, status: response.status, edition });
      } catch (error) {
        polled.push({
          at,
          answeredAt: Date.now(),
          status: null,
          edition: null,
          error: error.message,
        });
      }
      await sleep(3);
    }
  })();
  await sleep(10);

  const cursor = logs.length;
  atomicWrite(HOME_RS, sourceWithEdition(newEdition));
  const reload = await waitReload(logs, cursor, timeoutMs);
  await waitForPage(port, newEdition, logs, 30_000);
  await sleep(30);
  polling = false;
  await pollPromise;

  const failures = polled.filter((entry) => entry.status !== 200 || entry.edition === null);
  const answered = (entry) => entry.answeredAt;
  const beforeBuilt = polled.filter((entry) => answered(entry) <= reload.built.at);
  const wrongBeforeBuilt = beforeBuilt.filter((entry) => entry.edition !== oldEdition);
  const prematureNew = beforeBuilt.filter((entry) => entry.edition === newEdition);
  const oldDuringBuild = polled.filter(
    (entry) =>
      answered(entry) >= reload.detected.at &&
      answered(entry) <= reload.built.at &&
      entry.edition === oldEdition,
  );
  const newAfterReady = polled.filter(
    (entry) => answered(entry) >= reload.ready.at && entry.edition === newEdition,
  );
  const detail = {
    passed: false,
    old_edition: oldEdition,
    new_edition: newEdition,
    requests_during_check: polled.length,
    requests_during_build: polled.filter(
      (entry) => answered(entry) >= reload.detected.at && answered(entry) <= reload.built.at,
    ).length,
    old_generation_200_during_build: oldDuringBuild.length,
    new_generation_200_after_ready: newAfterReady.length,
    non_200_or_unclassified: failures.length,
    wrong_edition_before_build_finished: wrongBeforeBuilt.length,
    premature_new_before_build_finished: prematureNew.length,
  };
  detail.passed =
    detail.requests_during_check > 0 &&
    detail.old_generation_200_during_build > 0 &&
    detail.non_200_or_unclassified === 0 &&
    detail.wrong_edition_before_build_finished === 0 &&
    detail.premature_new_before_build_finished === 0 &&
    detail.new_generation_200_after_ready > 0;
  if (!detail.passed) {
    throw new Error(
      `old-generation-serves check failed: ${JSON.stringify(detail)} | ${recentLogs(logs)}`,
    );
  }
  return detail;
}

async function checkFailedBuildKeepsOld(port, logs, timeoutMs, oldEdition) {
  const before = JSON.parse((await httpGet(port, "/__hotreload/status")).body);
  const broken = `${sourceWithEdition(oldEdition)}\ncompile_error!("reload-budget-check");\n`;
  atomicWrite(HOME_RS, broken);
  // Do not match a log substring: a failed hot slice retries the full plugin,
  // and its timing line can also say "build failed" before the final error is
  // published in /__hotreload/status. Wait for the settled status error.
  const deadline = Date.now() + timeoutMs;
  let settled = null;
  while (Date.now() < deadline) {
    try {
      const response = await httpGet(port, "/__hotreload/status", { timeoutMs: 1500 });
      if (response.status === 200) {
        const status = JSON.parse(response.body);
        if (
          status.building === false &&
          typeof status.error === "string" &&
          status.error.includes("reload-budget-check")
        ) {
          settled = status;
          break;
        }
      }
    } catch {
      // The proxy can briefly refuse during a build; keep polling.
    }
    await sleep(10);
  }
  if (!settled) {
    throw new Error(
      `timed out waiting for the broken build to settle (${timeoutMs} ms): ${recentLogs(logs)}`,
    );
  }
  const page = await httpGet(port, "/", { timeoutMs: 2000 });
  const status = settled;
  const detail = {
    passed: false,
    generation_before: before.generation,
    generation_after: status.generation,
    old_generation_status: page.status,
    old_generation_edition_served: page.status === 200 && page.body.includes(oldEdition),
    error_reported:
      typeof status.error === "string" && status.error.includes("reload-budget-check"),
    building: status.building,
  };
  detail.passed =
    detail.old_generation_edition_served &&
    detail.error_reported &&
    detail.generation_after === detail.generation_before &&
    detail.building === false;
  if (!detail.passed) {
    throw new Error(
      `failed-build-keeps-old check failed: ${JSON.stringify(detail)} | ${recentLogs(logs)}`,
    );
  }
  return detail;
}

// ---------------------------------------------------------------------------
// Browser paint probe
// ---------------------------------------------------------------------------

async function installPaintProbe(page) {
  await page.addInitScript(
    ({ expectedKey, seenKey, paintKey, twoKey }) => {
      let scheduled = false;
      let armedFor = null;
      const check = () => {
        let expected = null;
        try {
          expected = sessionStorage.getItem(expectedKey);
        } catch {
          return;
        }
        if (!expected) return;
        if (expected !== armedFor) {
          armedFor = expected;
          scheduled = false;
        }
        if (scheduled) return;
        const element = document.querySelector("#edition");
        if (!element || (element.textContent ?? "").trim() !== expected) return;
        scheduled = true;
        const token = expected;
        const write = (key) => {
          try {
            sessionStorage.setItem(key, JSON.stringify({ expected: token, at: Date.now() }));
          } catch {
            // A blocked storage write only loses the timestamp.
          }
        };
        write(seenKey);
        requestAnimationFrame(() => {
          // A 0 ms timer runs after this frame's rendering update (renderer
          // paint; display presentation is not observable from the page).
          setTimeout(() => write(paintKey), 0);
          // The previous paint definition (two animation frames) stays as a
          // diagnostic for comparisons with older recorded runs.
          requestAnimationFrame(() => write(twoKey));
        });
      };
      const start = () => {
        check();
        try {
          const observer = new MutationObserver(check);
          observer.observe(document.documentElement, {
            childList: true,
            subtree: true,
            characterData: true,
          });
        } catch {
          // The DOM is already usable; check() above still ran.
        }
      };
      if (document.readyState === "loading") {
        document.addEventListener("DOMContentLoaded", start, { once: true });
      } else {
        start();
      }
    },
    {
      expectedKey: PAINT_EXPECTED_KEY,
      seenKey: PAINT_SEEN_KEY,
      paintKey: PAINT_AT_KEY,
      twoKey: PAINT_TWO_KEY,
    },
  );
}

async function preparePaint(page, expected) {
  await page.evaluate(
    ({ expectedKey, seenKey, paintKey, twoKey, value }) => {
      sessionStorage.setItem(expectedKey, value);
      sessionStorage.removeItem(seenKey);
      sessionStorage.removeItem(paintKey);
      sessionStorage.removeItem(twoKey);
    },
    {
      expectedKey: PAINT_EXPECTED_KEY,
      seenKey: PAINT_SEEN_KEY,
      paintKey: PAINT_AT_KEY,
      twoKey: PAINT_TWO_KEY,
      value: expected,
    },
  );
}

function parseStamp(raw) {
  if (!raw) return null;
  try {
    const value = JSON.parse(raw);
    return value && typeof value.expected === "string" && typeof value.at === "number"
      ? value
      : null;
  } catch {
    return null;
  }
}

async function waitForPaint(page, expected, logs, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  let last = "no value";
  while (Date.now() < deadline) {
    try {
      const state = await page.evaluate(
        ({ expectedKey, seenKey, paintKey }) => ({
          expected: sessionStorage.getItem(expectedKey),
          seen: sessionStorage.getItem(seenKey),
          paint: sessionStorage.getItem(paintKey),
          edition: (document.querySelector("#edition")?.textContent ?? "").trim(),
        }),
        {
          expectedKey: PAINT_EXPECTED_KEY,
          seenKey: PAINT_SEEN_KEY,
          paintKey: PAINT_AT_KEY,
        },
      );
      const paint = parseStamp(state.paint);
      if (paint && paint.expected === expected) {
        if (state.edition === expected) {
          const seen = parseStamp(state.seen);
          return {
            paintAt: paint.at,
            domAt: seen && seen.expected === expected ? seen.at : paint.at,
          };
        }
        last = `paint recorded for edition=${JSON.stringify(state.edition)}`;
      } else if (state.edition) {
        last = `edition=${JSON.stringify(state.edition)}`;
      }
    } catch (error) {
      // A reload replaces the execution context; retry until the new page is ready.
      last = error.message.split("\n")[0];
    }
    await sleep(2);
  }
  throw new Error(
    `the browser did not paint ${JSON.stringify(expected)} (${last}): ${recentLogs(logs)}`,
  );
}

// Diagnostic only: never fails the trial if the second frame is throttled.
async function waitForTwoFrames(page, expected, timeoutMs = 250) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const state = await page.evaluate(
        ({ twoKey }) => ({
          two: sessionStorage.getItem(twoKey),
          edition: (document.querySelector("#edition")?.textContent ?? "").trim(),
        }),
        { twoKey: PAINT_TWO_KEY },
      );
      const two = parseStamp(state.two);
      if (two && two.expected === expected && state.edition === expected) return two.at;
    } catch {
      // A reload can replace the execution context; keep trying until the deadline.
    }
    await sleep(2);
  }
  return null;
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
      if (value === expected) return;
      last = `edition=${JSON.stringify(value)}`;
    } catch (error) {
      last = error.message.split("\n")[0];
    }
    await sleep(5);
  }
  throw new Error(
    `the page did not show ${JSON.stringify(expected)} (${last}): ${recentLogs(logs)}`,
  );
}

// ---------------------------------------------------------------------------
// Trials
// ---------------------------------------------------------------------------

async function runTrial(port, logs, options, trial, page) {
  const expected = `reference-budget-${trial}`;
  if (page) await preparePaint(page, expected);
  const cursor = logs.length;
  const saveAt = Date.now();
  atomicWrite(HOME_RS, sourceWithEdition(expected));
  const reload = await waitReload(logs, cursor, options.timeoutMs);
  const detectMs = reload.detected.at - saveAt;
  let paintMs = null;
  let paintTwoMs = null;
  let domUpdateMs = null;
  if (page) {
    const paint = await waitForPaint(page, expected, logs, options.timeoutMs);
    paintMs = paint.paintAt - reload.ready.at;
    domUpdateMs = paint.domAt - reload.ready.at;
    const twoAt = await waitForTwoFrames(page, expected);
    paintTwoMs = twoAt === null ? null : twoAt - reload.ready.at;
  }
  await waitForPage(port, expected, logs, 30_000);
  await settleHotEvidence(reload, logs);
  const rebuildPath = reload.hot_path
    ? reload.literal_patch_ms > 0
      ? "literal-patch"
      : "hot-compile"
    : "fallback";
  const totalMs =
    detectMs + reload.rebuild_ms + reload.swap_warm_first_request_ms + (paintMs ?? 0);
  const row = {
    trial,
    edition: expected,
    detect_ms: round(detectMs, 1),
    rebuild_ms: round(reload.rebuild_ms, 1),
    swap_warm_first_request_ms: round(reload.swap_warm_first_request_ms, 1),
    dom_update_ms: domUpdateMs === null ? null : round(domUpdateMs, 1),
    paint_ms: paintMs === null ? null : round(paintMs, 1),
    paint_two_frames_ms: paintTwoMs === null ? null : round(paintTwoMs, 1),
    total_ms: round(totalMs, 1),
    rebuild_path: rebuildPath,
    hot_compile_ms: reload.hot_compile_ms,
    literal_patch_ms: reload.literal_patch_ms,
  };
  log(
    `trial ${trial}: detect ${row.detect_ms} ms, rebuild ${row.rebuild_ms} ms, ` +
      `swap/warm ${row.swap_warm_first_request_ms} ms, dom ` +
      `${row.dom_update_ms === null ? "skipped" : `${row.dom_update_ms} ms`}, paint ` +
      `${row.paint_ms === null ? "skipped" : `${row.paint_ms} ms`}, two-frame ` +
      `${row.paint_two_frames_ms === null ? "skipped" : `${row.paint_two_frames_ms} ms`}, ` +
      `total ${row.total_ms} ms`,
  );
  return row;
}

function summarize(key, trials, budgetMs) {
  const values = trials.map((trial) => trial[key]).filter((value) => value !== null);
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const medianValue = round(median(values), 1);
  return {
    budget_ms: budgetMs,
    median_ms: medianValue,
    min_ms: round(sorted[0], 1),
    max_ms: round(sorted[sorted.length - 1], 1),
    within_budget: budgetMs === null ? null : medianValue <= budgetMs,
    trials_ms: values,
  };
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  if (!ORIGINAL_MARKER || !ORIGINAL_EDITION || !EDITION_LINE.test(ORIGINAL_SOURCE)) {
    throw new Error(`could not read the EDITION marker from ${HOME_RS}`);
  }
  if (!options.skipPaint && !options.playwrightDir) {
    throw new Error("paint measurement needs --playwright-dir (or PLAYWRIGHT_DIR)");
  }

  const startedAt = new Date().toISOString();
  const machine = machineInfo();
  const toolchain = toolchainInfo(options.playwrightDir);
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
  if (!existsSync(join(workspaceTarget, "debug", process.platform === "win32" ? "reference.exe" : "reference"))) {
    throw new Error("the reference binary is missing; run cargo build -p reference first");
  }
  const playwright = options.skipPaint ? null : await loadPlaywright(options.playwrightDir);

  const tempRoot = mkdtempSync(join(os.tmpdir(), "iron-reload-budget-"));
  const dbPath = join(tempRoot, "dev.sqlite3");
  const port = await freePort();
  const baseUrl = `http://127.0.0.1:${port}`;
  const logs = [];
  let dev = null;
  let browser = null;
  let restored = false;
  let restoreError = null;
  const restore = () => {
    if (restored) return;
    restored = true;
    try {
      atomicWrite(HOME_RS, ORIGINAL_SOURCE);
      if (readFileSync(HOME_RS, "utf8") !== ORIGINAL_SOURCE) {
        throw new Error("the restored source does not match the original");
      }
      log(`restored ${HOME_RS}`);
    } catch (error) {
      restoreError = error;
      console.error(`[reload] could not restore ${HOME_RS}: ${error.message}`);
    }
  };

  try {
    log(`starting iron dev --refresh on ${baseUrl}`);
    dev = startDev(ironBinary, port, dbPath, logs);
    await waitForPage(port, ORIGINAL_EDITION, logs, 180_000);

    let oldGenerationCheck = null;
    let failedBuildCheck = null;
    if (!options.skipChecks) {
      log("checking that the old generation serves through a build...");
      oldGenerationCheck = await checkOldGenerationServes(
        port,
        logs,
        options.timeoutMs,
        ORIGINAL_EDITION,
        "reference-budget-check",
      );
      log(
        `old generation serves: ${oldGenerationCheck.old_generation_200_during_build} ` +
          `200 responses during build, ${oldGenerationCheck.non_200_or_unclassified} failures`,
      );
      log("checking that a failed build keeps the old generation...");
      failedBuildCheck = await checkFailedBuildKeepsOld(
        port,
        logs,
        options.timeoutMs,
        "reference-budget-check",
      );
      log(`failed build keeps old generation: generation ${failedBuildCheck.generation_after}`);
      const cursor = logs.length;
      atomicWrite(HOME_RS, ORIGINAL_SOURCE);
      await waitReload(logs, cursor, options.timeoutMs);
      await waitForPage(port, ORIGINAL_EDITION, logs, 30_000);
    }

    let page = null;
    if (!options.skipPaint) {
      browser = await playwright.chromium.launch({ headless: true });
      page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
      page.setDefaultTimeout(15_000);
      await installPaintProbe(page);
      await page.goto(baseUrl, { waitUntil: "domcontentloaded" });
      const hasClient = await page.evaluate(
        () => Boolean(document.querySelector('script[src*="__hotreload.js"]')),
      );
      if (!hasClient) throw new Error("the page does not load the hot reload client");
      await waitForEdition(page, ORIGINAL_EDITION, logs, 15_000);
    }

    let warmup = null;
    if (options.warmup) {
      log("warmup reload (not measured)");
      const cursor = logs.length;
      const expected = "reference-warmup";
      const saveAt = Date.now();
      if (page) await preparePaint(page, expected);
      atomicWrite(HOME_RS, sourceWithEdition(expected));
      const reload = await waitReload(logs, cursor, options.timeoutMs);
      if (page) {
        await waitForPaint(page, expected, logs, options.timeoutMs);
        await waitForTwoFrames(page, expected);
      }
      await waitForPage(port, expected, logs, 30_000);
      warmup = {
        edition: expected,
        rebuild_ms: round(reload.rebuild_ms, 1),
        swap_warm_first_request_ms: round(reload.swap_warm_first_request_ms, 1),
        total_ms: round(Date.now() - saveAt, 1),
      };
      log(
        `warmup: ${warmup.total_ms} ms total ` +
          `(rebuild ${warmup.rebuild_ms} ms, swap/warm ${warmup.swap_warm_first_request_ms} ms)`,
      );
    }

    const trials = [];
    for (let trial = 1; trial <= options.trials; trial += 1) {
      trials.push(await runTrial(port, logs, options, trial, page));
    }

    const measurements = {
      detect_ms: summarize("detect_ms", trials, BUDGETS.detect_ms),
      rebuild_ms: summarize("rebuild_ms", trials, BUDGETS.rebuild_ms),
      swap_warm_first_request_ms: summarize(
        "swap_warm_first_request_ms",
        trials,
        BUDGETS.swap_warm_first_request_ms,
      ),
      dom_update_ms: options.skipPaint
        ? null
        : summarize("dom_update_ms", trials, null),
      paint_ms: options.skipPaint
        ? null
        : summarize("paint_ms", trials, BUDGETS.paint_ms),
      paint_two_frames_ms: options.skipPaint
        ? null
        : summarize("paint_two_frames_ms", trials, null),
      total_ms: summarize("total_ms", trials, BUDGETS.total_ms),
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
        route: "GET /",
        save_target: "examples/reference/src/controllers/home.rs EDITION literal",
        reload_command: "iron dev --refresh",
        watcher_poll_ms: 40,
        database: "fresh temporary SQLite file per run",
        reload_model:
          "persistent thin-plugin host on Windows GNU: source-only controller edits rebuild and swap in-process (a cargo capture build provides the compiled invocations; same-length plain string literal edits patch cached action objects without rustc, other controller edits run captured rustc replay on the hot slice, routes edits use the route slice; the host activates hot objects); other edits use supervised child restart (fresh loopback port, proxy switch after its first HTTP response)",
      },
      budgets_ms: BUDGETS,
      methodology: {
        start_event: "start of the atomic save of the EDITION marker",
        detect_end: "watcher prints `Restarting: Rust source changed`",
        rebuild_end:
          "`Built in <n> ms` printed after the rebuild succeeds (same-length literal-only controller edits patch cached hot objects without rustc, other hot slices run captured rustc replay, otherwise cargo exits successfully)",
        rebuild_path:
          "per-trial `rebuild_path` reads the `[iron dev timing] hot rebuild:` line (`literal-patch` when literal_patch_ms > 0, `hot-compile` when rustc compiled the hot slice, otherwise `fallback`); the line is settled after the measured request with a short grace window so pipe order cannot inflate timings",
        swap_warm_first_request_end:
          "`Ready in <n> ms` printed after the new generation answers its first GET / on loopback (persistent thin host, or the new child on the supervised restart fallback)",
        dom_update_end:
          "Date.now() when MutationObserver first sees #edition with the new text in headless Chromium",
        paint_end:
          "Date.now() in a 0 ms timer after the first animation-frame callback following #edition showing the new text in headless Chromium (after that frame's renderer paint; display presentation is not observable from the page; in-page markup patch that keeps script state, otherwise a full reload)",
        paint_two_frames_end:
          "Date.now() two animation frames after #edition shows the new text (previous paint definition, diagnostic only, no budget and not part of the total)",
        medians: "median of the measured trials; within_budget compares the median", 
      },
      checks: {
        old_generation_serves: oldGenerationCheck,
        failed_build_keeps_old: failedBuildCheck,
      },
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
    restore();
    if (browser) await browser.close().catch(() => {});
    if (dev) killTree(dev);
    await sleep(250);
    removeDbFiles(dbPath);
    try {
      rmSync(tempRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    } catch (error) {
      log(`could not remove ${tempRoot}: ${error.message}`);
    }
    if (restoreError) {
      throw new Error(`could not restore ${HOME_RS}: ${restoreError.message}`);
    }
  }
}

main().catch((error) => {
  console.error(`[reload] FAILED: ${error.message}`);
  process.exitCode = 1;
});
