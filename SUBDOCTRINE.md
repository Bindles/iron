# SUBDOCTRINE.md

**Tiny Iron · the product doctrine**

Status: v1.0, 2026-12-14. This is the short doctrine. It says what the product
is for, what the loop is, and what the project refuses to do. The long
engineering doctrine is [`DOCTRINE.md`](DOCTRINE.md); the batteries map is
[`BATTERIES.md`](BATTERIES.md); the work order is [`KANBAN.md`](KANBAN.md).

If this file and `DOCTRINE.md` disagree, `DOCTRINE.md` wins on engineering
promises and this file wins on product direction. A change to either is a
doctrine change, not a pull-request detail.

---

## The one sentence

**Iron is built to be the fastest, smallest way to ship a complete web app in
any language. You watch it work while an AI writes it.**

Three targets, each measurable:

- **Speed:** four published numbers on one reference app, every release.
- **Size:** one crate per battery, few dependencies, delete one and the app
  still builds.
- **Completeness:** a new app gets auth, ORM, mail, jobs, storage, i18n and a
  dashboard without a service to sign up for.

"Fastest" is the goal, not a current claim. `DOCTRINE.md` P10 forbids calling
it fastest before the four numbers are published. The fourth commitment is the
differentiator: **you watch it work.** Hot reload and the request trace are not
tools beside the framework. They are the loop.

---

## The loop

### 1. Hot reload is the core feature

Save a file. The running app shows the change. Code, templates, styles and
routes reload. A schema change gets a named migration step, never a hidden
one. The socket never rebinds. Running requests finish on the code they
started with.

Hot reload is not a convenience for demos. It is how a person and an agent see
what the other just did. A slow reload is a slow feedback loop, and a slow
feedback loop is the real cost of AI-assisted work.

### 2. The host owns what survives

The listener, database pool, sessions and telemetry live in the host. Each
generation builds fresh app state. No state moves between generations unless
the host owns it.

This is why a reload does not log you out and does not drop the database
connection. It is also why throttle counters that live in app memory reset.
The doctrine names that cost instead of hiding it.

### 3. A bad change never takes the app down

The old generation keeps serving. The error shows on the page with file and
line. Identical bytes are not swapped. A failed build is a page, not a dead
process.

### 4. Every request shows its path

Route, middleware, controller, queries, render, time. One trace, two views: a
picture for you, JSON for the agent. After a reload, replay the last request
and compare the time.

The trace is the second half of the loop. Hot reload shows the code change;
the trace shows what the change did to the request. Neither is optional.

### 5. The browser is part of the loop

Build state, error overlay, style swap without a page reload, scroll kept. The
browser is not a dumb terminal at the end of a build. It is where the change
is observed.

---

## The stack

### Small batteries, freely removed

One crate each, few dependencies. Delete one and the app still builds. A
battery is a capability an app chooses, not architecture it inherits. The full
map is in [`BATTERIES.md`](BATTERIES.md).

The light rule: a battery is small enough to read in one sitting and remove in
one line. A battery that needs a second crate is a core or a separate battery,
not a hidden dependency.

### One command to a running app

`iron dev` starts the app and the reload watcher. The worker, mail catcher and
viewer are the 1.0 target; the current command starts the app with the database
it configures. No container. No cloud account. No external service. A new
developer runs one command and sees the app.

### Write once in UP, host per language

The application shape is written in UP. Each host implements the shape. Go is
host two. A host claims a feature only when it passes the shared cases in
[`CONFORMANCE.md`](CONFORMANCE.md) and meets the reload bar.

This is not "transpile Rails to Go". It is one contract, several hosts, and a
conformance kit that decides what "supported" means.

---

## The guarantees

### Speed is a published number

Clean build, cold start, requests per second, and save-to-screen, on one
reference app, `examples/reference`, every release. The numbers are printed
with the machine and the commit. No adjective replaces a measurement.

### Nothing hidden, for you or the agent

Every framework action names its file. Every error has a stable code. Every
tool speaks text and JSON. A person can read the output; an agent can parse it.
The trace is the same idea applied to a request.

### Rails compatibility is counted

The target is a real unchanged Rails app: boot it, list its routes, hit each
one, count the ones that answer without a 500. The count will go in
`RAILS_COMPAT.md`, written by RC-01 (Lobsters) and RC-02 (Discourse). Until
those cards land, there is no count and this file does not claim one. The compat
layer can be switched off; the fast core never depends on it.

A percentage in a slide is not a count.

### One obvious way

One router, one adapter contract, one session store, one template engine, one
error type. A second mechanism must replace the first or name the seam. This is
the engineering doctrine's rule, and the product depends on it: an agent cannot
choose well between two ways to do the same thing.

---

## The reload bar

The budget is **270 ms** from save to screen. It is split so each part can be
measured and improved alone.

| Stage | Budget | Last measured (2026-12-12, handoff) | Where it lives |
|---|---|---|---|
| Detect the save | 40 ms | 250 ms poll | `crates/hotreload/src/watch.rs`, `iron dev` poll setting |
| Rebuild | 200 ms | 280 ms on the demo guest | `crates/hotreload/src/builder.rs` |
| Swap, warm, first request | 10 ms | 3.7 ms | `crates/hotreload/src/reloader.rs` |
| Paint the change | 20 ms | push stream; 500 ms fallback poll | SSE `/__hotreload/events` |
| **Total** | **270 ms** | **about 540 ms** | The gap is the poll |

Measured on Windows 11, i5-11400, 19.4 MiB dev worker. The breakdown is the
2026-12-12 handoff measurement; [`HOT_RELOAD.md`](HOT_RELOAD.md) records the
generation-swap pieces. H-02 re-measures the four stages on
`examples/reference` and publishes the result. The watcher already has a
content cache; a warm scan is 1.2–5.0 ms. The 40 ms detect is a poll setting,
not a rewrite.

**The rule.** A reload feature is not done until it meets the bar on the
reference app. A number without the machine, the commit and the app is not a
measurement.

---

## The Go rule

One interface, two backends, the same cases.

| Concern | Rule |
|---|---|
| Interface | `Worker`: load, handle, stream, warm, shutdown |
| Backends | process and shared library |
| Cases | both run the full conformance set |
| Default | whichever wins on `examples/reference`; process wins a tie, because unload is real |
| Home | `Bindles/gohotreload` |

The shared-library path keeps the exact C symbols and envelope. The process
path keeps the same envelope over a local socket. Only the unload mechanism
differs, and that is the part Go cannot do safely in one address space.

**The doctrine rule.** No feature that only one host can have. If Go cannot
meet the bar, the feature is marked partial or it is not doctrine.

---

## Non-goals

1. **No hidden callbacks or implicit magic.** If Rails does it by magic, Iron
   names the file or refuses the feature.
2. **No required container, cloud account or external service to start.** A
   local app is the default, not a hosted product.
3. **No feature that only one host can have.** The Go rule.
4. **No breaking release without a migration command.** An upgrade is a
   command with a report, not a paragraph in a changelog.

Four more that follow from the engineering doctrine:

- No performance claim without a benchmark in the same change.
- No second way to do the same thing without a named seam.
- No limitation that a user discovers only in production.
- No test that cannot fail.

---

## What this decides

| Decision | Consequence |
|---|---|
| Hot reload is line one, not a tool | Reload work is on the critical path, not a nice-to-have |
| "State kept" means host state | Sessions and pools survive; app-memory counters reset, and the docs say so |
| The reference app is fixed | The four numbers cannot move with the generator |
| The trace is one format, two views | The viewer and the agent read the same JSON; no second instrumentation |
| Go gets the same bar | No lower bar for host two; a feature may be iron-only, but it is marked |
| Rails compat is a count | A real app and a route table decide, not a feature matrix |

## The first measurable win

Lower the dev poll from 250 ms to 40 ms. It is a setting, not a rewrite, and it
removes most of the 540 → 270 gap. Card H-01. Measure it on
`examples/reference`, record the machine and the commit, and publish the
before/after in `PERFORMANCE_BUDGET.md`.
