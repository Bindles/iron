#!/usr/bin/env node
// Score iron's ORM against ActiveRecord using the matrix in
// conformance/orm/scorecard.json and the two benchmark reports.
//
//   node scripts/orm-score.mjs              human-readable score
//   node scripts/orm-score.mjs --json       machine-readable score
//   node scripts/orm-score.mjs --check      exit 1 below the 110 target
//
// Capability is a weighted share of Rails 8.1 features, with partial credit
// for an equivalent shape. Performance is the weighted geometric mean of
// iron/rails throughput on the same SQLite schema and workloads. The total is
// CAPABILITY_WEIGHT * capability + PERFORMANCE_WEIGHT * performance.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = new Set(process.argv.slice(2));
const scorecardPath = path.join(root, "conformance/orm/scorecard.json");
const scorecard = JSON.parse(fs.readFileSync(scorecardPath, "utf8"));
const rails = readReport(scorecard.rails_bench);
const iron = readReport(scorecard.iron_bench);

function readReport(relative) {
  const file = path.isAbsolute(relative) ? relative : path.join(root, relative);
  return JSON.parse(fs.readFileSync(file, "utf8"));
}

function fail(message) {
  console.error(`orm-score: ${message}`);
  process.exit(1);
}

function escapeRegExp(text) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

// ----- capability -------------------------------------------------------

let railsPoints = 0;
let ironPoints = 0;
let fullItems = 0;
let partialItems = 0;
let missingItems = 0;
const missing = [];
const categories = [];
const sourceCache = new Map();

function ormSource() {
  if (sourceCache.has("all")) return sourceCache.get("all");
  const text = [];
  const walk = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.name.endsWith(".rs")) text.push(fs.readFileSync(full, "utf8"));
    }
  };
  walk(path.join(root, "crates/iron/src/orm"));
  const joined = text.join("\n");
  sourceCache.set("all", joined);
  return joined;
}

for (const category of scorecard.categories) {
  let categoryRails = 0;
  let categoryIron = 0;
  for (const item of category.items) {
    const weight = Number(item.weight);
    if (!Number.isFinite(weight) || weight <= 0) {
      fail(`${category.name}/${item.id} has no positive weight`);
    }
    const railsValue = item.rails === undefined ? 1 : Number(item.rails);
    const ironValue = item.iron === undefined ? 0 : Number(item.iron);
    if (ironValue > railsValue) {
      fail(`${category.name}/${item.id} claims more than Rails`);
    }
    categoryRails += weight * railsValue;
    categoryIron += weight * ironValue;
    if (ironValue >= railsValue) fullItems += 1;
    else if (ironValue > 0) partialItems += 1;
    else missingItems += 1;
    if (ironValue < railsValue) {
      missing.push({
        category: category.name,
        id: item.id,
        points: weight * (railsValue - ironValue),
        why: item.why || "not implemented",
      });
    }
    if (ironValue > 0) {
      if (!item.evidence) {
        fail(`${category.name}/${item.id} is supported but has no evidence`);
      }
      const evidence = item.evidence;
      if (evidence.endsWith(".rs")) {
        const file = path.join(root, evidence);
        if (!fs.existsSync(file)) {
          fail(`${category.name}/${item.id}: evidence file is missing: ${evidence}`);
        }
      } else {
        const pattern = new RegExp(`\\bfn\\s+${escapeRegExp(evidence)}\\b`);
        if (!pattern.test(ormSource())) {
          fail(`${category.name}/${item.id}: evidence test is missing: ${evidence}`);
        }
      }
    }
  }
  categories.push({
    name: category.name,
    rails: categoryRails,
    iron: categoryIron,
    score: categoryRails === 0 ? 100 : (100 * categoryIron) / categoryRails,
  });
  railsPoints += categoryRails;
  ironPoints += categoryIron;
}

const capability = railsPoints === 0 ? 0 : (100 * ironPoints) / railsPoints;
const items = {
  full: fullItems,
  partial: partialItems,
  missing: missingItems,
  total: fullItems + partialItems + missingItems,
};

// ----- performance ------------------------------------------------------

const scenarioRows = [];
let weightedLog = 0;
let totalWeight = 0;
for (const [name, weight] of Object.entries(scorecard.performance.weights)) {
  const railsScenario = rails.scenarios?.[name];
  const ironScenario = iron.scenarios?.[name];
  if (!railsScenario) fail(`rails.json has no scenario "${name}"`);
  if (!ironScenario) fail(`iron.json has no scenario "${name}"`);
  if (!(railsScenario.seconds > 0) || !(ironScenario.seconds > 0)) {
    fail(`scenario "${name}" has a non-positive time`);
  }
  const railsOps = railsScenario.ops / railsScenario.seconds;
  const ironOps = ironScenario.ops / ironScenario.seconds;
  const ratio = ironOps / railsOps;
  scenarioRows.push({
    name,
    weight,
    railsOps,
    ironOps,
    ratio,
    railsOpsCount: railsScenario.ops,
    ironOpsCount: ironScenario.ops,
  });
  weightedLog += Number(weight) * Math.log(ratio);
  totalWeight += Number(weight);
}
if (totalWeight === 0) fail("scorecard has no performance weights");
const performance = 100 * Math.exp(weightedLog / totalWeight);

const capWeight = Number(scorecard.weights.capability);
const perfWeight = Number(scorecard.weights.performance);
if (Math.abs(capWeight + perfWeight - 1) > 1e-9) {
  fail("capability and performance weights must sum to 1");
}
const total = capWeight * capability + perfWeight * performance;
const target = Number(scorecard.targets.surpassed);
const capabilityTarget = Number(scorecard.targets.capability_parity ?? 80);
const capabilityPassed = capability >= capabilityTarget;
const passed = total >= target && capabilityPassed;

const result = {
  capability: round(capability),
  performance: round(performance),
  total: round(total),
  target,
  capability_target: capabilityTarget,
  capability_passed: capabilityPassed,
  passed,
  weights: { capability: capWeight, performance: perfWeight },
  points: { iron: round(ironPoints), rails: round(railsPoints) },
  items,
  categories: categories.map((category) => ({
    name: category.name,
    score: round(category.score),
    iron: round(category.iron),
    rails: round(category.rails),
  })),
  scenarios: scenarioRows.map((row) => ({
    name: row.name,
    weight: row.weight,
    ratio: round(row.ratio),
    rails_ops_per_second: Math.round(row.railsOps),
    iron_ops_per_second: Math.round(row.ironOps),
  })),
  missing,
  runtime: {
    ruby: rails.runtime,
    activerecord: rails.activerecord,
    sqlite3: rails.sqlite3,
    iron: iron.runtime,
    platform: iron.platform,
  },
};

function round(value) {
  return Math.round(value * 10) / 10;
}

if (args.has("--json")) {
  console.log(JSON.stringify(result, null, 2));
} else {
  console.log("ORM scorecard: iron vs ActiveRecord " + scorecard.rails_version);
  console.log("");
  for (const category of result.categories) {
    console.log(
      `  ${category.name.padEnd(32)} ${category.score.toFixed(1).padStart(6)}  (${category.iron}/${category.rails})`,
    );
  }
  console.log("");
  console.log(
    `  capability                     ${result.capability.toFixed(1).padStart(6)} / 100  (target ${capabilityTarget.toFixed(1)})`,
  );
  console.log(
    `  matrix items                   ${items.full} full, ${items.partial} partial, ${items.missing} missing (${items.total})`,
  );
  console.log(`  performance (geometric mean)   ${result.performance.toFixed(1).padStart(6)} / 100`);
  console.log(
    `  total (${capWeight * 100}% / ${perfWeight * 100}%)              ${result.total.toFixed(1).padStart(6)} / 100`,
  );
  console.log("");
  console.log("  scenario              ratio   rails ops/s   iron ops/s");
  for (const scenario of result.scenarios.toSorted((a, b) => a.ratio - b.ratio)) {
    const ratio = `${scenario.ratio.toFixed(2)}x`.padStart(7);
    console.log(
      `  ${scenario.name.padEnd(20)} ${ratio} ${String(scenario.rails_ops_per_second).padStart(12)} ${String(scenario.iron_ops_per_second).padStart(12)}`,
    );
  }
  console.log("");
  if (missing.length > 0) {
    console.log(`  Not implemented (${round(missing.reduce((sum, item) => sum + item.points, 0))} points):`);
    for (const item of missing) {
      console.log(`    - ${item.category}/${item.id}: ${item.why}`);
    }
    console.log("");
  }
  const verdict = !capabilityPassed
    ? `CAPABILITY BELOW the ${capabilityTarget}% parity target`
    : passed
      ? `SURPASSED ActiveRecord by ${(total - 100).toFixed(1)}% (target ${target})`
      : total >= 100
        ? `ON PAR, but below the +${target - 100}% target`
        : `BEHIND ActiveRecord by ${(100 - total).toFixed(1)}%`;
  console.log(`  ${verdict}`);
}

if (args.has("--check") && !passed) {
  if (!capabilityPassed) {
    console.error(
      `orm-score: capability ${round(capability)} is below the ${capabilityTarget}% parity target`,
    );
  }
  process.exit(1);
}
