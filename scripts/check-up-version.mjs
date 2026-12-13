// Fail when the standalone UP version and the Iron Core guide disagree.
import { readFileSync } from "node:fs";

const version = JSON.parse(readFileSync("up/package.json", "utf8")).version;
const guide = readFileSync("tools/iron-core/UP.md", "utf8");
const minor = version.split(".").slice(0, 2).join(".");

if (!guide.includes(`UP Lang ${minor}`)) {
  console.error(`tools/iron-core/UP.md does not name UP Lang ${minor}`);
  process.exit(1);
}

console.log(`UP Lang ${version} in both copies`);
