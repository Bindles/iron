(() => {
  let seen = null;
  let seenSession = null;
  let restarting = false;
  let overlay = null;
  let badge = null;
  let dismissed = null;
  let currentError = null;
  let source = null;
  let polling = false;
  let watchdog = null;

  // baseline is the served HTML the live DOM was built from, with the
  // generation stamp the server injected into it. documentGeneration is the
  // generation that produced the live DOM.
  let baseline = null;
  let documentGeneration = null;
  let styleGuard = false;
  let watchdogMs = 25000;
  let activeReload = null;
  let reloadSerial = 0;
  let currentReloadId = 0;
  let traceCounter = 0;
  let clientState = "idle";
  const appliedReloads = [];

  const SCROLL_KEY = "__hotreload_scroll";
  const STATE_KEY = "__hotreload_state";
  const STYLE_ID = "__hotreload_style";
  // The server replaces this quoted marker with the JSON string of live.css,
  // so the style text element and the CSP style hash always match. Keep the
  // un-replaced guard split so the replacement cannot rewrite it into
  // `STYLE_TEXT === STYLE_TEXT`.
  const STYLE_PLACEHOLDER = "__HOTRELOAD_" + "STYLE__";
  const STYLE_TEXT = "__HOTRELOAD_STYLE__";
  const BUILD_TITLE = "Build failed — the old page is still serving.";
  const BUILD_NOTE = "Fix the error and save. This page reloads when the build succeeds.";
  const RUNTIME_TITLE = "Runtime error — the server is still serving.";
  const RUNTIME_NOTE = "The page stays loaded while the server keeps running. Fix the error and save to rebuild.";

  // Every reason a generation can reload the page. The server validates a
  // report against the same set and shows the last reason in its status.
  const RELOAD_REASONS = [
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

  // One reload streams these stages in order: read the served HTML, transform
  // it into a validated plan, write the live DOM, then swap the baseline and
  // generation. A cancel is honoured until the write starts.
  const RELOAD_STAGES = ["read", "transform", "write", "swap"];

  // Every reload progress event carries a short trace tag with the reload id,
  // generation, stage and a per-page monotonic counter. The server uses the
  // same shape for its trace ring and log lines.
  function nextTraceTag(reloadId, generation, stage) {
    traceCounter += 1;
    const id = typeof reloadId === "number" ? reloadId : 0;
    const gen = typeof generation === "number" ? generation : 0;
    return `r${id}:g${gen}:${stage}:${traceCounter}`;
  }

  function parseTraceTag(tag) {
    if (typeof tag !== "string") return null;
    const match = /^r(\d+):g(\d+):([a-z0-9-]+):(\d+)$/.exec(tag);
    if (!match) return null;
    return {
      reloadId: Number(match[1]),
      generation: Number(match[2]),
      stage: match[3],
      counter: Number(match[4]),
    };
  }

  // Name the saved trace file after the newest reload id in the trace.
  function traceSaveInfo(trace) {
    const events = trace && Array.isArray(trace.events) ? trace.events : [];
    if (events.length === 0) return { filename: null, reloadId: null };
    let reloadId = null;
    for (let index = events.length - 1; index >= 0 && reloadId === null; index -= 1) {
      const event = events[index];
      if (!event || typeof event !== "object") continue;
      if (
        typeof event.reload_id === "number" &&
        Number.isInteger(event.reload_id) &&
        event.reload_id >= 0
      ) {
        reloadId = event.reload_id;
        break;
      }
      const parsed = parseTraceTag(event.tag);
      if (parsed) reloadId = parsed.reloadId;
    }
    if (reloadId === null) reloadId = 0;
    return { filename: `hotreload-trace-r${reloadId}.json`, reloadId };
  }

  // The live client lifecycle model, written down in one place. The Bun
  // state-machine fuzzer in tests/live_fuzz.test.mjs steps this table beside
  // the shipped browser code and compares the real state after every event.
  const LIVE_STATES = [
    "idle",
    "connecting",
    "streaming",
    "dropping",
    "reloading",
    "cancelled",
    "applied",
  ];
  const LIVE_EVENTS = [
    "connect",
    "open",
    "status",
    "change",
    "style-change",
    "stale-change",
    "complete",
    "cancel",
    "drop",
    "poll-status",
    "poll-change",
    "poll-timer",
    "style-load",
    "late-open",
    "late-change",
  ];
  const LIVE_TRANSITIONS = {
    idle: { connect: "connecting" },
    connecting: {
      open: "streaming",
      status: "streaming",
      change: "reloading",
      "style-change": "streaming",
      "stale-change": "connecting",
      complete: "connecting",
      cancel: "connecting",
      drop: "dropping",
      "poll-status": "streaming",
      "poll-change": "reloading",
      "poll-timer": "connecting",
      "style-load": "connecting",
      "late-open": "connecting",
      "late-change": "connecting",
    },
    streaming: {
      open: "streaming",
      status: "streaming",
      change: "reloading",
      "style-change": "streaming",
      "stale-change": "streaming",
      complete: "streaming",
      cancel: "streaming",
      drop: "dropping",
      "poll-status": "streaming",
      "poll-change": "reloading",
      "poll-timer": "streaming",
      "style-load": "streaming",
      "late-open": "streaming",
      "late-change": "streaming",
    },
    dropping: {
      open: "dropping",
      status: "dropping",
      change: "dropping",
      "style-change": "dropping",
      "stale-change": "dropping",
      complete: "dropping",
      cancel: "dropping",
      drop: "dropping",
      "poll-status": "streaming",
      "poll-change": "reloading",
      "poll-timer": "dropping",
      "style-load": "dropping",
      "late-open": "dropping",
      "late-change": "dropping",
    },
    reloading: {
      open: "reloading",
      status: "reloading",
      change: "reloading",
      "style-change": "reloading",
      "stale-change": "reloading",
      complete: "applied",
      cancel: "cancelled",
      drop: "reloading",
      "poll-status": "reloading",
      "poll-change": "reloading",
      "poll-timer": "reloading",
      "style-load": "reloading",
      "late-open": "reloading",
      "late-change": "reloading",
    },
    cancelled: {
      open: "streaming",
      status: "streaming",
      change: "reloading",
      "style-change": "streaming",
      "stale-change": "cancelled",
      complete: "cancelled",
      cancel: "cancelled",
      drop: "dropping",
      "poll-status": "streaming",
      "poll-change": "reloading",
      "poll-timer": "cancelled",
      "style-load": "cancelled",
      "late-open": "cancelled",
      "late-change": "cancelled",
    },
    applied: {
      open: "streaming",
      status: "streaming",
      change: "reloading",
      "style-change": "streaming",
      "stale-change": "applied",
      complete: "applied",
      cancel: "applied",
      drop: "dropping",
      "poll-status": "streaming",
      "poll-change": "reloading",
      "poll-timer": "applied",
      "style-load": "applied",
      "late-open": "applied",
      "late-change": "applied",
    },
  };
  function nextLiveState(state, event) {
    const row = LIVE_TRANSITIONS[state];
    if (!row || !Object.prototype.hasOwnProperty.call(row, event)) return null;
    return row[event];
  }
  function markStreaming() {
    if (!activeReload) clientState = "streaming";
  }

  function ensureStyle() {
    if (!STYLE_TEXT || STYLE_TEXT === STYLE_PLACEHOLDER) return;
    if (document.getElementById(STYLE_ID)) return;
    const style = document.createElement("style");
    style.id = STYLE_ID;
    style.textContent = STYLE_TEXT;
    (document.head || document.documentElement).append(style);
  }

  let traceHelper = null;

  function ensureTraceHelper(tag) {
    if (typeof document === "undefined" || !document.documentElement) return;
    if (!traceHelper) {
      ensureStyle();
      traceHelper = document.createElement("div");
      traceHelper.id = "__hotreload_trace_helper";
      const save = document.createElement("button");
      save.id = "__hotreload_save_trace";
      save.type = "button";
      save.textContent = "Save trace";
      save.setAttribute("aria-label", "Save trace");
      save.addEventListener("click", () => {
        saveTrace(save);
      });
      traceHelper.append(save);
      document.documentElement.append(traceHelper);
    }
    if (typeof tag === "string" && tag.length > 0) {
      traceHelper.setAttribute("data-hr-trace-tag", tag);
    }
  }

  function saveTrace(button) {
    const feedback = (text) => {
      if (button && button.textContent !== undefined) button.textContent = text;
    };
    if (typeof fetch !== "function") {
      feedback("Save failed");
      return Promise.resolve({
        saved: false,
        filename: null,
        reloadId: null,
        error: "fetch unavailable",
      });
    }
    feedback("Saving…");
    return fetch("/__hotreload/trace", { cache: "no-store" })
      .then((response) => {
        if (!response || !response.ok) {
          throw new Error(`trace returned ${response ? response.status : "no response"}`);
        }
        return response.text();
      })
      .then((text) => {
        let trace = null;
        try {
          trace = JSON.parse(text);
        } catch (_) {
          throw new Error("trace was not JSON");
        }
        const info = traceSaveInfo(trace);
        if (!info.filename) {
          feedback("No trace");
          return {
            saved: false,
            filename: null,
            reloadId: null,
            bytes: text.length,
            reason: "no trace",
          };
        }
        const link = document.createElement("a");
        link.href = "/__hotreload/trace?save=1";
        link.download = info.filename;
        link.setAttribute("aria-label", "Save trace");
        if (link.style) link.style.display = "none";
        (document.body || document.documentElement).append(link);
        try {
          if (typeof link.click === "function") link.click();
          else if (typeof link.dispatchEvent === "function") {
            link.dispatchEvent({ type: "click" });
          }
        } finally {
          if (typeof link.remove === "function") link.remove();
        }
        feedback(`Saved r${info.reloadId}`);
        return {
          saved: true,
          filename: info.filename,
          reloadId: info.reloadId,
          bytes: text.length,
        };
      })
      .catch((error) => {
        feedback("Save failed");
        return {
          saved: false,
          filename: null,
          reloadId: null,
          error: String(error && error.message ? error.message : error),
        };
      });
  }

  function ensureOverlay() {
    if (overlay) return overlay;
    ensureStyle();
    overlay = document.createElement("div");
    overlay.id = "__hotreload_error";
    overlay.setAttribute("role", "alert");
    const title = document.createElement("div");
    title.id = "__hotreload_error_title";
    title.textContent = BUILD_TITLE;
    const body = document.createElement("pre");
    body.id = "__hotreload_error_text";
    const footer = document.createElement("div");
    footer.id = "__hotreload_error_note";
    footer.textContent = BUILD_NOTE;
    const actions = document.createElement("div");
    actions.id = "__hotreload_error_actions";
    const copy = document.createElement("button");
    copy.id = "__hotreload_copy";
    copy.type = "button";
    copy.textContent = "Copy";
    copy.setAttribute("aria-label", "Copy error");
    copy.addEventListener("click", () => {
      copyError().then(() => {
        copy.textContent = "Copied";
        window.setTimeout(() => { copy.textContent = "Copy"; }, 1200);
      }).catch(() => {});
    });
    const saveTraceButton = document.createElement("button");
    saveTraceButton.id = "__hotreload_error_save_trace";
    saveTraceButton.type = "button";
    saveTraceButton.textContent = "Save trace";
    saveTraceButton.setAttribute("aria-label", "Save trace");
    saveTraceButton.addEventListener("click", () => {
      saveTrace(saveTraceButton);
    });
    const close = document.createElement("button");
    close.id = "__hotreload_dismiss";
    close.type = "button";
    close.textContent = "Dismiss";
    close.setAttribute("aria-label", "Dismiss error");
    close.addEventListener("click", () => {
      dismissed = currentError;
      hideError();
    });
    actions.append(copy, saveTraceButton, close);
    overlay.append(title, body, footer, actions);
    document.documentElement.append(overlay);
    return overlay;
  }

  function fallbackCopy(text) {
    try {
      ensureStyle();
      const area = document.createElement("textarea");
      area.id = "__hotreload_copy_area";
      area.value = text;
      area.setAttribute("readonly", "");
      document.documentElement.append(area);
      area.select();
      const copied = document.execCommand("copy");
      area.remove();
      return copied ? Promise.resolve() : Promise.reject(new Error("copy failed"));
    } catch (error) {
      return Promise.reject(error);
    }
  }

  function copyError() {
    const text = currentError || "";
    if (typeof navigator !== "undefined" && navigator.clipboard && navigator.clipboard.writeText) {
      // A denied clipboard permission falls back to the selection copy, so
      // the Copy button also works in a strict-CSP or headless browser.
      return navigator.clipboard.writeText(text).catch(() => fallbackCopy(text));
    }
    return fallbackCopy(text);
  }

  function showError(error, titleText, noteText) {
    currentError = error;
    if (dismissed === error) return;
    const box = ensureOverlay();
    box.querySelector("#__hotreload_error_title").textContent = titleText;
    box.querySelector("#__hotreload_error_note").textContent = noteText;
    box.querySelector("#__hotreload_error_text").textContent = error;
  }

  function hideError() {
    if (overlay) {
      overlay.remove();
      overlay = null;
    }
  }

  function ensureBadge() {
    if (!badge) {
      ensureStyle();
      badge = document.createElement("div");
      badge.id = "__hotreload_badge";
      document.documentElement.append(badge);
    }
    return badge;
  }

  function showBadge(text) {
    ensureBadge().textContent = text;
  }

  let progressFocus = null;

  function showReloadProgress(stage) {
    // Keep the element the user was working in so hiding the Cancel button
    // returns focus after the click that cancelled the reload.
    const active = typeof document !== "undefined" ? document.activeElement : null;
    const insideBadge = active && badge && typeof badge.contains === "function" && badge.contains(active);
    if (
      active &&
      active !== document.body &&
      active !== document.documentElement &&
      !insideBadge &&
      (progressFocus === null || !progressFocus.isConnected)
    ) {
      progressFocus = active;
    }
    const element = ensureBadge();
    element.textContent = "";
    const label = document.createElement("span");
    label.id = "__hotreload_reload_step";
    label.textContent = `Reloading (${stage})…`;
    const cancel = document.createElement("button");
    cancel.id = "__hotreload_cancel";
    cancel.type = "button";
    cancel.textContent = "Cancel";
    cancel.setAttribute("aria-label", "Cancel reload");
    cancel.addEventListener("click", () => {
      cancelLiveReload("user");
    });
    element.append(label, cancel);
  }

  function hideReloadProgress() {
    try {
      if (badge && typeof badge.querySelector === "function" && badge.querySelector("#__hotreload_cancel")) {
        const target = progressFocus;
        progressFocus = null;
        hideBadge();
        if (target && target.isConnected && typeof target.focus === "function") {
          const active = typeof document !== "undefined" ? document.activeElement : null;
          if (!active || active === document.body || active === document.documentElement) {
            target.focus({ preventScroll: true });
          }
        }
      }
    } catch (_) {
      // The progress badge is best effort; the reload state stays correct.
    }
  }

  function hideBadge() {
    if (badge) {
      badge.remove();
      badge = null;
    }
  }

  function rememberScroll() {
    try {
      sessionStorage.setItem(SCROLL_KEY, String(window.scrollY || window.pageYOffset || 0));
    } catch (_) {
      // Storage can be blocked; a reload without a restore is still correct.
    }
  }

  function restoreScroll() {
    try {
      const saved = sessionStorage.getItem(SCROLL_KEY);
      if (saved === null) return;
      sessionStorage.removeItem(SCROLL_KEY);
      if ("scrollRestoration" in history) history.scrollRestoration = "manual";
      requestAnimationFrame(() => window.scrollTo(0, Number(saved) || 0));
    } catch (_) {
      // A blocked storage read leaves the browser's default scroll behavior.
    }
  }

  // -------------------------------------------------------------------------
  // Form, focus and selection snapshot for full reloads. Only safe fields with
  // a stable selector are kept: passwords, files and hidden inputs never are.
  // -------------------------------------------------------------------------

  function cssEscape(value) {
    if (typeof CSS !== "undefined" && CSS && typeof CSS.escape === "function") {
      return CSS.escape(String(value));
    }
    return String(value).replace(/[^a-zA-Z0-9_-]/g, (character) => `\\${character}`);
  }

  function attrEscape(value) {
    return String(value).replace(/\\/g, "\\\\").replace(/"/g, '\\"');
  }

  function safeField(element) {
    if (!element || element.nodeType !== 1) return false;
    const tag = String(element.tagName || "").toUpperCase();
    if (tag === "TEXTAREA" || tag === "SELECT") return true;
    if (tag !== "INPUT") return false;
    const type = String(element.type || "text").toLowerCase();
    return !["password", "file", "hidden", "submit", "button", "reset", "image"].includes(type);
  }

  function uniqueSelector(element, root) {
    if (!element || element.nodeType !== 1) return null;
    const doc = root || document;
    const tag = String(element.tagName || "").toLowerCase();
    if (!tag) return null;
    if (element.id) {
      const selector = `#${cssEscape(element.id)}`;
      try {
        if (doc.querySelectorAll(selector).length === 1) return selector;
      } catch (_) {
        // A selector the browser will not parse is not stable.
      }
    }
    const name = element.getAttribute && element.getAttribute("name");
    if (!name) return null;
    let selector = `${tag}[name="${attrEscape(name)}"]`;
    if (tag === "input") {
      const type = String(element.type || "text").toLowerCase();
      if (type === "radio" || type === "checkbox") {
        selector += `[value="${attrEscape(element.getAttribute("value") || "")}"]`;
      }
    }
    try {
      if (doc.querySelectorAll(selector).length === 1) return selector;
    } catch (_) {
      return null;
    }
    return null;
  }

  function captureState(root) {
    const doc = root || document;
    const snapshot = { fields: [] };
    let nodes = [];
    try {
      nodes = Array.from(doc.querySelectorAll("input, textarea, select"));
    } catch (_) {
      nodes = [];
    }
    for (const element of nodes) {
      if (!safeField(element)) continue;
      const selector = uniqueSelector(element, doc);
      if (!selector) continue;
      const tag = String(element.tagName || "").toUpperCase();
      const type = String(element.type || "").toLowerCase();
      try {
        if (tag === "SELECT") {
          if (element.multiple) {
            const values = Array.from(element.options || [])
              .filter((option) => option.selected)
              .map((option) => option.value);
            snapshot.fields.push({ s: selector, k: "multi", v: values });
          } else {
            snapshot.fields.push({ s: selector, k: "select", v: String(element.value ?? "") });
          }
        } else if (tag === "INPUT" && (type === "checkbox" || type === "radio")) {
          snapshot.fields.push({ s: selector, k: type, v: Boolean(element.checked) });
        } else {
          snapshot.fields.push({ s: selector, k: "value", v: String(element.value ?? "") });
        }
      } catch (_) {
        // One unreadable field must not lose the others.
      }
    }
    const active = doc.activeElement;
    if (active && active !== doc.body && active.nodeType === 1) {
      const selector = uniqueSelector(active, doc);
      if (selector) {
        snapshot.focus = selector;
        if (typeof active.selectionStart === "number" && typeof active.selectionEnd === "number") {
          snapshot.selection = {
            start: active.selectionStart,
            end: active.selectionEnd,
            direction: active.selectionDirection || "none",
          };
        }
      }
    }
    return snapshot;
  }

  function restoreState(snapshot, root) {
    const doc = root || document;
    if (!snapshot || typeof snapshot !== "object") return;
    const fields = Array.isArray(snapshot.fields) ? snapshot.fields : [];
    for (const field of fields) {
      if (!field || typeof field.s !== "string") continue;
      let element = null;
      try {
        element = doc.querySelector(field.s);
      } catch (_) {
        element = null;
      }
      if (!element || !safeField(element)) continue;
      try {
        if (field.k === "value") {
          element.value = field.v;
        } else if (field.k === "checkbox" || field.k === "radio") {
          element.checked = Boolean(field.v);
        } else if (field.k === "select") {
          element.value = field.v;
        } else if (field.k === "multi" && element.options) {
          const wanted = new Set(Array.isArray(field.v) ? field.v : []);
          for (const option of Array.from(element.options)) {
            option.selected = wanted.has(option.value);
          }
        }
      } catch (_) {
        // A removed or changed field is ignored.
      }
    }
    if (snapshot.focus) {
      let element = null;
      try {
        element = doc.querySelector(snapshot.focus);
      } catch (_) {
        element = null;
      }
      if (element && typeof element.focus === "function") {
        try {
          element.focus({ preventScroll: true });
        } catch (_) {
          try {
            element.focus();
          } catch (_) {
            // Focus is best effort.
          }
        }
        if (snapshot.selection && typeof element.setSelectionRange === "function") {
          try {
            element.setSelectionRange(
              snapshot.selection.start,
              snapshot.selection.end,
              snapshot.selection.direction,
            );
          } catch (_) {
            // Selection is best effort.
          }
        }
      }
    }
  }

  function rememberReloadState() {
    try {
      sessionStorage.setItem(SCROLL_KEY, String(window.scrollY || window.pageYOffset || 0));
      sessionStorage.setItem(STATE_KEY, JSON.stringify(captureState(document)));
    } catch (_) {
      // Storage can be blocked; a reload without a restore is still correct.
    }
  }

  function restoreReloadState() {
    try {
      const raw = sessionStorage.getItem(STATE_KEY);
      sessionStorage.removeItem(STATE_KEY);
      if (raw) restoreState(JSON.parse(raw), document);
    } catch (_) {
      // A broken snapshot must not stop the page from working.
    }
    restoreScroll();
  }

  // -------------------------------------------------------------------------
  // Stylesheet lane and inline style helpers
  // -------------------------------------------------------------------------

  // Rewrite same-origin stylesheet links with a cache-busting generation
  // query. Any shadow root, cross-origin link or SRI link cannot be
  // cache-busted safely, so the whole style lane falls back to a reload.
  function swapStyles(generation) {
    let links;
    try {
      for (const element of Array.from(document.querySelectorAll("*"))) {
        if (element.shadowRoot) return false;
      }
      links = Array.from(document.querySelectorAll('link[rel~="stylesheet"][href]'));
    } catch (_) {
      return false;
    }
    if (links.length === 0) return false;
    const absoluteUrl = (link) => {
      const raw =
        typeof link.href === "string" && link.href.length > 0
          ? link.href
          : link.getAttribute("href");
      return new URL(raw || "", location.href);
    };
    const withGeneration = (url) => {
      const next = new URL(url.href);
      next.searchParams.set("__hotreload", String(generation));
      return next.href;
    };
    const groupKey = (link, url) => {
      const base = new URL(url.href);
      base.searchParams.delete("__hotreload");
      const attributes = Array.from(link.attributes || [])
        .map((attribute) => [
          String(attribute.name || "").toLowerCase(),
          String(attribute.value),
        ])
        .filter(([name]) => name !== "href")
        .sort((left, right) => (left[0] < right[0] ? -1 : left[0] > right[0] ? 1 : 0));
      return `${base.href}|${JSON.stringify(attributes)}`;
    };
    const groups = new Map();
    for (const link of links) {
      if (link.hasAttribute("integrity")) return false;
      let url;
      try {
        url = absoluteUrl(link);
      } catch (_) {
        return false;
      }
      if (url.origin !== location.origin) return false;
      const key = groupKey(link, url);
      const group = groups.get(key);
      if (group) group.links.push(link);
      else groups.set(key, { links: [link], url });
    }
    // Keep the old stylesheet active until the replacement has loaded. A link
    // href change drops the old sheet first, which can collapse the layout
    // and clamp scroll to the top on Firefox and WebKit. Letting the browser
    // keep its own scroll position is safer than restoring a captured value:
    // the page may already have scrolled after the generation changed. Group
    // links by their source URL and attributes so a replacement that is still
    // waiting beside an older link is updated once, never duplicated.
    let canReplace = true;
    try {
      for (const group of groups.values()) {
        for (const link of group.links) {
          if (
            !link ||
            !link.parentNode ||
            typeof link.parentNode.insertBefore !== "function" ||
            typeof link.parentNode.removeChild !== "function"
          ) {
            canReplace = false;
            break;
          }
        }
        if (!canReplace) break;
      }
      if (typeof document.createElement !== "function") canReplace = false;
    } catch (_) {
      canReplace = false;
    }
    const view = typeof window !== "undefined" ? window : null;
    if (!canReplace) {
      for (const group of groups.values()) {
        group.links[0].href = withGeneration(group.url);
      }
      return true;
    }
    for (const group of groups.values()) {
      const href = withGeneration(group.url);
      const alreadyCurrent = group.links.some((link) => {
        try {
          return absoluteUrl(link).href === href;
        } catch (_) {
          return false;
        }
      });
      if (alreadyCurrent) {
        // A repeated notice for the same generation keeps the pending
        // replacement and lets its load handler retire older siblings.
        continue;
      }
      const primary = group.links.find((link) => !link.disabled);
      if (!primary) {
        for (const link of group.links) link.href = href;
        continue;
      }
      const older = group.links.slice();
      for (const link of older) link.__hotreloadSuperseded = true;
      let replacement;
      try {
        replacement = document.createElement("link");
        for (const attribute of Array.from(primary.attributes || [])) {
          const name = String(attribute.name || "").toLowerCase();
          if (name === "href" || name === "integrity" || name === "disabled") continue;
          replacement.setAttribute(attribute.name, attribute.value);
        }
        replacement.setAttribute("href", href);
        replacement.addEventListener("load", () => {
          // Let the new sheet apply and paint before older links go away, so
          // the page never sees a moment with no stylesheet.
          let removed = false;
          const removeOld = () => {
            if (removed) return;
            removed = true;
            for (const link of older) {
              if (link !== replacement && link.parentNode) link.parentNode.removeChild(link);
            }
          };
          if (view && typeof view.requestAnimationFrame === "function") {
            view.requestAnimationFrame(() => view.requestAnimationFrame(removeOld));
          }
          if (view && typeof view.setTimeout === "function") {
            view.setTimeout(removeOld, 120);
          } else if (!view || typeof view.requestAnimationFrame !== "function") {
            removeOld();
          }
        }, { once: true });
        replacement.addEventListener("error", () => {
          if (replacement.parentNode) replacement.parentNode.removeChild(replacement);
          if (replacement.__hotreloadSuperseded) return;
          reloadPage("style-unavailable", generation);
        }, { once: true });
        primary.parentNode.insertBefore(replacement, primary.nextSibling);
      } catch (_) {
        if (replacement && replacement.parentNode) replacement.parentNode.removeChild(replacement);
        primary.href = href;
      }
    }
    return true;
  }

  // Live page style elements, excluding the client's own overlay stylesheet.
  function pageStyles() {
    try {
      return Array.from(document.head.children).filter(
        (element) => element.tagName === "STYLE" && element.id !== STYLE_ID,
      );
    } catch (_) {
      return [];
    }
  }

  function styleTexts(doc) {
    try {
      return Array.from(doc.querySelectorAll("style")).map((element) => element.textContent || "");
    } catch (_) {
      return [];
    }
  }

  // -------------------------------------------------------------------------
  // State-preserving markup patch
  // -------------------------------------------------------------------------

  // Copy only the attributes that changed between the last two snapshots of
  // the served HTML. Attributes a page script added or removed stay as they
  // are, so patching markup does not undo script state.
  function patchAttributes(live, before, after) {
    if (!live || !before || !after || live.nodeType !== 1) return;
    for (const attribute of Array.from(after.attributes || [])) {
      if (before.getAttribute(attribute.name) !== attribute.value) {
        live.setAttribute(attribute.name, attribute.value);
      }
    }
    for (const attribute of Array.from(before.attributes || [])) {
      if (!after.hasAttribute(attribute.name)) {
        live.removeAttribute(attribute.name);
      }
    }
  }

  function attributesEqual(left, right) {
    if (!left || !right) return false;
    const leftAttributes = Array.from(left.attributes || []);
    const rightAttributes = Array.from(right.attributes || []);
    if (leftAttributes.length !== rightAttributes.length) return false;
    return leftAttributes.every((attribute) => right.getAttribute(attribute.name) === attribute.value);
  }

  // A changed script must run again, so it needs a real reload. An unchanged
  // script stays in the live document and keeps the state it created.
  function sameScript(before, after) {
    if ((before.textContent || "") !== (after.textContent || "")) return false;
    return attributesEqual(before, after);
  }

  // The identity of an element across template edits. `data-key` and a
  // non-empty `id` are stable author keys; classes, text and other attributes
  // are values, not identity. A duplicate key inside one parent is ambiguous
  // and falls back to a reload.
  function patchKey(node) {
    if (!node || node.nodeType !== 1) return null;
    for (const name of ["data-key", "id"]) {
      const value = node.getAttribute(name);
      if (typeof value === "string" && value.length > 0) return name + ":" + value;
    }
    return null;
  }

  // The live DOM must still have the shape of the baseline it was built from.
  // Script-added or script-removed nodes make the diff unsafe.
  function liveShapeMatches(live, before) {
    if (!live || !before) return false;
    if (live.nodeType !== before.nodeType || live.nodeName !== before.nodeName) return false;
    if (before.nodeType === 8) return true;
    if (before.nodeType === 1) {
      const name = String(before.nodeName).toUpperCase();
      if (name === "SCRIPT") return true;
      if (name === "TEMPLATE") {
        if (live.content && before.content) return liveShapeMatches(live.content, before.content);
        return true;
      }
    }
    const liveChildren = live.childNodes || [];
    const beforeChildren = before.childNodes || [];
    if (liveChildren.length !== beforeChildren.length) return false;
    for (let index = 0; index < beforeChildren.length; index += 1) {
      if (!liveShapeMatches(liveChildren[index], beforeChildren[index])) return false;
    }
    return true;
  }

  function containsScript(node) {
    if (!node) return false;
    if (node.nodeType === 1) {
      const name = String(node.nodeName).toUpperCase();
      if (name === "SCRIPT") return true;
      if (name === "TEMPLATE" && node.content) return containsScript(node.content);
    }
    for (const child of Array.from(node.childNodes || [])) {
      if (containsScript(child)) return true;
    }
    return false;
  }

  function cloneForLive(live, node) {
    try {
      const owner = live.ownerDocument || (typeof document !== "undefined" ? document : null);
      if (owner && typeof owner.importNode === "function") return owner.importNode(node, true);
      if (typeof node.cloneNode === "function") return node.cloneNode(true);
    } catch (_) {
      // Fall through to the shape-changed reload.
    }
    return null;
  }

  // Give every child an identity for a structural diff. Keyed elements use
  // their author key. Unkeyed elements use their tag and ordinal occurrence;
  // their counts must match on both sides. Text and comments are anchored to
  // the preceding element, so whitespace around an inserted keyed element does
  // not shift the text nodes inside other elements.
  function describeChildren(children) {
    const entries = [];
    const explicit = new Map();
    const unkeyedByTag = new Map();
    const anchorCounts = new Map();
    let anchor = "lead";
    for (let index = 0; index < children.length; index += 1) {
      const node = children[index];
      const type = node && node.nodeType;
      if (type === 1) {
        const tag = String(node.nodeName).toUpperCase();
        const key = patchKey(node);
        if (key) {
          // The key is scoped to one parent. A repeated key cannot be matched
          // safely, even when the elements look alike.
          if (explicit.has(key)) return null;
          const entry = { index, node, kind: "element", tag, identity: key };
          explicit.set(key, entry);
          entries.push(entry);
          anchor = key;
          anchorCounts.clear();
        } else {
          const list = unkeyedByTag.get(tag) || [];
          const occurrence = list.length;
          list.push(index);
          unkeyedByTag.set(tag, list);
          const identity = "u:" + tag + "#" + occurrence;
          entries.push({ index, node, kind: "unkeyed", tag, identity });
          anchor = identity;
          anchorCounts.clear();
        }
      } else if (type === 3 || type === 8) {
        const kind = type === 3 ? "text" : "comment";
        const slot = anchor + "|" + kind;
        const ordinal = anchorCounts.get(slot) || 0;
        anchorCounts.set(slot, ordinal + 1);
        entries.push({ index, node, kind, tag: null, identity: "c:" + slot + "#" + ordinal });
      } else {
        return null;
      }
    }
    return { entries, explicit, unkeyedByTag };
  }

  // Reconcile the children of a matched element. A same-length run of matching
  // node types keeps the old positional patch. Any other edit uses the keyed
  // diff: keyed elements can be inserted, removed or reordered, unkeyed
  // elements keep their ordinal identity and must keep their tag counts, and
  // new nodes containing a script ask for a real reload. Nodes that remain
  // keep their identity, focus, selection, form values and scroll position.
  function patchChildren(live, before, after) {
    const liveChildren = Array.from(live.childNodes || []);
    const beforeChildren = Array.from(before.childNodes || []);
    const afterChildren = Array.from(after.childNodes || []);
    if (liveChildren.length !== beforeChildren.length) return "shape-changed";
    for (let index = 0; index < liveChildren.length; index += 1) {
      if (!liveShapeMatches(liveChildren[index], beforeChildren[index])) return "shape-changed";
    }
    let hasKey = false;
    for (const child of beforeChildren) {
      if (patchKey(child)) {
        hasKey = true;
        break;
      }
    }
    if (!hasKey) {
      for (const child of afterChildren) {
        if (patchKey(child)) {
          hasKey = true;
          break;
        }
      }
    }
    let positional = !hasKey && beforeChildren.length === afterChildren.length;
    if (positional) {
      for (let index = 0; index < beforeChildren.length; index += 1) {
        if (
          beforeChildren[index].nodeType !== afterChildren[index].nodeType ||
          beforeChildren[index].nodeName !== afterChildren[index].nodeName
        ) {
          positional = false;
          break;
        }
      }
    }
    if (positional) {
      for (let index = 0; index < beforeChildren.length; index += 1) {
        const reason = patchNode(liveChildren[index], beforeChildren[index], afterChildren[index]);
        if (reason) return reason;
      }
      return null;
    }
    if (
      typeof live.insertBefore !== "function" ||
      typeof live.removeChild !== "function"
    ) {
      return "shape-changed";
    }
    const beforePlan = describeChildren(beforeChildren);
    const afterPlan = describeChildren(afterChildren);
    if (!beforePlan || !afterPlan) return "shape-changed";
    // Without an author key, adding or removing an element is ambiguous.
    if (beforePlan.unkeyedByTag.size !== afterPlan.unkeyedByTag.size) return "shape-changed";
    for (const [tag, indexes] of beforePlan.unkeyedByTag) {
      const afterIndexes = afterPlan.unkeyedByTag.get(tag);
      if (!afterIndexes || afterIndexes.length !== indexes.length) return "shape-changed";
    }
    // A key that stays must keep the same element name; a key cannot turn one
    // node type into another.
    for (const [key, entry] of beforePlan.explicit) {
      const other = afterPlan.explicit.get(key);
      if (other && entry.tag !== other.tag) return "shape-changed";
    }
    const beforeByIdentity = new Map();
    for (const entry of beforePlan.entries) beforeByIdentity.set(entry.identity, entry);
    const desired = [];
    for (const afterEntry of afterPlan.entries) {
      const beforeEntry = beforeByIdentity.get(afterEntry.identity);
      if (beforeEntry) {
        const liveNode = liveChildren[beforeEntry.index];
        if (liveNode.nodeType !== afterEntry.node.nodeType || liveNode.nodeName !== afterEntry.node.nodeName) {
          return "shape-changed";
        }
        desired.push(liveNode);
      } else {
        if (containsScript(afterEntry.node)) return "script-changed";
        const created = cloneForLive(live, afterEntry.node);
        if (!created) return "shape-changed";
        desired.push(created);
      }
    }
    for (const afterEntry of afterPlan.entries) {
      const beforeEntry = beforeByIdentity.get(afterEntry.identity);
      if (!beforeEntry) continue;
      const reason = patchNode(
        liveChildren[beforeEntry.index],
        beforeEntry.node,
        afterEntry.node,
      );
      if (reason) return reason;
    }
    const view = typeof window !== "undefined" ? window : null;
    const doc = live.ownerDocument || (typeof document !== "undefined" ? document : null);
    const active = doc ? doc.activeElement : null;
    let selection = null;
    if (
      active &&
      typeof active.selectionStart === "number" &&
      typeof active.selectionEnd === "number"
    ) {
      selection = {
        start: active.selectionStart,
        end: active.selectionEnd,
        direction: active.selectionDirection || "none",
      };
    }
    const scrollX = view && typeof view.scrollX === "number" ? view.scrollX : null;
    const scrollY = view && typeof view.scrollY === "number" ? view.scrollY : null;
    try {
      for (let index = 0; index < desired.length; index += 1) {
        const node = desired[index];
        if (live.childNodes[index] === node) continue;
        live.insertBefore(node, live.childNodes[index] || null);
      }
      const keep = new Set(desired);
      for (const child of Array.from(live.childNodes)) {
        if (!keep.has(child)) live.removeChild(child);
      }
    } catch (_) {
      return "shape-changed";
    }
    // Moving or removing a focused node can blur it. Put focus, selection and
    // window scroll back only when the structural edit disturbed them.
    try {
      if (active && doc && active !== doc.body && doc.activeElement !== active && typeof active.focus === "function") {
        active.focus({ preventScroll: true });
        if (selection && typeof active.setSelectionRange === "function") {
          active.setSelectionRange(selection.start, selection.end, selection.direction);
        }
      }
    } catch (_) {
      // Focus restoration is best effort; the DOM patch itself succeeded.
    }
    try {
      if (
        view &&
        scrollY !== null &&
        scrollX !== null &&
        (view.scrollY !== scrollY || view.scrollX !== scrollX) &&
        typeof view.scrollTo === "function"
      ) {
        view.scrollTo(scrollX, scrollY);
      }
    } catch (_) {
      // Scroll restoration is best effort; the viewport is not page state.
    }
    return null;
  }

  // Patch a changed served HTML tree into the live DOM. Returns null on
  // success, or the reload reason that makes the patch unsafe. Text and
  // attributes change only where the old and new HTML differ, so text and
  // attributes a script changed survive an unrelated template edit. A
  // different node type or element name in the live DOM needs a reload.
  // Child lists reconcile by key: elements with `data-key` or a non-empty `id`
  // can be inserted, removed or reordered; unkeyed elements match by tag and
  // ordinal and keep their tag counts. Ambiguous keys, unkeyed element adds or
  // removes, and script-added DOM shape changes return shape-changed. An
  // unchanged script element is kept; a changed or newly inserted script
  // returns script-changed so the new script runs after reload. A <template>
  // owns a content fragment, so its content is patched with the same tree
  // diff; a template without a content fragment falls back to template-changed
  // when its markup differs.
  function patchNode(live, before, after) {
    if (!live || !before || !after) return "shape-changed";
    if (
      live.nodeType !== before.nodeType ||
      live.nodeName !== before.nodeName ||
      before.nodeType !== after.nodeType ||
      before.nodeName !== after.nodeName
    ) {
      return "shape-changed";
    }
    if (before.nodeType === 3) {
      if (before.data !== after.data) live.data = after.data;
      return null;
    }
    if (before.nodeType === 8) {
      if (before.data !== after.data) live.data = after.data;
      return null;
    }
    if (before.nodeType === 1) {
      const name = String(before.nodeName).toUpperCase();
      // A script is compared before its children: an inline script and an
      // external script have different child counts, but the reason is the
      // script change, not the tree shape.
      if (name === "SCRIPT") return sameScript(before, after) ? null : "script-changed";
      // Inline <style> text patches only when the element's attributes match.
      if (name === "STYLE" && !attributesEqual(before, after)) return "shape-changed";
      if (name === "TEMPLATE") {
        patchAttributes(live, before, after);
        if (live.content && before.content && after.content) {
          return patchNode(live.content, before.content, after.content);
        }
        return before.innerHTML === after.innerHTML ? null : "template-changed";
      }
    }
    if (before.nodeType === 1) patchAttributes(live, before, after);
    return patchChildren(live, before, after);
  }

  // The injection stamp identifies the generation that produced an HTML
  // response. Removing it lets two responses from different generations be
  // compared and patched as plain markup.
  function stampOfDocument(doc) {
    try {
      const element = doc.querySelector("script[data-hr-generation]");
      if (!element) return null;
      const value = Number(element.getAttribute("data-hr-generation"));
      return Number.isFinite(value) && value >= 0 ? value : null;
    } catch (_) {
      return null;
    }
  }

  function normalizeDoc(doc) {
    if (!doc) return doc;
    try {
      for (const element of Array.from(doc.querySelectorAll("script[data-hr-generation]"))) {
        element.removeAttribute("data-hr-generation");
      }
    } catch (_) {
      // A malformed document is handled by the caller's shape checks.
    }
    return doc;
  }

  // Everything in <head> except <title> and <style> must match exactly. A
  // changed <style> text is allowed to patch in place when the element count
  // and attributes match; every other head edit needs a reload.
  function planHeadPatch(beforeHead, afterHead) {
    const before = Array.from(beforeHead.children || []);
    const after = Array.from(afterHead.children || []);
    const beforeStrict = before.filter((element) => element.tagName !== "TITLE" && element.tagName !== "STYLE");
    const afterStrict = after.filter((element) => element.tagName !== "TITLE" && element.tagName !== "STYLE");
    if (beforeStrict.length !== afterStrict.length) return { ok: false, reason: "head-changed" };
    for (let index = 0; index < beforeStrict.length; index += 1) {
      if (beforeStrict[index].outerHTML !== afterStrict[index].outerHTML) {
        return { ok: false, reason: "head-changed" };
      }
    }
    const beforeStyles = before.filter((element) => element.tagName === "STYLE");
    const afterStyles = after.filter((element) => element.tagName === "STYLE");
    if (beforeStyles.length !== afterStyles.length) return { ok: false, reason: "head-changed" };
    const updates = [];
    for (let index = 0; index < beforeStyles.length; index += 1) {
      if (!attributesEqual(beforeStyles[index], afterStyles[index])) {
        return { ok: false, reason: "head-changed" };
      }
      const beforeText = beforeStyles[index].textContent || "";
      const afterText = afterStyles[index].textContent || "";
      if (beforeText !== afterText) updates.push({ index, text: afterText });
    }
    return { ok: true, updates };
  }

  function baselineGenerationReason(baselineGeneration, currentDocumentGeneration) {
    if (
      baselineGeneration === null ||
      baselineGeneration === undefined ||
      currentDocumentGeneration === null ||
      currentDocumentGeneration === undefined
    ) {
      return "no-baseline-stamp";
    }
    if (baselineGeneration !== currentDocumentGeneration) return "baseline-race";
    return null;
  }

  // The document patch decision table shared with
  // hotreload_axum::decisions::document_patch_decision; the fixture in
  // tests/decisions_cases.json keeps both sides in step.
  function documentPatchDecision(facts) {
    if (!facts.hasDocument) return "missing-document";
    if (!facts.sameRootNode) return "document-changed";
    if (facts.stylesChanged && facts.styleGuard) return "inline-style-csp";
    if (facts.headPlanReason) return facts.headPlanReason;
    if (
      facts.afterGeneration !== null &&
      facts.afterGeneration !== undefined &&
      typeof facts.seen === "number" &&
      facts.afterGeneration < facts.seen
    ) {
      return "baseline-race";
    }
    return null;
  }

  // The reload reason for a parsed baseline/new document pair before any DOM
  // patch runs. Returns null when the pair can be diffed safely.
  function documentPatchReason(before, after, options) {
    const settings = options || {};
    if (
      !before ||
      !after ||
      !before.body ||
      !after.body ||
      !before.head ||
      !after.head ||
      !before.documentElement ||
      !after.documentElement
    ) {
      return documentPatchDecision({ hasDocument: false });
    }
    if (before.documentElement.nodeName !== after.documentElement.nodeName) {
      return documentPatchDecision({ hasDocument: true, sameRootNode: false });
    }
    const beforeStyles = styleTexts(before);
    const afterStyles = styleTexts(after);
    const stylesChanged =
      beforeStyles.length !== afterStyles.length ||
      beforeStyles.some((text, index) => text !== afterStyles[index]);
    const headPlan = planHeadPatch(before.head, after.head);
    return documentPatchDecision({
      hasDocument: true,
      sameRootNode: true,
      stylesChanged,
      styleGuard: !!settings.styleGuard,
      headPlanReason: headPlan.ok ? null : headPlan.reason,
      afterGeneration: settings.afterGeneration,
      seen: settings.seen,
    });
  }

  function responseReason(response, pageUrl) {
    if (!response || !response.ok) return "fetch-failed";
    const type = ((response.headers && response.headers.get && response.headers.get("content-type")) || "").toLowerCase();
    if (!type.includes("text/html")) return "non-html";
    let final;
    let page;
    try {
      final = new URL(response.url || pageUrl, pageUrl);
      page = new URL(pageUrl, pageUrl);
    } catch (_) {
      return "redirected";
    }
    if (final.origin !== page.origin || final.pathname !== page.pathname || final.search !== page.search) {
      return "redirected";
    }
    return null;
  }

  function parseHtml(html) {
    if (typeof DOMParser !== "function") return null;
    try {
      return new DOMParser().parseFromString(html, "text/html");
    } catch (_) {
      return null;
    }
  }

  // Start one reload transaction. Progress events are emitted synchronously
  // before and after each stage, so a listener can render progress as it
  // happens. Cancellation aborts the read/transform signal and resolves the
  // transaction as canceled without touching the write or swap. Once write
  // starts, write and swap are one commit window; a late cancel is refused so
  // the live DOM and the baseline can never disagree.
  function startReloadTransaction(options) {
    const settings = options || {};
    const controller =
      settings.controller ||
      (typeof AbortController === "function" ? new AbortController() : null);
    const job = {
      id: settings.id || 0,
      generation: settings.generation,
      controller,
      signal: controller ? controller.signal : settings.signal || null,
      cancelled: false,
      committing: false,
      done: false,
      completed: false,
      stage: null,
      reason: null,
      onProgress: typeof settings.onProgress === "function" ? settings.onProgress : null,
    };
    const emit = (stage, state, extra) => {
      if (!job.onProgress) return;
      const event = {
        id: job.id,
        generation: job.generation,
        stage,
        state,
        tag: nextTraceTag(job.id, job.generation, stage),
      };
      if (extra && typeof extra === "object") Object.assign(event, extra);
      try {
        job.onProgress(event);
      } catch (_) {
        // A progress listener must not break a reload.
      }
    };
    const cancelledResult = (stage) => {
      job.stage = stage;
      job.done = true;
      job.status = "cancelled";
      emit(stage, "cancelled", { reason: job.reason || "cancelled" });
      job.onProgress = null;
      return {
        status: "cancelled",
        id: job.id,
        generation: job.generation,
        stage,
        reason: job.reason || "cancelled",
      };
    };
    const aborted = { cancelled: true };
    const abortable = (promise) => {
      if (!job.signal) return Promise.resolve(promise);
      if (job.signal.aborted) return Promise.reject(aborted);
      return new Promise((resolve, reject) => {
        const onAbort = () => reject(aborted);
        job.signal.addEventListener("abort", onAbort, { once: true });
        Promise.resolve(promise).then(
          (value) => {
            job.signal.removeEventListener("abort", onAbort);
            resolve(value);
          },
          (error) => {
            job.signal.removeEventListener("abort", onAbort);
            reject(error);
          },
        );
      });
    };
    const cancel = (reason) => {
      if (job.done || job.cancelled || job.committing) return false;
      job.cancelled = true;
      job.reason = typeof reason === "string" && reason.length > 0 ? reason : "cancelled";
      try {
        if (job.controller && typeof job.controller.abort === "function") job.controller.abort();
      } catch (_) {
        // Cancellation still resolves when the signal cannot be aborted.
      }
      return true;
    };
    const execute = async () => {
      job.stage = "read";
      emit("read", "start");
      if (job.cancelled) return cancelledResult("read");
      let raw;
      try {
        raw = await abortable(settings.read(job));
      } catch (error) {
        if (job.cancelled || (error && error.cancelled)) return cancelledResult("read");
        job.done = true;
        emit("read", "failed", {
          reason: error && typeof error.reason === "string" ? error.reason : "fetch-failed",
        });
        job.onProgress = null;
        throw error;
      }
      if (job.cancelled) return cancelledResult("read");
      emit("read", "done");

      job.stage = "transform";
      emit("transform", "start");
      if (job.cancelled) return cancelledResult("transform");
      let staged;
      try {
        staged = await abortable(settings.transform(raw, job));
      } catch (error) {
        if (job.cancelled || (error && error.cancelled)) return cancelledResult("transform");
        job.done = true;
        emit("transform", "failed", {
          reason: error && typeof error.reason === "string" ? error.reason : "transform-failed",
        });
        job.onProgress = null;
        throw error;
      }
      if (job.cancelled) return cancelledResult("transform");
      emit("transform", "done");

      job.stage = "write";
      emit("write", "start");
      if (job.cancelled) return cancelledResult("write");
      job.committing = true;
      let written;
      try {
        written = settings.write(staged, job);
      } catch (error) {
        job.committing = false;
        job.done = true;
        emit("write", "failed", {
          reason: error && typeof error.reason === "string" ? error.reason : "write-failed",
        });
        job.onProgress = null;
        throw error;
      }
      emit("write", "done");

      job.stage = "swap";
      emit("swap", "start");
      try {
        settings.swap(written, job);
      } catch (error) {
        job.committing = false;
        job.done = true;
        emit("swap", "failed", {
          reason: error && typeof error.reason === "string" ? error.reason : "swap-failed",
        });
        job.onProgress = null;
        throw error;
      }
      emit("swap", "done");
      job.done = true;
      job.completed = true;
      job.status = "completed";
      job.onProgress = null;
      return {
        status: "completed",
        id: job.id,
        generation: job.generation,
        stage: "swap",
      };
    };
    const promise = execute();
    return { job, promise, cancel };
  }

  function fetchHtml(signal) {
    if (typeof fetch !== "function") return Promise.reject({ reason: "no-dom" });
    const options = { cache: "no-store", credentials: "same-origin" };
    if (signal) options.signal = signal;
    return fetch(location.href, options).then(
      (response) => {
        const reason = responseReason(response, location.href);
        if (reason) return Promise.reject({ reason });
        return response.text().then(
          (html) => html,
          () => Promise.reject({ reason: "fetch-failed" }),
        );
      },
      () => Promise.reject({ reason: "fetch-failed" }),
    );
  }

  function startBaseline() {
    if (typeof fetch !== "function") return;
    fetchHtml()
      .then((html) => {
        if (baseline !== null) return;
        const parsed = parseHtml(html);
        const generation = parsed ? stampOfDocument(parsed) : null;
        baseline = { html, generation };
      })
      .catch(() => {});
  }

  function reportReload(reason, generation) {
    if (!reason) return;
    // Let the server tag the report with its reload id for this generation.
    // A local DOM-patch transaction id belongs to one tab and can collide
    // across tabs and generations.
    const payload = JSON.stringify({
      reason,
      generation: typeof generation === "number" ? generation : 0,
      reload_id: 0,
    });
    try {
      if (typeof navigator !== "undefined" && typeof navigator.sendBeacon === "function" && typeof Blob === "function") {
        const blob = new Blob([payload], { type: "application/json" });
        if (navigator.sendBeacon("/__hotreload/report", blob)) return;
      }
    } catch (_) {
      // Fall through to a keepalive fetch.
    }
    try {
      if (typeof fetch === "function") {
        fetch("/__hotreload/report", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: payload,
          cache: "no-store",
          keepalive: true,
        }).catch(() => {});
      }
    } catch (_) {
      // Reporting is best effort; the reload still happens.
    }
  }

  function reloadPage(reason, generation) {
    if (reason) reportReload(reason, generation);
    rememberReloadState();
    window.location.reload();
  }

  // Does a scoped notice pathname pattern match the current page? A literal
  // segment matches itself, `:name` matches one segment and `*name` matches
  // the rest of the path, so `/posts/:id` covers `/posts/42`.
  function routeMatches(pathname, pattern) {
    if (typeof pattern !== "string" || !pattern.startsWith("/")) return false;
    const cleanPath = pathname.length > 1 ? pathname.replace(/\/+$/, "") : pathname;
    const patternPath = pattern.length > 1 ? pattern.replace(/\/+$/, "") : pattern;
    const pathParts = cleanPath.split("/").filter(Boolean);
    const patternParts = patternPath.split("/").filter(Boolean);
    for (let index = 0; index < patternParts.length; index += 1) {
      const part = patternParts[index];
      if (part.startsWith("*")) return true;
      if (index >= pathParts.length) return false;
      if (part.startsWith(":")) continue;
      if (part !== pathParts[index]) return false;
    }
    return pathParts.length === patternParts.length;
  }

  function skipForRoute(status) {
    if (!status || !Array.isArray(status.paths) || status.paths.length === 0) return false;
    const pathname = typeof location !== "undefined" ? location.pathname : "/";
    return !status.paths.some((pattern) => routeMatches(pathname, pattern));
  }

  // What a status change does, and the reload reason when it cannot be
  // applied in place. This is the single decision table for the client.
  function changePlan(change, options) {
    const settings = options || {};
    const hasDom = settings.hasDom !== false;
    const hasBaseline = settings.hasBaseline !== false;
    if (change === "style") {
      if (settings.styleSwappable === false) return { reload: "style-unavailable" };
      return { action: "styles" };
    }
    if (change === "markup-style") {
      if (settings.styleSwappable === false) return { reload: "style-unavailable" };
      if (settings.routeSkipped) return { action: "styles" };
      if (!hasDom) return { reload: "no-dom" };
      if (!hasBaseline) return { reload: "no-baseline" };
      if (settings.baselineReason) return { reload: settings.baselineReason };
      return { action: "markup-style" };
    }
    if (change === "markup" || change === "build") {
      if (change === "markup" && settings.routeSkipped) return { action: "skip" };
      if (!hasDom) return { reload: "no-dom" };
      if (!hasBaseline) return { reload: "no-baseline" };
      if (settings.baselineReason) return { reload: settings.baselineReason };
      return { action: "markup" };
    }
    if (change === "asset") return { reload: "asset" };
    return { reload: "unknown-change" };
  }

  function handleReloadProgress(event) {
    if (!event) return;
    if (event.id && event.id !== currentReloadId) return;
    if (event.state === "start") showReloadProgress(event.stage);
    if (event.state === "cancelled" || event.state === "failed") hideReloadProgress();
    try {
      if (
        typeof window !== "undefined" &&
        typeof window.dispatchEvent === "function" &&
        typeof CustomEvent === "function"
      ) {
        window.dispatchEvent(new CustomEvent("hotreload:progress", { detail: event }));
      }
    } catch (_) {
      // Progress listeners are best effort.
    }
  }

  function cancelLiveReload(reason) {
    if (!activeReload) return false;
    const cancelled = activeReload.cancel(reason || "cancelled");
    if (cancelled) hideReloadProgress();
    return cancelled;
  }

  function swapDocument(change) {
    if (typeof fetch !== "function" || typeof DOMParser !== "function") {
      reloadPage("no-dom", seen);
      return;
    }
    if (baseline === null) {
      reloadPage("no-baseline", seen);
      return;
    }
    const dirty = baselineGenerationReason(baseline.generation, documentGeneration);
    if (dirty) {
      reloadPage(dirty, seen);
      return;
    }
    if (activeReload) activeReload.cancel("superseded");
    const generation = seen;
    const id = ++reloadSerial;
    currentReloadId = id;
    const handle = startReloadTransaction({
      id,
      generation,
      onProgress: handleReloadProgress,
      read: (job) => fetchHtml(job.signal),
      transform: async (html, job) => {
        const rawAfter = parseHtml(html);
        const afterGeneration = rawAfter ? stampOfDocument(rawAfter) : null;
        const before = normalizeDoc(parseHtml(baseline.html));
        const after = normalizeDoc(rawAfter);
        const patchReason = documentPatchReason(before, after, {
          styleGuard,
          seen: generation,
          afterGeneration,
        });
        if (patchReason) throw { reason: patchReason };
        const headPlan = planHeadPatch(before.head, after.head);
        const liveStyles = pageStyles();
        if (headPlan.updates.length > 0) {
          const baselineStyles = Array.from(before.head.children || []).filter(
            (element) => element.tagName === "STYLE",
          ).length;
          if (liveStyles.length !== baselineStyles) {
            throw { reason: "head-changed" };
          }
        }
        const sameTitle = before.title === after.title;
        const sameRootAttributes = attributesEqual(before.documentElement, after.documentElement);
        const sameBody = (before.body.innerHTML || "") === (after.body.innerHTML || "");
        const unchanged =
          sameTitle && sameRootAttributes && sameBody && headPlan.updates.length === 0;
        if (!unchanged) {
          // Validate the live patch on a clone first. Cancelling during the
          // transform must leave the live DOM untouched, not half written.
          let stagedBody = null;
          try {
            stagedBody =
              document.body && typeof document.body.cloneNode === "function"
                ? document.body.cloneNode(true)
                : null;
          } catch (_) {
            stagedBody = null;
          }
          if (stagedBody) {
            const dryReason = patchNode(stagedBody, before.body, after.body);
            if (dryReason) throw { reason: dryReason };
          }
        }
        await Promise.resolve();
        if (job.cancelled) return null;
        return {
          html,
          afterGeneration,
          before,
          after,
          headPlan,
          sameTitle,
          sameRootAttributes,
          sameBody,
          unchanged,
        };
      },
      write: (plan) => {
        if (!plan || plan.unchanged) return plan;
        const liveStyles = pageStyles();
        if (plan.headPlan.updates.length > 0) {
          const baselineStyles = Array.from(plan.before.head.children || []).filter(
            (element) => element.tagName === "STYLE",
          ).length;
          if (liveStyles.length !== baselineStyles) throw { reason: "head-changed" };
        }
        patchAttributes(document.documentElement, plan.before.documentElement, plan.after.documentElement);
        if (!plan.sameTitle) document.title = plan.after.title;
        const reason = patchNode(document.body, plan.before.body, plan.after.body);
        if (reason) throw { reason };
        for (const update of plan.headPlan.updates) {
          if (liveStyles[update.index]) liveStyles[update.index].textContent = update.text;
        }
        return plan;
      },
      swap: (plan) => {
        if (!plan) return;
        baseline = { html: plan.html, generation: plan.afterGeneration };
        if (plan.afterGeneration !== null) documentGeneration = plan.afterGeneration;
      },
    });
    activeReload = handle;
    clientState = "reloading";
    handle.promise.then(
      (result) => {
        const current = activeReload === handle;
        if (current) {
          activeReload = null;
          hideReloadProgress();
        }
        if (result && result.status === "cancelled") {
          if (current) clientState = "cancelled";
          return;
        }
        if (result && result.status === "completed" && current) {
          clientState = "applied";
          appliedReloads.push({ id: result.id, generation: result.generation });
        }
      },
      (error) => {
        if (activeReload === handle) {
          activeReload = null;
          hideReloadProgress();
        }
        const reason = error && typeof error.reason === "string" ? error.reason : "fetch-failed";
        reloadPage(reason, generation);
      },
    );
  }

  function clearNotice() {
    hideError();
    dismissed = null;
    hideBadge();
  }

  function handleChange(status) {
    const generation = status.generation;
    const change = status.change;
    const needsStyles = change === "style" || change === "markup-style";
    const styleSwappable = needsStyles ? swapStyles(generation) : undefined;
    const plan = changePlan(change, {
      styleSwappable,
      routeSkipped:
        change === "markup" || change === "markup-style" ? skipForRoute(status) : false,
      hasDom: typeof fetch === "function" && typeof DOMParser === "function",
      hasBaseline: baseline !== null,
      baselineReason: baseline
        ? baselineGenerationReason(baseline.generation, documentGeneration)
        : null,
    });
    if (plan.reload) {
      clearNotice();
      reloadPage(plan.reload, generation);
      return;
    }
    clearNotice();
    if (plan.action === "skip" || plan.action === "styles") {
      markStreaming();
      return;
    }
    // The stylesheet swap for markup-style already ran before the plan check.
    swapDocument(change);
  }

  function apply(status) {
    if (!status || typeof status !== "object") return;
    if (restarting) return;
    const session =
      typeof status.session === "string" && status.session.length > 0 ? status.session : null;
    // Generations belong to one server process and start again at zero after
    // a restart. A new session means no numeric comparison with seen is safe:
    // hold until the new app is ready, then reload once into its document.
    if (session !== null && seenSession !== null && session !== seenSession) {
      if (status.building === true) return;
      seenSession = session;
      seen = typeof status.generation === "number" ? status.generation : null;
      restarting = true;
      reloadPage("server-restarted", status.generation);
      return;
    }
    if (session !== null && seenSession === null) seenSession = session;
    // Generation numbers only move forward within one session. A delayed SSE
    // frame or an older poll response must not roll the baseline back.
    if (
      typeof status.generation === "number" &&
      typeof seen === "number" &&
      status.generation < seen
    ) {
      return;
    }
    if (typeof status.trace_tag === "string" && status.trace_tag.length > 0) {
      ensureTraceHelper(status.trace_tag);
    }
    markStreaming();
    if (seen === null) {
      seen = status.generation;
      if (status.error) {
        showError(status.error, BUILD_TITLE, BUILD_NOTE);
        hideBadge();
        return;
      }
      if (status.runtime_error) {
        showError(status.runtime_error, RUNTIME_TITLE, RUNTIME_NOTE);
        hideBadge();
        return;
      }
      if (
        typeof status.generation === "number" &&
        documentGeneration !== null &&
        status.generation !== documentGeneration
      ) {
        // The page was served before the current generation. Converge through
        // the normal change path instead of missing the edit.
        handleChange(status);
        return;
      }
      if (status.building) {
        const last = status.last_build_ms === null || status.last_build_ms === undefined ? "" : ` (last ${status.last_build_ms} ms)`;
        showBadge(`Rebuilding…${last}`);
      } else {
        hideBadge();
      }
      return;
    }
    if (status.error) {
      showError(status.error, BUILD_TITLE, BUILD_NOTE);
      hideBadge();
      return;
    }
    if (status.generation !== seen) {
      seen = status.generation;
      handleChange(status);
      return;
    }
    if (status.runtime_error) {
      showError(status.runtime_error, RUNTIME_TITLE, RUNTIME_NOTE);
      hideBadge();
      return;
    }
    hideError();
    dismissed = null;
    if (status.building) {
      const last = status.last_build_ms === null || status.last_build_ms === undefined ? "" : ` (last ${status.last_build_ms} ms)`;
      showBadge(`Rebuilding…${last}`);
    } else {
      hideBadge();
    }
  }

  // A stream that stays open but silent behind a buffering proxy must not
  // stop refreshes. The watchdog closes it and the status poll takes over.
  function createWatchdog(timeoutMs, setTimer, clearTimer, onStale) {
    let timer = null;
    let stopped = false;
    function stopTimer() {
      if (timer !== null) {
        clearTimer(timer);
        timer = null;
      }
    }
    function touch() {
      stopTimer();
      if (stopped) return;
      timer = setTimer(() => {
        timer = null;
        if (!stopped) onStale();
      }, timeoutMs);
    }
    return {
      touch,
      stop() {
        stopped = true;
        stopTimer();
      },
    };
  }

  function startPolling() {
    if (polling) return;
    polling = true;
    if (watchdog) {
      watchdog.stop();
      watchdog = null;
    }
    const poll = async () => {
      try {
        const response = await fetch("/__hotreload/status", { cache: "no-store" });
        if (response.ok) apply(await response.json());
      } catch (_) {
        // The server may be between generations. Try again.
      }
      window.setTimeout(poll, 500);
    };
    poll();
  }

  function connect() {
    clientState = "connecting";
    if (typeof window.EventSource !== "function") {
      startPolling();
      return;
    }
    let failures = 0;
    let eventSource;
    try {
      eventSource = new EventSource("/__hotreload/events");
    } catch (_) {
      startPolling();
      return;
    }
    source = eventSource;
    watchdog = createWatchdog(
      watchdogMs,
      (callback, delay) => window.setTimeout(callback, delay),
      (timer) => window.clearTimeout(timer),
      () => {
        if (source !== eventSource) return;
        try {
          eventSource.close();
        } catch (_) {
          // Closing an already closed stream is fine.
        }
        source = null;
        if (!activeReload) clientState = "dropping";
        startPolling();
      },
    );
    watchdog.touch();
    eventSource.onopen = () => {
      if (source !== eventSource) return;
      failures = 0;
      if (watchdog) watchdog.touch();
      if (!activeReload) clientState = "streaming";
    };
    eventSource.onmessage = (event) => {
      if (source !== eventSource) return;
      if (watchdog) watchdog.touch();
      try {
        apply(JSON.parse(event.data));
      } catch (_) {
        // Ignore a malformed event and keep the stream open.
      }
    };
    eventSource.onerror = () => {
      if (source !== eventSource) return;
      failures += 1;
      const closed = eventSource.readyState === 2 || (typeof EventSource === "function" && eventSource.readyState === EventSource.CLOSED);
      if (closed || failures > 3) {
        try {
          eventSource.close();
        } catch (_) {
          // Closing an already closed stream is fine.
        }
        source = null;
        if (!activeReload) clientState = "dropping";
        startPolling();
      }
    };
  }

  function readClientConfig() {
    let stamp = null;
    try {
      stamp = document.querySelector("script[data-hr-generation]");
    } catch (_) {
      stamp = null;
    }
    if (stamp) {
      const generation = Number(stamp.getAttribute("data-hr-generation"));
      if (Number.isFinite(generation) && generation >= 0) documentGeneration = generation;
      styleGuard = stamp.getAttribute("data-hr-inline-style") === "guarded";
    }
    if (typeof window !== "undefined" && Number(window.__hotreloadWatchdogMs) > 0) {
      watchdogMs = Number(window.__hotreloadWatchdogMs);
    }
  }

  if (typeof module === "object" && module && module.exports) {
    module.exports = {
      patchAttributes,
      patchNode,
      sameScript,
      attributesEqual,
      planHeadPatch,
      stampOfDocument,
      normalizeDoc,
      responseReason,
      baselineGenerationReason,
      documentPatchDecision,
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
      nextTraceTag,
      parseTraceTag,
      traceSaveInfo,
      LIVE_STATES,
      LIVE_EVENTS,
      LIVE_TRANSITIONS,
      nextLiveState,
      RELOAD_REASONS,
      RELOAD_STAGES,
      STYLE_TEXT,
    };
    return;
  }

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && overlay) {
      dismissed = currentError;
      hideError();
    }
  });

  window.addEventListener("pagehide", () => {
    if (activeReload) activeReload.cancel("pagehide");
  });
  window.addEventListener("beforeunload", () => {
    if (activeReload) activeReload.cancel("pagehide");
  });
  window.__hotreloadCancelReload = (reason) => cancelLiveReload(reason);
  window.__hotreloadSaveTrace = () => saveTrace();
  window.__hotreloadReloadState = () =>
    activeReload
      ? {
          id: activeReload.job.id,
          generation: activeReload.job.generation,
          stage: activeReload.job.stage,
          cancelled: activeReload.job.cancelled,
        }
      : null;
  window.__hotreloadClientState = () => ({
    state: clientState,
    seen,
    session: seenSession,
    baseline: baseline ? baseline.generation : null,
    documentGeneration,
    reloadSerial,
    traceCounter,
    applied: appliedReloads.map((entry) => ({ ...entry })),
  });

  readClientConfig();
  restoreReloadState();
  startBaseline();
  connect();
})();
