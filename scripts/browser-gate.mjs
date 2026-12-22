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
  unlinkSync,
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
  // A page script and a copy element. The copy edit keeps the same shape, so
  // the live page patches the text and keeps the counter's three clicks and
  // the marker; the structural edit reloads the page and resets both.
  scriptSnippet:
    '\n<button id="gate-count" type="button">Clicked 0 times</button>\n' +
    '<script>\n' +
    '  (() => {\n' +
    '    let clicks = 0;\n' +
    '    const button = document.getElementById("gate-count");\n' +
    '    button.addEventListener("click", () => {\n' +
    '      clicks += 1;\n' +
    '      button.textContent = "Clicked " + clicks + " times";\n' +
    '    });\n' +
    '  })();\n' +
    '</script>\n' +
    '<p id="gate-copy">before</p>\n',
  copyBefore: '<p id="gate-copy">before</p>',
  copyAfter: '<p id="gate-copy">after</p>',
  copyAfterCss: '<p id="gate-copy">after css</p>',
  structuralSnippet: '\n<p id="gate-added">added</p>\n',
  // A non-CSS public asset. Editing it changes no HTML, so it proves the asset
  // lane reloads the page instead of silently patching an identical document.
  assetReloadPath: "public/gate-asset.txt",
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
    gateCount: '#gate-count',
    gateCopy: '#gate-copy',
    gateAdded: '#gate-added',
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

function restoreEdits(saved, scratch) {
  for (const [path, contents] of saved) {
    // Keep the temporary file out of a watched folder: the dev loop would see
    // it as a template or asset change and take the reload lane.
    const temporary = resolve(scratch, `.gate-restore-${process.pid}-${randomUUID()}.tmp`);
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

function edit(file, transform, saved, scratch) {
  const original = readFileSync(file, "utf8");
  if (!saved.has(file)) saved.set(file, original);
  const next = transform(original);
  if (next === original) {
    throw new GateError("edit", `${file} did not change; the scaffold no longer matches APP`);
  }
  // Write the replacement outside the watched folders. A temp file inside
  // views/ or public/ can trigger an extra reload before the rename lands.
  const temporary = resolve(scratch, `.gate-${process.pid}-${randomUUID()}.tmp`);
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
  const created = new Set();
  let server = null;
  let browser = null;
  let page = null;
  let failure = null;

  const paths = {
    template: resolve(appDir, APP.template),
    controller: resolve(appDir, APP.controller),
    stylesheet: resolve(appDir, APP.stylesheet),
    asset: resolve(appDir, APP.assetReloadPath),
  };
  for (const name of ["template", "controller", "stylesheet"]) {
    const path = paths[name];
    if (!existsSync(path)) {
      throw new GateError("scaffold", `missing ${name} at ${path}; is --app-dir a generated app?`);
    }
  }

  try {
    const playwright = await loadPlaywright(resolve(options.playwrightDir));
    // Create the asset before the server takes its baseline, so it is stable
    // until the asset-reload step edits it.
    writeFileSync(paths.asset, "v1\n");
    created.add(paths.asset);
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
      appDir,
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

    done = gateStep("script-setup");
    edit(
      paths.template,
      (text) => `${text}\n${APP.scriptSnippet}`,
      saved,
      appDir,
    );
    await waitFor(
      page,
      "script-setup",
      (selectors) => ({
        button: document.querySelector(selectors.gateCount)?.textContent ?? "",
        copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
      }),
      (state) => state.button === "Clicked 0 times" && state.copy === "before",
      options.stepTimeoutMs,
      "the page script and copy element did not load",
      APP.selectors,
    );
    for (let click = 0; click < 3; click += 1) {
      await page.click(APP.selectors.gateCount);
    }
    await waitFor(
      page,
      "script-setup",
      (selectors) => document.querySelector(selectors.gateCount)?.textContent ?? "",
      (text) => text === "Clicked 3 times",
      options.stepTimeoutMs,
      "the page script did not count three clicks",
      APP.selectors,
    );
    await page.evaluate(() => {
      window.__hotreloadGateMarker = "alive";
    });
    done();

    done = gateStep("script-template-patch");
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.copyBefore)) {
          throw new GateError(
            "script-template-patch",
            `the template no longer contains ${APP.copyBefore}`,
          );
        }
        return text.replace(APP.copyBefore, APP.copyAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "script-template-patch",
      (selectors) => ({
        copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        marker: window.__hotreloadGateMarker ?? null,
      }),
      (state) =>
        state.copy === "after" &&
        state.count === "Clicked 3 times" &&
        state.marker === "alive",
      options.stepTimeoutMs,
      "a text-only template edit reloaded the page or lost the script state",
      APP.selectors,
    );
    done();

    done = gateStep("script-asset-reload");
    edit(
      paths.asset,
      (text) => `${text}v2\n`,
      saved,
      appDir,
    );
    await waitFor(
      page,
      "script-asset-reload",
      (selectors) => ({
        copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        marker: window.__hotreloadGateMarker ?? null,
      }),
      (state) =>
        state.copy === "after" &&
        state.count === "Clicked 0 times" &&
        state.marker === null,
      options.stepTimeoutMs,
      "a public asset edit did not reload the page and reset its script",
      APP.selectors,
    );
    done();

    done = gateStep("script-structure-reload");
    edit(
      paths.template,
      (text) => `${text}\n${APP.structuralSnippet}`,
      saved,
      appDir,
    );
    await waitFor(
      page,
      "script-structure-reload",
      (selectors) => ({
        added: document.querySelector(selectors.gateAdded)?.textContent ?? "",
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        marker: window.__hotreloadGateMarker ?? null,
      }),
      (state) =>
        state.added === "added" &&
        state.count === "Clicked 0 times" &&
        state.marker === null,
      options.stepTimeoutMs,
      "a structural template edit did not reload the page and reset its script",
      APP.selectors,
    );
    done();

    done = gateStep("css-scroll-setup");
    edit(
      paths.stylesheet,
      (text) => `${text}\n${APP.tallSnippet}`,
      saved,
      appDir,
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
    await page.evaluate((selector) => {
      window.__hotreloadGateMarker = "alive";
      const button = document.querySelector(selector);
      for (let click = 0; click < 3; click += 1) button.click();
    }, APP.selectors.gateCount);
    await waitFor(
      page,
      "css-swap",
      (selectors) => document.querySelector(selectors.gateCount)?.textContent ?? "",
      (text) => text === "Clicked 3 times",
      options.stepTimeoutMs,
      "the page script did not count three clicks before the style swap",
      APP.selectors,
    );
    edit(
      paths.stylesheet,
      (text) => `${text}\n${APP.colorSnippet}`,
      saved,
      appDir,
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

    done = gateStep("script-patch-after-css");
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.copyAfter)) {
          throw new GateError(
            "script-patch-after-css",
            `the template no longer contains ${APP.copyAfter}`,
          );
        }
        return text.replace(APP.copyAfter, APP.copyAfterCss);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "script-patch-after-css",
      (selectors) => ({
        copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        marker: window.__hotreloadGateMarker ?? null,
        scroll: Math.round(window.scrollY),
      }),
      (state) =>
        state.copy === "after css" &&
        state.count === "Clicked 3 times" &&
        state.marker === "alive" &&
        state.scroll > 200,
      options.stepTimeoutMs,
      "a template patch after a CSS swap did not keep script state and scroll",
      APP.selectors,
    );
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
      appDir,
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
      appDir,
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
    restoreEdits(saved, appDir);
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
      restoreEdits(saved, appDir);
    }
    if (!options.keepEdits) {
      for (const path of created) {
        try {
          unlinkSync(path);
        } catch {
          // A missing file already satisfies the cleanup.
        }
      }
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
  console.log(
    "\nPASS browser gate: template, script state, asset reload, stylesheet, Rust edit and compiler overlay",
  );
  process.exit(0);
}

main().catch((error) => {
  console.error(`FAIL ${error.step ?? "gate"}: ${error.message}`);
  process.exit(1);
});
