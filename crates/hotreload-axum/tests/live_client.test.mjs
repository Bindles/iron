// The browser client's pure plan table, checked against the same fixture as
// hotreload_plan::client_step in Rust. Run with:
//   bun test crates/hotreload-axum/tests/live_client.test.mjs

import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const { planStatus } = require("../src/live.js");
const fixture = JSON.parse(
  readFileSync(fileURLToPath(new URL("./live_plan_cases.json", import.meta.url)), "utf8"),
);

describe("client plan matches the shared fixture", () => {
  for (const testCase of fixture.cases) {
    test(testCase.name, () => {
      const plan = planStatus(testCase.seen, testCase.status, testCase.styles_swappable);
      expect(plan.seen).toBe(testCase.expect.seen);
      expect(plan.action).toBe(testCase.expect.action);
      if ("generation" in testCase.expect) {
        expect(plan.generation).toBe(testCase.expect.generation);
      }
      if (testCase.expect.action === "building") {
        expect(plan.last_build_ms ?? null).toBe(testCase.expect.last_build_ms);
      }
    });
  }

  test("the fixture covers every client action", () => {
    const covered = new Set(fixture.cases.map((testCase) => testCase.expect.action));
    for (const action of fixture.actions) {
      expect(covered.has(action)).toBe(true);
    }
  });
});

describe("live.js loads without a DOM", () => {
  test("the module exports the plan and does not start browser work", () => {
    expect(typeof planStatus).toBe("function");
    const plan = planStatus(null, { generation: 2, mode: "reload" }, false);
    expect(plan).toEqual({ seen: 2, action: "idle" });
  });
});
