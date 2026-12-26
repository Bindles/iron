#!/usr/bin/env node
// Passkey browser ceremony for the reference app (A2-06).
//
// One run proves the real WebAuthn path in Chromium against the running
// reference application:
//   1. a new account registers with email and password and is signed in;
//   2. the signed-in account enrolls a passkey through
//      `navigator.credentials.create`, using a Chromium CDP virtual
//      authenticator over the built-in passkey pages;
//   3. the account signs out;
//   4. the account signs back in with `navigator.credentials.get` and the
//      passkey, and the signed-in account page shows the account again.
//
// Build the reference app first, then pass its binary:
//   cargo build -p reference
//   node scripts/passkey-ceremony.mjs --reference target/debug/reference
//
// Usage, against a server you already started with the same origin:
//   node scripts/passkey-ceremony.mjs --base-url http://localhost:3100
//
// Playwright is not a repository dependency. Install it somewhere and point
// `--playwright-dir` at the directory that contains `node_modules`:
//   npm --prefix /tmp/passkey-tools install playwright@1.55.0
//   /tmp/passkey-tools/node_modules/.bin/playwright install chromium
//
// Exit status is 0 only when every step passes. A failure prints the step,
// the last server lines and the observed page, and writes a screenshot when
// possible.

import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const EMAIL_PREFIX = "passkey-ceremony";
const PASSWORD = "correct horse battery staple";
const PASSKEY_NAME = "Ceremony laptop";

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

class GateError extends Error {
  constructor(step, message) {
    super(message);
    this.step = step;
  }
}

function parseArgs(argv) {
  const options = {
    baseUrl: null,
    reference: "target/debug/reference",
    port: 3100,
    timeoutMs: 2 * 60 * 1000,
    stepTimeoutMs: 30 * 1000,
    playwrightDir: ".",
    artifactsDir: ".",
    serverLog: null,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    const value = () => {
      const next = argv[index + 1];
      if (next === undefined || next.startsWith("--")) {
        throw new GateError("args", `${flag} needs a value`);
      }
      index += 1;
      return next;
    };
    switch (flag) {
      case "--base-url":
        options.baseUrl = value().replace(/\/+$/, "");
        break;
      case "--reference":
        options.reference = value();
        break;
      case "--port":
        options.port = Number(value());
        break;
      case "--timeout":
        options.timeoutMs = Number(value());
        break;
      case "--step-timeout":
        options.stepTimeoutMs = Number(value());
        break;
      case "--playwright-dir":
        options.playwrightDir = value();
        break;
      case "--artifacts-dir":
        options.artifactsDir = value();
        break;
      case "--server-log":
        options.serverLog = value();
        break;
      case "--help":
      case "-h":
        console.log(
          "Usage: node scripts/passkey-ceremony.mjs [options]\n\n" +
            "  --base-url URL        attach to a running reference server\n" +
            "  --reference PATH      reference binary to start (default: target/debug/reference)\n" +
            "  --port N              port for the server this script starts (default: 3100)\n" +
            "  --timeout MS          total budget for the first page to appear\n" +
            "  --step-timeout MS     budget for each ceremony step\n" +
            "  --playwright-dir DIR  directory holding node_modules/playwright\n" +
            "  --artifacts-dir DIR   where a failure screenshot is written\n" +
            "  --server-log FILE     also append server output to FILE\n",
        );
        process.exit(0);
        break;
      default:
        throw new GateError("args", `unknown argument ${flag}`);
    }
  }
  if (!Number.isFinite(options.port) || options.port <= 0) {
    throw new GateError("args", "--port must be a positive number");
  }
  if (!Number.isFinite(options.timeoutMs) || options.timeoutMs <= 0) {
    throw new GateError("args", "--timeout must be a positive number");
  }
  if (!Number.isFinite(options.stepTimeoutMs) || options.stepTimeoutMs <= 0) {
    throw new GateError("args", "--step-timeout must be a positive number");
  }
  return options;
}

async function loadPlaywright(directory) {
  const require = createRequire(resolve(directory, "gate-loader.cjs"));
  let entry;
  try {
    entry = require.resolve("playwright");
  } catch {
    throw new GateError(
      "playwright",
      `playwright is not installed under ${resolve(directory, "node_modules")}. ` +
        "Run: npm --prefix " +
        directory +
        " install playwright@1.55.0 && " +
        directory +
        "/node_modules/.bin/playwright install chromium",
    );
  }
  const module = await import(pathToFileURL(entry).href);
  const playwright = module.chromium ? module : (module.default ?? module);
  if (!playwright.chromium) {
    throw new GateError("playwright", `the module at ${entry} has no chromium export`);
  }
  return playwright;
}

function stopServer(child) {
  if (!child) return;
  if (process.platform === "win32") {
    const killer = spawn("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
    });
    killer.on("error", () => child.kill());
    return;
  }
  try {
    process.kill(-child.pid, "SIGKILL");
  } catch {
    child.kill("SIGKILL");
  }
}

function resolveReference(path) {
  const resolved = resolve(path);
  if (process.platform === "win32" && !resolved.toLowerCase().endsWith(".exe")) {
    const executable = `${resolved}.exe`;
    if (existsSync(executable)) return executable;
  }
  return resolved;
}

function startServer(options, baseUrl, log, tempDir) {
  const referencePath = resolveReference(options.reference);
  const hasSeparator = options.reference.includes("/") || options.reference.includes("\\");
  if (hasSeparator && !existsSync(referencePath)) {
    throw new GateError(
      "server",
      `cannot find ${referencePath}. Build it with "cargo build -p reference" ` +
        "or pass --reference /path/to/reference",
    );
  }
  const database = join(tempDir, "passkey-ceremony.sqlite3");
  const child = spawn(referencePath, [], {
    cwd: process.cwd(),
    env: {
      ...process.env,
      PORT: String(options.port),
      HOST: "localhost",
      IRON_ENV: "test",
      IRON_DATABASE: `sqlite:${database}`,
      REFERENCE_ORIGIN: baseUrl,
    },
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
    detached: process.platform !== "win32",
  });
  const record = (chunk) => {
    for (const line of chunk.toString().split(/\r?\n/)) {
      if (!line.trim()) continue;
      log.push(line);
      if (log.length > 400) log.shift();
      if (options.serverLog) {
        try {
          appendFileSync(options.serverLog, `${line}\n`);
        } catch {
          // A log file that cannot be written must not hide the gate result.
        }
      }
    }
  };
  child.stdout.on("data", record);
  child.stderr.on("data", record);
  child.on("error", (error) => log.push(`reference could not start: ${error.message}`));
  return child;
}

async function waitForHttp(url, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  let last = "no response";
  while (Date.now() < deadline) {
    try {
      const response = await fetch(url, { redirect: "manual" });
      const body = await response.text();
      if (response.status === 200 && body.includes("Reference notes")) return;
      last = `HTTP ${response.status}`;
    } catch (error) {
      last = error.message;
    }
    await sleep(300);
  }
  throw new GateError("server", `${url} did not serve the reference app (${last})`);
}

async function expectText(page, needle, step, description) {
  const text = (await page.locator("body").textContent()) ?? "";
  if (!text.includes(needle)) {
    throw new GateError(step, `${description}. Missing ${JSON.stringify(needle)} in the page.`);
  }
  return text;
}

// Run one WebAuthn creation or assertion in the page. Each call returns the
// standard JSON credential shape webauthn-rs deserializes from `credential`.
async function browserCreateCredential(page, challenge) {
  return page.evaluate(async (challengeResponse) => {
    const fromBase64Url = (value) => {
      const base64 = value.replace(/-/g, "+").replace(/_/g, "/");
      const padded = base64 + "=".repeat((4 - (base64.length % 4)) % 4);
      const binary = atob(padded);
      const bytes = new Uint8Array(binary.length);
      for (let index = 0; index < binary.length; index += 1) {
        bytes[index] = binary.charCodeAt(index);
      }
      return bytes;
    };
    const toBase64Url = (buffer) => {
      const bytes = new Uint8Array(buffer);
      let binary = "";
      for (const byte of bytes) binary += String.fromCharCode(byte);
      return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
    };
    const publicKey = { ...challengeResponse.publicKey };
    publicKey.challenge = fromBase64Url(publicKey.challenge).buffer;
    publicKey.user = {
      ...publicKey.user,
      id: fromBase64Url(publicKey.user.id).buffer,
    };
    if (Array.isArray(publicKey.excludeCredentials)) {
      publicKey.excludeCredentials = publicKey.excludeCredentials.map((item) => ({
        ...item,
        id: fromBase64Url(item.id).buffer,
      }));
    }
    const credential = await navigator.credentials.create({ publicKey });
    if (!credential) throw new Error("navigator.credentials.create returned null");
    return {
      id: credential.id,
      rawId: toBase64Url(credential.rawId),
      response: {
        attestationObject: toBase64Url(credential.response.attestationObject),
        clientDataJSON: toBase64Url(credential.response.clientDataJSON),
      },
      type: credential.type,
      clientExtensionResults:
        typeof credential.getClientExtensionResults === "function"
          ? credential.getClientExtensionResults()
          : {},
    };
  }, challenge);
}

async function browserGetCredential(page, challenge) {
  return page.evaluate(async (challengeResponse) => {
    const fromBase64Url = (value) => {
      const base64 = value.replace(/-/g, "+").replace(/_/g, "/");
      const padded = base64 + "=".repeat((4 - (base64.length % 4)) % 4);
      const binary = atob(padded);
      const bytes = new Uint8Array(binary.length);
      for (let index = 0; index < binary.length; index += 1) {
        bytes[index] = binary.charCodeAt(index);
      }
      return bytes;
    };
    const toBase64Url = (buffer) => {
      const bytes = new Uint8Array(buffer);
      let binary = "";
      for (const byte of bytes) binary += String.fromCharCode(byte);
      return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
    };
    const publicKey = { ...challengeResponse.publicKey };
    publicKey.challenge = fromBase64Url(publicKey.challenge).buffer;
    if (Array.isArray(publicKey.allowCredentials)) {
      publicKey.allowCredentials = publicKey.allowCredentials.map((item) => ({
        ...item,
        id: fromBase64Url(item.id).buffer,
      }));
    }
    const credential = await navigator.credentials.get({ publicKey });
    if (!credential) throw new Error("navigator.credentials.get returned null");
    const response = {
      authenticatorData: toBase64Url(credential.response.authenticatorData),
      clientDataJSON: toBase64Url(credential.response.clientDataJSON),
      signature: toBase64Url(credential.response.signature),
    };
    if (credential.response.userHandle) {
      response.userHandle = toBase64Url(credential.response.userHandle);
    }
    return {
      id: credential.id,
      rawId: toBase64Url(credential.rawId),
      response,
      type: credential.type,
      clientExtensionResults:
        typeof credential.getClientExtensionResults === "function"
          ? credential.getClientExtensionResults()
          : {},
    };
  }, challenge);
}

async function readChallenge(page, step) {
  await page.waitForSelector("pre.codes", { timeout: 15_000 });
  const text = (await page.locator("pre.codes").first().textContent()) ?? "";
  try {
    return JSON.parse(text);
  } catch (error) {
    throw new GateError(step, `the challenge page did not contain JSON: ${error.message}`);
  }
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const log = [];
  const tempDir = mkdtempSync(join(tmpdir(), "iron-passkey-"));
  const baseUrl = options.baseUrl ?? `http://localhost:${options.port}`;
  let server = null;
  let browser = null;
  let page = null;
  let failure = null;
  let currentStep = "setup";
  const email = `${EMAIL_PREFIX}-${Date.now()}-${randomUUID().slice(0, 8)}@example.com`;
  const beginStep = (name) => {
    currentStep = name;
    const started = Date.now();
    console.log(`STEP ${name}`);
    return () => console.log(`PASS ${name} (${Date.now() - started} ms)`);
  };

  try {
    const playwright = await loadPlaywright(resolve(options.playwrightDir));
    if (!options.baseUrl) {
      console.log(`Starting reference app at ${baseUrl}`);
      server = startServer(options, baseUrl, log, tempDir);
    }
    await waitForHttp(`${baseUrl}/`, options.timeoutMs);

    browser = await playwright.chromium.launch({ headless: true });
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    page = await context.newPage();
    page.setDefaultTimeout(options.stepTimeoutMs);

    // A Chromium virtual authenticator is the only WebAuthn device this test
    // needs. It is internal, CTAP2, user-verified, with a resident key, and it
    // answers presence prompts automatically.
    const cdp = await context.newCDPSession(page);
    await cdp.send("WebAuthn.enable");
    const authenticator = await cdp.send("WebAuthn.addVirtualAuthenticator", {
      options: {
        protocol: "ctap2",
        transport: "internal",
        hasResidentKey: true,
        hasUserVerification: true,
        isUserVerified: true,
        automaticPresenceSimulation: true,
      },
    });
    if (!authenticator.authenticatorId) {
      throw new GateError("webauthn", "Chromium did not create a virtual authenticator");
    }

    let done = beginStep("register-password-account");
    await page.goto(`${baseUrl}/auth/register`, { waitUntil: "domcontentloaded" });
    await expectText(page, "Create your account", currentStep, "register page did not render");
    await page.locator('input[name="email"]').fill(email);
    await page.locator('input[name="password"]').fill(PASSWORD);
    await page.locator('input[name="password_confirmation"]').fill(PASSWORD);
    await Promise.all([
      page.waitForURL((url) => url.pathname === "/", { timeout: options.stepTimeoutMs }),
      page.locator('form[action="/auth/register"] button[type="submit"]').click(),
    ]);
    await page.goto(`${baseUrl}/auth/account`, { waitUntil: "domcontentloaded" });
    await expectText(page, email, currentStep, "registration did not sign in the new account");
    await expectText(page, "Manage passkeys", currentStep, "the account page has no passkey link");
    done();

    done = beginStep("enroll-passkey");
    await page.goto(`${baseUrl}/auth/passkeys`, { waitUntil: "domcontentloaded" });
    await expectText(page, "Add a passkey", currentStep, "the passkey page did not render");
    await expectText(page, "No passkeys yet", currentStep, "the new account already has a passkey");
    await page
      .locator('form[action="/auth/passkeys/register/start"] input[name="name"]')
      .fill(PASSKEY_NAME);
    await Promise.all([
      page.waitForURL((url) => url.pathname === "/auth/passkeys/register/start", {
        timeout: options.stepTimeoutMs,
      }),
      page
        .locator('form[action="/auth/passkeys/register/start"] button[type="submit"]')
        .click(),
    ]);
    const registerChallenge = await readChallenge(page, currentStep);
    const registerCredential = await browserCreateCredential(page, registerChallenge);
    await page.locator('form[action="/auth/passkeys/register/finish"] input[name="name"]').fill(PASSKEY_NAME);
    await page.locator('textarea[name="credential"]').fill(JSON.stringify(registerCredential));
    await Promise.all([
      page.waitForURL((url) => url.pathname === "/auth/passkeys", {
        timeout: options.stepTimeoutMs,
      }),
      page.locator('form[action="/auth/passkeys/register/finish"] button[type="submit"]').click(),
    ]);
    await expectText(page, PASSKEY_NAME, currentStep, "the enrolled passkey is not listed");
    const passkeyList = await page.evaluate(async () => {
      const response = await fetch("/auth/passkeys", {
        headers: { Accept: "application/json" },
      });
      return response.json();
    });
    if (
      !Array.isArray(passkeyList.passkeys) ||
      passkeyList.passkeys.length !== 1 ||
      passkeyList.passkeys[0].name !== PASSKEY_NAME
    ) {
      throw new GateError(
        currentStep,
        `the passkey list JSON is not the enrolled credential: ${JSON.stringify(passkeyList)}`,
      );
    }
    done();

    done = beginStep("sign-out");
    await page.goto(`${baseUrl}/auth/account`, { waitUntil: "domcontentloaded" });
    await expectText(page, "Signed in as", currentStep, "the account is not signed in before sign-out");
    await Promise.all([
      page.waitForURL((url) => url.pathname === "/auth/login", {
        timeout: options.stepTimeoutMs,
      }),
      page.locator('form[action="/auth/logout"] button[type="submit"]').click(),
    ]);
    await expectText(page, "Welcome back", currentStep, "sign-out did not return to the login page");
    done();

    done = beginStep("sign-in-with-passkey");
    await page.goto(`${baseUrl}/auth/passkeys/sign-in`, { waitUntil: "domcontentloaded" });
    await expectText(page, "Sign in with a passkey", currentStep, "the passkey sign-in page did not render");
    await page.locator('input[name="email"]').fill(email);
    await Promise.all([
      page.waitForURL((url) => url.pathname === "/auth/passkeys/sign-in/start", {
        timeout: options.stepTimeoutMs,
      }),
      page.locator('form[action="/auth/passkeys/sign-in/start"] button[type="submit"]').click(),
    ]);
    const signInChallenge = await readChallenge(page, currentStep);
    const signInCredential = await browserGetCredential(page, signInChallenge);
    await page.locator('textarea[name="credential"]').fill(JSON.stringify(signInCredential));
    await Promise.all([
      page.waitForURL((url) => url.pathname === "/", { timeout: options.stepTimeoutMs }),
      page.locator('form[action="/auth/passkeys/sign-in/finish"] button[type="submit"]').click(),
    ]);
    await page.goto(`${baseUrl}/auth/account`, { waitUntil: "domcontentloaded" });
    await expectText(page, "Signed in as", currentStep, "passkey sign-in did not create a session");
    await expectText(page, email, currentStep, "the passkey session is for the wrong account");
    await expectText(page, "Manage passkeys", currentStep, "the passkey account page has no passkey link");
    done();
  } catch (error) {
    failure = error;
  } finally {
    if (page && failure) {
      try {
        mkdirSync(resolve(options.artifactsDir), { recursive: true });
        const screenshot = resolve(options.artifactsDir, "passkey-ceremony-failure.png");
        await page.screenshot({ path: screenshot, fullPage: false });
        console.error(`screenshot: ${screenshot}`);
        const body = await page.locator("body").textContent().catch(() => "");
        if (body) console.error(`page: ${body.replace(/\s+/g, " ").trim().slice(0, 600)}`);
      } catch {
        // Diagnostics must never replace the real failure.
      }
    }
    if (browser) await browser.close().catch(() => {});
    stopServer(server);
    await sleep(300);
    try {
      rmSync(tempDir, { recursive: true, force: true });
    } catch {
      // A locked SQLite file on Windows is left for the OS temp cleaner.
    }
  }

  if (failure) {
    console.error(`\nFAIL ${failure.step ?? currentStep}: ${failure.message}`);
    if (log.length > 0) {
      console.error("\n--- reference app (last lines) ---");
      for (const line of log.slice(-80)) console.error(line);
    }
    process.exit(1);
  }
  console.log("\nPASS passkey ceremony: enroll, sign out and sign in with a passkey");
  process.exit(0);
}

main().catch((error) => {
  console.error(`FAIL ${error.step ?? "gate"}: ${error.message}`);
  process.exit(1);
});
