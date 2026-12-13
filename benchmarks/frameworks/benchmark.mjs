#!/usr/bin/env bun
// Orchestrate one cross-framework scoreboard run.
//
// This file builds the servers, prepares one identical SQLite database per
// framework, starts one server at a time, and invokes the separate-process load
// worker. It writes both raw samples and the schema-valid summary. It does not
// invent a server or a measurement.

import { spawn, spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import net from "node:net";
import os from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { performance } from "node:perf_hooks";
import { LOAD_COUNTS, LOAD_RATES, WORKLOAD_NAMES } from "./workloads.mjs";

const FRAMEWORKS_DIR = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(FRAMEWORKS_DIR, "../..");
const APPS_DIR = join(FRAMEWORKS_DIR, "apps");
const RESULTS_DIR = join(ROOT, "benchmarks", "results");
const SCHEMA_SQL = join(FRAMEWORKS_DIR, "fixture", "schema.sql");
const LOAD_WORKER = join(FRAMEWORKS_DIR, "load-worker.mjs");
const FIXTURE = "crud-auth-upload-v1";
const RUNS = 3;
const STARTUP_TIMEOUT_MS = 60_000;
const EXE = process.platform === "win32" ? ".exe" : "";

const APPS = [
  {
    name: "iron",
    version: "0.1.0",
    dir: join(APPS_DIR, "iron"),
    binary: `iron-fixture-server${EXE}`,
    binaryKind: "executable",
    build: ["cargo", ["build", "--release", "--manifest-path", join(APPS_DIR, "iron", "Cargo.toml")]],
    setupSteps: [
      "bun benchmarks/frameworks/fixture/prepare.mjs /absolute/fixture.sqlite3",
      "cargo build --release --manifest-path benchmarks/frameworks/apps/iron/Cargo.toml",
      "FIXTURE_DB=/absolute/fixture.sqlite3 UPLOAD_DIR=/absolute/uploads PORT=4301 ./benchmarks/frameworks/apps/iron/target/release/iron-fixture-server" + EXE,
    ],
  },
  {
    name: "axum",
    version: "0.1.0",
    dir: join(APPS_DIR, "axum"),
    binary: `axum-fixture-server${EXE}`,
    binaryKind: "executable",
    build: ["cargo", ["build", "--release", "--manifest-path", join(APPS_DIR, "axum", "Cargo.toml")]],
    setupSteps: [
      "bun benchmarks/frameworks/fixture/prepare.mjs /absolute/fixture.sqlite3",
      "cargo build --release --manifest-path benchmarks/frameworks/apps/axum/Cargo.toml",
      "FIXTURE_DB=/absolute/fixture.sqlite3 UPLOAD_DIR=/absolute/uploads PORT=4302 ./benchmarks/frameworks/apps/axum/target/release/axum-fixture-server" + EXE,
    ],
  },
  {
    name: "rails",
    version: "8.1.4.1",
    dir: join(APPS_DIR, "rails"),
    binary: null,
    binaryKind: "app+interpreter+gems",
    build: null,
    setupSteps: [
      "bash benchmarks/frameworks/apps/rails/setup.sh",
      "bun benchmarks/frameworks/fixture/prepare.mjs /absolute/fixture.sqlite3",
      "cd benchmarks/frameworks/apps/rails && FIXTURE_DB=/absolute/fixture.sqlite3 UPLOAD_DIR=/absolute/uploads SECRET_KEY_BASE=replace-with-a-long-secret RAILS_ENV=production ruby -S rackup -q -E production -s puma -o 127.0.0.1 -p 4303 config.ru",
    ],
  },
];

const sleep = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));

function output(command, args, cwd = ROOT) {
  const result = spawnSync(command, args, { cwd, encoding: "utf8", timeout: 15_000 });
  return result.status === 0 ? result.stdout.trim() : "";
}

function shell(command, args, cwd = ROOT) {
  const result = spawnSync(command, args, { cwd, stdio: "inherit" });
  if (result.status !== 0) {
    throw new Error(`${command} ${args.join(" ")} exited with ${result.status ?? result.signal}`);
  }
}

function binaryPath(app) {
  return join(app.dir, "target", "release", app.binary);
}

function walkSize(path, skip = new Set()) {
  if (!existsSync(path)) return 0;
  const stat = statSync(path);
  if (stat.isFile()) return stat.size;
  if (!stat.isDirectory()) return 0;
  let total = 0;
  for (const entry of readdirSync(path, { withFileTypes: true })) {
    if (skip.has(entry.name)) continue;
    total += walkSize(join(path, entry.name), skip);
  }
  return total;
}

function artifact(app) {
  if (app.binary) {
    return { bytes: statSync(binaryPath(app)).size, kind: app.binaryKind };
  }
  const script = [
    "require 'rbconfig'",
    "require 'rubygems'",
    "names = %w[railties actionpack actionview activerecord activesupport sqlite3 rack rackup webrick nokogiri loofah rails-html-sanitizer rails-dom-testing crass tzinfo tzinfo-data concurrent-ruby i18n puma nio4r].freeze",
    "paths = [RbConfig.ruby, RbConfig::CONFIG['rubylibdir'], RbConfig::CONFIG['rubyarchdir']]",
    "names.each do |name|",
    "  begin",
    "    paths << Gem::Specification.find_by_name(name).full_gem_path",
    "  rescue Gem::MissingSpecError",
    "  end",
    "end",
    "paths = paths.compact.uniq.select { |path| File.exist?(path) }",
    "bytes = paths.flat_map { |path| File.directory?(path) ? Dir.glob(File.join(path, '**', '*')) : [path] }.uniq.sum { |file| File.file?(file) ? File.size(file) : 0 }",
    "puts bytes",
  ].join("; ");
  const bundled = Number.parseInt(output("ruby", ["-e", script]), 10);
  if (!Number.isFinite(bundled) || bundled <= 0) {
    throw new Error("could not measure the Rails runtime bundle");
  }
  const source = walkSize(app.dir, new Set([".git", "log", "tmp", "storage", "node_modules", "target"]));
  return { bytes: bundled + source, kind: app.binaryKind };
}

async function prepareTemplate(tempDir) {
  let Database;
  try {
    ({ Database } = await import("bun:sqlite"));
  } catch {
    throw new Error("the scoreboard runner needs Bun (bun:sqlite); use `bun benchmarks/frameworks/run.mjs --run`");
  }
  const template = join(tempDir, "fixture-template.sqlite3");
  const database = new Database(template);
  database.exec(readFileSync(SCHEMA_SQL, "utf8"));
  database.exec("PRAGMA wal_checkpoint(TRUNCATE);");
  database.close();
  return template;
}

function copyDatabase(template, destination) {
  copyFileSync(template, destination);
  for (const suffix of ["-wal", "-shm"]) rmSync(`${destination}${suffix}`, { force: true });
}

function freePort() {
  return new Promise((resolvePort, reject) => {
    const server = net.createServer();
    server.unref();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const port = server.address().port;
      server.close(() => resolvePort(port));
    });
  });
}

function commandFor(app, port) {
  if (app.name === "rails") {
    return {
      command: process.env.RUBY_BIN || "ruby",
      args: ["-S", "rackup", "-q", "-E", "production", "-s", "puma", "-o", "127.0.0.1", "-p", String(port), "config.ru"],
      env: {
        RAILS_ENV: "production",
        SECRET_KEY_BASE: "fixture-scoreboard-secret-key-base-000000000000000000000000",
      },
    };
  }
  return { command: binaryPath(app), args: [], env: {} };
}

async function waitForHealth(port, child, logs) {
  const started = performance.now();
  const deadline = Date.now() + STARTUP_TIMEOUT_MS;
  const url = `http://127.0.0.1:${port}/health`;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(`server exited before health (${child.exitCode}): ${logs.join("").slice(-4000)}`);
    }
    try {
      const response = await fetch(url, { redirect: "manual", signal: AbortSignal.timeout(1000) });
      const body = await response.text();
      if (response.status === 200 && body === "ok") return performance.now() - started;
    } catch {
      // The listener is not ready yet.
    }
    await sleep(20);
  }
  throw new Error(`server did not answer /health in ${STARTUP_TIMEOUT_MS}ms: ${logs.join("").slice(-4000)}`);
}

async function startServer(app, database, uploadDir, port) {
  const launch = commandFor(app, port);
  const logs = [];
  const child = spawn(launch.command, launch.args, {
    cwd: app.dir,
    env: {
      ...process.env,
      ...launch.env,
      FIXTURE_DB: database,
      UPLOAD_DIR: uploadDir,
      PORT: String(port),
    },
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
  });
  child.stdout.on("data", (chunk) => logs.push(chunk.toString()));
  child.stderr.on("data", (chunk) => logs.push(chunk.toString()));
  const coldStartMs = await waitForHealth(port, child, logs);
  return { child, logs, coldStartMs, launch };
}

async function stopServer(server) {
  if (!server || server.child.exitCode !== null) return;
  try {
    server.child.kill();
  } catch {
    // Fall through to taskkill.
  }
  for (let attempt = 0; attempt < 30; attempt++) {
    if (server.child.exitCode !== null) return;
    await sleep(100);
  }
  if (process.platform === "win32") {
    spawnSync("taskkill", ["/PID", String(server.child.pid), "/T", "/F"], { stdio: "ignore" });
  }
}

function peakRssMb(pid) {
  if (process.platform === "win32") {
    const result = spawnSync(
      "powershell.exe",
      [
        "-NoProfile",
        "-Command",
        `(Get-Process -Id ${pid} -ErrorAction Stop).PeakWorkingSet64`,
      ],
      { encoding: "utf8", timeout: 10_000 },
    );
    const value = Number.parseFloat(result.stdout.trim());
    if (result.status === 0 && Number.isFinite(value) && value > 0) return value / (1024 * 1024);
    throw new Error(`could not read peak RSS for ${pid}: ${result.stderr.trim()}`);
  }
  try {
    const status = readFileSync(`/proc/${pid}/status`, "utf8");
    const match = status.match(/^VmHWM:\s+(\d+)\s+kB$/m);
    if (match) return Number(match[1]) / 1024;
  } catch {
    // Fall through.
  }
  throw new Error(`could not read peak RSS for ${pid}`);
}

function runLoadWorker(app, port, tempDir) {
  const specPath = join(tempDir, `${app.name}-load-spec.json`);
  const outputPath = join(tempDir, `${app.name}-load.json`);
  writeFileSync(
    specPath,
    JSON.stringify(
      { app: app.name, port, output: outputPath, counts: LOAD_COUNTS, rates: LOAD_RATES, trials: RUNS },
      null,
      2,
    ),
  );
  return new Promise((resolveWorker, reject) => {
    const child = spawn(process.execPath, [LOAD_WORKER, specPath], {
      cwd: ROOT,
      env: process.env,
      stdio: ["ignore", "inherit", "inherit"],
      windowsHide: true,
    });
    child.once("error", reject);
    child.once("exit", (code, signal) => {
      if (code !== 0) {
        reject(new Error(`load worker for ${app.name} exited with ${code ?? signal}`));
        return;
      }
      try {
        resolveWorker(JSON.parse(readFileSync(outputPath, "utf8")));
      } catch (error) {
        reject(new Error(`cannot read load worker output: ${error.message}`));
      }
    });
  });
}

function median(values) {
  const sorted = [...values].sort((left, right) => left - right);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 0 ? (sorted[middle - 1] + sorted[middle]) / 2 : sorted[middle];
}

function round(value) {
  return Math.round(value * 1000) / 1000;
}

function summarizeFramework(app, raw, rssMb) {
  const workloads = [];
  for (const name of WORKLOAD_NAMES) {
    const trials = raw.trials.filter((trial) => trial.name === name);
    if (trials.length !== RUNS) {
      throw new Error(`${app.name} ${name}: expected ${RUNS} trials, found ${trials.length}`);
    }
    if (trials.some((trial) => trial.failures.length > 0)) {
      throw new Error(`${app.name} ${name}: a load trial had failed requests`);
    }
    workloads.push({
      name,
      p50_ms: round(median(trials.map((trial) => trial.p50_ms))),
      p99_ms: round(median(trials.map((trial) => trial.p99_ms))),
      requests_per_second: round(median(trials.map((trial) => trial.requests_per_second))),
      rss_mb: round(rssMb),
    });
  }
  return {
    name: app.name,
    version: app.version,
    binary_bytes: app.artifact.bytes,
    binary_kind: app.artifact.kind,
    cold_start_ms: round(raw.coldStartMs),
    deploy_steps: app.setupSteps.length,
    setup_steps: app.setupSteps,
    workloads,
  };
}

export async function runBenchmark(options = {}) {
  const only = options.only ? new Set(options.only) : null;
  const apps = APPS.filter((app) => !only || only.has(app.name));
  if (apps.length === 0) throw new Error("no framework selected");

  mkdirSync(RESULTS_DIR, { recursive: true });
  const tempDir = join(os.tmpdir(), `iron-frameworks-${process.pid}-${Date.now()}`);
  mkdirSync(tempDir, { recursive: true });

  try {
    for (const app of apps) {
      if (app.build && !options.skipBuild) {
        console.log(`\n== build ${app.name} ==`);
        shell(app.build[0], app.build[1], ROOT);
      }
      if (app.binary && !existsSync(binaryPath(app))) {
        throw new Error(`${app.name}: missing release binary ${binaryPath(app)}`);
      }
      app.artifact = artifact(app);
    }

    const template = await prepareTemplate(tempDir);
    const raw = {
      fixture: FIXTURE,
      generated_at: new Date().toISOString(),
      run: {
        command: "bun benchmarks/frameworks/run.mjs --run",
        load_worker: "benchmarks/frameworks/load-worker.mjs (separate process)",
        trials: RUNS,
        open_loop: true,
        counts: LOAD_COUNTS,
        offered_rates: LOAD_RATES,
        git_head: output("git", ["rev-parse", "--short", "HEAD"]),
      },
      environments: {
        os: `${os.type()} ${os.release()} (${os.arch()})`,
        cpu: `${os.cpus()[0]?.model ?? "unknown CPU"} (${os.cpus().length} logical)`,
        memory_mb: Math.round(os.totalmem() / (1024 * 1024)),
      },
      frameworks: [],
    };

    const frameworkRows = [];
    for (const app of apps) {
      console.log(`\n== ${app.name} ==`);
      const port = await freePort();
      const database = join(tempDir, `${app.name}.sqlite3`);
      const uploadDir = join(tempDir, `${app.name}-uploads`);
      mkdirSync(uploadDir, { recursive: true });
      copyDatabase(template, database);

      let server;
      try {
        server = await startServer(app, database, uploadDir, port);
        console.log(
          `${app.name} ready on 127.0.0.1:${port} in ${server.coldStartMs.toFixed(1)} ms`,
        );
        const load = await runLoadWorker(app, port, tempDir);
        const rssMb = peakRssMb(server.child.pid);
        const summary = summarizeFramework(
          app,
          { ...load, coldStartMs: server.coldStartMs },
          rssMb,
        );
        const uploads = readdirSync(uploadDir).filter((name) => {
          try {
            return statSync(join(uploadDir, name)).size === 1024 * 1024;
          } catch {
            return false;
          }
        });
        if (uploads.length === 0) throw new Error(`${app.name}: no 1 MiB upload file was saved`);
        frameworkRows.push(summary);
        raw.frameworks.push({
          ...summary,
          port,
          database,
          upload_dir: uploadDir,
          one_mib_uploads_saved: uploads.length,
          command: `${server.launch.command} ${server.launch.args.join(" ")}`.trim(),
          logs: server.logs.join("").slice(-20_000),
          load,
        });
        console.log(
          `${app.name}: peak RSS ${rssMb.toFixed(1)} MiB, ${uploads.length} upload file(s), ` +
            `${load.trials.length} raw trials`,
        );
      } finally {
        await stopServer(server);
      }
    }

    const runtime = [
      output("rustc", ["--version"]) || "Rust",
      output("ruby", ["--version"]) || "Ruby",
      (() => {
        const version = output("ruby", ["-e", "require 'rails'; print Rails.version"]);
        return version ? `Rails ${version}` : "Rails";
      })(),
      process.versions.bun ? `Bun ${process.versions.bun}` : `Node ${process.version}`,
    ].join("; ");

    const environment = {
      os: raw.environments.os,
      cpu: raw.environments.cpu,
      runtime,
      database: `SQLite ${output("ruby", ["-e", "require 'sqlite3'; print SQLite3::SQLITE_VERSION"]) || "3.x"}`,
      runs: RUNS,
    };
    const summary = {
      schema_version: 1,
      example: false,
      fixture: FIXTURE,
      environment,
      frameworks: frameworkRows,
    };
    raw.environment = environment;

    const date = new Date().toISOString().slice(0, 10);
    const summaryPath = join(RESULTS_DIR, `${date}-frameworks.json`);
    const rawPath = join(RESULTS_DIR, `${date}-frameworks-raw.json`);
    writeFileSync(summaryPath, `${JSON.stringify(summary, null, 2)}\n`);
    writeFileSync(rawPath, `${JSON.stringify(raw, null, 2)}\n`);
    console.log(`\nsummary: ${relative(ROOT, summaryPath)}`);
    console.log(`raw:     ${relative(ROOT, rawPath)}`);
    return { summaryPath, rawPath, summary };
  } finally {
    if (!options.keep) rmSync(tempDir, { recursive: true, force: true });
    else console.log(`kept temporary files in ${tempDir}`);
  }
}
