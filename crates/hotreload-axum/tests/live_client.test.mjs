// Unit tests for the refresh client's state-preserving DOM patch. The client
// exports its pure tree functions when loaded as a CommonJS module; in a
// browser the same file runs the EventSource and overlay code instead.

import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { patchAttributes, patchNode, sameScript } = require("../src/live.js");

const ELEMENT_NODE = 1;
const TEXT_NODE = 3;

class FakeNode {
  constructor(nodeType, nodeName, data = "") {
    this.nodeType = nodeType;
    this.nodeName = nodeName;
    this.data = data;
    this.childNodes = [];
    this.attributes = [];
  }

  get textContent() {
    if (this.nodeType === TEXT_NODE) return this.data;
    return this.childNodes.map((child) => child.textContent).join("");
  }

  set textContent(value) {
    if (this.nodeType === TEXT_NODE) {
      this.data = value;
      return;
    }
    this.childNodes = [text(value)];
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
    this.childNodes.push(child);
    return child;
  }
}

function text(data) {
  return new FakeNode(TEXT_NODE, "#text", data);
}

function element(nodeName, attributes = {}, children = []) {
  const node = new FakeNode(ELEMENT_NODE, nodeName.toUpperCase());
  for (const [name, value] of Object.entries(attributes)) {
    node.setAttribute(name, value);
  }
  for (const child of children) {
    node.appendChild(child);
  }
  return node;
}

function clone(node) {
  const copy = new FakeNode(node.nodeType, node.nodeName, node.data);
  copy.attributes = node.attributes.map((attribute) => ({ ...attribute }));
  copy.childNodes = node.childNodes.map(clone);
  return copy;
}

function page(title, buttonText = "Clicked 0 times", count = "0") {
  return element("BODY", {}, [
    element("H1", {}, [text(title)]),
    element("BUTTON", { id: "count", "data-count": count }, [text(buttonText)]),
    element("SCRIPT", {}, [text("window.__clicks = 0;")]),
    element("P", { class: "lede" }, [text("A page")]),
  ]);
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

    expect(patchNode(live, before, after)).toBe(true);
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

    expect(patchNode(live, before, after)).toBe(true);
    expect(live.getAttribute("class")).toBe("new");
    expect(live.getAttribute("title")).toBe("script title");
    expect(live.hasAttribute("data-old")).toBe(false);
    expect(live.getAttribute("data-new")).toBe("added");
    expect(live.getAttribute("data-script")).toBe("kept");
  });

  test("a changed element type or child count needs a reload", () => {
    const before = page("Title");
    expect(patchNode(clone(before), before, page("Title"))).toBe(true);

    const added = clone(before);
    added.appendChild(element("P", {}, [text("new")]));
    expect(patchNode(clone(before), before, added)).toBe(false);

    const removed = clone(before);
    removed.childNodes.pop();
    expect(patchNode(clone(before), before, removed)).toBe(false);

    const renamed = clone(before);
    renamed.childNodes[0] = element("H2", {}, [text("Title")]);
    expect(patchNode(clone(before), before, renamed)).toBe(false);
  });

  test("a live DOM whose shape changed needs a reload", () => {
    const before = page("Title");
    const after = page("Title");
    const live = clone(before);
    live.appendChild(element("DIV", { id: "script-added" }, [text("added")]));
    expect(patchNode(live, before, after)).toBe(false);
  });

  test("an unchanged script stays; a changed script needs a reload", () => {
    const before = page("Title");
    const live = clone(before);
    const liveScript = live.childNodes[2];
    const after = page("Title");
    expect(patchNode(live, before, after)).toBe(true);
    expect(live.childNodes[2]).toBe(liveScript);

    const newText = clone(after);
    newText.childNodes[2].textContent = "window.__clicks = 10;";
    expect(patchNode(live, before, newText)).toBe(false);

    const newSource = clone(after);
    newSource.childNodes[2] = element("SCRIPT", { src: "/app.js" });
    expect(sameScript(after.childNodes[2], newSource.childNodes[2])).toBe(false);
    expect(patchNode(live, before, newSource)).toBe(false);
  });

  test("changed template contents need a reload and unchanged template contents stay", () => {
    const before = element("TEMPLATE");
    before.innerHTML = "<p>before</p>";
    const same = element("TEMPLATE");
    same.innerHTML = "<p>before</p>";
    const changed = element("TEMPLATE");
    changed.innerHTML = "<p>after</p>";
    const live = clone(before);
    live.innerHTML = before.innerHTML;

    expect(patchNode(live, before, same)).toBe(true);
    expect(patchNode(live, before, changed)).toBe(false);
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
  });
});
