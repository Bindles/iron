#!/usr/bin/env node
// End-to-end check for the generic `hotreload` CLI markup lane.
//
// Builds (or reuses) the example guest worker, starts the `hotreload` binary
// with --library, --markup, --refresh and --styles, and drives a real browser:
//   1. a `--markup` template edit patches the page in place: the marker and
//      the click counter survive, and /__hotreload/status reports change
//      "markup";
//   2. a `--refresh` asset edit still reloads the page and status reports
//      change "asset".
//
// Playwright is not a repository dependency. Install it somewhere and pass
// --playwright-dir:
//   npm --prefix /tmp/gate-tools install playwright
//   /tmp/gate-tools/node_modules/.bin/playwright install chromium
//
// Usage:
//   node scripts/hotreload-cli-gate.mjs --playwright-dir /tmp/gate-tools \
//     [--browser chromium|firefox|webkit] [--artifacts-dir DIR]

import { spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

class GateError extends Error {
  constructor(step, message) {
    super(message);
    this.step = step;
  }
}

const TEMPLATE = `<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>CLI gate</title></head>
<body>
  <h1 id="cli-gate-title">CLI gate</h1>
  <button id="cli-gate-count" type="button">Clicked 0 times</button>
  <p id="cli-gate-copy">copy before</p>
  <script>
    (() => {
      let clicks = 0;
      const button = document.getElementById("cli-gate-count");
      button.addEventListener("click", () => {
        clicks += 1;
        button.textContent = "Clicked " + clicks + " times";
      });
    })();
  </script>
</body>
</html>
`;

function parseArgs(argv) {
  const options = {
    playwrightDir: ".",
    artifactsDir: ".",
    browser: "chromium",
    hotreload: null,
    library: null,
    keepTemp: false,
    timeoutMs: 2 * 60 * 1000,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    const value = () => {
      const next = argv[index + 1];
      if (next === undefined || next.startsWith("--")) {
        throw new GateError("args", `${flag} needs a value`);
      }
      index += 1;
      return next;
    };
    switch (flag) {
      case "--playwright-dir":
        options.playwrightDir = value();
        break;
      case "--artifacts-dir":
        options.artifactsDir = value();
        break;
      case "--browser":
        options.browser = value();
        break;
      case "--hotreload":
        options.hotreload = value();
        break;
      case "--library":
        options.library = value();
        break;
      case "--keep-temp":
        options.keepTemp = true;
        break;
      case "--timeout":
        options.timeoutMs = Number(value());
        break;
      case "--help":
      case "-h":
        console.log(
          "Usage: node scripts/hotreload-cli-gate.mjs --playwright-dir DIR [options]\n\n" +
            "  --playwright-dir DIR  directory holding node_modules/playwright\n" +
            "  --artifacts-dir DIR   where the report and failure screenshot are written\n" +
            "  --browser NAME        chromium (default), firefox or webkit\n" +
            "  --hotreload PATH      the hotreload binary (default target/debug/hotreload)\n" +
            "  --library PATH        use a prebuilt hotreload-demo-guest cdylib\n" +
            "  --keep-temp           keep the temporary view and asset files\n",
        );
        process.exit(0);
        break;
      default:
        throw new GateError("args", `unknown argument ${flag}`);
    }
  }
  if (!["chromium", "firefox", "webkit"].includes(options.browser)) {
    throw new GateError("args", "--browser must be chromium, firefox or webkit");
  }
  return options;
}

async function loadPlaywright(directory, browserName) {
  const require = createRequire(resolve(directory, "gate-loader.cjs"));
  let entry;
  try {
    entry = require.resolve("playwright");
  } catch {
    throw new GateError(
      "playwright",
      `playwright is not installed under ${resolve(directory, "node_modules")}`,
    );
  }
  const module = await import(pathToFileURL(entry).href);
  const playwright = module.chromium ? module : (module.default ?? module);
  if (!playwright[browserName]) {
    throw new GateError("playwright", `the module at ${entry} has no ${browserName} export`);
  }
  return playwright;
}

function stopServer(child) {
  if (!child) return;
  if (process.platform === "win32") {
    const killer = spawn("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
    });
    killer.on("error", () => child.kill());
    return;
  }
  try {
    process.kill(-child.pid, "SIGKILL");
  } catch {
    child.kill("SIGKILL");
  }
}

function binaryPath(options) {
  if (options.hotreload) return resolve(options.hotreload);
  const name = process.platform === "win32" ? "hotreload.exe" : "hotreload";
  return resolve(ROOT, "target", "debug", name);
}

function buildGuest(options) {
  if (options.library) return resolve(options.library);
  const result = spawnSync("cargo", ["build", "-p", "hotreload-demo-guest"], {
    cwd: ROOT,
    stdio: "inherit",
  });
  if (result.status !== 0) {
    throw new GateError("build", "cargo build -p hotreload-demo-guest failed");
  }
  const candidates = [
    join(ROOT, "target", "debug", "hotreload_demo_guest.dll"),
    join(ROOT, "target", "debug", "libhotreload_demo_guest.so"),
    join(ROOT, "target", "debug", "libhotreload_demo_guest.dylib"),
  ];
  const found = candidates.find((candidate) => existsSync(candidate));
  if (!found) {
    throw new GateError("build", `the demo guest cdylib was not found in ${candidates.join(", ")}`);
  }
  return found;
}

function replaceFile(file, contents) {
  const temporary = `${file}.${process.pid}-${randomUUID()}.tmp`;
  writeFileSync(temporary, contents);
  for (let attempt = 0; ; attempt += 1) {
    try {
      renameSync(temporary, file);
      break;
    } catch (error) {
      if (attempt >= 20) throw error;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 50);
    }
  }
}

async function waitFor(page, step, probe, accept, timeoutMs, describe, arg) {
  const deadline = Date.now() + timeoutMs;
  let lastError = null;
  let lastValue;
  while (Date.now() < deadline) {
    try {
      lastValue = await page.evaluate(probe, arg);
      if (accept(lastValue)) return lastValue;
      lastError = null;
    } catch (error) {
      lastError = error;
    }
    await sleep(200);
  }
  const suffix = lastError
    ? ` Last error: ${lastError.message.split("\n")[0]}`
    : ` Last value: ${JSON.stringify(lastValue)}`;
  throw new GateError(step, `${describe}.${suffix}`);
}

async function readStatus(baseUrl) {
  try {
    const response = await fetch(`${baseUrl}/__hotreload/status`, { cache: "no-store" });
    return await response.json();
  } catch (error) {
    return { error: error.message };
  }
}

async function waitForStatus(baseUrl, predicate, timeoutMs, describe) {
  const deadline = Date.now() + timeoutMs;
  let last = null;
  while (Date.now() < deadline) {
    last = await readStatus(baseUrl);
    if (predicate(last)) return last;
    await sleep(100);
  }
  throw new GateError("status", `${describe}. Last status: ${JSON.stringify(last)}`);
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const baseUrl = { value: null };
  const steps = [];
  const log = [];
  const begin = (name) => {
    const entry = { name, ok: false, ms: 0, started: Date.now() };
    steps.push(entry);
    console.log(`STEP ${name}`);
    return () => {
      entry.ok = true;
      entry.ms = Date.now() - entry.started;
      console.log(`PASS ${name} (${entry.ms} ms)`);
    };
  };
  let failure = null;
  let server = null;
  let browser = null;
  let page = null;
  let temp = null;

  try {
    const playwright = await loadPlaywright(resolve(options.playwrightDir), options.browser);
    const hotreload = binaryPath(options);
    if (!existsSync(hotreload)) {
      throw new GateError(
        "binary",
        `cannot find ${hotreload}; build it with "cargo build -p hotreload-cli"`,
      );
    }
    const library = buildGuest(options);

    temp = mkdtempSync(join(tmpdir(), "hotreload-cli-gate-"));
    const viewDir = join(temp, "views");
    mkdirSync(viewDir, { recursive: true });
    const viewFile = join(viewDir, "page.html");
    writeFileSync(viewFile, TEMPLATE);
    const assetDir = join(temp, "assets");
    mkdirSync(assetDir, { recursive: true });
    const assetFile = join(assetDir, "gate.txt");
    writeFileSync(assetFile, "v1\n");

    console.log(`Starting hotreload --library ${library}`);
    server = spawn(
      hotreload,
      [
        "--library",
        library,
        "--watch",
        library,
        "--markup",
        viewDir,
        "--refresh",
        assetDir,
        "--bind",
        "127.0.0.1:0",
        "--poll",
        "16",
      ],
      {
        cwd: ROOT,
        env: { ...process.env, HOTRELOAD_CLI_VIEW: viewFile },
        stdio: ["ignore", "pipe", "pipe"],
        windowsHide: true,
        detached: process.platform !== "win32",
      },
    );
    let listeningResolve;
    const listening = new Promise((resolvePromise) => {
      listeningResolve = resolvePromise;
    });
    const record = (chunk) => {
      for (const line of chunk.toString().split(/\r?\n/)) {
        if (!line.trim()) continue;
        log.push(line);
        if (log.length > 400) log.shift();
        const match = line.match(/Listening on (http:\/\/[^\s]+)/);
        if (match && !baseUrl.value) {
          baseUrl.value = match[1].replace(/\/+$/, "");
          listeningResolve();
        }
      }
    };
    server.stdout.on("data", record);
    server.stderr.on("data", record);
    server.on("error", (error) => log.push(`hotreload could not start: ${error.message}`));

    const listenDeadline = Date.now() + options.timeoutMs;
    await Promise.race([
      listening,
      (async () => {
        while (!baseUrl.value && Date.now() < listenDeadline) await sleep(100);
      })(),
    ]);
    if (!baseUrl.value) {
      throw new GateError("server", `hotreload did not print a listening address\n${log.join("\n")}`);
    }
    const pageUrl = `${baseUrl.value}/page`;
    const httpDeadline = Date.now() + options.timeoutMs;
    let lastHttp = "no response";
    while (Date.now() < httpDeadline) {
      try {
        const response = await fetch(pageUrl);
        const body = await response.text();
        if (response.status === 200 && body.includes("__hotreload.js")) break;
        lastHttp = `HTTP ${response.status}`;
      } catch (error) {
        lastHttp = error.message;
      }
      await sleep(250);
    }
    if (Date.now() >= httpDeadline) {
      throw new GateError("server", `${pageUrl} did not serve the client (${lastHttp})`);
    }

    browser = await playwright[options.browser].launch({ headless: true });
    const context = await browser.newContext({ viewport: { width: 1024, height: 768 } });
    page = await context.newPage();
    page.setDefaultTimeout(10_000);
    const pageRequests = [];
    page.on("request", (request) => {
      try {
        const url = new URL(request.url());
        if (url.pathname === "/page") pageRequests.push(request.resourceType());
      } catch {
        // Ignore malformed URLs.
      }
    });

    let done = begin("markup-edit-keeps-script-state");
    await page.goto(pageUrl, { waitUntil: "domcontentloaded" });
    await waitFor(
      page,
      "markup-edit-keeps-script-state",
      () => document.getElementById("cli-gate-copy")?.textContent ?? "",
      (text) => text === "copy before",
      options.timeoutMs,
      "the CLI gate page did not render",
    );
    const baselineDeadline = Date.now() + 10_000;
    while (pageRequests.length < 2 && Date.now() < baselineDeadline) await sleep(100);
    if (pageRequests.length < 2) {
      throw new GateError("markup-edit-keeps-script-state", "the page never fetched its baseline");
    }
    await page.click("#cli-gate-count");
    await page.click("#cli-gate-count");
    await page.evaluate(() => {
      window.__cliGateMarker = "alive";
    });
    const beforeMarkup = await waitForStatus(
      baseUrl.value,
      (status) => status && typeof status.generation === "number",
      10_000,
      "the status endpoint did not answer",
    );
    replaceFile(viewFile, TEMPLATE.replace("copy before", "copy after"));
    await waitFor(
      page,
      "markup-edit-keeps-script-state",
      () => ({
        copy: document.getElementById("cli-gate-copy")?.textContent ?? "",
        count: document.getElementById("cli-gate-count")?.textContent ?? "",
        marker: window.__cliGateMarker ?? null,
      }),
      (state) =>
        state.copy === "copy after" &&
        state.count === "Clicked 2 times" &&
        state.marker === "alive",
      options.timeoutMs,
      "a --markup template edit reloaded the page or lost script state",
    );
    const markupStatus = await waitForStatus(
      baseUrl.value,
      (status) =>
        status &&
        status.change === "markup" &&
        status.generation > beforeMarkup.generation,
      options.timeoutMs,
      "the --markup edit did not report change markup",
    );
    const markupJson = await readStatus(baseUrl.value);
    if (markupJson.change !== "markup") {
      throw new GateError(
        "markup-edit-keeps-script-state",
        `status change is ${JSON.stringify(markupJson.change)}, expected markup`,
      );
    }
    void markupStatus;
    done();

    done = begin("refresh-edit-reloads-with-asset-change");
    replaceFile(assetFile, "v2\n");
    await waitFor(
      page,
      "refresh-edit-reloads-with-asset-change",
      () => ({
        copy: document.getElementById("cli-gate-copy")?.textContent ?? "",
        count: document.getElementById("cli-gate-count")?.textContent ?? "",
        marker: window.__cliGateMarker ?? null,
      }),
      (state) =>
        state.copy === "copy after" &&
        state.count === "Clicked 0 times" &&
        state.marker === null,
      options.timeoutMs,
      "a --refresh asset edit did not reload the page",
    );
    const assetJson = await waitForStatus(
      baseUrl.value,
      (status) =>
        status &&
        status.change === "asset" &&
        status.generation > markupJson.generation,
      options.timeoutMs,
      "the --refresh edit did not report change asset",
    );
    if (assetJson.change !== "asset") {
      throw new GateError(
        "refresh-edit-reloads-with-asset-change",
        `status change is ${JSON.stringify(assetJson.change)}, expected asset`,
      );
    }
    await waitForStatus(
      baseUrl.value,
      (status) =>
        status &&
        status.last_reload &&
        status.last_reload.reason === "asset" &&
        status.last_reload.generation === status.generation,
      options.timeoutMs,
      "the CLI page did not report its asset reload reason",
    );
    done();
  } catch (error) {
    failure = error;
    const current = steps[steps.length - 1];
    if (current && !current.ok) {
      current.error = error.message;
      current.ms = Date.now() - current.started;
    }
  } finally {
    if (page && failure) {
      try {
        mkdirSync(resolve(options.artifactsDir), { recursive: true });
        const screenshot = resolve(
          options.artifactsDir,
          `hotreload-cli-gate-${options.browser}-failure.png`,
        );
        await page.screenshot({ path: screenshot, fullPage: false });
        console.error(`screenshot: ${screenshot}`);
      } catch {
        // Diagnostics must never replace the real failure.
      }
    }
    const status = baseUrl.value ? await readStatus(baseUrl.value) : null;
    if (browser) await browser.close().catch(() => {});
    stopServer(server);
    if (!options.keepTemp && temp) {
      try {
        rmSync(temp, { recursive: true, force: true });
      } catch {
        // The temp directory can be removed on the next run.
      }
    }
    try {
      mkdirSync(resolve(options.artifactsDir), { recursive: true });
      writeFileSync(
        resolve(options.artifactsDir, "hotreload-cli-gate-report.json"),
        JSON.stringify(
          {
            browser: options.browser,
            ok: !failure,
            failedStep: failure?.step ?? null,
            error: failure?.message ?? null,
            steps,
            status,
            serverLogTail: log.slice(-80),
            timestamp: new Date().toISOString(),
          },
          null,
          2,
        ),
      );
    } catch {
      // The report is diagnostics; it must not hide the result.
    }
    if (failure) {
      console.error(`status: ${JSON.stringify(status)}`);
      if (log.length > 0) {
        console.error("\n--- hotreload (last lines) ---");
        for (const line of log.slice(-80)) console.error(line);
      }
      console.error(`\nFAIL ${failure.step ?? "gate"}: ${failure.message}`);
      process.exit(1);
    }
  }
  console.log(
    "\nPASS hotreload CLI gate: --markup keeps script state, --refresh reloads with change asset",
  );
  process.exit(0);
}

main().catch((error) => {
  console.error(`FAIL ${error.step ?? "gate"}: ${error.message}`);
  process.exit(1);
});
