// Write the deploy stamp, or check it against HEAD.
//
//   cd site
//   bun run stamp              # after a clean commit, before a deploy
//   bun stamp-build.mjs --check
//
// `/build.json` is served from the site, so a live page can name the commit it
// came from. The file is generated per deploy and is ignored by git.
import { execFileSync } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const siteDir = fileURLToPath(new URL(".", import.meta.url));
const root = dirname(siteDir);
const outFile = join(siteDir, "public/build.json");
const args = new Set(process.argv.slice(2));
const check = args.has("--check");
const allowDirty = args.has("--allow-dirty");

const git = (...command) =>
  execFileSync("git", command, { cwd: root, encoding: "utf8" }).trim();

const commit = git("rev-parse", "HEAD");
const dirty = git("status", "--porcelain") !== "";

if (check) {
  let stamp;
  try {
    stamp = JSON.parse(await readFile(outFile, "utf8"));
  } catch (error) {
    console.error(`build stamp: cannot read ${outFile}: ${error.message}`);
    console.error("build stamp: run `bun run stamp` after a clean commit");
    process.exit(1);
  }
  if (stamp.commit !== commit) {
    console.error(`build stamp: ${outFile} names ${stamp.commit ?? "no commit"}`);
    console.error(`build stamp: HEAD is ${commit}; run \`bun run stamp\` again`);
    process.exit(1);
  }
  console.log(`build stamp: ${commit.slice(0, 12)} matches HEAD`);
  process.exit(0);
}

if (dirty && !allowDirty) {
  console.error(
    "build stamp: the working tree is dirty; commit first or pass --allow-dirty",
  );
  process.exit(1);
}

const stamp = { commit, built_at: new Date().toISOString(), dirty };
await writeFile(outFile, `${JSON.stringify(stamp, null, 2)}\n`);
console.log(
  `build stamp: ${commit.slice(0, 12)}${dirty ? " (dirty)" : ""} -> ${outFile}`,
);
