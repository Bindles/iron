// Unit tests for the refresh client's pure logic: state-preserving DOM patch,
// inline style planning, baseline generation checks, reload reasons, the SSE
// freshness watchdog and the form/focus snapshot. The client exports these
// functions when loaded as a CommonJS module; in a browser the same file runs
// the EventSource and overlay code instead.

import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const {
  patchAttributes,
  patchNode,
  sameScript,
  attributesEqual,
  planHeadPatch,
  stampOfDocument,
  normalizeDoc,
  responseReason,
  baselineGenerationReason,
  documentPatchReason,
  changePlan,
  routeMatches,
  createWatchdog,
  captureState,
  restoreState,
  uniqueSelector,
  safeField,
  swapStyles,
  startReloadTransaction,
  parseTraceTag,
  traceSaveInfo,
  RELOAD_REASONS,
  RELOAD_STAGES,
  STYLE_TEXT,
} = require("../src/live.js");

const ELEMENT_NODE = 1;
const TEXT_NODE = 3;
const COMMENT_NODE = 8;
const DOCUMENT_FRAGMENT_NODE = 11;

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

  cloneNode(deep = false) {
    const copy = new FakeNode(this.nodeType, this.nodeName, this.data);
    copy.attributes = this.attributes.map((attribute) => ({ ...attribute }));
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

function clone(node) {
  const copy = new FakeNode(node.nodeType, node.nodeName, node.data);
  copy.attributes = node.attributes.map((attribute) => ({ ...attribute }));
  copy.childNodes = node.childNodes.map((child) => {
    const cloned = clone(child);
    cloned.parentNode = copy;
    return cloned;
  });
  if (node.content) copy.content = clone(node.content);
  return copy;
}

function fragment(children) {
  const node = new FakeNode(DOCUMENT_FRAGMENT_NODE, "#document-fragment");
  for (const child of children) node.appendChild(child);
  return node;
}

function templateElement(children, attributes = {}) {
  const template = element("TEMPLATE", attributes);
  template.content = fragment(children);
  return template;
}

function page(title, buttonText = "Clicked 0 times", count = "0") {
  return element("BODY", {}, [
    element("H1", {}, [text(title)]),
    element("BUTTON", { id: "count", "data-count": count }, [text(buttonText)]),
    element("SCRIPT", {}, [text("window.__clicks = 0;")]),
    element("P", { class: "lede" }, [text("A page")]),
  ]);
}

function htmlDocument({ headChildren = [], bodyChildren = [], rootName = "HTML" } = {}) {
  const root = element(rootName);
  const headNode = head(headChildren);
  const bodyNode = element("BODY");
  for (const child of bodyChildren) bodyNode.appendChild(child);
  root.appendChild(headNode);
  root.appendChild(bodyNode);
  return {
    documentElement: root,
    head: headNode,
    body: bodyNode,
    querySelectorAll(selector) {
      return root.querySelectorAll(selector);
    },
  };
}

function stampDoc(generation, inlineStyle = "open") {
  const root = element("HTML");
  root.appendChild(element("HEAD"));
  const body = element("BODY");
  body.appendChild(
    element("SCRIPT", {
      "data-hr-generation": String(generation),
      "data-hr-inline-style": inlineStyle,
    }),
  );
  root.appendChild(body);
  return root;
}

function head(elements) {
  const node = element("HEAD");
  for (const child of elements) node.appendChild(child);
  return node;
}

function fakeResponse({ ok = true, url = "http://localhost:3000/page", contentType = "text/html; charset=utf-8" } = {}) {
  return {
    ok,
    url,
    headers: {
      get(name) {
        return String(name).toLowerCase() === "content-type" ? contentType : null;
      },
    },
  };
}

describe("state-preserving markup patch", () => {
  test("a changed template text is patched while script text and attributes stay", () => {
    const before = page("Old title");
    const after = page("New title");
    const live = clone(before);
    const liveHeading = live.childNodes[0];
    const liveButton = live.childNodes[1];
    const liveScript = live.childNodes[2];
    liveButton.childNodes[0].data = "Clicked 3 times";
    liveButton.setAttribute("data-script", "kept");
    live.setAttribute("data-ready", "true");

    expect(patchNode(live, before, after)).toBeNull();
    expect(live.childNodes[0]).toBe(liveHeading);
    expect(liveHeading.textContent).toBe("New title");
    expect(live.childNodes[1]).toBe(liveButton);
    expect(liveButton.textContent).toBe("Clicked 3 times");
    expect(liveButton.getAttribute("data-script")).toBe("kept");
    expect(liveButton.getAttribute("data-count")).toBe("0");
    expect(live.childNodes[2]).toBe(liveScript);
    expect(live.getAttribute("data-ready")).toBe("true");
  });

  test("only template attribute changes are applied", () => {
    const before = element("DIV", {
      class: "old",
      title: "same",
      "data-old": "gone",
    });
    const after = element("DIV", {
      class: "new",
      title: "same",
      "data-new": "added",
    });
    const live = clone(before);
    live.setAttribute("title", "script title");
    live.setAttribute("data-script", "kept");

    expect(patchNode(live, before, after)).toBeNull();
    expect(live.getAttribute("class")).toBe("new");
    expect(live.getAttribute("title")).toBe("script title");
    expect(live.hasAttribute("data-old")).toBe(false);
    expect(live.getAttribute("data-new")).toBe("added");
    expect(live.getAttribute("data-script")).toBe("kept");
  });

  test("a changed element type or child count reports shape-changed", () => {
    const before = page("Title");
    expect(patchNode(clone(before), before, page("Title"))).toBeNull();

    const added = clone(before);
    added.appendChild(element("P", {}, [text("new")]));
    expect(patchNode(clone(before), before, added)).toBe("shape-changed");

    const removed = clone(before);
    removed.childNodes.pop();
    expect(patchNode(clone(before), before, removed)).toBe("shape-changed");

    const renamed = clone(before);
    renamed.childNodes[0] = element("H2", {}, [text("Title")]);
    expect(patchNode(clone(before), before, renamed)).toBe("shape-changed");

    expect(patchNode(null, before, afterWith(before))).toBe("shape-changed");
  });

  test("a live DOM whose shape changed reports shape-changed", () => {
    const before = page("Title");
    const after = page("Title");
    const live = clone(before);
    live.appendChild(element("DIV", { id: "script-added" }, [text("added")]));
    expect(patchNode(live, before, after)).toBe("shape-changed");
  });

  test("an unchanged script stays; a changed script reports script-changed", () => {
    const before = page("Title");
    const live = clone(before);
    const liveScript = live.childNodes[2];
    const after = page("Title");
    expect(patchNode(live, before, after)).toBeNull();
    expect(live.childNodes[2]).toBe(liveScript);

    const newText = clone(after);
    newText.childNodes[2].textContent = "window.__clicks = 10;";
    expect(patchNode(live, before, newText)).toBe("script-changed");

    const newSource = clone(after);
    newSource.childNodes[2] = element("SCRIPT", { src: "/app.js" });
    expect(sameScript(after.childNodes[2], newSource.childNodes[2])).toBe(false);
    expect(patchNode(live, before, newSource)).toBe("script-changed");

    const newAttribute = clone(after);
    newAttribute.childNodes[2].setAttribute("data-extra", "1");
    expect(patchNode(live, before, newAttribute)).toBe("script-changed");
    expect(sameScript(after.childNodes[2], clone(after).childNodes[2])).toBe(true);
  });

  test("<template> content is patched with the same tree diff and keeps state", () => {
    const before = templateElement([
      element("P", { class: "row" }, [text("before")]),
      element("SPAN", {}, [text("kept")]),
    ]);
    const after = templateElement([
      element("P", { class: "row changed" }, [text("after")]),
      element("SPAN", {}, [text("kept")]),
    ]);
    const live = clone(before);
    const liveTemplate = live;
    const liveFirst = live.content.childNodes[0];
    const liveText = live.content.childNodes[0].childNodes[0];
    liveFirst.setAttribute("data-script", "kept");
    liveText.data = "script text";

    expect(patchNode(live, before, after)).toBeNull();
    expect(live).toBe(liveTemplate);
    expect(live.content.childNodes[0]).toBe(liveFirst);
    expect(live.content.childNodes[0].getAttribute("class")).toBe("row changed");
    expect(live.content.childNodes[0].getAttribute("data-script")).toBe("kept");
    // The text node keeps its identity; the template diff replaces its text
    // because this is a real template text change, not a script-only edit.
    expect(live.content.childNodes[0].childNodes[0]).toBe(liveText);
    expect(live.content.childNodes[0].childNodes[0].data).toBe("after");
    expect(live.content.childNodes[1].textContent).toBe("kept");

    const added = templateElement([
      element("P", {}, [text("before")]),
      element("SPAN", {}, [text("kept")]),
      element("B", {}, [text("new")]),
    ]);
    expect(patchNode(live, before, added)).toBe("shape-changed");

    const scriptBefore = templateElement([
      element("P", {}, [text("before")]),
      element("SCRIPT", {}, [text("run()")]),
    ]);
    const scriptLive = clone(scriptBefore);
    const scriptAfter = templateElement([
      element("P", {}, [text("before")]),
      element("SCRIPT", {}, [text("runTwice()")]),
    ]);
    expect(patchNode(scriptLive, scriptBefore, scriptAfter)).toBe("script-changed");

    const renamed = templateElement([
      element("P", {}, [text("before")]),
      element("DIV", {}, [text("kept")]),
    ]);
    expect(patchNode(live, before, renamed)).toBe("shape-changed");
  });

  test("a keyed insert patches in place, preserves node identity and keeps page state", () => {
    const before = element("SECTION", {}, [
      element("H2", {}, [text("Items")]),
      element("INPUT", { "data-key": "name", name: "name" }),
      element("UL", {}, [
        element("LI", { "data-key": "a" }, [text("A")]),
        element("LI", { "data-key": "b" }, [text("B")]),
      ]),
    ]);
    const after = element("SECTION", {}, [
      element("H2", {}, [text("Items")]),
      element("INPUT", { "data-key": "name", name: "name" }),
      element("P", { "data-key": "notice" }, [text("new note")]),
      element("UL", {}, [
        element("LI", { "data-key": "a" }, [text("A")]),
        element("LI", { "data-key": "b" }, [text("B")]),
      ]),
    ]);
    const live = clone(before);
    const liveInput = live.childNodes[1];
    const liveList = live.childNodes[2];
    const liveA = liveList.childNodes[0];
    liveInput.value = "typed by hand";
    liveInput.checked = true;
    liveA.setAttribute("data-script", "kept");
    liveA.setAttribute("data-key", "a");
    liveA.childNodes[0].data = "A clicked";

    expect(patchNode(live, before, after)).toBeNull();
    expect(live.childNodes.length).toBe(4);
    expect(live.childNodes[1]).toBe(liveInput);
    expect(live.childNodes[1].value).toBe("typed by hand");
    expect(live.childNodes[1].checked).toBe(true);
    expect(live.childNodes[2].getAttribute("data-key")).toBe("notice");
    expect(live.childNodes[2].textContent).toBe("new note");
    expect(live.childNodes[3]).toBe(liveList);
    expect(liveList.childNodes[0]).toBe(liveA);
    expect(liveA.getAttribute("data-script")).toBe("kept");
    expect(liveA.textContent).toBe("A clicked");
  });

  test("a keyed remove drops only the removed element and keeps siblings", () => {
    const withNotice = element("SECTION", {}, [
      element("P", { "data-key": "notice" }, [text("notice")]),
      element("INPUT", { id: "name" }),
      element("P", { id: "status" }, [text("ready")]),
    ]);
    const withoutNotice = element("SECTION", {}, [
      element("INPUT", { id: "name" }),
      element("P", { id: "status" }, [text("ready")]),
    ]);
    const live = clone(withNotice);
    const liveInput = live.childNodes[1];
    const liveStatus = live.childNodes[2];
    liveInput.value = "kept";
    liveStatus.setAttribute("data-state", "alive");

    expect(patchNode(live, withNotice, withoutNotice)).toBeNull();
    expect(live.childNodes.length).toBe(2);
    expect(live.childNodes[0]).toBe(liveInput);
    expect(live.childNodes[0].value).toBe("kept");
    expect(live.childNodes[1]).toBe(liveStatus);
    expect(liveStatus.getAttribute("data-state")).toBe("alive");
    expect(live.querySelector("[data-key='notice']")).toBeNull();
  });

  test("a keyed reorder moves the existing nodes without duplicates", () => {
    const list = (keys) =>
      element("UL", {}, keys.map((key) => element("LI", { "data-key": key }, [text(key.toUpperCase())])));
    const before = list(["a", "b", "c"]);
    const after = list(["c", "a", "b"]);
    const live = clone(before);
    const nodes = live.childNodes.slice();
    for (const node of nodes) node.setAttribute("data-state", "kept");

    expect(patchNode(live, before, after)).toBeNull();
    expect(live.childNodes.length).toBe(3);
    expect(live.childNodes.map((node) => node.getAttribute("data-key"))).toEqual(["c", "a", "b"]);
    expect(live.childNodes[0]).toBe(nodes[2]);
    expect(live.childNodes[1]).toBe(nodes[0]);
    expect(live.childNodes[2]).toBe(nodes[1]);
    for (const node of live.childNodes) expect(node.getAttribute("data-state")).toBe("kept");
  });

  test("a nested conditional block inserts and removes inside a keyed parent", () => {
    const card = (nested, label) =>
      element("ARTICLE", { id: "card" }, [
        element("H3", {}, [text("Card")]),
        element("DIV", { "data-key": "body" }, [
          element("P", {}, [text(label)]),
          ...(nested ? [element("P", { "data-key": "detail" }, [text("detail")])] : []),
        ]),
      ]);
    const before = card(false, "one");
    const withDetail = card(true, "two");
    const live = clone(before);
    const liveCard = live;
    const liveBody = live.childNodes[1];
    const liveText = liveBody.childNodes[0].childNodes[0];
    liveCard.setAttribute("data-state", "kept");
    liveText.data = "script text";

    expect(patchNode(live, before, withDetail)).toBeNull();
    expect(live).toBe(liveCard);
    expect(live.childNodes[1]).toBe(liveBody);
    expect(liveBody.childNodes[0].childNodes[0]).toBe(liveText);
    expect(liveBody.childNodes[1].getAttribute("data-key")).toBe("detail");
    expect(liveBody.childNodes[1].textContent).toBe("detail");

    expect(patchNode(live, withDetail, before)).toBeNull();
    expect(liveBody.childNodes.length).toBe(1);
    expect(liveBody.childNodes[0].childNodes[0]).toBe(liveText);
    expect(liveCard.getAttribute("data-state")).toBe("kept");
  });

  test("template content keyed insertion and removal keeps the template node", () => {
    const before = templateElement([
      element("LI", { "data-key": "a" }, [text("A")]),
      element("LI", { "data-key": "b" }, [text("B")]),
    ]);
    const added = templateElement([
      element("LI", { "data-key": "a" }, [text("A")]),
      element("LI", { "data-key": "c" }, [text("C")]),
      element("LI", { "data-key": "b" }, [text("B")]),
    ]);
    const live = clone(before);
    const liveA = live.content.childNodes[0];
    liveA.setAttribute("data-state", "kept");

    expect(patchNode(live, before, added)).toBeNull();
    expect(live.content.childNodes.map((node) => node.getAttribute("data-key"))).toEqual(["a", "c", "b"]);
    expect(live.content.childNodes[0]).toBe(liveA);
    expect(liveA.getAttribute("data-state")).toBe("kept");

    expect(patchNode(live, added, before)).toBeNull();
    expect(live.content.childNodes.length).toBe(2);
    expect(live.content.childNodes[0]).toBe(liveA);
  });

  test("ambiguous keys and unkeyed structural edits fall back to shape-changed", () => {
    const keyedList = (entries) =>
      element("UL", {}, entries.map(([key, label]) => element("LI", { "data-key": key }, [text(label)])));
    const duplicateBefore = keyedList([
      ["a", "one"],
      ["a", "two"],
    ]);
    const duplicateAfter = keyedList([
      ["a", "one"],
      ["a", "two"],
      ["b", "three"],
    ]);
    expect(patchNode(clone(duplicateBefore), duplicateBefore, duplicateAfter)).toBe("shape-changed");

    const duplicateAfterKeys = keyedList([
      ["a", "one"],
      ["b", "two"],
      ["b", "three"],
    ]);
    expect(patchNode(keyedList([["a", "one"], ["b", "two"]]), keyedList([["a", "one"], ["b", "two"]]), duplicateAfterKeys)).toBe(
      "shape-changed",
    );

    const before = keyedList([["a", "A"]]);
    const renamed = clone(before);
    renamed.childNodes[0] = element("DIV", { "data-key": "a" }, [text("A")]);
    expect(patchNode(clone(before), before, renamed)).toBe("shape-changed");

    const unkeyedBefore = element("DIV", {}, [element("P", {}, [text("one")])]);
    const unkeyedAdded = element("DIV", {}, [
      element("P", {}, [text("one")]),
      element("P", {}, [text("two")]),
    ]);
    expect(patchNode(clone(unkeyedBefore), unkeyedBefore, unkeyedAdded)).toBe("shape-changed");
    expect(patchNode(clone(unkeyedAdded), unkeyedAdded, unkeyedBefore)).toBe("shape-changed");
  });

  test("a new keyed script or element containing a script needs script-changed", () => {
    const before = element("DIV", {}, [element("P", { "data-key": "copy" }, [text("before")])]);
    const withScript = element("DIV", {}, [
      element("P", { "data-key": "copy" }, [text("before")]),
      element("SCRIPT", { "data-key": "script" }, [text("run()")]),
    ]);
    expect(patchNode(clone(before), before, withScript)).toBe("script-changed");

    const withNestedScript = element("DIV", {}, [
      element("P", { "data-key": "copy" }, [text("before")]),
      element("SECTION", { "data-key": "wrap" }, [element("SCRIPT", {}, [text("run()")])]),
    ]);
    expect(patchNode(clone(before), before, withNestedScript)).toBe("script-changed");
  });

  test("whitespace around a keyed insert keeps script text inside other elements", () => {
    const documentWith = (notice) =>
      element("DIV", {}, [
        text("\n  "),
        ...(notice ? [element("P", { id: "notice" }, [text("notice")]), text("\n  ")] : []),
        element("BUTTON", { id: "count" }, [text("Clicked 0 times")]),
        text("\n  "),
        element("P", { id: "copy" }, [text("before")]),
        text("\n"),
      ]);
    const before = documentWith(false);
    const after = documentWith(true);
    const live = clone(before);
    const liveButton = live.childNodes[1];
    const liveCopy = live.childNodes[3];
    liveButton.childNodes[0].data = "Clicked 3 times";

    expect(patchNode(live, before, after)).toBeNull();
    expect(live.querySelector("#count")).toBe(liveButton);
    expect(liveButton.childNodes[0].data).toBe("Clicked 3 times");
    expect(live.querySelector("#copy")).toBe(liveCopy);
    expect(live.querySelector("#notice").textContent).toBe("notice");
  });

  test("a template without a content fragment needs a reload only when its markup changed", () => {
    const before = element("TEMPLATE", {}, [element("P", {}, [text("before")])]);
    const same = element("TEMPLATE", {}, [element("P", {}, [text("before")])]);
    const changed = element("TEMPLATE", {}, [element("P", {}, [text("after")])]);
    const live = clone(before);

    expect(patchNode(live, before, same)).toBeNull();
    expect(patchNode(live, before, changed)).toBe("template-changed");
  });

  test("document element attributes follow template changes without removing script attributes", () => {
    const before = element("HTML", { lang: "en", class: "old" });
    const after = element("HTML", { lang: "de", "data-theme": "light" });
    const live = clone(before);
    live.setAttribute("data-script", "kept");

    patchAttributes(live, before, after);
    expect(live.getAttribute("lang")).toBe("de");
    expect(live.hasAttribute("class")).toBe(false);
    expect(live.getAttribute("data-theme")).toBe("light");
    expect(live.getAttribute("data-script")).toBe("kept");
    expect(attributesEqual(before, clone(before))).toBe(true);
    expect(attributesEqual(before, after)).toBe(false);
  });
});

function afterWith(before) {
  return clone(before);
}

describe("head plan and inline styles", () => {
  test("an unchanged head has no updates", () => {
    const before = head([
      element("META", { charset: "utf-8" }),
      element("TITLE", {}, [text("Before")]),
      element("STYLE", {}, [text("body { color: red; }")]),
    ]);
    const after = head([
      element("META", { charset: "utf-8" }),
      element("TITLE", {}, [text("After")]),
      element("STYLE", {}, [text("body { color: red; }")]),
    ]);
    expect(planHeadPatch(before, after)).toEqual({ ok: true, updates: [] });
  });

  test("an inline style text change with matching count and attributes patches in place", () => {
    const before = head([
      element("TITLE", {}, [text("Title")]),
      element("STYLE", { id: "critical" }, [text("p { color: red; }")]),
      element("STYLE", {}, [text("a { color: blue; }")]),
    ]);
    const after = head([
      element("TITLE", {}, [text("Title")]),
      element("STYLE", { id: "critical" }, [text("p { color: green; }")]),
      element("STYLE", {}, [text("a { color: blue; }")]),
    ]);
    expect(planHeadPatch(before, after)).toEqual({
      ok: true,
      updates: [{ index: 0, text: "p { color: green; }" }],
    });
  });

  test("a style count or attribute change needs head-changed", () => {
    const base = head([
      element("TITLE", {}, [text("Title")]),
      element("STYLE", { id: "critical" }, [text("p { color: red; }")]),
    ]);
    const attributeChanged = head([
      element("TITLE", {}, [text("Title")]),
      element("STYLE", { id: "critical", media: "print" }, [text("p { color: red; }")]),
    ]);
    const countChanged = head([
      element("TITLE", {}, [text("Title")]),
      element("STYLE", { id: "critical" }, [text("p { color: red; }")]),
      element("STYLE", {}, [text("b { color: blue; }")]),
    ]);
    expect(planHeadPatch(base, attributeChanged)).toEqual({ ok: false, reason: "head-changed" });
    expect(planHeadPatch(base, countChanged)).toEqual({ ok: false, reason: "head-changed" });
    expect(planHeadPatch(countChanged, base)).toEqual({ ok: false, reason: "head-changed" });
  });

  test("any other head change needs head-changed", () => {
    const before = head([
      element("META", { name: "theme", content: "light" }),
      element("TITLE", {}, [text("Title")]),
    ]);
    const changedMeta = head([
      element("META", { name: "theme", content: "dark" }),
      element("TITLE", {}, [text("Title")]),
    ]);
    const addedScript = head([
      element("META", { name: "theme", content: "light" }),
      element("SCRIPT", { src: "/app.js" }),
      element("TITLE", {}, [text("Title")]),
    ]);
    const addedStyle = head([
      element("META", { name: "theme", content: "light" }),
      element("TITLE", {}, [text("Title")]),
      element("STYLE", {}, [text("p{}")]),
    ]);
    expect(planHeadPatch(before, changedMeta)).toEqual({ ok: false, reason: "head-changed" });
    expect(planHeadPatch(before, addedScript)).toEqual({ ok: false, reason: "head-changed" });
    expect(planHeadPatch(before, addedStyle)).toEqual({ ok: false, reason: "head-changed" });
  });
});

describe("generation stamps and baseline safety", () => {
  test("the injection stamp is read before normalizeDoc removes it", () => {
    const doc = stampDoc(7, "guarded");
    expect(stampOfDocument(doc)).toBe(7);
    normalizeDoc(doc);
    expect(stampOfDocument(doc)).toBeNull();
    const script = doc.querySelector("script");
    expect(script.hasAttribute("data-hr-generation")).toBe(false);
    expect(script.getAttribute("data-hr-inline-style")).toBe("guarded");
  });

  test("a missing or invalid stamp is null", () => {
    expect(stampOfDocument(null)).toBeNull();
    expect(stampOfDocument(element("HTML"))).toBeNull();
    const bad = element("HTML");
    bad.appendChild(element("SCRIPT", { "data-hr-generation": "soon" }));
    expect(stampOfDocument(bad)).toBeNull();
    expect(normalizeDoc(null)).toBeNull();
  });

  test("baseline generation checks cover clean, missing and racing baselines", () => {
    expect(baselineGenerationReason(3, 3)).toBeNull();
    expect(baselineGenerationReason(0, 0)).toBeNull();
    expect(baselineGenerationReason(null, 3)).toBe("no-baseline-stamp");
    expect(baselineGenerationReason(undefined, 3)).toBe("no-baseline-stamp");
    expect(baselineGenerationReason(3, null)).toBe("no-baseline-stamp");
    expect(baselineGenerationReason(4, 3)).toBe("baseline-race");
    expect(baselineGenerationReason(2, 3)).toBe("baseline-race");
  });

  test("a fetched response that is not the same HTML page needs the matching reason", () => {
    expect(responseReason(fakeResponse(), "http://localhost:3000/page")).toBeNull();
    expect(responseReason(fakeResponse({ url: "http://localhost:3000/page?q=1" }), "http://localhost:3000/page?q=1")).toBeNull();
    expect(responseReason(null, "http://localhost:3000/page")).toBe("fetch-failed");
    expect(responseReason(fakeResponse({ ok: false }), "http://localhost:3000/page")).toBe("fetch-failed");
    expect(responseReason(fakeResponse({ contentType: "application/json" }), "http://localhost:3000/page")).toBe("non-html");
    expect(responseReason(fakeResponse({ url: "http://localhost:3000/login" }), "http://localhost:3000/page")).toBe("redirected");
    expect(responseReason(fakeResponse({ url: "http://localhost:3000/page?next=1" }), "http://localhost:3000/page")).toBe("redirected");
    expect(responseReason(fakeResponse({ url: "http://other.test/page" }), "http://localhost:3000/page")).toBe("redirected");
  });
});

describe("reload reasons", () => {
  test("every reload reason has a stable code and real decision functions produce all of them", () => {
    const expected = [
      "asset",
      "unknown-change",
      "style-unavailable",
      "no-dom",
      "no-baseline",
      "no-baseline-stamp",
      "baseline-race",
      "fetch-failed",
      "non-html",
      "redirected",
      "missing-document",
      "document-changed",
      "head-changed",
      "inline-style-csp",
      "script-changed",
      "shape-changed",
      "template-changed",
      "server-restarted",
    ];
    expect([...RELOAD_REASONS].sort()).toEqual([...expected].sort());
    expect(new Set(RELOAD_REASONS).size).toBe(RELOAD_REASONS.length);

    const produced = new Set();
    const record = (reason) => {
      if (reason) produced.add(reason);
    };

    // Change plans cover every change lane and its fallbacks.
    expect(changePlan("markup")).toEqual({ action: "markup" });
    expect(changePlan("build")).toEqual({ action: "markup" });
    expect(changePlan("markup", { routeSkipped: true })).toEqual({ action: "skip" });
    expect(changePlan("style", { styleSwappable: true })).toEqual({ action: "styles" });
    expect(changePlan("markup-style", { styleSwappable: true })).toEqual({ action: "markup-style" });
    expect(changePlan("markup-style", { styleSwappable: true, routeSkipped: true })).toEqual({
      action: "styles",
    });
    record(changePlan("asset").reload);
    record(changePlan("mystery").reload);
    record(changePlan("style", { styleSwappable: false }).reload);
    record(changePlan("markup-style", { styleSwappable: false }).reload);
    record(changePlan("markup", { hasDom: false }).reload);
    record(changePlan("markup", { hasBaseline: false }).reload);
    record(changePlan("build", { baselineReason: baselineGenerationReason(null, 3) }).reload);
    record(changePlan("build", { baselineReason: baselineGenerationReason(2, 1) }).reload);
    record(changePlan("markup-style", { routeSkipped: false, baselineReason: "baseline-race" }).reload);

    // Fetched responses cover fetch, content-type and redirect fallbacks.
    record(responseReason(fakeResponse({ ok: false })));
    record(responseReason(fakeResponse({ contentType: "text/plain" })));
    record(responseReason(fakeResponse({ url: "http://localhost:3000/elsewhere" })));

    // Parsed document pairs cover missing, changed, head, CSP inline style and
    // racing baseline fallbacks before any patch runs.
    const doc = htmlDocument();
    record(documentPatchReason(null, doc));
    record(documentPatchReason(doc, htmlDocument({ rootName: "XHTML" })));
    record(
      documentPatchReason(
        doc,
        htmlDocument({ headChildren: [element("META", { name: "a", content: "1" })] }),
      ),
    );
    record(
      documentPatchReason(
        htmlDocument({ bodyChildren: [element("STYLE", { id: "x" }, [text("p{}")])] }),
        htmlDocument({ bodyChildren: [element("STYLE", { id: "x" }, [text("b{}")])] }),
        { styleGuard: true },
      ),
    );
    record(documentPatchReason(doc, doc, { seen: 4, afterGeneration: 3 }));

    // Tree patching covers shape, script and template content fallbacks.
    const before = page("Title");
    const live = clone(before);
    expect(patchNode(live, before, page("Other", "x"))).toBeNull();
    const renamed = clone(before);
    renamed.childNodes[0] = element("H2", {}, [text("Title")]);
    record(patchNode(live, before, renamed));
    const newScript = clone(before);
    newScript.childNodes[2].textContent = "window.__clicks = 1;";
    record(patchNode(live, before, newScript));
    record(
      patchNode(
        element("TEMPLATE", {}, [text("old")]),
        element("TEMPLATE", {}, [text("old")]),
        element("TEMPLATE", {}, [text("new")]),
      ),
    );

    // A server restart is detected by apply() from the status session id, not
    // by a change-plan helper; the VM reconnect tests cover that path.
    const protocolReasons = new Set(["server-restarted"]);
    expect([...produced].sort()).toEqual(
      [...expected].filter((reason) => !protocolReasons.has(reason)).sort(),
    );
    expect(RELOAD_REASONS).toContain("server-restarted");
  });

  test("an inline style attribute change needs a reload instead of a patch", () => {
    const before = element("STYLE", { id: "page" }, [text("p { color: red; }")]);
    const live = clone(before);
    const changed = element("STYLE", { id: "other" }, [text("p { color: red; }")]);
    expect(patchNode(live, before, changed)).toBe("shape-changed");
    expect(patchNode(live, before, element("STYLE", { id: "page" }, [text("p { color: blue; }")]))).toBeNull();
  });
});

describe("SSE freshness watchdog", () => {
  function fakeTimers() {
    let next = 1;
    const timers = new Map();
    return {
      setTimer(callback, delay) {
        const id = next;
        next += 1;
        timers.set(id, { callback, delay, cleared: false });
        return id;
      },
      clearTimer(id) {
        const timer = timers.get(id);
        if (timer) timer.cleared = true;
      },
      advance(id) {
        const timer = timers.get(id);
        if (timer && !timer.cleared) {
          timer.cleared = true;
          timer.callback();
        }
      },
      pending() {
        return [...timers.entries()].filter(([, timer]) => !timer.cleared).map(([id]) => id);
      },
      delayOf(id) {
        return timers.get(id).delay;
      },
    };
  }

  test("a stream that stays open but sends no events falls back to polling", () => {
    const timers = fakeTimers();
    let closed = false;
    let polling = false;
    const watchdog = createWatchdog(
      25000,
      timers.setTimer,
      timers.clearTimer,
      () => {
        closed = true;
        polling = true;
      },
    );
    // EventSource opened and touched once; then the proxy buffers every event.
    watchdog.touch();
    const [timer] = timers.pending();
    expect(timers.delayOf(timer)).toBe(25000);
    timers.advance(timer);
    expect(closed).toBe(true);
    expect(polling).toBe(true);
    expect(timers.pending()).toEqual([]);
  });

  test("events touch the watchdog and a stopped watchdog never fires", () => {
    const timers = fakeTimers();
    let stale = 0;
    const watchdog = createWatchdog(25000, timers.setTimer, timers.clearTimer, () => {
      stale += 1;
    });
    watchdog.touch();
    const [first] = timers.pending();
    watchdog.touch(); // an event arrived
    const pending = timers.pending();
    expect(pending).toHaveLength(1);
    expect(pending[0]).not.toBe(first);
    timers.advance(first);
    expect(stale).toBe(0);
    timers.advance(pending[0]);
    expect(stale).toBe(1);
    watchdog.touch();
    const [third] = timers.pending();
    watchdog.stop();
    expect(timers.pending()).toEqual([]);
    timers.advance(third);
    expect(stale).toBe(1);
    watchdog.touch();
    expect(timers.pending()).toEqual([]);
  });
});

describe("form, focus and selection snapshot", () => {
  function formDoc() {
    const root = element("BODY");
    const title = element("INPUT", { id: "title", type: "text", name: "title" });
    title.value = "Hello world";
    const notes = element("TEXTAREA", { name: "notes" });
    notes.value = "Some notes";
    const color = element("SELECT", { name: "color" });
    color.value = "blue";
    color.options = [
      { value: "red", selected: false },
      { value: "blue", selected: true },
    ];
    const tags = element("SELECT", { name: "tags" });
    tags.multiple = true;
    tags.options = [
      { value: "a", selected: true },
      { value: "b", selected: false },
      { value: "c", selected: true },
    ];
    const agree = element("INPUT", { type: "checkbox", name: "agree", value: "on" });
    agree.checked = true;
    const planPro = element("INPUT", { type: "radio", name: "plan", value: "pro" });
    planPro.checked = true;
    const planFree = element("INPUT", { type: "radio", name: "plan", value: "free" });
    planFree.checked = false;
    const password = element("INPUT", { id: "password", type: "password", name: "password" });
    password.value = "hunter2-secret";
    const upload = element("INPUT", { id: "upload", type: "file", name: "upload" });
    upload.value = "C:\\secret\\id_rsa";
    const hidden = element("INPUT", { id: "csrf", type: "hidden", name: "csrf" });
    hidden.value = "csrf-token-value";
    const submit = element("INPUT", { type: "submit", name: "commit", value: "Save" });
    const nameless = element("INPUT", { type: "text" });
    nameless.value = "no selector";
    const gone = element("INPUT", { id: "gone", type: "text" });
    gone.value = "will vanish";
    const switchToPassword = element("INPUT", { id: "switch", type: "text" });
    switchToPassword.value = "typed";
    for (const field of [
      title,
      notes,
      color,
      tags,
      agree,
      planPro,
      planFree,
      password,
      upload,
      hidden,
      submit,
      nameless,
      gone,
      switchToPassword,
    ]) {
      root.appendChild(field);
    }
    title.selectionStart = 2;
    title.selectionEnd = 5;
    title.selectionDirection = "forward";
    title.focus = (options) => {
      root.focused = title;
      root.focusOptions = options;
    };
    root.activeElement = title;
    return { root, title, notes, color, tags, agree, planPro, planFree, password, upload, hidden, gone, switchToPassword };
  }

  test("safe fields, focus and selection are captured; secrets, files and hidden fields are not", () => {
    const { root, title } = formDoc();
    const snapshot = captureState(root);
    expect(snapshot.focus).toBe("#title");
    expect(snapshot.selection).toEqual({ start: 2, end: 5, direction: "forward" });

    const bySelector = Object.fromEntries(snapshot.fields.map((field) => [field.s, field]));
    expect(bySelector["#title"]).toEqual({ s: "#title", k: "value", v: "Hello world" });
    expect(bySelector['textarea[name="notes"]']).toEqual({
      s: 'textarea[name="notes"]',
      k: "value",
      v: "Some notes",
    });
    expect(bySelector['select[name="color"]']).toEqual({
      s: 'select[name="color"]',
      k: "select",
      v: "blue",
    });
    expect(bySelector['select[name="tags"]']).toEqual({
      s: 'select[name="tags"]',
      k: "multi",
      v: ["a", "c"],
    });
    expect(bySelector['input[name="agree"][value="on"]']).toEqual({
      s: 'input[name="agree"][value="on"]',
      k: "checkbox",
      v: true,
    });
    expect(bySelector['input[name="plan"][value="pro"]']).toEqual({
      s: 'input[name="plan"][value="pro"]',
      k: "radio",
      v: true,
    });
    expect(bySelector['input[name="plan"][value="free"]']).toEqual({
      s: 'input[name="plan"][value="free"]',
      k: "radio",
      v: false,
    });

    const stored = JSON.stringify(snapshot);
    for (const secret of ["hunter2-secret", "csrf-token-value", "id_rsa", "no selector", "#password", "#csrf", "#upload"]) {
      expect(stored).not.toContain(secret);
    }
    expect(snapshot.fields.some((field) => field.s === "#password" || field.s === "#csrf" || field.s === "#upload")).toBe(false);
    expect(uniqueSelector(title, root)).toBe("#title");
  });

  test("restore sets values, checked state, options, focus and selection; removed or unsafe fields are ignored", () => {
    const { root } = formDoc();
    const snapshot = captureState(root);

    const next = element("BODY");
    const title = element("INPUT", { id: "title", type: "text", name: "title" });
    const notes = element("TEXTAREA", { name: "notes" });
    const color = element("SELECT", { name: "color" });
    color.options = [
      { value: "red", selected: true },
      { value: "blue", selected: false },
    ];
    const tags = element("SELECT", { name: "tags" });
    tags.multiple = true;
    tags.options = [
      { value: "a", selected: false },
      { value: "b", selected: true },
      { value: "c", selected: false },
    ];
    const agree = element("INPUT", { type: "checkbox", name: "agree", value: "on" });
    agree.checked = false;
    const planPro = element("INPUT", { type: "radio", name: "plan", value: "pro" });
    const planFree = element("INPUT", { type: "radio", name: "plan", value: "free" });
    planFree.checked = true;
    const password = element("INPUT", { id: "password", type: "password", name: "password" });
    password.value = "";
    const switchField = element("INPUT", { id: "switch", type: "password", name: "switch" });
    switchField.value = "";
    for (const field of [title, notes, color, tags, agree, planPro, planFree, password, switchField]) {
      next.appendChild(field);
    }
    let focused = null;
    let focusOptions = null;
    title.focus = (options) => {
      focused = title;
      focusOptions = options;
    };
    title.setSelectionRange = (start, end, direction) => {
      title.selectionStart = start;
      title.selectionEnd = end;
      title.selectionDirection = direction;
    };

    restoreState(snapshot, next);
    expect(title.value).toBe("Hello world");
    expect(notes.value).toBe("Some notes");
    expect(color.value).toBe("blue");
    expect(tags.options.map((option) => option.selected)).toEqual([true, false, true]);
    expect(agree.checked).toBe(true);
    expect(planPro.checked).toBe(true);
    expect(planFree.checked).toBe(false);
    // Unsafe and removed fields never receive stored values.
    expect(password.value).toBe("");
    expect(switchField.value).toBe("");
    expect(focused).toBe(title);
    expect(focusOptions).toEqual({ preventScroll: true });
    expect(title.selectionStart).toBe(2);
    expect(title.selectionEnd).toBe(5);
    expect(title.selectionDirection).toBe("forward");

    expect(() => restoreState(null, next)).not.toThrow();
    expect(() => restoreState({ fields: "broken", focus: 42 }, next)).not.toThrow();
    expect(() => restoreState({ fields: [{ s: "invalid[[", k: "value", v: "x" }] }, next)).not.toThrow();

    // A field that became a password after the snapshot is not restored.
    const unsafe = [
      { s: "#password", k: "value", v: "leak" },
      { s: "#switch", k: "value", v: "leak" },
      { s: "#gone", k: "value", v: "leak" },
    ];
    restoreState({ fields: unsafe }, next);
    expect(password.value).toBe("");
    expect(switchField.value).toBe("");
  });

  test("safeField and uniqueSelector reject unstable selectors", () => {
    expect(safeField(element("INPUT", { type: "password" }))).toBe(false);
    expect(safeField(element("INPUT", { type: "file" }))).toBe(false);
    expect(safeField(element("INPUT", { type: "hidden" }))).toBe(false);
    expect(safeField(element("INPUT", { type: "submit" }))).toBe(false);
    expect(safeField(element("INPUT", { type: "text" }))).toBe(true);
    expect(safeField(element("TEXTAREA"))).toBe(true);
    expect(safeField(element("SELECT"))).toBe(true);
    expect(safeField(element("DIV"))).toBe(false);
    expect(safeField(null)).toBe(false);

    const root = element("BODY");
    const first = element("INPUT", { type: "text", name: "shared" });
    const second = element("INPUT", { type: "text", name: "shared" });
    const anonymous = element("INPUT", { type: "text" });
    root.appendChild(first);
    expect(uniqueSelector(anonymous, root)).toBeNull();
    expect(uniqueSelector(first, root)).toBe('input[name="shared"]');
    root.appendChild(second);
    expect(uniqueSelector(first, root)).toBeNull();
  });
});

describe("route-scoped notices", () => {
  test("literal, :param and *wildcard paths decide whether a page skips the fetch", () => {
    expect(routeMatches("/", "/")).toBe(true);
    expect(routeMatches("/about", "/about")).toBe(true);
    expect(routeMatches("/about/", "/about")).toBe(true);
    expect(routeMatches("/", "/about")).toBe(false);
    expect(routeMatches("/about", "/")).toBe(false);
    expect(routeMatches("/posts/42", "/posts/:id")).toBe(true);
    expect(routeMatches("/posts/42/edit", "/posts/:id/edit")).toBe(true);
    expect(routeMatches("/posts/42/edit", "/posts/:id")).toBe(false);
    expect(routeMatches("/posts", "/posts/:id")).toBe(false);
    expect(routeMatches("/files/a/b/c", "/files/*rest")).toBe(true);
    expect(routeMatches("/files", "/files/*rest")).toBe(true);
    expect(routeMatches("/other", "/files/*rest")).toBe(false);
    expect(routeMatches("/about", "about")).toBe(false);
    expect(routeMatches("/about", 42)).toBe(false);
  });
});

describe("stylesheet lane", () => {
  const originalLocation = Object.getOwnPropertyDescriptor(globalThis, "location");
  const originalDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
  const originalWindow = Object.getOwnPropertyDescriptor(globalThis, "window");

  function setLocation(href) {
    const url = new URL(href);
    Object.defineProperty(globalThis, "location", {
      value: { href: url.href, origin: url.origin, pathname: url.pathname },
      configurable: true,
      writable: true,
    });
  }

  function setDocument(root) {
    Object.defineProperty(globalThis, "document", {
      value: root,
      configurable: true,
      writable: true,
    });
  }

  function setWindow(view) {
    Object.defineProperty(globalThis, "window", {
      value: view,
      configurable: true,
      writable: true,
    });
  }

  function restoreWindow() {
    if (originalWindow) Object.defineProperty(globalThis, "window", originalWindow);
    else delete globalThis.window;
  }

  afterAll(() => {
    if (originalLocation) Object.defineProperty(globalThis, "location", originalLocation);
    else delete globalThis.location;
    if (originalDocument) Object.defineProperty(globalThis, "document", originalDocument);
    else delete globalThis.document;
    restoreWindow();
  });

  test("same-origin stylesheet links are cache-busted with the generation", () => {
    setLocation("http://localhost:3000/page");
    const root = element("HTML");
    const link = element("LINK", { rel: "stylesheet", href: "/app.css" });
    link.href = "/app.css";
    const second = element("LINK", { rel: "stylesheet alternate", href: "http://localhost:3000/print.css?v=2" });
    second.href = "http://localhost:3000/print.css?v=2";
    root.appendChild(link);
    root.appendChild(second);
    setDocument(root);

    expect(swapStyles(3)).toBe(true);
    expect(link.href).toBe("http://localhost:3000/app.css?__hotreload=3");
    expect(second.href).toBe("http://localhost:3000/print.css?v=2&__hotreload=3");
    expect(swapStyles(4)).toBe(true);
    expect(link.href).toBe("http://localhost:3000/app.css?__hotreload=4");
    expect(second.href).toBe("http://localhost:3000/print.css?v=2&__hotreload=4");
  });

  test("the old stylesheet stays active until the replacement loads", () => {
    setLocation("http://localhost:3000/page");
    const root = element("HTML");
    root.createElement = (tag) => element(tag);
    const link = element("LINK", { rel: "stylesheet", href: "/app.css", media: "screen" });
    link.href = "/app.css";
    root.appendChild(link);
    setDocument(root);

    expect(swapStyles(5)).toBe(true);
    expect(root.children.length).toBe(2);
    const replacement = root.children[1];
    expect(replacement.getAttribute("rel")).toBe("stylesheet");
    expect(replacement.getAttribute("media")).toBe("screen");
    expect(replacement.getAttribute("href")).toBe(
      "http://localhost:3000/app.css?__hotreload=5",
    );
    expect(replacement.hasAttribute("integrity")).toBe(false);
    expect(root.children).toContain(link);

    replacement.dispatchEvent({ type: "load" });
    expect(root.children).toEqual([replacement]);
    expect(link.parentNode).toBe(null);
  });

  test("overlapping stylesheet generations leave one link per stylesheet", () => {
    setLocation("http://localhost:3000/page");
    const root = element("HTML");
    root.createElement = (tag) => element(tag);
    const screen = element("LINK", { rel: "stylesheet", href: "/app.css", media: "screen" });
    screen.href = "/app.css";
    const print = element("LINK", { rel: "stylesheet", href: "/app.css", media: "print" });
    print.href = "/app.css";
    root.appendChild(screen);
    root.appendChild(print);
    setDocument(root);
    const timers = [];
    const frames = [];
    setWindow({
      setTimeout(fn) {
        timers.push(fn);
        return timers.length;
      },
      requestAnimationFrame(fn) {
        frames.push(fn);
        return frames.length;
      },
    });
    try {
      expect(swapStyles(5)).toBe(true);
      expect(root.children.filter((node) => node.nodeName === "LINK").length).toBe(4);
      expect(swapStyles(6)).toBe(true);
      const current = root.children.filter(
        (node) =>
          node.nodeName === "LINK" &&
          node.getAttribute("href").includes("__hotreload=6"),
      );
      expect(current.length).toBe(2);
      for (const node of root.children.slice()) {
        if (
          node.nodeName === "LINK" &&
          node.getAttribute("href").includes("__hotreload=5")
        ) {
          node.dispatchEvent({ type: "load" });
        }
      }
      for (const node of current) node.dispatchEvent({ type: "load" });
      while (frames.length > 0) frames.shift()();
      for (const fn of timers.slice()) fn();
      const links = root.children.filter((node) => node.nodeName === "LINK");
      expect(links).toEqual(current);
      expect(new Set(links.map((node) => node.getAttribute("media")))).toEqual(
        new Set(["screen", "print"]),
      );
    } finally {
      restoreWindow();
    }
  });

  test("shadow roots, cross-origin links, SRI links and link-less pages reload", () => {
    setLocation("http://localhost:3000/page");

    const linkless = element("HTML");
    linkless.appendChild(element("STYLE", {}, [text("p{}")]));
    setDocument(linkless);
    expect(swapStyles(1)).toBe(false);

    const shadow = element("HTML");
    const link = element("LINK", { rel: "stylesheet", href: "/app.css" });
    link.href = "/app.css";
    shadow.appendChild(link);
    const host = element("DIV");
    host.shadowRoot = {};
    shadow.appendChild(host);
    setDocument(shadow);
    expect(swapStyles(1)).toBe(false);
    expect(link.href).toBe("/app.css");

    const crossOrigin = element("HTML");
    const cdn = element("LINK", { rel: "stylesheet", href: "https://cdn.example.com/app.css" });
    cdn.href = "https://cdn.example.com/app.css";
    crossOrigin.appendChild(cdn);
    setDocument(crossOrigin);
    expect(swapStyles(1)).toBe(false);
    expect(cdn.href).toBe("https://cdn.example.com/app.css");

    const sri = element("HTML");
    const integrity = element("LINK", {
      rel: "stylesheet",
      href: "/app.css",
      integrity: "sha384-abc",
    });
    integrity.href = "/app.css";
    sri.appendChild(integrity);
    setDocument(sri);
    expect(swapStyles(1)).toBe(false);
    expect(integrity.href).toBe("/app.css");
  });
});

describe("cancellable streamed reload transaction", () => {
  function makeReloadHarness(initial = "v0") {
    const state = {
      dom: initial,
      baseline: initial,
      generation: 0,
      writes: [],
      swaps: 0,
      progress: [],
    };
    const start = (options = {}) => {
      const source = options.source === undefined ? "v1" : options.source;
      const read =
        options.read ||
        (async () => source);
      const transform =
        options.transform ||
        (async (raw) => {
          await Promise.resolve();
          return raw;
        });
      const write =
        options.write ||
        ((staged) => {
          state.dom = staged;
          state.writes.push(staged);
          return staged;
        });
      const swap =
        options.swap ||
        ((staged) => {
          state.baseline = staged;
          state.generation += 1;
          state.swaps += 1;
        });
      return startReloadTransaction({
        id: options.id,
        generation: options.generation,
        controller: options.controller,
        onProgress: (event) => {
          state.progress.push(event);
          if (options.onProgress) options.onProgress(event);
        },
        read,
        transform,
        write,
        swap,
      });
    };
    return { state, start };
  }

  test("the stage order is read, transform, write, swap", () => {
    expect(RELOAD_STAGES).toEqual(["read", "transform", "write", "swap"]);
  });

  test("progress events carry the id, generation, stage and state for every stage", async () => {
    const { state, start } = makeReloadHarness("before");
    const handle = start({ id: 7, generation: 3, source: "after" });
    const result = await handle.promise;
    expect(result).toEqual({
      status: "completed",
      id: 7,
      generation: 3,
      stage: "swap",
    });
    expect(
      state.progress.map(
        (event) => `${event.id}:${event.generation}:${event.stage}:${event.state}`,
      ),
    ).toEqual([
      "7:3:read:start",
      "7:3:read:done",
      "7:3:transform:start",
      "7:3:transform:done",
      "7:3:write:start",
      "7:3:write:done",
      "7:3:swap:start",
      "7:3:swap:done",
    ]);
    const first = Number(state.progress[0].tag.split(":").at(-1));
    const expectedTags = state.progress.map(
      (event, index) => `r7:g3:${event.stage}:${first + index}`,
    );
    expect(state.progress.map((event) => event.tag)).toEqual(expectedTags);
    expect(state.progress.every((event) => /^r7:g3:[a-z]+:\d+$/.test(event.tag))).toBe(true);
  });

  test("progress tags keep a monotonic counter across reloads", async () => {
    const { state, start } = makeReloadHarness("before");
    await start({ id: 1, generation: 1, source: "one" }).promise;
    await start({ id: 2, generation: 2, source: "two" }).promise;
    const tags = state.progress.map((event) => event.tag);
    const counters = tags.map((tag) => Number(tag.split(":").at(-1)));
    expect(tags[0]).toMatch(/^r1:g1:read:\d+$/);
    expect(tags[8]).toMatch(/^r2:g2:read:\d+$/);
    expect(counters).toEqual(counters.map((_, index) => counters[0] + index));
    expect(tags.every((tag) => /^r\d+:g\d+:[a-z]+:\d+$/.test(tag))).toBe(true);
  });

  test("the reload fast path has no OS-specific branch", () => {
    const source = readFileSync(new URL("../src/live.js", import.meta.url), "utf8");
    expect(source).not.toMatch(/process\.platform|navigator\.platform|os\.platform|win32|darwin/);
  });

  test("cancel before the write stops at write and leaves the DOM and baseline untouched", async () => {
    const { state, start } = makeReloadHarness("before");
    let handle;
    handle = start({
      onProgress: (event) => {
        if (event.stage === "write" && event.state === "start") {
          handle.cancel("before-write");
        }
      },
    });
    const result = await handle.promise;
    expect(result.status).toBe("cancelled");
    expect(result.stage).toBe("write");
    expect(result.reason).toBe("before-write");
    expect(state.dom).toBe("before");
    expect(state.baseline).toBe("before");
    expect(state.generation).toBe(0);
    expect(state.writes).toEqual([]);
    expect(state.swaps).toBe(0);
    expect(state.progress.map((event) => `${event.stage}:${event.state}`)).toEqual([
      "read:start",
      "read:done",
      "transform:start",
      "transform:done",
      "write:start",
      "write:cancelled",
    ]);
    expect(handle.job.signal.aborted).toBe(true);
    expect(handle.cancel("again")).toBe(false);
  });

  test("cancel after the swap is refused and the committed reload stays whole", async () => {
    const { state, start } = makeReloadHarness("before");
    let handle;
    let cancelInSwap = null;
    handle = start({
      write: (staged) => {
        state.dom = staged;
        state.writes.push(staged);
        return staged;
      },
      swap: (staged) => {
        state.baseline = staged;
        state.generation += 1;
        state.swaps += 1;
        cancelInSwap = handle.cancel("after-swap");
      },
    });
    const result = await handle.promise;
    expect(result.status).toBe("completed");
    expect(cancelInSwap).toBe(false);
    expect(handle.cancel("late")).toBe(false);
    expect(state.dom).toBe("v1");
    expect(state.baseline).toBe("v1");
    expect(state.generation).toBe(1);
    expect(state.writes).toEqual(["v1"]);
    expect(state.swaps).toBe(1);
    expect(state.progress.some((event) => event.state === "cancelled")).toBe(false);
    expect(state.progress.slice(-4).map((event) => `${event.stage}:${event.state}`)).toEqual([
      "write:start",
      "write:done",
      "swap:start",
      "swap:done",
    ]);
  });

  test("cancel during the streamed transform stops before write and releases its signal", async () => {
    const { state, start } = makeReloadHarness("before");
    const controller = new AbortController();
    let abortCount = 0;
    controller.signal.addEventListener("abort", () => {
      abortCount += 1;
    });
    let markStarted;
    const started = new Promise((resolve) => {
      markStarted = resolve;
    });
    const handle = start({
      controller,
      transform: async (raw, job) => {
        markStarted();
        await new Promise((resolve) => {
          if (job.signal.aborted) resolve();
          else job.signal.addEventListener("abort", resolve, { once: true });
        });
        return raw + "|transformed";
      },
    });
    await started;
    expect(state.progress.map((event) => `${event.stage}:${event.state}`)).toEqual([
      "read:start",
      "read:done",
      "transform:start",
    ]);
    expect(handle.cancel("mid-transform")).toBe(true);
    const result = await handle.promise;
    expect(result.status).toBe("cancelled");
    expect(result.stage).toBe("transform");
    expect(abortCount).toBe(1);
    expect(handle.job.signal.aborted).toBe(true);
    expect(state.dom).toBe("before");
    expect(state.baseline).toBe("before");
    expect(state.writes).toEqual([]);
    expect(state.swaps).toBe(0);
    expect(state.progress.map((event) => `${event.stage}:${event.state}`)).toEqual([
      "read:start",
      "read:done",
      "transform:start",
      "transform:cancelled",
    ]);
  });

  test("a cancel followed by a fresh reload applies the patch once", async () => {
    const { state, start } = makeReloadHarness("before");
    let firstStarted;
    const started = new Promise((resolve) => {
      firstStarted = resolve;
    });
    const first = start({
      id: 1,
      transform: async (raw, job) => {
        const staged = raw + "|patch";
        firstStarted();
        await new Promise((resolve) => {
          if (job.signal.aborted) resolve();
          else job.signal.addEventListener("abort", resolve, { once: true });
        });
        return staged;
      },
    });
    await started;
    expect(first.cancel("mid-transform")).toBe(true);
    const firstResult = await first.promise;
    expect(firstResult.status).toBe("cancelled");
    expect(state.dom).toBe("before");
    expect(state.baseline).toBe("before");
    expect(state.writes).toEqual([]);
    expect(state.swaps).toBe(0);

    const second = start({
      id: 2,
      source: "before",
      transform: async (raw) => {
        await Promise.resolve();
        return raw + "|patch";
      },
    });
    const secondResult = await second.promise;
    expect(secondResult.status).toBe("completed");
    expect(state.dom).toBe("before|patch");
    expect(state.baseline).toBe("before|patch");
    expect(state.generation).toBe(1);
    expect(state.writes).toEqual(["before|patch"]);
    expect(state.swaps).toBe(1);
    expect(state.progress.filter((event) => event.state === "cancelled").length).toBe(1);
  });

  test("two cancels in a row are idempotent and a later reload still works", async () => {
    const { state, start } = makeReloadHarness("before");
    const controller = new AbortController();
    let abortCount = 0;
    controller.signal.addEventListener("abort", () => {
      abortCount += 1;
    });
    let readStarted;
    const started = new Promise((resolve) => {
      readStarted = resolve;
    });
    const first = start({
      controller,
      read: (job) => {
        readStarted();
        return new Promise((resolve) => {
          if (job.signal.aborted) resolve("late");
          else job.signal.addEventListener("abort", () => resolve("late"), { once: true });
        });
      },
    });
    await started;
    expect(first.cancel("first")).toBe(true);
    expect(first.cancel("second")).toBe(false);
    const result = await first.promise;
    expect(result.status).toBe("cancelled");
    expect(result.stage).toBe("read");
    expect(abortCount).toBe(1);
    expect(first.cancel("third")).toBe(false);
    expect(state.progress.filter((event) => event.state === "cancelled").length).toBe(1);
    expect(state.dom).toBe("before");
    expect(state.baseline).toBe("before");
    expect(state.writes).toEqual([]);

    const fresh = start({ id: 2, source: "after" });
    const freshResult = await fresh.promise;
    expect(freshResult.status).toBe("completed");
    expect(state.dom).toBe("after");
    expect(state.baseline).toBe("after");
    expect(state.writes).toEqual(["after"]);
    expect(state.swaps).toBe(1);
  });
});

describe("trace save helper", () => {
  test("the save name uses the newest reload id in the trace", () => {
    expect(
      traceSaveInfo({
        events: [
          { reload_id: 1, tag: "r1:g1:change:1" },
          { reload_id: 2, tag: "r2:g2:report:5" },
        ],
      }),
    ).toEqual({ filename: "hotreload-trace-r2.json", reloadId: 2 });
    expect(
      traceSaveInfo({ events: [{ tag: "r7:g3:style:1" }] }),
    ).toEqual({ filename: "hotreload-trace-r7.json", reloadId: 7 });
    expect(traceSaveInfo({ events: [] })).toEqual({ filename: null, reloadId: null });
  });

  test("a broken tag does not break the file name and falls back to r0", () => {
    expect(traceSaveInfo({ events: [{ tag: "broken" }] })).toEqual({
      filename: "hotreload-trace-r0.json",
      reloadId: 0,
    });
    expect(parseTraceTag("r2:g5:style:9")).toEqual({
      reloadId: 2,
      generation: 5,
      stage: "style",
      counter: 9,
    });
    expect(parseTraceTag("broken")).toBeNull();
  });
});

describe("client marker", () => {
  test("the style text marker is exported for the server to replace", () => {
    expect(STYLE_TEXT).toBe("__HOTRELOAD_STYLE__");
  });
});

// The shared fixture is the single source of cases for the real live.js
// changePlan table and the AnTT model. The AnTT side below reads the model
// equations from ChangePlan.antt and evaluates the table for each fixture input,
// so a branch change in either the JS or the model fails this test.
function anttStripComments(source) {
  return source.replace(/--[^\n]*/g, "");
}

function anttTokenize(text) {
  const tokens = [];
  let index = 0;
  while (index < text.length) {
    const char = text[index];
    if (/\s/.test(char)) {
      index += 1;
      continue;
    }
    if (char === "(" || char === ")" || char === "=") {
      tokens.push(char);
      index += 1;
      continue;
    }
    const match = /^[A-Za-z_][A-Za-z0-9_.-]*/.exec(text.slice(index));
    if (!match) throw new Error(`AnTT table tokenizer stopped at ${JSON.stringify(text.slice(index, index + 20))}`);
    tokens.push(match[0]);
    index += match[0].length;
  }
  return tokens;
}

function anttParseTerm(tokens, state) {
  const token = tokens[state.index];
  if (token === undefined) throw new Error("AnTT table ended where a term was expected");
  if (token === ")" || token === "=") throw new Error(`Unexpected AnTT token ${token}`);
  if (token === "(") {
    state.index += 1;
    const term = anttParseApplication(tokens, state, ")");
    if (tokens[state.index] !== ")") throw new Error("AnTT table has an unclosed group");
    state.index += 1;
    return term;
  }
  state.index += 1;
  return { kind: "atom", name: token };
}

function anttParseApplication(tokens, state, endToken) {
  const terms = [];
  while (state.index < tokens.length && tokens[state.index] !== endToken) {
    terms.push(anttParseTerm(tokens, state));
  }
  if (terms.length === 0) throw new Error("AnTT table has an empty application");
  if (terms.length === 1) return terms[0];
  return { kind: "app", head: terms[0], args: terms.slice(1) };
}

function anttParseEquation(equation) {
  const equals = equation.indexOf("=");
  if (equals < 0) throw new Error(`AnTT equation has no equals sign: ${equation}`);
  const lhs = anttTokenize(equation.slice(0, equals));
  const name = lhs.shift();
  if (!name || lhs.length === 0) throw new Error(`AnTT equation has no patterns: ${equation}`);
  const patterns = anttParseTermList(lhs);
  const rhsTokens = anttTokenize(equation.slice(equals + 1));
  const state = { index: 0 };
  const rhs = anttParseApplication(rhsTokens, state, undefined);
  if (state.index !== rhsTokens.length) throw new Error(`AnTT equation has trailing tokens: ${equation}`);
  return { name, patterns, rhs };
}

function anttParseTermList(tokens) {
  const state = { index: 0 };
  const terms = [];
  while (state.index < tokens.length) terms.push(anttParseTerm(tokens, state));
  return terms;
}

function anttExtractEquations(cleanedSource, name) {
  const lines = cleanedSource.split("\n");
  const signature = lines.findIndex((line) => new RegExp(`^${name}\\s*:`).test(line));
  if (signature < 0) throw new Error(`AnTT table has no ${name} signature`);
  const equations = [];
  let current = null;
  for (let index = signature + 1; index < lines.length; index += 1) {
    const line = lines[index];
    if (line.trim() === "") continue;
    if (/^\S/.test(line)) {
      if (new RegExp(`^${name}\\s`).test(line)) {
        if (current !== null) equations.push(current);
        current = line;
        continue;
      }
      break;
    }
    if (current !== null) current += ` ${line.trim()}`;
  }
  if (current !== null) equations.push(current);
  if (equations.length === 0) throw new Error(`AnTT table has no equations for ${name}`);
  return equations.map(anttParseEquation);
}

function anttParseConstructors(cleanedSource) {
  const constructors = new Set();
  const lines = cleanedSource.split("\n");
  let inData = false;
  for (const line of lines) {
    if (/^data\s+/.test(line)) {
      inData = true;
      continue;
    }
    if (!inData) continue;
    if (/^\S/.test(line)) {
      inData = false;
      continue;
    }
    if (line.trim() === "") continue;
    const beforeColon = line.split(":")[0];
    for (const constructor of beforeColon.trim().split(/\s+/)) {
      if (constructor) constructors.add(constructor);
    }
  }
  return constructors;
}

function anttParseModel(source) {
  const cleaned = anttStripComments(source.replace(/\r\n/g, "\n"));
  const constructors = anttParseConstructors(cleaned);
  const definitions = new Map([
    ["pick", anttExtractEquations(cleaned, "pick")],
    ["withBaselineReason", anttExtractEquations(cleaned, "withBaselineReason")],
    ["changePlan", anttExtractEquations(cleaned, "changePlan")],
  ]);

  function matchPattern(pattern, value, bindings) {
    if (pattern.kind === "atom") {
      if (constructors.has(pattern.name)) return value === pattern.name;
      if (Object.prototype.hasOwnProperty.call(bindings, pattern.name)) {
        return bindings[pattern.name] === value;
      }
      bindings[pattern.name] = value;
      return true;
    }
    if (pattern.kind === "app" && pattern.head.kind === "atom" && constructors.has(pattern.head.name)) {
      if (!Array.isArray(value) || value[0] !== pattern.head.name || value.length !== pattern.args.length + 1) {
        return false;
      }
      return pattern.args.every((arg, index) => matchPattern(arg, value[index + 1], bindings));
    }
    throw new Error(`Unsupported AnTT pattern: ${JSON.stringify(pattern)}`);
  }

  function evaluateTerm(term, env) {
    if (term.kind === "atom") {
      if (Object.prototype.hasOwnProperty.call(env, term.name)) return env[term.name];
      if (term.name.includes(".")) {
        const [base, ...fields] = term.name.split(".");
        let value = env[base];
        for (const field of fields) {
          if (value === null || typeof value !== "object" || !(field in value)) {
            throw new Error(`AnTT field ${term.name} is not bound`);
          }
          value = value[field];
        }
        return value;
      }
      return term.name;
    }
    if (term.kind === "app" && term.head.kind === "atom") {
      const args = term.args.map((arg) => evaluateTerm(arg, env));
      if (definitions.has(term.head.name)) return call(term.head.name, args);
      return [term.head.name, ...args];
    }
    throw new Error(`Unsupported AnTT term: ${JSON.stringify(term)}`);
  }

  function call(name, args) {
    for (const equation of definitions.get(name)) {
      if (equation.patterns.length !== args.length) continue;
      const bindings = {};
      if (equation.patterns.every((pattern, index) => matchPattern(pattern, args[index], bindings))) {
        return evaluateTerm(equation.rhs, bindings);
      }
    }
    throw new Error(`No AnTT equation for ${name}(${JSON.stringify(args)})`);
  }

  function evaluateChangePlan(change, normalized) {
    const changeConstructor =
      {
        style: "c-style",
        "markup-style": "c-markup-style",
        markup: "c-markup",
        build: "c-build",
        asset: "c-asset",
      }[change] || "c-other";
    let baselineReason;
    if (normalized.baselineReason === null || normalized.baselineReason === undefined) {
      baselineReason = "br-none";
    } else if (normalized.baselineReason === "baseline-race" || normalized.baselineReason === "no-baseline-stamp") {
      baselineReason = ["br-some", `r-${normalized.baselineReason}`];
    } else {
      throw new Error(`Unsupported baselineReason in fixture: ${normalized.baselineReason}`);
    }
    const options = {
      styleSwappable: normalized.styleSwappable ? "flag-on" : "flag-off",
      routeSkipped: normalized.routeSkipped ? "flag-on" : "flag-off",
      hasDom: normalized.hasDom ? "flag-on" : "flag-off",
      hasBaseline: normalized.hasBaseline ? "flag-on" : "flag-off",
      baselineReason,
    };
    const outcome = call("changePlan", [changeConstructor, options]);
    if (Array.isArray(outcome) && outcome.length === 2) {
      if (outcome[0] === "act" && outcome[1].startsWith("a-")) return { action: outcome[1].slice(2) };
      if (outcome[0] === "reload" && outcome[1].startsWith("r-")) return { reload: outcome[1].slice(2) };
    }
    throw new Error(`Unexpected AnTT outcome: ${JSON.stringify(outcome)}`);
  }

  return { evaluateChangePlan };
}

function extractLiveChangePlan(source) {
  const normalized = source.replace(/\r\n/g, "\n");
  const marker = "  function changePlan(change, options) {";
  const start = normalized.indexOf(marker);
  if (start < 0) throw new Error("live.js does not define changePlan");
  let depth = 0;
  let seen = false;
  for (let index = start; index < normalized.length; index += 1) {
    if (normalized[index] === "{") {
      depth += 1;
      seen = true;
    } else if (normalized[index] === "}") {
      depth -= 1;
      if (seen && depth === 0) return normalized.slice(start, index + 1);
    }
  }
  throw new Error("live.js changePlan has unbalanced braces");
}

function sha256Text(text) {
  return createHash("sha256").update(text.replace(/\r\n/g, "\n")).digest("hex");
}

describe("changePlan shared fixture against live.js and AnTT", () => {
  const fixture = JSON.parse(readFileSync(new URL("./fixtures/change-plan-cases.json", import.meta.url), "utf8"));
  const liveSource = readFileSync(new URL("../src/live.js", import.meta.url), "utf8").replace(/\r\n/g, "\n");
  const anttSource = readFileSync(new URL("../../../verification/antt/src/ChangePlan.antt", import.meta.url), "utf8").replace(/\r\n/g, "\n");
  const antt = anttParseModel(anttSource);

  test("the fixture pins live.js changePlan and the AnTT source", () => {
    expect(sha256Text(extractLiveChangePlan(liveSource))).toBe(fixture.source.liveJsChangePlanSha256);
    expect(sha256Text(anttSource)).toBe(fixture.source.anttSha256);
    expect(anttSource).toContain(fixture.source.liveJsChangePlanSha256);
  });

  test("the fixture covers every change and branch option combination exactly once", () => {
    const { changes, styleSwappable, routeSkipped, hasDom, hasBaseline, baselineReason } = fixture.axes;
    expect(changes).toEqual(["style", "markup-style", "markup", "build", "asset", "other"]);
    expect(styleSwappable).toEqual([false, true]);
    expect(routeSkipped).toEqual([false, true]);
    expect(hasDom).toEqual([false, true]);
    expect(hasBaseline).toEqual([false, true]);
    expect(baselineReason).toEqual([null, "no-baseline-stamp", "baseline-race"]);
    expect(fixture.cases).toHaveLength(changes.length * 2 * 2 * 2 * 2 * baselineReason.length);

    const seen = new Set();
    for (const entry of fixture.cases) {
      expect(Object.keys(entry.options).sort()).toEqual(["baselineReason", "hasBaseline", "hasDom", "routeSkipped", "styleSwappable"]);
      const key = JSON.stringify([
        entry.change,
        entry.options.styleSwappable,
        entry.options.routeSkipped,
        entry.options.hasDom,
        entry.options.hasBaseline,
        entry.options.baselineReason,
      ]);
      expect(seen.has(key)).toBe(false);
      seen.add(key);
    }
    for (const change of changes) {
      for (const style of styleSwappable) {
        for (const route of routeSkipped) {
          for (const dom of hasDom) {
            for (const baseline of hasBaseline) {
              for (const reason of baselineReason) {
                expect(seen.has(JSON.stringify([change, style, route, dom, baseline, reason]))).toBe(true);
              }
            }
          }
        }
      }
    }
    expect(seen.size).toBe(fixture.cases.length);
  });

  test("real live.js changePlan matches every matrix case", () => {
    for (const entry of fixture.cases) {
      const label = `${entry.change} ${JSON.stringify(entry.options)}`;
      expect({ label, outcome: changePlan(entry.change, entry.options) }).toEqual({ label, outcome: entry.expected });
    }
  });

  test("the AnTT table matches every matrix case", () => {
    for (const entry of fixture.cases) {
      const label = `${entry.change} ${JSON.stringify(entry.options)}`;
      expect({ label, outcome: antt.evaluateChangePlan(entry.change, entry.options) }).toEqual({ label, outcome: entry.expected });
    }
  });

  test("live.js defaulting and truthiness rules match the fixture and normalized AnTT options", () => {
    for (const entry of fixture.defaultingCases) {
      const actual = entry.omitOptions ? changePlan(entry.change) : changePlan(entry.change, entry.options);
      expect({ label: entry.name, outcome: actual }).toEqual({ label: entry.name, outcome: entry.expected });
      expect({ label: `AnTT: ${entry.name}`, outcome: antt.evaluateChangePlan(entry.change, entry.normalized) }).toEqual({
        label: `AnTT: ${entry.name}`,
        outcome: entry.expected,
      });
    }
  });
});
