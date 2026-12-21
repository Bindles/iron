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
//
// The page list, the sidebar order and the Markdown link rewrites live in
// docs-registry.mjs; this file only renders the pages.
import { marked } from "marked";
import { gfmHeadingId, getHeadingList } from "marked-gfm-heading-id";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  docs,
  llmsTxt,
  robots,
  rewriteLinks,
  siteUrl,
  sitemap,
} from "./docs-registry.mjs";

const siteDir = fileURLToPath(new URL(".", import.meta.url));
const root = dirname(siteDir);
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
    <p class="foot-meta">MIT · v1.0.0 · 2026</p>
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

// Lint the Markdown sources before rendering: code fences must balance, and
// prose outside code must not carry literal escapes such as a backslash-n or
// backslash-quote left by a string tool. A failure stops docs and check:docs.
const lintMarkdown = (source, name) => {
  const problems = [];
  const lines = source.replaceAll("\r\n", "\n").split("\n");
  let inFence = false;
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index];
    if (/^\s*```/.test(line)) {
      inFence = !inFence;
      continue;
    }
    if (inFence) continue;
    // Inline code may show escapes on purpose; prose may not.
    const prose = line.replace(/`[^`]*`/g, "");
    if (/\\[n"]/.test(prose)) {
      problems.push(
        `${name}:${index + 1}: literal escape in prose: ${line.trim().slice(0, 100)}`,
      );
    }
  }
  if (inFence) problems.push(`${name}: a code fence is not closed`);
  return problems;
};

const sources = new Map();
let sourceProblems = 0;
for (const page of docs) {
  const source = await readFile(join(root, page.source), "utf8");
  sources.set(page.key, source);
  if (page.plainText) continue;
  for (const problem of lintMarkdown(source, page.source)) {
    console.error(problem);
    sourceProblems += 1;
  }
}
if (sourceProblems > 0) {
  console.error(
    `\n${sourceProblems} documentation source problem(s); fix the Markdown before rendering.`,
  );
  process.exit(1);
}

let stale = 0;

for (const page of docs) {
  const source = sources.get(page.key);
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

// robots.txt, sitemap.xml and llms.txt come from the same registry, so a new
// page is listed for search engines and agents without a second edit.
for (const [name, output] of [
  ["robots.txt", robots()],
  ["sitemap.xml", sitemap()],
  ["llms.txt", llmsTxt()],
]) {
  const outputPath = join(siteDir, "public", name);
  if (check) {
    const existing = await readFile(outputPath, "utf8").catch(() => null);
    if (existing !== output) {
      console.error(`stale: site/public/${name}`);
      stale += 1;
    }
  } else {
    await writeFile(outputPath, output, "utf8");
    console.log(`wrote public/${name} (${output.length} bytes)`);
  }
}

if (check) {
  if (stale > 0) {
    console.error(`\n${stale} generated file(s) are stale; run bun run docs.`);
    process.exit(1);
  }
  console.log("documentation pages, sitemap and llms.txt are current");
}
