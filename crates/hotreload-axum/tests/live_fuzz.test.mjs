// Seeded state-machine fuzzer for the shipped browser client. It runs the
// real live.js browser branch in a Node/Bun VM with a small fake DOM, sockets,
// timers and fetch. After every event it compares the real client state with
// the transition table exported by live.js and checks the safety invariants.

import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import vm from "node:vm";

const require = createRequire(import.meta.url);
const {
  LIVE_STATES,
  LIVE_EVENTS,
  LIVE_TRANSITIONS,
  nextLiveState,
  RELOAD_REASONS,
} = require("../src/live.js");
const CLIENT_SOURCE = readFileSync(new URL("../src/live.js", import.meta.url), "utf8");

const ELEMENT_NODE = 1;
const TEXT_NODE = 3;
const COMMENT_NODE = 8;
const DOCUMENT_FRAGMENT_NODE = 11;
const WATCHDOG_MS = 25000;
const POLL_MS = 500;
const STYLE_CLEANUP_MS = 120;
const DOM_NODE_CAP = 64;
const DRAFT_TEXT = "unsent draft";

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

class FakeNode {
  constructor(nodeType, nodeName, data = "") {
    this.nodeType = nodeType;
    this.nodeName = nodeName;
    this.data = data;
    this.childNodes = [];
    this.attributes = [];
    this.parentNode = null;
    this.listeners = new Map();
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
    this.childNodes = value === "" || value === null || value === undefined ? [] : [text(String(value))];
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
    if (found) {
      found.value = String(value);
    } else {
      this.attributes.push({ name: key, value: String(value) });
    }
  }

  hasAttribute(name) {
    const key = String(name).toLowerCase();
    return this.attributes.some((attribute) => attribute.name === key);
  }

  removeAttribute(name) {
    const key = String(name).toLowerCase();
    this.attributes = this.attributes.filter((attribute) => attribute.name !== key);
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
    return child;
  }

  remove() {
    if (this.parentNode) this.parentNode.removeChild(this);
  }

  append(...children) {
    for (const child of children) this.appendChild(child);
  }

  cloneNode(deep = false) {
    const copy = new FakeNode(this.nodeType, this.nodeName, this.data);
    copy.attributes = this.attributes.map((attribute) => ({ ...attribute }));
    if (this.type !== undefined) copy.type = this.type;
    if (deep) {
      for (const child of this.childNodes) copy.appendChild(child.cloneNode(true));
      if (this.content) copy.content = this.content.cloneNode(true);
    }
    return copy;
  }

  addEventListener(type, listener, options = {}) {
    const list = this.listeners.get(type) || [];
    list.push({ listener, once: Boolean(options && options.once) });
    this.listeners.set(type, list);
  }

  dispatchEvent(event) {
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
  if (node.nodeType === DOCUMENT_FRAGMENT_NODE) return node.innerHTML;
  const tag = node.nodeName.toLowerCase();
  const attributes = node.attributes
    .map((attribute) => ` ${attribute.name}="${escapeAttribute(attribute.value)}"`)
    .join("");
  return `<${tag}${attributes}>${node.innerHTML}</${tag}>`;
}

function text(data) {
  return new FakeNode(TEXT_NODE, "#text", data);
}

function element(nodeName, attributes = {}, children = []) {
  const node = new FakeNode(ELEMENT_NODE, nodeName.toUpperCase());
  for (const [name, value] of Object.entries(attributes)) {
    node.setAttribute(name, value);
  }
  if (node.nodeName === "INPUT") {
    node.type = String(attributes.type || "text").toLowerCase();
  }
  for (const child of children) {
    if (typeof child === "string") node.appendChild(text(child));
    else node.appendChild(child);
  }
  return node;
}

function fragment(children) {
  const node = new FakeNode(DOCUMENT_FRAGMENT_NODE, "#document-fragment");
  for (const child of children) node.appendChild(child);
  return node;
}

class FakeDocument {
  constructor(root) {
    this.documentElement = root;
    this.head = root.children.find((node) => node.nodeName === "HEAD") || null;
    this.body = root.children.find((node) => node.nodeName === "BODY") || null;
    this.listeners = new Map();
    this.activeElement = null;
  }

  createElement(tag) {
    return element(tag);
  }

  createTextNode(data) {
    return text(data);
  }

  querySelector(selector) {
    return this.documentElement.querySelector(selector);
  }

  querySelectorAll(selector) {
    return this.documentElement.querySelectorAll(selector);
  }

  getElementById(id) {
    return this.querySelector(`#${id}`);
  }

  get title() {
    const node = this.querySelector("title");
    return node ? node.textContent : "";
  }

  set title(value) {
    const node = this.querySelector("title");
    if (node) node.textContent = String(value);
  }

  addEventListener(type, listener, options = {}) {
    const list = this.listeners.get(type) || [];
    list.push({ listener, once: Boolean(options && options.once) });
    this.listeners.set(type, list);
  }

  dispatchEvent(event) {
    const list = this.listeners.get(event.type) || [];
    for (const entry of list) entry.listener(event);
    return true;
  }
}

function countNodes(node) {
  let total = 1;
  for (const child of node.childNodes || []) total += countNodes(child);
  if (node.content) total += countNodes(node.content);
  return total;
}

function makeSpec(generation) {
  return {
    generation,
    title: `Fuzz doc ${generation}`,
    copy: `Revision ${generation}`,
    count: generation % 3,
  };
}

function htmlForSpec(spec) {
  return `<!doctype html><!--hr-fuzz:${JSON.stringify(spec)}--><html data-generation="${spec.generation}"><head><title>${spec.title}</title><link rel="stylesheet" href="/app.css"><style>p{color:red}</style><script data-hr-generation="${spec.generation}">/*stamp*/</script></head><body><h1 id="heading">${spec.copy}</h1><input id="draft" name="draft" value="initial"><ul id="list"><li data-key="a">item a</li><li data-key="b">item b ${spec.count}</li></ul><p class="note">revision ${spec.generation}</p></body></html>`;
}

function fixtureRoot(spec) {
  const root = element("HTML", { "data-generation": String(spec.generation) });
  const headNode = element("HEAD", {}, [
    element("TITLE", {}, [text(spec.title)]),
    element("LINK", { rel: "stylesheet", href: "/app.css" }),
    element("STYLE", {}, [text("p{color:red}")]),
    element("SCRIPT", { "data-hr-generation": String(spec.generation) }, [text("/*stamp*/")]),
  ]);
  const bodyNode = element("BODY", {}, [
    element("H1", { id: "heading" }, [text(spec.copy)]),
    element("INPUT", { id: "draft", name: "draft", value: "initial" }),
    element("UL", { id: "list" }, [
      element("LI", { "data-key": "a" }, [text("item a")]),
      element("LI", { "data-key": "b" }, [text(`item b ${spec.count}`)]),
    ]),
    element("P", { class: "note" }, [text(`revision ${spec.generation}`)]),
  ]);
  root.appendChild(headNode);
  root.appendChild(bodyNode);
  return root;
}

function fixtureDocument(spec) {
  return new FakeDocument(fixtureRoot(spec));
}

function createHarness() {
  const harness = {
    sockets: [],
    timers: [],
    frames: [],
    nextTimerId: 1,
    progress: [],
    windowListeners: new Map(),
    htmlByString: new Map(),
    specByGeneration: new Map(),
    pendingFetches: [],
    requestedSpec: null,
    pageFetchCount: 0,
    reportBodies: [],
    reloadCalls: 0,
    generationCounter: 0,
    liveDocument: null,
    draftNode: null,
  };
  const pageUrl = new URL("http://localhost:3000/page");
  const locationObj = {
    href: pageUrl.href,
    origin: pageUrl.origin,
    pathname: pageUrl.pathname,
    search: pageUrl.search,
    reload() {
      harness.reloadCalls += 1;
    },
  };
  harness.location = locationObj;

  function registerGeneration(generation) {
    if (harness.specByGeneration.has(generation)) return harness.specByGeneration.get(generation);
    const spec = makeSpec(generation);
    const html = htmlForSpec(spec);
    const record = { spec, html };
    harness.specByGeneration.set(generation, record);
    harness.htmlByString.set(html, record);
    return record;
  }
  harness.registerGeneration = registerGeneration;

  function addTimer(fn, delay) {
    const timer = {
      id: harness.nextTimerId++,
      fn,
      delay: Number(delay) || 0,
      cleared: false,
      fired: false,
    };
    harness.timers.push(timer);
    return timer.id;
  }
  function clearTimer(id) {
    const timer = harness.timers.find((entry) => entry.id === id);
    if (timer) timer.cleared = true;
  }
  function runTimer(timer) {
    if (!timer || timer.cleared || timer.fired) return;
    timer.fired = true;
    timer.fn();
  }
  function findTimer(delay) {
    for (let index = harness.timers.length - 1; index >= 0; index -= 1) {
      const timer = harness.timers[index];
      if (timer.delay === delay && !timer.cleared && !timer.fired) return timer;
    }
    return null;
  }
  harness.findTimer = findTimer;
  harness.runTimer = runTimer;

  function runFrames() {
    for (let pass = 0; pass < 4; pass += 1) {
      const batch = harness.frames.splice(0);
      if (batch.length === 0) break;
      for (const fn of batch) fn(0);
    }
  }
  harness.runFrames = runFrames;

  function makeDeferred(kind, extra = {}, signal = null) {
    let resolveRaw;
    let rejectRaw;
    const promise = new Promise((resolve, reject) => {
      resolveRaw = resolve;
      rejectRaw = reject;
    });
    const entry = {
      kind,
      done: false,
      ...extra,
      resolve(value) {
        if (this.done) return;
        this.done = true;
        resolveRaw(value);
      },
      reject(error) {
        if (this.done) return;
        this.done = true;
        rejectRaw(error);
      },
    };
    if (signal) {
      if (signal.aborted) entry.reject({ name: "AbortError", message: "aborted" });
      else signal.addEventListener("abort", () => entry.reject({ name: "AbortError", message: "aborted" }), { once: true });
    }
    harness.pendingFetches.push(entry);
    return { promise, entry };
  }
  harness.makeDeferred = makeDeferred;

  harness.pageResponse = function pageResponse(html) {
    return {
      ok: true,
      status: 200,
      url: pageUrl.href,
      headers: {
        get(name) {
          return String(name).toLowerCase() === "content-type" ? "text/html; charset=utf-8" : null;
        },
      },
      text: () => Promise.resolve(html),
    };
  };
  harness.jsonResponse = function jsonResponse(value) {
    return {
      ok: true,
      status: 200,
      json: () => Promise.resolve(value),
      text: () => Promise.resolve(JSON.stringify(value)),
    };
  };
  harness.fetch = function fetch(url, options = {}) {
    const target = String(url);
    const method = String(options.method || "GET").toUpperCase();
    if (target.includes("/__hotreload/report")) {
      try {
        harness.reportBodies.push(JSON.parse(String(options.body || "{}")));
      } catch (_) {
        harness.reportBodies.push(String(options.body || ""));
      }
      return Promise.resolve({ ok: true, status: 200 });
    }
    if (target === "/__hotreload/trace" || target.startsWith("/__hotreload/trace?")) {
      const body =
        harness.traceBody ??
        JSON.stringify({ schema: 1, capacity: 64, next_counter: 0, events: [] });
      return Promise.resolve({
        ok: true,
        status: 200,
        text: () => Promise.resolve(body),
      });
    }
    if (target === "/__hotreload/status") {
      const { promise } = makeDeferred("poll", {}, options.signal || null);
      return promise;
    }
    const record = harness.requestedSpec || registerGeneration(0);
    const kind = harness.pageFetchCount === 0 ? "baseline" : "reload";
    harness.pageFetchCount += 1;
    const { promise } = makeDeferred(kind, { record }, options.signal || null);
    return promise;
  };

  harness.resolvePageFetch = function resolvePageFetch(entry) {
    entry.resolve(harness.pageResponse(entry.record.html));
  };
  harness.pendingReloadFetch = function pendingReloadFetch() {
    for (let index = harness.pendingFetches.length - 1; index >= 0; index -= 1) {
      const entry = harness.pendingFetches[index];
      if (entry.kind === "reload" && !entry.done) return entry;
    }
    return null;
  };
  harness.pendingPollFetch = function pendingPollFetch() {
    for (let index = harness.pendingFetches.length - 1; index >= 0; index -= 1) {
      const entry = harness.pendingFetches[index];
      if (entry.kind === "poll" && !entry.done) return entry;
    }
    return null;
  };
  harness.activeSocket = function activeSocket() {
    return harness.sockets.find((socket) => !socket.closed) || null;
  };
  harness.closedSocket = function closedSocket() {
    for (let index = harness.sockets.length - 1; index >= 0; index -= 1) {
      if (harness.sockets[index].closed) return harness.sockets[index];
    }
    return null;
  };

  harness.parseHtml = function parseHtml(html) {
    const record = harness.htmlByString.get(html);
    if (!record) throw new Error("unknown fuzz HTML");
    return fixtureDocument(record.spec);
  };

  const initialRecord = registerGeneration(0);
  harness.requestedSpec = initialRecord;
  const fakeDocument = fixtureDocument(initialRecord.spec);
  harness.liveDocument = fakeDocument;
  const draftNode = fakeDocument.getElementById("draft");
  draftNode.value = DRAFT_TEXT;
  harness.draftNode = draftNode;

  class FakeEventSource {
    constructor(url) {
      this.url = url;
      this.readyState = 0;
      this.closed = false;
      this.onopen = null;
      this.onmessage = null;
      this.onerror = null;
      harness.sockets.push(this);
    }

    close() {
      this.readyState = 2;
      this.closed = true;
    }
  }
  FakeEventSource.CLOSED = 2;
  harness.EventSource = FakeEventSource;

  class FakeCustomEvent {
    constructor(type, init = {}) {
      this.type = type;
      this.detail = init.detail;
    }
  }

  const sessionValues = new Map();
  const sessionStorage = {
    getItem(key) {
      return sessionValues.has(key) ? sessionValues.get(key) : null;
    },
    setItem(key, value) {
      sessionValues.set(key, String(value));
    },
    removeItem(key) {
      sessionValues.delete(key);
    },
  };

  const windowObj = {
    location: locationObj,
    document: fakeDocument,
    EventSource: FakeEventSource,
    setTimeout: (fn, delay) => addTimer(fn, delay),
    clearTimeout: (id) => clearTimer(id),
    requestAnimationFrame: (fn) => {
      harness.frames.push(fn);
      return harness.frames.length;
    },
    cancelAnimationFrame: () => {},
    addEventListener(type, listener) {
      const list = harness.windowListeners.get(type) || [];
      list.push(listener);
      harness.windowListeners.set(type, list);
    },
    dispatchEvent(event) {
      if (event && event.detail) harness.progress.push(event.detail);
      const list = harness.windowListeners.get(event.type) || [];
      for (const listener of list) listener(event);
      return true;
    },
    scrollX: 0,
    scrollY: 0,
    pageYOffset: 0,
    scrollTo() {},
    history: { scrollRestoration: "auto" },
  };
  harness.window = windowObj;

  const context = vm.createContext({
    window: windowObj,
    document: fakeDocument,
    location: locationObj,
    sessionStorage,
    navigator: { sendBeacon: () => false, clipboard: null },
    fetch: harness.fetch,
    DOMParser: class FakeDOMParser {
      parseFromString(html) {
        return harness.parseHtml(html);
      }
    },
    EventSource: FakeEventSource,
    CustomEvent: FakeCustomEvent,
    AbortController: globalThis.AbortController,
    URL: globalThis.URL,
    Blob: globalThis.Blob,
    requestAnimationFrame: windowObj.requestAnimationFrame,
    cancelAnimationFrame: windowObj.cancelAnimationFrame,
    setTimeout: windowObj.setTimeout,
    clearTimeout: windowObj.clearTimeout,
    history: windowObj.history,
    CSS: { escape: (value) => String(value) },
    console,
  });
  harness.context = context;
  vm.runInContext(CLIENT_SOURCE, context, { filename: "live.js" });
  return harness;
}

function snapshot(harness) {
  return harness.window.__hotreloadClientState();
}

async function settle(ticks = 30) {
  for (let index = 0; index < ticks; index += 1) await Promise.resolve();
}

function mulberry32(seed) {
  let state = seed >>> 0;
  return function random() {
    state = (state + 0x6d2b79f5) >>> 0;
    let value = state;
    value = Math.imul(value ^ (value >>> 15), value | 1);
    value ^= value + Math.imul(value ^ (value >>> 7), value | 61);
    return ((value ^ (value >>> 14)) >>> 0) / 4294967296;
  };
}

function pick(list, rng) {
  return list[Math.floor(rng() * list.length)];
}

function nextGeneration(harness, current) {
  const seen = typeof current.seen === "number" ? current.seen : 0;
  const baseline = typeof current.baseline === "number" ? current.baseline : 0;
  harness.generationCounter = Math.max(harness.generationCounter, seen, baseline) + 1;
  return harness.generationCounter;
}

function statusPayload(current, kind) {
  const generation = typeof current.seen === "number" ? current.seen : (current.documentGeneration ?? 0);
  if (kind === "error") return { generation, error: "fuzz build error" };
  if (kind === "runtime") return { generation, runtime_error: "fuzz runtime error" };
  if (kind === "building") return { generation, building: true, last_build_ms: 12 };
  return { generation, building: false };
}

function applicableEvents(harness, current) {
  const active = harness.activeSocket();
  const closed = harness.closedSocket();
  const pollPending = Boolean(harness.pendingPollFetch());
  const pollTimer = Boolean(harness.findTimer(POLL_MS));
  const events = ["complete", "cancel", "style-load"];
  if (active) {
    events.push("open", "status", "change", "style-change", "drop");
    if (typeof current.seen === "number" && current.seen > 0) events.push("stale-change");
  }
  if (closed) events.push("late-open", "late-change");
  if (pollPending) events.push("poll-status", "poll-change");
  if (pollTimer) events.push("poll-timer");
  return events;
}

function chooseEvent(harness, current, rng) {
  const types = applicableEvents(harness, current);
  const type = pick(types, rng);
  if (type === "status") {
    const kind = pick(["normal", "error", "runtime", "building"], rng);
    return { type, payload: statusPayload(current, kind) };
  }
  if (type === "change") {
    const generation = nextGeneration(harness, current);
    const change = rng() < 0.35 ? "markup-style" : "markup";
    return { type, generation, change };
  }
  if (type === "style-change") {
    return { type, generation: nextGeneration(harness, current) };
  }
  if (type === "stale-change") {
    const generation = Math.floor(rng() * current.seen);
    return { type, generation, change: "markup" };
  }
  if (type === "drop") {
    return { type, mechanism: rng() < 0.5 ? "error" : "watchdog" };
  }
  if (type === "late-change") {
    return { type, generation: nextGeneration(harness, current), change: "markup" };
  }
  if (type === "poll-status") {
    const kind = pick(["normal", "error", "runtime", "building"], rng);
    return { type, payload: statusPayload(current, kind) };
  }
  if (type === "poll-change") {
    const generation = nextGeneration(harness, current);
    const change = rng() < 0.35 ? "markup-style" : "markup";
    return { type, generation, change };
  }
  return { type };
}

function eventLabel(event) {
  if (event.generation !== undefined) return `${event.type}:${event.generation}`;
  if (event.mechanism) return `${event.type}:${event.mechanism}`;
  if (event.payload) return `${event.type}:${event.payload.error ? "error" : event.payload.runtime_error ? "runtime" : event.payload.building ? "building" : "normal"}`;
  return event.type;
}

function sendOn(socket, payload) {
  if (!socket || !socket.onmessage) return;
  socket.onmessage({ data: JSON.stringify(payload) });
}

function openOn(socket) {
  if (!socket) return;
  if (!socket.closed) socket.readyState = 1;
  if (socket.onopen) socket.onopen();
}

async function fireEvent(harness, event) {
  if (event.type === "open") {
    openOn(harness.activeSocket());
    return;
  }
  if (event.type === "late-open") {
    openOn(harness.closedSocket());
    return;
  }
  if (event.type === "status") {
    sendOn(harness.activeSocket(), event.payload);
    return;
  }
  if (event.type === "change" || event.type === "stale-change") {
    const record = harness.registerGeneration(event.generation);
    harness.requestedSpec = record;
    sendOn(harness.activeSocket(), {
      generation: event.generation,
      change: event.change,
    });
    return;
  }
  if (event.type === "late-change") {
    const record = harness.registerGeneration(event.generation);
    harness.requestedSpec = record;
    sendOn(harness.closedSocket(), {
      generation: event.generation,
      change: event.change,
    });
    return;
  }
  if (event.type === "style-change") {
    harness.registerGeneration(event.generation);
    sendOn(harness.activeSocket(), {
      generation: event.generation,
      change: "style",
    });
    return;
  }
  if (event.type === "drop") {
    const socket = harness.activeSocket();
    if (!socket) return;
    if (event.mechanism === "watchdog") {
      const timer = harness.findTimer(WATCHDOG_MS);
      if (timer) harness.runTimer(timer);
      return;
    }
    socket.readyState = 2;
    if (socket.onerror) socket.onerror();
    return;
  }
  if (event.type === "poll-timer") {
    harness.runTimer(harness.findTimer(POLL_MS));
    return;
  }
  if (event.type === "poll-status" || event.type === "poll-change") {
    const entry = harness.pendingPollFetch();
    if (!entry) return;
    if (event.type === "poll-status") {
      entry.resolve(harness.jsonResponse(event.payload));
      await settle(20);
      return;
    }
    const record = harness.registerGeneration(event.generation);
    harness.requestedSpec = record;
    entry.resolve(
      harness.jsonResponse({
        generation: event.generation,
        change: event.change,
      }),
    );
    await settle(20);
    return;
  }
  if (event.type === "complete") {
    const entry = harness.pendingReloadFetch();
    if (entry) harness.resolvePageFetch(entry);
    await settle(30);
    return;
  }
  if (event.type === "cancel") {
    if (harness.window.__hotreloadCancelReload) harness.window.__hotreloadCancelReload("fuzz");
    await settle(20);
    return;
  }
  if (event.type === "style-load") {
    const links = harness.liveDocument.querySelectorAll('link[rel~="stylesheet"][href]');
    for (const link of links) {
      const href = link.getAttribute("href") || "";
      if (href.includes("__hotreload=")) link.dispatchEvent({ type: "load" });
    }
    harness.runFrames();
    const cleanup = harness.findTimer(STYLE_CLEANUP_MS);
    harness.runTimer(cleanup);
    harness.runFrames();
    await settle(2);
  }
}

function checkInvariants(harness, current, previous, step) {
  const problems = [];
  const sockets = harness.sockets.length;
  const activeSockets = harness.sockets.filter((socket) => !socket.closed).length;
  if (sockets > 1 || activeSockets > 1) {
    problems.push(`one socket: total=${sockets} active=${activeSockets}`);
  }
  if (!LIVE_STATES.includes(current.state)) {
    problems.push(`unknown client state ${String(current.state)}`);
  }
  const seenApplied = new Set();
  let lastApplied = null;
  for (const entry of current.applied || []) {
    if (typeof entry.generation !== "number") continue;
    if (seenApplied.has(entry.generation)) {
      problems.push(`duplicate applied patch for generation ${entry.generation}`);
    }
    seenApplied.add(entry.generation);
    if (lastApplied !== null && entry.generation <= lastApplied) {
      problems.push(`applied generation went backwards ${lastApplied} -> ${entry.generation}`);
    }
    lastApplied = entry.generation;
  }
  const nodes = countNodes(harness.liveDocument.documentElement);
  if (nodes > DOM_NODE_CAP) {
    problems.push(`DOM node count ${nodes} above cap ${DOM_NODE_CAP}`);
  }
  const draft = harness.liveDocument.getElementById("draft");
  if (draft !== harness.draftNode) {
    problems.push("draft input node was replaced");
  } else if (draft.value !== DRAFT_TEXT) {
    problems.push(`draft text changed to ${JSON.stringify(draft.value)}`);
  }
  if (current.seen !== null && current.seen !== undefined) {
    if (previous.seen !== null && previous.seen !== undefined && typeof current.seen === "number" && typeof previous.seen === "number" && current.seen < previous.seen) {
      problems.push(`seen generation went backwards ${previous.seen} -> ${current.seen}`);
    }
  }
  if (typeof current.baseline === "number" && typeof previous.baseline === "number" && current.baseline < previous.baseline) {
    problems.push(`baseline generation went backwards ${previous.baseline} -> ${current.baseline}`);
  }
  if (typeof current.documentGeneration === "number" && typeof previous.documentGeneration === "number" && current.documentGeneration < previous.documentGeneration) {
    problems.push(`document generation went backwards ${previous.documentGeneration} -> ${current.documentGeneration}`);
  }
  if (current.reloadSerial < previous.reloadSerial) {
    problems.push(`reload sequence went backwards ${previous.reloadSerial} -> ${current.reloadSerial}`);
  }
  if (problems.length > 0) return problems;
  return null;
}

async function runSeed(seed, maxSteps = 36) {
  const rng = mulberry32(seed);
  const harness = createHarness();
  const model = { state: "idle" };
  const connectNext = nextLiveState(model.state, "connect");
  if (connectNext === null) throw new Error("model does not allow connect from idle");
  model.state = connectNext;
  const baseline = harness.pendingFetches.find((entry) => entry.kind === "baseline");
  if (!baseline) throw new Error("client did not start a baseline fetch");
  harness.resolvePageFetch(baseline);
  await settle(20);
  let previous = snapshot(harness);
  const initialProblem =
    checkInvariants(harness, previous, previous, 0) ||
    (previous.state !== model.state ? [`initial state ${previous.state} != model ${model.state}`] : null);
  if (initialProblem) {
    return { seed, sequence: [], reason: initialProblem.join("; "), step: 0 };
  }
  const sequence = [];
  for (let step = 1; step <= maxSteps; step += 1) {
    const before = snapshot(harness);
    const event = chooseEvent(harness, before, rng);
    sequence.push(event);
    await fireEvent(harness, event);
    const expected = nextLiveState(model.state, event.type);
    if (expected === null) {
      return {
        seed,
        step,
        sequence: sequence.slice(),
        reason: `model forbids ${event.type} from ${model.state}`,
      };
    }
    model.state = expected;
    const current = snapshot(harness);
    const invariants = checkInvariants(harness, current, previous, step);
    const stateProblem =
      current.state !== model.state
        ? [`real state ${current.state} != model ${model.state}`]
        : null;
    if (invariants || stateProblem) {
      const reasons = [];
      if (stateProblem) reasons.push(...stateProblem);
      if (invariants) reasons.push(...invariants);
      return {
        seed,
        step,
        event: eventLabel(event),
        sequence: sequence.slice(),
        labels: sequence.map(eventLabel),
        reason: reasons.join("; "),
      };
    }
    previous = current;
  }
  return { seed, sequence, labels: sequence.map(eventLabel), reason: null };
}

async function replaySequence(events) {
  const harness = createHarness();
  let modelState = nextLiveState("idle", "connect");
  const baseline = harness.pendingFetches.find((entry) => entry.kind === "baseline");
  harness.resolvePageFetch(baseline);
  await settle(20);
  let previous = snapshot(harness);
  const trace = [];
  for (const event of events) {
    await fireEvent(harness, event);
    const expected = nextLiveState(modelState, event.type);
    if (expected === null) {
      return { ok: false, reason: `model forbids ${event.type} from ${modelState}`, trace };
    }
    modelState = expected;
    const current = snapshot(harness);
    const problems = checkInvariants(harness, current, previous, trace.length + 1);
    const stateProblem = current.state !== modelState ? `real state ${current.state} != model ${modelState}` : null;
    trace.push({ event: eventLabel(event), model: modelState, real: current.state, snapshot: current });
    if (stateProblem || problems) {
      return {
        ok: false,
        reason: [stateProblem, ...(problems || [])].filter(Boolean).join("; "),
        trace,
      };
    }
    previous = current;
  }
  return { ok: true, trace, final: snapshot(harness) };
}

describe("live client state machine model", () => {
  test("the model lists every state, event and transition", () => {
    expect(LIVE_STATES).toEqual([
      "idle",
      "connecting",
      "streaming",
      "dropping",
      "reloading",
      "cancelled",
      "applied",
    ]);
    expect(LIVE_EVENTS).toContain("connect");
    expect(LIVE_EVENTS).toContain("late-change");
    for (const state of LIVE_STATES) {
      const row = LIVE_TRANSITIONS[state];
      expect(row).toBeTruthy();
      for (const [event, target] of Object.entries(row)) {
        expect(LIVE_EVENTS).toContain(event);
        expect(LIVE_STATES).toContain(target);
      }
    }
    expect(nextLiveState("idle", "connect")).toBe("connecting");
    expect(nextLiveState("idle", "open")).toBeNull();
  });

  test("the reasons list is exported unchanged", () => {
    expect(RELOAD_REASONS).toContain("baseline-race");
  });
});

describe("seeded browser client state-machine fuzzer", () => {
  test("seeded event sequences agree with the model and hold invariants", async () => {
    const seeds = Number(process.env.HOTRELOAD_FUZZ_SEEDS || 120);
    const steps = Number(process.env.HOTRELOAD_FUZZ_STEPS || 48);
    const findings = [];
    let ran = 0;
    for (let seed = 1; seed <= seeds; seed += 1) {
      const result = await runSeed(seed, steps);
      ran += 1;
      if (result.reason) findings.push(result);
    }
    expect(ran).toBe(seeds);
    if (findings.length > 0) {
      const summary = findings
        .slice(0, 8)
        .map((finding) => `seed ${finding.seed} step ${finding.step}: ${finding.reason}\n  ${(finding.labels || []).join(", ")}`)
        .join("\n");
      throw new Error(`${findings.length} fuzz finding(s):\n${summary}`);
    }
  });
});

describe("fuzz regression sequences", () => {
  test("fuzz sequence change:1, stale-change:0 ignores the older generation", async () => {
    const result = await replaySequence([
      { type: "change", generation: 1, change: "markup" },
      { type: "stale-change", generation: 0, change: "markup" },
    ]);
    expect(result.ok).toBe(true);
    expect(result.final.state).toBe("reloading");
    expect(result.final.seen).toBe(1);
    expect(result.final.baseline).toBe(0);
  });

  test("fuzz sequence drop:error, late-open keeps the dropped stream dropped", async () => {
    const result = await replaySequence([
      { type: "drop", mechanism: "error" },
      { type: "late-open" },
    ]);
    expect(result.ok).toBe(true);
    expect(result.final.state).toBe("dropping");
    expect(result.final.seen).toBeNull();
    expect(result.final.reloadSerial).toBe(0);
  });

  test("fuzz sequence drop:error, late-change:1 ignores the closed socket", async () => {
    const result = await replaySequence([
      { type: "drop", mechanism: "error" },
      { type: "late-change", generation: 1, change: "markup" },
    ]);
    expect(result.ok).toBe(true);
    expect(result.final.state).toBe("dropping");
    expect(result.final.seen).toBeNull();
    expect(result.final.reloadSerial).toBe(0);
    expect(result.final.applied).toEqual([]);
  });
});

describe("R19 reconnect after a server restart", () => {
  async function livePageAtGenerationZero() {
    const harness = createHarness();
    const baseline = harness.pendingFetches.find((entry) => entry.kind === "baseline");
    harness.resolvePageFetch(baseline);
    await settle(20);
    const socket = harness.activeSocket();
    openOn(socket);
    sendOn(socket, { generation: 0, building: false, change: "build", session: "session-a" });
    await settle(20);
    expect(snapshot(harness).seen).toBe(0);
    return { harness, socket };
  }

  async function livePageAtGenerationOne() {
    const { harness, socket } = await livePageAtGenerationZero();
    await fireEvent(harness, { type: "change", generation: 1, change: "markup" });
    await fireEvent(harness, { type: "complete" });
    await settle(20);
    const state = snapshot(harness);
    expect(state.seen).toBe(1);
    expect(state.baseline).toBe(1);
    expect(state.documentGeneration).toBe(1);
    expect(harness.reloadCalls).toBe(0);
    return { harness, socket };
  }

  test("long outage: polling sees a new server session and reloads once the new app is ready", async () => {
    const { harness, socket } = await livePageAtGenerationOne();

    socket.readyState = 2;
    socket.onerror();
    await settle(20);
    expect(snapshot(harness).state).toBe("dropping");

    let poll = harness.pendingPollFetch();
    expect(poll).toBeTruthy();
    poll.resolve(
      harness.jsonResponse({ generation: 0, building: true, change: "build", session: "session-b" }),
    );
    await settle(20);
    expect(harness.reloadCalls).toBe(0);

    harness.runTimer(harness.findTimer(500));
    await settle(10);
    poll = harness.pendingPollFetch();
    expect(poll).toBeTruthy();
    poll.resolve(
      harness.jsonResponse({ generation: 1, building: false, change: "build", session: "session-b" }),
    );
    await settle(20);
    expect(harness.reloadCalls).toBe(1);
    expect(snapshot(harness).session).toBe("session-b");
  });

  test("short outage: a reconnected stream with a new server session reloads with the same generation", async () => {
    const { harness, socket } = await livePageAtGenerationZero();

    socket.readyState = 0;
    socket.onerror();
    await settle(10);
    expect(harness.pendingPollFetch()).toBeNull();

    openOn(socket);
    sendOn(socket, { generation: 0, building: false, change: "build", session: "session-b" });
    await settle(20);
    expect(harness.reloadCalls).toBe(1);
    expect(snapshot(harness).session).toBe("session-b");
  });
});

describe("R20 report reload ids across tabs", () => {
  test("a full reload after a DOM patch reports reload_id 0 so the server tags the generation", async () => {
    const harness = createHarness();
    const baseline = harness.pendingFetches.find((entry) => entry.kind === "baseline");
    harness.resolvePageFetch(baseline);
    await settle(20);
    const socket = harness.activeSocket();
    openOn(socket);
    sendOn(socket, { generation: 0, building: false, change: "build", session: "session-a" });
    await settle(20);
    expect(snapshot(harness).seen).toBe(0);

    await fireEvent(harness, { type: "change", generation: 1, change: "markup" });
    await fireEvent(harness, { type: "complete" });
    await settle(20);
    expect(snapshot(harness).reloadSerial).toBe(1);
    expect(harness.reloadCalls).toBe(0);

    sendOn(socket, { generation: 2, building: false, change: "asset", session: "session-a" });
    await settle(20);
    expect(harness.reloadCalls).toBe(1);
    expect(harness.reportBodies).toEqual([
      { reason: "asset", generation: 2, reload_id: 0 },
    ]);
  });
});

describe("trace save helper browser path", () => {
  test("the helper button appears with a trace and the save name carries the reload id", async () => {
    const harness = createHarness();
    const baseline = harness.pendingFetches.find((entry) => entry.kind === "baseline");
    harness.resolvePageFetch(baseline);
    await settle(20);
    const socket = harness.activeSocket();
    socket.onmessage({
      data: JSON.stringify({ generation: 0, trace_tag: "r0:g0:initial:1" }),
    });
    const button = harness.window.document.querySelector("#__hotreload_save_trace");
    expect(button).toBeTruthy();
    expect(button.textContent).toBe("Save trace");

    harness.traceBody = JSON.stringify({
      schema: 1,
      capacity: 64,
      next_counter: 3,
      events: [{ reload_id: 2, generation: 2, stage: "report", event: "status", tag: "r2:g2:report:3" }],
    });
    const saved = await harness.window.__hotreloadSaveTrace();
    expect(saved.saved).toBe(true);
    expect(saved.filename).toBe("hotreload-trace-r2.json");
    expect(saved.reloadId).toBe(2);
    expect(saved.bytes).toBe(harness.traceBody.length);

    harness.traceBody = JSON.stringify({ schema: 1, capacity: 64, next_counter: 0, events: [] });
    const empty = await harness.window.__hotreloadSaveTrace();
    expect(empty.saved).toBe(false);
    expect(empty.reason).toBe("no trace");
  });
});

export { runSeed, replaySequence, createHarness, fireEvent, snapshot, settle };
