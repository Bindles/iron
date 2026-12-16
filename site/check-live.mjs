// Compare the deployed site with this checkout.
//
//   cd site
//   bun run check:live
//   bun check-live.mjs https://ironrails-vision-rhkd1q-preview.freebuff.site/
//
// `/build.json` names the commit the deploy came from, so a stale deploy is
// visible by name. The page bytes must match too: the site deploys the files
// in `public/` unchanged.
import { execFileSync } from "node:child_process";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { docs } from "./docs-registry.mjs";

const siteDir = fileURLToPath(new URL(".", import.meta.url));
const root = dirname(siteDir);
const localDir = join(siteDir, "public");
const baseArg = process.argv[2] ?? "https://iron.freebuff.site/";
const base = new URL(baseArg);
if (!base.pathname.endsWith("/")) base.pathname += "/";

// Local file, then the URL path the site serves it from.
const pages = [
  ["index.html", ""],
  ...docs.map((doc) => [`docs/${doc.out}`, doc.url]),
  ["iron-core/index.html", "iron-core/"],
  ["robots.txt", "robots.txt"],
  ["sitemap.xml", "sitemap.xml"],
];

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

for (const [localPath, urlPath] of pages) {
  const url = new URL(urlPath, base);
  let local;
  try {
    local = new Uint8Array(await readFile(join(localDir, localPath)));
  } catch {
    console.log(`skip ${localPath}  not in this checkout`);
    continue;
  }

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
