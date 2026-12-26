// The one registry for the Iron documentation site.
//
// A page is one entry in `pages`. The renderer, the sidebar, the pager, the
// Markdown link rewrites and the link crawler all read this list. To add a
// page, add one entry here and run `bun run docs`.
//
//   cd site
//   bun run docs        # write site/public/docs
//   bun run check:docs  # fail when the committed HTML is stale
//   bun run check:links # crawl the published site
export const siteUrl = "https://iron-docs-hom6sa.freebuff.site";
export const repoUrl = "https://github.com/Bindles/iron";
export const repoBranch = "main";

const pages = [
  {
    source: "README.md",
    url: "/docs/readme",
    label: "README",
    small: "The manual",
    kicker: "Documentation · README · v1.0.0",
    title: "The iron manual — iron",
    description:
      "The complete manual for iron: resource routing, controllers, the ActiveRecord-shaped ORM, migrations, ERB views, sessions, flash, CSRF, the CLI, testing and what is not implemented.",
  },
  {
    source: "ROADMAP.md",
    url: "/docs/roadmap",
    label: "Roadmap",
    small: "Live status and rounds",
    kicker: "Documentation · Roadmap · Current state",
    title: "iron roadmap and current state — iron",
    description:
      "The living iron roadmap: what iron is now, the finished rounds including the admin sign-in guard and app name, the next open card, and the rule that every finished round updates ROADMAP.md and LOCAL_NOTES.md.",
  },
  {
    source: "ROADMAP_2.0.md",
    url: "/docs/roadmap-2",
    label: "Roadmap 2.0",
    small: "The next horizon",
    kicker: "Documentation · Roadmap · 2.0",
    title: "Iron 2.0 — one executable contract, two runtimes, agent-native by default — iron",
    description:
      "The revised iron 2.0 plan: 19 cards in three capped waves toward one executable contract, two certified runtimes and an agent-native production lifecycle, with current evidence and named blockers.",
  },
  {
    source: "docs/BROWSER-GATE.md",
    url: "/docs/browser-gate",
    label: "Browser gates",
    small: "Hand checks in the browser",
    kicker: "Documentation · Quality · Browser gates",
    title: "Browser gates — iron",
    description:
      "Hand checks of generated apps in the Freebuff Local browser: the new-user path, admin CRUD, auth scopes, validation pages, the admin sign-in guard and the app name.",
  },
  {
    source: "METRICS.md",
    url: "/docs/metrics",
    label: "Metrics and drain",
    small: "Production seams",
    kicker: "Documentation · Production · Metrics and drain",
    title: "HTTP metrics and bounded shutdown — iron",
    description:
      "The dependency-free HTTP metrics seam with an optional OTel-shaped bridge, plus the bounded shutdown drain: configurable 30-second default, /ready 503 during drain, /health up and forced exit at the budget.",
  },
  {
    source: "DEPLOY.md",
    url: "/docs/deploy",
    label: "Deploy and smoke",
    small: "Docker and checks",
    kicker: "Documentation · Production · Deploy",
    title: "Deploy an Iron app — iron",
    description:
      "iron deploy:init writes a Dockerfile, .dockerignore and health-checked deploy.json (a core app gets IRON_CORE_DATA set); iron smoke builds and boots the app on a loopback port and checks /health, /ready, one route and, for a core app, GET /<segment> with its revision header, with no cloud credentials.",
  },
  {
    source: "DEV_MCP.md",
    url: "/docs/dev-mcp",
    label: "Dev MCP bridge",
    small: "Read-only loopback",
    kicker: "Documentation · Agent · Dev MCP",
    title: "Read-only MCP bridge in iron dev — iron",
    description:
      "The loopback-only read-only MCP bridge in iron dev: get_reload_status, get_errors, get_core_state, get_request_trace, list_routes, check_route, get_core_openapi and preview_core_edit, with port selection, JSON-RPC transport, Host guard, tool shapes and the core state contract.",
  },
  {
    source: "CORE_STUDIO.md",
    url: "/docs/core-studio",
    label: "Core Studio",
    small: "UP/Ruby → Rust",
    kicker: "Documentation · Core Studio · Vertical slice",
    title: "Iron Core Studio — iron",
    description:
      "Iron Core Studio: edit an app of one to three units in UP, Ruby, Python or Rust, validate with presence and length rules and update and destroy guards, sync, verify over HTTP, print OpenAPI and hot-reload with iron dev. Exact or refuse, no AI in the translation path, read-only MCP.",
  },
  {
    source: "CORE_STUDIO_BLOG.md",
    url: "/docs/core-studio-blog",
    label: "Core Studio blog",
    small: "The story",
    kicker: "Documentation · Blog · Core Studio",
    title: "Edit in Ruby, run in Rust: the Core Studio story — iron",
    description:
      "Why the first core slice pairs a four-form tree with Iron Rust, iron dev and a read-only MCP bridge, the adopt-rule bug the audit caught, and what the slice refuses to claim.",
  },
  {
    source: "examples/core-studio/README.md",
    url: "/docs/core-studio-demo",
    label: "Core Studio demo",
    small: "The example",
    kicker: "Documentation · Core Studio · Demo",
    title: "Run the Core Studio example — iron",
    description:
      "Run the Core Studio proof app: files, iron core sync --check/--dry-run/--from, iron core restore, the Ruby, Python and Rust views, iron core verify, OpenAPI and script output, the durable store, the iron dev loop, MCP tools and the smoke test.",
  },
  {
    source: "CORE_STUDIO_2.md",
    url: "/docs/core-studio-2",
    label: "Core Studio 2",
    small: "Phase 2 plan",
    kicker: "Documentation · Core Studio · Phase 2",
    title: "Core Studio Phase 2 — from a slice to a small product — iron",
    description:
      "The Core Studio Phase 2 plan and closure record: durable JSON store, update guard, validation breadth, multiple resources, deploy shape, HTTP behavior replay and minimal rollback (CS-01 to CS-08 shipped 2026-12-21: `iron core restore <revision>`, revision history, fresh store reads and a bounded store lock), with exit tests, waves, non-goals and open limits.",
  },
  {
    source: "CORE_STUDIO_3.md",
    url: "/docs/core-studio-3",
    label: "Core Studio 3",
    small: "Phase 3 closure",
    kicker: "Documentation · Core Studio · Phase 3",
    title: "Core Studio Phase 3 — relations, SQLite, HTML, graduation and release hardening — iron",
    description:
      "The Core Studio Phase 3 closure record: relations and nested routes, query filters and sorts, unique and range validation with custom messages, the SQLite store, opt-in HTML views, Ruby and Python behavior parity, whole-app graduation with iron core graduate, and the release hardening scripts, workflows and container path.",
  },
  {
    source: "GO_RELOAD_SPIKE.md",
    url: "/docs/go-reload-spike",
    label: "Go reload spike",
    small: "A2-19 evidence",
    kicker: "Documentation · Go · Reload spike",
    title: "Go request/trace parity cards and reload spike — iron",
    description:
      "The measured A2-19 spike comparing restart with readiness-gated handoff, the canonical gohotreload brief review, proposed Go HTTP/trace parity cards and the go/no-go. Spike only; no implementation claim.",
  },
  {
    source: "conformance/README.md",
    url: "/docs/conformance-kit",
    label: "Conformance kit",
    small: "Shared cases",
    kicker: "Documentation · Contract · Conformance kit",
    title: "The shared conformance kit — iron",
    description:
      "How the shared conformance kit works: case files, fixture spec, iron and Go runners, report schema and the rule that both hosts pass the same cases with one cases_hash.",
  },
  {
    source: "release/README.md",
    url: "/docs/provenance",
    label: "Release provenance",
    small: "Unsigned hashes",
    kicker: "Documentation · Release · Provenance",
    title: "Release provenance — iron",
    description:
      "Unsigned in-repo release provenance: SHA-256 checksums of source inputs, reproduce and check commands, and the boundary that no Sigstore, GPG or external attestation is claimed.",
  },
  {
    source: "AUTH.md",
    url: "/docs/auth",
    label: "Auth manual",
    small: "The complete layer",
    kicker: "Documentation · Auth · The complete layer",
    title: "The auth manual — iron",
    description:
      "The complete iron auth surface: install it, the route table, configuration defaults, service API, TOTP and recovery codes, Google one-click, the security model and the Devise mapping.",
  },
  {
    source: "AUTH_CRATES.md",
    url: "/docs/auth-crates",
    label: "Auth crates",
    small: "The design",
    kicker: "Documentation · Auth · Crates",
    title: "Auth crates: core, Axum and iron — iron",
    description:
      "The core, Axum and iron crate design: the store and session contracts, the shared HTTP state machine, migration ownership and the parity test matrix.",
  },
  {
    source: "AUTH_AXUM.md",
    url: "/docs/auth-axum",
    label: "Axum adapter",
    small: "Phase 1 preview",
    kicker: "Documentation · Frameworks · Axum",
    title: "Axum auth: the Phase 1 preview — iron",
    description:
      "Run the first neutral auth host: the Axum router, tower-sessions bridge, current-user helper, memory stores, CSRF, remember-me and a five-minute demo, with the preview limits named.",
  },
  {
    source: "AUTH_MULTI_FRAMEWORK.md",
    url: "/docs/auth-multi-framework",
    label: "Multi-framework",
    small: "The map",
    kicker: "Documentation · Auth · Multi-framework",
    title: "One auth layer, every Rust host — iron",
    description:
      "The multi-framework auth product: Axum, Actix-web, Poem, Rocket and iron adapters, SQLx, SeaORM and Diesel stores, docs, demos, blogs and the 26-week build map.",
  },
  {
    source: "AUTH_MULTI_FRAMEWORK_BLOG.md",
    url: "/docs/auth-multi-framework-blog",
    label: "Kickoff blog",
    small: "The story",
    kicker: "Documentation · Blog · Five hosts",
    title: "One auth layer, five hosts — iron",
    description:
      "Why iron auth is moving to one framework-neutral core, what stays the same, how the five hosts differ, and what the 4-6 month build will and will not claim.",
  },
  {
    source: "AUTH_BUILD_LOG.md",
    url: "/docs/auth-build-log",
    label: "Build log",
    small: "Daily record",
    kicker: "Documentation · Auth · Build log",
    title: "Auth build log — iron",
    description:
      "The daily creation record for the multi-framework auth product: what changed, what passed, what is next and what is not checked.",
  },
  {
    source: "BLOG_1_0.md",
    url: "/docs/release-blog",
    label: "Release blog",
    small: "1.0 measured",
    kicker: "Documentation · Blog · 1.0 and 2.0",
    title: "1.0, measured: what shipped and what 2.0 must prove — iron",
    description:
      "The 1.0 close board at 36 of 38, pass 15 hot-reload measurements on the Windows reference host, the two external cards left open and the smaller, capped 2.0 wave plan.",
  },
  {
    source: "AUTH_DEMO.md",
    url: "/docs/auth-demo",
    label: "Try auth",
    small: "Five-minute demo",
    kicker: "Documentation · Auth · Five-minute demo",
    title: "Try the auth layer — iron",
    description:
      "Run a real iron auth application: register, open the account page, enroll TOTP, sign in through the challenge, spend a recovery code and call the JSON session endpoint.",
  },
  {
    source: "AUTH_PORTS.md",
    url: "/docs/auth-ports",
    label: "Rust vs Go",
    small: "Two ports",
    kicker: "Documentation · Auth · Rust vs Go",
    title: "Rust and Go: one auth contract — iron",
    description:
      "A detailed comparison of the Rust and Go auth implementations: shared behavior, install paths, data models, recovery-code atomicity, sessions, mail, OAuth, tests and how to choose.",
  },
  {
    source: "AUTH_BLOG.md",
    url: "/docs/auth-blog",
    label: "Auth blog",
    small: "The story",
    kicker: "Documentation · Blog · One contract",
    title: "One auth contract, two runtimes — iron",
    description:
      "Why iron auth exists in both Rust and Go, what the port kept, the recovery-code race that made the stores diverge, and why two local libraries beat a shared network core.",
  },
  {
    source: "HOT_RELOAD.md",
    url: "/docs/hot-reload",
    label: "Hot reload",
    small: "The extraction",
    kicker: "Documentation · Hot reload",
    title: "Hot reload for the Rust ecosystem — iron",
    description:
      "The framework-neutral hotreload crates: a stable C ABI and versioned HTTP envelope, Axum adapter, iron integration, Laravel-Rust adapter path, state limits and the extracted ABI/build/watch primitives.",
  },
  {
    source: "benchmarks/reload/ROUTES.md",
    url: "/docs/reload-routes",
    label: "Routes spike",
    small: "A2-16 evidence",
    kicker: "Documentation · Hot reload · Route hot slice",
    title: "Route-table hot slice (A2-16) — iron",
    description:
      "The measured route-table hot slice: routes.rs edits reload in 148.0 ms against 531.8 ms full-plugin fallback at 0511ae3, with the method, checks and limits.",
  },
  {
    source: "DOCTRINE.md",
    url: "/docs/doctrine",
    label: "Doctrine",
    small: "The argument",
    kicker: "Documentation · Doctrine · v1.0.0",
    title: "The iron doctrine — iron",
    description:
      "The ten principles iron optimises for, the decision hierarchy, the promise ledger with evidence and falsifiers, the six-question porting test, the measured performance model, the security contract, the non-goals and what done means.",
  },
  {
    source: "BATTERIES.md",
    url: "/docs/batteries",
    label: "Batteries",
    small: "The map",
    kicker: "Documentation · Batteries · v1.0",
    title: "The batteries doctrine — iron",
    description:
      "What a battery is, the eight rules, the current map of batteries and the done test: one crate, one path, one generator, one doc page and shared conformance cases.",
  },
  {
    source: "PORTING.md",
    url: "/docs/porting",
    label: "Porting",
    small: "The backlog",
    kicker: "Documentation · Porting backlog",
    title: "Porting the rest of Rails — iron",
    description:
      "The task system for the rest of the Rails port: rules, layers, landed cards, the backlog and what done means for a wave.",
  },
  {
    source: "CACHE.md",
    url: "/docs/cache",
    label: "Caching",
    small: "Post-1.0 battery",
    kicker: "Documentation · Caching",
    title: "Caching — iron",
    description:
      "The framework-neutral iron cache: memory and file stores, TTL, async fetch, JSON and counters, with the invalidation and cross-host limits named.",
  },
  {
    source: "HOSTS.md",
    url: "/docs/hosts",
    label: "Host adapters",
    small: "Twelve surfaces",
    kicker: "Documentation · Host adapters",
    title: "Host adapters — iron",
    description:
      "The twelve Iron host surfaces: health, audit, flags, tenancy, webhooks, media, search, slug, money, state, soft delete and guard, with their stores, tests and limits.",
  },
  {
    source: "HOSTS_BLOG.md",
    url: "/docs/hosts-blog",
    label: "Hosts blog",
    small: "The story",
    kicker: "Documentation · Blog · Twelve surfaces",
    title: "One request, twelve adapters — iron",
    description:
      "Why the twelve Iron host surfaces share the request-path stores, how audit and health stay separate, the three bugs the end-to-end tests found, and the limits that stay in ListX.",
  },
  {
    source: "FALSIFIERS.md",
    url: "/docs/falsifiers",
    label: "Falsifiers",
    small: "The tests",
    kicker: "Documentation · Falsifiers",
    title: "What would prove iron wrong — iron",
    description:
      "One falsifier for each promise in the ledger, with the code that keeps it and the observation that would prove it false.",
  },
  {
    source: "AUDIT.md",
    url: "/docs/audit",
    label: "Audit",
    small: "The review",
    kicker: "Documentation · Audit record",
    title: "The external review record — iron",
    description:
      "The external review rounds, their findings and the answers in the tree, including the gaps the review did not close.",
  },
  {
    source: "UPGRADING.md",
    url: "/docs/upgrading",
    label: "Upgrading",
    small: "API breaks",
    kicker: "Documentation · Upgrading",
    title: "Upgrading iron — iron",
    description:
      "Every source-compatibility change since 0.1, with the migration for each and the reasoning behind it.",
  },
  {
    source: "VERSIONING.md",
    url: "/docs/versioning",
    label: "Versioning",
    small: "SemVer and MSRV",
    kicker: "Documentation · Versioning · v1.0.0",
    title: "Versioning and compatibility — iron",
    description:
      "The iron versioning contract: SemVer 2.0 for the public surface, the declared MSRV, additive changes, deprecation windows and what counts as a breaking change.",
  },
  {
    source: "CHANGELOG.md",
    url: "/docs/changelog",
    label: "Changelog",
    small: "Release notes",
    kicker: "Documentation · Changelog",
    title: "Changelog — iron",
    description:
      "Every notable iron change, including the 1.0.0 freeze, auth mail, conformance waves and hot-reload passes, with the open items named.",
  },
  {
    source: "examples/blog/README.md",
    url: "/docs/blog",
    label: "Demo",
    small: "The blog",
    kicker: "Documentation · Demo application",
    title: "The demo blog — iron",
    description:
      "The complete demo application: routes, controllers, models, migrations, views and the end-to-end tests that drive the real pipeline.",
  },
  {
    source: "go/README.md",
    url: "/docs/go",
    label: "Go port",
    small: "The port",
    kicker: "Documentation · Go port · v0.1.0",
    title: "Go port (legacy) — iron",
    description:
      "The legacy go/ copy of the Devise-shaped Go auth port. The current package lives at github.com/Bindles/ironauth.",
  },
  {
    source: "go/TUTORIAL.md",
    url: "/docs/go-tutorial",
    label: "Go tutorial",
    small: "First 15 minutes",
    kicker: "Documentation · Go tutorial",
    title: "Add authentication to a Go app — iron",
    description:
      "A hands-on tutorial: create a Go module, mount the iron auth handler, protect a page, reset a password and call the JSON API.",
  },
  {
    source: "go/GUIDES.md",
    url: "/docs/go-guides",
    label: "Go guides",
    small: "Production",
    kicker: "Documentation · Go guides",
    title: "Go auth guides — iron",
    description:
      "Production guides for the Go port: a PostgreSQL user store, transaction-safe token consumption, shared sessions, mail delivery, proxies, JSON clients, testing and the Devise mapping.",
  },
  {
    source: "go/auth/postgres/README.md",
    url: "/docs/go-postgres",
    label: "Go sessions",
    small: "PostgreSQL",
    kicker: "Documentation · Go sessions",
    title: "Shared PostgreSQL sessions — iron",
    description:
      "A pluggable Go session backend over database/sql: the auth_sessions schema, transactional rotation, cleanup, fail-closed errors and the opt-in two-handle integration test.",
  },
  {
    source: "go/PORTING.md",
    url: "/docs/go-porting",
    label: "Go creation",
    small: "How it was made",
    kicker: "Documentation · Go creation record",
    title: "How the Go port was made — iron",
    description:
      "The creation record for the Go auth port: the Rust modules it came from, the mapping, the invariants kept, the deliberate differences and the test strategy.",
  },
  {
    source: "go/BLOG.md",
    url: "/docs/go-blog",
    label: "Go blog",
    small: "The story",
    kicker: "Documentation · Blog",
    title: "Devise without Ruby — iron",
    description:
      "Why the Devise-shaped auth surface was ported to Go, the decisions worth keeping, and what the port refuses to do.",
  },
  {
    source: "LICENSE",
    url: "/docs/license",
    label: "License",
    small: "MIT",
    kicker: "Documentation · License",
    title: "MIT license — iron",
    description: "The MIT license that covers iron and its documentation.",
    plainText: true,
  },
];

// Two pages that share a URL or a source would silently replace each other, so
// refuse to load instead of writing one page twice.
function validate(list) {
  const urls = new Set();
  const sources = new Set();
  for (const page of list) {
    for (const field of [
      "source",
      "url",
      "label",
      "small",
      "kicker",
      "title",
      "description",
    ]) {
      if (!page[field]) {
        throw new Error(`page is missing ${field}: ${JSON.stringify(page)}`);
      }
    }
    if (!/^\/docs\/[a-z0-9-]+$/.test(page.url)) {
      throw new Error(`page url must look like /docs/name: ${page.url}`);
    }
    if (urls.has(page.url)) throw new Error(`duplicate page url: ${page.url}`);
    if (sources.has(page.source)) {
      throw new Error(`duplicate page source: ${page.source}`);
    }
    urls.add(page.url);
    sources.add(page.source);
  }
}

validate(pages);

// The key drives the sidebar and the pager; `out` is the file to write. Both
// follow from the URL, so a page cannot drift from its own address.
export const docs = pages.map((page) => {
  const key = page.url.slice(page.url.lastIndexOf("/") + 1);
  return { ...page, key, out: `${key}.html` };
});

// Every page is crawled, so a page that renders but is unreachable still
// fails the link check.
// Public pages that are not built from a Markdown source.
const staticPaths = [
  "/tasks",
  "/roadmap-2.0",
  "/iron-core/",
  "/design/card-board/",
  "/design/card-board/palette",
];

export const crawlStarts = [...docs.map((doc) => doc.url), ...staticPaths];

// Every public page, in reading order, for search engines. The home page and
// the manual come first, then the static pages.
export const sitemapPaths = [
  "/",
  ...docs.map((doc) => doc.url),
  ...staticPaths,
];

export const sitemap = () =>
  [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
    ...sitemapPaths.map((path) => `  <url><loc>${siteUrl}${path}</loc></url>`),
    "</urlset>",
    "",
  ].join("\n");

export const robots = () =>
  [
    "User-agent: *",
    "Allow: /",
    "",
    `Sitemap: ${siteUrl}/sitemap.xml`,
    "",
  ].join("\n");

// The compact documentation map for coding agents, published at /llms.txt.
// It comes from the same registry as the pages, so a new page is listed here
// without a second edit.
export const llmsTxt = () =>
  [
    "# iron",
    "",
    "> Rails' conventions for Rust web applications on tokio and axum. Version 1.0.0 plus unreleased Iron 2.0 and hot-reload work.",
    "",
    "A compact map of the published iron documentation for coding agents and other tools. Each link names one page and what it covers.",
    "",
    "## Docs",
    "",
    ...docs.map(
      (doc) =>
        `- [${doc.label} — ${doc.small}](${siteUrl}${doc.url}): ${doc.description
          .replace(/\s+/g, " ")
          .trim()}`,
    ),
    "",
    "## Project",
    "",
    `- [Repository](${repoUrl})`,
    `- [Sitemap](${siteUrl}/sitemap.xml)`,
    "",
  ].join("\n");

const bySource = new Map(docs.map((doc) => [doc.source, doc]));

// Documents that stay in the repository. A link to one goes to GitHub,
// because the site has no page for it.
const githubSources = new Set([
  "AGENTS.md",
  "scripts/README.md",
  "TESTING.md",
  "site/DEPLOY.md",
  "AUTH_GOOGLE_SETUP.md",
  "go/GOOGLE_SETUP.md",
  "RELEASE.md",
  "benchmarks/README.md",
  "benchmarks/reload/README.md",
  "I18N.md",
  "LIMITATIONS.md",
  "DOCTRINE_TASKS.md",
  "HOT_RELOAD_ADOPTION.md",
  "SUBDOCTRINE.md",
  "KANBAN.md",
  "CONFORMANCE.md",
  "conformance/orm/README.md",
  "go/conformance/README.md",
  "go/spike/main.go",
  "go/spike/spike_test.go",
  "go/spike/results.json",
  "TRACE.md",
  "AUTH_SCOPES.md",
  "GO-PARITY.md",
  "auth-v2-session-envelope.md",
  "conformance/routes.json",
  "conformance/vectors.json",
]);

// Links that keep the target they shipped with. `AUTH.md` from a go page
// pointed at the README section before the auth manual page existed.
const linkOverrides = [
  { from: "AUTH.md", under: "go", to: "/docs/readme#authentication" },
  {
    from: "site/public/design/card-board/roadmap-1.0.json",
    to: "/design/card-board/roadmap-1.0.json",
  },
  {
    from: "site/public/design/card-board/roadmap-2.0.json",
    to: "/design/card-board/roadmap-2.0.json",
  },
  { from: "site/public/tasks.html", to: "/tasks" },
  { from: "go", to: "/docs/go" },
  {
    from: "agent2agent/BOARD.md",
    to: "https://github.com/Bindles/iron/blob/feat/iron-core-roundtrip/agent2agent/BOARD.md",
  },
  {
    from: "benchmarks/reload/results/soak-8b7d1d1.json",
    to: "/docs/hot-reload",
  },
  {
    from: "benchmarks/reload/results/routes-8b7d1d1.json",
    to: "/docs/reload-routes",
  },
  {
    from: "go/spike/main.go",
    to: "https://github.com/Bindles/iron/blob/feat/iron-core-roundtrip/go/spike/main.go",
  },
  {
    from: "go/spike/spike_test.go",
    to: "https://github.com/Bindles/iron/blob/feat/iron-core-roundtrip/go/spike/spike_test.go",
  },
  {
    from: "go/spike/results.json",
    to: "https://github.com/Bindles/iron/blob/feat/iron-core-roundtrip/go/spike/results.json",
  },
];

// A link whose label is the file path in code ticks names a file, not a page,
// so it is shown as code.
const unlinkedPaths = new Set(["HOT_RELOAD.md", "MARKETING.md"]);

// Resolve `target` as if the link sat in the folder of the page source, and
// stop at the repository root.
const resolveSource = (from, target) => {
  const dir = from.includes("/") ? from.slice(0, from.lastIndexOf("/") + 1) : "";
  const parts = `${dir}${target}`.split("/");
  const out = [];
  for (const part of parts) {
    if (!part || part === ".") continue;
    if (part === "..") {
      out.pop();
      continue;
    }
    out.push(part);
  }
  return out.join("/");
};

const asCode = (text) =>
  text.startsWith("`") && text.endsWith("`") ? text : "`" + text + "`";

const isInSourceTree = (source) =>
  source.startsWith("crates/") || source.startsWith("examples/");

const isAbsolute = (href) => /^(?:[a-z][a-z0-9+.-]*:|\/\/|#|\/)/i.test(href);

// `under` names a page key family: "go" matches "go" and "go-tutorial".
const isUnder = (page, under) =>
  !under || page.key === under || page.key.startsWith(`${under}-`);

// Point every repository-relative Markdown link at its site page. A link to a
// page becomes that page's URL, a link to a repository-only file becomes a
// GitHub URL, and a link into the source tree becomes a code span.
export const rewriteLinks = (markdown, page) =>
  markdown.replace(/\[([^\]]+)\]\(([^()\s]+)\)/g, (match, text, href, offset, whole) => {
    // An image is not a link; leave its source alone.
    if (whole[offset - 1] === "!") return match;

    if (isAbsolute(href)) return match;

    const hashAt = href.indexOf("#");
    const target = hashAt === -1 ? href : href.slice(0, hashAt);
    const anchor = hashAt === -1 ? "" : href.slice(hashAt);
    const path = target.replace(/^\.\//, "");

    if (unlinkedPaths.has(path) && text === "`" + path + "`") return text;

    const source = resolveSource(page.source, path);

    const override = linkOverrides.find(
      (rule) => rule.from === source && isUnder(page, rule.under),
    );
    if (override) return `[${text}](${override.to})`;

    const doc = bySource.get(source);
    if (doc) return `[${text}](${doc.url}${anchor})`;

    if (githubSources.has(source)) {
      return `[${text}](${repoUrl}/blob/${repoBranch}/${source}${anchor})`;
    }

    if (isInSourceTree(source)) return asCode(text);

    return match;
  });
