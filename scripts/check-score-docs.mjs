#!/usr/bin/env bun
// Keep the published score equal to the scorecard's own result.
//
//   bun scripts/check-score-docs.mjs
//
// It runs the scorer once and requires the current capability, performance and
// total in the documents that quote them. A scorecard edit that forgets a
// document fails here, so the README and the site cannot claim an old number.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));

const score = Bun.spawnSync({
  cmd: ["bun", "scripts/orm-score.mjs", "--json"],
  cwd: root,
  stdout: "pipe",
  stderr: "pipe",
});

if (score.exitCode !== 0) {
  const detail = String(score.stderr).trim() || String(score.stdout).trim();
  console.error(`check-score-docs: orm-score failed (exit ${score.exitCode})`);
  if (detail) console.error(detail);
  process.exit(1);
}

let result;
try {
  result = JSON.parse(String(score.stdout));
} catch (error) {
  console.error(`check-score-docs: orm-score --json did not print JSON: ${error.message}`);
  process.exit(1);
}

const numbers = {
  capability: Number(result.capability).toFixed(1),
  performance: Number(result.performance).toFixed(1),
  total: Number(result.total).toFixed(1),
};

const documents = [
  { file: "ORM_SCORECARD.md", values: ["capability", "performance", "total"] },
  { file: "ORM_NEXT.md", values: ["capability", "total"] },
  { file: "conformance/orm/README.md", values: ["capability", "performance", "total"] },
];

// A number is present when it is not part of a longer number: `168.4` matches
// `168.4 / 100` and `168.4%`, but not `1168.4`.
const hasNumber = (text, value) =>
  new RegExp(`(^|[^0-9.])${value.replace(".", "\\.")}([^0-9]|$)`).test(text);

let missing = 0;
for (const document of documents) {
  let text;
  try {
    text = readFileSync(join(root, document.file), "utf8");
  } catch (error) {
    console.error(`check-score-docs: cannot read ${document.file}: ${error.message}`);
    missing += document.values.length;
    continue;
  }
  for (const name of document.values) {
    const value = numbers[name];
    if (!hasNumber(text, value)) {
      console.error(`${document.file}: missing ${name} ${value}`);
      missing += 1;
    }
  }
}

if (missing > 0) {
  console.error(
    `check-score-docs: ${missing} score value(s) are stale; ` +
      `the scorecard says capability ${numbers.capability}, performance ${numbers.performance}, total ${numbers.total}.`,
  );
  process.exit(1);
}

console.log(
  `check-score-docs: capability ${numbers.capability}, performance ${numbers.performance}, total ${numbers.total} in every document.`,
);
