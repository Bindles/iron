#!/usr/bin/env node
// Validate cross-framework result files and print one comparison table.
//
// `--run` builds the three servers and measures them; without it this file is
// a plain ESM validator. The committed example is marked `example: true` and
// is a schema sample, not a measurement.

import { readFileSync } from "node:fs";

const SCHEMA_VERSION = 1;
const FIXTURE = "crud-auth-upload-v1";
const WORKLOADS = ["browse", "read", "write", "sign-in", "upload"];
const ENVIRONMENT_KEYS = ["os", "cpu", "runtime", "database"];
const RESULT_KEYS = ["schema_version", "example", "fixture", "environment", "frameworks"];
const FRAMEWORK_KEYS = [
  "name",
  "version",
  "binary_bytes",
  "binary_kind",
  "cold_start_ms",
  "deploy_steps",
  "setup_steps",
  "workloads",
];
const WORKLOAD_KEYS = ["name", "p50_ms", "p99_ms", "requests_per_second", "rss_mb"];

function isObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function finitePositive(value) {
  return typeof value === "number" && Number.isFinite(value) && value > 0;
}

function nonNegative(value) {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

function positiveInteger(value) {
  return Number.isInteger(value) && value > 0;
}

function rejectUnknownKeys(value, allowed, label, add) {
  for (const key of Object.keys(value)) {
    if (!allowed.includes(key)) {
      add(`${label}.${key} is not a known field`);
    }
  }
}

function validateResult(document, file) {
  const errors = [];
  const add = (message) => errors.push(`${file}: ${message}`);

  if (!isObject(document)) {
    add("the result must be a JSON object");
    return errors;
  }
  rejectUnknownKeys(document, RESULT_KEYS, "result", add);
  if (document.schema_version !== SCHEMA_VERSION) {
    add(`schema_version must be ${SCHEMA_VERSION}`);
  }
  if (typeof document.example !== "boolean") {
    add("example must be a boolean");
  }
  if (document.fixture !== FIXTURE) {
    add(`fixture must be ${FIXTURE}`);
  }
  if (!isObject(document.environment)) {
    add("environment must be an object");
  } else {
    rejectUnknownKeys(document.environment, [...ENVIRONMENT_KEYS, "runs"], "environment", add);
    for (const key of ENVIRONMENT_KEYS) {
      if (typeof document.environment[key] !== "string" || document.environment[key].length === 0) {
        add(`environment.${key} must be a non-empty string`);
      }
    }
    if (!positiveInteger(document.environment.runs) || document.environment.runs < 3) {
      add("environment.runs must be an integer of at least 3");
    }
  }
  if (!Array.isArray(document.frameworks) || document.frameworks.length === 0) {
    add("frameworks must be a non-empty array");
    return errors;
  }

  const seenFrameworks = new Set();
  for (const [index, framework] of document.frameworks.entries()) {
    const label = `frameworks[${index}]`;
    if (!isObject(framework)) {
      add(`${label} must be an object`);
      continue;
    }
    rejectUnknownKeys(framework, FRAMEWORK_KEYS, label, add);
    if (typeof framework.name !== "string" || framework.name.length === 0) {
      add(`${label}.name must be a non-empty string`);
    } else if (seenFrameworks.has(framework.name)) {
      add(`${label}.name is duplicated: ${framework.name}`);
    } else {
      seenFrameworks.add(framework.name);
    }
    if (typeof framework.version !== "string" || framework.version.length === 0) {
      add(`${label}.version must be a non-empty string`);
    }
    if (!positiveInteger(framework.binary_bytes)) {
      add(`${label}.binary_bytes must be a positive integer`);
    }
    if (typeof framework.binary_kind !== "string" || framework.binary_kind.length === 0) {
      add(`${label}.binary_kind must be a non-empty string`);
    }
    if (!nonNegative(framework.cold_start_ms)) {
      add(`${label}.cold_start_ms must be a non-negative number`);
    }
    if (!positiveInteger(framework.deploy_steps)) {
      add(`${label}.deploy_steps must be a positive integer`);
    }
    if (!Array.isArray(framework.setup_steps) || framework.setup_steps.length === 0) {
      add(`${label}.setup_steps must be a non-empty array`);
    } else if (framework.setup_steps.some((step) => typeof step !== "string" || step.length === 0)) {
      add(`${label}.setup_steps must contain non-empty strings`);
    } else if (positiveInteger(framework.deploy_steps) && framework.deploy_steps !== framework.setup_steps.length) {
      add(`${label}.deploy_steps must equal setup_steps.length`);
    }
    if (!Array.isArray(framework.workloads)) {
      add(`${label}.workloads must be an array`);
      continue;
    }

    const seenWorkloads = new Set();
    for (const [workloadIndex, workload] of framework.workloads.entries()) {
      const workloadLabel = `${label}.workloads[${workloadIndex}]`;
      if (!isObject(workload)) {
        add(`${workloadLabel} must be an object`);
        continue;
      }
      rejectUnknownKeys(workload, WORKLOAD_KEYS, workloadLabel, add);
      if (!WORKLOADS.includes(workload.name)) {
        add(`${workloadLabel}.name must be one of ${WORKLOADS.join(", ")}`);
      } else if (seenWorkloads.has(workload.name)) {
        add(`${workloadLabel}.name is duplicated: ${workload.name}`);
      } else {
        seenWorkloads.add(workload.name);
      }
      if (!finitePositive(workload.p50_ms)) {
        add(`${workloadLabel}.p50_ms must be a positive finite number`);
      }
      if (!finitePositive(workload.p99_ms)) {
        add(`${workloadLabel}.p99_ms must be a positive finite number`);
      } else if (finitePositive(workload.p50_ms) && workload.p99_ms < workload.p50_ms) {
        add(`${workloadLabel}.p99_ms must be at least p50_ms`);
      }
      if (!finitePositive(workload.requests_per_second)) {
        add(`${workloadLabel}.requests_per_second must be a positive finite number`);
      }
      if (!finitePositive(workload.rss_mb)) {
        add(`${workloadLabel}.rss_mb must be a positive finite number`);
      }
    }
    for (const name of WORKLOADS) {
      if (!seenWorkloads.has(name)) {
        add(`${label}.workloads is missing ${name}`);
      }
    }
  }

  return errors;
}

function compareEnvironment(results) {
  const errors = [];
  const first = results[0].document.environment;
  for (const { file, document } of results.slice(1)) {
    for (const key of ENVIRONMENT_KEYS) {
      if (document.environment[key] !== first[key]) {
        errors.push(
          `${file}: environment.${key} differs from ${results[0].file}; results are not comparable`,
        );
      }
    }
    if (document.environment.runs !== first.runs) {
      errors.push(
        `${file}: environment.runs differs from ${results[0].file}; results are not comparable`,
      );
    }
  }
  return errors;
}

function compareFrameworkNames(results) {
  const errors = [];
  const seen = new Map();
  for (const { file, document } of results) {
    for (const framework of document.frameworks) {
      if (seen.has(framework.name)) {
        errors.push(
          `${file}: framework ${framework.name} already appears in ${seen.get(framework.name)}`,
        );
      } else {
        seen.set(framework.name, file);
      }
    }
  }
  return errors;
}

function loadResults(files) {
  const results = [];
  const errors = [];
  for (const file of files) {
    let document;
    try {
      document = JSON.parse(readFileSync(file, "utf8"));
    } catch (error) {
      errors.push(`${file}: cannot read JSON: ${error.message}`);
      continue;
    }
    errors.push(...validateResult(document, file));
    results.push({ file, document });
  }
  return { results, errors };
}

function printTable(results) {
  const rows = [];
  for (const { document } of results) {
    for (const framework of document.frameworks) {
      for (const workload of framework.workloads) {
        rows.push({
          framework: framework.name,
          workload: workload.name,
          p50: workload.p50_ms,
          p99: workload.p99_ms,
          rps: workload.requests_per_second,
          rss: workload.rss_mb,
          cold: framework.cold_start_ms,
          binary: framework.binary_bytes,
          deploy: framework.deploy_steps,
        });
      }
    }
  }
  rows.sort((left, right) => {
    const framework = left.framework.localeCompare(right.framework);
    return framework === 0 ? left.workload.localeCompare(right.workload) : framework;
  });

  const headers = [
    "Framework",
    "Workload",
    "p50 ms",
    "p99 ms",
    "req/s",
    "RSS MiB",
    "cold ms",
    "binary MiB",
    "deploy",
  ];
  const widths = [18, 10, 9, 9, 10, 9, 9, 11, 7];
  const line = (cells) =>
    cells.map((cell, index) => String(cell).padEnd(widths[index]).slice(0, widths[index])).join("  ");
  console.log(line(headers));
  console.log(widths.map((width) => "-".repeat(width)).join("  "));
  for (const row of rows) {
    console.log(
      line([
        row.framework,
        row.workload,
        row.p50.toFixed(2),
        row.p99.toFixed(2),
        row.rps.toFixed(0),
        row.rss.toFixed(1),
        row.cold.toFixed(1),
        (row.binary / (1024 * 1024)).toFixed(2),
        row.deploy,
      ]),
    );
  }
}

let files = process.argv.slice(2);
if (files.includes("--run")) {
  const flags = new Set(files.filter((file) => file.startsWith("--")));
  const extra = files.filter((file) => !file.startsWith("--"));
  if (extra.length > 0) {
    console.error("usage: run.mjs --run [--skip-build]");
    process.exit(2);
  }
  const { runBenchmark } = await import("./benchmark.mjs");
  const run = await runBenchmark({ skipBuild: flags.has("--skip-build") });
  files = [run.summaryPath];
}
if (files.length === 0) {
  console.error("usage: run.mjs <result.json> [result.json ...]");
  console.error("       run.mjs --run [--skip-build]");
  process.exit(2);
}

const { results, errors } = loadResults(files);
for (const error of errors) {
  console.error(error);
}
if (errors.length > 0) {
  console.error(`\n${errors.length} validation error(s); no table printed.`);
  process.exit(1);
}
if (results.length === 0) {
  console.error("no result files were read");
  process.exit(1);
}

const comparabilityErrors = [...compareEnvironment(results), ...compareFrameworkNames(results)];
if (comparabilityErrors.length > 0) {
  for (const error of comparabilityErrors) {
    console.error(error);
  }
  console.error("\nresults are not comparable; no table printed.");
  process.exit(1);
}

const examples = results.filter(({ document }) => document.example);
if (examples.length > 0 && examples.length !== results.length) {
  console.error("example and non-example results must not be mixed; no table printed.");
  process.exit(1);
}
if (examples.length > 0) {
  console.warn("EXAMPLE DATA: this is a schema sample, not a measurement.");
  console.warn("Do not quote these values as benchmark results.\n");
}

console.log(`${results.length} result file(s) validated; fixture ${FIXTURE}`);
printTable(results);
