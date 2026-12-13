#!/usr/bin/env node
// Separate-process load driver for the crud-auth-upload-v1 fixture.
//
// The server and this process are always different processes. The driver keeps
// sessions and CSRF tokens, warms each route, then runs every workload at a
// fixed open-loop rate. It writes raw samples to the output file named in the
// spec; the orchestrator never measures HTTP latency itself.

import http from "node:http";
import { readFileSync, writeFileSync } from "node:fs";
import { performance } from "node:perf_hooks";
import { LOAD_COUNTS, LOAD_RATES, WORKLOADS, WORKLOAD_NAMES } from "./workloads.mjs";

const spec = JSON.parse(readFileSync(process.argv[2], "utf8"));
const port = spec.port;
const host = "127.0.0.1";
const USER_EMAIL = "bench@example.com";
const USER_PASSWORD = "fixture-password";
const ONE_MIB = 1024 * 1024;
const UPLOAD_BOUNDARY = "fixture-upload-boundary-20261213";

const counts = { ...LOAD_COUNTS, ...(spec.counts ?? {}) };
const rates = { ...LOAD_RATES, ...(spec.rates ?? {}) };
const trials = spec.trials ?? 3;
const agent = new http.Agent({ keepAlive: true, maxSockets: 128 });

const sleep = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));

class Client {
  constructor() {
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
    return request(method, path, body, contentType, this);
  }

  async get(path) {
    return this.request("GET", path);
  }
}

function request(method, path, body, contentType, client) {
  return new Promise((resolve, reject) => {
    const headers = {};
    const cookie = client?.cookieHeader();
    if (cookie) headers.cookie = cookie;
    if (body !== undefined && body !== null) {
      headers["content-length"] = Buffer.byteLength(body);
      if (contentType) headers["content-type"] = contentType;
    }
    const started = performance.now();
    const req = http.request({ host, port, method, path, headers, agent }, (response) => {
      const chunks = [];
      response.on("data", (chunk) => chunks.push(chunk));
      response.on("end", () => {
        if (client) client.absorb(response.headers);
        resolve({
          status: response.statusCode,
          headers: response.headers,
          body: Buffer.concat(chunks),
          latency: performance.now() - started,
        });
      });
    });
    req.on("error", (error) => reject(error));
    req.setTimeout(60_000, () => req.destroy(new Error(`${method} ${path} timed out`)));
    if (body !== undefined && body !== null) req.write(body);
    req.end();
  });
}

function tokenFromHtml(html) {
  const text = html.toString("utf8");
  const patterns = [
    /name=["']authenticity_token["'][^>]*value=["']([^"']+)["']/i,
    /value=["']([^"']+)["'][^>]*name=["']authenticity_token["']/i,
  ];
  for (const pattern of patterns) {
    const match = text.match(pattern);
    if (match) return match[1];
  }
  throw new Error("a form did not contain an authenticity_token field");
}

function formBody(fields) {
  return new URLSearchParams(fields).toString();
}

function assertStatus(result, expected, what) {
  if (result.status !== expected) {
    const body = result.body.toString("utf8").slice(0, 300).replace(/\s+/g, " ");
    throw new Error(`${what} returned ${result.status}, expected ${expected}: ${body}`);
  }
}

async function openSignInSession() {
  const client = new Client();
  const form = await client.get("/sign-in");
  assertStatus(form, 200, "GET /sign-in");
  return { client, token: tokenFromHtml(form.body) };
}

async function signIn() {
  const { client, token } = await openSignInSession();
  const response = await client.request(
    "POST",
    "/sign-in",
    formBody({ email: USER_EMAIL, password: USER_PASSWORD, authenticity_token: token }),
    "application/x-www-form-urlencoded",
  );
  assertStatus(response, 303, "POST /sign-in");
  const posts = await client.get("/posts");
  assertStatus(posts, 200, "GET /posts after sign-in");
  return { client, token: tokenFromHtml(posts.body) };
}

function uploadBody(token) {
  const head = Buffer.from(
    `--${UPLOAD_BOUNDARY}\r\n` +
      `Content-Disposition: form-data; name="authenticity_token"\r\n\r\n` +
      `${token}\r\n` +
      `--${UPLOAD_BOUNDARY}\r\n` +
      `Content-Disposition: form-data; name="file"; filename="fixture.bin"\r\n` +
      `Content-Type: application/octet-stream\r\n\r\n`,
  );
  const bytes = Buffer.alloc(ONE_MIB, 0x61);
  const tail = Buffer.from(`\r\n--${UPLOAD_BOUNDARY}--\r\n`);
  return Buffer.concat([head, bytes, tail]);
}

function requestSpecs(name, session) {
  const config = WORKLOADS[name];
  if (name === "sign-in") {
    return session.signInRequests;
  }
  if (name === "write") {
    return Array.from({ length: counts[name] }, (_, index) => ({
      method: "POST",
      path: "/posts",
      body: Buffer.from(
        formBody({
          title: `Fixture write ${index + 1}`,
          body: `Body for fixture write ${index + 1}.`,
          published: "1",
          authenticity_token: session.token,
        }),
      ),
      contentType: "application/x-www-form-urlencoded",
    }));
  }
  if (name === "upload") {
    return Array.from({ length: counts[name] }, () => ({
      method: "POST",
      path: "/uploads",
      body: uploadBody(session.token),
      contentType: `multipart/form-data; boundary=${UPLOAD_BOUNDARY}`,
    }));
  }
  return Array.from({ length: counts[name] }, () => ({ method: config.method, path: config.path }));
}

async function prepareSignInRequests(count) {
  const requests = [];
  for (let index = 0; index < count; index++) {
    const { client, token } = await openSignInSession();
    requests.push({
      client,
      method: "POST",
      path: "/sign-in",
      body: Buffer.from(
        formBody({
          email: USER_EMAIL,
          password: USER_PASSWORD,
          authenticity_token: token,
        }),
      ),
      contentType: "application/x-www-form-urlencoded",
    });
  }
  return requests;
}

function percentile(values, fraction) {
  const sorted = [...values].sort((left, right) => left - right);
  const rank = Math.max(1, Math.ceil(fraction * sorted.length));
  return sorted[Math.min(sorted.length - 1, rank - 1)];
}

async function runLoad(name, specs) {
  const interval = 1000 / rates[name];
  const expected = WORKLOADS[name].expected;
  const started = performance.now();
  const pending = [];
  const statuses = [];
  const failures = [];

  for (let index = 0; index < specs.length; index++) {
    const due = started + index * interval;
    const wait = due - performance.now();
    if (wait > 0) await sleep(wait);
    const item = specs[index];
    const client = item.client ?? (name === "sign-in" ? undefined : sessions[name].client);
    pending.push(
      request(item.method, item.path, item.body, item.contentType, client)
        .then((result) => {
          statuses.push(result.status);
          if (result.status !== expected) {
            failures.push({ index, status: result.status, latency_ms: result.latency });
          }
          return result;
        })
        .catch((error) => {
          failures.push({ index, error: String(error) });
          return { latency: 0, status: null };
        }),
    );
  }

  const responses = await Promise.all(pending);
  const elapsed = performance.now() - started;
  const latencies = responses.filter((result) => result.status !== null).map((result) => result.latency);
  const successes = statuses.filter((status) => status === expected).length;
  if (latencies.length === 0) throw new Error(`${name}: no responses`);
  if (failures.length > 0) {
    throw new Error(`${name}: ${failures.length} request(s) failed; first ${JSON.stringify(failures[0])}`);
  }
  return {
    name,
    requests: specs.length,
    successes,
    failures,
    offered_rate: rates[name],
    duration_ms: elapsed,
    p50_ms: percentile(latencies, 0.5),
    p99_ms: percentile(latencies, 0.99),
    requests_per_second: successes / (elapsed / 1000),
    latencies_ms: latencies,
  };
}

async function warmUp() {
  const steps = [];
  const publicClient = new Client();
  const browse = await publicClient.get("/posts");
  assertStatus(browse, 200, "warm-up GET /posts");
  steps.push("GET /posts");
  const read = await publicClient.get("/posts/7");
  assertStatus(read, 200, "warm-up GET /posts/7");
  steps.push("GET /posts/7");
  const auth = await signIn();
  steps.push("POST /sign-in");
  const write = await auth.client.request(
    "POST",
    "/posts",
    formBody({ title: "Warm-up write", body: "Warm-up body", published: "1", authenticity_token: auth.token }),
    "application/x-www-form-urlencoded",
  );
  assertStatus(write, 303, "warm-up POST /posts");
  steps.push("POST /posts");
  const upload = await auth.client.request(
    "POST",
    "/uploads",
    uploadBody(auth.token),
    `multipart/form-data; boundary=${UPLOAD_BOUNDARY}`,
  );
  assertStatus(upload, 303, "warm-up POST /uploads");
  steps.push("POST /uploads");
  return { steps, auth };
}

const sessions = {};

async function main() {
  const output = {
    app: spec.app,
    port,
    started_at: new Date().toISOString(),
    counts,
    rates,
    trials: [],
    warmup: null,
  };
  const warm = await warmUp();
  output.warmup = warm.steps;
  sessions.browse = await signIn();
  sessions.read = sessions.browse;
  sessions.write = sessions.browse;
  sessions.upload = sessions.browse;

  for (let trial = 1; trial <= trials; trial++) {
    for (const name of WORKLOAD_NAMES) {
      if (name === "sign-in") {
        sessions["sign-in"] = {
          signInRequests: await prepareSignInRequests(counts[name]),
        };
      }
      const specs = requestSpecs(name, sessions[name] ?? {});
      const result = await runLoad(name, specs);
      result.trial = trial;
      output.trials.push(result);
      console.error(
        `${spec.app} ${name} trial ${trial}: p50=${result.p50_ms.toFixed(2)}ms ` +
          `p99=${result.p99_ms.toFixed(2)}ms rps=${result.requests_per_second.toFixed(1)}`,
      );
    }
  }
  output.completed_at = new Date().toISOString();
  writeFileSync(spec.output, JSON.stringify(output, null, 2));
}

main()
  .catch((error) => {
    console.error(`load worker failed: ${error.stack ?? error}`);
    process.exitCode = 1;
  })
  .finally(() => agent.destroy());
