#!/usr/bin/env node
// Browser gate for the generated project.
//
// One run proves the live-refresh promises of `iron dev --refresh` in a real
// browser: stamped baselines, route-scoped notices, unchanged-page no-ops,
// combined CSS + markup edits, cache-safe reloads, CSP-safe overlays and
// inline style patches, reload reason reporting, form/focus/selection
// restore, `<template>` content patching, keyed conditional/list patches,
// cancelling a streamed reload mid-flight, the silent-stream watchdog fallback,
// two tabs on one app and the build-error overlay.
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
//   /tmp/gate-tools/node_modules/.bin/playwright install chromium firefox webkit
//
// The gate edits the generated app before the server starts to add /about,
// /csp, /csp-open and an immutable-cached /gate-immutable.js route, then
// restores every file it changed. Exit status is 0 only when every step
// passes. A failure prints the step and server log, writes a screenshot and
// always writes browser-gate-report.json under --artifacts-dir.

import { spawn, spawnSync } from "node:child_process";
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
import { replayTrace } from "./hotreload-trace-replay.mjs";

// ---------------------------------------------------------------------------
// The one block to change when the generated application changes.
// Everything the gate assumes about the scaffold lives here.
// ---------------------------------------------------------------------------
const APP = {
  route: "/",
  aboutRoute: "/about",
  cspRoute: "/csp",
  cspOpenRoute: "/csp-open",
  template: "views/home/index.html.erb",
  aboutTemplate: "views/home/about.html.erb",
  cspTemplate: "views/home/csp.html.erb",
  cspOpenTemplate: "views/home/csp_open.html.erb",
  layout: "views/layouts/application.html.erb",
  controller: "src/controllers/home_controller.rs",
  routes: "src/routes.rs",
  stylesheet: "public/app.css",
  assetReloadPath: "public/gate-asset.txt",
  immutableAssetPath: "public/gate-immutable.js",
  // The generated controller assigns this exact literal to `title`.
  titleLiteral: '"Welcome to {}"',
  rustTitleLiteral: '"Gate RUST {}"',
  templateSnippet: '\n<p id="gate-template">template-edit-ok</p>\n',
  // A page script, form, inline style and template element. Inserted in one
  // edit, which changes the body shape and reloads; later edits patch in
  // place and keep the state this sets up.
  scriptSnippet:
    '\n<script src="/gate-immutable.js"></script>\n' +
    '<button id="gate-count" type="button">Clicked 0 times</button>\n' +
    "<script>\n" +
    "  (() => {\n" +
    "    let clicks = 0;\n" +
    '    const button = document.getElementById("gate-count");\n' +
    "    button.addEventListener(\"click\", () => {\n" +
    "      clicks += 1;\n" +
    '      button.textContent = "Clicked " + clicks + " times";\n' +
    "    });\n" +
    "  })();\n" +
    "</script>\n" +
    '<p id="gate-copy">before</p>\n' +
    '<form id="gate-form">\n' +
    '  <input id="gate-name" name="name" type="text">\n' +
    '  <textarea id="gate-notes" name="notes"></textarea>\n' +
    '  <select id="gate-color" name="color"><option value="red">Red</option><option value="blue">Blue</option></select>\n' +
    '  <label><input id="gate-agree" name="agree" type="checkbox"> Agree</label>\n' +
    '  <input id="gate-password" name="password" type="password">\n' +
    '  <input id="gate-hidden" name="csrf" type="hidden" value="hidden-default">\n' +
    '  <input id="gate-file" name="file" type="file">\n' +
    "</form>\n" +
    '<style id="gate-inline">.gate-inline-box { color: rgb(10, 20, 30); }</style>\n' +
    '<p id="gate-inline-box" class="gate-inline-box">inline</p>\n' +
    '<template id="gate-tpl"><p id="gate-tpl-text">tpl one</p></template>\n',
  copyBefore: '<p id="gate-copy">before</p>',
  copyAfter: '<p id="gate-copy">after</p>',
  copyAfterCombined: '<p id="gate-copy">after combined</p>',
  copyAfterCancelled: '<p id="gate-copy">after cancelled edit</p>',
  copyAfterFocusCancel: '<p id="gate-copy">after focus cancel edit</p>',
  copyAfterSlow: '<p id="gate-copy">slow baseline</p>',
  copyAfterTwoTabs: '<p id="gate-copy">two tabs template</p>',
  // No id and no data-key: adding an unkeyed element is ambiguous and must keep
  // the shape-changed reload fallback.
  structuralSnippet: '\n<p class="gate-added-unkeyed">added</p>\n',
  dynamicSnippet:
    '\n<section id="gate-dynamic">\n' +
    '  <p id="gate-notice">notice on</p>\n' +
    '  <ul id="gate-list">\n' +
    '    <li data-key="a">A</li>\n' +
    '    <li data-key="b">B</li>\n' +
    '    <li data-key="c">C</li>\n' +
    '  </ul>\n' +
    "</section>\n",
  dynamicOpen: '<section id="gate-dynamic">\n',
  noticeLine: '  <p id="gate-notice">notice on</p>\n',
  noticeBackLine: '  <p id="gate-notice">notice back</p>\n',
  listBefore:
    '  <ul id="gate-list">\n' +
    '    <li data-key="a">A</li>\n' +
    '    <li data-key="b">B</li>\n' +
    '    <li data-key="c">C</li>\n' +
    '  </ul>\n',
  listAfter:
    '  <ul id="gate-list">\n' +
    '    <li data-key="c">C</li>\n' +
    '    <li data-key="a">A</li>\n' +
    '    <li data-key="b">B</li>\n' +
    '  </ul>\n',
  inlineBefore: ".gate-inline-box { color: rgb(10, 20, 30); }",
  inlineAfter: ".gate-inline-box { color: rgb(30, 20, 10); }",
  scriptBefore: "let clicks = 0;",
  scriptAfter: "let clicks = 100;",
  tplBefore: '<p id="gate-tpl-text">tpl one</p>',
  tplAfter: '<p id="gate-tpl-text">tpl two</p>',
  aboutCopyBefore: '<p id="about-copy">about before</p>',
  aboutCopyAfter: '<p id="about-copy">about after</p>',
  cspInlineBefore: "#csp-target { color: rgb(10, 20, 30); }",
  cspInlineAfter: "#csp-target { color: rgb(30, 20, 10); }",
  cspOpenInlineBefore: "#csp-open-target { color: rgb(10, 20, 30); }",
  cspOpenInlineAfter: "#csp-open-target { color: rgb(30, 20, 10); }",
  immutableV1: 'window.__gateImmutable = "v1";\n',
  immutableV2: 'window.__gateImmutable = "v2";\n',
  formValues: {
    name: "Ada Lovelace",
    notes: "Line one and two",
    color: "blue",
    password: "hunter2-secret",
  },
  // Two style edits: the first makes the page tall enough to scroll, the
  // second is the swap that must keep the marker and the scroll position.
  tallSnippet:
    "\n/* browser-gate: make the page tall enough to hold a scroll. */\nbody { min-height: 300vh; }\n",
  colorSnippet:
    "\n/* browser-gate: a style-only swap must not reload the page. */\nbody { background-color: rgb(1, 2, 3) !important; }\n",
  combinedSnippet:
    "\n/* browser-gate: a combined template and style edit. */\nbody { background-color: rgb(4, 5, 6) !important; }\n",
  twoTabsStyle:
    "\n/* browser-gate: a style-only swap with two tabs open. */\nbody { background-color: rgb(7, 8, 9) !important; }\n",
  brokenSnippet: "\nfn gate_broken( {\n",
  selectors: {
    heading: "h1",
    overlay: "#__hotreload_error",
    overlayText: "#__hotreload_error_text",
    copyButton: "#__hotreload_copy",
    dismissButton: "#__hotreload_dismiss",
    saveTrace: "#__hotreload_save_trace",
    swappedLink: 'link[rel~="stylesheet"][href*="__hotreload"]',
    clientScript: 'script[src="/__hotreload.js"]',
    inlineClientScript: 'script[data-hr-inline-style="guarded"]',
    gateTemplate: "#gate-template",
    gateCount: "#gate-count",
    gateCopy: "#gate-copy",
    reloadStep: "#__hotreload_reload_step",
    reloadCancel: "#__hotreload_cancel",
    gateAdded: "p.gate-added-unkeyed",
    gateDynamic: "#gate-dynamic",
    gateNotice: "#gate-notice",
    gateList: "#gate-list",
    gateName: "#gate-name",
    gateNotes: "#gate-notes",
    gateColor: "#gate-color",
    gateAgree: "#gate-agree",
    gatePassword: "#gate-password",
    gateHidden: "#gate-hidden",
    gateInlineBox: "#gate-inline-box",
    gateTpl: "#gate-tpl",
    gateTplText: "#gate-tpl-text",
    aboutCopy: "#about-copy",
    aboutCount: "#about-count",
    cspTarget: "#csp-target",
    cspOpenTarget: "#csp-open-target",
  },
  // Text the layout always renders, so "the page is up" has one definition.
  readyText: "Welcome to",
  rustText: "Gate RUST",
};
// ---------------------------------------------------------------------------

// The conditional-list-patch precondition. `previousCount` is the click count
// measured by the previous template-content-patch step (three setup clicks plus
// three template-patch clicks), not a fixed count from an earlier step.
export function keyedInsertCheck(state, previousCount) {
  if (previousCount !== "Clicked 6 times") {
    return {
      ok: false,
      error: `expected 6 clicks before the keyed insert, got ${previousCount}`,
    };
  }
  const ready = Boolean(
    state &&
      typeof state === "object" &&
      state.count === previousCount &&
      state.scroll > 200 &&
      state.active === "gate-notes" &&
      state.start === 2 &&
      state.end === 6,
  );
  return ready
    ? { ok: true }
    : {
        ok: false,
        error: `unexpected state before the keyed insert: ${JSON.stringify(state)}`,
      };
}

const ABOUT_VIEW = `<section class="hero">
  <h1>About page</h1>
  <p id="about-copy">about before</p>
  <button id="about-count" type="button">About 0</button>
  <script>
    (() => {
      let count = 0;
      const button = document.getElementById("about-count");
      button.addEventListener("click", () => {
        count += 1;
        button.textContent = "About " + count;
      });
    })();
  </script>
</section>
`;

const CSP_VIEW = `<section>
  <h1>CSP page</h1>
  <style id="csp-inline">#csp-target { color: rgb(10, 20, 30); }</style>
  <p id="csp-target">csp target</p>
</section>
`;

// `connect-src 'self'` lets the client fetch the page baseline, so an inline
// style edit patches in place instead of needing the CSP reload fallback.
const CSP_OPEN_VIEW = `<section>
  <h1>CSP open page</h1>
  <style id="csp-open-inline">#csp-open-target { color: rgb(10, 20, 30); }</style>
  <p id="csp-open-target">csp open target</p>
</section>
`;

const CONTROLLER_ADDITIONS = `    }

    async fn action(&mut self, name: &str) -> Result<Response> {
        match name {
            "about" => self.about().await,
            "csp" => self.csp().await,
            "csp_open" => self.csp_open().await,
            "gate_asset" => self.gate_asset().await,
            other => Err(self.unimplemented(other)),
        }
    }
}

impl HomeController {
    async fn about(&mut self) -> Result<Response> {
        self.ctx.assign("title", json!("About this app"));
        self.ctx.render()
    }

    async fn csp(&mut self) -> Result<Response> {
        self.ctx.assign("title", json!("CSP page"));
        Ok(self
            .ctx
            .render()?
            .with_header("Content-Security-Policy", "default-src 'none'"))
    }

    async fn csp_open(&mut self) -> Result<Response> {
        self.ctx.assign("title", json!("CSP open page"));
        Ok(self.ctx.render()?.with_header(
            "Content-Security-Policy",
            "default-src 'none'; style-src 'unsafe-inline'; connect-src 'self'",
        ))
    }

    async fn gate_asset(&mut self) -> Result<Response> {
        let body = std::fs::read_to_string("public/gate-immutable.js").unwrap_or_default();
        Ok(Response::ok()
            .with_header("Content-Type", "application/javascript; charset=utf-8")
            .with_header("Cache-Control", "public, max-age=31536000, immutable")
            .with_body(body))
    }
}
`;

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

function sleepSync(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

export class GateError extends Error {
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
    browser: "chromium",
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
      case "--browser":
        options.browser = value();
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
            "  --browser NAME       chromium (default), firefox or webkit\n" +
            "  --timeout MS         total budget for the first page to appear\n" +
            "  --step-timeout MS    budget for each step\n" +
            "  --playwright-dir DIR directory holding node_modules/playwright\n" +
            "  --artifacts-dir DIR  where the report and failure screenshot are written\n" +
            "  --server-log FILE    also append the server output to FILE\n" +
            "  --keep-edits         do not restore the edited files\n",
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
  if (!Number.isFinite(options.port) || options.port <= 0) {
    throw new GateError("args", "--port must be a positive number");
  }
  if (!Number.isFinite(options.timeoutMs) || options.timeoutMs <= 0) {
    throw new GateError("args", "--timeout must be a positive number");
  }
  if (!Number.isFinite(options.stepTimeoutMs) || options.stepTimeoutMs <= 0) {
    throw new GateError("args", "--step-timeout must be a positive number");
  }
  return options;
}

export async function loadPlaywright(directory, browserName) {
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
        "/node_modules/.bin/playwright install chromium firefox webkit",
    );
  }
  const module = await import(pathToFileURL(entry).href);
  const playwright = module.chromium ? module : (module.default ?? module);
  if (!playwright[browserName]) {
    throw new GateError("playwright", `the module at ${entry} has no ${browserName} export`);
  }
  return playwright;
}

export function stopServer(child) {
  if (!child) return;
  // On Windows a plain kill can leave the app child alive, and that file lock
  // makes the next Rust restart fail. Kill the whole process tree.
  if (process.platform === "win32") {
    // Wait for taskkill: exiting at once can leave the app child alive and
    // holding a file lock before the caller restores files or starts again.
    const killer = spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
    });
    if (killer.error || killer.status !== 0) child.kill();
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

export function startServer(options, log) {
  // A bare name is looked up on PATH by spawn; a path must exist. Accept the
  // bare Unix-style path on Windows too, where the binary has a `.exe` suffix.
  const hasSeparator = options.iron.includes("/") || options.iron.includes("\\");
  let iron = options.iron;
  if (hasSeparator) {
    const candidate = resolve(iron);
    if (existsSync(candidate)) {
      iron = candidate;
    } else if (process.platform === "win32" && existsSync(`${candidate}.exe`)) {
      iron = `${candidate}.exe`;
    } else {
      throw new GateError(
        "server",
        `cannot find ${candidate}. Build it with "cargo build -p iron-cli" ` +
          "or pass --iron /path/to/target/debug/iron",
      );
    }
  }
  const child = spawn(iron, ["dev", "--refresh"], {
    cwd: resolve(options.appDir),
    env: { ...process.env, ...(options.env ?? {}), PORT: String(options.port) },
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

export async function waitForHttp(url, timeoutMs, needle = "__hotreload.js") {
  const deadline = Date.now() + timeoutMs;
  let last = "no response";
  while (Date.now() < deadline) {
    try {
      const response = await fetch(url, { redirect: "manual" });
      const body = await response.text();
      if (response.status === 200 && body.includes(needle)) return;
      last = `HTTP ${response.status}`;
    } catch (error) {
      last = error.message;
    }
    await sleep(500);
  }
  throw new GateError("server", `${url} did not serve the expected page (${last})`);
}

// Run one probe in the page until it returns an accepted value. A navigation
// destroys the execution context; that is expected after a reload, so the
// error is retried rather than reported.
export async function waitFor(page, step, probe, accept, timeoutMs, describe, arg) {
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

export function restoreEdits(saved, scratch) {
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

export function edit(file, transform, saved, scratch) {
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

function baseUrlOf(options) {
  return options.baseUrl ?? `http://127.0.0.1:${options.port}`;
}

async function readStatus(options) {
  try {
    const response = await fetch(`${baseUrlOf(options)}/__hotreload/status`, {
      cache: "no-store",
    });
    return await response.json();
  } catch (error) {
    return { error: error.message };
  }
}

async function waitForStatus(options, predicate, timeoutMs, describe) {
  const deadline = Date.now() + timeoutMs;
  let last = null;
  while (Date.now() < deadline) {
    last = await readStatus(options);
    if (predicate(last)) return last;
    await sleep(100);
  }
  throw new GateError("status", `${describe}. Last status: ${JSON.stringify(last)}`);
}

function ensureScaffold(paths, saved, created, scratch) {
  if (!readFileSync(paths.routes, "utf8").includes('"/about"')) {
    edit(
      paths.routes,
      (text) => {
        const anchor = '    app.root::<HomeController>("index");';
        if (!text.includes(anchor)) {
          throw new GateError("scaffold", "routes.rs no longer contains the root route");
        }
        return text.replace(
          anchor,
          `${anchor}\n` +
            '    app.get::<HomeController>("/about", "about");\n' +
            '    app.get::<HomeController>("/csp", "csp");\n' +
            '    app.get::<HomeController>("/csp-open", "csp_open");\n' +
            '    app.get::<HomeController>("/gate-immutable.js", "gate_asset");',
        );
      },
      saved,
      scratch,
    );
  }
  if (!readFileSync(paths.controller, "utf8").includes("async fn about")) {
    edit(
      paths.controller,
      (text) => {
        const anchor = "        self.ctx.render()\n    }\n}\n";
        if (!text.includes(anchor)) {
          throw new GateError("scaffold", "the controller no longer has the index method");
        }
        return text.replace(anchor, `        self.ctx.render()\n${CONTROLLER_ADDITIONS}`);
      },
      saved,
      scratch,
    );
  }
  for (const [file, contents] of [
    [paths.aboutTemplate, ABOUT_VIEW],
    [paths.cspTemplate, CSP_VIEW],
    [paths.cspOpenTemplate, CSP_OPEN_VIEW],
  ]) {
    if (!existsSync(file)) {
      writeFileSync(file, contents);
      created.add(file);
    }
  }
}

function formatDuration(ms) {
  const seconds = ms / 1000;
  if (seconds < 60) return `${seconds.toFixed(1)} s`;
  const minutes = Math.floor(seconds / 60);
  return `${minutes} min ${(seconds - minutes * 60).toFixed(1)} s`;
}

async function main() {
  const runStarted = Date.now();
  const options = parseArgs(process.argv.slice(2));
  const appDir = resolve(options.appDir);
  const log = [];
  const saved = new Map();
  const created = new Set();
  const steps = [];
  let server = null;
  let browser = null;
  let page = null;
  let failure = null;

  const paths = {
    template: resolve(appDir, APP.template),
    aboutTemplate: resolve(appDir, APP.aboutTemplate),
    cspTemplate: resolve(appDir, APP.cspTemplate),
    cspOpenTemplate: resolve(appDir, APP.cspOpenTemplate),
    layout: resolve(appDir, APP.layout),
    controller: resolve(appDir, APP.controller),
    routes: resolve(appDir, APP.routes),
    stylesheet: resolve(appDir, APP.stylesheet),
    asset: resolve(appDir, APP.assetReloadPath),
    immutable: resolve(appDir, APP.immutableAssetPath),
  };
  for (const name of ["template", "layout", "controller", "routes", "stylesheet"]) {
    const path = paths[name];
    if (!existsSync(path)) {
      throw new GateError("scaffold", `missing ${name} at ${path}; is --app-dir a generated app?`);
    }
  }

  const begin = (name) => {
    const entry = { name, ok: false, skipped: false, ms: 0, started: Date.now() };
    steps.push(entry);
    console.log(`STEP ${name}`);
    return () => {
      entry.ok = true;
      entry.ms = Date.now() - entry.started;
      console.log(`PASS ${name} (${entry.ms} ms)`);
    };
  };
  const skip = (name, reason) => {
    const entry = { name, ok: false, skipped: true, reason, ms: 0, started: Date.now() };
    steps.push(entry);
    console.log(`SKIP ${name}: ${reason}`);
  };
  const printSummary = (failed) => {
    const passed = steps.filter((entry) => entry.ok).length;
    const skipped = steps.filter((entry) => entry.skipped);
    const failing = steps.filter((entry) => !entry.ok && !entry.skipped).length;
    console.log("\nSummary");
    console.log(`  Browser: ${options.browser}`);
    console.log(`  Result: ${failed ? "FAIL" : "PASS"}`);
    console.log(`  Steps passed: ${passed}`);
    console.log(`  Steps skipped: ${skipped.length}`);
    if (failed) console.log(`  Steps failed: ${failing}`);
    for (const entry of skipped) {
      console.log(`    - ${entry.name}: ${entry.reason ?? "skipped"}`);
    }
    console.log(`  Time taken: ${formatDuration(Date.now() - runStarted)}`);
  };

  try {
    const playwright = await loadPlaywright(resolve(options.playwrightDir), options.browser);
    ensureScaffold(paths, saved, created, appDir);
    writeFileSync(paths.asset, "v1\n");
    created.add(paths.asset);
    writeFileSync(paths.immutable, APP.immutableV1);
    created.add(paths.immutable);
    if (!options.baseUrl) {
      console.log(`Starting iron dev --refresh in ${appDir}`);
      server = startServer(options, log);
    }
    const baseUrl = baseUrlOf(options);
    await waitForHttp(`${baseUrl}${APP.route}`, options.timeoutMs);
    if (options.baseUrl) {
      await waitForHttp(`${baseUrl}${APP.aboutRoute}`, options.timeoutMs);
      await waitForHttp(`${baseUrl}${APP.cspRoute}`, options.timeoutMs, "data-hr-inline-style");
    }

    browser = await playwright[options.browser].launch({ headless: true });
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    // Clipboard permission is available in Chromium; WebKit rejects the
    // permission name. Firefox and WebKit use the client's selection copy
    // fallback instead.
    if (options.browser === "chromium") {
      try {
        await context.grantPermissions(["clipboard-read", "clipboard-write"]);
      } catch {
        // The selection copy fallback still runs without the grant.
      }
    }
    page = await context.newPage();
    page.setDefaultTimeout(10_000);
    const storedWrites = [];
    await page.exposeFunction("__gateRecordStored", (key, value) => {
      storedWrites.push({ key, value });
    });
    await page.addInitScript(() => {
      const original = Storage.prototype.setItem;
      Storage.prototype.setItem = function (key, value) {
        try {
          if (typeof window.__gateRecordStored === "function") {
            window.__gateRecordStored(String(key), String(value));
          }
        } catch {
          // Recording must never break the page's own storage write.
        }
        return original.call(this, key, value);
      };
      // Keep the DOM patch transaction log for failure capture. Each progress
      // event is one read/transform/write/swap step with its trace tag.
      window.__gatePatchLog = [];
      window.addEventListener("hotreload:progress", (event) => {
        const detail = event && event.detail ? event.detail : {};
        const entry = {
          id: detail.id ?? null,
          generation: detail.generation ?? null,
          stage: detail.stage ?? null,
          state: detail.state ?? null,
          tag: detail.tag ?? null,
        };
        if (detail.reason) entry.reason = detail.reason;
        window.__gatePatchLog.push(entry);
        if (window.__gatePatchLog.length > 200) window.__gatePatchLog.shift();
      });
    });
    const pageRequests = [];
    page.on("request", (request) => {
      try {
        const url = new URL(request.url());
        pageRequests.push({ pathname: url.pathname, type: request.resourceType() });
      } catch {
        // A malformed URL cannot be counted.
      }
    });
    const countRequests = (pathname) =>
      pageRequests.filter((entry) => entry.pathname === pathname).length;

    // ---------------------------------------------------------------- setup
    let done = begin("initial-load");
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
    const stamp = await page.evaluate(
      (selector) => document.querySelector(selector)?.getAttribute("data-hr-generation"),
      APP.selectors.clientScript,
    );
    if (stamp === null) {
      throw new GateError("initial-load", "the injected client has no generation stamp");
    }
    done();

    done = begin("cache-headers");
    const pageResponse = await fetch(`${baseUrl}${APP.route}`, { cache: "no-store" });
    const pageHtml = await pageResponse.text();
    if (pageResponse.headers.get("cache-control") !== "no-store") {
      throw new GateError(
        "cache-headers",
        `HTML cache-control is ${pageResponse.headers.get("cache-control")}`,
      );
    }
    if (!pageHtml.includes("data-hr-generation=")) {
      throw new GateError("cache-headers", "HTML has no generation stamp");
    }
    const immutableResponse = await fetch(`${baseUrl}/gate-immutable.js`);
    const immutableBody = await immutableResponse.text();
    if (immutableResponse.headers.get("cache-control") !== "no-store") {
      throw new GateError(
        "cache-headers",
        `immutable asset cache-control is ${immutableResponse.headers.get("cache-control")}`,
      );
    }
    if (!immutableBody.includes("v1")) {
      throw new GateError("cache-headers", "immutable asset body is not v1");
    }
    done();

    done = begin("script-setup");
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
        immutable: window.__gateImmutable ?? null,
        inlineColor: document.querySelector(selectors.gateInlineBox)
          ? getComputedStyle(document.querySelector(selectors.gateInlineBox)).color
          : "",
      }),
      (state) =>
        state.button === "Clicked 0 times" &&
        state.copy === "before" &&
        state.immutable === "v1" &&
        state.inlineColor === "rgb(10, 20, 30)",
      options.stepTimeoutMs,
      "the page script, immutable asset and inline style did not load",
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

    // ------------------------------------------------- route scope and no-op
    done = begin("route-scoped-notice");
    const aboutPage = await context.newPage();
    aboutPage.setDefaultTimeout(10_000);
    const aboutRequests = [];
    aboutPage.on("request", (request) => {
      try {
        const url = new URL(request.url());
        if (url.pathname === APP.aboutRoute) aboutRequests.push(request.resourceType());
      } catch {
        // Ignore malformed URLs.
      }
    });
    await aboutPage.goto(`${baseUrl}${APP.aboutRoute}`, { waitUntil: "domcontentloaded" });
    await waitFor(
      aboutPage,
      "route-scoped-notice",
      (selectors) => document.querySelector(selectors.aboutCopy)?.textContent ?? "",
      (text) => text === "about before",
      options.stepTimeoutMs,
      "the about page did not render",
      APP.selectors,
    );
    const baselineDeadline = Date.now() + 10_000;
    while (aboutRequests.length < 2 && Date.now() < baselineDeadline) await sleep(100);
    if (aboutRequests.length < 2) {
      throw new GateError("route-scoped-notice", "the about page never fetched its baseline");
    }
    await aboutPage.evaluate(() => {
      window.__aboutMarker = "alive";
    });
    await aboutPage.click(APP.selectors.aboutCount);
    await aboutPage.click(APP.selectors.aboutCount);
    await waitFor(
      aboutPage,
      "route-scoped-notice",
      (selectors) => document.querySelector(selectors.aboutCount)?.textContent ?? "",
      (text) => text === "About 2",
      options.stepTimeoutMs,
      "the about page script did not count",
      APP.selectors,
    );
    const aboutRequestsBefore = aboutRequests.length;
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.copyBefore)) {
          throw new GateError("route-scoped-notice", `the template no longer contains ${APP.copyBefore}`);
        }
        return text.replace(APP.copyBefore, APP.copyAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "route-scoped-notice",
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
    await waitForStatus(
      options,
      (status) =>
        status &&
        status.change === "markup" &&
        Array.isArray(status.paths) &&
        status.paths.includes(APP.route) &&
        !status.paths.includes(APP.aboutRoute),
      options.stepTimeoutMs,
      "the markup notice was not scoped to the home route",
    );
    await sleep(700);
    const aboutState = await aboutPage.evaluate(
      (selectors) => ({
        marker: window.__aboutMarker ?? null,
        count: document.querySelector(selectors.aboutCount)?.textContent ?? "",
        copy: document.querySelector(selectors.aboutCopy)?.textContent ?? "",
      }),
      APP.selectors,
    );
    if (
      aboutState.marker !== "alive" ||
      aboutState.count !== "About 2" ||
      aboutState.copy !== "about before"
    ) {
      throw new GateError(
        "route-scoped-notice",
        `the unaffected about page changed or reloaded: ${JSON.stringify(aboutState)}`,
      );
    }
    if (aboutRequests.length !== aboutRequestsBefore) {
      throw new GateError(
        "route-scoped-notice",
        `the unaffected about page fetched HTML again (${aboutRequestsBefore} -> ${aboutRequests.length})`,
      );
    }
    done();

    done = begin("unchanged-markup-noop");
    const statusBeforeNoop = await readStatus(options);
    const homeRequestsBeforeNoop = countRequests(APP.route);
    const unusedView = resolve(appDir, "views/home/gate-unused.html.erb");
    // A unique body means a stale file left by an interrupted run still
    // changes the view fingerprint when this step writes it.
    writeFileSync(unusedView, `<p>unused ${randomUUID()}</p>\n`);
    created.add(unusedView);
    await waitForStatus(
      options,
      (status) =>
        status &&
        status.generation > statusBeforeNoop.generation &&
        status.change === "markup" &&
        Array.isArray(status.paths) &&
        status.paths.length === 0,
      options.stepTimeoutMs,
      "a new unused view did not produce an unscoped markup generation",
    );
    await sleep(900);
    const noopState = await page.evaluate(
      (selectors) => ({
        marker: window.__hotreloadGateMarker ?? null,
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
      }),
      APP.selectors,
    );
    if (
      noopState.marker !== "alive" ||
      noopState.count !== "Clicked 3 times" ||
      noopState.copy !== "after"
    ) {
      throw new GateError("unchanged-markup-noop", `an unchanged page reloaded: ${JSON.stringify(noopState)}`);
    }
    if (countRequests(APP.route) <= homeRequestsBeforeNoop) {
      throw new GateError(
        "unchanged-markup-noop",
        "the markup notice did not fetch the page HTML for comparison",
      );
    }
    const aboutNoop = await aboutPage.evaluate(
      (selectors) => ({
        marker: window.__aboutMarker ?? null,
        count: document.querySelector(selectors.aboutCount)?.textContent ?? "",
      }),
      APP.selectors,
    );
    if (aboutNoop.marker !== "alive" || aboutNoop.count !== "About 2") {
      throw new GateError(
        "unchanged-markup-noop",
        `an unchanged about page reloaded: ${JSON.stringify(aboutNoop)}`,
      );
    }
    done();

    // ------------------------------------------------------------ style lane
    done = begin("css-tall-setup");
    edit(
      paths.stylesheet,
      (text) => `${text}\n${APP.tallSnippet}`,
      saved,
      appDir,
    );
    await waitFor(
      page,
      "css-tall-setup",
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
      "css-tall-setup",
      () => Math.round(window.scrollY),
      (position) => position > 200,
      options.stepTimeoutMs,
      "the page did not scroll, so the scroll check would be meaningless",
    );
    const tallState = await page.evaluate(
      (selectors) => ({
        marker: window.__hotreloadGateMarker ?? null,
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
      }),
      APP.selectors,
    );
    if (tallState.marker !== "alive" || tallState.count !== "Clicked 3 times") {
      throw new GateError("css-tall-setup", "the stylesheet edit reloaded the page");
    }
    done();

    done = begin("css-swap");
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
    const cssState = await page.evaluate(
      (selectors) => ({
        marker: window.__hotreloadGateMarker ?? null,
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        swapped: Boolean(document.querySelector(selectors.swappedLink)),
        scroll: Math.round(window.scrollY),
      }),
      APP.selectors,
    );
    if (cssState.marker !== "alive" || cssState.count !== "Clicked 3 times") {
      throw new GateError("css-swap", "the page reloaded instead of swapping styles in place");
    }
    if (!cssState.swapped) {
      throw new GateError("css-swap", "no stylesheet link was rewritten with a cache-busting query");
    }
    if (cssState.scroll <= 200) {
      throw new GateError(
        "css-swap",
        `the scroll position was lost (scrollY ${cssState.scroll}); the page object survived but the viewport moved`,
      );
    }
    done();

    // ----------------------------------- asset reload, form state and cache
    done = begin("asset-reload-form-restore");
    await page.fill(APP.selectors.gateName, APP.formValues.name);
    await page.fill(APP.selectors.gateNotes, APP.formValues.notes);
    await page.selectOption(APP.selectors.gateColor, APP.formValues.color);
    await page.check(APP.selectors.gateAgree);
    await page.fill(APP.selectors.gatePassword, APP.formValues.password);
    await page.evaluate((selectors) => {
      document.querySelector(selectors.gateHidden).value = "hidden-secret";
      const notes = document.querySelector(selectors.gateNotes);
      notes.focus();
      notes.setSelectionRange(2, 6);
      window.scrollTo(0, 300);
    }, APP.selectors);
    await waitFor(
      page,
      "asset-reload-form-restore",
      (selectors) => ({
        active: document.activeElement?.id ?? "",
        start: document.querySelector(selectors.gateNotes)?.selectionStart ?? -1,
        end: document.querySelector(selectors.gateNotes)?.selectionEnd ?? -1,
        scroll: Math.round(window.scrollY),
      }),
      (state) =>
        state.active === "gate-notes" &&
        state.start === 2 &&
        state.end === 6 &&
        state.scroll > 200,
      options.stepTimeoutMs,
      "the form was not ready before the asset reload",
      APP.selectors,
    );
    const storedBefore = storedWrites.length;
    edit(paths.immutable, () => APP.immutableV2, saved, appDir);
    await waitFor(
      page,
      "asset-reload-form-restore",
      (selectors) => ({
        immutable: window.__gateImmutable ?? null,
        marker: window.__hotreloadGateMarker ?? null,
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        name: document.querySelector(selectors.gateName)?.value ?? "",
        notes: document.querySelector(selectors.gateNotes)?.value ?? "",
        color: document.querySelector(selectors.gateColor)?.value ?? "",
        agree: Boolean(document.querySelector(selectors.gateAgree)?.checked),
        password: document.querySelector(selectors.gatePassword)?.value ?? "",
        hidden: document.querySelector(selectors.gateHidden)?.value ?? "",
        active: document.activeElement?.id ?? "",
        start: document.querySelector(selectors.gateNotes)?.selectionStart ?? -1,
        end: document.querySelector(selectors.gateNotes)?.selectionEnd ?? -1,
        scroll: Math.round(window.scrollY),
      }),
      (state) =>
        state.immutable === "v2" &&
        state.marker === null &&
        state.count === "Clicked 0 times" &&
        state.name === APP.formValues.name &&
        state.notes === APP.formValues.notes &&
        state.color === APP.formValues.color &&
        state.agree === true &&
        state.password === "" &&
        state.hidden === "hidden-default" &&
        state.active === "gate-notes" &&
        state.start === 2 &&
        state.end === 6 &&
        state.scroll > 200,
      options.stepTimeoutMs,
      "the asset reload did not run the new code or restore the safe form state",
      APP.selectors,
    );
    const assetStatus = await waitForStatus(
      options,
      (status) =>
        status &&
        status.last_reload &&
        status.last_reload.reason === "asset" &&
        status.last_reload.generation === status.generation,
      options.stepTimeoutMs,
      "the asset reload reason was not reported",
    );
    await sleep(150);
    const stateWrites = storedWrites
      .slice(storedBefore)
      .filter((entry) => entry.key === "__hotreload_state");
    if (stateWrites.length === 0) {
      throw new GateError(
        "asset-reload-form-restore",
        "the client did not store a form snapshot before the reload",
      );
    }
    const storedState = stateWrites[stateWrites.length - 1].value;
    if (
      !storedState.includes(APP.formValues.name) ||
      !storedState.includes(APP.formValues.notes)
    ) {
      throw new GateError(
        "asset-reload-form-restore",
        "the stored snapshot is missing safe field values",
      );
    }
    for (const secret of [APP.formValues.password, "hidden-secret"]) {
      if (storedState.includes(secret)) {
        throw new GateError(
          "asset-reload-form-restore",
          `the stored snapshot contains a secret: ${secret}`,
        );
      }
    }
    void assetStatus;
    done();

    // ------------------------------------------- removed form field
    done = begin("removed-field-ignored");
    await page.fill(APP.selectors.gateName, "Grace Hopper");
    await page.selectOption(APP.selectors.gateColor, "blue");
    await page.evaluate((selectors) => {
      const notes = document.querySelector(selectors.gateNotes);
      notes.focus();
      notes.setSelectionRange(1, 4);
    }, APP.selectors);
    edit(
      paths.template,
      (text) => {
        const field =
          '  <select id="gate-color" name="color"><option value="red">Red</option><option value="blue">Blue</option></select>\n';
        if (!text.includes(field)) {
          throw new GateError("removed-field-ignored", "the template no longer contains the color field");
        }
        return text.replace(field, "");
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "removed-field-ignored",
      (selectors) => ({
        color: Boolean(document.querySelector(selectors.gateColor)),
        name: document.querySelector(selectors.gateName)?.value ?? "",
        notes: document.querySelector(selectors.gateNotes)?.value ?? "",
        active: document.activeElement?.id ?? "",
        start: document.querySelector(selectors.gateNotes)?.selectionStart ?? -1,
        end: document.querySelector(selectors.gateNotes)?.selectionEnd ?? -1,
      }),
      (state) =>
        state.color === false &&
        state.name === "Grace Hopper" &&
        state.notes === "Line one and two" &&
        state.active === "gate-notes" &&
        state.start === 1 &&
        state.end === 4,
      options.stepTimeoutMs,
      "a removed form field blocked restore of the remaining fields",
      APP.selectors,
    );
    done();

    // ------------------------------------------- combined CSS and markup edit
    done = begin("combined-markup-style");
    await page.evaluate(
      (selectors) => {
        window.__hotreloadGateMarker = "alive";
        const button = document.querySelector(selectors.gateCount);
        for (let click = 0; click < 3; click += 1) button.click();
        window.scrollTo(0, 300);
      },
      APP.selectors,
    );
    await waitFor(
      page,
      "combined-markup-style",
      (selectors) => ({
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        scroll: Math.round(window.scrollY),
      }),
      (state) => state.count === "Clicked 3 times" && state.scroll > 200,
      options.stepTimeoutMs,
      "the page was not ready for the combined edit",
      APP.selectors,
    );
    const baselineColor = await page.evaluate(
      () => getComputedStyle(document.body).backgroundColor,
    );
    const templateOriginal = readFileSync(paths.template, "utf8");
    const cssOriginal = readFileSync(paths.stylesheet, "utf8");
    if (!saved.has(paths.template)) saved.set(paths.template, templateOriginal);
    if (!saved.has(paths.stylesheet)) saved.set(paths.stylesheet, cssOriginal);
    if (!templateOriginal.includes(APP.copyAfter)) {
      throw new GateError(
        "combined-markup-style",
        `the template no longer contains ${APP.copyAfter}`,
      );
    }
    // Write both temporary files first, then rename both back-to-back so the
    // watcher's scan sees the template and stylesheet in one generation. On a
    // slow CI filesystem the two renames can still land in separate scans;
    // restore the pair and try the combined burst again (up to three times)
    // instead of waiting five minutes for a generation that will never come.
    const replacePair = (templateText, cssText) => {
      const templateTemp = resolve(appDir, `.gate-${process.pid}-${randomUUID()}.tmp`);
      const cssTemp = resolve(appDir, `.gate-${process.pid}-${randomUUID()}.tmp`);
      writeFileSync(templateTemp, templateText);
      writeFileSync(cssTemp, cssText);
      renameSync(templateTemp, paths.template);
      renameSync(cssTemp, paths.stylesheet);
    };
    const waitStatusSettled = async (afterGeneration) => {
      const deadline = Date.now() + options.stepTimeoutMs;
      let previous = null;
      let stable = 0;
      let last = null;
      while (Date.now() < deadline) {
        last = await readStatus(options);
        if (last && !last.building && last.generation > afterGeneration) {
          if (
            previous &&
            last.generation === previous.generation &&
            last.change === previous.change
          ) {
            stable += 1;
            if (stable >= 2) return last;
          } else {
            stable = 0;
          }
          previous = last;
        }
        await sleep(100);
      }
      return last;
    };
    const combinedTemplate = templateOriginal.replace(APP.copyAfter, APP.copyAfterCombined);
    const combinedCss = `${cssOriginal}\n${APP.combinedSnippet}`;
    let combinedGeneration = 0;
    for (let attempt = 1; attempt <= 3; attempt += 1) {
      if (attempt > 1) {
        const beforeRestore = await readStatus(options);
        replacePair(templateOriginal, cssOriginal);
        await waitFor(
          page,
          "combined-markup-style",
          (selectors) => ({
            copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
            color: getComputedStyle(document.body).backgroundColor,
            marker: window.__hotreloadGateMarker ?? null,
            count: document.querySelector(selectors.gateCount)?.textContent ?? "",
            scroll: Math.round(window.scrollY),
          }),
          (state) =>
            state.copy === APP.copyAfter &&
            state.color === baselineColor &&
            state.marker === "alive" &&
            state.count === "Clicked 3 times" &&
            state.scroll > 200,
          options.stepTimeoutMs,
          "the page did not return to the baseline before retrying the combined edit",
          APP.selectors,
        );
        await waitStatusSettled(beforeRestore.generation);
      }
      const before = await readStatus(options);
      replacePair(combinedTemplate, combinedCss);
      await waitFor(
        page,
        "combined-markup-style",
        (selectors) => ({
          copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
          color: getComputedStyle(document.body).backgroundColor,
          marker: window.__hotreloadGateMarker ?? null,
          count: document.querySelector(selectors.gateCount)?.textContent ?? "",
          scroll: Math.round(window.scrollY),
        }),
        (state) =>
          state.copy === "after combined" &&
          state.color === "rgb(4, 5, 6)" &&
          state.marker === "alive" &&
          state.count === "Clicked 3 times" &&
          state.scroll > 200,
        options.stepTimeoutMs,
        "a combined template and stylesheet edit did not apply both changes while keeping page state",
        APP.selectors,
      );
      const combinedStatus = await waitStatusSettled(before.generation);
      if (
        combinedStatus &&
        combinedStatus.change === "markup-style" &&
        combinedStatus.generation === before.generation + 1
      ) {
        combinedGeneration = combinedStatus.generation;
        done();
        break;
      }
      if (attempt === 3) {
        const message =
          combinedStatus && combinedStatus.change === "markup-style"
            ? `the combined edit produced ${combinedStatus.generation - before.generation} generations instead of one`
            : `the combined edit was not one markup-style generation. Last status: ${JSON.stringify(combinedStatus)}`;
        throw new GateError("status", message);
      }
    }

    // ---------------------------------------- inline style and template patch
    done = begin("inline-style-patch");
    const beforeInline = await page.evaluate(
      (selectors) => ({
        color: getComputedStyle(document.querySelector(selectors.gateInlineBox)).color,
        marker: window.__hotreloadGateMarker ?? null,
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        scroll: Math.round(window.scrollY),
      }),
      APP.selectors,
    );
    if (
      beforeInline.color !== "rgb(10, 20, 30)" ||
      beforeInline.marker !== "alive" ||
      beforeInline.count !== "Clicked 3 times" ||
      beforeInline.scroll <= 200
    ) {
      throw new GateError(
        "inline-style-patch",
        `unexpected state before the inline style edit: ${JSON.stringify(beforeInline)}`,
      );
    }
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.inlineBefore)) {
          throw new GateError("inline-style-patch", `the template no longer contains ${APP.inlineBefore}`);
        }
        return text.replace(APP.inlineBefore, APP.inlineAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "inline-style-patch",
      (selectors) => ({
        color: getComputedStyle(document.querySelector(selectors.gateInlineBox)).color,
        marker: window.__hotreloadGateMarker ?? null,
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        scroll: Math.round(window.scrollY),
      }),
      (state) =>
        state.color === "rgb(30, 20, 10)" &&
        state.marker === "alive" &&
        state.count === "Clicked 3 times" &&
        state.scroll > 200,
      options.stepTimeoutMs,
      "an inline style edit reloaded the page or lost state",
      APP.selectors,
    );
    await waitForStatus(
      options,
      (status) =>
        status && status.change === "markup" && status.generation > combinedGeneration,
      options.stepTimeoutMs,
      "the inline style edit did not produce a markup generation",
    );
    done();

    done = begin("template-content-patch");
    await page.evaluate(
      (selectors) => {
        const text = document.querySelector(selectors.gateTpl).content.querySelector(selectors.gateTplText);
        text.dataset.state = "kept";
        window.__hotreloadGateMarker = "alive";
        const button = document.querySelector(selectors.gateCount);
        button.click();
        button.click();
        button.click();
      },
      APP.selectors,
    );
    const tplBefore = await page.evaluate(
      (selectors) => ({
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        scroll: Math.round(window.scrollY),
      }),
      APP.selectors,
    );
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.tplBefore)) {
          throw new GateError("template-content-patch", `the template no longer contains ${APP.tplBefore}`);
        }
        return text.replace(APP.tplBefore, APP.tplAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "template-content-patch",
      (selectors) => ({
        text: document.querySelector(selectors.gateTpl)?.content.querySelector(selectors.gateTplText)?.textContent ?? "",
        state: document.querySelector(selectors.gateTpl)?.content.querySelector(selectors.gateTplText)?.dataset.state ?? null,
        marker: window.__hotreloadGateMarker ?? null,
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        scroll: Math.round(window.scrollY),
      }),
      (state) =>
        state.text === "tpl two" &&
        state.state === "kept" &&
        state.marker === "alive" &&
        state.count === tplBefore.count &&
        state.scroll > 200,
      options.stepTimeoutMs,
      "a template content edit reloaded the page or lost template state",
      APP.selectors,
    );
    done();

    // ------------------------- keyed conditional block and reordered list
    done = begin("conditional-list-patch");
    await page.evaluate((selectors) => {
      window.__hotreloadGateMarker = "alive";
      document.querySelector(selectors.gateName).value = "Ada Lovelace";
      const notes = document.querySelector(selectors.gateNotes);
      notes.focus();
      notes.setSelectionRange(2, 6);
      window.scrollTo(0, 300);
    }, APP.selectors);
    const keyedBefore = await page.evaluate(
      (selectors) => ({
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        scroll: Math.round(window.scrollY),
        active: document.activeElement?.id ?? "",
        start: document.querySelector(selectors.gateNotes)?.selectionStart ?? -1,
        end: document.querySelector(selectors.gateNotes)?.selectionEnd ?? -1,
      }),
      APP.selectors,
    );
    const keyedCheck = keyedInsertCheck(keyedBefore, tplBefore.count);
    if (!keyedCheck.ok) {
      throw new GateError("conditional-list-patch", keyedCheck.error);
    }
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.copyAfterCombined)) {
          throw new GateError("conditional-list-patch", `the template no longer contains ${APP.copyAfterCombined}`);
        }
        return text.replace(APP.copyAfterCombined, APP.copyAfterCombined + APP.dynamicSnippet);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "conditional-list-patch",
      (selectors) => {
        const section = document.querySelector(selectors.gateDynamic);
        const list = document.querySelector(selectors.gateList);
        const notes = document.querySelector(selectors.gateNotes);
        return {
          notice: document.querySelector(selectors.gateNotice)?.textContent ?? "",
          notices: document.querySelectorAll(selectors.gateNotice).length,
          sections: document.querySelectorAll(selectors.gateDynamic).length,
          lists: document.querySelectorAll(selectors.gateList).length,
          order: list ? Array.from(list.children).map((item) => item.dataset.key).join(",") : "",
          items: list ? list.children.length : -1,
          section: Boolean(section),
          marker: window.__hotreloadGateMarker ?? null,
          count: document.querySelector(selectors.gateCount)?.textContent ?? "",
          name: document.querySelector(selectors.gateName)?.value ?? "",
          active: document.activeElement?.id ?? "",
          start: notes?.selectionStart ?? -1,
          end: notes?.selectionEnd ?? -1,
          scroll: Math.round(window.scrollY),
        };
      },
      (state) =>
        state.notice === "notice on" &&
        state.notices === 1 &&
        state.sections === 1 &&
        state.lists === 1 &&
        state.order === "a,b,c" &&
        state.items === 3 &&
        state.section === true &&
        state.marker === "alive" &&
        state.count === keyedBefore.count &&
        state.name === "Ada Lovelace" &&
        state.active === "gate-notes" &&
        state.start === 2 &&
        state.end === 6 &&
        state.scroll > 200,
      options.stepTimeoutMs,
      "a keyed conditional block reloaded the page, lost state or left duplicates",
      APP.selectors,
    );
    await page.evaluate((selectors) => {
      window.__gateDynamic = document.querySelector(selectors.gateDynamic);
      window.__gateList = document.querySelector(selectors.gateList);
    }, APP.selectors);
    done();

    done = begin("conditional-toggle-patch");
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.noticeLine)) {
          throw new GateError("conditional-toggle-patch", `the template no longer contains ${APP.noticeLine}`);
        }
        return text.replace(APP.noticeLine, "");
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "conditional-toggle-patch",
      (selectors) => {
        const notes = document.querySelector(selectors.gateNotes);
        return {
          notice: document.querySelector(selectors.gateNotice)?.textContent ?? "",
          notices: document.querySelectorAll(selectors.gateNotice).length,
          sameSection: document.querySelector(selectors.gateDynamic) === window.__gateDynamic,
          sameList: document.querySelector(selectors.gateList) === window.__gateList,
          order: Array.from(document.querySelector(selectors.gateList)?.children || [])
            .map((item) => item.dataset.key)
            .join(","),
          marker: window.__hotreloadGateMarker ?? null,
          count: document.querySelector(selectors.gateCount)?.textContent ?? "",
          name: document.querySelector(selectors.gateName)?.value ?? "",
          active: document.activeElement?.id ?? "",
          start: notes?.selectionStart ?? -1,
          end: notes?.selectionEnd ?? -1,
          scroll: Math.round(window.scrollY),
        };
      },
      (state) =>
        state.notice === "" &&
        state.notices === 0 &&
        state.sameSection &&
        state.sameList &&
        state.order === "a,b,c" &&
        state.marker === "alive" &&
        state.count === keyedBefore.count &&
        state.name === "Ada Lovelace" &&
        state.active === "gate-notes" &&
        state.start === 2 &&
        state.end === 6 &&
        state.scroll > 200,
      options.stepTimeoutMs,
      "removing a keyed conditional block reloaded the page or lost state",
      APP.selectors,
    );
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.dynamicOpen)) {
          throw new GateError("conditional-toggle-patch", `the template no longer contains ${APP.dynamicOpen}`);
        }
        return text.replace(APP.dynamicOpen, APP.dynamicOpen + APP.noticeBackLine);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "conditional-toggle-patch",
      (selectors) => {
        const notes = document.querySelector(selectors.gateNotes);
        return {
          notice: document.querySelector(selectors.gateNotice)?.textContent ?? "",
          notices: document.querySelectorAll(selectors.gateNotice).length,
          sameSection: document.querySelector(selectors.gateDynamic) === window.__gateDynamic,
          sameList: document.querySelector(selectors.gateList) === window.__gateList,
          marker: window.__hotreloadGateMarker ?? null,
          count: document.querySelector(selectors.gateCount)?.textContent ?? "",
          active: document.activeElement?.id ?? "",
          start: notes?.selectionStart ?? -1,
          end: notes?.selectionEnd ?? -1,
          scroll: Math.round(window.scrollY),
        };
      },
      (state) =>
        state.notice === "notice back" &&
        state.notices === 1 &&
        state.sameSection &&
        state.sameList &&
        state.marker === "alive" &&
        state.count === keyedBefore.count &&
        state.active === "gate-notes" &&
        state.start === 2 &&
        state.end === 6 &&
        state.scroll > 200,
      options.stepTimeoutMs,
      "adding a keyed conditional block back reloaded the page or left duplicates",
      APP.selectors,
    );
    done();

    done = begin("reordered-list-patch");
    await page.evaluate((selectors) => {
      window.__gateListItems = {};
      for (const item of document.querySelectorAll(`${selectors.gateList} > li`)) {
        item.dataset.state = "kept";
        window.__gateListItems[item.dataset.key] = item;
      }
    }, APP.selectors);
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.listBefore)) {
          throw new GateError("reordered-list-patch", `the template no longer contains ${APP.listBefore}`);
        }
        return text.replace(APP.listBefore, APP.listAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "reordered-list-patch",
      (selectors) => {
        const list = document.querySelector(selectors.gateList);
        const notes = document.querySelector(selectors.gateNotes);
        const items = list ? Array.from(list.children) : [];
        const order = items.map((item) => item.dataset.key);
        return {
          order: order.join(","),
          items: items.length,
          unique: new Set(order).size === order.length && order.length === 3,
          identity: items.every((item) => window.__gateListItems[item.dataset.key] === item),
          state: items.every((item) => item.dataset.state === "kept"),
          notices: document.querySelectorAll(selectors.gateNotice).length,
          lists: document.querySelectorAll(selectors.gateList).length,
          sameSection: document.querySelector(selectors.gateDynamic) === window.__gateDynamic,
          sameList: list === window.__gateList,
          marker: window.__hotreloadGateMarker ?? null,
          count: document.querySelector(selectors.gateCount)?.textContent ?? "",
          name: document.querySelector(selectors.gateName)?.value ?? "",
          active: document.activeElement?.id ?? "",
          start: notes?.selectionStart ?? -1,
          end: notes?.selectionEnd ?? -1,
          scroll: Math.round(window.scrollY),
        };
      },
      (state) =>
        state.order === "c,a,b" &&
        state.items === 3 &&
        state.unique &&
        state.identity &&
        state.state &&
        state.notices === 1 &&
        state.lists === 1 &&
        state.sameSection &&
        state.sameList &&
        state.marker === "alive" &&
        state.count === keyedBefore.count &&
        state.name === "Ada Lovelace" &&
        state.active === "gate-notes" &&
        state.start === 2 &&
        state.end === 6 &&
        state.scroll > 200,
      options.stepTimeoutMs,
      "a keyed reorder reloaded the page, lost state or left duplicates",
      APP.selectors,
    );
    done();

    // ------------------------------------------ cancel reload mid-stream
    done = begin("cancel-reload-mid-stream");
    await page.evaluate(
      (selectors) => {
        window.__hotreloadGateMarker = "alive";
        window.__gateReloadProgress = [];
        window.addEventListener("hotreload:progress", (event) => {
          window.__gateReloadProgress.push(event.detail);
        });
      },
      APP.selectors,
    );
    const homeRoute = `${baseUrl}${APP.route}`;
    let heldReloadResolve;
    const heldReload = new Promise((resolvePromise) => {
      heldReloadResolve = resolvePromise;
    });
    let releaseReloadResolve;
    const releaseReload = new Promise((resolvePromise) => {
      releaseReloadResolve = resolvePromise;
    });
    const holdReloadRoute = async (route) => {
      // Hold the reload fetch open so the test can cancel during the read.
      heldReloadResolve();
      await releaseReload;
      try {
        await route.continue();
      } catch {
        // Cancelling aborted the fetch; there is no live request to continue.
      }
    };
    await page.route(homeRoute, holdReloadRoute);
    try {
      edit(
        paths.template,
        (text) => {
          if (!text.includes(APP.copyAfterCombined)) {
            throw new GateError("cancel-reload-mid-stream", `the template no longer contains ${APP.copyAfterCombined}`);
          }
          return text.replace(APP.copyAfterCombined, APP.copyAfterCancelled);
        },
        saved,
        appDir,
      );
      await heldReload;
      await page.waitForSelector(APP.selectors.reloadCancel, { timeout: options.stepTimeoutMs });
      const beforeCancel = await page.evaluate(
        (selectors) => ({
          step: document.querySelector(selectors.reloadStep)?.textContent ?? "",
          marker: window.__hotreloadGateMarker ?? null,
          copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
          count: document.querySelector(selectors.gateCount)?.textContent ?? "",
          name: document.querySelector(selectors.gateName)?.value ?? "",
          notices: document.querySelectorAll(selectors.gateNotice).length,
          active: document.activeElement?.id ?? "",
        }),
        APP.selectors,
      );
      if (
        beforeCancel.step !== "Reloading (read)…" ||
        beforeCancel.copy !== "after combined" ||
        beforeCancel.marker !== "alive" ||
        beforeCancel.count !== keyedBefore.count ||
        beforeCancel.name !== "Ada Lovelace" ||
        beforeCancel.notices !== 1 ||
        beforeCancel.active !== "gate-notes"
      ) {
        throw new GateError(
          "cancel-reload-mid-stream",
          `the reload did not pause at read with the page whole: ${JSON.stringify(beforeCancel)}`,
        );
      }
      await page.click(APP.selectors.reloadCancel);
      await page.waitForFunction(
        () =>
          (window.__gateReloadProgress || []).some((event) => event.state === "cancelled") &&
          (typeof window.__hotreloadReloadState !== "function" || window.__hotreloadReloadState() === null),
        null,
        { timeout: options.stepTimeoutMs },
      );
      const cancelled = await page.evaluate(
        (selectors) => ({
          copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
          copies: document.querySelectorAll(selectors.gateCopy).length,
          marker: window.__hotreloadGateMarker ?? null,
          count: document.querySelector(selectors.gateCount)?.textContent ?? "",
          name: document.querySelector(selectors.gateName)?.value ?? "",
          notices: document.querySelectorAll(selectors.gateNotice).length,
          sections: document.querySelectorAll(selectors.gateDynamic).length,
          lists: document.querySelectorAll(selectors.gateList).length,
          sameSection: document.querySelector(selectors.gateDynamic) === window.__gateDynamic,
          sameList: document.querySelector(selectors.gateList) === window.__gateList,
          order: Array.from(document.querySelector(selectors.gateList)?.children || [])
            .map((item) => item.dataset.key)
            .join(","),
          active: document.activeElement?.id ?? "",
          reload: typeof window.__hotreloadReloadState === "function" ? window.__hotreloadReloadState() : "missing",
          progress: (window.__gateReloadProgress || []).map((event) => `${event.stage}:${event.state}`),
        }),
        APP.selectors,
      );
      if (
        cancelled.copy !== "after combined" ||
        cancelled.copies !== 1 ||
        cancelled.marker !== "alive" ||
        cancelled.count !== keyedBefore.count ||
        cancelled.name !== "Ada Lovelace" ||
        cancelled.notices !== 1 ||
        cancelled.sections !== 1 ||
        cancelled.lists !== 1 ||
        !cancelled.sameSection ||
        !cancelled.sameList ||
        cancelled.order !== "c,a,b" ||
        cancelled.active !== "gate-notes" ||
        cancelled.reload !== null ||
        !cancelled.progress.includes("read:cancelled")
      ) {
        throw new GateError(
          "cancel-reload-mid-stream",
          `a cancelled reload left the page changed or half written: ${JSON.stringify(cancelled)}`,
        );
      }
    } finally {
      await page.unroute(homeRoute, holdReloadRoute).catch(() => {});
      releaseReloadResolve();
    }
    // A fresh reload after the cancel must still work and patch exactly once.
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.copyAfterCancelled)) {
          throw new GateError("cancel-reload-mid-stream", `the template no longer contains ${APP.copyAfterCancelled}`);
        }
        return text
          .replace(APP.copyAfterCancelled, APP.copyAfterCombined)
          .replace(APP.tplAfter, '<p id="gate-tpl-text">tpl fresh</p>');
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "cancel-reload-mid-stream",
      (selectors) => ({
        copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
        copies: document.querySelectorAll(selectors.gateCopy).length,
        tpl:
          document.querySelector(selectors.gateTpl)?.content.querySelector(selectors.gateTplText)?.textContent ?? "",
        marker: window.__hotreloadGateMarker ?? null,
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        name: document.querySelector(selectors.gateName)?.value ?? "",
        notices: document.querySelectorAll(selectors.gateNotice).length,
        sections: document.querySelectorAll(selectors.gateDynamic).length,
        lists: document.querySelectorAll(selectors.gateList).length,
        sameSection: document.querySelector(selectors.gateDynamic) === window.__gateDynamic,
        sameList: document.querySelector(selectors.gateList) === window.__gateList,
        order: Array.from(document.querySelector(selectors.gateList)?.children || [])
          .map((item) => item.dataset.key)
          .join(","),
        active: document.activeElement?.id ?? "",
        progress: (window.__gateReloadProgress || []).map((event) => `${event.stage}:${event.state}`),
      }),
      (state) =>
        state.copy === "after combined" &&
        state.copies === 1 &&
        state.tpl === "tpl fresh" &&
        state.marker === "alive" &&
        state.count === keyedBefore.count &&
        state.name === "Ada Lovelace" &&
        state.notices === 1 &&
        state.sections === 1 &&
        state.lists === 1 &&
        state.sameSection &&
        state.sameList &&
        state.order === "c,a,b" &&
        state.active === "gate-notes" &&
        state.progress.includes("read:done") &&
        state.progress.includes("transform:done") &&
        state.progress.includes("write:done") &&
        state.progress.filter((step) => step === "swap:done").length === 1,
      options.stepTimeoutMs,
      "a fresh reload after a cancel did not patch once and keep the page whole",
      APP.selectors,
    );
    done();

    // --------------------------------------- cancel button focus restore
    done = begin("cancel-focus-restore");
    await page.evaluate(
      (selectors) => {
        window.__hotreloadGateMarker = "alive";
        window.__gateFocusProgress = [];
        window.addEventListener("hotreload:progress", (event) => {
          window.__gateFocusProgress.push(`${event.detail.stage}:${event.detail.state}`);
        });
        const notes = document.querySelector(selectors.gateNotes);
        notes.focus();
        notes.setSelectionRange(2, 6);
        window.scrollTo(0, 300);
      },
      APP.selectors,
    );
    const focusReady = await page.evaluate(
      (selectors) => {
        const notes = document.querySelector(selectors.gateNotes);
        return {
          active: document.activeElement?.id ?? "",
          start: notes?.selectionStart ?? -1,
          end: notes?.selectionEnd ?? -1,
          scroll: Math.round(window.scrollY),
        };
      },
      APP.selectors,
    );
    if (
      focusReady.active !== "gate-notes" ||
      focusReady.start !== 2 ||
      focusReady.end !== 6 ||
      focusReady.scroll <= 200
    ) {
      throw new GateError(
        "cancel-focus-restore",
        `the focus setup did not hold: ${JSON.stringify(focusReady)}`,
      );
    }
    const focusStatusBefore = await readStatus(options);
    let focusHeldResolve;
    const focusHeldReload = new Promise((resolvePromise) => {
      focusHeldResolve = resolvePromise;
    });
    let focusReleaseResolve;
    const focusReleaseReload = new Promise((resolvePromise) => {
      focusReleaseResolve = resolvePromise;
    });
    const holdFocusRoute = async (route) => {
      focusHeldResolve();
      await focusReleaseReload;
      try {
        await route.continue();
      } catch {
        // Cancelling aborted the fetch; there is no live request to continue.
      }
    };
    await page.route(homeRoute, holdFocusRoute);
    try {
      edit(
        paths.template,
        (text) => {
          if (!text.includes(APP.copyAfterCombined)) {
            throw new GateError(
              "cancel-focus-restore",
              `the template no longer contains ${APP.copyAfterCombined}`,
            );
          }
          return text.replace(APP.copyAfterCombined, APP.copyAfterFocusCancel);
        },
        saved,
        appDir,
      );
      await focusHeldReload;
      await page.waitForSelector(APP.selectors.reloadCancel, { timeout: options.stepTimeoutMs });
      await page.click(APP.selectors.reloadCancel);
      await page.waitForFunction(
        () =>
          (window.__gateFocusProgress || []).includes("read:cancelled") &&
          (typeof window.__hotreloadReloadState !== "function" ||
            window.__hotreloadReloadState() === null),
        null,
        { timeout: options.stepTimeoutMs },
      );
      const focusAfterCancel = await page.evaluate(
        (selectors) => {
          const notes = document.querySelector(selectors.gateNotes);
          return {
            active: document.activeElement?.id ?? "",
            start: notes?.selectionStart ?? -1,
            end: notes?.selectionEnd ?? -1,
            scroll: Math.round(window.scrollY),
            copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
            marker: window.__hotreloadGateMarker ?? null,
            cancelVisible: Boolean(document.querySelector(selectors.reloadCancel)),
            reload:
              typeof window.__hotreloadReloadState === "function"
                ? window.__hotreloadReloadState()
                : "missing",
            progress: (window.__gateFocusProgress || []).slice(),
          };
        },
        APP.selectors,
      );
      if (
        focusAfterCancel.active !== "gate-notes" ||
        focusAfterCancel.start !== 2 ||
        focusAfterCancel.end !== 6 ||
        focusAfterCancel.scroll <= 200 ||
        focusAfterCancel.copy !== "after combined" ||
        focusAfterCancel.marker !== "alive" ||
        focusAfterCancel.cancelVisible ||
        focusAfterCancel.reload !== null ||
        !focusAfterCancel.progress.includes("read:cancelled")
      ) {
        throw new GateError(
          "cancel-focus-restore",
          `Cancel did not return focus to the form field: ${JSON.stringify(focusAfterCancel)}`,
        );
      }
    } finally {
      await page.unroute(homeRoute, holdFocusRoute).catch(() => {});
      focusReleaseResolve();
    }
    const focusEditStatus = await waitForStatus(
      options,
      (status) =>
        status &&
        status.generation > focusStatusBefore.generation &&
        status.change === "markup" &&
        !status.building,
      options.stepTimeoutMs,
      "the focus cancel edit did not settle",
    );
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.copyAfterFocusCancel)) {
          throw new GateError(
            "cancel-focus-restore",
            `the template no longer contains ${APP.copyAfterFocusCancel}`,
          );
        }
        return text.replace(APP.copyAfterFocusCancel, APP.copyAfterCombined);
      },
      saved,
      appDir,
    );
    await waitForStatus(
      options,
      (status) =>
        status &&
        status.generation > focusEditStatus.generation &&
        status.change === "markup" &&
        !status.building,
      options.stepTimeoutMs,
      "restoring the template after the focus cancel did not settle",
    );
    await waitFor(
      page,
      "cancel-focus-restore",
      (selectors) => {
        const notes = document.querySelector(selectors.gateNotes);
        const client =
          typeof window.__hotreloadClientState === "function"
            ? window.__hotreloadClientState()
            : null;
        return {
          active: document.activeElement?.id ?? "",
          start: notes?.selectionStart ?? -1,
          end: notes?.selectionEnd ?? -1,
          scroll: Math.round(window.scrollY),
          copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
          marker: window.__hotreloadGateMarker ?? null,
          state: client?.state ?? "missing",
          reload:
            typeof window.__hotreloadReloadState === "function"
              ? window.__hotreloadReloadState()
              : "missing",
        };
      },
      (state) =>
        state.active === "gate-notes" &&
        state.start === 2 &&
        state.end === 6 &&
        state.scroll > 200 &&
        state.copy === "after combined" &&
        state.marker === "alive" &&
        (state.state === "applied" || state.state === "streaming") &&
        state.reload === null,
      options.stepTimeoutMs,
      "the page did not converge after restoring the template",
      APP.selectors,
    );
    done();

    // --------------------------------------------------- reload reason codes
    done = begin("script-changed-reload");
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.scriptBefore)) {
          throw new GateError("script-changed-reload", `the template no longer contains ${APP.scriptBefore}`);
        }
        return text.replace(APP.scriptBefore, APP.scriptAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "script-changed-reload",
      (selectors) => ({
        marker: window.__hotreloadGateMarker ?? null,
        count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
      }),
      (state) =>
        state.marker === null &&
        state.count === "Clicked 0 times" &&
        state.copy === "after combined",
      options.stepTimeoutMs,
      "a changed script did not reload the page",
      APP.selectors,
    );
    await waitForStatus(
      options,
      (status) =>
        status &&
        status.last_reload &&
        status.last_reload.reason === "script-changed" &&
        status.last_reload.generation === status.generation,
      options.stepTimeoutMs,
      "the script reload reason was not reported",
    );
    done();

    done = begin("head-changed-reload");
    await page.evaluate(() => {
      window.__hotreloadGateMarker = "alive";
    });
    edit(
      paths.layout,
      (text) => {
        if (!text.includes("</head>")) {
          throw new GateError("head-changed-reload", "the layout has no </head>");
        }
        return text.replace("</head>", '  <meta name="gate-head" content="changed">\n</head>');
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "head-changed-reload",
      () => ({
        meta: document.querySelector('meta[name="gate-head"]')?.getAttribute("content") ?? null,
        marker: window.__hotreloadGateMarker ?? null,
      }),
      (state) => state.meta === "changed" && state.marker === null,
      options.stepTimeoutMs,
      "a head change did not reload the page",
      APP.selectors,
    );
    await waitForStatus(
      options,
      (status) =>
        status &&
        status.last_reload &&
        status.last_reload.reason === "head-changed" &&
        status.last_reload.generation === status.generation,
      options.stepTimeoutMs,
      "the head reload reason was not reported",
    );
    done();

    done = begin("shape-changed-reload");
    await page.evaluate(() => {
      window.__hotreloadGateMarker = "alive";
    });
    edit(
      paths.template,
      (text) => `${text}\n${APP.structuralSnippet}`,
      saved,
      appDir,
    );
    await waitFor(
      page,
      "shape-changed-reload",
      (selectors) => ({
        added: document.querySelector(selectors.gateAdded)?.textContent ?? "",
        marker: window.__hotreloadGateMarker ?? null,
      }),
      (state) => state.added === "added" && state.marker === null,
      options.stepTimeoutMs,
      "a structural template edit did not reload the page",
      APP.selectors,
    );
    await waitForStatus(
      options,
      (status) =>
        status &&
        status.last_reload &&
        status.last_reload.reason === "shape-changed" &&
        status.last_reload.generation === status.generation,
      options.stepTimeoutMs,
      "the shape reload reason was not reported",
    );
    done();

    // --------------------------------------- silent stream falls back to poll
    done = begin("silent-stream-watchdog");
    const silentContext = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    await silentContext.addInitScript(() => {
      window.__hotreloadWatchdogMs = 400;
      window.__silentStreams = 0;
      window.EventSource = class {
        constructor(url) {
          this.url = url;
          this.readyState = 1;
          window.__silentStreams += 1;
        }
        close() {
          this.readyState = 2;
        }
      };
    });
    const silentPage = await silentContext.newPage();
    silentPage.setDefaultTimeout(10_000);
    const silentPolls = [];
    silentPage.on("request", (request) => {
      try {
        const url = new URL(request.url());
        if (url.pathname === "/__hotreload/status") silentPolls.push(url.pathname);
      } catch {
        // Ignore malformed URLs.
      }
    });
    await silentPage.goto(`${baseUrl}${APP.aboutRoute}`, { waitUntil: "domcontentloaded" });
    await waitFor(
      silentPage,
      "silent-stream-watchdog",
      (selectors) => document.querySelector(selectors.aboutCopy)?.textContent ?? "",
      (text) => text === "about before",
      options.stepTimeoutMs,
      "the about page did not render in the silent-stream check",
      APP.selectors,
    );
    await silentPage.evaluate(() => {
      window.__aboutMarker = "alive";
    });
    await silentPage.click(APP.selectors.aboutCount);
    await silentPage.click(APP.selectors.aboutCount);
    edit(
      paths.aboutTemplate,
      (text) => {
        if (!text.includes(APP.aboutCopyBefore)) {
          throw new GateError("silent-stream-watchdog", `the about view no longer contains ${APP.aboutCopyBefore}`);
        }
        return text.replace(APP.aboutCopyBefore, APP.aboutCopyAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      silentPage,
      "silent-stream-watchdog",
      (selectors) => ({
        copy: document.querySelector(selectors.aboutCopy)?.textContent ?? "",
        marker: window.__aboutMarker ?? null,
        count: document.querySelector(selectors.aboutCount)?.textContent ?? "",
        streams: window.__silentStreams ?? 0,
      }),
      (state) =>
        state.copy === "about after" &&
        state.marker === "alive" &&
        state.count === "About 2" &&
        state.streams === 1,
      options.stepTimeoutMs,
      "the silent event stream did not fall back to polling and patch the page",
      APP.selectors,
    );
    if (silentPolls.length === 0) {
      throw new GateError("silent-stream-watchdog", "the client never polled the status endpoint after the silent stream");
    }
    await silentContext.close();
    done();

    // ------------------------- fuzz replay: drop, then a late socket change
    // Shortest failing fuzzer sequence: drop the stream (drop:error), then let
    // the closed EventSource deliver a late markup frame (late-change). The
    // client must ignore the closed socket and leave the page and baseline
    // alone.
    done = begin("fuzz-replay-drop-late-change");
    const replayContext = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    await replayContext.addInitScript(() => {
      window.__fuzzSockets = [];
      window.EventSource = class {
        constructor(url) {
          this.url = url;
          this.readyState = 0;
          this.onopen = null;
          this.onmessage = null;
          this.onerror = null;
          window.__fuzzSockets.push(this);
        }
        close() {
          this.readyState = 2;
        }
      };
      window.EventSource.CLOSED = 2;
    });
    const replayPage = await replayContext.newPage();
    replayPage.setDefaultTimeout(10_000);
    const replayRequests = [];
    replayPage.on("request", (request) => {
      try {
        const url = new URL(request.url());
        if (url.pathname === APP.route || url.pathname === "/__hotreload/status") {
          replayRequests.push(url.pathname);
        }
      } catch {
        // Ignore malformed URLs.
      }
    });
    await replayPage.route(`${baseUrl}/__hotreload/status`, (route) =>
      route.fulfill({ status: 503, contentType: "text/plain", body: "fuzz poll held" }),
    );
    await replayPage.goto(`${baseUrl}${APP.route}`, { waitUntil: "domcontentloaded" });
    const replayBefore = await waitFor(
      replayPage,
      "fuzz-replay-drop-late-change",
      () => {
        const client =
          typeof window.__hotreloadClientState === "function" ? window.__hotreloadClientState() : null;
        const stampNode = document.querySelector("script[data-hr-generation]");
        return {
          ready: Boolean(client && client.baseline !== null && client.state === "connecting"),
          state: client?.state ?? "missing",
          baseline: client?.baseline ?? null,
          sockets: (window.__fuzzSockets || []).length,
          stamp: stampNode ? Number(stampNode.getAttribute("data-hr-generation")) : null,
          copy: document.querySelector("#gate-copy")?.textContent ?? "",
        };
      },
      (state) => state.ready && state.sockets === 1 && typeof state.stamp === "number",
      options.stepTimeoutMs,
      "the client did not reach connecting with one socket and a baseline",
    );
    await replayPage.evaluate(() => {
      window.__fuzzMarker = "alive";
      const socket = window.__fuzzSockets[0];
      socket.readyState = 2;
      if (socket.onerror) socket.onerror();
    });
    const afterDrop = await waitFor(
      replayPage,
      "fuzz-replay-drop-late-change",
      () => ({
        state: window.__hotreloadClientState().state,
        marker: window.__fuzzMarker ?? null,
      }),
      (state) => state.state === "dropping" && state.marker === "alive",
      options.stepTimeoutMs,
      "drop:error did not move the client to dropping with the page alive",
    );
    const pollDeadline = Date.now() + options.stepTimeoutMs;
    while (
      Date.now() < pollDeadline &&
      !replayRequests.includes("/__hotreload/status")
    ) {
      await sleep(50);
    }
    if (!replayRequests.includes("/__hotreload/status")) {
      throw new GateError("fuzz-replay-drop-late-change", "the dropped stream did not start the status poll");
    }
    const pageRequestsBeforeLate = replayRequests.filter((path) => path === APP.route).length;
    await replayPage.evaluate((generation) => {
      const socket = window.__fuzzSockets[0];
      if (socket.onmessage) {
        socket.onmessage({
          data: JSON.stringify({ generation, change: "markup" }),
        });
      }
    }, replayBefore.stamp + 1);
    await sleep(400);
    const replayAfter = await replayPage.evaluate(() => {
      const client = window.__hotreloadClientState();
      return {
        state: client.state,
        seen: client.seen,
        baseline: client.baseline,
        reloadSerial: client.reloadSerial,
        applied: client.applied,
        marker: window.__fuzzMarker ?? null,
        copy: document.querySelector("#gate-copy")?.textContent ?? "",
        sockets: (window.__fuzzSockets || []).length,
      };
    });
    const pageRequestsAfterLate = replayRequests.filter((path) => path === APP.route).length;
    if (
      replayAfter.state !== "dropping" ||
      replayAfter.seen !== null ||
      replayAfter.baseline !== replayBefore.baseline ||
      replayAfter.reloadSerial !== 0 ||
      replayAfter.applied.length !== 0 ||
      replayAfter.marker !== "alive" ||
      replayAfter.copy !== replayBefore.copy ||
      replayAfter.sockets !== 1 ||
      pageRequestsAfterLate !== pageRequestsBeforeLate
    ) {
      throw new GateError(
        "fuzz-replay-drop-late-change",
        `the late frame on the closed socket changed the dropped client: before=${JSON.stringify(replayBefore)} after=${JSON.stringify(replayAfter)} drop=${JSON.stringify(afterDrop)} homeRequests=${pageRequestsBeforeLate}->${pageRequestsAfterLate}`,
      );
    }
    await replayContext.close();
    done();

    // --------------------------------------------------------------- CSP page
    done = begin("csp-policy");
    const strictResponse = await fetch(`${baseUrl}${APP.cspRoute}`);
    const strictCsp = strictResponse.headers.get("content-security-policy") ?? "";
    const strictHtml = await strictResponse.text();
    if (!strictCsp.includes("script-src 'sha256-")) {
      throw new GateError("csp-policy", `strict CSP has no script hash: ${strictCsp}`);
    }
    const strictStyleDirectives = strictCsp
      .split(";")
      .map((part) => part.trim())
      .filter((part) => part.startsWith("style-src"));
    const strictStyleHashes = strictStyleDirectives.join(" ").match(/sha256-/g) ?? [];
    if (strictStyleDirectives.length !== 1 || strictStyleHashes.length !== 1) {
      throw new GateError("csp-policy", `strict CSP must gain exactly one style hash: ${strictCsp}`);
    }
    if (strictStyleDirectives[0].includes("unsafe-inline")) {
      throw new GateError("csp-policy", `strict CSP gained unsafe-inline: ${strictCsp}`);
    }
    for (const path of ["/__hotreload/events", "/__hotreload/status", "/__hotreload/report"]) {
      if (!strictCsp.includes("connect-src") || !strictCsp.includes(path)) {
        throw new GateError("csp-policy", `strict CSP is missing connect path ${path}: ${strictCsp}`);
      }
    }
    if (!strictHtml.includes('data-hr-inline-style="guarded"')) {
      throw new GateError("csp-policy", "strict CSP page did not use the guarded inline client");
    }
    if (strictHtml.includes('src="/__hotreload.js"')) {
      throw new GateError("csp-policy", "strict CSP page used the external client script");
    }
    const openResponse = await fetch(`${baseUrl}${APP.cspOpenRoute}`);
    const openCsp = openResponse.headers.get("content-security-policy") ?? "";
    const openStyleDirectives = openCsp
      .split(";")
      .map((part) => part.trim())
      .filter((part) => part.startsWith("style-src"));
    if (openStyleDirectives.length !== 1 || openStyleDirectives[0] !== "style-src 'unsafe-inline'") {
      throw new GateError(
        "csp-policy",
        `a policy that already allows inline styles changed its style-src: ${openCsp}`,
      );
    }
    if (openCsp.includes("style-src 'sha256-")) {
      throw new GateError("csp-policy", `an open style policy gained a style hash: ${openCsp}`);
    }
    if (!openCsp.includes("script-src 'sha256-")) {
      throw new GateError("csp-policy", `open style CSP has no script hash: ${openCsp}`);
    }
    if (!openCsp.includes("connect-src 'self'")) {
      throw new GateError("csp-policy", `open style CSP changed its connect-src: ${openCsp}`);
    }
    done();

    done = begin("csp-strict-inline-style-reload");
    await page.goto(`${baseUrl}${APP.cspRoute}`, { waitUntil: "domcontentloaded" });
    await waitFor(
      page,
      "csp-strict-inline-style-reload",
      (selectors) => document.querySelector(selectors.cspTarget)?.textContent ?? "",
      (text) => text === "csp target",
      options.stepTimeoutMs,
      "the strict CSP page did not render",
      APP.selectors,
    );
    const cspClient = await page.evaluate(() => ({
      inline: Boolean(document.querySelector('script[data-hr-inline-style="guarded"]')),
      external: Boolean(document.querySelector('script[src="/__hotreload.js"]')),
    }));
    if (!cspClient.inline || cspClient.external) {
      throw new GateError(
        "csp-strict-inline-style-reload",
        `the strict CSP page did not use the guarded inline client: ${JSON.stringify(cspClient)}`,
      );
    }
    await page.evaluate(() => {
      window.__hotreloadGateMarker = "alive";
    });
    edit(
      paths.cspTemplate,
      (text) => {
        if (!text.includes(APP.cspInlineBefore)) {
          throw new GateError("csp-strict-inline-style-reload", `the CSP view no longer contains ${APP.cspInlineBefore}`);
        }
        return text.replace(APP.cspInlineBefore, APP.cspInlineAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "csp-strict-inline-style-reload",
      (selectors) => ({
        marker: window.__hotreloadGateMarker ?? null,
        target: document.querySelector(selectors.cspTarget)?.textContent ?? "",
      }),
      (state) => state.marker === null && state.target === "csp target",
      options.stepTimeoutMs,
      "an inline style edit on a strict CSP page did not reload safely",
      APP.selectors,
    );
    const cspReloadStatus = await waitForStatus(
      options,
      (status) =>
        status &&
        status.last_reload &&
        status.last_reload.reason === "no-baseline" &&
        status.last_reload.generation === status.generation,
      options.stepTimeoutMs,
      "the strict CSP inline style reload reason was not reported",
    );
    const strictAfter = (await fetch(`${baseUrl}${APP.cspRoute}`)).headers.get(
      "content-security-policy",
    ) ?? "";
    if (strictAfter.includes("unsafe-inline")) {
      throw new GateError(
        "csp-strict-inline-style-reload",
        `the CSP was weakened after the inline style edit: ${strictAfter}`,
      );
    }
    const styleHashesAfter = (
      strictAfter
        .split(";")
        .map((part) => part.trim())
        .filter((part) => part.startsWith("style-src"))
        .join(" ")
        .match(/sha256-/g) ?? []
    ).length;
    if (styleHashesAfter !== 1) {
      throw new GateError(
        "csp-strict-inline-style-reload",
        `the CSP style hash count changed: ${strictAfter}`,
      );
    }
    done();

    done = begin("csp-strict-overlay");
    edit(
      paths.controller,
      (text) => `${text}\n${APP.brokenSnippet}`,
      saved,
      appDir,
    );
    await waitFor(
      page,
      "csp-strict-overlay",
      (selectors) => {
        const overlay = document.querySelector(selectors.overlay);
        if (!overlay) return { visible: false };
        const style = getComputedStyle(overlay);
        const copy = document.querySelector(selectors.copyButton);
        const dismiss = document.querySelector(selectors.dismissButton);
        return {
          visible: overlay.isConnected,
          position: style.position,
          background: style.backgroundColor,
          zIndex: style.zIndex,
          text: document.querySelector(selectors.overlayText)?.textContent ?? "",
          copyVisible: Boolean(copy && copy.offsetParent !== null),
          dismissVisible: Boolean(dismiss && dismiss.offsetParent !== null),
          copyCursor: copy ? getComputedStyle(copy).cursor : "",
          dismissCursor: dismiss ? getComputedStyle(dismiss).cursor : "",
        };
      },
      (state) =>
        state.visible &&
        state.position === "fixed" &&
        state.background !== "rgba(0, 0, 0, 0)" &&
        state.text.trim().length > 0 &&
        state.copyVisible &&
        state.dismissVisible &&
        state.copyCursor === "pointer" &&
        state.dismissCursor === "pointer",
      options.stepTimeoutMs,
      "the strict CSP error overlay is missing or unstyled",
      APP.selectors,
    );
    await page.click(APP.selectors.copyButton);
    await waitFor(
      page,
      "csp-strict-overlay",
      (selectors) => document.querySelector(selectors.copyButton)?.textContent ?? "",
      (text) => text === "Copied",
      5000,
      "the Copy button did not copy the error",
      APP.selectors,
    );
    await page.click(APP.selectors.dismissButton);
    await waitFor(
      page,
      "csp-strict-overlay",
      (selectors) => Boolean(document.querySelector(selectors.overlay)),
      (visible) => visible === false,
      5000,
      "the Dismiss button did not remove the overlay",
      APP.selectors,
    );
    edit(
      paths.controller,
      (text) => {
        if (!text.includes(APP.brokenSnippet)) {
          throw new GateError("csp-strict-overlay", "the broken snippet is missing from the controller");
        }
        return text.replace(APP.brokenSnippet, "");
      },
      saved,
      appDir,
    );
    await waitForStatus(
      options,
      (status) => status && !status.error && status.generation > cspReloadStatus.generation,
      options.stepTimeoutMs,
      "the app did not recover after the compile error was fixed",
    );
    await waitFor(
      page,
      "csp-strict-overlay",
      (selectors) => ({
        overlay: Boolean(document.querySelector(selectors.overlay)),
        target: document.querySelector(selectors.cspTarget)?.textContent ?? "",
      }),
      (state) => !state.overlay && state.target === "csp target",
      options.stepTimeoutMs,
      "the strict CSP page did not clear the error state after recovery",
      APP.selectors,
    );
    done();

    done = begin("csp-open-inline-style");
    await page.goto(`${baseUrl}${APP.cspOpenRoute}`, { waitUntil: "domcontentloaded" });
    await waitFor(
      page,
      "csp-open-inline-style",
      (selectors) => ({
        text: document.querySelector(selectors.cspOpenTarget)?.textContent ?? "",
        color: document.querySelector(selectors.cspOpenTarget)
          ? getComputedStyle(document.querySelector(selectors.cspOpenTarget)).color
          : "",
      }),
      (state) => state.text === "csp open target" && state.color === "rgb(10, 20, 30)",
      options.stepTimeoutMs,
      "the open-style CSP page did not render its inline style",
      APP.selectors,
    );
    // connect-src 'self' lets the baseline fetch run, so wait for it before
    // editing; the inline style lane can then patch in place.
    const openBaselineDeadline = Date.now() + 10_000;
    while (countRequests(APP.cspOpenRoute) < 2 && Date.now() < openBaselineDeadline) {
      await sleep(100);
    }
    if (countRequests(APP.cspOpenRoute) < 2) {
      throw new GateError("csp-open-inline-style", "the open-style CSP page never fetched its baseline");
    }
    await page.evaluate(() => {
      window.__hotreloadGateMarker = "alive";
    });
    edit(
      paths.cspOpenTemplate,
      (text) => {
        if (!text.includes(APP.cspOpenInlineBefore)) {
          throw new GateError("csp-open-inline-style", `the CSP open view no longer contains ${APP.cspOpenInlineBefore}`);
        }
        return text.replace(APP.cspOpenInlineBefore, APP.cspOpenInlineAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "csp-open-inline-style",
      (selectors) => ({
        color: getComputedStyle(document.querySelector(selectors.cspOpenTarget)).color,
        marker: window.__hotreloadGateMarker ?? null,
      }),
      (state) => state.color === "rgb(30, 20, 10)" && state.marker === "alive",
      options.stepTimeoutMs,
      "an inline style edit on a CSP page that allows inline styles reloaded or did not apply",
      APP.selectors,
    );
    const openAfter = (await fetch(`${baseUrl}${APP.cspOpenRoute}`)).headers.get(
      "content-security-policy",
    ) ?? "";
    const openStyleAfter = openAfter
      .split(";")
      .map((part) => part.trim())
      .filter((part) => part.startsWith("style-src"));
    if (
      openStyleAfter.length !== 1 ||
      openStyleAfter[0] !== "style-src 'unsafe-inline'" ||
      openAfter.includes("style-src 'sha256-")
    ) {
      throw new GateError(
        "csp-open-inline-style",
        `the open style policy was weakened or changed: ${openAfter}`,
      );
    }
    done();

    // ------------------------------------------------- slow baseline race
    done = begin("slow-baseline-race");
    const slowContext = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const slowPage = await slowContext.newPage();
    slowPage.setDefaultTimeout(10_000);
    let slowRequests = 0;
    let baselineStartedResolve;
    const baselineStarted = new Promise((resolvePromise) => {
      baselineStartedResolve = resolvePromise;
    });
    let releaseBaseline;
    const baselineGate = new Promise((resolvePromise) => {
      releaseBaseline = resolvePromise;
    });
    await slowPage.route(`${baseUrl}${APP.route}`, async (route) => {
      slowRequests += 1;
      if (slowRequests === 2) {
        baselineStartedResolve();
        await baselineGate;
      }
      try {
        await route.continue();
      } catch {
        // A navigation can abort the held baseline request; that is expected.
      }
    });
    await slowPage.goto(`${baseUrl}${APP.route}`, { waitUntil: "domcontentloaded" });
    await baselineStarted;
    // The baseline fetch is held open; edit the view now.
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.copyAfterCombined)) {
          throw new GateError("slow-baseline-race", `the template no longer contains ${APP.copyAfterCombined}`);
        }
        return text.replace(APP.copyAfterCombined, APP.copyAfterSlow);
      },
      saved,
      appDir,
    );
    const releaseTimer = setTimeout(() => releaseBaseline(), 5000);
    try {
      await waitFor(
        slowPage,
        "slow-baseline-race",
        (selectors) => document.querySelector(selectors.gateCopy)?.textContent ?? "",
        (text) => text === "slow baseline",
        options.stepTimeoutMs,
        "an edit during a slow baseline did not converge",
        APP.selectors,
      );
    } finally {
      clearTimeout(releaseTimer);
      releaseBaseline();
    }
    await slowContext.close();
    done();

    // ------------------------------------------------------ trace save/replay
    done = begin("trace-save-replay");
    const traceContext = await browser.newContext({
      acceptDownloads: true,
      viewport: { width: 1280, height: 800 },
    });
    const tracePage = await traceContext.newPage();
    tracePage.setDefaultTimeout(10_000);
    await tracePage.goto(`${baseUrl}${APP.route}`, { waitUntil: "domcontentloaded" });
    await waitFor(
      tracePage,
      "trace-save-replay",
      (selectors) => ({
        state: window.__hotreloadClientState ? window.__hotreloadClientState().state : null,
        seen: window.__hotreloadClientState ? window.__hotreloadClientState().seen : null,
        heading: document.querySelector(selectors.heading)?.textContent ?? "",
        save: Boolean(document.querySelector(selectors.saveTrace)),
      }),
      (state) =>
        state.heading.includes(APP.readyText) &&
        state.state === "streaming" &&
        typeof state.seen === "number" &&
        state.save,
      options.stepTimeoutMs,
      "the trace page did not reach streaming with a Save trace control",
      APP.selectors,
    );
    await tracePage.evaluate(() => {
      window.__hotreloadTraceMarker = "alive";
    });
    const traceStatusBefore = await readStatus(options);
    writeFileSync(paths.asset, `trace-reload-${randomUUID()}\n`);
    const reloadStatus = await waitForStatus(
      options,
      (status) =>
        status &&
        status.generation > traceStatusBefore.generation &&
        status.change === "asset",
      options.stepTimeoutMs,
      "the trace asset edit did not start a full reload",
    );
    const reloadGeneration = reloadStatus.generation;
    await waitFor(
      tracePage,
      "trace-save-replay",
      (selectors) => ({
        marker: window.__hotreloadTraceMarker ?? null,
        state: window.__hotreloadClientState ? window.__hotreloadClientState().state : null,
        seen: window.__hotreloadClientState ? window.__hotreloadClientState().seen : null,
        save: Boolean(document.querySelector(selectors.saveTrace)),
      }),
      (state) =>
        state.marker === null &&
        state.state === "streaming" &&
        typeof state.seen === "number" &&
        state.save,
      options.stepTimeoutMs,
      "the forced asset reload did not reload the page and return to streaming",
      APP.selectors,
    );
    // Wait until the saved trace has both the browser report and the new
    // page's initial stream event for this generation. Their order can vary.
    const traceDeadline = Date.now() + options.stepTimeoutMs;
    let traceReady = false;
    while (Date.now() < traceDeadline && !traceReady) {
      try {
        const response = await fetch(`${baseUrl}/__hotreload/trace`, { cache: "no-store" });
        const doc = await response.json();
        const events = Array.isArray(doc.events) ? doc.events : [];
        traceReady =
          events.some((event) => event && event.stage === "report" && event.generation === reloadGeneration) &&
          events.some((event) => event && event.stage === "initial" && event.generation === reloadGeneration);
      } catch {
        traceReady = false;
      }
      if (!traceReady) await sleep(100);
    }
    if (!traceReady) {
      throw new GateError("trace-save-replay", "the trace has no report and new initial event for the reload");
    }
    mkdirSync(resolve(options.artifactsDir), { recursive: true });
    const [download] = await Promise.all([
      tracePage.waitForEvent("download", { timeout: options.stepTimeoutMs }),
      tracePage.click(APP.selectors.saveTrace),
    ]);
    const suggested = download.suggestedFilename();
    if (!/^hotreload-trace-r\d+\.json$/.test(suggested)) {
      throw new GateError("trace-save-replay", `the saved trace name has no reload id: ${suggested}`);
    }
    const traceFile = resolve(options.artifactsDir, suggested);
    await download.saveAs(traceFile);
    const replayed = replayTrace(readFileSync(traceFile, "utf8"));
    const liveState = await tracePage.evaluate(() => window.__hotreloadClientState().state);
    if (!replayed.ok || replayed.final !== liveState) {
      throw new GateError(
        "trace-save-replay",
        `replay ended in ${replayed.final} (${replayed.error ?? "ok"}) but the live client is ${liveState}; summary=${JSON.stringify(replayed.summary)}`,
      );
    }
    await traceContext.close();
    done();

    // -------------------------------------------------------- dev log reasons
    done = begin("dev-log-reload-reasons");
    if (server) {
      const reasons = ["asset", "script-changed", "head-changed", "shape-changed"];
      const deadline = Date.now() + 5000;
      let logText = log.join("\n");
      while (
        Date.now() < deadline &&
        !reasons.every((reason) => logText.includes(`Browser reload: ${reason}`))
      ) {
        await sleep(100);
        logText = log.join("\n");
      }
      for (const reason of reasons) {
        if (!logText.includes(`Browser reload: ${reason}`)) {
          throw new GateError(
            "dev-log-reload-reasons",
            `the iron dev log has no reload line for ${reason}`,
          );
        }
      }
    }
    done();

    // ------------------------------------------------------------ two tabs
    done = begin("two-tabs-same-app");
    // Only the two tab pages may report reloads in this step.
    await context.close();
    const twoContext = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    await twoContext.addInitScript(() => {
      window.__gateTwoProgress = [];
      window.addEventListener("hotreload:progress", (event) => {
        const detail = event && event.detail ? event.detail : {};
        window.__gateTwoProgress.push({
          id: detail.id ?? null,
          generation: detail.generation ?? null,
          stage: detail.stage ?? null,
          state: detail.state ?? null,
        });
      });
    });
    const openTwoTab = async (label, name, notes, clicks, start, end) => {
      const tab = await twoContext.newPage();
      tab.setDefaultTimeout(10_000);
      const stats = { loads: 0, documents: 0, events: 0, reports: 0 };
      tab.on("load", () => {
        stats.loads += 1;
      });
      tab.on("request", (request) => {
        try {
          const url = new URL(request.url());
          if (request.resourceType() === "document") stats.documents += 1;
          if (url.pathname === "/__hotreload/events") stats.events += 1;
          if (url.pathname === "/__hotreload/report") stats.reports += 1;
        } catch {
          // Ignore malformed URLs.
        }
      });
      await tab.goto(`${baseUrl}${APP.route}`, { waitUntil: "domcontentloaded" });
      await waitFor(
        tab,
        "two-tabs-same-app",
        (selectors) => {
          const client =
            typeof window.__hotreloadClientState === "function"
              ? window.__hotreloadClientState()
              : null;
          return {
            copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
            color: getComputedStyle(document.body).backgroundColor,
            inlineColor: document.querySelector(selectors.gateInlineBox)
              ? getComputedStyle(document.querySelector(selectors.gateInlineBox)).color
              : "",
            name: Boolean(document.querySelector(selectors.gateName)),
            notes: Boolean(document.querySelector(selectors.gateNotes)),
            state: client?.state ?? null,
            baseline: client?.baseline ?? null,
            seen: client?.seen ?? null,
          };
        },
        (state) =>
          state.copy === "slow baseline" &&
          state.color === "rgb(4, 5, 6)" &&
          state.inlineColor === "rgb(30, 20, 10)" &&
          state.name &&
          state.notes &&
          state.state === "streaming" &&
          state.baseline !== null &&
          typeof state.seen === "number",
        options.stepTimeoutMs,
        "a two-tab page did not reach streaming with the current app state",
        APP.selectors,
      );
      for (let index = 0; index < clicks; index += 1) await tab.click(APP.selectors.gateCount);
      await tab.fill(APP.selectors.gateName, name);
      await tab.fill(APP.selectors.gateNotes, notes);
      await tab.evaluate(
        ({ selectors, start: selectionStart, end: selectionEnd, marker }) => {
          const notesField = document.querySelector(selectors.gateNotes);
          notesField.focus();
          notesField.setSelectionRange(selectionStart, selectionEnd);
          window.__gateTwoMarker = marker;
        },
        { selectors: APP.selectors, start, end, marker: label },
      );
      await tab.waitForLoadState("load");
      if (stats.events !== 1) {
        throw new GateError(
          "two-tabs-same-app",
          `tab ${label} opened ${stats.events} EventSource connections, expected 1`,
        );
      }
      const before = await tab.evaluate((selectors) => {
        const client = window.__hotreloadClientState();
        return {
          applied: client.applied.length,
          progressStarts: window.__gateTwoProgress.filter((entry) => entry.state === "start").length,
          count: document.querySelector(selectors.gateCount)?.textContent ?? "",
        };
      }, APP.selectors);
      return { tab, label, name, notes, clicks, start, end, stats, before, count: before.count, baselineLoads: stats.loads, baselineDocuments: stats.documents };
    };
    const readTwoTab = (tab, selectors) =>
      tab.evaluate((selectors) => {
        const client =
          typeof window.__hotreloadClientState === "function"
            ? window.__hotreloadClientState()
            : null;
        const notesField = document.querySelector(selectors.gateNotes);
        const links = Array.from(document.querySelectorAll('link[rel~="stylesheet"]'));
        return {
          copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
          color: getComputedStyle(document.body).backgroundColor,
          inlineColor: document.querySelector(selectors.gateInlineBox)
            ? getComputedStyle(document.querySelector(selectors.gateInlineBox)).color
            : "",
          count: document.querySelector(selectors.gateCount)?.textContent ?? "",
          name: document.querySelector(selectors.gateName)?.value ?? "",
          notes: notesField?.value ?? "",
          active: document.activeElement?.id ?? null,
          selStart: notesField?.selectionStart ?? null,
          selEnd: notesField?.selectionEnd ?? null,
          marker: window.__gateTwoMarker ?? null,
          immutable: window.__gateImmutable ?? null,
          links: links.length,
          styleHref: links[0]?.getAttribute("href") ?? "",
          state: client?.state ?? null,
          seen: client?.seen ?? null,
          applied: client?.applied?.length ?? null,
          progressStarts: Array.isArray(window.__gateTwoProgress)
            ? window.__gateTwoProgress.filter((entry) => entry.state === "start").length
            : null,
        };
      }, selectors);
    const sameTabForm = (entry, state) =>
      state.name === entry.name &&
      state.notes === entry.notes &&
      state.active === "gate-notes" &&
      state.selStart === entry.start &&
      state.selEnd === entry.end;
    const twoTabs = [
      await openTwoTab("A", "Two A", "notes for A", 2, 1, 4),
      await openTwoTab("B", "Two B", "notes for B", 1, 2, 6),
    ];
    const statusBeforeTwoTabs = await readStatus(options);
    edit(
      paths.template,
      (text) => {
        if (!text.includes(APP.copyAfterSlow)) {
          throw new GateError("two-tabs-same-app", `the template no longer contains ${APP.copyAfterSlow}`);
        }
        return text.replace(APP.copyAfterSlow, APP.copyAfterTwoTabs);
      },
      saved,
      appDir,
    );
    for (const entry of twoTabs) {
      await waitFor(
        entry.tab,
        "two-tabs-same-app",
        (selectors) => {
          const client =
            typeof window.__hotreloadClientState === "function"
              ? window.__hotreloadClientState()
              : null;
          return {
            copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
            state: client?.state ?? null,
            seen: client?.seen ?? null,
          };
        },
        (state) =>
          state.copy === "two tabs template" &&
          state.state === "streaming" &&
          state.seen === statusBeforeTwoTabs.generation + 1,
        options.stepTimeoutMs,
        `the two-tab template edit did not patch tab ${entry.label}`,
        APP.selectors,
      );
    }
    await sleep(300);
    for (const entry of twoTabs) {
      const state = await readTwoTab(entry.tab, APP.selectors);
      if (
        state.copy !== "two tabs template" ||
        state.marker !== entry.label ||
        state.color !== "rgb(4, 5, 6)" ||
        state.inlineColor !== "rgb(30, 20, 10)" ||
        state.count !== entry.count ||
        !sameTabForm(entry, state) ||
        state.state !== "streaming" ||
        state.applied !== entry.before.applied + 1 ||
        state.progressStarts !== entry.before.progressStarts + 4 ||
        entry.stats.loads !== entry.baselineLoads ||
        entry.stats.documents !== entry.baselineDocuments
      ) {
        throw new GateError(
          "two-tabs-same-app",
          `tab ${entry.label} did not apply the template edit once in place: ${JSON.stringify(state)}`,
        );
      }
    }

    const styleStatusBefore = await readStatus(options);
    const styleGeneration = styleStatusBefore.generation + 1;
    edit(paths.stylesheet, (text) => `${text}\n${APP.twoTabsStyle}`, saved, appDir);
    for (const entry of twoTabs) {
      await waitFor(
        entry.tab,
        "two-tabs-same-app",
        (selectors) => {
          const client =
            typeof window.__hotreloadClientState === "function"
              ? window.__hotreloadClientState()
              : null;
          const links = Array.from(document.querySelectorAll('link[rel~="stylesheet"]'));
          return {
            color: getComputedStyle(document.body).backgroundColor,
            links: links.length,
            href: links[0]?.getAttribute("href") ?? "",
            state: client?.state ?? null,
            seen: client?.seen ?? null,
          };
        },
        (state) =>
          state.color === "rgb(7, 8, 9)" &&
          state.links === 1 &&
          state.state === "streaming" &&
          state.seen === styleGeneration &&
          state.href.includes(`__hotreload=${styleGeneration}`),
        options.stepTimeoutMs,
        `the two-tab style edit did not swap stylesheet for tab ${entry.label}`,
        APP.selectors,
      );
    }
    await sleep(300);
    const styleStatusAfter = await readStatus(options);
    if (styleStatusAfter.generation !== styleStatusBefore.generation + 1 || styleStatusAfter.change !== "style") {
      throw new GateError(
        "two-tabs-same-app",
        `the two-tab style edit produced ${styleStatusAfter.generation - styleStatusBefore.generation} generations`,
      );
    }
    for (const entry of twoTabs) {
      const state = await readTwoTab(entry.tab, APP.selectors);
      if (
        state.copy !== "two tabs template" ||
        state.marker !== entry.label ||
        state.color !== "rgb(7, 8, 9)" ||
        state.links !== 1 ||
        state.count !== entry.count ||
        !sameTabForm(entry, state) ||
        state.state !== "streaming" ||
        state.applied !== entry.before.applied + 1 ||
        entry.stats.loads !== entry.baselineLoads ||
        entry.stats.documents !== entry.baselineDocuments
      ) {
        throw new GateError(
          "two-tabs-same-app",
          `tab ${entry.label} did not swap the stylesheet once in place: ${JSON.stringify(state)}`,
        );
      }
    }

    const statusBeforeTwoTabsAsset = await readStatus(options);
    const reloadIdMatch = /^r(\d+):/.exec(statusBeforeTwoTabsAsset.trace_tag ?? "");
    const expectedReloadId = reloadIdMatch ? Number(reloadIdMatch[1]) + 1 : null;
    edit(
      paths.immutable,
      (text) => {
        if (!text.includes('"v2"')) {
          throw new GateError("two-tabs-same-app", "the immutable asset is not at v2");
        }
        return text.replace('"v2"', '"v3"');
      },
      saved,
      appDir,
    );
    const twoTabsAssetStatus = await waitForStatus(
      options,
      (status) =>
        status &&
        status.generation === statusBeforeTwoTabsAsset.generation + 1 &&
        status.change === "asset" &&
        status.last_reload &&
        status.last_reload.reason === "asset" &&
        status.last_reload.generation === status.generation,
      options.stepTimeoutMs,
      "the two-tab asset edit did not start a full reload",
    );
    const assetGeneration = twoTabsAssetStatus.generation;
    for (const entry of twoTabs) {
      await waitFor(
        entry.tab,
        "two-tabs-same-app",
        (selectors) => {
          const client =
            typeof window.__hotreloadClientState === "function"
              ? window.__hotreloadClientState()
              : null;
          const notesField = document.querySelector(selectors.gateNotes);
          return {
            marker: window.__gateTwoMarker ?? null,
            immutable: window.__gateImmutable ?? null,
            copy: document.querySelector(selectors.gateCopy)?.textContent ?? "",
            color: getComputedStyle(document.body).backgroundColor,
            count: document.querySelector(selectors.gateCount)?.textContent ?? "",
            name: document.querySelector(selectors.gateName)?.value ?? "",
            notes: notesField?.value ?? "",
            active: document.activeElement?.id ?? null,
            selStart: notesField?.selectionStart ?? null,
            selEnd: notesField?.selectionEnd ?? null,
            state: client?.state ?? null,
            seen: client?.seen ?? null,
          };
        },
        (state) =>
          state.marker === null &&
          state.immutable === "v3" &&
          state.copy === "two tabs template" &&
          state.color === "rgb(7, 8, 9)" &&
          state.state === "streaming" &&
          state.seen === assetGeneration &&
          sameTabForm(entry, state) &&
          state.count === "Clicked 0 times",
        options.stepTimeoutMs,
        `the two-tab asset edit did not reload tab ${entry.label} with its form state`,
        APP.selectors,
      );
    }
    const reportDeadline = Date.now() + options.stepTimeoutMs;
    let reportEvents = [];
    while (Date.now() < reportDeadline) {
      const traceResponse = await fetch(`${baseUrl}/__hotreload/trace`, { cache: "no-store" });
      const traceDoc = await traceResponse.json();
      reportEvents = (traceDoc.events || []).filter(
        (event) => event && event.stage === "report" && event.generation === assetGeneration,
      );
      if (reportEvents.length >= 2) break;
      await sleep(100);
    }
    await sleep(300);
    const finalTraceResponse = await fetch(`${baseUrl}/__hotreload/trace`, { cache: "no-store" });
    const finalTrace = await finalTraceResponse.json();
    reportEvents = (finalTrace.events || []).filter(
      (event) => event && event.stage === "report" && event.generation === assetGeneration,
    );
    if (reportEvents.length !== 2) {
      throw new GateError(
        "two-tabs-same-app",
        `expected two report events for generation ${assetGeneration}, got ${JSON.stringify(reportEvents)}`,
      );
    }
    for (const event of reportEvents) {
      if (
        (expectedReloadId !== null && event.reload_id !== expectedReloadId) ||
        event.reload_id === 0 ||
        !event.tag.startsWith(`r${event.reload_id}:g${assetGeneration}:report:`)
      ) {
        throw new GateError(
          "two-tabs-same-app",
          `a tab report did not use the generation reload id: ${JSON.stringify(event)} expected reload id ${expectedReloadId}`,
        );
      }
    }
    for (const entry of twoTabs) {
      const state = await readTwoTab(entry.tab, APP.selectors);
      if (
        state.marker !== null ||
        state.immutable !== "v3" ||
        state.copy !== "two tabs template" ||
        state.color !== "rgb(7, 8, 9)" ||
        state.count !== "Clicked 0 times" ||
        !sameTabForm(entry, state) ||
        state.state !== "streaming" ||
        state.seen !== assetGeneration ||
        entry.stats.loads - entry.baselineLoads !== 1 ||
        entry.stats.documents - entry.baselineDocuments !== 1 ||
        entry.stats.reports !== 1
      ) {
        throw new GateError(
          "two-tabs-same-app",
          `tab ${entry.label} did not complete exactly one asset reload: ${JSON.stringify(state)} loads=${entry.stats.loads - entry.baselineLoads} documents=${entry.stats.documents - entry.baselineDocuments} reports=${entry.stats.reports}`,
        );
      }
    }
    await twoContext.close();
    done();
  } catch (error) {
    failure = error;
    const current = steps[steps.length - 1];
    if (current && !current.ok) {
      current.error = error.message;
      current.ms = Date.now() - current.started;
    }
  } finally {
    // Capture the page, DOM patch log and trace before restoreEdits writes to
    // the watched folders and can trigger another reload.
    let captured = null;
    if (failure && page) {
      try {
        const failingState = await page.evaluate((selectors) => {
          const notes = document.querySelector(selectors.gateNotes);
          const list = document.querySelector(selectors.gateList);
          return {
            url: location.href,
            count: document.querySelector(selectors.gateCount)?.textContent ?? null,
            copy: document.querySelector(selectors.gateCopy)?.textContent ?? null,
            marker: window.__hotreloadGateMarker ?? null,
            active: document.activeElement?.id ?? null,
            start: notes?.selectionStart ?? null,
            end: notes?.selectionEnd ?? null,
            scroll: Math.round(window.scrollY),
            notices: document.querySelectorAll(selectors.gateNotice).length,
            sections: document.querySelectorAll(selectors.gateDynamic).length,
            lists: document.querySelectorAll(selectors.gateList).length,
            order: list
              ? Array.from(list.children).map((item) => item.dataset.key).join(",")
              : "",
            client:
              typeof window.__hotreloadClientState === "function"
                ? window.__hotreloadClientState()
                : null,
            domPatchLog: Array.isArray(window.__gatePatchLog) ? window.__gatePatchLog : [],
          };
        }, APP.selectors);
        let trace = null;
        try {
          const traceResponse = await fetch(`${baseUrlOf(options)}/__hotreload/trace`, {
            cache: "no-store",
          });
          trace = await traceResponse.json();
        } catch {
          trace = null;
        }
        let failingStatus = null;
        try {
          failingStatus = await readStatus(options);
        } catch {
          failingStatus = null;
        }
        captured = { failingState, trace, status: failingStatus };
      } catch {
        // Diagnostics must never replace the real failure.
      }
    }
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
        const screenshot = resolve(
          options.artifactsDir,
          `browser-gate-${options.browser}-failure.png`,
        );
        await page.screenshot({ path: screenshot, fullPage: false });
        console.error(`screenshot: ${screenshot}`);
      } catch {
        // Diagnostics must never replace the real failure.
      }
    }
    let status = captured?.status ?? null;
    if (!status) {
      try {
        status = await readStatus(options);
      } catch {
        status = null;
      }
    }
    if (failure) {
      console.error(`status: ${JSON.stringify(status)}`);
    }
    if (browser) await browser.close().catch(() => {});
    stopServer(server);
    const report = {
      browser: options.browser,
      ok: !failure,
      failedStep: failure?.step ?? null,
      error: failure?.message ?? null,
      steps,
      status,
      serverLogTail: log.slice(-80),
      timestamp: new Date().toISOString(),
    };
    if (captured) {
      report.failingState = captured.failingState;
      report.trace = captured.trace;
    }
    try {
      mkdirSync(resolve(options.artifactsDir), { recursive: true });
      writeFileSync(
        resolve(options.artifactsDir, "browser-gate-report.json"),
        JSON.stringify(report, null, 2),
      );
      if (failure && captured) {
        writeFileSync(
          resolve(options.artifactsDir, "browser-gate-failure.json"),
          JSON.stringify(
            {
              schema: 1,
              name: `browser-gate-${failure.step ?? "gate"}`,
              browser: options.browser,
              failedStep: failure.step ?? null,
              error: failure.message,
              failingState: captured.failingState,
              trace: captured.trace,
              status,
            },
            null,
            2,
          ),
        );
      }
    } catch {
      // The report is diagnostics; it must not hide the gate result.
    }
    if (failure) {
      console.error(`\nFAIL ${failure.step ?? "gate"}: ${failure.message}`);
      if (log.length > 0) {
        console.error("\n--- iron dev (last lines) ---");
        for (const line of log.slice(-80)) console.error(line);
      }
      printSummary(true);
      process.exit(1);
    }
  }
  printSummary(false);
  process.exit(0);
}

const isMainModule =
  typeof process !== "undefined" &&
  Array.isArray(process.argv) &&
  process.argv[1] &&
  import.meta.url === pathToFileURL(resolve(process.argv[1])).href;

if (isMainModule) {
  main().catch((error) => {
    console.error(`FAIL ${error.step ?? "gate"}: ${error.message}`);
    process.exit(1);
  });
}
