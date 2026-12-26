#!/usr/bin/env bun
// Reload budget gate for benchmarks/reload/measure.mjs results.
//
// The budget is the reload bar in PERFORMANCE_BUDGET.md, shared with the
// harness through budgets.mjs. A recorded result passes only when:
//   - it is a clean-tree run of examples/reference with schema 1;
//   - its recorded budgets equal the documented budgets;
//   - every reported median, min and max equals the value computed from the
//     raw trial rows (numbers come from a run, never estimated);
//   - the old-generation-serves and failed-build-keeps-old checks passed;
//   - the median of every budgeted stage is at or below its budget.
//
// Usage:
//   bun benchmarks/reload/gate.mjs --result benchmarks/reload/results/<commit>.json
//   bun benchmarks/reload/gate.mjs --run --playwright-dir DIR [--out FILE]
//   bun benchmarks/reload/gate.mjs --result FILE --json gate-report.json
//
// `--run` executes measure.mjs with the benchmark flags (--trials,
// --skip-prebuild, --skip-checks, --skip-paint, --no-warmup, --timeout-ms) and
// gates the fresh result. A skipped paint or skipped check fails the gate.
//
// Exit codes: 0 pass, 1 over budget or invalid result, 2 usage/I/O error.

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
  BUDGETS,
  BUDGETED_STAGES,
  STAGE_DOC_ROWS,
  STAGE_LABELS,
} from "./budgets.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(__dirname, "..", "..");
const budgetDocPath = join(repoRoot, "PERFORMANCE_BUDGET.md");
const measurePath = join(__dirname, "measure.mjs");
const resultsDir = join(__dirname, "results");

function usage() {
  console.log(`iron reload budget gate

usage: bun benchmarks/reload/gate.mjs [options]

options:
  --result FILE           check a recorded result JSON (repeatable)
  --latest                check the newest recorded results/<commit>.json
  --run                   run measure.mjs live, then check its result
  --json PATH             write the gate report as JSON
  --allow-dirty           accept a result recorded from a dirty tree
  --playwright-dir DIR    with --run: directory holding node_modules/playwright
  --out FILE              with --run: write the raw result JSON to FILE
  --trials N              with --run: measured reload trials (default 7)
  --skip-prebuild         with --run: reuse target/debug
  --skip-checks           with --run: skip safety checks (the gate then fails)
  --skip-paint            with --run: skip Chromium (the gate then fails)
  --no-warmup             with --run: skip the warmup reload
  --timeout-ms N          with --run: timeout per build/reload step
  -h, --help              show this text`);
}

function parseArgs(argv) {
  const options = {
    results: [],
    latest: false,
    run: false,
    json: null,
    allowDirty: false,
    measureArgs: [],
  };
  const value = (flag, index) => {
    if (index + 1 >= argv.length) throw new Error(`${flag} needs a value`);
    return argv[index + 1];
  };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    switch (flag) {
      case "-h":
      case "--help":
        usage();
        process.exit(0);
        break;
      case "--result":
        options.results.push(resolve(value(flag, i)));
        i += 1;
        break;
      case "--latest":
        options.latest = true;
        break;
      case "--run":
        options.run = true;
        break;
      case "--json":
        options.json = resolve(value(flag, i));
        i += 1;
        break;
      case "--allow-dirty":
        options.allowDirty = true;
        break;
      case "--playwright-dir":
      case "--out":
      case "--trials":
      case "--timeout-ms":
        options.measureArgs.push(flag, value(flag, i));
        i += 1;
        break;
      case "--skip-prebuild":
      case "--skip-checks":
      case "--skip-paint":
      case "--no-warmup":
        options.measureArgs.push(flag);
        break;
      default:
        throw new Error(`unknown option: ${flag}`);
    }
  }
  if (!options.run && options.results.length === 0 && !options.latest) {
    throw new Error("give --result FILE, --latest or --run");
  }
  return options;
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  if (sorted.length === 0) return null;
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1
    ? sorted[middle]
    : (sorted[middle - 1] + sorted[middle]) / 2;
}

function round1(value) {
  return Math.round(value * 10) / 10;
}

/// Budgets read from the reload rows of PERFORMANCE_BUDGET.md.
export function documentedBudgets(markdown) {
  const lines = markdown.split(/\r?\n/);
  const budgets = {};
  const missing = [];
  for (const [stage, label] of Object.entries(STAGE_DOC_ROWS)) {
    const prefix = `| ${label} |`;
    const row = lines.find((line) => line.startsWith(prefix));
    const cell = row?.split("|")[3]?.trim() ?? "";
    const match = /^(\d+(?:\.\d+)?)\s*ms$/.exec(cell);
    if (!match) {
      missing.push(`${label} (${stage})`);
      continue;
    }
    budgets[stage] = Number(match[1]);
  }
  // The reload bar section carries the total: | **Total** | **270 ms** | ...
  const totalPattern = /^\|\s*\*\*Total\*\*\s*\|\s*\*\*(\d+(?:\.\d+)?)\s*ms\*\*\s*\|/;
  const barStart = lines.findIndex((line) => line.startsWith("## Reload bar"));
  const barEnd =
    barStart < 0
      ? -1
      : lines.findIndex((line, index) => index > barStart && line.startsWith("## "));
  const barLines =
    barStart < 0 ? [] : lines.slice(barStart + 1, barEnd < 0 ? undefined : barEnd);
  const totalRow = barLines.find((line) => totalPattern.test(line));
  const totalMatch = totalRow ? totalPattern.exec(totalRow) : null;
  if (totalMatch) {
    budgets.total_ms = Number(totalMatch[1]);
  } else {
    missing.push("Total (total_ms)");
  }
  return { budgets, missing };
}

/// Check the documented budget, the shared table and the recorded budgets agree.
function checkBudgets(markdown) {
  const failures = [];
  const documented = documentedBudgets(markdown);
  for (const stage of BUDGETED_STAGES) {
    if (documented.budgets[stage] === undefined) {
      failures.push({
        code: "invalid",
        message: `PERFORMANCE_BUDGET.md has no reload budget row for ${stage}`,
      });
    } else if (documented.budgets[stage] !== BUDGETS[stage]) {
      failures.push({
        code: "invalid",
        message: `PERFORMANCE_BUDGET.md lists ${stage}=${documented.budgets[stage]} ms but budgets.mjs has ${BUDGETS[stage]} ms`,
      });
    }
  }
  return { budgets: documented.budgets, failures };
}

function checkStage(result, stage, failures) {
  const measurement = result.measurements?.[stage];
  if (!measurement || typeof measurement !== "object") {
    failures.push({ code: "invalid", message: `measurements.${stage} is missing` });
    return null;
  }
  if (measurement.median_ms === null || measurement.median_ms === undefined) {
    failures.push({ code: "invalid", message: `${stage} has no median (was it skipped?)` });
    return null;
  }
  const trials = Array.isArray(result.trials) ? result.trials : [];
  const recorded = measurement.trials_ms;
  if (!Array.isArray(recorded) || recorded.length !== trials.length || trials.length === 0) {
    failures.push({
      code: "invalid",
      message: `${stage} records ${Array.isArray(recorded) ? recorded.length : 0} trials_ms for ${trials.length} trials`,
    });
    return null;
  }
  const raw = [];
  let complete = true;
  for (let index = 0; index < trials.length; index += 1) {
    const value = trials[index]?.[stage];
    if (typeof value !== "number" || !Number.isFinite(value)) {
      failures.push({
        code: "invalid",
        message: `trials[${index}].${stage} is missing or not a number`,
      });
      complete = false;
      continue;
    }
    raw.push(value);
    const recordedValue = recorded[index];
    if (typeof recordedValue !== "number" || !Number.isFinite(recordedValue)) {
      failures.push({
        code: "invalid",
        message: `${stage} trials_ms[${index}] is missing or not a number`,
      });
      complete = false;
      continue;
    }
    if (Math.abs(recordedValue - round1(value)) > 0.051) {
      failures.push({
        code: "invalid",
        message: `${stage} trials_ms[${index}]=${recordedValue} does not match trials[${index}].${stage}=${value}`,
      });
      complete = false;
    }
  }
  if (!complete) return null;
  const expected = {
    median_ms: round1(median(raw)),
    min_ms: round1(Math.min(...raw)),
    max_ms: round1(Math.max(...raw)),
  };
  for (const key of ["median_ms", "min_ms", "max_ms"]) {
    if (
      typeof measurement[key] !== "number" ||
      Math.abs(measurement[key] - expected[key]) > 0.051
    ) {
      failures.push({
        code: "invalid",
        message: `${stage} ${key}=${measurement[key]} does not match ${expected[key]} computed from the raw trials`,
      });
    }
  }
  const budget = BUDGETS[stage];
  const within = measurement.median_ms <= budget;
  if (measurement.within_budget !== within) {
    failures.push({
      code: "invalid",
      message: `${stage} within_budget=${measurement.within_budget} does not match median ${measurement.median_ms} <= ${budget}`,
    });
  }
  if (measurement.budget_ms !== budget) {
    failures.push({
      code: "invalid",
      message: `${stage} budget_ms=${measurement.budget_ms} does not match the ${budget} ms budget`,
    });
  }
  if (!within) {
    failures.push({
      code: "over_budget",
      message: `${stage} ${measurement.median_ms.toFixed(1)} ms > ${budget} ms`,
    });
  }
  return {
    stage,
    label: STAGE_LABELS[stage],
    median_ms: measurement.median_ms,
    budget_ms: budget,
    ok: within,
  };
}

/// Validate one recorded result against the docs and the budget.
export function validateResult(
  result,
  { markdown, allowDirty = false, requireChecks = true, docCheck = null } = {},
) {
  const failures = [];
  const rows = [];
  if (!result || typeof result !== "object") {
    return { ok: false, failures: [{ code: "invalid", message: "result is not a JSON object" }], rows };
  }
  if (result.schema !== 1) {
    failures.push({
      code: "invalid",
      message: `unsupported result schema ${JSON.stringify(result.schema)} (expected 1)`,
    });
  }
  if (result.app !== "examples/reference") {
    failures.push({
      code: "invalid",
      message: `result app is ${JSON.stringify(result.app)}, expected "examples/reference"`,
    });
  }
  if (result.dirty !== false && !allowDirty) {
    failures.push({
      code: "invalid",
      message: "result was recorded from a dirty tree",
    });
  }
  const resolvedDocCheck = docCheck ?? checkBudgets(markdown);
  failures.push(...resolvedDocCheck.failures);
  if (result.budgets_ms && typeof result.budgets_ms === "object") {
    for (const stage of BUDGETED_STAGES) {
      if (result.budgets_ms[stage] !== BUDGETS[stage]) {
        failures.push({
          code: "invalid",
          message: `recorded budgets_ms.${stage}=${JSON.stringify(result.budgets_ms[stage])} does not match the documented ${BUDGETS[stage]} ms`,
        });
      }
    }
  } else {
    failures.push({ code: "invalid", message: "result has no budgets_ms object" });
  }
  if (!Array.isArray(result.trials) || result.trials.length === 0) {
    failures.push({ code: "invalid", message: "result has no trials" });
  }
  if (!result.measurements || typeof result.measurements !== "object") {
    failures.push({ code: "invalid", message: "result has no measurements" });
  }
  for (const stage of BUDGETED_STAGES) {
    const row = checkStage(result, stage, failures);
    if (row) rows.push(row);
  }
  // The total is the sum of the four stage trials (paint counts as 0 when it
  // was skipped). Allow 0.26 ms for the one-decimal rounding of four parts.
  if (Array.isArray(result.trials)) {
    for (let index = 0; index < result.trials.length; index += 1) {
      const trial = result.trials[index];
      if (!trial || typeof trial !== "object") continue;
      if (typeof trial.total_ms !== "number" || !Number.isFinite(trial.total_ms)) {
        failures.push({
          code: "invalid",
          message: `trials[${index}].total_ms is missing or not a number`,
        });
        continue;
      }
      const parts = ["detect_ms", "rebuild_ms", "swap_warm_first_request_ms"];
      const partsValid = parts.every(
        (stage) => typeof trial[stage] === "number" && Number.isFinite(trial[stage]),
      );
      const paintValid =
        trial.paint_ms === null ||
        (typeof trial.paint_ms === "number" && Number.isFinite(trial.paint_ms));
      if (!partsValid || !paintValid) continue;
      const expectedTotal = round1(
        parts.reduce((sum, stage) => sum + trial[stage], 0) + (trial.paint_ms ?? 0),
      );
      if (Math.abs(trial.total_ms - expectedTotal) > 0.26) {
        failures.push({
          code: "invalid",
          message: `trials[${index}].total_ms=${trial.total_ms} does not match the stage sum ${expectedTotal}`,
        });
      }
    }
  }
  if (result.checks && typeof result.checks === "object") {
    for (const check of ["old_generation_serves", "failed_build_keeps_old"]) {
      if (result.checks[check]?.passed !== true) {
        failures.push({
          code: "invalid",
          message: `safety check ${check} did not pass`,
        });
      }
    }
  } else if (requireChecks) {
    failures.push({
      code: "invalid",
      message: "result has no safety checks (recorded with --skip-checks?)",
    });
  }
  return { ok: failures.length === 0, failures, rows };
}

function runBenchmark(measureArgs) {
  const args = [measurePath, ...measureArgs];
  const result = spawnSync(process.execPath, args, {
    cwd: repoRoot,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    // Stream the harness progress to stderr while keeping stdout for JSON.
    stdio: ["ignore", "pipe", "inherit"],
    windowsHide: true,
  });
  if (result.error) throw new Error(`could not run measure.mjs: ${result.error.message}`);
  if (result.status !== 0) {
    throw new Error(`measure.mjs exited with status ${result.status}`);
  }
  try {
    return JSON.parse(result.stdout);
  } catch (error) {
    throw new Error(`measure.mjs stdout is not a JSON result: ${error.message}`);
  }
}

function printReport(report, source) {
  console.log("reload budget gate");
  console.log(
    `budget from PERFORMANCE_BUDGET.md: ${BUDGETED_STAGES.map(
      (stage) => `${stage} ${BUDGETS[stage]} ms`,
    ).join(", ")}`,
  );
  for (const entry of report.results) {
    console.log("");
    const commit = entry.commit ? entry.commit.slice(0, 12) : "unknown";
    console.log(`${entry.source}: commit ${commit}; ${entry.trials} trials; clean tree: ${entry.dirty === false}`);
    console.log(`  ${"stage".padEnd(26)} ${"median".padStart(10)} ${"budget".padStart(10)}  result`);
    for (const row of entry.rows) {
      console.log(
        `  ${row.label.padEnd(26)} ${`${row.median_ms.toFixed(1)} ms`.padStart(10)} ${`${row.budget_ms} ms`.padStart(10)}  ${row.ok ? "ok" : "OVER"}`,
      );
    }
    if (entry.checks) console.log(`  safety checks: ${entry.checks}`);
    for (const failure of entry.failures.filter((item) => item.code === "invalid")) {
      console.log(`  invalid: ${failure.message}`);
    }
  }
  console.log("");
  if (report.ok) {
    console.log("reload budget passed");
  } else {
    const over = report.results.flatMap((entry) =>
      entry.failures.filter((item) => item.code === "over_budget").map((item) => item.message),
    );
    const invalid = report.results.flatMap((entry) =>
      entry.failures.filter((item) => item.code === "invalid").map((item) => item.message),
    );
    const reasons = [...new Set([...invalid, ...over])];
    console.log(`reload budget FAILED: ${reasons.join("; ")}`);
  }
  if (source) console.log(`gate report written to ${source}`);
}

function latestResultPath() {
  if (!existsSync(resultsDir)) return null;
  let best = null;
  for (const name of readdirSync(resultsDir)) {
    if (!/^[0-9a-f]{7,40}\.json$/.test(name)) continue;
    const path = join(resultsDir, name);
    let measured = "";
    try {
      measured = JSON.parse(readFileSync(path, "utf8")).measured_at ?? "";
    } catch {
      continue;
    }
    if (!best || measured > best.measured) best = { path, measured };
  }
  return best?.path ?? null;
}

function checkOne(source, result, markdown, allowDirty, docCheck) {
  const check = validateResult(result, { markdown, allowDirty, docCheck });
  return {
    source,
    commit: result?.commit ?? null,
    dirty: result?.dirty ?? null,
    trials: Array.isArray(result?.trials) ? result.trials.length : 0,
    rows: check.rows,
    failures: check.failures,
    checks: result?.checks
      ? `old generation serves ${result.checks.old_generation_serves?.passed === true ? "ok" : "FAIL"}; failed build keeps old ${result.checks.failed_build_keeps_old?.passed === true ? "ok" : "FAIL"}`
      : null,
    ok: check.ok,
  };
}

function main(argv) {
  const options = parseArgs(argv);
  if (!existsSync(budgetDocPath)) {
    throw new Error(`missing ${budgetDocPath}`);
  }
  const markdown = readFileSync(budgetDocPath, "utf8");
  const docCheck = checkBudgets(markdown);
  const entries = [];
  if (options.latest) {
    const latest = latestResultPath();
    if (!latest) throw new Error(`no recorded results found under ${resultsDir}`);
    const result = JSON.parse(readFileSync(latest, "utf8"));
    entries.push(checkOne(latest, result, markdown, options.allowDirty, docCheck));
  }
  for (const path of options.results) {
    if (!existsSync(path)) throw new Error(`result file not found: ${path}`);
    const result = JSON.parse(readFileSync(path, "utf8"));
    entries.push(checkOne(path, result, markdown, options.allowDirty, docCheck));
  }
  if (options.run) {
    const result = runBenchmark(options.measureArgs);
    entries.push(checkOne("live run", result, markdown, options.allowDirty, docCheck));
  }
  const report = {
    schema: 1,
    ok: entries.every((entry) => entry.ok),
    budgets_ms: BUDGETS,
    budget_doc: "PERFORMANCE_BUDGET.md",
    results: entries,
  };
  printReport(report, options.json);
  if (options.json) {
    mkdirSync(dirname(options.json), { recursive: true });
    writeFileSync(options.json, `${JSON.stringify(report, null, 2)}\n`, "utf8");
  }
  return report.ok ? 0 : 1;
}

const invokedPath = process.argv[1] ? resolve(process.argv[1]) : "";
if (invokedPath === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    console.error(`reload-gate: ${error.message}`);
    process.exitCode = 2;
  }
}
