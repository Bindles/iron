import { describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { BUDGETS, BUDGETED_STAGES } from "./budgets.mjs";
import { documentedBudgets, validateResult } from "./gate.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "..", "..");
const markdown = readFileSync(join(repoRoot, "PERFORMANCE_BUDGET.md"), "utf8");

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
}

const round1 = (value) => Math.round(value * 10) / 10;

function summarize(stage, trials) {
  const values = trials.map((trial) => trial[stage]).filter((value) => value !== null);
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const medianMs = round1(median(values));
  const budget =
    stage === "dom_update_ms" || stage === "paint_two_frames_ms" ? null : BUDGETS[stage];
  return {
    budget_ms: budget,
    median_ms: medianMs,
    min_ms: round1(sorted[0]),
    max_ms: round1(sorted[sorted.length - 1]),
    within_budget: budget === null ? null : medianMs <= budget,
    trials_ms: values,
  };
}

// A synthetic clean result with the same shape as measure.mjs output.
function makeResult(overrides = {}) {
  const stages = {
    detect_ms: [8, 9, 8, 7, 8, 7, 8],
    rebuild_ms: [172, 173, 174, 174, 188, 172, 190],
    swap_warm_first_request_ms: [3.4, 3.4, 4.2, 3.6, 3.5, 4.9, 3.2],
    dom_update_ms: [4, 4, 2, 4, 4, 3, 4],
    paint_ms: [15, 14, 16, 15, 15, 14, 16],
    paint_two_frames_ms: [31, 30, 32, 30, 31, 30, 32],
  };
  const trials = stages.detect_ms.map((detect, index) => {
    const rebuild = stages.rebuild_ms[index];
    const swap = stages.swap_warm_first_request_ms[index];
    const paint = stages.paint_ms[index];
    return {
      trial: index + 1,
      edition: `synthetic-${index + 1}`,
      detect_ms: detect,
      rebuild_ms: rebuild,
      swap_warm_first_request_ms: swap,
      dom_update_ms: stages.dom_update_ms[index],
      paint_ms: paint,
      paint_two_frames_ms: stages.paint_two_frames_ms[index],
      total_ms: round1(detect + rebuild + swap + paint),
    };
  });
  const measurements = {};
  for (const stage of [...BUDGETED_STAGES, "dom_update_ms", "paint_two_frames_ms"]) {
    measurements[stage] = summarize(stage, trials);
  }
  return {
    schema: 1,
    app: "examples/reference",
    commit: "0123456789abcdef0123456789abcdef01234567",
    dirty: false,
    budgets_ms: { ...BUDGETS },
    checks: {
      old_generation_serves: { passed: true },
      failed_build_keeps_old: { passed: true },
    },
    measurements,
    trials,
    ...overrides,
  };
}

function runGate(args) {
  return spawnSync(process.execPath, [join(here, "gate.mjs"), ...args], {
    cwd: repoRoot,
    encoding: "utf8",
    windowsHide: true,
  });
}

describe("reload budget gate", () => {
  test("the documented budgets match budgets.mjs", () => {
    const documented = documentedBudgets(markdown);
    expect(documented.missing).toEqual([]);
    expect(documented.budgets).toEqual(BUDGETS);
  });

  test("a clean recorded run inside the budget passes", () => {
    const check = validateResult(makeResult(), { markdown });
    expect(check.failures).toEqual([]);
    expect(check.ok).toBe(true);
    expect(check.rows.every((row) => row.ok)).toBe(true);
  });

  test("a deliberately slow run fails on the slow stages", () => {
    const slow = makeResult();
    for (const trial of slow.trials) {
      trial.rebuild_ms = 420;
      trial.total_ms = round1(
        trial.detect_ms + trial.rebuild_ms + trial.swap_warm_first_request_ms + trial.paint_ms,
      );
    }
    for (const stage of ["rebuild_ms", "total_ms"]) {
      slow.measurements[stage] = summarize(stage, slow.trials);
    }
    const check = validateResult(slow, { markdown });
    expect(check.ok).toBe(false);
    const over = check.failures.filter((item) => item.code === "over_budget").map((item) => item.message);
    expect(over).toContain("rebuild_ms 420.0 ms > 200 ms");
    expect(over.some((message) => message.startsWith("total_ms "))).toBe(true);
    expect(check.rows.find((row) => row.stage === "paint_ms").ok).toBe(true);
  });

  test("a slow paint run fails the paint budget", () => {
    const slow = makeResult();
    for (const trial of slow.trials) {
      trial.paint_ms = 27;
      trial.total_ms = round1(
        trial.detect_ms + trial.rebuild_ms + trial.swap_warm_first_request_ms + trial.paint_ms,
      );
    }
    for (const stage of ["paint_ms", "total_ms"]) {
      slow.measurements[stage] = summarize(stage, slow.trials);
    }
    const check = validateResult(slow, { markdown });
    expect(check.ok).toBe(false);
    expect(check.failures.some((item) => item.message === "paint_ms 27.0 ms > 20 ms")).toBe(true);
  });

  test("an estimated median that differs from the raw trials is rejected", () => {
    const edited = makeResult();
    edited.measurements.paint_ms.median_ms = 14;
    edited.measurements.paint_ms.within_budget = true;
    const check = validateResult(edited, { markdown });
    expect(check.ok).toBe(false);
    expect(
      check.failures.some(
        (item) => item.code === "invalid" && item.message.includes("paint_ms median_ms=14"),
      ),
    ).toBe(true);
  });

  test("trials_ms must match the raw trial rows", () => {
    const edited = makeResult();
    edited.measurements.rebuild_ms.trials_ms[0] = 99;
    const check = validateResult(edited, { markdown });
    expect(check.ok).toBe(false);
    expect(
      check.failures.some(
        (item) => item.code === "invalid" && item.message.includes("rebuild_ms trials_ms[0]"),
      ),
    ).toBe(true);
  });

  test("a missing budgets object, string trials and a tampered total are rejected", () => {
    const noBudgets = makeResult();
    delete noBudgets.budgets_ms;
    expect(
      validateResult(noBudgets, { markdown }).failures.some((item) =>
        item.message.includes("no budgets_ms object"),
      ),
    ).toBe(true);

    const stringTrial = makeResult();
    stringTrial.measurements.rebuild_ms.trials_ms[0] = "172";
    expect(
      validateResult(stringTrial, { markdown }).failures.some((item) =>
        item.message.includes("rebuild_ms trials_ms[0] is missing or not a number"),
      ),
    ).toBe(true);

    const tampered = makeResult();
    for (const trial of tampered.trials) trial.total_ms = 42;
    tampered.measurements.total_ms = summarize("total_ms", tampered.trials);
    const check = validateResult(tampered, { markdown });
    expect(check.ok).toBe(false);
    expect(
      check.failures.some((item) => item.message.includes("total_ms=42 does not match the stage sum")),
    ).toBe(true);
  });

  test("budget drift between the result, the table and the document is rejected", () => {
    const drifted = makeResult({ budgets_ms: { ...BUDGETS, paint_ms: 30 } });
    expect(
      validateResult(drifted, { markdown }).failures.some((item) =>
        item.message.includes("recorded budgets_ms.paint_ms"),
      ),
    ).toBe(true);

    const changedDoc = markdown.replace(
      "| Reload paint | same harness | 20 ms |",
      "| Reload paint | same harness | 30 ms |",
    );
    expect(changedDoc).not.toEqual(markdown);
    const docCheck = validateResult(makeResult(), { markdown: changedDoc });
    expect(docCheck.ok).toBe(false);
    expect(
      docCheck.failures.some(
        (item) => item.message.includes("PERFORMANCE_BUDGET.md lists paint_ms=30") ,
      ),
    ).toBe(true);
  });

  test("dirty trees, skipped paint and missing safety checks are rejected", () => {
    const dirty = validateResult(makeResult({ dirty: true }), { markdown });
    expect(dirty.ok).toBe(false);
    expect(dirty.failures.some((item) => item.message.includes("dirty tree"))).toBe(true);

    const skippedPaint = makeResult();
    for (const trial of skippedPaint.trials) {
      trial.paint_ms = null;
      trial.paint_two_frames_ms = null;
      trial.dom_update_ms = null;
      trial.total_ms = round1(
        trial.detect_ms + trial.rebuild_ms + trial.swap_warm_first_request_ms,
      );
    }
    for (const stage of ["paint_ms", "paint_two_frames_ms", "dom_update_ms", "total_ms"]) {
      skippedPaint.measurements[stage] = summarize(stage, skippedPaint.trials);
    }
    const paintCheck = validateResult(skippedPaint, { markdown });
    expect(paintCheck.ok).toBe(false);
    expect(paintCheck.failures.some((item) => item.message.includes("paint_ms"))).toBe(true);
    expect(paintCheck.failures.some((item) => item.message.includes("Total"))).toBe(false);

    const unchecked = makeResult({ checks: undefined });
    const uncheckedResult = validateResult(unchecked, { markdown });
    expect(uncheckedResult.ok).toBe(false);
    expect(uncheckedResult.failures.some((item) => item.message.includes("no safety checks"))).toBe(true);
  });

  test("the CI reload job runs the live benchmark on Windows GNU", () => {
    const workflow = readFileSync(join(repoRoot, ".github/workflows/ci.yml"), "utf8")
      .replaceAll("\r\n", "\n");
    const reloadJob = workflow
      .split(/\n(?=  [a-zA-Z0-9_-]+:\n)/)
      .find((block) => block.startsWith("  reload:\n"));
    expect(reloadJob).toBeDefined();
    expect(reloadJob).toContain("runs-on: windows-latest");
    expect(reloadJob).toContain("RUSTUP_TOOLCHAIN: stable-x86_64-pc-windows-gnu");
    expect(reloadJob).toContain("mingw-w64-x86_64-gcc");
    expect(reloadJob).toContain("gate.mjs --run");
    expect(reloadJob).toContain("--playwright-dir");
    expect(reloadJob).toContain("upload-artifact");
  });

  test("the command exits 0 for a passing run and 1 for a slow run", () => {
    const dir = mkdtempSync(join(tmpdir(), "reload-gate-test-"));
    try {
      const passPath = join(dir, "pass.json");
      const slowPath = join(dir, "slow.json");
      const reportPath = join(dir, "report.json");
      writeFileSync(passPath, JSON.stringify(makeResult(), null, 2));
      const slow = makeResult();
      for (const trial of slow.trials) {
        trial.paint_ms = 31;
        trial.total_ms = round1(
          trial.detect_ms + trial.rebuild_ms + trial.swap_warm_first_request_ms + trial.paint_ms,
        );
      }
      for (const stage of ["paint_ms", "total_ms"]) {
        slow.measurements[stage] = summarize(stage, slow.trials);
      }
      writeFileSync(slowPath, JSON.stringify(slow, null, 2));

      const pass = runGate(["--result", passPath, "--json", reportPath]);
      expect(pass.status).toBe(0);
      expect(pass.stdout).toContain("reload budget passed");
      const report = JSON.parse(readFileSync(reportPath, "utf8"));
      expect(report.ok).toBe(true);

      const latest = runGate(["--latest"]);
      expect(latest.status).toBe(0);
      expect(latest.stdout).toContain("clean tree: true");
      expect(latest.stdout).toContain("reload budget passed");

      const fail = runGate(["--result", slowPath]);
      expect(fail.status).toBe(1);
      expect(fail.stdout).toContain("reload budget FAILED");
      expect(fail.stdout).toContain("paint_ms 31.0 ms > 20 ms");
      expect(fail.stdout).toContain("OVER");

      const usage = runGate([]);
      expect(usage.status).toBe(2);

      const failedRun = runGate(["--run", "--trials", "0"]);
      expect(failedRun.status).toBe(2);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
