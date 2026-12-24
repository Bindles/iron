// Tests for the saved-trace replay tool and the R11 regression fixtures.

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, test } from "bun:test";
import { formatReplay, main, replayTrace } from "../../../scripts/hotreload-trace-replay.mjs";

const fixture = (name) =>
  fileURLToPath(new URL(`./fixtures/${name}`, import.meta.url));

describe("saved trace replay", () => {
  test("the R11 stale-generation fixture reaches reloading and keeps the tag order", () => {
    const trace = JSON.parse(readFileSync(fixture("trace-r11-stale-generation.json"), "utf8"));
    const result = replayTrace(trace);
    expect(result.ok).toBe(true);
    expect(result.initial).toBe("connecting");
    expect(result.steps.map((step) => [step.type, step.from, step.to])).toEqual([
      ["change", "connecting", "reloading"],
      ["stale-change", "reloading", "reloading"],
    ]);
    expect(result.steps.map((step) => step.tag)).toEqual([
      "r1:g1:change:1",
      "r1:g0:change:2",
    ]);
    expect(result.final).toBe("reloading");
    expect(result.finalTag).toBe("r1:g0:change:2");
  });

  test("the R11 late-socket fixture reaches dropping for both late handlers", () => {
    const trace = JSON.parse(readFileSync(fixture("trace-r11-late-socket.json"), "utf8"));
    const result = replayTrace(trace);
    expect(result.ok).toBe(true);
    expect(result.steps.map((step) => [step.type, step.from, step.to])).toEqual([
      ["drop", "connecting", "dropping"],
      ["late-open", "dropping", "dropping"],
      ["late-change", "dropping", "dropping"],
    ]);
    expect(result.steps.map((step) => step.tag)).toEqual([
      "r1:g0:drop:1",
      "r1:g0:open:2",
      "r1:g0:change:3",
    ]);
    expect(result.final).toBe("dropping");
  });

  test("the fixtures stay small and hold only identifiers and static labels", () => {
    for (const name of ["trace-r11-stale-generation.json", "trace-r11-late-socket.json"]) {
      const text = readFileSync(fixture(name), "utf8");
      expect(text.length).toBeLessThan(1024);
      expect(text).not.toContain("message");
      expect(text).not.toContain("token");
      expect(text).not.toContain("password");
      expect(JSON.parse(text).schema).toBe(1);
    }
  });

  test("a forbidden transition fails with the state and the step", () => {
    const result = replayTrace({
      name: "bad",
      events: [{ type: "late-change", generation: 1 }],
    });
    expect(result.ok).toBe(false);
    expect(result.final).toBe("idle");
    expect(result.error).toContain("step 1");
    expect(result.error).toContain("late-change");
    expect(result.error).toContain("idle");
    expect(formatReplay(result)).toContain("error:");
  });

  test("a saved trace string and a server-style event pair both replay", () => {
    const result = replayTrace(
      JSON.stringify({
        initial_state: "streaming",
        events: [{ stage: "style", event: "change", tag: "r2:g2:style:9" }],
        expected_final: "streaming",
      }),
    );
    expect(result.ok).toBe(true);
    expect(result.steps[0].type).toBe("style-change");
    expect(result.steps[0].to).toBe("streaming");
  });

  test("the formatter prints the state at every step", () => {
    const result = replayTrace(
      readFileSync(fixture("trace-r11-stale-generation.json"), "utf8"),
    );
    const text = formatReplay(result);
    expect(text).toContain("initial: connecting");
    expect(text).toContain("1. change gen 1 [r1:g1:change:1]: connecting -> reloading");
    expect(text).toContain("2. stale-change gen 0 [r1:g0:change:2]: reloading -> reloading");
    expect(text.endsWith("final: reloading")).toBe(true);
  });

  test("main() prints a fixture and exits zero, and exits non-zero on a bad trace", () => {
    const dir = mkdtempSync(join(tmpdir(), "hotreload-replay-"));
    try {
      const good = join(dir, "good.json");
      writeFileSync(good, readFileSync(fixture("trace-r11-late-socket.json")));
      const out = [];
      const err = [];
      expect(
        main([good], { stdout: (line) => out.push(String(line)), stderr: (line) => err.push(String(line)) }),
      ).toBe(0);
      expect(out.join("\n")).toContain("drop");
      expect(out.join("\n")).toContain("final: dropping");

      const bad = join(dir, "bad.json");
      writeFileSync(bad, JSON.stringify({ events: [{ type: "open" }], expected_final: "streaming" }));
      const badOut = [];
      const badErr = [];
      expect(
        main([bad], { stdout: (line) => badOut.push(String(line)), stderr: (line) => badErr.push(String(line)) }),
      ).toBe(1);
      expect(badOut.join("\n")).toContain("error: step 1");
      expect(badErr).toEqual([]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
