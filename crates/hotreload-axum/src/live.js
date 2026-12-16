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
      // Reload before overlay or badge cleanup: the navigation replaces the
      // document, so removing nodes here would only invalidate layout first.
      rememberScroll();
      window.location.reload();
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

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && overlay) {
      dismissed = currentError;
      hideError();
    }
  });

  restoreScroll();
  connect();
})();
