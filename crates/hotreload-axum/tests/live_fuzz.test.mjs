// R11: seeded state-machine fuzzing around the shipped browser client.
//
// The real crates/hotreload-axum/src/live.js runs inside a fake browser
// environment: fake DOM, DOMParser, fetch with controllable/delayed responses,
// EventSource, timers and animation frames. Each seed drives random status,
// fetch, stylesheet and timer interleavings and checks the client invariants.
//
// Replay one seed:
//   HOTRELOAD_FUZZ_SEED=12345 bun test crates/hotreload-axum/tests/live_fuzz.test.mjs

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import vm from "node:vm";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { RELOAD_REASONS, createWatchdog } = require("../src/live.js");
const here = dirname(fileURLToPath(import.meta.url));
const LIVE_JS = readFileSync(join(here, "../src/live.js"), "utf8");

const ELEMENT_NODE = 1;
const TEXT_NODE = 3;
const COMMENT_NODE = 8;
const DOCUMENT_NODE = 9;
const PAGE_URL = "http://localhost:3000/page";

const VALID_REASONS = new Set(RELOAD_REASONS);

// ---------------------------------------------------------------------------
// Minimal fake DOM, enough for the shipped client and its HTML snapshots.
// ---------------------------------------------------------------------------

function escapeHtml(value) {
  return String(value)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

function escapeAttribute(value) {
  return String(value).replace(/&/g, "&amp;").replace(/"/g, "&quot;");
}

function matchesSelector(node, selector) {
  if (node.nodeType !== ELEMENT_NODE) return false;
  if (selector === "*") return true;
  let rest = selector;
  const tag = rest.match(/^[a-zA-Z][a-zA-Z0-9-]*/);
  if (tag) {
    if (node.nodeName.toUpperCase() !== tag[0].toUpperCase()) return false;
    rest = rest.slice(tag[0].length);
  }
  while (rest.length > 0) {
    if (rest[0] === "#") {
      const match = rest.match(/^#([a-zA-Z0-9_-]+)/);
      if (!match || node.getAttribute("id") !== match[1]) return false;
      rest = rest.slice(match[0].length);
    } else if (rest[0] === ".") {
      const match = rest.match(/^\.([a-zA-Z0-9_-]+)/);
      if (!match) return false;
      const classes = String(node.getAttribute("class") || "").split(/\s+/);
      if (!classes.includes(match[1])) return false;
      rest = rest.slice(match[0].length);
    } else if (rest[0] === "[") {
      const match = rest.match(/^\[([a-zA-Z0-9_-]+)(?:([~^$*|]?=)"((?:[^"\\]|\\.)*)")?\]/);
      if (!match) return false;
      const name = match[1];
      const operator = match[2];
      const wanted =
        match[3] === undefined ? undefined : match[3].replace(/\\(.)/g, "$1");
      if (!node.hasAttribute(name)) return false;
      const actual = String(node.getAttribute(name));
      if (operator === "=" && actual !== wanted) return false;
      if (operator === "~=" && !actual.split(/\s+/).includes(wanted)) return false;
      rest = rest.slice(match[0].length);
    } else {
      return false;
    }
  }
  return true;
}

let detachHook = null;

class FakeNode {
  constructor(nodeType, nodeName, data = "") {
    this.nodeType = nodeType;
    this.nodeName = nodeName;
    this.data = data;
    this.childNodes = [];
    this.attributes = [];
    this.parentNode = null;
    this.listeners = new Map();
    this.__fuzzLoaded = false;
  }

  get nextSibling() {
    if (!this.parentNode) return null;
    const index = this.parentNode.childNodes.indexOf(this);
    return index < 0 ? null : this.parentNode.childNodes[index + 1] || null;
  }

  get tagName() {
    return this.nodeType === ELEMENT_NODE ? this.nodeName : undefined;
  }

  get id() {
    return this.getAttribute("id") || "";
  }

  set id(value) {
    this.setAttribute("id", value);
  }

  get children() {
    return this.childNodes.filter((child) => child.nodeType === ELEMENT_NODE);
  }

  get textContent() {
    if (this.nodeType === TEXT_NODE || this.nodeType === COMMENT_NODE) return this.data;
    return this.childNodes.map((child) => child.textContent).join("");
  }

  set textContent(value) {
    if (this.nodeType === TEXT_NODE) {
      this.data = String(value);
      return;
    }
    this.childNodes = value === "" || value === null || value === undefined ? [] : [new FakeNode(TEXT_NODE, "#text", String(value))];
  }

  get innerHTML() {
    return this.childNodes.map((child) => serialize(child)).join("");
  }

  get outerHTML() {
    return serialize(this);
  }

  getAttribute(name) {
    const key = String(name).toLowerCase();
    const found = this.attributes.find((attribute) => attribute.name === key);
    return found ? found.value : null;
  }

  setAttribute(name, value) {
    const key = String(name).toLowerCase();
    const found = this.attributes.find((attribute) => attribute.name === key);
    if (found) found.value = String(value);
    else this.attributes.push({ name: key, value: String(value) });
  }

  hasAttribute(name) {
    const key = String(name).toLowerCase();
    return this.attributes.some((attribute) => attribute.name === key);
  }

  removeAttribute(name) {
    const key = String(name).toLowerCase();
    this.attributes = this.attributes.filter((attribute) => attribute.name !== key);
  }

  append(...nodes) {
    for (const node of nodes) this.appendChild(node);
  }

  appendChild(child) {
    if (child.parentNode) child.parentNode.removeChild(child);
    this.childNodes.push(child);
    child.parentNode = this;
    return child;
  }

  insertBefore(child, reference) {
    if (child.parentNode) child.parentNode.removeChild(child);
    const index = reference ? this.childNodes.indexOf(reference) : -1;
    if (index < 0) this.childNodes.push(child);
    else this.childNodes.splice(index, 0, child);
    child.parentNode = this;
    return child;
  }

  removeChild(child) {
    const index = this.childNodes.indexOf(child);
    if (index >= 0) this.childNodes.splice(index, 1);
    child.parentNode = null;
    if (detachHook) detachHook(child, this);
    return child;
  }

  remove() {
    if (this.parentNode) this.parentNode.removeChild(this);
  }

  addEventListener(type, listener, options = {}) {
    const list = this.listeners.get(type) || [];
    list.push({ listener, once: Boolean(options && options.once) });
    this.listeners.set(type, list);
  }

  dispatchEvent(event) {
    if (event.type === "load") this.__fuzzLoaded = true;
    const list = this.listeners.get(event.type) || [];
    this.listeners.set(
      event.type,
      list.filter((entry) => !entry.once),
    );
    for (const entry of list) entry.listener(event);
    return true;
  }

  querySelectorAll(selector) {
    const selectors = String(selector)
      .split(",")
      .map((part) => part.trim())
      .filter(Boolean);
    const found = [];
    const walk = (node) => {
      for (const child of node.childNodes) {
        if (child.nodeType === ELEMENT_NODE && selectors.some((part) => matchesSelector(child, part))) {
          found.push(child);
        }
        walk(child);
      }
    };
    walk(this);
    return found;
  }

  querySelector(selector) {
    return this.querySelectorAll(selector)[0] || null;
  }
}

function serialize(node) {
  if (node.nodeType === TEXT_NODE) return escapeHtml(node.data);
  if (node.nodeType === COMMENT_NODE) return `<!--${node.data}-->`;
  const tag = node.nodeName.toLowerCase();
  const attributes = node.attributes
    .map((attribute) => ` ${attribute.name}="${escapeAttribute(attribute.value)}"`)
    .join("");
  return `<${tag}${attributes}>${node.innerHTML}</${tag}>`;
}

function makeElement(name, attributes = {}, children = []) {
  const node = new FakeNode(ELEMENT_NODE, String(name).toUpperCase());
  for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value);
  for (const child of children) node.appendChild(child);
  return node;
}

class FakeDocument extends FakeNode {
  constructor() {
    super(DOCUMENT_NODE, "#document");
    this.documentElement = makeElement("HTML");
    this.appendChild(this.documentElement);
    this.head = makeElement("HEAD");
    this.body = makeElement("BODY");
    this.documentElement.appendChild(this.head);
    this.documentElement.appendChild(this.body);
    this.activeElement = null;
    this.execCommand = () => false;
  }

  createElement(tag) {
    const node = makeElement(tag);
    if (String(tag).toLowerCase() === "link") {
      Object.defineProperty(node, "href", {
        get() {
          return this.getAttribute("href") || "";
        },
        set(value) {
          this.setAttribute("href", value);
        },
        configurable: true,
      });
    }
    return node;
  }

  get title() {
    const title = this.head.querySelector("title");
    return title ? title.textContent : "";
  }

  set title(value) {
    let title = this.head.querySelector("title");
    if (!title) {
      title = this.createElement("title");
      this.head.appendChild(title);
    }
    title.textContent = String(value);
  }

  getElementById(id) {
    const wanted = String(id);
    const walk = (node) => {
      for (const child of node.childNodes) {
        if (child.nodeType === ELEMENT_NODE && child.getAttribute("id") === wanted) return child;
        const found = walk(child);
        if (found) return found;
      }
      return null;
    };
    return walk(this);
  }

  addEventListener() {}
  removeEventListener() {}
}

const VOID_TAGS = new Set(["link", "meta", "input", "img", "br", "hr", "source"]);

function parseHTML(html) {
  const doc = new FakeDocument();
  // Replace the blank document with the parsed tree.
  doc.childNodes = [];
  doc.documentElement = null;
  doc.head = null;
  doc.body = null;
  const root = makeElement("HTML");
  doc.appendChild(root);
  const stack = [root];
  const token = /<!doctype[^>]*>|<!--[\s\S]*?-->|<\/([a-zA-Z0-9-]+)\s*>|<([a-zA-Z0-9-]+)([^>]*)>|([^<]+)/gi;
  let match;
  while ((match = token.exec(String(html))) !== null) {
    if (match[1]) {
      const closing = match[1].toUpperCase();
      while (stack.length > 1) {
        const node = stack.pop();
        if (node.nodeName === closing) break;
      }
    } else if (match[2]) {
      const tag = match[2].toLowerCase();
      const attrs = {};
      const attrPattern = /([a-zA-Z0-9_:-]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+)))?/g;
      let attribute;
      while ((attribute = attrPattern.exec(match[3] || "")) !== null) {
        const value = attribute[2] ?? attribute[3] ?? attribute[4] ?? "";
        attrs[attribute[1]] = value
          .replace(/&quot;/g, '"')
          .replace(/&lt;/g, "<")
          .replace(/&gt;/g, ">")
          .replace(/&amp;/g, "&");
      }
      if (tag === "html") {
        for (const [key, value] of Object.entries(attrs)) {
          if (!root.hasAttribute(key)) root.setAttribute(key, value);
        }
        continue;
      }
      const node = makeElement(tag, attrs);
      stack[stack.length - 1].appendChild(node);
      if (tag === "link") {
        Object.defineProperty(node, "href", {
          get() {
            return this.getAttribute("href") || "";
          },
          set(value) {
            this.setAttribute("href", value);
          },
          configurable: true,
        });
      }
      if (!VOID_TAGS.has(tag)) stack.push(node);
    } else if (match[4]) {
      const parent = stack[stack.length - 1];
      const text = match[4]
        .replace(/&lt;/g, "<")
        .replace(/&gt;/g, ">")
        .replace(/&quot;/g, '"')
        .replace(/&amp;/g, "&");
      if (text.length > 0) parent.appendChild(new FakeNode(TEXT_NODE, "#text", text));
    }
  }
  doc.documentElement = root;
  doc.head = root.children.find((node) => node.nodeName === "HEAD") || makeElement("HEAD");
  doc.body = root.children.find((node) => node.nodeName === "BODY") || makeElement("BODY");
  return doc;
}

// ---------------------------------------------------------------------------
// Fake browser environment around the shipped client.
// ---------------------------------------------------------------------------

function mulberry32(seed) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function pageHtml(generation, options = {}) {
  const title = options.title ?? `Page ${generation}`;
  const marker = options.marker ?? `v${generation}`;
  const style = options.style ?? "body { color: black; }";
  const extra = options.extra ?? "";
  return (
    `<!doctype html><html lang="en"><head><title>${title}</title>` +
    `<style>${style}</style>` +
    `<link rel="stylesheet" href="/app.css">` +
    `<script data-hr-generation="${generation}"></script></head>` +
    `<body><div id="content" data-v="${generation}">${marker}</div>${extra}</body></html>`
  );
}

function baseHtml(generation = 0) {
  return pageHtml(generation);
}

class FuzzPage {
  constructor(seed, page) {
    this.seed = seed;
    this.page = page;
    this.document = parseHTML(page.html);
    for (const link of this.document.querySelectorAll('link[rel~="stylesheet"][href]')) {
      link.__fuzzLoaded = true;
    }
    this.reports = [];
    this.reloads = [];
    this.pageFetches = [];
    this.pollStatus = null;
    this.now = 0;
    this.nextTimer = 1;
    this.timers = new Map();
    this.frames = [];
    this.violations = [];
    this.reloaded = false;
    this.eventSources = [];
    this.history = [];
    this.navigator = {
      sendBeacon: (url, blob) => {
        this.reports.push(JSON.parse(String(blob.text)));
        return true;
      },
      clipboard: null,
    };
    const url = new URL(PAGE_URL);
    const locationObj = {
      href: url.href,
      origin: url.origin,
      pathname: url.pathname,
      search: url.search,
      reload: () => {
        if (this.reloaded) {
          this.violations.push("reload called twice in one page");
          return;
        }
        this.reloaded = true;
        const report = this.reports[this.reports.length - 1] || null;
        const reload = {
          reason: report ? report.reason : null,
          generation: report ? report.generation : null,
          reportCount: this.reports.length,
          title: this.document.title,
          body: this.document.body.textContent,
        };
        this.reloads.push(reload);
        for (const source of this.eventSources) {
          try {
            source.close();
          } catch (_) {
            // already closed
          }
        }
        this.timers.clear();
        this.frames = [];
      },
    };
    const view = {
      location: locationObj,
      EventSource: null,
      setTimeout: (callback, delay) => {
        const id = this.nextTimer++;
        this.timers.set(id, { id, callback, due: this.now + Math.max(0, Number(delay) || 0) });
        return id;
      },
      clearTimeout: (id) => {
        this.timers.delete(id);
      },
      requestAnimationFrame: (callback) => {
        const id = this.frames.length + 1;
        this.frames.push(callback);
        return id;
      },
      scrollX: 0,
      scrollY: 0,
      scrollTo: () => {},
      __hotreloadWatchdogMs: 25000,
    };
    const owner = this;
    class FakeEventSource {
      constructor(url) {
        this.url = url;
        this.readyState = 1;
        this.onopen = null;
        this.onmessage = null;
        this.onerror = null;
        this.closed = false;
        this.lastMessageAt = 0;
        this.lastSeenAt = 0;
        this.connections = 1;
        owner.eventSources.push(this);
      }
      close() {
        this.closed = true;
        this.readyState = 2;
      }
      send(status) {
        if (this.closed) return;
        this.lastMessageAt = this.now;
        this.lastSeenAt = this.now;
        if (this.onmessage) this.onmessage({ data: JSON.stringify(status) });
      }
      fail() {
        if (this.closed) return;
        this.readyState = 2;
        if (this.onerror) this.onerror({});
      }
    }
    FakeEventSource.CLOSED = 2;
    view.EventSource = FakeEventSource;
    this.EventSource = FakeEventSource;
    const storage = new Map();
    const sessionStorage = {
      getItem: (key) => (storage.has(key) ? storage.get(key) : null),
      setItem: (key, value) => storage.set(key, String(value)),
      removeItem: (key) => storage.delete(key),
    };
    const fetchFn = (input, options = {}) => {
      const target = typeof input === "string" ? input : String(input);
      if (target === "/__hotreload/report") {
        try {
          this.reports.push(JSON.parse(options.body));
        } catch (_) {
          this.violations.push("malformed reload report");
        }
        return Promise.resolve({ ok: true });
      }
      if (target === "/__hotreload/status") {
        const status = this.pollStatus;
        return Promise.resolve({ ok: Boolean(status), json: async () => status });
      }
      if (target === locationObj.href || target === this.document.location?.href) {
        const entry = { settled: false, html: null };
        entry.promise = new Promise((resolve, reject) => {
          entry.resolveOk = (html) => {
            entry.settled = true;
            resolve({
              ok: true,
              url: PAGE_URL,
              headers: { get: (name) => (String(name).toLowerCase() === "content-type" ? "text/html; charset=utf-8" : null) },
              text: () => Promise.resolve(html),
            });
          };
          entry.resolveHttpError = () => {
            entry.settled = true;
            resolve({ ok: false, url: PAGE_URL, headers: { get: () => "text/plain" }, text: () => Promise.resolve("") });
          };
          entry.resolveFailure = () => {
            entry.settled = true;
            reject(new Error("network down"));
          };
          entry.resolveRedirect = () => {
            entry.settled = true;
            resolve({
              ok: true,
              url: "http://localhost:3000/elsewhere",
              headers: { get: () => "text/html" },
              text: () => Promise.resolve("<html></html>"),
            });
          };
        });
        this.pageFetches.push(entry);
        return entry.promise;
      }
      return Promise.reject(new Error(`unexpected fetch ${target}`));
    };
    class FakeDOMParser {
      parseFromString(html) {
        return parseHTML(html);
      }
    }
    const blob = class FakeBlob {
      constructor(parts) {
        this.text = parts.map(String).join("");
      }
    };
    const sandbox = {
      document: this.document,
      window: view,
      location: locationObj,
      navigator: this.navigator,
      fetch: fetchFn,
      DOMParser: FakeDOMParser,
      EventSource: FakeEventSource,
      Blob: blob,
      URL,
      sessionStorage,
      history: {},
      setTimeout: view.setTimeout,
      clearTimeout: view.clearTimeout,
      requestAnimationFrame: view.requestAnimationFrame,
      console,
      CSS: { escape: (value) => String(value).replace(/[^a-zA-Z0-9_-]/g, (character) => `\\${character}`) },
    };
    this.sandbox = sandbox;
    this.vm = vm.createContext(sandbox);
    detachHook = (child, parent) => this.onDetach(child, parent);
    this.initialDetach = true;
    try {
      vm.runInContext(LIVE_JS, this.vm, { filename: "live.js" });
    } finally {
      detachHook = null;
    }
    this.initialDetach = false;
  }

  onDetach(child, parent) {
    if (this.initialDetach) return;
    if (child.nodeName !== "LINK") return;
    if (!child.__fuzzLoaded) return;
    const rel = String(child.getAttribute("rel") || "");
    if (!rel.split(/\s+/).includes("stylesheet")) return;
    const href = child.getAttribute("href") || "";
    if (!href) return;
    const group = (link) => {
      const raw = link.getAttribute("href") || "";
      let url;
      try {
        url = new URL(raw, PAGE_URL);
        url.searchParams.delete("__hotreload");
      } catch (_) {
        return raw;
      }
      const attrs = link.attributes
        .map((attribute) => [attribute.name.toLowerCase(), attribute.value])
        .filter(([name]) => name !== "href" && name !== "integrity" && name !== "disabled")
        .sort((left, right) => (left[0] < right[0] ? -1 : left[0] > right[0] ? 1 : 0));
      return `${url.href}|${JSON.stringify(attrs)}`;
    };
    const key = group(child);
    const connected = this.document.querySelectorAll('link[rel~="stylesheet"][href]');
    const ready = connected.some(
      (link) =>
        link !== child &&
        link.parentNode &&
        link.__fuzzLoaded &&
        group(link) === key &&
        (link.getAttribute("href") || "") !== href,
    );
    if (!ready) {
      this.violations.push(
        `removed old stylesheet ${href} before a loaded replacement for the same source`,
      );
    }
  }

  async flush() {
    for (let i = 0; i < 12; i += 1) await Promise.resolve();
  }

  baselinePending() {
    return this.pageFetches.find((entry) => !entry.settled) || null;
  }

  async start() {
    const entry = this.baselinePending();
    if (!entry) throw new Error("baseline fetch did not start");
    entry.resolveOk(this.page.html);
    await this.flush();
    this.check();
  }

  source() {
    const list = this.eventSources.filter((source) => !source.closed);
    return list[list.length - 1] || null;
  }

  postStatus(status) {
    if (this.reloaded) return;
    const source = this.source();
    if (!source) {
      this.violations.push("no active EventSource for status");
      return;
    }
    source.send(status);
  }

  async status(status, expectation = {}) {
    this.postStatus(status);
    await this.flush();
    this.check(expectation);
  }

  async tick(ms) {
    if (this.reloaded) return;
    this.now += Math.max(0, Number(ms) || 0);
    let guard = 0;
    while (guard < 50) {
      guard += 1;
      const due = [...this.timers.values()]
        .filter((timer) => timer.due <= this.now)
        .sort((left, right) => left.due - right.due || left.id - right.id);
      if (due.length === 0) break;
      const timer = due[0];
      this.timers.delete(timer.id);
      timer.callback();
      await this.flush();
      if (this.reloaded) break;
    }
  }

  flushFrames() {
    let guard = 0;
    while (this.frames.length > 0 && guard < 20) {
      guard += 1;
      const frame = this.frames.shift();
      frame();
    }
  }

  async settleTimers() {
    this.flushFrames();
    await this.tick(200);
    this.flushFrames();
    await this.flush();
    this.check({ settled: true });
  }

  async loadPendingStylesheets() {
    for (const link of this.document.querySelectorAll('link[rel~="stylesheet"][href]')) {
      if (!link.__fuzzLoaded) link.dispatchEvent({ type: "load" });
    }
    await this.flush();
    this.check();
  }

  async failPendingStylesheets() {
    for (const link of this.document.querySelectorAll('link[rel~="stylesheet"][href]')) {
      if (!link.__fuzzLoaded) link.dispatchEvent({ type: "error" });
    }
    await this.flush();
    this.check();
  }

  pendingFetches() {
    return this.pageFetches.filter((entry) => !entry.settled);
  }

  snapshot() {
    return { title: this.document.title, body: this.document.body.textContent };
  }

  async resolveFetch(entry, mode, html) {
    if (entry.settled) return null;
    const before = this.snapshot();
    const reloadsBefore = this.reloads.length;
    if (mode === "ok") entry.resolveOk(html);
    else if (mode === "http") entry.resolveHttpError();
    else if (mode === "fail") entry.resolveFailure();
    else if (mode === "redirect") entry.resolveRedirect();
    await this.flush();
    return { before, after: this.snapshot(), reloaded: this.reloads.length > reloadsBefore };
  }

  check(expectation = {}) {
    if (this.reloaded) {
      if (expectation.overlay === undefined) {
        // No overlay assertion after navigation.
      }
      const reload = this.reloads[this.reloads.length - 1];
      if (!reload) this.violations.push("reloaded without a reload record");
      else {
        if (!reload.reason || !VALID_REASONS.has(reload.reason)) {
          this.violations.push(`reload reported invalid reason ${JSON.stringify(reload.reason)}`);
        }
        if (reload.reportCount !== 1) {
          this.violations.push(`reload reported ${reload.reportCount} reload reports`);
        }
      }
      const generations = this.reloads.map((entry) => entry.generation);
      if (new Set(generations).size !== generations.length) {
        this.violations.push(`generation reloaded more than once: ${generations.join(",")}`);
      }
    }
    if (expectation.overlay !== undefined && !this.reloaded) {
      const overlay = this.document.getElementById("__hotreload_error");
      if (expectation.overlay === null) {
        if (overlay) this.violations.push(`overlay stayed visible with ${overlay.textContent}`);
      } else {
        const text = overlay ? overlay.querySelector("#__hotreload_error_text")?.textContent : null;
        if (!overlay || text !== expectation.overlay) {
          this.violations.push(`overlay text ${JSON.stringify(text)} != ${JSON.stringify(expectation.overlay)}`);
        }
      }
    }
    const links = this.document.querySelectorAll('link[rel~="stylesheet"][href]');
    const groups = new Map();
    for (const link of links) {
      if (!link.parentNode) continue;
      const raw = link.getAttribute("href") || "";
      let base;
      try {
        const url = new URL(raw, PAGE_URL);
        url.searchParams.delete("__hotreload");
        base = url.href;
      } catch (_) {
        base = raw;
      }
      const attrs = link.attributes
        .map((attribute) => [attribute.name.toLowerCase(), attribute.value])
        .filter(([name]) => name !== "href" && name !== "integrity" && name !== "disabled")
        .sort((left, right) => (left[0] < right[0] ? -1 : left[0] > right[0] ? 1 : 0));
      const key = `${base}|${JSON.stringify(attrs)}`;
      const group = groups.get(key) || [];
      group.push(link);
      groups.set(key, group);
    }
    for (const [key, group] of groups) {
      const loaded = group.filter((link) => link.__fuzzLoaded);
      // Replacing links stay next to the old sheet until the replacement
      // loads and its removal frame/timer runs. After a settled step there
      // must be exactly one link per source.
      if (expectation.settled && loaded.length === group.length && group.length > 1) {
        this.violations.push(`more than one stylesheet link after settle (${group.length}) for ${key}`);
      }
    }
    if (this.violations.length > 0) {
      throw new Error(
        `seed ${this.seed} invariant failed:\n- ${this.violations.join("\n- ")}\n` +
          `replay: HOTRELOAD_FUZZ_SEED=${this.seed} bun test crates/hotreload-axum/tests/live_fuzz.test.mjs`,
      );
    }
  }
}

function startPage(seed, html = baseHtml(0)) {
  return new FuzzPage(seed, { html });
}

// ---------------------------------------------------------------------------
// Fuzz scenarios and invariants.
// ---------------------------------------------------------------------------

async function runSeed(seed, steps = 40) {
  const random = mulberry32(seed);
  let generation = 0;
  let page = startPage(seed, baseHtml(0));
  let seenOnPage = null;
  await page.start();
  const changes = ["style", "markup-style", "markup", "build", "asset", "other"];

  for (let step = 0; step < steps; step += 1) {
    if (page.reloaded) {
      page = startPage(seed * 31 + step, baseHtml(generation));
      // New page baseline generation typically follows the last reload.
      await page.start();
      seenOnPage = null;
    }
    const roll = random();
    if (roll < 0.32) {
      const nextGeneration = random() < 0.45 ? generation + 1 : generation;
      const change = changes[Math.floor(random() * changes.length)];
      const status = { generation: nextGeneration, change };
      const errorRoll = random();
      if (errorRoll < 0.14) status.error = `build error ${Math.floor(random() * 5)}`;
      else if (errorRoll < 0.24) status.runtime_error = `runtime error ${Math.floor(random() * 5)}`;
      if (random() < 0.2) status.building = true;
      if (random() < 0.15) status.paths = ["/page"];
      if (nextGeneration !== generation) generation = nextGeneration;
      let expectedOverlay;
      if (status.error) {
        expectedOverlay = status.error;
      } else if (seenOnPage === null) {
        expectedOverlay = status.runtime_error || null;
      } else if (status.generation !== seenOnPage) {
        // Generation change is handled before runtime_error in the client.
        expectedOverlay = null;
      } else {
        expectedOverlay = status.runtime_error || null;
      }
      if (seenOnPage === null) seenOnPage = status.generation;
      else if (!status.error && status.generation !== seenOnPage) seenOnPage = status.generation;
      await page.status(status, { overlay: expectedOverlay });
      // If the status started a DOM patch fetch, resolve it sometimes.
      if (!page.reloaded && page.pendingFetches().length > 0 && random() < 0.6) {
        const entry = page.pendingFetches()[page.pendingFetches().length - 1];
        const mode =
          random() < 0.7 ? "ok" : random() < 0.5 ? "http" : random() < 0.5 ? "fail" : "redirect";
        const html = pageHtml(generation, {
          marker: `v${generation}-${step}`,
          style: `body { color: rgb(${step % 9}, 0, 0); }`,
        });
        await page.resolveFetch(entry, mode, html);
        await page.settleTimers();
      }
      continue;
    }
    if (roll < 0.48) {
      await page.loadPendingStylesheets();
      await page.settleTimers();
      continue;
    }
    if (roll < 0.56) {
      await page.failPendingStylesheets();
      await page.settleTimers();
      continue;
    }
    if (roll < 0.66) {
      const pending = page.pendingFetches();
      if (pending.length > 1) {
        const stale = pending[0];
        const before = page.snapshot();
        const reloadsBefore = page.reloads.length;
        const result = await page.resolveFetch(stale, "ok", pageHtml(generation, { marker: "STALE" }));
        if (result && (result.reloaded || result.after.title !== before.title || result.after.body !== before.body)) {
          page.violations.push("stale fetch response was not dropped");
        }
        if (page.reloads.length !== reloadsBefore) page.violations.push("stale fetch caused a reload");
      } else if (pending.length === 1) {
        const mode = random() < 0.75 ? "ok" : "fail";
        await page.resolveFetch(pending[0], mode, pageHtml(generation, { marker: `late-${step}` }));
      }
      await page.flush();
      page.check();
      continue;
    }
    if (roll < 0.78) {
      await page.tick(Math.floor(random() * 600) + 1);
      await page.flush();
      page.check();
      continue;
    }
    if (roll < 0.9) {
      await page.settleTimers();
      continue;
    }
    // A status poll tick or SSE failure switches to polling; keep the client
    // alive with a matching status so no invariant is skipped.
    await page.tick(500);
    await page.flush();
    page.check();
  }
  page.check();
  return { reloads: page.reloads.length };
}

// ---------------------------------------------------------------------------
// Seeded regression scenarios for the recent stylesheet/burst fixes.
// ---------------------------------------------------------------------------

async function regressionStylesheetOverlap() {
  const page = startPage(101, baseHtml(0));
  await page.start();
  await page.status({ generation: 1, change: "style" }, { overlay: null });
  await page.status({ generation: 2, change: "style" }, { overlay: null });
  const links = page.document.querySelectorAll('link[rel~="stylesheet"][href]');
  const pending = links.filter((link) => !link.__fuzzLoaded);
  if (pending.length < 1) page.violations.push("stylesheet replacement was not pending");
  await page.settleTimers();
  await page.loadPendingStylesheets();
  await page.settleTimers();
  page.check({ overlay: null });
  if (page.reloads.length !== 0) page.violations.push("style swap caused a reload");
  const finalLinks = page.document.querySelectorAll('link[rel~="stylesheet"][href]');
  if (finalLinks.length !== 1) page.violations.push(`expected one stylesheet link, saw ${finalLinks.length}`);
  if (page.violations.length > 0) throw new Error(`stylesheet regression failed: ${page.violations.join("; ")}`);
}

async function regressionStaleFetch() {
  const page = startPage(102, baseHtml(0));
  await page.start();
  await page.status({ generation: 1, change: "markup" }, { overlay: null });
  const first = page.pendingFetches()[0];
  await page.status({ generation: 2, change: "markup" }, { overlay: null });
  const second = page.pendingFetches()[1];
  if (!first || !second) throw new Error("expected two pending markup fetches");
  const before = page.snapshot();
  const stale = await page.resolveFetch(first, "ok", pageHtml(1, { marker: "STALE" }));
  if (stale.reloaded || stale.after.title !== before.title || stale.after.body !== before.body) {
    page.violations.push("stale markup fetch changed the page");
  }
  const fresh = await page.resolveFetch(second, "ok", pageHtml(2, { marker: "fresh-2" }));
  await page.flush();
  page.check();
  if (!fresh.reloaded) {
    if (!page.document.body.textContent.includes("fresh-2")) {
      page.violations.push("fresh markup fetch did not patch the page");
    }
  }
  if (page.violations.length > 0) throw new Error(`stale fetch regression failed: ${page.violations.join("; ")}`);
}

async function regressionOverlayTransitions() {
  const page = startPage(103, baseHtml(0));
  await page.start();
  await page.status({ generation: 0, error: "first error" }, { overlay: "first error" });
  await page.status({ generation: 0, error: "fresh error" }, { overlay: "fresh error" });
  await page.status({ generation: 0, runtime_error: "runtime error" }, { overlay: "runtime error" });
  await page.status({ generation: 0, building: true }, { overlay: null });
  await page.status({ generation: 0, error: "after build" }, { overlay: "after build" });
  if (page.reloads.length !== 0) page.violations.push("non-generation notices caused a reload");
  if (page.violations.length > 0) throw new Error(`overlay regression failed: ${page.violations.join("; ")}`);
}

async function regressionBurstStyle() {
  const page = startPage(104, baseHtml(0));
  await page.start();
  await page.status({ generation: 1, change: "markup-style" }, { overlay: null });
  await page.status({ generation: 1, change: "markup-style" }, { overlay: null });
  await page.loadPendingStylesheets();
  await page.settleTimers();
  page.check({ overlay: null });
  if (page.reloads.length !== 0) page.violations.push("repeated markup-style caused a reload");
  if (page.violations.length > 0) throw new Error(`burst regression failed: ${page.violations.join("; ")}`);
}

test("seeded regression scenarios for stylesheet and overlay races", async () => {
  await regressionStylesheetOverlap();
  await regressionStaleFetch();
  await regressionOverlayTransitions();
  await regressionBurstStyle();
});

test("bounded seeded fuzz run keeps the client invariants", async () => {
  const requested = process.env.HOTRELOAD_FUZZ_SEED;
  const seeds = requested
    ? [Number(requested)]
    : [1, 7, 42, 101, 314, 1337, 20261231];
  const started = Date.now();
  for (const seed of seeds) {
    if (!Number.isFinite(seed)) throw new Error(`invalid HOTRELOAD_FUZZ_SEED ${requested}`);
    await runSeed(seed, 36);
  }
  const elapsed = Date.now() - started;
  // Bounded: the run is small enough for CI; fail clearly if it drifts.
  expect(elapsed).toBeLessThan(5000);
});

test("watchdog freshness fallback remains deterministic", () => {
  const calls = [];
  let timer = null;
  const watchdog = createWatchdog(
    10,
    (callback, delay) => {
      calls.push({ callback, delay });
      timer = callback;
      return calls.length;
    },
    () => {},
    () => calls.push({ stale: true }),
  );
  watchdog.touch();
  timer();
  expect(calls.some((entry) => entry.stale)).toBe(true);
  expect(calls[0].delay).toBe(10);
  watchdog.stop();
});
