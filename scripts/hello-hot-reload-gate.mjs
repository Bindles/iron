#!/usr/bin/env node
// End-to-end check for examples/hello-hot-reload.
//
// The example must stay on the same `iron dev --refresh` path as the main
// browser gate. This script starts that server in the example folder and
// checks the four edits the example README asks a new person to make:
//   1. text-change: a template text edit patches in place;
//   2. style-change: a stylesheet edit swaps styles in place;
//   3. keyed-insert: adding a data-key item inserts it in place;
//   4. form-reload: a public asset edit reloads the page and keeps the form value.
//
// Playwright is not a repository dependency. Pass a directory that holds
// node_modules/playwright with --playwright-dir. Files are restored in finally.

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import {
  GateError,
  edit,
  loadPlaywright,
  restoreEdits,
  startServer,
  stopServer,
  waitFor,
  waitForHttp,
} from "./browser-gate.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");

const APP = {
  route: "/",
  template: "views/home/index.html.erb",
  stylesheet: "public/app.css",
  asset: "public/demo.js",
  textBefore: '<h1 id="demo-title">Hello from iron</h1>',
  textAfter: '<h1 id="demo-title">Hello from hot reload</h1>',
  accentBefore: "--accent: #c2410c;",
  accentAfter: "--accent: #1d4ed8;",
  accentColor: "rgb(29, 78, 216)",
  listAnchor:
    '      <li data-key="two">Second item</li>\n    </ul>',
  listAfter:
    '      <li data-key="two">Second item</li>\n' +
    '      <li data-key="three">Third item</li>\n' +
    "    </ul>",
  assetBefore: 'textContent = "first";',
  assetAfter: 'textContent = "second";',
  selectors: {
    title: "#demo-title",
    list: "#demo-list",
    input: "#demo-name",
    assetValue: "#demo-asset-value",
  },
};

function parseArgs(argv) {
  const options = {
    appDir: resolve(ROOT, "examples/hello-hot-reload"),
    iron: null,
    playwrightDir: ".",
    artifactsDir: ".",
    browser: "chromium",
    port: 3101,
    // The first CI boot compiles the example and its dependencies before the
    // server can answer its first request; it can return HTTP 502 for longer
    // than two minutes on a cold runner.
    timeoutMs: 15 * 60 * 1000,
    stepTimeoutMs: 2 * 60 * 1000,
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
      case "--iron":
        options.iron = value();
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
      case "--port":
        options.port = Number(value());
        break;
      case "--timeout":
        options.timeoutMs = Number(value());
        break;
      case "--step-timeout":
        options.stepTimeoutMs = Number(value());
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
          "Usage: node scripts/hello-hot-reload-gate.mjs --playwright-dir DIR [options]\n\n" +
            "  --playwright-dir DIR  directory holding node_modules/playwright\n" +
            "  --iron PATH           the iron binary (default target/debug/iron)\n" +
            "  --app-dir DIR         example directory (default examples/hello-hot-reload)\n" +
            "  --browser NAME        chromium (default), firefox or webkit\n" +
            "  --port N              server port (default 3101)\n" +
            "  --artifacts-dir DIR   where the report and failure screenshot are written\n" +
            "  --server-log FILE     also append the server output to FILE\n" +
            "  --keep-edits          do not restore the edited files\n",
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
  return options;
}

function defaultIron() {
  for (const name of ["iron", "iron.exe"]) {
    const path = resolve(ROOT, "target", "debug", name);
    if (existsSync(path)) return path;
  }
  return resolve(ROOT, "target", "debug", "iron");
}

async function main() {
  const started = Date.now();
  const options = parseArgs(process.argv.slice(2));
  const appDir = resolve(options.appDir);
  const iron = resolve(options.iron ?? defaultIron());
  const saved = new Map();
  const log = [];
  const steps = [];
  let server = null;
  let browser = null;
  let page = null;
  let failure = null;

  const files = {
    template: resolve(appDir, APP.template),
    stylesheet: resolve(appDir, APP.stylesheet),
    asset: resolve(appDir, APP.asset),
  };
  for (const [name, path] of Object.entries(files)) {
    if (!existsSync(path)) {
      throw new GateError("scaffold", `missing ${name} at ${path}`);
    }
  }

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

  try {
    const playwright = await loadPlaywright(resolve(options.playwrightDir), options.browser);
    const baseUrl = `http://127.0.0.1:${options.port}`;
    const serverOptions = {
      ...options,
      appDir,
      iron,
      env: { CARGO_TARGET_DIR: resolve(ROOT, "target") },
    };
    console.log(`Starting iron dev --refresh in ${appDir}`);
    server = startServer(serverOptions, log);
    await waitForHttp(`${baseUrl}${APP.route}`, options.timeoutMs);
    browser = await playwright[options.browser].launch({ headless: true });
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    page = await context.newPage();
    page.setDefaultTimeout(10_000);
    await page.goto(`${baseUrl}${APP.route}`, { waitUntil: "domcontentloaded" });

    let done = begin("initial-load");
    await waitFor(
      page,
      "initial-load",
      (selectors) => ({
        title: document.querySelector(selectors.title)?.textContent ?? "",
        input: Boolean(document.querySelector(selectors.input)),
        state:
          typeof window.__hotreloadClientState === "function"
            ? window.__hotreloadClientState().state
            : null,
      }),
      (state) =>
        state.title === "Hello from iron" &&
        state.input &&
        state.state === "streaming",
      options.stepTimeoutMs,
      "the example page or refresh client did not load",
      APP.selectors,
    );
    await page.fill(APP.selectors.input, "Ada Lovelace");
    await page.evaluate(() => {
      window.__exampleMarker = "alive";
    });
    done();

    done = begin("text-change");
    edit(
      files.template,
      (text) => {
        if (!text.includes(APP.textBefore)) {
          throw new GateError("text-change", `the template no longer contains ${APP.textBefore}`);
        }
        return text.replace(APP.textBefore, APP.textAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "text-change",
      (selectors) => ({
        title: document.querySelector(selectors.title)?.textContent ?? "",
        name: document.querySelector(selectors.input)?.value ?? "",
        marker: window.__exampleMarker ?? null,
      }),
      (state) =>
        state.title === "Hello from hot reload" &&
        state.name === "Ada Lovelace" &&
        state.marker === "alive",
      options.stepTimeoutMs,
      "the template text edit did not patch in place",
      APP.selectors,
    );
    done();

    done = begin("style-change");
    edit(
      files.stylesheet,
      (text) => {
        if (!text.includes(APP.accentBefore)) {
          throw new GateError("style-change", `the stylesheet no longer contains ${APP.accentBefore}`);
        }
        return text.replace(APP.accentBefore, APP.accentAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "style-change",
      (selectors) => ({
        color: getComputedStyle(document.querySelector(selectors.title)).color,
        name: document.querySelector(selectors.input)?.value ?? "",
        marker: window.__exampleMarker ?? null,
      }),
      (state) =>
        state.color === APP.accentColor &&
        state.name === "Ada Lovelace" &&
        state.marker === "alive",
      options.stepTimeoutMs,
      "the stylesheet edit did not swap the accent color in place",
      APP.selectors,
    );
    done();

    done = begin("keyed-insert");
    await page.evaluate((selectors) => {
      window.__exampleItems = {};
      for (const item of document.querySelectorAll(`${selectors.list} > li`)) {
        item.dataset.state = "kept";
        window.__exampleItems[item.dataset.key] = item;
      }
    }, APP.selectors);
    edit(
      files.template,
      (text) => {
        if (!text.includes(APP.listAnchor)) {
          throw new GateError("keyed-insert", "the keyed list no longer matches the example");
        }
        return text.replace(APP.listAnchor, APP.listAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "keyed-insert",
      (selectors) => {
        const list = document.querySelector(selectors.list);
        const items = list ? Array.from(list.children) : [];
        const kept = items.filter((item) => item.dataset.key === "one" || item.dataset.key === "two");
        const added = items.find((item) => item.dataset.key === "three");
        return {
          order: items.map((item) => item.dataset.key).join(","),
          items: items.length,
          identity: kept.length === 2 && kept.every((item) => window.__exampleItems[item.dataset.key] === item),
          state: kept.length === 2 && kept.every((item) => item.dataset.state === "kept"),
          added: added?.textContent ?? "",
          name: document.querySelector(selectors.input)?.value ?? "",
          marker: window.__exampleMarker ?? null,
        };
      },
      (state) =>
        state.order === "one,two,three" &&
        state.items === 3 &&
        state.identity &&
        state.state &&
        state.added === "Third item" &&
        state.name === "Ada Lovelace" &&
        state.marker === "alive",
      options.stepTimeoutMs,
      "the keyed list insert did not patch in place or lost the form value",
      APP.selectors,
    );
    done();

    done = begin("form-reload");
    await page.fill(APP.selectors.input, "Grace Hopper");
    await page.evaluate(() => {
      window.__exampleMarker = "alive";
    });
    edit(
      files.asset,
      (text) => {
        if (!text.includes(APP.assetBefore)) {
          throw new GateError("form-reload", `the asset no longer contains ${APP.assetBefore}`);
        }
        return text.replace(APP.assetBefore, APP.assetAfter);
      },
      saved,
      appDir,
    );
    await waitFor(
      page,
      "form-reload",
      (selectors) => ({
        asset: document.querySelector(selectors.assetValue)?.textContent ?? "",
        name: document.querySelector(selectors.input)?.value ?? "",
        marker: window.__exampleMarker ?? null,
        state:
          typeof window.__hotreloadClientState === "function"
            ? window.__hotreloadClientState().state
            : null,
      }),
      (state) =>
        state.asset === "second" &&
        state.name === "Grace Hopper" &&
        state.marker === null &&
        state.state === "streaming",
      options.stepTimeoutMs,
      "the asset edit did not reload with the form value restored",
      APP.selectors,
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
        const screenshot = resolve(options.artifactsDir, `hello-hot-reload-failure.png`);
        await page.screenshot({ path: screenshot, fullPage: false });
        console.error(`screenshot: ${screenshot}`);
      } catch {
        // Diagnostics must never replace the real failure.
      }
    }
    if (browser) await browser.close().catch(() => {});
    stopServer(server);
    if (!options.keepEdits && saved.size > 0) {
      restoreEdits(saved, appDir);
    }
  }

  const report = {
    browser: options.browser,
    ok: !failure,
    failedStep: failure?.step ?? null,
    error: failure?.message ?? null,
    steps,
    serverLogTail: log.slice(-80),
    timestamp: new Date().toISOString(),
  };
  try {
    mkdirSync(resolve(options.artifactsDir), { recursive: true });
    writeFileSync(
      resolve(options.artifactsDir, "hello-hot-reload-gate-report.json"),
      JSON.stringify(report, null, 2),
    );
  } catch {
    // The report is diagnostics; it must not hide the gate result.
  }

  if (failure) {
    console.error(`\nFAIL ${failure.step ?? "gate"}: ${failure.message}`);
    if (log.length > 0) {
      console.error("\n--- iron dev (last lines) ---");
      for (const line of log.slice(-80)) console.error(line);
    }
    process.exit(1);
  }
  const passed = steps.filter((entry) => entry.ok).length;
  console.log("\nSummary");
  console.log(`  Browser: ${options.browser}`);
  console.log("  Result: PASS");
  console.log(`  Steps passed: ${passed}`);
  console.log(`  Time taken: ${((Date.now() - started) / 1000).toFixed(1)} s`);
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
