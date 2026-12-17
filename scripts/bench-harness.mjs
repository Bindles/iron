#!/usr/bin/env node
// Reproducible A/B harness for the iron load benchmark.
//
// Each variant is one allocator plus one accept loop. The harness builds the
// `load` bench once per allocator, then runs the same fixed-rate workload
// repeatedly. The server is a separate child process, as in the bench itself.
//
// Usage:
//   node scripts/bench-harness.mjs
//   node scripts/bench-harness.mjs --variant system:axum --variant system:iron
//   node scripts/bench-harness.mjs --allocators system,mimalloc --accepts iron
//   node scripts/bench-harness.mjs --quick --json /tmp/load.json
//
// The default matrix is:
//   system + axum    (the baseline before this work)
//   system + iron    (the production hyper-util loop)
//   jemalloc + iron  (allocator candidate)
//   mimalloc + iron  (allocator candidate)
//
// The JSON contains every repeat. The printed table uses the median p50, p99,
// throughput and working set. All values are machine-dependent; compare
// variants from one run, on one host.

import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import os from "node:os";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const DEFAULTS = {
  allocators: ["system", "jemalloc", "mimalloc"],
  accepts: ["iron"],
  repeats: 3,
  rate: 20_000,
  connections: 8,
  requests: 5_000,
  warmup: 100,
  json: resolve(ROOT, "benchmarks/results/latest.json"),
};

function usage() {
  console.log(`iron benchmark harness

usage: node scripts/bench-harness.mjs [options]

options:
  --variant ALLOC:LOOP    add one variant; repeatable
                          (default: system:axum, system:iron,
                           jemalloc:iron, mimalloc:iron)
  --allocators LIST       allocators for the default matrix (system,jemalloc,mimalloc)
  --accepts LIST          accept loops for the default matrix (axum,iron)
  --repeats N             timed repeats per variant (default 3)
  --rate N                fixed aggregate requests per second (default 20000)
  --connections N         keep-alive connections (default 8)
  --requests N            requests per connection (default 5000)
  --warmup N              warmup requests per connection (default 100)
  --quick                 one repeat, 500 requests per connection
  --allow-unavailable     keep going when an allocator cannot build on this OS
  --json PATH             write the full result (default benchmarks/results/latest.json)
  -h, --help              show this text

The load bench uses a fixed rate so a slow server misses deadlines instead of
receiving less work. It records p50, p99, RSS and errors for the logging-off
phase. A run fails if any phase reports an error.
`);
}

function fail(message) {
  console.error(`bench-harness: ${message}`);
  process.exit(2);
}

function parseList(value, allowed, name) {
  const values = value.split(",").map((item) => item.trim()).filter(Boolean);
  if (values.length === 0) {
    fail(`${name} needs at least one value`);
  }
  for (const item of values) {
    if (!allowed.includes(item)) {
      fail(`${name} has unknown value ${JSON.stringify(item)}`);
    }
  }
  return [...new Set(values)];
}

function parseArgs(argv) {
  const options = {
    variants: [],
    allocators: DEFAULTS.allocators,
    accepts: DEFAULTS.accepts,
    defaultMatrix: true,
    repeats: DEFAULTS.repeats,
    rate: DEFAULTS.rate,
    connections: DEFAULTS.connections,
    requests: DEFAULTS.requests,
    warmup: DEFAULTS.warmup,
    allowUnavailable: false,
    json: DEFAULTS.json,
  };
  const take = (name, index) => {
    const value = argv[index + 1];
    if (value === undefined) fail(`${name} needs a value`);
    return value;
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    switch (arg) {
      case "--variant": {
        const value = take(arg, index);
        index += 1;
        const [allocator, accept, extra] = value.split(":");
        if (!allocator || !accept || extra !== undefined) {
          fail("--variant expects ALLOCATOR:LOOP");
        }
        parseList(allocator, ["system", "jemalloc", "mimalloc"], "allocator");
        parseList(accept, ["axum", "iron"], "accept loop");
        options.variants.push({ allocator, accept });
        break;
      }
      case "--allocators":
        options.allocators = parseList(
          take(arg, index),
          ["system", "jemalloc", "mimalloc"],
          "allocators",
        );
        options.defaultMatrix = false;
        index += 1;
        break;
      case "--accepts":
        options.accepts = parseList(take(arg, index), ["axum", "iron"], "accepts");
        options.defaultMatrix = false;
        index += 1;
        break;
      case "--repeats":
        options.repeats = positive(take(arg, index), arg);
        index += 1;
        break;
      case "--rate":
        options.rate = positive(take(arg, index), arg);
        index += 1;
        break;
      case "--connections":
        options.connections = positive(take(arg, index), arg);
        index += 1;
        break;
      case "--requests":
        options.requests = positive(take(arg, index), arg);
        index += 1;
        break;
      case "--warmup":
        options.warmup = positive(take(arg, index), arg);
        index += 1;
        break;
      case "--quick":
        options.repeats = 1;
        options.requests = 500;
        break;
      case "--allow-unavailable":
        options.allowUnavailable = true;
        break;
      case "--json":
        options.json = resolve(take(arg, index));
        index += 1;
        break;
      case "--help":
      case "-h":
        usage();
        process.exit(0);
        break;
      default:
        fail(`unknown argument ${JSON.stringify(arg)}`);
    }
  }
  if (options.variants.length === 0) {
    if (options.defaultMatrix) {
      // Keep the pre-change path as the baseline, then test each factor alone.
      options.variants.push(
        { allocator: "system", accept: "axum" },
        { allocator: "system", accept: "iron" },
        { allocator: "jemalloc", accept: "iron" },
        { allocator: "mimalloc", accept: "iron" },
      );
    } else {
      for (const allocator of options.allocators) {
        for (const accept of options.accepts) {
          options.variants.push({ allocator, accept });
        }
      }
    }
  }
  return options;
}

function positive(value, name) {
  const number = Number(value);
  if (!Number.isSafeInteger(number) || number <= 0) {
    fail(`${name} needs a positive integer`);
  }
  return number;
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: ROOT,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    env: { ...process.env, CARGO_TERM_COLOR: "never" },
    ...options,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    const detail = (result.stderr || result.stdout || "").trim();
    throw new Error(`${command} ${args.join(" ")} exited ${result.status}${detail ? `\n${detail}` : ""}`);
  }
  return result;
}

function build(allocator) {
  const args = [
    "bench",
    "-p",
    "iron-framework",
    "--bench",
    "load",
    "--no-run",
    "--message-format=json",
  ];
  if (allocator !== "system") {
    args.push("--features", `bench-${allocator}`);
  }
  const result = run(process.env.CARGO || "cargo", args);
  for (const line of result.stdout.split(/\r?\n/)) {
    if (!line.startsWith("{")) continue;
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      continue;
    }
    if (
      message.reason === "compiler-artifact" &&
      message.target?.name === "load" &&
      message.executable
    ) {
      return message.executable;
    }
  }
  throw new Error(`cargo did not report the load bench executable for ${allocator}`);
}

function readJson(path) {
  return JSON.parse(readFileSync(path, "utf8"));
}

function median(values) {
  const sorted = values.filter((value) => typeof value === "number").sort((a, b) => a - b);
  if (sorted.length === 0) return null;
  return sorted[Math.floor(sorted.length / 2)];
}

function runVariant(options, variant, executable, index) {
  const samples = [];
  const temp = resolve(
    os.tmpdir(),
    `iron-harness-${process.pid}-${variant.allocator}-${variant.accept}-${index}.json`,
  );
  try {
    for (let repeat = 0; repeat < options.repeats; repeat += 1) {
      const args = [
        "--accept",
        variant.accept,
        "--connections",
        String(options.connections),
        "--requests",
        String(options.requests),
        "--warmup",
        String(options.warmup),
        "--rate",
        String(options.rate),
        "--json",
        temp,
      ];
      const result = run(executable, args);
      const report = readJson(temp);
      if (report.accept_loop !== variant.accept || report.allocator !== variant.allocator) {
        throw new Error(
          `${variant.allocator}:${variant.accept} reported ` +
            `${report.allocator}:${report.accept_loop}`,
        );
      }
      const workload = report.workloads.find((item) => item.label === "logging off (control)");
      if (!workload) {
        throw new Error(`${variant.allocator}:${variant.accept} has no control workload`);
      }
      if (workload.errors !== 0) {
        const detail = result.stdout.trim().split(/\r?\n/).slice(-3).join(" | ");
        throw new Error(
          `${variant.allocator}:${variant.accept} had ${workload.errors} error(s): ${detail}`,
        );
      }
      samples.push({
        repeat: repeat + 1,
        requests: workload.requests,
        p50_us: workload.p50_us,
        p99_us: workload.p99_us,
        mean_us: workload.mean_us,
        max_us: workload.max_us,
        throughput_rps: workload.throughput_rps,
        working_mib: workload.working_mib,
        peak_mib: workload.peak_mib,
        cpu_seconds: workload.cpu_seconds,
        errors: workload.errors,
      });
    }
  } finally {
    rmSync(temp, { force: true });
  }
  return {
    allocator: variant.allocator,
    accept_loop: variant.accept,
    samples,
    median: {
      p50_us: median(samples.map((sample) => sample.p50_us)),
      p99_us: median(samples.map((sample) => sample.p99_us)),
      throughput_rps: median(samples.map((sample) => sample.throughput_rps)),
      working_mib: median(samples.map((sample) => sample.working_mib)),
    },
  };
}

function percentChange(value, baseline) {
  if (value === null || value === undefined || baseline === null || baseline === undefined || baseline === 0) {
    return null;
  }
  return ((value - baseline) / baseline) * 100;
}

function comparisons(results) {
  const find = (allocator, accept) =>
    results.find((result) => result.allocator === allocator && result.accept_loop === accept);
  const baseline = find("system", "axum");
  const iron = find("system", "iron");
  const jemalloc = find("jemalloc", "iron");
  const mimalloc = find("mimalloc", "iron");
  const rows = [];
  for (const [name, candidate, reference] of [
    ["accept: iron vs axum (system)", iron, baseline],
    ["allocator: jemalloc vs system (iron)", jemalloc, iron],
    ["allocator: mimalloc vs system (iron)", mimalloc, iron],
  ]) {
    if (!candidate || !reference) continue;
    rows.push({
      name,
      p50_change_percent: percentChange(candidate.median.p50_us, reference.median.p50_us),
      p99_change_percent: percentChange(candidate.median.p99_us, reference.median.p99_us),
      throughput_change_percent: percentChange(
        candidate.median.throughput_rps,
        reference.median.throughput_rps,
      ),
      rss_change_percent: percentChange(
        candidate.median.working_mib,
        reference.median.working_mib,
      ),
    });
  }
  return rows;
}

function fmt(value, digits = 1) {
  return value === null || value === undefined ? "n/a" : value.toFixed(digits);
}

function pct(value) {
  return value === null || value === undefined ? "n/a" : `${value >= 0 ? "+" : ""}${value.toFixed(1)}%`;
}

function main() {
  const options = parseArgs(process.argv.slice(2));
  const rustc = run("rustc", ["-vV"]).stdout.trim().split(/\r?\n/)[0];
  const cargo = run(process.env.CARGO || "cargo", ["--version"]).stdout.trim();
  console.log("iron benchmark harness");
  console.log(`${os.platform()} ${os.arch()}, ${os.cpus().length} logical cores, ${rustc}`);
  console.log(
    `${options.repeats} repeat(s), fixed rate ${options.rate} req/s, ` +
      `${options.connections} connections, ${options.requests} requests each`,
  );
  console.log("builds each allocator once, then runs the selected accept loops\n");

  const executables = new Map();
  const unavailable = [];
  const results = [];
  for (let index = 0; index < options.variants.length; index += 1) {
    const variant = options.variants[index];
    if (unavailable.some((item) => item.allocator === variant.allocator)) {
      continue;
    }
    if (!executables.has(variant.allocator)) {
      console.log(`building ${variant.allocator} allocator variant ...`);
      try {
        executables.set(variant.allocator, build(variant.allocator));
      } catch (error) {
        const detail = error.message.slice(-2_000);
        console.error(`cannot build ${variant.allocator}: ${detail}`);
        unavailable.push({ allocator: variant.allocator, error: detail });
        continue;
      }
    }
    console.log(`running ${variant.allocator} + ${variant.accept} ...`);
    results.push(runVariant(options, variant, executables.get(variant.allocator), index));
  }

  const rows = comparisons(results);
  console.log(
    "\nvariant                    p50 us   p99 us   req/s    RSS MiB   p50 vs base   p99 vs base",
  );
  const baseline = results.find((item) => item.allocator === "system" && item.accept_loop === "axum");
  for (const result of results) {
    const p50 = percentChange(result.median.p50_us, baseline?.median.p50_us);
    const p99 = percentChange(result.median.p99_us, baseline?.median.p99_us);
    console.log(
      `${(result.allocator + " + " + result.accept_loop).padEnd(24)} ` +
        `${fmt(result.median.p50_us).padStart(8)} ${fmt(result.median.p99_us).padStart(8)} ` +
        `${fmt(result.median.throughput_rps, 0).padStart(8)} ` +
        `${fmt(result.median.working_mib).padStart(8)} ` +
        `${pct(p50).padStart(12)} ${pct(p99).padStart(12)}`,
    );
  }
  if (rows.length > 0) {
    console.log("\ncomparisons");
    for (const row of rows) {
      console.log(
        `${row.name.padEnd(38)} p50 ${pct(row.p50_change_percent).padStart(7)}  ` +
          `p99 ${pct(row.p99_change_percent).padStart(7)}  ` +
          `req/s ${pct(row.throughput_change_percent).padStart(7)}  ` +
          `RSS ${pct(row.rss_change_percent).padStart(7)}`,
      );
    }
  }

  const payload = {
    generated_at: new Date().toISOString(),
    machine: {
      platform: os.platform(),
      arch: os.arch(),
      release: os.release(),
      cpu: os.cpus()[0]?.model ?? "unknown",
      logical_cores: os.cpus().length,
      total_memory_mib: Math.round(os.totalmem() / 1024 / 1024),
    },
    toolchain: {
      rustc,
      cargo,
      runtime: process.versions.bun ? `bun ${process.versions.bun}` : `node ${process.version}`,
    },
    options: {
      repeats: options.repeats,
      rate: options.rate,
      connections: options.connections,
      requests: options.requests,
      warmup: options.warmup,
    },
    results,
    unavailable,
    comparisons: rows,
  };
  mkdirSync(dirname(options.json), { recursive: true });
  writeFileSync(options.json, `${JSON.stringify(payload, null, 2)}\n`);
  console.log(`\nwrote ${options.json}`);
  if (unavailable.length > 0 && !options.allowUnavailable) {
    throw new Error(
      `${unavailable.map((item) => item.allocator).join(", ")} could not build; ` +
        "pass --allow-unavailable to keep a partial result",
    );
  }
}

try {
  main();
} catch (error) {
  console.error(`bench-harness: ${error.message}`);
  process.exit(1);
}
