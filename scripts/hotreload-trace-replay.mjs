// Replay a saved live-refresh trace against the client state model.
//
// Usage: node scripts/hotreload-trace-replay.mjs <trace.json> [--json]
//
// The tool exports replayTrace() so tests and other scripts can use it without
// a shell. A trace is a small JSON document with an optional initial_state,
// an events array and an optional expected_final state. Each event carries a
// model event in `type` (or a ring stage/event pair), a generation when it
// matters, and an optional trace tag. The replay prints the model state after
// every step and fails when the model forbids a transition.

import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";

const require = createRequire(import.meta.url);
const { LIVE_STATES, LIVE_EVENTS, nextLiveState } = require("../crates/hotreload-axum/src/live.js");

export const TRACE_REPLAY_VERSION = 1;

/// Return the client model event for one trace entry. Fixtures carry `type`
/// directly; a server trace ring entry carries `stage` and `event`.
export function eventTypeOf(event) {
  if (!event || typeof event !== "object") return "";
  if (typeof event.type === "string") return event.type;
  const name = typeof event.event === "string" ? event.event : "";
  if (name === "change") {
    return event.stage === "style" || event.stage === "style-change" ? "style-change" : "change";
  }
  if (name === "style-change") return "style-change";
  if (name === "status" || name === "open" || name === "drop") return name;
  return name;
}

/// Replay a trace object or JSON string against nextLiveState().
export function replayTrace(input, options = {}) {
  let trace = input;
  if (typeof input === "string") {
    try {
      trace = JSON.parse(input);
    } catch (error) {
      return { ok: false, error: `trace is not valid JSON: ${error.message}`, steps: [] };
    }
  }
  if (!trace || typeof trace !== "object" || Array.isArray(trace)) {
    return { ok: false, error: "trace must be a JSON object", steps: [] };
  }
  const events = Array.isArray(trace.events) ? trace.events : [];
  const initial = typeof trace.initial_state === "string" ? trace.initial_state : "idle";
  if (!LIVE_STATES.includes(initial)) {
    return { ok: false, error: `unknown initial state ${initial}`, steps: [] };
  }
  const steps = [];
  let state = initial;
  for (let index = 0; index < events.length; index += 1) {
    const event = events[index];
    const step = index + 1;
    const type = eventTypeOf(event);
    if (!LIVE_EVENTS.includes(type)) {
      return {
        ok: false,
        name: trace.name || null,
        initial,
        final: state,
        steps,
        error: `step ${step}: unknown model event ${JSON.stringify(type)}`,
      };
    }
    const next = nextLiveState(state, type);
    if (next === null) {
      return {
        ok: false,
        name: trace.name || null,
        initial,
        final: state,
        steps,
        error: `step ${step}: model forbids ${type} from ${state}`,
      };
    }
    steps.push({
      step,
      type,
      from: state,
      to: next,
      generation: typeof event.generation === "number" ? event.generation : null,
      tag: typeof event.tag === "string" ? event.tag : null,
    });
    state = next;
  }
  const expected = trace.expected_final ?? options.expectedFinal;
  if (typeof expected === "string" && state !== expected) {
    return {
      ok: false,
      name: trace.name || null,
      initial,
      final: state,
      steps,
      error: `final state ${state} does not match expected ${expected}`,
    };
  }
  return {
    ok: true,
    name: trace.name || null,
    initial,
    final: state,
    finalTag: steps.length > 0 ? steps[steps.length - 1].tag : null,
    steps,
  };
}

/// Format a replay result as one line per step and a final state line.
export function formatReplay(result) {
  const lines = [];
  if (result.name) lines.push(`trace: ${result.name}`);
  if (result.initial) lines.push(`initial: ${result.initial}`);
  for (const step of result.steps || []) {
    const generation = step.generation === null ? "" : ` gen ${step.generation}`;
    const tag = step.tag ? ` [${step.tag}]` : "";
    lines.push(
      `${step.step}. ${step.type}${generation}${tag}: ${step.from} -> ${step.to}`,
    );
  }
  if (result.ok) {
    lines.push(`final: ${result.final}`);
  } else {
    lines.push(`final: ${result.final ?? "unknown"}`);
    lines.push(`error: ${result.error}`);
  }
  return lines.join("\n");
}

/// CLI entry point. Reads one trace file and prints the replay.
export function main(argv, io = { stdout: console.log, stderr: console.error }) {
  const json = argv.includes("--json");
  const file = argv.find((arg) => !arg.startsWith("--"));
  if (!file || argv.includes("--help") || argv.includes("-h")) {
    io.stdout(
      "Usage: node scripts/hotreload-trace-replay.mjs <trace.json> [--json]\n\nReplay a saved trace against the live client state model and print the state at each step.",
    );
    return file ? 0 : 2;
  }
  let text;
  try {
    text = readFileSync(file, "utf8");
  } catch (error) {
    io.stderr(`trace replay: could not read ${file}: ${error.message}`);
    return 1;
  }
  const result = replayTrace(text);
  if (json) io.stdout(JSON.stringify(result, null, 2));
  else io.stdout(formatReplay(result));
  return result.ok ? 0 : 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = main(process.argv.slice(2));
}
