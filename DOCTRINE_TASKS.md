# Doctrine work — the evidence wave

This is a new task list cut from [`DOCTRINE.md`](DOCTRINE.md) and
[`FALSIFIERS.md`](FALSIFIERS.md), not from the Rails feature backlog. It exists
because the ledger already names four promises whose evidence is weaker than
the promise: P2 and P3 are source-level properties, P5 has no SQL-injection
round trip, P7 has no mechanical edge index, and P8 has no check that its
evidence names still exist.

The rules are [`PORTING.md`](PORTING.md#the-rules). Every card below owns
disjoint files, names the promise it serves, and is done only when a test fails
without it. A card that changes no public API still needs the same test and doc
work as a feature card.

## The board

| Card | Promise | What was missing | Status |
|---|---|---|---|
| E1 | P2, P3 | A test that observes whether `save` validates and whether a dropped builder touches storage. | shipped |
| E2 | P5 | A hostile value posted through a real SQLite route, read back unchanged, with the table intact. | shipped |
| E3 | P8 | A mechanical check that every test named in `FALSIFIERS.md` still exists. | shipped |
| E4 | P7 | A user-facing edge index whose links and README claims are checked. | shipped |
| E5 | P2, P3, P5, P7, P8 | The ledger and the evidence text still describe the old state. | shipped |
| E6 | all ten | The site board and roadmap snapshot do not show this wave. | shipped |

## Gate

Run on 2026-12-12 on the integrated tree:

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — 2,557 passed, 43 ignored.
- `cargo test -p iron-cli generated_project_compiles` — 2 passed from a fresh
  resolve; the generated manifest pins `socket2 = "=0.6.5"`.
- `cargo run -p rust-anything -- prove . --timeout 2400` — 4 of 4 stages
  proved; 2,557 passed, 0 failed. The longer timeout is needed because the
  prover test stage took about 13 minutes on this machine.
- Site `bun run check` — docs regenerated; internal and external links pass.
- Re-checked on 2026-12-13: `cargo test --workspace` — 3,020 passed, 45
  ignored. The prover was not re-run.

## E1 · Make P2 and P3 falsifiable

**Promise.** P2: `save` writes and does not validate. P3: a query executes only
when awaited.

**Gap.** Both are source-level claims. No test observes a validation call from
`save`, and no test holds an unawaited builder and watches the adapter.

**Owns.** `crates/iron-orm/src/tests/falsifiers.rs` (new) and the `mod
falsifiers;` line in `crates/iron-orm/src/tests.rs`. No other file.

**Acceptance.**

1. A test model has a `Validate` impl that records that it ran and rejects an
   empty title. `save` writes the row, the recorder stays untouched, and a
   direct `validate` call both records and rejects.
2. A counting adapter is wrapped in a `Database`. Building and dropping a
   `QueryBuilder` leaves the read counts unchanged; `all().await` and
   `first().await` select exactly once, and `count().await` counts exactly
   once.

**Falsifier.** The first test fails if `save` starts calling `validate`; the
second fails if construction, `Drop`, or a lazy path reads storage.

**Done when.** `cargo test -p iron-framework orm::tests::falsifiers` passes. The
assertions are the mutation checks: a `save` that calls `validate`, or a
builder that selects on construction or drop, fails them.

## E2 · Make P5's SQL-binding gap a route test

**Promise.** SQL values are bound, not interpolated.

**Gap.** The bind path is tested only as a source property and through an
adapter contract script. No hostile value goes through a route and comes back.

**Owns.** `examples/blog/tests/blog.rs`, appended one test. Preserve every
existing test and helper.

**Acceptance.** On the SQLite build, with a valid CSRF token and session, submit
a post whose title is `'); DROP TABLE posts; --`. The response is a redirect,
the post is found by its exact title, the show page contains it, the table still
answers a count, and the stored title is byte-identical.

**Falsifier.** The test fails if a value is formatted into SQL: the table is
dropped, the row changes, or the exact-title read fails.

**Done when.** `cargo test -p blog sql_values_are_bound_on_the_sqlite_route`
passes.

## E3 · Make P8's evidence index checkable

**Promise.** Tests are evidence, not decoration.

**Gap.** `FALSIFIERS.md` says test names drift and are checked by search. A
renamed or deleted evidence test leaves a dead citation.

**Owns.** `crates/iron/tests/falsifier_index.rs` (new). Read `FALSIFIERS.md`
and the workspace source; change neither.

**Acceptance.** Extract the function-shaped names cited in the Evidence
paragraphs of `FALSIFIERS.md`, normalize Markdown line breaks, and assert each
one still appears as a Rust function in the workspace. Ignore paths, code spans
with spaces, generic syntax and obvious API names. The test prints every
missing name in one failure.

**Falsifier.** Delete or rename a cited test and this test fails.

**Done when.** `cargo test -p iron-framework --test falsifier_index` passes.

**Limit.** This detects missing evidence, not a test that still passes when its
behaviour is deleted. That mutation gap stays named in P8's status.

## E4 · Make P7's edge list checkable

**Promise.** A limitation is named where it is caused.

**Gap.** The README's "Not implemented" list and the module docs are prose with
no link check. Moving a module or deleting a bullet is invisible.

**Owns.** `LIMITATIONS.md` (new) and `crates/iron/tests/limit_index.rs` (new).
No README edit in this card; E5 links the index.

**Acceptance.** `LIMITATIONS.md` is a table with unique IDs, a code path, a
documented path and a needle. The test checks every code and documented path
exists, every documented file contains its needle, and there are at least ten
rows covering snapshots, fsync, SQLite WAL, single-process files, multipart
buffering, image processing, mail and cable brokers, i18n scope, the console
and the benchmark ranking.

**Falsifier.** Delete or move any indexed target without updating the table,
and the test fails.

**Done when.** `cargo test -p iron-framework --test limit_index` passes.

**Limit.** This checks that the index points at living prose, not that the
prose is semantically complete; P7's status says that part is review.

## E5 · Integrate the evidence into the ledger

**Owns.** `FALSIFIERS.md`, `DOCTRINE.md`, `README.md`, `PORTING.md`,
`DOCTRINE_TASKS.md` and the new README link to `LIMITATIONS.md`.

**Acceptance.** P2, P3 and P5 name their new tests; P7 links the index and its
mechanical limit; P8 names the index check and keeps the mutation limit. The
task list marks E1–E6 shipped with the gate result. `PORTING.md` records the
wave in the same style as A–E.

**Done when.** `bun run check:docs` and `bun run check:links` pass.

## E6 · Repopulate the board

**Owns.** `site/public/tasks.html`,
`site/public/design/card-board/roadmap-1.0.json` and the card-board snapshot
prose that quotes its counts.

**Acceptance.** A third stream, **Doctrine**, shows the six cards as shipped.
The board totals move from 18 of 32 to 23 of 38, the filter counts include the
new stream, and no lane or filter loses a card. The roadmap snapshot agrees.

**Done when.** The site checks pass and the board renders the new stream at
desktop and 320 px without overflow.

## Decision test for this wave

These cards do not add a mechanism, a route or a type. They make existing
claims falsifiable, so the doctrine questions collapse to one: **can the claim
be tested at the level it is made?** For P2/P3 it is the ORM seam, for P5 it is
the blog's real route, for P7 it is the documented edge, and for P8 it is the
evidence list itself. Each card states the cost (a test-only model, one
end-to-end test, a prose index) rather than hiding it.
