#!/usr/bin/env node
// Measure cold start and DB-backed request latency of the iron fixture app
// (`crud-auth-upload-v1`) on this host.
//
//   node benchmarks/frameworks/fixture/iron-budget.mjs [options]
//
// This is the budget gate's narrow version of the cross-framework scoreboard:
// same fixture, same SQLite seed, same server binary, same cold-start
// definition (spawn to first 200 `ok` from /health) and the same fixed-rate
// browse/read load workers. It runs only the iron app and needs no Rails or
// Bun; the fixture database is created with Node's built-in `node:sqlite`.
//
// Options:
//   --bin PATH          release fixture server binary
//   --json PATH         write the raw measurements as JSON
//   --cold-trials N     cold-start spawns (default 5)
//   --trials N          load trials per workload (default 3)
//   --requests N        requests per trial (default 100)
//   --rate N            offered requests per second (default 400)
//   -h, --help          show this text

import { spawn, spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import { dirname, join, resolve } from "node:path";
import { performance } from "node:perf_hooks";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(HERE, "../../..");
const SCHEMA_SQL = join(HERE, "schema.sql");
const APP_DIR = join(HERE, "../apps/iron");
const EXE = process.platform === "win32" ? ".exe" : "";
const DEFAULT_BIN = join(APP_DIR, "target", "release", `iron-fixture-server${EXE}`);
const FIXTURE = "crud-auth-upload-v1";
const USER_EMAIL = "bench@example.com";
const USER_PASSWORD = "fixture-password";
const HEALTH_POLL_MS = 20;
const STARTUP_TIMEOUT_MS = 60_000;
const WORKLOADS = {
  browse: { method: "GET", path: "/posts", expected: 200 },
  read: { method: "GET", path: "/posts/7", expected: 200 },
};

const sleep = (milliseconds) => new Promise((resolveSleep) => setTimeout(resolveSleep, milliseconds));

function usage() {
  console.log(`iron fixture budget

usage: node benchmarks/frameworks/fixture/iron-budget.mjs [options]

options:
  --bin PATH          release fixture server binary (default: ${DEFAULT_BIN})
  --json PATH         write the raw measurements as JSON
  --cold-trials N     cold-start spawns (default 5)
  --trials N          load trials per workload (default 3)
  --requests N        requests per trial (default 100)
  --rate N            offered requests per second (default 400)
  -h, --help          show this text`);
}

function parseArgs(argv) {
  const options = {
    bin: DEFAULT_BIN,
    json: null,
    coldTrials: 5,
    trials: 3,
    requests: 100,
    rate: 400,
  };
  const positiveInt = (name, value) => {
    const number = Number(value);
    if (!Number.isInteger(number) || number < 1) {
      throw new Error(`${name} needs a positive integer`);
    }
    return number;
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const take = () => {
      const value = argv[index + 1];
      if (value === undefined) throw new Error(`${arg} needs a value`);
      index += 1;
      return value;
    };
    switch (arg) {
      case "--bin":
        options.bin = take();
        break;
      case "--json":
        options.json = take();
        break;
      case "--cold-trials":
        options.coldTrials = positiveInt(arg, take());
        break;
      case "--trials":
        options.trials = positiveInt(arg, take());
        break;
      case "--requests":
        options.requests = positiveInt(arg, take());
        break;
      case "--rate":
        options.rate = positiveInt(arg, take());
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

function prepareTemplate(tempDir) {
  const template = join(tempDir, "fixture-template.sqlite3");
  const database = new DatabaseSync(template);
  database.exec(readFileSync(SCHEMA_SQL, "utf8"));
  database.exec("PRAGMA wal_checkpoint(TRUNCATE);");
  database.close();
  return template;
}

function copyDatabase(template, destination) {
  copyFileSync(template, destination);
  for (const suffix of ["-wal", "-shm"]) rmSync(`${destination}${suffix}`, { force: true });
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
    await sleep(HEALTH_POLL_MS);
  }
  throw new Error(`server did not answer /health in ${STARTUP_TIMEOUT_MS}ms: ${logs.join("").slice(-4000)}`);
}

async function startServer(bin, database, uploadDir, port) {
  const logs = [];
  const child = spawn(bin, [], {
    cwd: APP_DIR,
    env: { ...process.env, FIXTURE_DB: database, UPLOAD_DIR: uploadDir, PORT: String(port) },
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
  });
  child.stdout.on("data", (chunk) => logs.push(chunk.toString()));
  child.stderr.on("data", (chunk) => logs.push(chunk.toString()));
  const coldStartMs = await waitForHealth(port, child, logs);
  return { child, logs, coldStartMs };
}

async function stopServer(server) {
  if (!server || server.child.exitCode !== null) return;
  try {
    server.child.kill();
  } catch {
    // Fall through to taskkill.
  }
  for (let attempt = 0; attempt < 30; attempt += 1) {
    if (server.child.exitCode !== null) return;
    await sleep(100);
  }
  if (process.platform === "win32") {
    spawnSync("taskkill", ["/PID", String(server.child.pid), "/T", "/F"], { stdio: "ignore" });
  }
}

const agent = new http.Agent({ keepAlive: true, maxSockets: 128 });

class Client {
  constructor(port) {
    this.port = port;
    this.cookies = new Map();
  }

  cookieHeader() {
    return [...this.cookies.entries()].map(([name, value]) => `${name}=${value}`).join("; ");
  }

  absorb(headers) {
    let values = headers["set-cookie"];
    if (!values) return;
    if (!Array.isArray(values)) values = [values];
    for (const line of values) {
      const pair = String(line).split(";", 1)[0];
      const separator = pair.indexOf("=");
      if (separator > 0) this.cookies.set(pair.slice(0, separator), pair.slice(separator + 1));
    }
  }

  request(method, path, body, contentType) {
    return new Promise((resolveRequest, reject) => {
      const headers = {};
      const cookie = this.cookieHeader();
      if (cookie) headers.cookie = cookie;
      if (body !== undefined && body !== null) {
        headers["content-length"] = Buffer.byteLength(body);
        if (contentType) headers["content-type"] = contentType;
      }
      const started = performance.now();
      const req = http.request(
        { host: "127.0.0.1", port: this.port, method, path, headers, agent },
        (response) => {
          const chunks = [];
          response.on("data", (chunk) => chunks.push(chunk));
          response.on("end", () => {
            this.absorb(response.headers);
            resolveRequest({
              status: response.statusCode,
              body: Buffer.concat(chunks),
              latency: performance.now() - started,
            });
          });
        },
      );
      req.on("error", reject);
      req.setTimeout(60_000, () => req.destroy(new Error(`${method} ${path} timed out`)));
      if (body !== undefined && body !== null) req.write(body);
      req.end();
    });
  }
}

function tokenFromHtml(html) {
  const text = html.toString("utf8");
  for (const pattern of [
    /name=["']authenticity_token["'][^>]*value=["']([^"']+)["']/i,
    /value=["']([^"']+)["'][^>]*name=["']authenticity_token["']/i,
  ]) {
    const match = text.match(pattern);
    if (match) return match[1];
  }
  throw new Error("a form did not contain an authenticity_token field");
}

function assertStatus(result, expected, what) {
  if (result.status !== expected) {
    const body = result.body.toString("utf8").slice(0, 300).replace(/\s+/g, " ");
    throw new Error(`${what} returned ${result.status}, expected ${expected}: ${body}`);
  }
}

async function signedInClient(port) {
  const client = new Client(port);
  const form = await client.request("GET", "/sign-in");
  assertStatus(form, 200, "GET /sign-in");
  const token = tokenFromHtml(form.body);
  const signIn = await client.request(
    "POST",
    "/sign-in",
    new URLSearchParams({ email: USER_EMAIL, password: USER_PASSWORD, authenticity_token: token }).toString(),
    "application/x-www-form-urlencoded",
  );
  assertStatus(signIn, 303, "POST /sign-in");
  return client;
}

function percentile(values, fraction) {
  const sorted = [...values].sort((left, right) => left - right);
  const rank = Math.max(1, Math.ceil(fraction * sorted.length));
  return sorted[Math.min(sorted.length - 1, rank - 1)];
}

async function runWorkload(client, name, count, rate) {
  const config = WORKLOADS[name];
  const interval = 1000 / rate;
  const started = performance.now();
  const pending = [];
  for (let index = 0; index < count; index += 1) {
    const due = started + index * interval;
    const wait = due - performance.now();
    if (wait > 0) await sleep(wait);
    pending.push(
      client.request(config.method, config.path).then((result) => {
        if (result.status !== config.expected) {
          throw new Error(
            `${config.method} ${config.path} returned ${result.status}, expected ${config.expected}`,
          );
        }
        return result.latency;
      }),
    );
  }
  const latencies = await Promise.all(pending);
  const elapsed = performance.now() - started;
  return {
    requests: count,
    offered_rate: rate,
    duration_ms: elapsed,
    requests_per_second: count / (elapsed / 1000),
    p50_ms: percentile(latencies, 0.5),
    p99_ms: percentile(latencies, 0.99),
    latencies_ms: latencies,
  };
}

function median(values) {
  const sorted = [...values].sort((left, right) => left - right);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  if (!existsSync(options.bin)) {
    throw new Error(
      `fixture server binary is missing: ${options.bin}; build it with ` +
        "`cargo build --release --manifest-path benchmarks/frameworks/apps/iron/Cargo.toml`",
    );
  }
  const tempDir = mkdtempSync(join(os.tmpdir(), "iron-fixture-budget-"));
  const uploadDir = join(tempDir, "uploads");
  mkdirSync(uploadDir, { recursive: true });
  const template = prepareTemplate(tempDir);
  let server = null;
  try {
    const coldTrials = [];
    for (let trial = 1; trial <= options.coldTrials; trial += 1) {
      const database = join(tempDir, `cold-${trial}.sqlite3`);
      copyDatabase(template, database);
      const port = await freePort();
      const running = await startServer(options.bin, database, uploadDir, port);
      coldTrials.push(Number(running.coldStartMs.toFixed(3)));
      server = running;
      await stopServer(server);
      server = null;
    }
    const coldStartMs = median(coldTrials);

    const database = join(tempDir, "load.sqlite3");
    copyDatabase(template, database);
    const port = await freePort();
    server = await startServer(options.bin, database, uploadDir, port);
    const client = await signedInClient(port);
    for (const config of Object.values(WORKLOADS)) {
      const response = await client.request(config.method, config.path);
      assertStatus(response, config.expected, `warm-up ${config.method} ${config.path}`);
    }
    const workloads = {};
    for (const name of Object.keys(WORKLOADS)) {
      const trials = [];
      for (let trial = 1; trial <= options.trials; trial += 1) {
        const result = await runWorkload(client, name, options.requests, options.rate);
        result.trial = trial;
        trials.push(result);
      }
      workloads[name] = {
        p50_ms: median(trials.map((trial) => trial.p50_ms)),
        p99_ms: median(trials.map((trial) => trial.p99_ms)),
        trials,
      };
    }

    const binaryBytes = statSync(options.bin).size;
    const output = {
      app: "iron-fixture-server",
      fixture: FIXTURE,
      binary: options.bin,
      binary_bytes: binaryBytes,
      method: {
        cold_start: "spawn to first 200 ok from GET /health, polled every 20 ms",
        load: `${options.rate} req/s open loop, ${options.requests} requests, ${options.trials} trials, median of trial percentiles`,
      },
      machine: {
        platform: process.platform,
        arch: process.arch,
        release: os.release(),
        cpu: os.cpus()[0]?.model ?? "unknown",
      },
      cold_start_ms: { median: coldStartMs, trials: coldTrials },
      workloads,
    };

    console.log("iron fixture budget (crud-auth-upload-v1)");
    console.log(`binary: ${options.bin} (${binaryBytes} bytes)`);
    console.log(`cold start (spawn to first 200 /health)   ${coldStartMs.toFixed(2)} ms`);
    for (const name of Object.keys(WORKLOADS)) {
      console.log(
        `db fixture ${name} p50 (${WORKLOADS[name].path})   ${workloads[name].p50_ms.toFixed(2)} ms`,
      );
    }
    for (const name of Object.keys(WORKLOADS)) {
      console.log(
        `db fixture ${name} p99 (${WORKLOADS[name].path})   ${workloads[name].p99_ms.toFixed(2)} ms`,
      );
    }
    console.log(`cold start trials: ${coldTrials.map((value) => value.toFixed(2)).join(" ")} ms`);
    if (options.json) {
      mkdirSync(dirname(options.json), { recursive: true });
      writeFileSync(options.json, `${JSON.stringify(output, null, 2)}\n`);
    }
  } finally {
    await stopServer(server);
    agent.destroy();
    rmSync(tempDir, { recursive: true, force: true });
  }
}

main().catch((error) => {
  console.error(`iron-budget: ${error.message}`);
  process.exit(2);
});
