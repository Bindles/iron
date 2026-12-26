// Tests for the saved-trace replay tool, URL loading, summary, bad-tag guard
// and the R11 regression fixtures.

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, test } from "bun:test";
import {
  formatReplay,
  loadTrace,
  main,
  parseTraceTag,
  replayTrace,
} from "../../../scripts/hotreload-trace-replay.mjs";

const fixture = (name) =>
  fileURLToPath(new URL(`./fixtures/${name}`, import.meta.url));

const RING_RELOAD = {
  schema: 1,
  name: "ring-reload",
  capacity: 64,
  next_counter: 5,
  events: [
    { stage: "initial", event: "status", reload_id: 0, generation: 0, tag: "r0:g0:initial:1" },
    { stage: "sync", event: "status", reload_id: 0, generation: 0, tag: "r0:g0:sync:2" },
    { stage: "asset", event: "change", reload_id: 1, generation: 1, tag: "r1:g1:asset:3" },
    { stage: "report", event: "status", reload_id: 1, generation: 1, tag: "r1:g1:report:4" },
    { stage: "initial", event: "status", reload_id: 1, generation: 1, tag: "r1:g1:initial:5" },
  ],
};

async function withHTTP(body, handler) {
  const server = createServer((request, response) => {
    if (request.url === "/__hotreload/trace") {
      response.writeHead(200, { "content-type": "application/json" });
      response.end(body);
    } else {
      response.writeHead(404, { "content-type": "text/plain" });
      response.end("missing");
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  try {
    return await handler(`http://127.0.0.1:${address.port}/__hotreload/trace`);
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
}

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
    expect(result.summary).toEqual({
      events: 2,
      stages: ["change", "stale-change"],
      firstTag: "r1:g1:change:1",
      lastTag: "r1:g0:change:2",
      final: "reloading",
      badState: false,
    });
  });

  test("the R11 late-socket fixture reaches dropping and reports a bad state", () => {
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
    expect(result.summary.events).toBe(3);
    expect(result.summary.stages).toEqual(["drop", "late-open", "late-change"]);
    expect(result.summary.firstTag).toBe("r1:g0:drop:1");
    expect(result.summary.lastTag).toBe("r1:g0:change:3");
    expect(result.summary.badState).toBe(true);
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

  test("a forbidden transition fails with the state, the step and a summary", () => {
    const result = replayTrace({
      name: "bad",
      events: [{ type: "late-change", generation: 1 }],
    });
    expect(result.ok).toBe(false);
    expect(result.final).toBe("idle");
    expect(result.error).toContain("step 1");
    expect(result.error).toContain("late-change");
    expect(result.error).toContain("idle");
    expect(result.summary.badState).toBe(true);
    const text = formatReplay(result);
    expect(text).toContain("error:");
    expect(text.split("\n").at(-1)).toContain("summary: events=1");
    expect(text.split("\n").at(-1)).toContain("bad=yes");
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

  test("a server trace ring replays a full reload to streaming", () => {
    const result = replayTrace(RING_RELOAD);
    expect(result.ok).toBe(true);
    expect(result.initial).toBe("connecting");
    expect(result.steps.map((step) => step.type)).toEqual([
      "open",
      "status",
      "change+complete",
      "complete+open",
      "open",
    ]);
    expect(result.steps.map((step) => step.to)).toEqual([
      "streaming",
      "streaming",
      "applied",
      "streaming",
      "streaming",
    ]);
    expect(result.final).toBe("streaming");
    expect(result.summary).toEqual({
      events: 5,
      stages: ["initial", "sync", "asset", "report"],
      firstTag: "r0:g0:initial:1",
      lastTag: "r1:g1:initial:5",
      final: "streaming",
      badState: false,
    });
  });

  test("a late report beacon after the new page connects still ends at streaming", () => {
    const reordered = {
      ...RING_RELOAD,
      events: [
        RING_RELOAD.events[0],
        RING_RELOAD.events[1],
        RING_RELOAD.events[2],
        RING_RELOAD.events[4],
        RING_RELOAD.events[3],
      ],
    };
    const result = replayTrace(reordered);
    expect(result.ok).toBe(true);
    expect(result.final).toBe("streaming");
  });

  test("a missing or broken tag warns about the event and still replays", () => {
    const result = replayTrace({
      initial_state: "connecting",
      events: [
        { type: "change", generation: 1, tag: "r1:g1:change:1" },
        { type: "stale-change", generation: 0 },
        { type: "stale-change", generation: 0, tag: "not-a-tag" },
        { type: "stale-change", generation: 0, tag: 42 },
      ],
    });
    expect(result.ok).toBe(true);
    expect(result.final).toBe("reloading");
    expect(result.tagWarnings.map((warning) => warning.step)).toEqual([2, 3, 4]);
    expect(result.tagWarnings[0].reason).toBe("missing tag");
    expect(result.tagWarnings[1].reason).toContain("broken tag");
    expect(result.tagWarnings[2].reason).toContain("broken tag");
    const text = formatReplay(result);
    expect(text).toContain("bad tag: event 2 (stale-change): missing tag");
    expect(text).toContain('bad tag: event 3 (stale-change): broken tag "not-a-tag"');
    expect(text).toContain("bad tag: event 4 (stale-change): broken tag 42");
    expect(text).toContain("final: reloading");
    expect(text.split("\n").at(-1)).toContain("summary: events=4");
  });

  test("a malformed event still fails cleanly with the step", () => {
    const result = replayTrace({ events: [null, { type: "open" }], expected_final: "streaming" });
    expect(result.ok).toBe(false);
    expect(result.error).toContain("step 1");
    expect(result.error).toContain("unknown model event");
    expect(() => formatReplay(result)).not.toThrow();
  });

  test("parseTraceTag validates the tag shape", () => {
    expect(parseTraceTag("r2:g5:style:9")).toEqual({
      reloadId: 2,
      generation: 5,
      stage: "style",
      counter: 9,
    });
    expect(parseTraceTag("r2:g5:style")).toBeNull();
    expect(parseTraceTag(null)).toBeNull();
  });

  test("the formatter prints each state, bad tags and the summary at the end", () => {
    const result = replayTrace(
      readFileSync(fixture("trace-r11-stale-generation.json"), "utf8"),
    );
    const text = formatReplay(result);
    expect(text).toContain("initial: connecting");
    expect(text).toContain("1. change gen 1 [r1:g1:change:1]: connecting -> reloading");
    expect(text).toContain("2. stale-change gen 0 [r1:g0:change:2]: reloading -> reloading");
    const lines = text.split("\n");
    expect(lines.at(-2)).toBe("final: reloading");
    expect(lines.at(-1)).toBe(
      "summary: events=2 stages=change,stale-change firstTag=r1:g1:change:1 lastTag=r1:g0:change:2 final=reloading bad=no",
    );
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
      expect(out.join("\n")).toContain("summary: events=3");
      expect(out.join("\n")).toContain("bad=yes");

      const bad = join(dir, "bad.json");
      writeFileSync(bad, JSON.stringify({ events: [{ type: "open" }], expected_final: "streaming" }));
      const badOut = [];
      const badErr = [];
      expect(
        main([bad], { stdout: (line) => badOut.push(String(line)), stderr: (line) => badErr.push(String(line)) }),
      ).toBe(1);
      expect(badOut.join("\n")).toContain("error: step 1");
      expect(badOut.join("\n")).toContain("summary: events=1");
      expect(badErr).toEqual([]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("the tool accepts a trace URL directly", async () => {
    const body = readFileSync(fixture("trace-r11-stale-generation.json"), "utf8");
    await withHTTP(body, async (url) => {
      const loaded = await loadTrace(url);
      expect(loaded).toBe(body);
      const result = replayTrace(loaded);
      expect(result.final).toBe("reloading");
      const out = [];
      const err = [];
      const code = await main([url], {
        stdout: (line) => out.push(String(line)),
        stderr: (line) => err.push(String(line)),
      });
      expect(code).toBe(0);
      expect(out.join("\n")).toContain("final: reloading");
      expect(out.join("\n")).toContain("summary: events=2");
      expect(err).toEqual([]);
    });
  });

  test("a missing URL reports an error and exits non-zero", async () => {
    const body = readFileSync(fixture("trace-r11-stale-generation.json"), "utf8");
    await withHTTP(body, async (url) => {
      const missing = url.replace("/__hotreload/trace", "/missing");
      const err = [];
      const code = await main([missing], {
        stdout: () => {},
        stderr: (line) => err.push(String(line)),
      });
      expect(code).toBe(1);
      expect(err.join("\n")).toContain("HTTP 404");
    });
  });
});
