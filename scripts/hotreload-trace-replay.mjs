// Replay a saved live-refresh trace against the client state model.
//
// Usage: node scripts/hotreload-trace-replay.mjs <trace.json|http://host/__hotreload/trace> [--json]
//
// The tool exports replayTrace() and loadTrace() so tests and other scripts
// can use it without a shell. A trace is a small JSON document with an events
// array and an optional initial_state and expected_final. Each event carries a
// model event in `type`, or a ring stage/event pair, a generation when it
// matters, and an optional trace tag. The replay prints the model state after
// every step and a short summary at the end. A missing or broken tag warns
// about the event and still replays it.

import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";

const require = createRequire(import.meta.url);
const { LIVE_STATES, LIVE_EVENTS, nextLiveState } = require("../crates/hotreload-axum/src/live.js");

export const TRACE_REPLAY_VERSION = 1;
export const TRACE_BAD_STATES = ["dropping", "cancelled"];

/// Parse a trace tag such as r2:g3:style:7. Returns null on a broken tag.
export function parseTraceTag(tag) {
  if (typeof tag !== "string") return null;
  const match = /^r(\d+):g(\d+):([a-z0-9-]+):(\d+)$/.exec(tag);
  if (!match) return null;
  return {
    reloadId: Number(match[1]),
    generation: Number(match[2]),
    stage: match[3],
    counter: Number(match[4]),
  };
}

/// Return the client model transitions for one trace entry. Fixtures carry
/// `type` directly and step that event once. A server trace ring entry carries
/// `stage` and `event`: a change announces a generation and the browser either
/// patches it or reports a fallback reload, and a report ends that reload and
/// reopens the new page's stream.
export function eventTypesOf(event) {
  if (!event || typeof event !== "object") return [];
  if (typeof event.type === "string") return [event.type];
  const stage = typeof event.stage === "string" ? event.stage : "";
  const name = typeof event.event === "string" ? event.event : "";
  if (name === "style-change" || stage === "style" || stage === "style-change") {
    return ["style-change"];
  }
  if (stage === "report") return ["complete", "open"];
  if (stage === "initial") return ["open"];
  if (name === "change") return ["change", "complete"];
  if (name === "open" || name === "drop") return [name];
  if (name === "status") return ["status"];
  return name ? [name] : [];
}

/// The model event label for one trace entry.
export function eventTypeOf(event) {
  return eventTypesOf(event).join("+");
}

function stageOfEvent(event) {
  if (event && typeof event === "object" && typeof event.stage === "string" && event.stage) {
    return event.stage;
  }
  const types = eventTypesOf(event);
  return types.length > 0 ? types[0] : "unknown";
}

function tagOfEvent(event) {
  if (event && typeof event === "object" && typeof event.tag === "string" && event.tag) {
    return event.tag;
  }
  return null;
}

function isRingTrace(trace, events) {
  if (trace.capacity !== undefined || trace.next_counter !== undefined) return true;
  return (
    events.length > 0 &&
    events.every((event) => event && typeof event === "object" && typeof event.type !== "string")
  );
}

function summarize(events, final, ok) {
  const stages = [];
  for (const event of events) {
    const stage = stageOfEvent(event);
    if (stage && !stages.includes(stage)) stages.push(stage);
  }
  const firstTag = events.length > 0 ? tagOfEvent(events[0]) : null;
  const lastTag = events.length > 0 ? tagOfEvent(events[events.length - 1]) : null;
  const badState = !ok || TRACE_BAD_STATES.includes(final);
  return {
    events: events.length,
    stages,
    firstTag,
    lastTag,
    final: final ?? null,
    badState,
  };
}

function failedResult(base, summary) {
  return { ...base, ok: false, summary: { ...summary, badState: true } };
}

/// Replay a trace object or JSON string against nextLiveState().
export function replayTrace(input, options = {}) {
  let trace = input;
  if (typeof input === "string") {
    try {
      trace = JSON.parse(input);
    } catch (error) {
      return failedResult(
        { error: `trace is not valid JSON: ${error.message}`, steps: [] },
        summarize([], null, false),
      );
    }
  }
  if (!trace || typeof trace !== "object" || Array.isArray(trace)) {
    return failedResult(
      { error: "trace must be a JSON object", steps: [] },
      summarize([], null, false),
    );
  }
  const events = Array.isArray(trace.events) ? trace.events : [];
  const defaultInitial = isRingTrace(trace, events) ? "connecting" : "idle";
  const initial = typeof trace.initial_state === "string" ? trace.initial_state : defaultInitial;
  if (!LIVE_STATES.includes(initial)) {
    return failedResult(
      { error: `unknown initial state ${initial}`, steps: [] },
      summarize(events, initial, false),
    );
  }
  const steps = [];
  const tagWarnings = [];
  let state = initial;
  for (let index = 0; index < events.length; index += 1) {
    const event = events[index];
    const step = index + 1;
    const types = eventTypesOf(event);
    if (types.length === 0 || types.some((type) => !LIVE_EVENTS.includes(type))) {
      const unknown = types.find((type) => !LIVE_EVENTS.includes(type)) ?? "";
      const summary = summarize(events, state, false);
      return failedResult(
        {
          name: trace.name || null,
          initial,
          final: state,
          steps,
          tagWarnings,
          warnings: tagWarnings.map(formatTagWarning),
          error: `step ${step}: unknown model event ${JSON.stringify(unknown)}`,
        },
        summary,
      );
    }
    const rawTag = event && typeof event === "object" ? event.tag : undefined;
    let parsedTag = null;
    if (rawTag === undefined || rawTag === null || rawTag === "") {
      tagWarnings.push({ step, type: types.join("+"), reason: "missing tag" });
    } else if (typeof rawTag !== "string") {
      tagWarnings.push({
        step,
        type: types.join("+"),
        reason: `broken tag ${JSON.stringify(rawTag)}`,
      });
    } else {
      parsedTag = parseTraceTag(rawTag);
      if (!parsedTag) {
        tagWarnings.push({
          step,
          type: types.join("+"),
          reason: `broken tag ${JSON.stringify(rawTag)}`,
        });
      }
    }
    const from = state;
    let nextState = state;
    for (const type of types) {
      const next = nextLiveState(nextState, type);
      if (next === null) {
        const summary = summarize(events, nextState, false);
        return failedResult(
          {
            name: trace.name || null,
            initial,
            final: nextState,
            steps,
            tagWarnings,
            warnings: tagWarnings.map(formatTagWarning),
            error: `step ${step}: model forbids ${type} from ${nextState}`,
          },
          summary,
        );
      }
      nextState = next;
    }
    steps.push({
      step,
      type: types.join("+"),
      types,
      stage: stageOfEvent(event),
      from,
      to: nextState,
      generation:
        event && typeof event === "object" && typeof event.generation === "number"
          ? event.generation
          : null,
      tag: parsedTag ? rawTag : null,
    });
    state = nextState;
  }
  const expected = trace.expected_final ?? options.expectedFinal;
  if (typeof expected === "string" && state !== expected) {
    const summary = summarize(events, state, false);
    return {
      ...failedResult(
        {
          name: trace.name || null,
          initial,
          final: state,
          steps,
          tagWarnings,
          warnings: tagWarnings.map(formatTagWarning),
          error: `final state ${state} does not match expected ${expected}`,
        },
        summary,
      ),
    };
  }
  return {
    ok: true,
    name: trace.name || null,
    initial,
    final: state,
    finalTag: steps.length > 0 ? steps[steps.length - 1].tag : null,
    steps,
    tagWarnings,
    warnings: tagWarnings.map(formatTagWarning),
    summary: summarize(events, state, true),
  };
}

function formatTagWarning(warning) {
  return `event ${warning.step} (${warning.type}): ${warning.reason}`;
}

export function formatSummary(summary) {
  const stages = summary.stages && summary.stages.length > 0 ? summary.stages.join(",") : "none";
  return (
    `summary: events=${summary.events} stages=${stages} ` +
    `firstTag=${summary.firstTag ?? "none"} lastTag=${summary.lastTag ?? "none"} ` +
    `final=${summary.final ?? "unknown"} bad=${summary.badState ? "yes" : "no"}`
  );
}

/// Format a replay result as one line per step, tag warnings, the final state
/// and a short summary at the end.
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
  for (const warning of result.warnings || []) {
    lines.push(`bad tag: ${warning}`);
  }
  if (result.ok) {
    lines.push(`final: ${result.final}`);
  } else {
    lines.push(`final: ${result.final ?? "unknown"}`);
    lines.push(`error: ${result.error}`);
  }
  if (result.summary) lines.push(formatSummary(result.summary));
  return lines.join("\n");
}

export function isTraceUrl(source) {
  return typeof source === "string" && /^https?:\/\//i.test(source);
}

/// Load a trace from a URL, a file path, or a raw JSON string.
export async function loadTrace(source) {
  if (typeof source !== "string") return source;
  if (isTraceUrl(source)) {
    const response = await fetch(source, { cache: "no-store" });
    if (!response.ok) throw new Error(`trace URL returned HTTP ${response.status}`);
    return await response.text();
  }
  if (/^\s*[{[]/.test(source)) return source;
  return readFileSync(source, "utf8");
}

function emitResult(result, json, io) {
  if (json) io.stdout(JSON.stringify(result, null, 2));
  else io.stdout(formatReplay(result));
  return result.ok ? 0 : 1;
}

/// CLI entry point. Reads one trace file or URL and prints the replay. A file
/// returns the exit code directly; a URL returns a Promise of the exit code.
export function main(argv, io = { stdout: console.log, stderr: console.error }) {
  const json = argv.includes("--json");
  const source = argv.find((arg) => !arg.startsWith("--"));
  if (!source || argv.includes("--help") || argv.includes("-h")) {
    io.stdout(
      "Usage: node scripts/hotreload-trace-replay.mjs <trace.json|http://host/__hotreload/trace> [--json]\n\nReplay a saved trace or a running host's trace URL against the live client state model. Prints the state at each step, any bad-tag warning and a summary at the end.",
    );
    return source ? 0 : 2;
  }
  if (isTraceUrl(source)) {
    return loadTrace(source)
      .then((text) => emitResult(replayTrace(text), json, io))
      .catch((error) => {
        io.stderr(`trace replay: could not fetch ${source}: ${error.message}`);
        return 1;
      });
  }
  let text;
  try {
    text = readFileSync(source, "utf8");
  } catch (error) {
    io.stderr(`trace replay: could not read ${source}: ${error.message}`);
    return 1;
  }
  return emitResult(replayTrace(text), json, io);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  Promise.resolve(main(process.argv.slice(2))).then((code) => {
    process.exitCode = code;
  });
}
