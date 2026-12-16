// Compare the deployed site with this checkout.
//
//   cd site
//   bun run check:live
//   bun check-live.mjs https://ironrails-vision-rhkd1q-preview.freebuff.site/
//
// `/build.json` names the commit the deploy came from, so a stale deploy is
// visible by name. Every file under `public/` is served unchanged, so its
// bytes must match the live site too.
import { execFileSync } from "node:child_process";
import { readFile, readdir } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { siteUrl } from "./docs-registry.mjs";

const siteDir = fileURLToPath(new URL(".", import.meta.url));
const root = dirname(siteDir);
const localDir = join(siteDir, "public");
const baseArg = process.argv[2] ?? `${siteUrl}/`;
const base = new URL(baseArg);
if (!base.pathname.endsWith("/")) base.pathname += "/";

const listFiles = async (dir, prefix = "") => {
  const files = [];
  const entries = await readdir(dir, { withFileTypes: true });
  entries.sort((left, right) => left.name.localeCompare(right.name));
  for (const entry of entries) {
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) {
      files.push(...(await listFiles(join(dir, entry.name), rel)));
    } else if (rel !== "build.json") {
      files.push(rel);
    }
  }
  return files;
};

// A page is served at its clean URL; an index page at its directory URL.
const urlPathFor = (rel) => {
  if (rel === "index.html") return "";
  if (rel.endsWith("/index.html")) return rel.slice(0, -"index.html".length);
  if (rel.endsWith(".html")) return rel.slice(0, -".html".length);
  return rel;
};

const head = execFileSync("git", ["rev-parse", "HEAD"], {
  cwd: root,
  encoding: "utf8",
}).trim();
const failures = [];

const fetchBytes = async (url) => {
  const response = await fetch(url, {
    redirect: "follow",
    signal: AbortSignal.timeout(20000),
  });
  const bytes =
    response.status === 200
      ? new Uint8Array(await response.arrayBuffer())
      : null;
  return { status: response.status, bytes };
};

const stampUrl = new URL("build.json", base);
let stamp;
try {
  const response = await fetch(stampUrl, {
    redirect: "follow",
    signal: AbortSignal.timeout(20000),
  });
  if (response.status !== 200) {
    console.error(`check-live: ${stampUrl} returned ${response.status}`);
    console.error("check-live: deploy with `bun run stamp` first");
    process.exit(1);
  }
  stamp = await response.json();
} catch (error) {
  console.error(`check-live: cannot read ${stampUrl}: ${error.message}`);
  console.error("check-live: deploy with `bun run stamp` first");
  process.exit(1);
}

const commitOk = stamp.commit === head;
console.log(
  `${commitOk ? "ok  " : "FAIL"} commit  live ${String(stamp.commit).slice(0, 12)} · HEAD ${head.slice(0, 12)}`,
);
if (!commitOk) failures.push("commit");

for (const localPath of await listFiles(localDir)) {
  const url = new URL(urlPathFor(localPath), base);
  const local = new Uint8Array(await readFile(join(localDir, localPath)));

  try {
    const live = await fetchBytes(url);
    if (live.status !== 200) {
      console.log(`FAIL ${localPath}  ${url} returned ${live.status}`);
      failures.push(localPath);
      continue;
    }
    const same =
      Buffer.compare(Buffer.from(local), Buffer.from(live.bytes)) === 0;
    console.log(`${same ? "ok  " : "FAIL"} ${localPath}  ${url}`);
    if (!same) failures.push(localPath);
  } catch (error) {
    console.log(`FAIL ${localPath}  ${url}: ${error.message}`);
    failures.push(localPath);
  }
}

if (failures.length > 0) {
  console.error(
    `check-live: ${failures.length} mismatch(es); deploy again and re-run`,
  );
  process.exit(1);
}
console.log(`check-live: ${base.href} matches ${head.slice(0, 12)}`);
