(() => {
  let seen = null;
  let overlay = null;
  let badge = null;
  let dismissed = null;
  let currentError = null;
  let source = null;
  let polling = false;

  const SCROLL_KEY = "__hotreload_scroll";
  const BUILD_TITLE = "Build failed — the old page is still serving.";
  const BUILD_NOTE = "Fix the error and save. This page reloads when the build succeeds.";
  const RUNTIME_TITLE = "Runtime error — the server is still serving.";
  const RUNTIME_NOTE = "The page stays loaded while the server keeps running. Fix the error and save to rebuild.";

  function ensureOverlay() {
    if (overlay) return overlay;
    overlay = document.createElement("div");
    overlay.id = "__hotreload_error";
    overlay.setAttribute("role", "alert");
    overlay.style.cssText = "position:fixed;inset:0;z-index:2147483647;background:rgba(20,20,24,.96);color:#f5f5f5;font:14px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace;padding:24px;overflow:auto;white-space:pre-wrap;";
    const title = document.createElement("div");
    title.id = "__hotreload_error_title";
    title.textContent = BUILD_TITLE;
    title.style.cssText = "font:600 16px/1.4 system-ui,sans-serif;margin-bottom:12px;color:#ffb4b4;";
    const body = document.createElement("pre");
    body.id = "__hotreload_error_text";
    body.style.cssText = "margin:0;padding-right:96px;white-space:pre-wrap;word-break:break-word;";
    const footer = document.createElement("div");
    footer.id = "__hotreload_error_note";
    footer.textContent = BUILD_NOTE;
    footer.style.cssText = "margin-top:16px;color:#b9b9c2;font:13px/1.5 system-ui,sans-serif;";
    const actions = document.createElement("div");
    actions.style.cssText = "position:absolute;top:16px;right:16px;display:flex;gap:8px;";
    const copy = document.createElement("button");
    copy.type = "button";
    copy.textContent = "Copy";
    copy.setAttribute("aria-label", "Copy error");
    copy.style.cssText = "background:#2b2b33;color:#fff;border:0;border-radius:6px;padding:6px 10px;font:600 12px system-ui,sans-serif;cursor:pointer;";
    copy.addEventListener("click", () => {
      copyError().then(() => {
        copy.textContent = "Copied";
        window.setTimeout(() => { copy.textContent = "Copy"; }, 1200);
      }).catch(() => {});
    });
    const close = document.createElement("button");
    close.type = "button";
    close.textContent = "Dismiss";
    close.setAttribute("aria-label", "Dismiss error");
    close.style.cssText = "background:#fff;color:#111;border:0;border-radius:6px;padding:6px 10px;font:600 12px system-ui,sans-serif;cursor:pointer;";
    close.addEventListener("click", () => {
      dismissed = currentError;
      hideError();
    });
    actions.append(copy, close);
    overlay.append(title, body, footer, actions);
    document.documentElement.append(overlay);
    return overlay;
  }

  function copyError() {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      return navigator.clipboard.writeText(currentError);
    }
    const area = document.createElement("textarea");
    area.value = currentError;
    area.setAttribute("readonly", "");
    area.style.cssText = "position:fixed;left:-9999px;top:0;";
    document.documentElement.append(area);
    area.select();
    const copied = document.execCommand("copy");
    area.remove();
    return copied ? Promise.resolve() : Promise.reject(new Error("copy failed"));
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

  function showBadge(text) {
    if (!badge) {
      badge = document.createElement("div");
      badge.style.cssText = "position:fixed;right:12px;bottom:12px;z-index:2147483646;background:#111;color:#fff;font:12px/1.4 system-ui,sans-serif;padding:6px 10px;border-radius:999px;opacity:.85;";
      document.documentElement.append(badge);
    }
    badge.textContent = text;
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

  // Rewrite same-origin stylesheet links with a cache-busting generation
  // query. A page with no usable stylesheet falls back to a full reload.
  function swapStyles(generation) {
    let links;
    try {
      links = Array.from(document.querySelectorAll('link[rel~="stylesheet"][href]')).filter((link) => {
        if (link.hasAttribute("integrity")) return false;
        try {
          return new URL(link.href, location.href).origin === location.origin;
        } catch (_) {
          return false;
        }
      });
    } catch (_) {
      return false;
    }
    if (links.length === 0) return false;
    for (const link of links) {
      const url = new URL(link.href, location.href);
      url.searchParams.set("__hotreload", String(generation));
      link.href = url.href;
    }
    return true;
  }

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

  // A changed script must run again, so it needs a real reload. An unchanged
  // script stays in the live document and keeps the state it created.
  function sameScript(before, after) {
    if ((before.textContent || "") !== (after.textContent || "")) return false;
    const beforeAttributes = Array.from(before.attributes || []);
    const afterAttributes = Array.from(after.attributes || []);
    if (beforeAttributes.length !== afterAttributes.length) return false;
    return beforeAttributes.every(
      (attribute) => after.getAttribute(attribute.name) === attribute.value,
    );
  }

  // Patch a changed served HTML tree into the live DOM. Text and attributes
  // change only where the old and new HTML differ, so text and attributes a
  // script changed survive an unrelated template edit. A different node type,
  // element name or child count in the live DOM or between the old and new
  // HTML returns false, and the caller reloads. An unchanged script element is
  // kept; a changed script returns false so the new script runs after reload.
  function patchNode(live, before, after) {
    if (!live || !before || !after) return false;
    if (
      live.nodeType !== before.nodeType ||
      live.nodeName !== before.nodeName ||
      live.childNodes.length !== before.childNodes.length ||
      before.nodeType !== after.nodeType ||
      before.nodeName !== after.nodeName ||
      before.childNodes.length !== after.childNodes.length
    ) {
      return false;
    }
    if (before.nodeType === 3) {
      if (before.data !== after.data) live.data = after.data;
      return true;
    }
    if (before.nodeType === 8) {
      if (before.data !== after.data) live.data = after.data;
      return true;
    }
    if (before.nodeType === 1) {
      const name = String(before.nodeName).toUpperCase();
      if (name === "SCRIPT") return sameScript(before, after);
      // A <template> owns a content fragment that childNodes does not expose.
      // Reusing the live template would silently drop a changed fragment, so
      // any changed template contents reload the page.
      if (name === "TEMPLATE") return before.innerHTML === after.innerHTML;
      patchAttributes(live, before, after);
    }
    for (let index = 0; index < before.childNodes.length; index += 1) {
      if (!patchNode(live.childNodes[index], before.childNodes[index], after.childNodes[index])) {
        return false;
      }
    }
    return true;
  }

  // Everything in <head> except <title> (which is patched separately) must
  // match; a changed meta tag, stylesheet link, style or script needs a real
  // reload.
  function headSignature(root) {
    const parts = [];
    for (const child of Array.from(root.children)) {
      if (child.tagName !== "TITLE") parts.push(child.outerHTML);
    }
    return parts.join("");
  }

  // Patch changed markup into the live page in place, so the new HTML shows
  // without a navigation, the EventSource stays open and scripts keep their
  // state. A changed <head>, a different DOM shape, a changed script, a
  // redirected or non-HTML response, or a failed fetch falls back to a full
  // reload, which runs every script exactly as before.
  let shown = null;
  let swapToken = 0;

  function reloadPage() {
    // Save scroll before the navigation replaces the document.
    rememberScroll();
    window.location.reload();
  }

  function fetchHtml() {
    return fetch(location.href, { cache: "no-store", credentials: "same-origin" }).then((response) => {
      const type = (response.headers.get("content-type") || "").toLowerCase();
      if (!response.ok || !type.includes("text/html")) throw new Error("not html");
      const final = new URL(response.url || location.href, location.href);
      if (
        final.origin !== location.origin ||
        final.pathname !== location.pathname ||
        final.search !== location.search
      ) {
        throw new Error("redirected response needs reload");
      }
      return response.text();
    });
  }

  function startBaseline() {
    if (typeof fetch !== "function") return;
    fetchHtml()
      .then((html) => {
        if (shown === null) shown = html;
      })
      .catch(() => {});
  }

  function swapDocument(change) {
    const token = ++swapToken;
    if (typeof fetch !== "function" || typeof DOMParser !== "function") {
      reloadPage();
      return;
    }
    // A patch needs the old served HTML. If the baseline has not arrived yet
    // (or failed), reload instead of guessing from the live DOM.
    if (shown === null) {
      reloadPage();
      return;
    }
    fetchHtml()
      .then((html) => {
        if (token !== swapToken) return;
        // A markup generation whose baseline fetch crossed the edit can return
        // the new HTML as its baseline; reloading closes that race. A markup
        // edit that still renders identical HTML reloads too, which is safe.
        if (change === "markup" && html === shown) {
          throw new Error("markup needs reload");
        }
        const before = new DOMParser().parseFromString(shown, "text/html");
        const after = new DOMParser().parseFromString(html, "text/html");
        if (
          !before.body ||
          !after.body ||
          !before.head ||
          !after.head ||
          !before.documentElement ||
          !after.documentElement
        ) {
          throw new Error("missing document");
        }
        // Compare the old and new served head only: a live stylesheet swap
        // legitimately rewrites a link, and another template edit must not
        // force a reload because of that earlier style lane.
        if (headSignature(before.head) !== headSignature(after.head)) {
          throw new Error("head change needs reload");
        }
        if (document.documentElement.nodeName !== after.documentElement.nodeName) {
          throw new Error("document element changed");
        }
        patchAttributes(document.documentElement, before.documentElement, after.documentElement);
        if (before.title !== after.title) document.title = after.title;
        if (!patchNode(document.body, before.body, after.body)) {
          throw new Error("markup shape needs reload");
        }
        shown = html;
      })
      .catch(() => {
        if (token !== swapToken) return;
        reloadPage();
      });
  }

  function apply(status) {
    if (!status || typeof status !== "object") return;
    if (seen === null) seen = status.generation;
    if (status.error) {
      showError(status.error, BUILD_TITLE, BUILD_NOTE);
      hideBadge();
      return;
    }
    if (status.generation !== seen) {
      const generation = status.generation;
      seen = generation;
      if (status.mode === "styles" && swapStyles(generation)) {
        hideError();
        dismissed = null;
        hideBadge();
        return;
      }
      hideError();
      dismissed = null;
      hideBadge();
      if (status.change === "markup" || status.change === "build") {
        swapDocument(status.change);
      } else {
        reloadPage();
      }
      return;
    }
    if (status.runtime_error) {
      // A panic or failed request: the page stays up and the overlay shows
      // the error. A new message reopens the overlay after a dismissal.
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

  function startPolling() {
    if (polling) return;
    polling = true;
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
    if (typeof window.EventSource !== "function") {
      startPolling();
      return;
    }
    let failures = 0;
    source = new EventSource("/__hotreload/events");
    source.onopen = () => {
      failures = 0;
    };
    source.onmessage = (event) => {
      try {
        apply(JSON.parse(event.data));
      } catch (_) {
        // Ignore a malformed event and keep the stream open.
      }
    };
    source.onerror = () => {
      failures += 1;
      if (source.readyState === EventSource.CLOSED || failures > 3) {
        source.close();
        startPolling();
      }
    };
  }

  if (typeof module === "object" && module && module.exports) {
    module.exports = { patchAttributes, patchNode, sameScript };
    return;
  }

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && overlay) {
      dismissed = currentError;
      hideError();
    }
  });

  restoreScroll();
  startBaseline();
  connect();
})();
