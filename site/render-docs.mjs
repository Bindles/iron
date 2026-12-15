// Regenerate the documentation pages after editing the Markdown sources:
//
//   cd site
//   bun install
//   bun run docs
//   bun run check:docs
//
// The output is committed under site/public/docs so the static site does not
// need a build step at deploy time. `check:docs` renders to memory and fails
// when the committed HTML has drifted from the Markdown sources.
import { marked } from "marked";
import { gfmHeadingId, getHeadingList } from "marked-gfm-heading-id";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const siteDir = fileURLToPath(new URL(".", import.meta.url));
const root = dirname(siteDir);
const siteUrl = "https://iron.freebuff.site";
const outDir = join(siteDir, "public/docs");
const check = process.argv.includes("--check");
if (!check) await mkdir(outDir, { recursive: true });

marked.use(gfmHeadingId({ globalSlugs: false }));

const escapeHtml = (value) =>
  String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");

// A repo-only block is for the GitHub README, not the site page. The site is
// already the site, so a note like its own URL is noise there.
const stripRepoOnly = (markdown) =>
  markdown.replace(/<!--\s*repo-only\s*-->[\s\S]*?<!--\s*\/repo-only\s*-->\s*/g, "");

const stripInlineMarkdown = (value) =>
  value
    .replace(/`([^`]*)`/g, "$1")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/\*([^*]+)\*/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .trim();

const docs = [
  {
    key: "readme",
    source: "README.md",
    out: "readme.html",
    url: "/docs/readme",
    label: "README",
    small: "The manual",
    kicker: "Documentation · README · v0.1.0",
    title: "The iron manual — iron",
    description:
      "The complete manual for iron: resource routing, controllers, the ActiveRecord-shaped ORM, migrations, ERB views, sessions, flash, CSRF, the CLI, testing and what is not implemented.",
  },
  {
    key: "auth",
    source: "AUTH.md",
    out: "auth.html",
    url: "/docs/auth",
    label: "Auth manual",
    small: "The complete layer",
    kicker: "Documentation · Auth · The complete layer",
    title: "The auth manual — iron",
    description:
      "The complete iron auth surface: install it, the route table, configuration defaults, service API, TOTP and recovery codes, Google one-click, the security model and the Devise mapping.",
  },
  {
    key: "auth-crates",
    source: "AUTH_CRATES.md",
    out: "auth-crates.html",
    url: "/docs/auth-crates",
    label: "Auth crates",
    small: "The design",
    kicker: "Documentation · Auth · Crates",
    title: "Auth crates: core, Axum and iron — iron",
    description:
      "The core, Axum and iron crate design: the store and session contracts, the shared HTTP state machine, migration ownership and the parity test matrix.",
  },
  {
    key: "auth-axum",
    source: "AUTH_AXUM.md",
    out: "auth-axum.html",
    url: "/docs/auth-axum",
    label: "Axum adapter",
    small: "Phase 1 preview",
    kicker: "Documentation · Frameworks · Axum",
    title: "Axum auth: the Phase 1 preview — iron",
    description:
      "Run the first neutral auth host: the Axum router, tower-sessions bridge, current-user helper, memory stores, CSRF, remember-me and a five-minute demo, with the preview limits named.",
  },
  {
    key: "auth-multi-framework",
    source: "AUTH_MULTI_FRAMEWORK.md",
    out: "auth-multi-framework.html",
    url: "/docs/auth-multi-framework",
    label: "Multi-framework",
    small: "The map",
    kicker: "Documentation · Auth · Multi-framework",
    title: "One auth layer, every Rust host — iron",
    description:
      "The multi-framework auth product: Axum, Actix-web, Poem, Rocket and iron adapters, SQLx, SeaORM and Diesel stores, docs, demos, blogs and the 26-week build map.",
  },
  {
    key: "auth-multi-framework-blog",
    source: "AUTH_MULTI_FRAMEWORK_BLOG.md",
    out: "auth-multi-framework-blog.html",
    url: "/docs/auth-multi-framework-blog",
    label: "Kickoff blog",
    small: "The story",
    kicker: "Documentation · Blog · Five hosts",
    title: "One auth layer, five hosts — iron",
    description:
      "Why iron auth is moving to one framework-neutral core, what stays the same, how the five hosts differ, and what the 4-6 month build will and will not claim.",
  },
  {
    key: "auth-build-log",
    source: "AUTH_BUILD_LOG.md",
    out: "auth-build-log.html",
    url: "/docs/auth-build-log",
    label: "Build log",
    small: "Daily record",
    kicker: "Documentation · Auth · Build log",
    title: "Auth build log — iron",
    description:
      "The daily creation record for the multi-framework auth product: what changed, what passed, what is next and what is not checked.",
  },
  {
    key: "auth-demo",
    source: "AUTH_DEMO.md",
    out: "auth-demo.html",
    url: "/docs/auth-demo",
    label: "Try auth",
    small: "Five-minute demo",
    kicker: "Documentation · Auth · Five-minute demo",
    title: "Try the auth layer — iron",
    description:
      "Run a real iron auth application: register, open the account page, enroll TOTP, sign in through the challenge, spend a recovery code and call the JSON session endpoint.",
  },
  {
    key: "auth-ports",
    source: "AUTH_PORTS.md",
    out: "auth-ports.html",
    url: "/docs/auth-ports",
    label: "Rust vs Go",
    small: "Two ports",
    kicker: "Documentation · Auth · Rust vs Go",
    title: "Rust and Go: one auth contract — iron",
    description:
      "A detailed comparison of the Rust and Go auth implementations: shared behavior, install paths, data models, recovery-code atomicity, sessions, mail, OAuth, tests and how to choose.",
  },
  {
    key: "auth-blog",
    source: "AUTH_BLOG.md",
    out: "auth-blog.html",
    url: "/docs/auth-blog",
    label: "Auth blog",
    small: "The story",
    kicker: "Documentation · Blog · One contract",
    title: "One auth contract, two runtimes — iron",
    description:
      "Why iron auth exists in both Rust and Go, what the port kept, the recovery-code race that made the stores diverge, and why two local libraries beat a shared network core.",
  },
  {
    key: "hot-reload",
    source: "HOT_RELOAD.md",
    out: "hot-reload.html",
    url: "/docs/hot-reload",
    label: "Hot reload",
    small: "The extraction",
    kicker: "Documentation · Hot reload",
    title: "Hot reload for the Rust ecosystem — iron",
    description:
      "The framework-neutral hotreload crates: a stable C ABI and versioned HTTP envelope, Axum adapter, iron integration, Laravel-Rust adapter path, state limits and the extracted ABI/build/watch primitives.",
  },
  {
    key: "doctrine",
    source: "DOCTRINE.md",
    out: "doctrine.html",
    url: "/docs/doctrine",
    label: "Doctrine",
    small: "The argument",
    kicker: "Documentation · Doctrine · v0.1.0",
    title: "The iron doctrine — iron",
    description:
      "The ten principles iron optimises for, the decision hierarchy, the promise ledger with evidence and falsifiers, the six-question porting test, the measured performance model, the security contract, the non-goals and what done means.",
  },
  {
    key: "batteries",
    source: "BATTERIES.md",
    out: "batteries.html",
    url: "/docs/batteries",
    label: "Batteries",
    small: "The map",
    kicker: "Documentation · Batteries · v1.0",
    title: "The batteries doctrine — iron",
    description:
      "What a battery is, the eight rules, the current map of batteries and the done test: one crate, one path, one generator, one doc page and shared conformance cases.",
  },
  {
    key: "porting",
    source: "PORTING.md",
    out: "porting.html",
    url: "/docs/porting",
    label: "Porting",
    small: "The backlog",
    kicker: "Documentation · Porting backlog",
    title: "Porting the rest of Rails — iron",
    description:
      "The task system for the rest of the Rails port: rules, layers, landed cards, the backlog and what done means for a wave.",
  },
  {
    key: "cache",
    source: "CACHE.md",
    out: "cache.html",
    url: "/docs/cache",
    label: "Caching",
    small: "Post-1.0 battery",
    kicker: "Documentation · Caching",
    title: "Caching — iron",
    description:
      "The framework-neutral iron cache: memory and file stores, TTL, async fetch, JSON and counters, with the invalidation and cross-host limits named.",
  },
  {
    key: "hosts",
    source: "HOSTS.md",
    out: "hosts.html",
    url: "/docs/hosts",
    label: "Host adapters",
    small: "Twelve surfaces",
    kicker: "Documentation · Host adapters",
    title: "Host adapters — iron",
    description:
      "The twelve Iron host surfaces: health, audit, flags, tenancy, webhooks, media, search, slug, money, state, soft delete and guard, with their stores, tests and limits.",
  },
  {
    key: "hosts-blog",
    source: "HOSTS_BLOG.md",
    out: "hosts-blog.html",
    url: "/docs/hosts-blog",
    label: "Hosts blog",
    small: "The story",
    kicker: "Documentation · Blog · Twelve surfaces",
    title: "One request, twelve adapters — iron",
    description:
      "Why the twelve Iron host surfaces share the request-path stores, how audit and health stay separate, the three bugs the end-to-end tests found, and the limits that stay in ListX.",
  },
  {
    key: "falsifiers",
    source: "FALSIFIERS.md",
    out: "falsifiers.html",
    url: "/docs/falsifiers",
    label: "Falsifiers",
    small: "The tests",
    kicker: "Documentation · Falsifiers",
    title: "What would prove iron wrong — iron",
    description:
      "One falsifier for each promise in the ledger, with the code that keeps it and the observation that would prove it false.",
  },
  {
    key: "audit",
    source: "AUDIT.md",
    out: "audit.html",
    url: "/docs/audit",
    label: "Audit",
    small: "The review",
    kicker: "Documentation · Audit record",
    title: "The external review record — iron",
    description:
      "The external review rounds, their findings and the answers in the tree, including the gaps the review did not close.",
  },
  {
    key: "upgrading",
    source: "UPGRADING.md",
    out: "upgrading.html",
    url: "/docs/upgrading",
    label: "Upgrading",
    small: "API breaks",
    kicker: "Documentation · Upgrading",
    title: "Upgrading iron — iron",
    description:
      "Every source-compatibility change since 0.1, with the migration for each and the reasoning behind it.",
  },
  {
    key: "blog",
    source: "examples/blog/README.md",
    out: "blog.html",
    url: "/docs/blog",
    label: "Demo",
    small: "The blog",
    kicker: "Documentation · Demo application",
    title: "The demo blog — iron",
    description:
      "The complete demo application: routes, controllers, models, migrations, views and the end-to-end tests that drive the real pipeline.",
  },
  {
    key: "go",
    source: "go/README.md",
    out: "go.html",
    url: "/docs/go",
    label: "Go port",
    small: "The port",
    kicker: "Documentation · Go port · v0.1.0",
    title: "Go port (legacy) — iron",
    description:
      "The legacy go/ copy of the Devise-shaped Go auth port. The current package lives at github.com/Bindles/ironauth.",
  },
  {
    key: "go-tutorial",
    source: "go/TUTORIAL.md",
    out: "go-tutorial.html",
    url: "/docs/go-tutorial",
    label: "Go tutorial",
    small: "First 15 minutes",
    kicker: "Documentation · Go tutorial",
    title: "Add authentication to a Go app — iron",
    description:
      "A hands-on tutorial: create a Go module, mount the iron auth handler, protect a page, reset a password and call the JSON API.",
  },
  {
    key: "go-guides",
    source: "go/GUIDES.md",
    out: "go-guides.html",
    url: "/docs/go-guides",
    label: "Go guides",
    small: "Production",
    kicker: "Documentation · Go guides",
    title: "Go auth guides — iron",
    description:
      "Production guides for the Go port: a PostgreSQL user store, transaction-safe token consumption, shared sessions, mail delivery, proxies, JSON clients, testing and the Devise mapping.",
  },
  {
    key: "go-postgres",
    source: "go/auth/postgres/README.md",
    out: "go-postgres.html",
    url: "/docs/go-postgres",
    label: "Go sessions",
    small: "PostgreSQL",
    kicker: "Documentation · Go sessions",
    title: "Shared PostgreSQL sessions — iron",
    description:
      "A pluggable Go session backend over database/sql: the auth_sessions schema, transactional rotation, cleanup, fail-closed errors and the opt-in two-handle integration test.",
  },
  {
    key: "go-porting",
    source: "go/PORTING.md",
    out: "go-porting.html",
    url: "/docs/go-porting",
    label: "Go creation",
    small: "How it was made",
    kicker: "Documentation · Go creation record",
    title: "How the Go port was made — iron",
    description:
      "The creation record for the Go auth port: the Rust modules it came from, the mapping, the invariants kept, the deliberate differences and the test strategy.",
  },
  {
    key: "go-blog",
    source: "go/BLOG.md",
    out: "go-blog.html",
    url: "/docs/go-blog",
    label: "Go blog",
    small: "The story",
    kicker: "Documentation · Blog",
    title: "Devise without Ruby — iron",
    description:
      "Why the Devise-shaped auth surface was ported to Go, the decisions worth keeping, and what the port refuses to do.",
  },
  {
    key: "license",
    source: "LICENSE",
    out: "license.html",
    url: "/docs/license",
    label: "License",
    small: "MIT",
    kicker: "Documentation · License",
    title: "MIT license — iron",
    description: "The MIT license that covers iron and its documentation.",
    plainText: true,
  },
];

const goDocs = Object.fromEntries(
  docs
    .filter((doc) => (doc.key === "go" || doc.key.startsWith("go-")) && /^go\/[^/]+$/.test(doc.source))
    .map((doc) => [doc.source.split("/").pop(), doc.url]),
);

const authDocs = Object.fromEntries(
  docs
    .filter((doc) => doc.key === "auth" || doc.key.startsWith("auth-"))
    .map((doc) => [doc.source, doc.url]),
);

authDocs["AUTH_GOOGLE_SETUP.md"] =
  "https://github.com/Bindles/iron/blob/main/AUTH_GOOGLE_SETUP.md";

const rewriteLinks = (markdown, page) => {
  let out = markdown
    .replaceAll(
      "(AUTH_CRATES.md#http-parity-cases)",
      `(${authDocs["AUTH_CRATES.md"]}#http-parity-cases)`,
    )
    .replaceAll(
      "(AUTH_CRATES.md)",
      `(${authDocs["AUTH_CRATES.md"]})`,
    )
    .replaceAll(
      "(AUTH_MULTI_FRAMEWORK_BLOG.md)",
      `(${authDocs["AUTH_MULTI_FRAMEWORK_BLOG.md"]})`,
    )
    .replaceAll(
      "(AUTH_MULTI_FRAMEWORK.md)",
      `(${authDocs["AUTH_MULTI_FRAMEWORK.md"]})`,
    )
    .replaceAll(
      "(AUTH_BUILD_LOG.md)",
      `(${authDocs["AUTH_BUILD_LOG.md"]})`,
    )
    .replace(
      /\(go\/(README|TUTORIAL|GUIDES|PORTING|BLOG)\.md(#[^)]*)?\)/g,
      (_match, name, anchor = "") => `(${goDocs[`${name}.md`]}${anchor})`,
    );
  if (page.key.startsWith("go")) {
    out = out
      .replace(/\(auth\/postgres\/README\.md\)/g, "(/docs/go-postgres)")
      .replace(
        /\((?:\\.\/)?(README|TUTORIAL|GUIDES|PORTING|BLOG)\.md(#[^)]*)?\)/g,
        (_match, name, anchor = "") => `(${goDocs[`${name}.md`]}${anchor})`,
      )
      .replace(
        /\(GOOGLE_SETUP\.md\)/g,
        "(https://github.com/Bindles/iron/blob/main/go/GOOGLE_SETUP.md)",
      )
      .replace(
        /\(\.\.\/AUTH_GOOGLE_SETUP\.md\)/g,
        "(https://github.com/Bindles/iron/blob/main/AUTH_GOOGLE_SETUP.md)",
      )
      .replace(/\(\.\.\/AUTH\.md(#[^)]*)?\)/g, "(/docs/readme#authentication)")
      .replace(/\(\.\.\/LICENSE\)/g, "(/docs/license)")
      .replace(/\(\.\.\/README\.md\)/g, "(/docs/readme)")
      .replace(/\(\.\.\/PORTING\.md\)/g, "(/docs/porting)");
  }
  return out
    .replace(
      /\((?:\\.\/)?(AUTH(?:_AXUM|_PORTS|_DEMO|_BLOG|_GOOGLE_SETUP)?\.md)(#[^)]*)?\)/g,
      (_match, file, anchor = "") => `(${authDocs[file]}${anchor})`,
    )
    .replace(/\[`hotreload`\]\(HOT_RELOAD\.md\)/g, "[`hotreload`](/docs/hot-reload)")
    .replace(/\[`HOT_RELOAD\.md`\]\(HOT_RELOAD\.md\)/g, "`HOT_RELOAD.md`")
    .replace(
      /\(examples\/blog\/README\.md\)/g,
      "(/docs/blog)",
    )
    .replace(/\[([^\]]+)\]\((?:crates|examples)\/[^)]+\)/g, "`$1`")
    .replace(/\(\.\.\/\.\.\/README\.md\)/g, "(/docs/readme)")
    .replace(
      /\(benchmarks\/README\.md\)/g,
      "(https://github.com/Bindles/iron/blob/main/benchmarks/README.md)",
    )
    .replace(/\(\.\.\/\.\.\/PORTING\.md\)/g, "(/docs/porting)")
    .replace(/\[`Config::from_env`\]\(\.\.\/\.\.\/crates\/iron\/src\/config\.rs\)/g, "`Config::from_env`")
    .replace(
      /\((HOSTS_BLOG|HOSTS)\.md(#[^)\s]+)?\)/g,
      (_match, file, anchor = "") =>
        `(/docs/${file === "HOSTS" ? "hosts" : "hosts-blog"}${anchor})`,
    )
    .replace(
      /\((DOCTRINE|README|PORTING|CACHE|FALSIFIERS|AUDIT|UPGRADING|BATTERIES)\.md(#[^)\s]+)?\)/g,
      (_match, file, anchor = "") =>
        `(/docs/${file === "BATTERIES" ? "batteries" : file.toLowerCase()}${anchor})`,
    )
    .replace(
      /\((SUBDOCTRINE|KANBAN|CONFORMANCE|TRACE|AUTH_SCOPES|GO-PARITY|auth-v2-session-envelope)\.md(#[^)]*)?\)/g,
      (_match, file, anchor = "") =>
        `(https://github.com/Bindles/iron/blob/main/${file}.md${anchor})`,
    )
    .replace(/\(LICENSE\)/g, "(/docs/license)")
    .replace(/\[`MARKETING\.md`\]\(MARKETING\.md\)/g, "`MARKETING.md`")
    .replace(
      /\((?:\\.\/)?(LIMITATIONS|DOCTRINE_TASKS|HOT_RELOAD_ADOPTION)\.md(#[^)]*)?\)/g,
      (_match, file, anchor = "") =>
        `(https://github.com/Bindles/iron/blob/main/${file}.md${anchor})`,
    )
    .replace(
      /\((?:\\.\/)?conformance\/(routes|vectors)\.json\)/g,
      (_match, file) =>
        `(https://github.com/Bindles/iron/blob/main/conformance/${file}.json)`,
    );
};

const pageShell = ({ page, article, toc }) => {
  const docLinks = docs
    .map(
      (doc) => `          <a href="${doc.url}"${
        doc.key === page.key ? ' aria-current="page" class="is-active"' : ""
      }>
            <span>${doc.label}</span>
            <small>${doc.small}</small>
          </a>`,
    )
    .join("\n");

  const tocBlock = toc
    ? `          <details class="doc-toc">
            <summary>On this page</summary>
            <ol>
${toc}
            </ol>
          </details>`
    : "";

  const current = docs.findIndex((doc) => doc.key === page.key);
  const previous = current > 0 ? docs[current - 1] : null;
  const next = current < docs.length - 1 ? docs[current + 1] : null;
  const pager = [];
  if (previous) {
    pager.push(
      `<a class="doc-pager-previous" href="${previous.url}"><span>Previous</span>${previous.label}</a>`,
    );
  }
  if (next) {
    pager.push(
      `<a class="doc-pager-next" href="${next.url}"><span>Next</span>${next.label} →</a>`,
    );
  }

  return `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${escapeHtml(page.title)}</title>
  <meta name="description" content="${escapeHtml(page.description)}">
  <meta name="theme-color" content="#0a0b0d">
  <link rel="canonical" href="${siteUrl}${page.url}">
  <meta property="og:type" content="article">
  <meta property="og:site_name" content="iron">
  <meta property="og:title" content="${escapeHtml(page.title)}">
  <meta property="og:description" content="${escapeHtml(page.description)}">
  <meta property="og:url" content="${siteUrl}${page.url}">
  <meta name="twitter:card" content="summary">
  <link rel="icon" href="/favicon.svg" type="image/svg+xml">
  <link rel="stylesheet" href="/style.css">
  <link rel="stylesheet" href="/docs.css">
</head>
<body class="doc-page">
  <a class="skip" href="#main">Skip to content</a>

  <header class="site-header">
    <a class="wordmark" href="/" aria-label="iron home">
      <svg class="mark" viewBox="0 0 32 32" aria-hidden="true">
        <path d="M6 5v22M16 5v22M26 5v22" />
        <path class="ties" d="M3 11h26M3 21h26" />
      </svg>
      <span>iron</span>
    </a>
    <nav aria-label="Sections">
      <a href="/#auth">Auth</a>
      <a href="/#wager">The wager</a>
      <a href="/#promises">Promises</a>
      <a href="/#works">What works</a>
      <a href="/#architecture">Architecture</a>
      <a href="/#doctrine">Doctrine</a>
      <a href="/docs/hosts">Hosts</a>
    </nav>
    <a class="btn btn-small" href="/docs/readme">Docs</a>
  </header>

  <main id="main" class="doc-main">
    <div class="doc-layout">
      <aside class="doc-sidebar">
        <p class="doc-label">Documentation</p>
        <nav class="doc-switch" aria-label="Documents">
${docLinks}
        </nav>
${tocBlock}
      </aside>

      <article class="doc-content">
        <p class="doc-kicker">${escapeHtml(page.kicker)}</p>
${article}
        <nav class="doc-pager" aria-label="Documentation pages">
${pager.join("\n")}
        </nav>
      </article>
    </div>
  </main>

  <footer class="site-footer">
    <div class="foot-brand">
      <svg class="mark" viewBox="0 0 32 32" aria-hidden="true">
        <path d="M6 5v22M16 5v22M26 5v22" />
        <path class="ties" d="M3 11h26M3 21h26" />
      </svg>
      <span>iron</span>
    </div>
    <p>Rails' conventions, in Rust, on tokio and axum. Not affiliated with Rails or the Rust project.</p>
    <p class="foot-meta">MIT · v0.1.0 · 2026</p>
  </footer>
</body>
</html>
`;
};

const prepareHtml = (html) =>
  html
    .replace(/<table>/g, '<div class="table-wrap"><table>')
    .replace(/<\/table>/g, "</table></div>")
    .replace(
      /<a href="(https?:\/\/[^"]+)"/g,
      '<a href="$1" target="_blank" rel="noreferrer"',
    );

let stale = 0;

for (const page of docs) {
  const source = await readFile(join(root, page.source), "utf8");
  let article;
  let toc = "";

  if (page.plainText) {
    // A Windows checkout can hand us CRLF; the committed HTML is LF.
    const plain = source.replaceAll("\r\n", "\n").trimEnd();
    article = `<h1>License</h1>
<pre class="license-text">${escapeHtml(plain)}</pre>`;
  } else {
    const markdown = rewriteLinks(stripRepoOnly(source), page);
    const html = prepareHtml(await marked.parse(markdown));
    const headings = getHeadingList();
    const entries = headings.filter(
      (heading) => heading.level === 2 && heading.id !== "contents",
    );
    toc = entries
      .map(
        (heading) =>
          `              <li><a href="#${heading.id}">${escapeHtml(
            stripInlineMarkdown(heading.raw),
          )}</a></li>`,
      )
      .join("\n");
    article = html;
  }

  const output = pageShell({ page, article, toc });
  const outputPath = join(outDir, page.out);

  if (check) {
    const existing = await readFile(outputPath, "utf8").catch(() => null);
    if (existing !== output) {
      console.error(`stale: site/public/docs/${page.out}`);
      stale += 1;
    }
  } else {
    await writeFile(outputPath, output, "utf8");
    console.log(`wrote ${page.out} (${output.length} bytes)`);
  }
}

if (check) {
  if (stale > 0) {
    console.error(`\n${stale} documentation page(s) are stale; run bun run docs.`);
    process.exit(1);
  }
  console.log("documentation pages are current");
}
