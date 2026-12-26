// Regression test for the R14 gate failure at conditional-list-patch: the
// fixture is a real Chromium gate capture from a fresh generated app. The
// gate's own template-content-patch step clicks the counter three more times,
// so the real count before the keyed insert is six, not the stale three.

import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { keyedInsertCheck } from "./browser-gate.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const fixture = JSON.parse(
  readFileSync(
    resolve(root, "crates/hotreload-axum/tests/fixtures/gate-r14-conditional-list-patch.json"),
    "utf8",
  ),
);

describe("browser gate conditional-list-patch regression", () => {
  test("the captured state matches the real six-click count, not the stale three-click count", () => {
    expect(fixture.failedStep).toBe("conditional-list-patch");
    expect(fixture.failingState.count).toBe("Clicked 6 times");
    expect(keyedInsertCheck(fixture.failingState, "Clicked 6 times")).toEqual({ ok: true });
    expect(keyedInsertCheck(fixture.failingState, "Clicked 3 times")).toEqual({
      ok: false,
      error: "expected 6 clicks before the keyed insert, got Clicked 3 times",
    });
  });

  test("a lost click before the keyed insert still fails the precondition", () => {
    const lostClick = { ...fixture.failingState, count: "Clicked 3 times" };
    expect(keyedInsertCheck(lostClick, "Clicked 6 times")).toEqual({
      ok: false,
      error: `unexpected state before the keyed insert: ${JSON.stringify(lostClick)}`,
    });
  });

  test("the capture shows four completed DOM patches and no keyed insert generation", () => {
    const log = fixture.failingState.domPatchLog;
    expect(log).toHaveLength(32);
    const transactions = new Map();
    for (const entry of log) {
      const row = transactions.get(entry.id) ?? [];
      row.push(entry);
      transactions.set(entry.id, row);
    }
    expect([...transactions.keys()]).toEqual([1, 2, 3, 4]);
    const stages = [
      "read:start",
      "read:done",
      "transform:start",
      "transform:done",
      "write:start",
      "write:done",
      "swap:start",
      "swap:done",
    ];
    for (const row of transactions.values()) {
      expect(row.map((entry) => `${entry.stage}:${entry.state}`)).toEqual(stages);
    }
    const lastPatch = log.at(-1);
    const lastTraceEvent = fixture.trace.events.at(-1);
    expect(lastPatch.stage).toBe("swap");
    expect(lastPatch.state).toBe("done");
    expect(lastPatch.generation).toBe(fixture.status.generation);
    expect(lastTraceEvent.stage).toBe("markup");
    expect(lastTraceEvent.generation).toBe(fixture.status.generation);
    expect(fixture.failingState.client.state).toBe("applied");
    expect(fixture.failingState.sections).toBe(0);
    expect(fixture.failingState.lists).toBe(0);
    expect(fixture.trace.events.some((event) => event.generation > fixture.status.generation)).toBe(
      false,
    );
  });
});
