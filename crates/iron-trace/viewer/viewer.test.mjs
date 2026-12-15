// Run the viewer test with Node:
//
//   node --test crates/iron-trace/viewer/viewer.test.mjs
//
// If Node is not installed, Bun runs the same file with:
//
//   bun test crates/iron-trace/viewer/viewer.test.mjs
//
// The test executes the real inline scripts from index.html in node:vm against
// a small DOM stub. It loads fixtures/sample-trace.json through the viewer's
// own file-input + FileReader path. Every network API throws and records a
// call, so a passing test proves that rendering the file uses no network.

import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const INDEX_PATH = path.join(here, "index.html");
const FIXTURE_PATH = path.join(here, "fixtures", "sample-trace.json");
const html = fs.readFileSync(INDEX_PATH, "utf8");
const fixtureText = fs.readFileSync(FIXTURE_PATH, "utf8");
const fixture = JSON.parse(fixtureText);

function extractScripts(source) {
  const scripts = [];
  const pattern = /<script\b([^>]*)>([\s\S]*?)<\/script>/gi;
  let match;
  while ((match = pattern.exec(source)) !== null) {
    scripts.push({ attrs: match[1], code: match[2] });
  }
  return scripts;
}

function createStyle() {
  return {
    setProperty(name, value) {
      this[name] = String(value);
    },
    getPropertyValue(name) {
      return this[name] === undefined ? "" : this[name];
    }
  };
}

function createElement(tagName) {
  const listeners = new Map();
  return {
    tagName: String(tagName).toUpperCase(),
    children: [],
    attributes: {},
    className: "",
    _text: "",
    hidden: false,
    disabled: false,
    value: "",
    files: null,
    title: "",
    style: createStyle(),
    parentNode: null,
    get textContent() {
      if (this.children.length === 0) return this._text;
      return this._text + this.children.map((child) => child.textContent).join("");
    },
    set textContent(value) {
      this._text = String(value === undefined || value === null ? "" : value);
      this.children.length = 0;
    },
    setAttribute(name, value) {
      this.attributes[String(name)] = String(value);
    },
    getAttribute(name) {
      return this.attributes[String(name)] === undefined
        ? null
        : this.attributes[String(name)];
    },
    appendChild(child) {
      child.parentNode = this;
      this.children.push(child);
      return child;
    },
    replaceChildren(...nodes) {
      this.children.length = 0;
      for (const node of nodes) this.appendChild(node);
    },
    addEventListener(type, listener) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(listener);
    },
    dispatch(type, event) {
      const current = Object.assign(
        { preventDefault() {}, stopPropagation() {} },
        event || {}
      );
      for (const listener of listeners.get(type) || []) listener(current);
    },
    getBoundingClientRect() {
      return { left: 12, bottom: 44, top: 20, right: 120, width: 108, height: 24 };
    }
  };
}

// Build a fresh window + document + viewer for every test. The DOM stub only
// implements the operations index.html actually uses.
function bootViewer() {
  const scripts = extractScripts(html);
  assert.equal(scripts.length, 2, "index.html must have the two inline scripts");

  const elements = new Map();
  for (const match of html.matchAll(/\bid="([^"]+)"/g)) {
    const id = match[1];
    elements.set(id, createElement(id === "trace-file" ? "input" : "div"));
  }
  for (const hiddenId of ["warning", "result", "empty", "tooltip"]) {
    const element = elements.get(hiddenId);
    assert.ok(element, "index.html must have #" + hiddenId);
    element.hidden = true;
  }

  const document = {
    getElementById(id) {
      return elements.has(id) ? elements.get(id) : null;
    },
    createElement(tagName) {
      return createElement(tagName);
    }
  };

  const networkCalls = [];
  function blockNetwork(name) {
    return function (...args) {
      networkCalls.push({ name, args });
      throw new Error("network is disabled in the viewer test: " + name);
    };
  }

  class FileReaderStub {
    constructor() {
      this.result = null;
      this.error = null;
      this.onload = null;
      this.onerror = null;
    }

    readAsText(file) {
      queueMicrotask(() => {
        try {
          this.result = fs.readFileSync(file.path, "utf8");
          if (typeof this.onload === "function") this.onload();
        } catch (error) {
          this.error = error;
          if (typeof this.onerror === "function") this.onerror();
        }
      });
    }
  }

  const sandbox = {
    console,
    URL,
    setTimeout,
    clearTimeout,
    document,
    FileReader: FileReaderStub,
    fetch: blockNetwork("fetch"),
    XMLHttpRequest: function (...args) {
      networkCalls.push({ name: "XMLHttpRequest", args });
      throw new Error("network is disabled in the viewer test: XMLHttpRequest");
    },
    WebSocket: function (...args) {
      networkCalls.push({ name: "WebSocket", args });
      throw new Error("network is disabled in the viewer test: WebSocket");
    },
    EventSource: function (...args) {
      networkCalls.push({ name: "EventSource", args });
      throw new Error("network is disabled in the viewer test: EventSource");
    },
    window: {
      innerWidth: 1200,
      innerHeight: 800,
      location: { href: "file:///C:/viewer/index.html" }
    }
  };

  const context = vm.createContext(sandbox);
  const labels = ["trace-core", "trace-app"];
  scripts.forEach((script, index) => {
    assert.equal(/\bsrc\s*=/i.test(script.attrs), false, "scripts must be inline");
    vm.runInContext(script.code, context, {
      filename: "index.html#" + labels[index]
    });
  });

  assert.ok(sandbox.window.IronTraceCore, "trace-core must define IronTraceCore");
  assert.ok(sandbox.window.IronTraceViewer, "trace-app must define IronTraceViewer");

  return {
    elements,
    document,
    core: sandbox.window.IronTraceCore,
    viewer: sandbox.window.IronTraceViewer,
    networkCalls
  };
}

function rowParts(row) {
  const label = row.children[0];
  const track = row.children[1];
  return {
    label,
    badge: label.children[0],
    name: label.children[1],
    track,
    bar: track.children[0]
  };
}

function flushFileReader() {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

test("one trace file renders the full timeline without network", async () => {
  const app = bootViewer();
  const elements = app.elements;

  const verdict = app.core.validateTrace(fixture);
  assert.equal(verdict.fatal, false);
  assert.equal(verdict.errors.length, 0, "the fixture must pass validation");

  const fileInput = elements.get("trace-file");
  fileInput.files = [{ name: path.basename(FIXTURE_PATH), path: FIXTURE_PATH }];
  fileInput.dispatch("change", {});
  await flushFileReader();

  assert.equal(app.networkCalls.length, 0, "loading a local file must not use the network");
  assert.equal(elements.get("result").hidden, false);
  assert.equal(elements.get("warning").hidden, true);
  assert.equal(elements.get("empty").hidden, true);
  assert.equal(elements.get("trace-paste").value, fixtureText);
  assert.equal(
    elements.get("summary").textContent,
    "GET /posts/10 \u00b7 route /posts/:id \u00b7 status 200 \u00b7 18.6 ms \u00b7 1 query \u00b7 2 renders \u00b7 request 01J8Z3K4Q7"
  );

  const ticks = elements.get("axis").children;
  assert.equal(ticks.length, 5);
  assert.deepEqual(
    ticks.map((tick) => tick.style.left),
    ["0%", "25%", "50%", "75%", "100%"]
  );
  assert.equal(ticks[0].textContent, "0.0 ms");
  assert.equal(ticks[4].textContent, "18.6 ms");

  const eventRows = elements.get("events").children;
  assert.equal(eventRows.length, fixture.events.length);
  const expectedDepths = { 1: 0, 2: 0, 3: 0, 4: 1, 5: 1, 6: 1, 7: 2, 8: 0, 9: 1, 10: 0 };

  fixture.events.forEach((event, index) => {
    const row = eventRows[index];
    const parts = rowParts(row);
    assert.equal(row.className, "event-row");
    assert.equal(row.getAttribute("role"), "listitem");
    assert.equal(row.getAttribute("tabindex"), "0");
    assert.equal(row.style.getPropertyValue("--depth"), String(expectedDepths[event.id]));
    assert.equal(parts.name.textContent, event.name);
    assert.equal(parts.badge.textContent, event.phase);
    assert.ok(parts.badge.className.includes("phase-" + event.phase));
    assert.ok(parts.bar.className.includes("phase-" + event.phase));
    assert.equal(parts.bar.getAttribute("aria-hidden"), "true");
    assert.equal(parts.bar.style.minWidth, "2px");

    const left = parseFloat(parts.bar.style.left);
    const width = parseFloat(parts.bar.style.width);
    const expectedLeft = Math.max(
      0,
      Math.min(100, (event.start_ms / fixture.total_ms) * 100)
    );
    const expectedWidth = Math.max(
      0,
      Math.min(100 - expectedLeft, (event.duration_ms / fixture.total_ms) * 100)
    );
    assert.ok(Number.isFinite(left), "row " + event.id + " must have a numeric left");
    assert.ok(Number.isFinite(width), "row " + event.id + " must have a numeric width");
    assert.ok(Math.abs(left - expectedLeft) < 1e-9, "row " + event.id + " left position");
    assert.ok(Math.abs(width - expectedWidth) < 1e-9, "row " + event.id + " bar width");
    assert.ok(left + width <= 100.000001, "row " + event.id + " must stay inside the track");
  });

  // A child of a child gets two levels of indentation in the DOM style.
  assert.equal(eventRows[6].style.getPropertyValue("--depth"), "2");
  // Nested bars have real, non-zero geometry, not just labels.
  assert.ok(parseFloat(rowParts(eventRows[3]).bar.style.width) > 0);
  assert.ok(parseFloat(rowParts(eventRows[6]).bar.style.left) > parseFloat(rowParts(eventRows[5]).bar.style.left));

  const tooltip = elements.get("tooltip");
  assert.equal(tooltip.hidden, true);
  eventRows[3].dispatch("mouseenter", { clientX: 200, clientY: 150 });
  assert.equal(tooltip.hidden, false);
  assert.match(tooltip.textContent, /name: select posts/);
  assert.match(tooltip.textContent, /phase: query/);
  assert.match(tooltip.textContent, /start_ms: 4\.2/);
  assert.match(tooltip.textContent, /duration_ms: 1\.8/);
  assert.match(tooltip.textContent, /data: \{"rows":1\}/);
  assert.equal(tooltip.style.left, "214px");
  assert.equal(tooltip.style.top, "164px");
  eventRows[3].dispatch("mouseleave", {});
  assert.equal(tooltip.hidden, true);

  assert.equal(app.networkCalls.length, 0);
});

test("malformed input shows the error banner and clears the result", () => {
  const app = bootViewer();
  const elements = app.elements;

  elements.get("trace-paste").value = "{ not valid json";
  elements.get("show-pasted").dispatch("click", {});

  const warning = elements.get("warning");
  assert.equal(warning.hidden, false);
  assert.ok(warning.className.includes("error"));
  assert.match(warning.textContent, /Cannot read trace/);
  assert.match(warning.textContent, /not valid JSON/);
  assert.equal(elements.get("result").hidden, true);
  assert.equal(elements.get("events").children.length, 0);
  assert.equal(elements.get("summary").textContent, "");
  assert.equal(elements.get("empty").hidden, true);
  assert.equal(app.networkCalls.length, 0);
});

test("an unknown schema is fatal and draws nothing", () => {
  const app = bootViewer();
  const elements = app.elements;

  elements.get("trace-paste").value = JSON.stringify({ schema: 2, events: [] });
  elements.get("show-pasted").dispatch("click", {});

  assert.equal(elements.get("result").hidden, true);
  assert.equal(elements.get("warning").hidden, false);
  assert.ok(elements.get("warning").className.includes("error"));
  assert.match(elements.get("warning").textContent, /Unsupported schema 2/);
});

test("a validation warning still draws a partial trace", () => {
  const app = bootViewer();
  const elements = app.elements;

  const lateTrace = JSON.parse(fixtureText);
  lateTrace.events.push({
    id: 99,
    parent: null,
    phase: "query",
    name: "late query",
    start_ms: 18.0,
    duration_ms: 2.0,
    data: { rows: 1 }
  });
  const verdict = app.core.validateTrace(lateTrace);
  assert.equal(verdict.fatal, false);
  assert.ok(verdict.errors.some((message) => /ends after total_ms/.test(message)));

  elements.get("trace-paste").value = JSON.stringify(lateTrace);
  elements.get("show-pasted").dispatch("click", {});

  const warning = elements.get("warning");
  assert.equal(warning.hidden, false);
  assert.equal(warning.className, "banner");
  assert.match(warning.textContent, /Validation warning/);
  assert.match(warning.textContent, /Event 99: event ends after total_ms\./);
  assert.equal(elements.get("result").hidden, false);
  assert.equal(elements.get("events").children.length, fixture.events.length + 1);
  assert.equal(app.networkCalls.length, 0);
});

test("the fetch control rejects non-local URLs before any network call", () => {
  const app = bootViewer();
  const elements = app.elements;

  elements.get("trace-url").value = "https://example.com/trace.json";
  elements.get("fetch-form").dispatch("submit", {});

  assert.equal(app.networkCalls.length, 0);
  assert.equal(elements.get("warning").hidden, false);
  assert.match(elements.get("warning").textContent, /Only a local dev endpoint/);
  assert.equal(elements.get("result").hidden, true);
});

test("the viewer file has no external resources or network entry points", () => {
  const scripts = extractScripts(html);
  const style = (html.match(/<style>([\s\S]*?)<\/style>/i) || ["", ""])[1];

  assert.equal(/<script\b[^>]*\bsrc\s*=/i.test(html), false);
  assert.equal(/<link\b/i.test(html), false);
  assert.equal(/<(?:iframe|object|embed)\b/i.test(html), false);
  assert.equal(/@import\b/i.test(style), false);
  assert.equal(/url\s*\(/i.test(style), false);

  const resourceAttributes = [
    ...html.matchAll(/\b(?:src|href|poster|srcset)\s*=\s*["'][^"']*["']/gi)
  ].map((match) => match[0]);
  assert.deepEqual(resourceAttributes, []);
  for (const script of scripts) {
    assert.equal(/\bsrc\s*=/i.test(script.attrs), false);
  }
});
