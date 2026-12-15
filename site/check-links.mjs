// Crawl every internal page, fragment and external link on the docs site.
//
//   cd site
//   bun run check:links
//   bun check-links.mjs https://ironrails-vision-rhkd1q-preview.freebuff.site/
//
// The default is the published production site. Pass a base URL to check the
// preview deployment instead.
const baseArg = process.argv[2] ?? "https://ironrails-vision-rhkd1q.freebuff.site/";
const base = new URL(baseArg);
const baseOrigin = base.origin;
// Pages carry an absolute canonical URL. When the crawler checks a preview,
// treat that production URL as the current base instead of a broken external
// link.
const productionOrigin = "https://ironrails-vision-rhkd1q.freebuff.site";
const extraStarts =
  process.argv.length > 2
    ? process.argv.slice(3)
    : [
        "/docs/readme",
        "/docs/auth",
        "/docs/auth-crates",
        "/docs/auth-axum",
        "/docs/auth-multi-framework",
        "/docs/auth-multi-framework-blog",
        "/docs/auth-build-log",
        "/docs/auth-demo",
        "/docs/auth-ports",
        "/docs/auth-blog",
        "/docs/hot-reload",
        "/docs/doctrine",
        "/docs/porting",
        "/docs/cache",
        "/docs/hosts",
        "/docs/hosts-blog",
        "/docs/falsifiers",
        "/docs/audit",
        "/docs/upgrading",
        "/docs/blog",
        "/docs/go",
        "/docs/go-tutorial",
        "/docs/go-guides",
        "/docs/go-porting",
        "/docs/go-blog",
        "/docs/license",
      ];

const pages = new Set();
const queue = [new URL("/", base).href];
for (const extra of extraStarts) queue.push(new URL(extra, base).href);

const pageCache = new Map();
const assetCache = new Map();
const internalLinks = new Map();
const externalLinks = new Map();
const failures = [];

const clean = (value) => value.replaceAll("&amp;", "&");
const isHtmlPage = (url) =>
  url.origin === baseOrigin &&
  (url.pathname === "/" ||
    url.pathname.startsWith("/docs/") ||
    url.pathname.endsWith("/") ||
    url.pathname.endsWith(".html"));

const fetchOnce = async (url, options = {}) => {
  try {
    return await fetch(url, {
      redirect: "follow",
      ...options,
      signal: AbortSignal.timeout(20000),
      headers: {
        "user-agent":
          "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126 Safari/537.36 iron-link-check",
        ...(options.headers ?? {}),
      },
    });
  } catch (error) {
    return { error };
  }
};

// Rails returns 429 in bursts, so wait as long as it asks, then back off.
const retryDelay = (response, attempt) => {
  const header = response.headers.get("retry-after");
  if (header) {
    const seconds = Number(header);
    if (Number.isFinite(seconds) && seconds >= 0) {
      return Math.min(seconds * 1000, 60000);
    }
    const date = Date.parse(header);
    if (!Number.isNaN(date)) {
      return Math.max(0, Math.min(date - Date.now(), 60000));
    }
  }
  return 1000 * 2 ** attempt;
};

const fetchWithTimeout = async (url, options = {}) => {
  let response = await fetchOnce(url, options);
  for (let attempt = 0; attempt < 3; attempt++) {
    if (response.error || response.status !== 429) return response;
    await response.body?.cancel().catch(() => {});
    await new Promise((resolve) =>
      setTimeout(resolve, retryDelay(response, attempt)),
    );
    response = await fetchOnce(url, options);
  }
  return response;
};

const getPage = async (url) => {
  const key = url.href;
  if (pageCache.has(key)) return pageCache.get(key);
  const response = await fetchWithTimeout(url.href);
  if (response.error) {
    const entry = { ok: false, error: String(response.error) };
    pageCache.set(key, entry);
    return entry;
  }
  const body = response.status === 200 ? await response.text() : "";
  const entry = {
    ok: response.status >= 200 && response.status < 400,
    status: response.status,
    type: response.headers.get("content-type") ?? "",
    body,
  };
  pageCache.set(key, entry);
  return entry;
};

const getAsset = async (url) => {
  const key = url.href;
  if (assetCache.has(key)) return assetCache.get(key);
  const response = await fetchWithTimeout(url.href, { method: "GET" });
  if (response.error) {
    const entry = { ok: false, error: String(response.error) };
    assetCache.set(key, entry);
    return entry;
  }
  await response.body?.cancel().catch(() => {});
  const entry = {
    ok: response.status >= 200 && response.status < 400,
    status: response.status,
    type: response.headers.get("content-type") ?? "",
  };
  assetCache.set(key, entry);
  return entry;
};

while (queue.length > 0) {
  const next = queue.shift();
  const pageUrl = new URL(next);
  pageUrl.hash = "";
  if (pages.has(pageUrl.href)) continue;
  pages.add(pageUrl.href);

  const page = await getPage(pageUrl);
  if (!page.ok) {
    failures.push({ kind: "page", url: pageUrl.href, detail: page.error ?? page.status });
    continue;
  }
  if (!page.type.includes("text/html")) {
    failures.push({
      kind: "page type",
      url: pageUrl.href,
      detail: page.type || "missing content-type",
    });
    continue;
  }

  const pageBody = page.body
    .replace(/<pre[\s\S]*?<\/pre>/gi, "")
    .replace(/<code[\s\S]*?<\/code>/gi, "");
  const matches = [
    ...pageBody.matchAll(/\b(?:href|src)="([^"]+)"/g),
  ].map((match) => clean(match[1]));

  for (const raw of matches) {
    if (
      raw.startsWith("mailto:") ||
      raw.startsWith("tel:") ||
      raw.startsWith("javascript:") ||
      raw.startsWith("data:")
    ) {
      continue;
    }

    let target;
    try {
      target = new URL(raw, pageUrl);
    } catch {
      failures.push({ kind: "parse", page: pageUrl.href, url: raw, detail: "invalid URL" });
      continue;
    }

    if (target.origin === productionOrigin && baseOrigin !== productionOrigin) {
      target = new URL(`${target.pathname}${target.search}${target.hash}`, base);
    }

    // A documentation example may print a loopback URL; it is not a live
    // external dependency of the published site.
    if (target.hostname === "127.0.0.1" || target.hostname === "localhost") {
      continue;
    }

    if (target.origin !== baseOrigin) {
      const key = target.href;
      if (!externalLinks.has(key)) {
        const response = await fetchWithTimeout(key, { method: "GET" });
        if (response.error) {
          externalLinks.set(key, { ok: false, detail: String(response.error) });
        } else {
          await response.body?.cancel().catch(() => {});
          externalLinks.set(key, {
            ok: response.status >= 200 && response.status < 400,
            status: response.status,
          });
        }
      }
      const result = externalLinks.get(key);
      if (!result.ok) {
        failures.push({
          kind: "external",
          page: pageUrl.href,
          url: key,
          detail: result.detail ?? result.status,
        });
      }
      continue;
    }

    const hash = decodeURIComponent(target.hash.slice(1));
    const assetUrl = new URL(target.href);
    assetUrl.hash = "";
    const linkKey = `${pageUrl.href} -> ${target.href}`;
    if (!internalLinks.has(linkKey)) {
      const result = await getAsset(assetUrl);
      internalLinks.set(linkKey, result);
      if (!result.ok) {
        failures.push({
          kind: "internal",
          page: pageUrl.href,
          url: target.href,
          detail: result.error ?? result.status,
        });
      }
    }

    if (hash) {
      const targetPage =
        target.pathname === pageUrl.pathname && target.search === pageUrl.search
          ? page
          : await getPage(assetUrl);
      if (!targetPage.ok || !targetPage.body) {
        failures.push({
          kind: "fragment target",
          page: pageUrl.href,
          url: target.href,
          detail: targetPage.error ?? targetPage.status ?? "no body",
        });
      } else if (!targetPage.body.includes(`id="${hash}"`)) {
        failures.push({
          kind: "fragment",
          page: pageUrl.href,
          url: target.href,
          detail: `no id="${hash}"`,
        });
      }
    }

    if (isHtmlPage(target) && target.pathname !== pageUrl.pathname) {
      queue.push(target.href);
    }
  }
}

const internalFailures = failures.filter((failure) =>
  ["page", "page type", "internal", "fragment", "fragment target", "parse"].includes(
    failure.kind,
  ),
);
const externalFailures = failures.filter((failure) => failure.kind === "external");
const externalOk = [...externalLinks.values()].filter((result) => result.ok).length;
const internalOk = [...internalLinks.values()].filter((result) => result.ok).length;

console.log(`Base: ${base.href}`);
console.log(`Pages crawled: ${pages.size}`);
console.log(
  `Internal links checked: ${internalLinks.size} (${internalOk} ok, ${
    internalLinks.size - internalOk
  } failed)`,
);
console.log(
  `External links checked: ${externalLinks.size} (${externalOk} ok, ${
    externalLinks.size - externalOk
  } failed)`,
);

if (externalLinks.size > 0) {
  console.log("\nExternal links:");
  for (const [url, result] of externalLinks) {
    console.log(`  ${result.ok ? "ok " : "FAIL"} ${result.status ?? result.detail} ${url}`);
  }
}

if (failures.length > 0) {
  console.log("\nFailures:");
  for (const failure of failures) {
    console.log(
      `  ${failure.kind}: ${failure.url} (from ${failure.page ?? base.href}) — ${failure.detail}`,
    );
  }
}

if (internalFailures.length > 0 || externalFailures.length > 0) process.exit(1);
