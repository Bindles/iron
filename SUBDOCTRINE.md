# SUBDOCTRINE.md

**Tiny Iron · the product doctrine**

Status: v1.0, 2026-12-14; reconciled with the 2026-12-15 chat-recovered
doctrine. This is the short doctrine. It says what the product is for, what the
loop is, and what the project refuses to do. The long engineering doctrine is
[`DOCTRINE.md`](DOCTRINE.md); the batteries map is
[`BATTERIES.md`](BATTERIES.md); the work order is [`KANBAN.md`](KANBAN.md).
The auth scope design is [`AUTH_SCOPES.md`](AUTH_SCOPES.md), with the session
envelope spec in [`auth-v2-session-envelope.md`](auth-v2-session-envelope.md)
and the Go parity plan in [`GO-PARITY.md`](GO-PARITY.md).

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

## The 11 principles

The recovered chat doctrine restates 11 principles. The sections below expand
them.

1. **Copy the Rails shape, not hidden behavior.** If Rails does something by
   hidden convention, iron names the file or refuses the feature. A percentage
   in a slide is not a count.
2. **Keep every piece explicit and optional.** Batteries are included, but each
   battery has a removal path and an app that removes it still builds.
3. **Hot reload is the core feature and must be best in class.** Code,
   templates, styles and routes reload; the socket never rebinds; running
   requests finish on the code they started with.
4. **Meet the 270 ms reload budget.** 40 ms detect + 200 ms build + 10 ms
   swap/warm + 20 ms paint = 270 ms, measured on `examples/reference` with the
   machine and commit recorded.
5. **The host owns what survives.** The listener, database pool, sessions and
   telemetry live in the host; each reload builds fresh app state; docs name
   what resets, such as in-memory throttle counters.
6. **A bad change never takes the app down.** The old generation keeps serving;
   a failed build shows file and line on the error page; identical bytes are
   not swapped.
7. **Every request shows its path.** One trace, two views: a picture for a
   person and JSON for an agent. After a reload, replay the last request and
   compare the time.
8. **Match Rails Active Record 1:1.** The ORM target is Rails Active Record.
   The first slice is associations, validations and callbacks; the proof is
   ported Rails ORM test cases (O-02).
9. **Match Devise, and put every gap on the board.** Full Devise parity is the
   goal. Eight modules are complete; `registerable` lacks account deletion;
   `omniauthable` is Google-only; API tokens already live in `iron::auth`.
10. **One contract, every host.** A feature is supported only when the shared
    conformance cases pass on every host that claims it. Auth cases are
    HTTP-only; Rust and Go may store data differently. Go is host two and gets
    the same reload bar and cases.
11. **Publish numbers on one reference app.** Clean build, cold start, requests
    per second and save-to-screen are measured on `examples/reference` and
    published with the machine and commit every release.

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

| Stage | Budget | Measured on `examples/reference` (2026-12-18, `109abf9`) | Where it lives |
|---|---:|---|---|
| Detect the save | 40 ms | **4.0 ms** median (within budget; shared-host outliers at 53 and 67 ms) | `crates/iron-cli/src/dev.rs` watcher |
| Rebuild | 200 ms | **2.1 ms** median (within budget; trial 1 worker rebuild 180.3 ms, trials 2-7 literal patch 1.7-2.6 ms) | `crates/iron-cli/src/dev/thin.rs`, `dev/thin/args.rs`, `dev/hot_slice.rs`, `dev/hot_object.rs` |
| Swap, warm, first request | 10 ms | **1.6 ms** median (within budget) | `crates/iron-cli/src/dev/thin_host.rs` |
| Paint the change | 20 ms | **10.0 ms** median (within budget) | in-page refresh client, first-frame probe |
| **Total** | **270 ms** | **30.3 ms** median (within budget; trial 1 total 195.9 ms) | |

Measured on Windows 11, i5-11400, 15.7 GiB at commit `109abf9` (clean tree):
seven trials through `iron dev --refresh` on `examples/reference`. Trial 1 was a
length-changing controller edit on the persistent worker (rebuild 180.3 ms);
trials 2-7 were same-length plain string literal edits inside a direct const
initializer on the guarded literal fast path (rebuild 1.7-2.6 ms, literal patch
0.2-0.4 ms). The median rebuild is the literal-patch median; the guard accepts
only direct const initializers whose constant is passed as a bare runtime
argument and rejects raw CR/LF, other const/static items, patterns, attributes,
local macros and method/index uses. Pass 16 (`8b7d1d1`) accepts decoded
same-length plain, escaped and raw `str` literals, covers every simple
controller with shared slots, compiles routes on the persistent route worker,
reports failed controller compiles without a full-plugin retry, and stops idle
workers after five minutes. General non-literal controller compiles run warm
on the worker at about 130-157 ms (soak unloaded compile median 149.8 ms at
`8b7d1d1`, 131.8 ms at normal priority; rebuild 133.0 ms at `1a95111`), down
from the roughly 180-210 ms fresh-rustc floor. Hot-slice compile flags did not
show a clean win in pass 15 and were not changed.
All four stages and the total meet their budgets. Paint is a 0 ms timer after the
first animation frame following the DOM change (after that frame's renderer
paint; display presentation is not observable from the page; the earlier
two-animation-frame definition stays as the diagnostic `paint_two_frames_ms`,
25.0 ms in this run). The harness is `benchmarks/reload/measure.mjs` and records
each trial's `rebuild_path`; raw trials and machine data are in
`benchmarks/reload/results/109abf9.json` and the method is in
`benchmarks/reload/README.md`. Pass 15 cut host activation with a binary-search
PE export lookup (swap/warm 3.5 ms at `7a2b60d` to 1.6 ms) and route payloads
that omit unchanged action objects once action slots are current (route swap
6.1 ms to 1.4 ms); the CLI confirms activation before setting the slot flag and
resets it on any error or fallback. The local soak (`benchmarks/reload/soak.mjs`,
`results/soak-1a95111.json`) passed at `1a95111` (code `109abf9`) in nine phases:
15 unloaded controller reloads median 150 ms (rebuild 133.0 ms), 15 literal
patches median 6 ms (rebuild 1.7 ms, patch 0.2 ms), 3,635 concurrent requests
through 15 mixed reloads with 0 bad responses, failed-build, rapid-save and
duplicate-route recovery, and 30 generations with same host pid/all-hot-slot
indirect evidence and +1.38 MiB working / +1.48 MiB private memory. Pass 16
(`benchmarks/reload/soak.mjs`, `results/soak-8b7d1d1.json`) added host+worker
memory sampling, idle stop/restart, no full-plugin retry on failed controller
edits, and priority comparison: 15 unloaded controller reloads median 157 ms
(rebuild 152.0 ms), 15 literal patches median 6 ms, failed edit 884 ms with no
full retry and 241 ms recovery on the prestarted worker, route add/remove
161/147 ms, 3,095 concurrent requests with 0 bad responses, host+worker
combined memory +3.62 / +2.49 MiB, both workers stopped after 10 s idle while
`GET /` stayed 200, and the next edit restarted a worker in 225 ms. A route-table
edit benchmark (`benchmarks/reload/routes.mjs`, `results/routes-8b7d1d1.json`,
spike note `benchmarks/reload/ROUTES.md`) measured 147.5 ms total median for a
`routes.rs` edit against 545.9 ms for one full plugin fallback edit; pass 15 at
`0511ae3` measured 148.0 ms against 531.8 ms in the same
run. These are local Windows reference-host runs; the live reload CI job passed
on 2026-12-20 in run `50629977150` (job `156226328109`, commit `f4d513c`) and
closed A2-08 (11 gate tests; live medians 1.0 / 1.3 / 1.5 / 10.0 ms, total
12.9 ms vs 270 ms; both safety checks; `reload-live` artifact uploaded). The
earliest baseline at `9f6ef8f` measured
22.0 / 2,528.7 / 333.9 / 51.0 ms (total 2,927.3 ms), with only detect inside
budget. The budget numbers are unchanged. The 2026-12-12 handoff measurement of
the in-process `cdylib` swap (3.7 ms swap/warm, swap p50 8.66 ms and p95 9.53 ms)
stays in `HOT_RELOAD.md`. The watcher already has a content cache; a warm scan
is 1.2–5.0 ms. The 40 ms detect is a poll setting, not a rewrite.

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

## Fixed decisions from the chats (2026-12-15 recovery)

- **Hot reload:** best in class and a core feature; budget **270 ms**
  (40 detect + 200 build + 10 swap/warm + 20 paint).
- **Batteries:** included, each piece optional; every battery has a removal
  path. Missing for 1.0: scheduler, notifications, seeds, i18n.
- **ORM:** match Rails Active Record 1:1; first slice associations,
  validations and callbacks; proof is ported Rails cases (O-02).
- **Auth:** match Devise and put every gap on the board. Eight modules are
  complete; `registerable` lacks account deletion; `omniauthable` is
  Google-only; API tokens live in `iron::auth`.
- **AUTH-01:** `auth.v2` versioned session envelope with per-scope tables;
  malformed or unsupported envelopes fail closed; legacy flat keys map to the
  `user` scope. See [`auth-v2-session-envelope.md`](auth-v2-session-envelope.md)
  and [`AUTH_SCOPES.md`](AUTH_SCOPES.md).
- **Databases at 1.0:** SQLite and Postgres.
- **Go worker:** new repo `Bindles/gohotreload`; one `Worker` interface with
  process and shared-library backends; choose the default by measurement;
  process wins a tie because unload is real.
- **Go auth parity:** GSC-00..GSC-30 under `GO-AUTH-01`; canonical repo
  `Bindles/ironauth`, with the legacy in-repo `go/` v0.1 copy reconciled in
  GSC-29. See [`GO-PARITY.md`](GO-PARITY.md).
- **Conformance:** extend the existing `conformance/vectors.json` auth kit now;
  add `auth.scopes` vectors to both copies first, write the vectors first and
  make them fail in both ports before implementation. Auth cases are HTTP-only.
  See [`CONFORMANCE.md`](CONFORMANCE.md) §2.3.
- **Reference and proof apps:** `examples/reference` for the four published
  numbers; proof apps reference, blog, SaaS and API.
- **Parallel delivery:** shaped by `Bindles/skills`
  `parallel-delivery/SKILL.md`: one owner per file, contracts first, narrow
  checks per card, waves of at most six.

## The first measurable win

The dev poll dropped from 250 ms to 40 ms. It is a setting, not a rewrite, and it
removed most of the 540 → 270 detect gap. H-01/H-02 measured the bar on
`examples/reference` at commit `9f6ef8f`: 22.0 / 2,528.7 / 333.9 / 51.0 ms
(total 2,927.3 ms). Reload work through pass 16 brought the same harness to
4.0 / 2.1 / 1.6 / 10.0 ms at commit `109abf9` (total 30.3 ms), with every stage
and the total inside budget, the route run at `8b7d1d1` at 147.5 ms against
545.9 ms fallback, and the ten-phase soak at `8b7d1d1` passing, as the reload
bar above records. These are local Windows reference-host runs, not CI. The
machine, commits and raw trials are in `PERFORMANCE_BUDGET.md`,
`benchmarks/reload/README.md` and `benchmarks/reload/results/109abf9.json`.
