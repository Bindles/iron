// Shared-fixture tests for the pure hot-reload decisions. The same
// decisions_cases.json is loaded by the Rust test `decisions.rs`; both the
// shipped live.js functions and hotreload_axum::decisions must agree.

import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const decisions = require("../src/live.js");
const cases = JSON.parse(
  readFileSync(new URL("./decisions_cases.json", import.meta.url), "utf8"),
);

function fakeResponse(entry) {
  return {
    ok: entry.ok,
    url: entry.url ?? "",
    headers: {
      get(name) {
        return String(name).toLowerCase() === "content-type"
          ? (entry.contentType ?? null)
          : null;
      },
    },
  };
}

function changeOptions(raw) {
  const options = {};
  if ("styleSwappable" in raw) options.styleSwappable = raw.styleSwappable;
  if ("routeSkipped" in raw) options.routeSkipped = raw.routeSkipped;
  if ("hasDom" in raw) options.hasDom = raw.hasDom;
  if ("hasBaseline" in raw) options.hasBaseline = raw.hasBaseline;
  if ("baselineReason" in raw) options.baselineReason = raw.baselineReason;
  return options;
}

test("the client reload reason list matches the Rust list and fixture", () => {
  expect(decisions.RELOAD_REASONS).toEqual(cases.reload_reasons);
});

test("changePlan matches every shared fixture case", () => {
  for (const entry of cases.change_plan) {
    expect(
      decisions.changePlan(entry.change, changeOptions(entry.options || {})),
    ).toEqual(entry.expect);
  }
});

test("routeMatches matches every shared fixture case", () => {
  for (const entry of cases.route_matches) {
    expect(decisions.routeMatches(entry.pathname, entry.pattern)).toBe(
      entry.expect,
    );
  }
});

test("baselineGenerationReason matches every shared fixture case", () => {
  for (const entry of cases.baseline_generation_reason) {
    expect(
      decisions.baselineGenerationReason(entry.baseline, entry.current),
    ).toBe(entry.expect);
  }
});

test("responseReason matches every shared fixture case", () => {
  for (const entry of cases.response_reason) {
    expect(
      decisions.responseReason(fakeResponse(entry), entry.pageUrl),
    ).toBe(entry.expect);
  }
});

test("documentPatchDecision matches every shared fixture case", () => {
  for (const entry of cases.document_patch) {
    expect(decisions.documentPatchDecision(entry.facts)).toBe(entry.expect);
  }
});

test("documentPatchReason still applies the full document decision order", () => {
  // The DOM-aware function must now go through the shared decision table.
  expect(decisions.documentPatchReason(null, null)).toBe("missing-document");
});
