#!/usr/bin/env node
// Performance budget gate for the iron hot paths and load test.
//
// The benches print stable text. This script runs them, parses the rows it
// owns, and fails when a measured value crosses an explicit ceiling. A smoke
// run is informational because its sample is too small to be a budget.
//
// Usage:
//   node scripts/perf-budget.mjs [--smoke] [--json PATH] [--override REASON]
//   node scripts/perf-budget.mjs --request-file request.txt --alloc-file alloc.txt
//
// CI runs the full mode. The override is for a reviewed regression: put the
// reason in `PERF_BUDGET_OVERRIDE` or pass `--override`.

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, statSync, writeFileSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import os from "node:os";

const FIXTURE_BENCH = join(
  dirname(fileURLToPath(import.meta.url)),
  "..",
  "benchmarks",
  "frameworks",
  "fixture",
  "iron-budget.mjs",
);

const BUDGETS = {
  routedNs: 5_000,
  overheadNs: 3_500,
  allocations: 24,
  // ubuntu-latest measured 11,791 bytes on 16 Dec 2026 while local runs stayed
  // under 7,200. Keep headroom for allocator differences across runners.
  allocBytes: 16_000,
  authCurrentUserUs: 10,
  authApiTokenUs: 20,
  loadP50Us: 500,
  loadP99Us: 2_000,
  loadWorkingMib: 64,
  // Release CLI executable (target/release/iron.exe on Windows). The baseline
  // at 77481805 was 10,420,736 bytes; 7,815,552 is 75% of that, the Research
  // 2027 "-25%" target. The 2026-12-26 Windows build is 6,828,032 bytes after
  // the ORM move (6,827,520 at the budget gate; 6,849,536 at the binary-size
  // pass).
  binaryBytes: 7_815_552,
  // Cold start and DB-backed fixture latency of the iron fixture server
  // (`crud-auth-upload-v1`). The 2026-12-13 frameworks run measured 46.657 ms
  // cold start, 0.623 ms browse p50 and 0.585 ms read p50. Five Windows runs
  // on 2026-12-26 (benchmarks/results/2026-12-26-windows-fixture-budget*) gave
  // cold-start medians 62.5-124.0 ms (clean median 89.5), browse p50
  // 0.90-1.56 ms and read p50 0.70-1.36 ms; one run had two 580-890 ms
  // cold-start outliers that the five-trial median ignored. Ceilings are 250 ms
  // (about 2x the slowest run median) and 3 ms each (about 2x the slowest
  // browse p50, 5x the 2026-12-13 clean figure).
  coldStartMs: 250,
  fixtureBrowseP50Ms: 3,
  fixtureReadP50Ms: 3,
};

const LOAD = {
  connections: 8,
  requests: 5_000,
  rate: 20_000,
};

function usage() {
  console.log(`iron performance budget

usage: node scripts/perf-budget.mjs [options]

options:
  --smoke                 tiny bench workload; report only, do not fail
  --enforce-smoke         fail even when --smoke is used
  --json PATH             write the parsed result and budgets as JSON
  --request-file PATH     read saved request-bench output
  --alloc-file PATH       read saved allocation-bench output
  --auth-file PATH        read saved auth-bench output
  --load-file PATH        read saved load-bench JSON
  --binary PATH           release CLI binary to size (default: target/release/iron[.exe])
  --fixture-file PATH     read saved fixture-budget JSON
  --fixture-bin PATH      fixture server binary for the fixture budget
  --skip-auth             do not run or check auth
  --skip-load             do not run or check the load test
  --skip-binary           do not size the release CLI binary
  --skip-fixture          do not run or check the DB-backed fixture budgets
  --baseline PATH         compare against a saved budget JSON
  --max-regression N      baseline tolerance in percent (default: 5)
  --override REASON       accept a failure, with the reason recorded
  -h, --help              show this text

environment:
  PERF_BUDGET_OVERRIDE    same as --override, useful in CI
  CARGO                   cargo executable (default: cargo)
`);
}

function parseArgs(argv) {
  const options = {
    smoke: false,
    enforceSmoke: false,
    json: null,
    requestFile: null,
    allocFile: null,
    authFile: null,
    loadFile: null,
    binary: null,
    fixtureFile: null,
    fixtureBin: null,
    skipAuth: false,
    skipLoad: false,
    skipBinary: false,
    skipFixture: false,
    baseline: null,
    maxRegression: 5,
    override: process.env.PERF_BUDGET_OVERRIDE?.trim() || "",
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const take = (name) => {
      const value = argv[index + 1];
      if (value === undefined) {
        throw new Error(`${name} needs a value`);
      }
      index += 1;
      return value;
    };
    switch (arg) {
      case "--smoke":
        options.smoke = true;
        break;
      case "--enforce-smoke":
        options.enforceSmoke = true;
        break;
      case "--json":
        options.json = take(arg);
        break;
      case "--request-file":
        options.requestFile = take(arg);
        break;
      case "--alloc-file":
        options.allocFile = take(arg);
        break;
      case "--auth-file":
        options.authFile = take(arg);
        break;
      case "--load-file":
        options.loadFile = take(arg);
        break;
      case "--skip-auth":
        options.skipAuth = true;
        break;
      case "--skip-load":
        options.skipLoad = true;
        break;
      case "--binary":
        options.binary = take(arg);
        break;
      case "--skip-binary":
        options.skipBinary = true;
        break;
      case "--fixture-file":
        options.fixtureFile = take(arg);
        break;
      case "--fixture-bin":
        options.fixtureBin = take(arg);
        break;
      case "--skip-fixture":
        options.skipFixture = true;
        break;
      case "--baseline":
        options.baseline = take(arg);
        break;
      case "--max-regression":
        options.maxRegression = Number(take(arg));
        if (!Number.isFinite(options.maxRegression) || options.maxRegression < 0) {
          throw new Error("--max-regression needs a non-negative number");
        }
        break;
      case "--override":
        options.override = take(arg);
        break;
      case "--help":
      case "-h":
        usage();
        process.exit(0);
        break;
      default:
        throw new Error(`unknown argument ${JSON.stringify(arg)}`);
    }
  }
  return options;
}

function runCargo(args) {
  const result = spawnSync(process.env.CARGO || "cargo", args, {
    encoding: "utf8",
    env: { ...process.env, CARGO_TERM_COLOR: "never" },
    stdio: ["ignore", "pipe", "inherit"],
    maxBuffer: 64 * 1024 * 1024,
  });
  if (result.error) {
    throw result.error;
  }
  if (result.status !== 0) {
    throw new Error(`cargo ${args.join(" ")} exited with ${result.status}`);
  }
  return result.stdout;
}

function runBench(name, smoke) {
  const args = ["bench", "-p", "iron-framework", "--bench", name];
  if (smoke) {
    args.push("--", "--smoke");
  }
  return runCargo(args);
}

function runAuth(smoke) {
  const args = ["bench", "-p", "iron-auth-core", "--bench", "auth"];
  if (smoke) {
    args.push("--", "--smoke");
  }
  return runCargo(args);
}

function runLoad(smoke) {
  const path = join(os.tmpdir(), `iron-load-budget-${process.pid}-${Date.now()}.json`);
  const args = ["bench", "-p", "iron-framework", "--bench", "load", "--"];
  if (smoke) {
    args.push("--smoke", "--rate", "200");
  } else {
    args.push(
      "--accept",
      "iron",
      "--connections",
      String(LOAD.connections),
      "--requests",
      String(LOAD.requests),
      "--rate",
      String(LOAD.rate),
    );
  }
  args.push("--json", path);
  try {
    runCargo(args);
    return JSON.parse(readFileSync(path, "utf8"));
  } finally {
    rmSync(path, { force: true });
  }
}

function runFixture(options) {
  const path = join(os.tmpdir(), `iron-fixture-budget-${process.pid}-${Date.now()}.json`);
  const args = [FIXTURE_BENCH, "--json", path];
  if (options.fixtureBin) {
    args.push("--bin", options.fixtureBin);
  }
  const result = spawnSync(process.execPath, args, {
    encoding: "utf8",
    env: { ...process.env },
    stdio: ["ignore", "pipe", "inherit"],
    maxBuffer: 64 * 1024 * 1024,
  });
  if (result.error) {
    throw result.error;
  }
  if (result.status !== 0) {
    throw new Error(`the DB-backed fixture budget exited with ${result.status}`);
  }
  try {
    return JSON.parse(readFileSync(path, "utf8"));
  } finally {
    rmSync(path, { force: true });
  }
}

function parseFixture(document) {
  const cold = document.cold_start_ms?.median;
  const browse = document.workloads?.browse?.p50_ms;
  const read = document.workloads?.read?.p50_ms;
  if (![cold, browse, read].every((value) => typeof value === "number" && Number.isFinite(value))) {
    throw new Error("the fixture result is missing cold_start_ms.median or a browse/read p50");
  }
  return {
    binary_bytes: document.binary_bytes ?? null,
    cold_start_ms: cold,
    cold_start_trials: document.cold_start_ms.trials ?? [],
    browse_p50_ms: browse,
    read_p50_ms: read,
    browse_p99_ms: document.workloads.browse.p99_ms ?? null,
    read_p99_ms: document.workloads.read.p99_ms ?? null,
  };
}

function readBinary(path) {
  const target =
    path ?? join("target", "release", process.platform === "win32" ? "iron.exe" : "iron");
  let bytes;
  try {
    bytes = statSync(target).size;
  } catch (error) {
    throw new Error(
      `could not read the release CLI binary ${target}: ${error.message}; ` +
        "build it with cargo build --release -p iron-cli --locked, or pass --skip-binary",
    );
  }
  const sha256 = createHash("sha256").update(readFileSync(target)).digest("hex");
  return { path: target, bytes, sha256 };
}

function row(text, name, pattern) {
  const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = text.match(new RegExp(`^${escaped}\\s+${pattern}`, "m"));
  if (!match) {
    throw new Error(`could not find the bench row ${JSON.stringify(name)}`);
  }
  return match;
}

function parseRequest(text) {
  const routed = row(text, "dispatch GET / (prebuilt)", "([0-9.]+) ns/op");
  const axum = row(text, "axum plain GET /", "([0-9.]+) ns/op");
  return {
    routed_ns: Number(routed[1]),
    axum_ns: Number(axum[1]),
    overhead_ns: Number(routed[1]) - Number(axum[1]),
  };
}

function parseAlloc(text) {
  const routed = row(
    text,
    "dispatch GET / (prebuilt)",
    "([0-9.]+) allocs/op\\s+([0-9.]+) bytes/op",
  );
  return {
    allocations: Number(routed[1]),
    bytes: Number(routed[2]),
  };
}

function parseAuth(text) {
  const p50 = (name) => {
    const match = row(text, name, "n=\\d+\\s+p50=\\s*([0-9.]+) us");
    return Number(match[1]);
  };
  return {
    current_user_us: p50("session_current_user"),
    api_token_us: p50("api_token_auth"),
  };
}

function parseLoad(document) {
  const workload = document.workloads?.find(
    (item) => item.label === "logging off (control)",
  );
  if (!workload) {
    throw new Error("the load result has no logging-off control workload");
  }
  return {
    accept_loop: document.accept_loop ?? "unknown",
    allocator: document.allocator ?? "unknown",
    target_rate_rps: document.target_rate_rps ?? null,
    p50_us: workload.p50_us,
    p99_us: workload.p99_us,
    throughput_rps: workload.throughput_rps,
    working_mib: workload.working_mib,
    errors: workload.errors,
  };
}

function check(name, measured, unit, absolute, baseline, maxRegression) {
  const limit =
    baseline === null || baseline === undefined
      ? absolute
      : baseline * (1 + maxRegression / 100);
  return {
    name,
    measured,
    unit,
    absolute_budget: absolute,
    baseline: baseline ?? null,
    budget: Number(limit.toFixed(2)),
    passed: measured <= limit,
  };
}

function readBaseline(path) {
  const document = JSON.parse(readFileSync(path, "utf8"));
  const measured = document.measured ?? document;
  if (document.machine && (document.machine.platform !== process.platform || document.machine.arch !== process.arch)) {
    console.warn(
      `baseline ${path} was recorded on ${document.machine.platform} ${document.machine.arch}; ` +
        `this host is ${process.platform} ${process.arch}`,
    );
  }
  return measured;
}

function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    console.error(`perf-budget: ${error.message}`);
    usage();
    process.exit(2);
  }

  const requestText = options.requestFile
    ? readFileSync(options.requestFile, "utf8")
    : runBench("request", options.smoke);
  const allocText = options.allocFile
    ? readFileSync(options.allocFile, "utf8")
    : runBench("alloc", options.smoke);

  const request = parseRequest(requestText);
  const alloc = parseAlloc(allocText);
  const auth =
    options.skipAuth
      ? null
      : options.authFile
        ? parseAuth(readFileSync(options.authFile, "utf8"))
        : parseAuth(runAuth(options.smoke));
  const load =
    options.skipLoad
      ? null
      : options.loadFile
        ? parseLoad(JSON.parse(readFileSync(options.loadFile, "utf8")))
        : parseLoad(runLoad(options.smoke));
  const binary = options.skipBinary ? null : readBinary(options.binary);
  const fixture = options.skipFixture
    ? null
    : parseFixture(
        options.fixtureFile
          ? JSON.parse(readFileSync(options.fixtureFile, "utf8"))
          : runFixture(options),
      );
  const baseline = options.baseline ? readBaseline(options.baseline) : null;

  const checks = [
    check(
      "routed GET /",
      request.routed_ns,
      "ns/op",
      BUDGETS.routedNs,
      baseline?.request?.routed_ns,
      options.maxRegression,
    ),
    check(
      "overhead over axum",
      request.overhead_ns,
      "ns/op",
      BUDGETS.overheadNs,
      baseline?.request?.overhead_ns,
      options.maxRegression,
    ),
    check(
      "routed allocations",
      alloc.allocations,
      "allocs/op",
      BUDGETS.allocations,
      baseline?.alloc?.allocations,
      options.maxRegression,
    ),
    check(
      "routed allocation bytes",
      alloc.bytes,
      "bytes/op",
      BUDGETS.allocBytes,
      baseline?.alloc?.bytes,
      options.maxRegression,
    ),
  ];
  if (binary) {
    checks.push(
      check(
        "CLI release binary",
        binary.bytes,
        "bytes",
        BUDGETS.binaryBytes,
        undefined,
        options.maxRegression,
      ),
    );
  }
  if (auth) {
    checks.push(
      check(
        "current_user p50",
        auth.current_user_us,
        "us",
        BUDGETS.authCurrentUserUs,
        baseline?.auth?.current_user_us,
        options.maxRegression,
      ),
      check(
        "API-token auth p50",
        auth.api_token_us,
        "us",
        BUDGETS.authApiTokenUs,
        baseline?.auth?.api_token_us,
        options.maxRegression,
      ),
    );
  }
  if (fixture) {
    checks.push(
      check(
        "cold start (DB fixture)",
        fixture.cold_start_ms,
        "ms",
        BUDGETS.coldStartMs,
        baseline?.fixture?.cold_start_ms,
        options.maxRegression,
      ),
      check(
        "DB fixture browse p50",
        fixture.browse_p50_ms,
        "ms",
        BUDGETS.fixtureBrowseP50Ms,
        baseline?.fixture?.browse_p50_ms,
        options.maxRegression,
      ),
      check(
        "DB fixture read p50",
        fixture.read_p50_ms,
        "ms",
        BUDGETS.fixtureReadP50Ms,
        baseline?.fixture?.read_p50_ms,
        options.maxRegression,
      ),
    );
  }
  if (load) {
    checks.push(
      check(
        "load p50 (logging off)",
        load.p50_us,
        "us",
        BUDGETS.loadP50Us,
        baseline?.load?.p50_us,
        options.maxRegression,
      ),
      check(
        "load p99 (logging off)",
        load.p99_us,
        "us",
        BUDGETS.loadP99Us,
        baseline?.load?.p99_us,
        options.maxRegression,
      ),
      check(
        "load working set",
        load.working_mib,
        "MiB",
        BUDGETS.loadWorkingMib,
        baseline?.load?.working_mib,
        options.maxRegression,
      ),
      check(
        "load errors",
        load.errors,
        "requests",
        0,
        baseline?.load?.errors ?? 0,
        options.maxRegression,
      ),
    );
  }

  const failed = checks.filter((item) => !item.passed);
  const enforcing = !options.smoke || options.enforceSmoke;
  const override = options.override;

  console.log("iron performance budget");
  console.log(
    `${options.smoke ? "smoke" : "full"} run on ${process.platform} ${os.arch()}; ` +
      "machine-dependent, compare runs on the same host",
  );
  if (load) {
    console.log(
      `load: ${load.accept_loop} accept loop, ${load.allocator} allocator, ` +
        `${LOAD.connections} connections at ${load.target_rate_rps ?? LOAD.rate} req/s`,
    );
  }
  if (options.baseline) {
    console.log(
      `baseline: ${options.baseline}; fail above +${options.maxRegression}% per metric`,
    );
  } else {
    console.log("baseline: none; using the absolute ceilings");
  }
  console.log();
  console.log(
    `${"check".padEnd(28)} ${"measured".padStart(12)} ${"budget".padStart(12)}  result`,
  );
  for (const item of checks) {
    const measured = Number.isInteger(item.measured)
      ? String(item.measured)
      : item.measured.toFixed(1);
    console.log(
      `${item.name.padEnd(28)} ${measured.padStart(12)} ` +
        `${String(item.budget).padStart(12)}  ${item.passed ? "ok" : "OVER"}`,
    );
  }
  if (!load) console.log("\nload budget: skipped");
  if (!auth) console.log("auth budget: skipped");
  if (!binary) console.log("binary budget: skipped");
  if (!fixture) console.log("fixture budget: skipped");

  if (!enforcing) {
    console.log("\nsmoke run: budget result is informational");
  } else if (failed.length > 0 && override) {
    console.log(`\noverride accepted: ${override}`);
  } else if (failed.length > 0) {
    console.error(
      "\nperformance budget failed; fix the regression, or pass --override REASON",
    );
  } else {
    console.log("\nperformance budget passed");
  }

  if (options.json) {
    mkdirSync(dirname(options.json), { recursive: true });
    writeFileSync(
      options.json,
      `${JSON.stringify(
        {
          machine: {
            platform: process.platform,
            arch: process.arch,
            release: os.release(),
            cpu: os.cpus()[0]?.model ?? "unknown",
          },
          smoke: options.smoke,
          enforcing,
          override: override || null,
          baseline: options.baseline,
          max_regression_percent: options.baseline ? options.maxRegression : null,
          budgets: BUDGETS,
          measured: { request, alloc, auth, load, binary, fixture },
          checks,
          passed: failed.length === 0,
        },
        null,
        2,
      )}\n`,
    );
  }

  if (enforcing && failed.length > 0 && !override) {
    process.exit(1);
  }
}

try {
  main();
} catch (error) {
  console.error(`perf-budget: ${error.message}`);
  process.exit(2);
}
