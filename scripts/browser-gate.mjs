#!/usr/bin/env node
// Browser gate for the generated project.
//
// One run proves four promises of `iron dev --refresh` in a real browser:
//   1. a template edit reaches the page with no manual refresh;
//   2. a stylesheet edit swaps in place: the page object, the marker and the
//      scroll position survive, and the stylesheet link is rewritten;
//   3. a Rust edit reaches the page after the child restarts;
//   4. a compile error shows the build overlay while the old page keeps
//      serving, and the overlay clears when the error is fixed.
//
// Usage, against a server you already started:
//   node scripts/browser-gate.mjs --app-dir /path/to/app --base-url http://127.0.0.1:3100
//
// Usage, letting this script start `iron dev --refresh`:
//   node scripts/browser-gate.mjs --app-dir /path/to/app --iron /path/to/iron
//
// Playwright is not a repository dependency. Install it somewhere and point
// `--playwright-dir` at the directory that contains `node_modules`:
//   npm --prefix /tmp/gate-tools install playwright
//   /tmp/gate-tools/node_modules/.bin/playwright install chromium
//
// Exit status is 0 only when all four checks pass. A failure prints the step,
// the last lines of the server log and the observed state, and writes a
// screenshot.

import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

// ---------------------------------------------------------------------------
// The one block to change when the generated application changes.
// Everything the gate assumes about the scaffold lives here.
// ---------------------------------------------------------------------------
const APP = {
  route: "/",
  template: "views/home/index.html.erb",
  controller: "src/controllers/home_controller.rs",
  stylesheet: "public/app.css",
  // The generated controller assigns this exact literal to `title`.
  titleLiteral: '"Welcome to {}"',
  rustTitleLiteral: '"Gate RUST {}"',
  templateSnippet: '\n<p id="gate-template">template-edit-ok</p>\n',
  // Two style edits: the first makes the page tall enough to scroll, the
  // second is the swap that must keep the marker and the scroll position.
  tallSnippet: "\n/* browser-gate: make the page tall enough to hold a scroll. */\nbody { min-height: 300vh; }\n",
  colorSnippet:
    "\n/* browser-gate: a style-only swap must not reload the page. */\nbody { background-color: rgb(1, 2, 3) !important; }\n",
  brokenSnippet: "\nfn gate_broken( {\n",
  selectors: {
    heading: "h1",
    overlay: "#__hotreload_error",
    overlayText: "#__hotreload_error_text",
    swappedLink: 'link[rel~="stylesheet"][href*="__hotreload"]',
    clientScript: 'script[src="/__hotreload.js"]',
    gateTemplate: '#gate-template',
  },
  // Text the layout always renders, so "the page is up" has one definition.
  readyText: "Welcome to",
  rustText: "Gate RUST",
};
// ---------------------------------------------------------------------------

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

function sleepSync(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

class GateError extends Error {
  constructor(step, message) {
    super(message);
    this.step = step;
  }
}

function parseArgs(argv) {
  const options = {
    appDir: ".",
    baseUrl: null,
    iron: "iron",
    port: 3100,
    timeoutMs: 15 * 60 * 1000,
    stepTimeoutMs: 5 * 60 * 1000,
    playwrightDir: ".",
    artifactsDir: ".",
    serverLog: null,
    keepEdits: false,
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
      case "--app-dir":
        options.appDir = value();
        break;
      case "--base-url":
        options.baseUrl = value().replace(/\/+$/, "");
        break;
      case "--iron":
        options.iron = value();
        break;
      case "--port":
        options.port = Number(value());
        break;
      case "--timeout":
        options.timeoutMs = Number(value());
        break;
      case "--step-timeout":
        options.stepTimeoutMs = Number(value());
        break;
      case "--playwright-dir":
        options.playwrightDir = value();
        break;
      case "--artifacts-dir":
        options.artifactsDir = value();
        break;
      case "--server-log":
        options.serverLog = value();
        break;
      case "--keep-edits":
        options.keepEdits = true;
        break;
      case "--help":
      case "-h":
        console.log(
          "Usage: node scripts/browser-gate.mjs --app-dir DIR [--base-url URL] [options]\n\n" +
            "  --app-dir DIR        the generated application to edit (required in practice)\n" +
            "  --base-url URL       attach to a running `iron dev --refresh` server\n" +
            "  --iron PATH          the iron binary to start when --base-url is absent\n" +
            "  --port N             port for the server this script starts (default 3100)\n" +
            "  --timeout MS         total budget for the first page to appear\n" +
            "  --step-timeout MS    budget for each edit to reach the page\n" +
            "  --playwright-dir DIR directory holding node_modules/playwright\n" +
            "  --artifacts-dir DIR  where the failure screenshot is written\n" +
            "  --server-log FILE    also append the server output to FILE\n" +
            "  --keep-edits         do not restore the edited files\n",
        );
        process.exit(0);
        break;
      default:
        throw new GateError("args", `unknown argument ${flag}`);
    }
  }
  if (!Number.isFinite(options.port) || options.port <= 0) {
    throw new GateError("args", "--port must be a positive number");
  }
  if (!Number.isFinite(options.timeoutMs) || options.timeoutMs <= 0) {
    throw new GateError("args", "--timeout must be a positive number");
  }
  return options;
}

async function loadPlaywright(directory) {
  const require = createRequire(resolve(directory, "gate-loader.cjs"));
  let entry;
  try {
    entry = require.resolve("playwright");
  } catch {
    throw new GateError(
      "playwright",
      `playwright is not installed under ${resolve(directory, "node_modules")}. ` +
        "Run: npm --prefix " +
        directory +
        " install playwright && " +
        directory +
        "/node_modules/.bin/playwright install chromium",
    );
  }
  const module = await import(pathToFileURL(entry).href);
  const playwright = module.chromium ? module : (module.default ?? module);
  if (!playwright.chromium) {
    throw new GateError("playwright", `the module at ${entry} has no chromium export`);
  }
  return playwright;
}

function stopServer(child) {
  if (!child) return;
  // On Windows a plain kill can leave the app child alive, and that file lock
  // makes the next Rust restart fail. Kill the whole process tree.
  if (process.platform === "win32") {
    const killer = spawn("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
    });
    killer.on("error", () => child.kill());
    return;
  }
  // The dev server starts the app as a child. Kill the whole process group so
  // the app cannot keep the step's pipes open after the gate has passed.
  try {
    process.kill(-child.pid, "SIGKILL");
  } catch {
    child.kill("SIGKILL");
  }
}

function startServer(options, log) {
  // A bare name is looked up on PATH by spawn; a path must exist.
  const hasSeparator = options.iron.includes("/") || options.iron.includes("\\");
  if (hasSeparator && !existsSync(resolve(options.iron))) {
    throw new GateError(
      "server",
      `cannot find ${resolve(options.iron)}. Build it with "cargo build -p iron-cli" ` +
        "or pass --iron /path/to/target/debug/iron",
    );
  }
  const child = spawn(options.iron, ["dev", "--refresh"], {
    cwd: resolve(options.appDir),
    env: { ...process.env, PORT: String(options.port) },
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
    detached: process.platform !== "win32",
  });
  const record = (chunk) => {
    for (const line of chunk.toString().split(/\r?\n/)) {
      if (!line.trim()) continue;
      log.push(line);
      if (log.length > 400) log.shift();
      if (options.serverLog) {
        try {
          appendFileSync(options.serverLog, `${line}\n`);
        } catch {
          // A log file that cannot be written must not hide the gate result.
        }
      }
    }
  };
  child.stdout.on("data", record);
  child.stderr.on("data", record);
  child.on("error", (error) => log.push(`iron dev could not start: ${error.message}`));
  return child;
}

async function waitForHttp(url, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  let last = "no response";
  while (Date.now() < deadline) {
    try {
      const response = await fetch(url, { redirect: "manual" });
      const body = await response.text();
      if (response.status === 200 && body.includes("__hotreload.js")) return;
      last = `HTTP ${response.status}`;
    } catch (error) {
      last = error.message;
    }
    await sleep(500);
  }
  throw new GateError("server", `${url} did not serve the app with the refresh client (${last})`);
}

// Run one probe in the page until it returns an accepted value. A navigation
// destroys the execution context; that is expected after a reload, so the
// error is retried rather than reported.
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

function gateStep(name) {
  const started = Date.now();
  console.log(`STEP ${name}`);
  return () => console.log(`PASS ${name} (${Date.now() - started} ms)`);
}

function restoreEdits(saved) {
  for (const [path, contents] of saved) {
    const temporary = `${path}.gate-restore-${process.pid}`;
    try {
      writeFileSync(temporary, contents);
      // The watcher may be reading the file; retry the replace briefly.
      for (let attempt = 0; ; attempt += 1) {
        try {
          renameSync(temporary, path);
          break;
        } catch (error) {
          if (attempt >= 20) throw error;
          sleepSync(50);
        }
      }
    } catch (error) {
      console.error(`could not restore ${path}: ${error.message}`);
    }
  }
}

function edit(file, transform, saved) {
  const original = readFileSync(file, "utf8");
  if (!saved.has(file)) saved.set(file, original);
  const next = transform(original);
  if (next === original) {
    throw new GateError("edit", `${file} did not change; the scaffold no longer matches APP`);
  }
  const temporary = `${file}.gate-${process.pid}-${randomUUID()}.tmp`;
  writeFileSync(temporary, next);
  // The watcher may be reading the file at this moment. Retry the replace.
  for (let attempt = 0; ; attempt += 1) {
    try {
      renameSync(temporary, file);
      break;
    } catch (error) {
      if (attempt >= 20) throw error;
      sleepSync(50);
    }
  }
}

async function readStatus(options) {
  if (!options.baseUrl) return null;
  try {
    const response = await fetch(`${options.baseUrl}/__hotreload/status`);
    return await response.json();
  } catch (error) {
    return { error: error.message };
  }
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const appDir = resolve(options.appDir);
  const log = [];
  const saved = new Map();
  let server = null;
  let browser = null;
  let page = null;
  let failure = null;

  const paths = {
    template: resolve(appDir, APP.template),
    controller: resolve(appDir, APP.controller),
    stylesheet: resolve(appDir, APP.stylesheet),
  };
  for (const [name, path] of Object.entries(paths)) {
    if (!existsSync(path)) {
      throw new GateError("scaffold", `missing ${name} at ${path}; is --app-dir a generated app?`);
    }
  }

  try {
    const playwright = await loadPlaywright(resolve(options.playwrightDir));
    if (!options.baseUrl) {
      console.log(`Starting iron dev --refresh in ${appDir}`);
      server = startServer(options, log);
    }
    const baseUrl = options.baseUrl ?? `http://127.0.0.1:${options.port}`;
    await waitForHttp(`${baseUrl}${APP.route}`, options.timeoutMs);

    browser = await playwright.chromium.launch({ headless: true });
    page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
    page.setDefaultTimeout(10_000);

    let done = gateStep("initial-load");
    await page.goto(`${baseUrl}${APP.route}`, { waitUntil: "domcontentloaded" });
    await waitFor(
      page,
      "initial-load",
      (selectors) => document.querySelector(selectors.heading)?.textContent ?? "",
      (text) => text.includes(APP.readyText),
      options.stepTimeoutMs,
      "the home page did not render its heading",
      APP.selectors,
    );
    const injected = await page.evaluate(
      (selector) => Boolean(document.querySelector(selector)),
      APP.selectors.clientScript,
    );
    if (!injected) {
      throw new GateError("initial-load", "the refresh client was not injected");
    }
    done();

    done = gateStep("template-edit");
    edit(
      paths.template,
      (text) => `${text}\n${APP.templateSnippet}`,
      saved,
    );
    await waitFor(
      page,
      "template-edit",
      (selectors) => document.querySelector(selectors.gateTemplate)?.textContent ?? "",
      (text) => text.includes("template-edit-ok"),
      options.stepTimeoutMs,
      "a template edit did not reach the page without a manual refresh",
      APP.selectors,
    );
    done();

    done = gateStep("css-scroll-setup");
    edit(
      paths.stylesheet,
      (text) => `${text}\n${APP.tallSnippet}`,
      saved,
    );
    await waitFor(
      page,
      "css-scroll-setup",
      () => document.documentElement.scrollHeight / window.innerHeight,
      (ratio) => ratio > 2,
      options.stepTimeoutMs,
      "the tall stylesheet did not apply",
    );
    await page.evaluate(() => {
      window.scrollTo(0, 300);
    });
    await waitFor(
      page,
      "css-scroll-setup",
      () => Math.round(window.scrollY),
      (position) => position > 200,
      options.stepTimeoutMs,
      "the page did not scroll, so the scroll check would be meaningless",
    );
    done();

    done = gateStep("css-swap");
    // A reload clears this marker. Its survival proves the page object lived.
    await page.evaluate(() => {
      window.__hotreloadGateMarker = "alive";
    });
    edit(
      paths.stylesheet,
      (text) => `${text}\n${APP.colorSnippet}`,
      saved,
    );
    await waitFor(
      page,
      "css-swap",
      () => getComputedStyle(document.body).backgroundColor,
      (color) => color === "rgb(1, 2, 3)",
      options.stepTimeoutMs,
      "the new stylesheet did not apply",
    );
    const state = await page.evaluate(
      (selectors) => ({
        marker: window.__hotreloadGateMarker ?? null,
        swapped: Boolean(document.querySelector(selectors.swappedLink)),
        scroll: Math.round(window.scrollY),
      }),
      APP.selectors,
    );
    if (state.marker !== "alive") {
      throw new GateError("css-swap", "the page reloaded instead of swapping styles in place");
    }
    if (!state.swapped) {
      throw new GateError("css-swap", "no stylesheet link was rewritten with a cache-busting query");
    }
    if (state.scroll <= 200) {
      throw new GateError(
        "css-swap",
        `the scroll position was lost (scrollY ${state.scroll}); the page object survived but the viewport moved`,
      );
    }
    done();

    done = gateStep("rust-edit");
    edit(
      paths.controller,
      (text) => {
        if (!text.includes(APP.titleLiteral)) {
          throw new GateError(
            "rust-edit",
            `the controller no longer contains ${APP.titleLiteral}`,
          );
        }
        return text.replace(APP.titleLiteral, APP.rustTitleLiteral);
      },
      saved,
    );
    await waitFor(
      page,
      "rust-edit",
      (selectors) => document.querySelector(selectors.heading)?.textContent ?? "",
      (text) => text.includes(APP.rustText),
      options.stepTimeoutMs,
      "a Rust edit did not reach the page; the child may not have restarted",
      APP.selectors,
    );
    done();

    done = gateStep("compile-error");
    edit(
      paths.controller,
      (text) => `${text}\n${APP.brokenSnippet}`,
      saved,
    );
    await waitFor(
      page,
      "compile-error",
      (selectors) => {
        const overlay = document.querySelector(selectors.overlay);
        return {
          visible: Boolean(overlay && overlay.isConnected),
          text: document.querySelector(selectors.overlayText)?.textContent ?? "",
          heading: document.querySelector(selectors.heading)?.textContent ?? "",
        };
      },
      (state) => state.visible,
      options.stepTimeoutMs,
      "a failed build did not show the overlay",
      APP.selectors,
    );
    const failed = await page.evaluate(
      (selectors) => ({
        text: document.querySelector(selectors.overlayText)?.textContent ?? "",
        heading: document.querySelector(selectors.heading)?.textContent ?? "",
      }),
      APP.selectors,
    );
    if (!failed.text.trim()) {
      throw new GateError("compile-error", "the overlay appeared but carries no message");
    }
    if (!failed.heading.includes(APP.rustText)) {
      throw new GateError(
        "compile-error",
        `the old page did not keep serving; heading is ${JSON.stringify(failed.heading)}`,
      );
    }
    done();

    done = gateStep("compile-recovery");
    restoreEdits(saved);
    saved.clear();
    await waitFor(
      page,
      "compile-recovery",
      (selectors) => ({
        overlay: Boolean(document.querySelector(selectors.overlay)),
        heading: document.querySelector(selectors.heading)?.textContent ?? "",
      }),
      (state) => !state.overlay && state.heading.includes(APP.readyText),
      options.stepTimeoutMs,
      "the overlay did not clear or the page did not reload after the fix",
      APP.selectors,
    );
    done();
  } catch (error) {
    failure = error;
  } finally {
    if (!options.keepEdits && saved.size > 0) {
      restoreEdits(saved);
    }
    if (page && failure) {
      try {
        mkdirSync(resolve(options.artifactsDir), { recursive: true });
        const screenshot = resolve(options.artifactsDir, "browser-gate-failure.png");
        await page.screenshot({ path: screenshot, fullPage: false });
        console.error(`screenshot: ${screenshot}`);
        const status = await readStatus(options);
        if (status) console.error(`status: ${JSON.stringify(status)}`);
      } catch {
        // Diagnostics must never replace the real failure.
      }
    }
    if (browser) await browser.close().catch(() => {});
    stopServer(server);
  }

  if (failure) {
    console.error(`\nFAIL ${failure.step ?? "gate"}: ${failure.message}`);
    if (log.length > 0) {
      console.error("\n--- iron dev (last lines) ---");
      for (const line of log.slice(-80)) console.error(line);
    }
    process.exit(1);
  }
  console.log("\nPASS browser gate: template, stylesheet, Rust edit and compiler overlay");
  process.exit(0);
}

main().catch((error) => {
  console.error(`FAIL ${error.step ?? "gate"}: ${error.message}`);
  process.exit(1);
});
