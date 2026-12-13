// Fail when the standalone UP version and either guide disagree.
import { readFileSync } from "node:fs";

const version = JSON.parse(readFileSync("up/package.json", "utf8")).version;
const minor = version.split(".").slice(0, 2).join(".");
const checks = [
  ["tools/iron-core/UP.md", `UP Lang ${minor}`],
  ["up/README.md", `UP ${minor}`],
];

for (const [file, expected] of checks) {
  if (!readFileSync(file, "utf8").includes(expected)) {
    console.error(`${file} does not name ${expected}`);
    process.exit(1);
  }
}

console.log(`UP Lang ${version} in both copies`);
