# 1.0, measured: what shipped and what 2.0 must prove

iron reached 1.0.0 on 18 December 2026. The tag is local to this checkout, the
release notes name what was checked, and the evidence is in the tree. This
post records the state of the 1.0 board, the latest hot-reload measurements, and
why the 2.0 plan got smaller instead of bigger.

## The 1.0 board is 36 of 38

The 1.0 card board has 38 cards across hot reload, the Devise-shaped auth layer
and doctrine evidence. **36 cards are shipped (95%).**

The two open cards are not implementation work:

- **H17 Adoption pack** needs two external projects using hot reload with a
  working config and CI. The guide, migration table and checklist are written;
  no external adopter exists in this workspace.
- **D10 External security review** needs an independent reviewer. Internal
  review rounds are recorded in `SECURITY_REVIEW.md`; the external criterion
  remains open.

D8, the 1.0 freeze, is shipped: workspace version `1.0.0`, `VERSIONING.md`,
`CHANGELOG.md`, `UPGRADING.md`, regenerated docs, and 83 of 83 shared
conformance cases passing on iron and the Go host with the same `cases_hash`.
The board at `/tasks` loads the same `roadmap-1.0.json` as the card-board demo,
and the displayed counts and progress are computed from the card list.

The full workspace test count (3,971 passing tests and doc examples in 145
suites) is from 14 December 2026. The 1.0.0 freeze did not re-run that full
suite; it re-ran the Go port, the shared conformance suite and the docs checks
on 18 December. Those limits are in D8's evidence, not hidden in a footnote.

## Hot reload, measured on one reference host

The reload budget is 270 ms from save to screen: 40 ms detect, 200 ms rebuild,
10 ms swap/warm and 20 ms paint. Pass 15 produced these clean runs on the
Windows reference host, all local and not CI:

| Run | Result |
|---|---|
| Controller gate, `109abf9` | detect 4.0, rebuild 2.1, swap/warm 1.6, paint 10.0 ms; **total 30.3 ms** |
| Route edit, `0511ae3` (code `109abf9`) | detect 3.0, rebuild 137.6, swap 1.4, request 4.0 ms; **total 148.0 ms** against 531.8 ms full-plugin fallback |
| Soak, `1a95111` (code `109abf9`) | nine phases pass; 15 unloaded controller reloads median 150 ms (rebuild 133.0 ms); 3,635 concurrent requests through 15 mixed reloads with 0 bad responses; +1.38 MiB working / +1.48 MiB private |
| Pass 16 soak, `8b7d1d1` | ten phases pass; 15 unloaded controller reloads median 157 ms (rebuild 152.0 ms, compile 149.8 ms); failed edit 884 ms with no full-plugin retry and 241 ms recovery on the prestarted worker; route add/remove 161/147 ms; 3,095 concurrent requests (0 bad) through 8 hot compiles (201.8 ms loaded vs 149.8 ms unloaded) and 7 literal patches; host+worker memory +3.62 / +2.49 MiB; idle stop/restart passed with the page still 200 |
| Pass 16 route edit, `8b7d1d1` | detect 3.0, rebuild 139.1 (compile 138.0), swap 1.4, request 4.0 ms; **total 147.5 ms** against 545.9 ms full-plugin fallback |

The controller median is a literal-patch median. Trial 1 is a length-changing
controller edit on the persistent rustc worker (180.3 ms rebuild in this run);
trials 2-7 are same-length string literal edits on the guarded literal fast
path (1.7-2.6 ms rebuild, 0.2-0.4 ms patch). General controller compiles run
warm on the worker at about 130-157 ms, down from the earlier 180-210 ms
fresh-rustc floor. Pass 16 (`8b7d1d1`) extends hot slices to every simple
controller with shared slots, accepts decoded escaped and raw `str` literals,
reports failed controller compiles without a full-plugin retry, defaults
workers to above-normal priority (loaded/unloaded compile ratio 1.35 versus
1.42 at normal in the clean comparison), stops idle workers after five minutes,
and samples host plus both workers. Raw trial rows and outliers are in
`benchmarks/reload/results/109abf9.json`, `routes-0511ae3.json`,
`soak-1a95111.json`, `soak-8b7d1d1.json`, `soak-normal-8b7d1d1.json` and
`routes-8b7d1d1.json`.

Pass 15 cut host activation, not the compiler: the PE loader binary-searches
the sorted export table, and route payloads omit unchanged action objects once
action slots are current. Swap/warm fell from 3.5 ms at `7a2b60d` to 1.6 ms,
and route swap fell from 6.1 ms to 1.4 ms. Compile-flag probes for hot slices
did not show a clean win and were rejected, so the tree keeps five codegen
units and the compile rebuild is unchanged. The CLI marks action slots current
only after the host confirms activation and resets the flag on any error or
fallback.

What is still open is CI proof. The generated-project browser gate is green in
CI (run 42, id `50109386153`, commit `34cf2eb`). The new live reload-budget job
runs on GitHub's `windows-latest` host and closes card A2-08 on its first green
run. It has not run yet, so the roadmap says so.

## The 2.0 plan got smaller on purpose

The first 2.0 draft had 21 cards in four weekly lanes. A plan that leaves 18
open cards across four weeks is a wish list, not a queue. The revised
[`ROADMAP_2.0.md`](ROADMAP_2.0.md) has **19 cards in three capped waves**:

- **Now (4 cards):** A2-03 agent pack, A2-04 shared trace cases, A2-06 passkey
  browser ceremony, A2-08 close the reload CI gate.
- **Next (5 cards):** A2-07 bounded shutdown and drain, A2-09 HTTP metrics seam,
  A2-12 read-only dev MCP bridge, A2-13 `iron certify --json`, A2-15
  `devise_for :admins` shared case.
- **Later (5 active cards):** A2-10 shared storage cases, A2-11 ORM constraints
  and callbacks, A2-17 deploy init and smoke, A2-19 Go trace core and reload
  spike, A2-21 release provenance and 2.0 docs.
- **Blocked (2 cards):** A2-05 canonical Go scopes and A2-20 Go passkeys wait
  on the separate `Bindles/ironauth` repository.
- **Shipped (3 cards):** A2-01 `iron describe --json`, A2-02 stable CLI error
  envelope, A2-16 route table as data.

Two cuts did most of the work. A2-14 (ORM after-commit callbacks) merged into
A2-11 so uniqueness, validation contexts and callbacks share one owner and one
integration pass. A2-18 (disk-spooled uploads) moved out of 2.0: streaming
request bodies and the 8 MiB buffered cap already ship, so disk spooling is
post-2.0 hardening. Dependencies were corrected too: A2-01 and A2-02 no longer
depend on later cards, A2-10 follows A2-04, and A2-21 follows A2-13.

The 2.0 goal itself is unchanged: one executable contract, two certified
runtimes, and an agent-native production lifecycle. The rule that keeps the
plan honest is also the rule that keeps it efficient: a card ships only when
its named check passes on the integrated tree, and blocked cards do not take a
wave slot.

## Where to look

- [`ROADMAP_2.0.md`](ROADMAP_2.0.md) — the revised plan and evidence.
- [Roadmap to 2.0](https://iron-docs-hom6sa.freebuff.site/roadmap-2.0) — the rendered
  board from `roadmap-2.0.json`.
- [Roadmap to 1.0](https://iron-docs-hom6sa.freebuff.site/tasks) — the 38-card close board.
- [`HOT_RELOAD.md`](HOT_RELOAD.md) — the reload manual and limits.
- [`README.md`](README.md) — the full 1.0.0 manual.

The short version: 1.0 is tagged, the reload budget is met locally and waits
for its first live CI run, two external 1.0 cards stay open, and 2.0 is a
smaller, sequenced plan with two fewer cards and one honest blocked lane.
