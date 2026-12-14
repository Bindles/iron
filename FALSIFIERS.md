# Falsifiers

The ten promises live in [`DOCTRINE.md`](DOCTRINE.md#the-promise-ledger). A
promise without a falsifier is marketing, so each one below names the
observation that would disprove it and the code or test that currently keeps
it. Test names drift; these were checked in the tree at the time of writing
and can be found with `cargo test --workspace` and a search for the name.

Some promises are properties of the source rather than of one test. Those say
so plainly instead of borrowing a test that does not check them.

## P1 — A resource route dispatches to the controller it names

**Promise.** `resources::<C>` builds the handler and the controller name from
the same `C`.

**Falsifier.** A route built through `resources` dispatches to a controller
other than the one it names.

**Evidence.** `Router::resources` registers `dispatch::<C>` and derives the
controller key from the same type (`crates/iron/src/router.rs`).
`application::tests::a_namespaced_resource_dispatches_through_its_prefixed_route`
exercises the namespaced path end to end; `router::tests::
nested_resources_use_the_foreign_key`, `namespace_prefixes_paths_helpers_and_controllers`
and `shallow_nesting_flattens_member_routes_only` check the generated table.

**Status.** Covered indirectly: the dispatch test proves the named controller
ran, not that a second controller could not be substituted. The type system
makes the substitution impossible without editing `resources`.

## P2 — `save` writes; it does not validate

**Promise.** `Model::save` writes the row and never invokes validation.

**Falsifier.** `save` invokes a validation.

**Evidence.** `Model::save` in `crates/iron/src/orm/model.rs` calls only
`before_save`, the adapter write and the after hooks; validation is a separate
`validate` call made by the controller. The test
`orm::tests::falsifiers::save_writes_a_row_that_validation_would_reject`
installs a test-only `Validate` impl that records a call, saves a title that
validation rejects, and asserts the recorder stays untouched; calling
`validate()` directly then sets it. The blog's
`invalid_posts_re_render_the_form_with_errors` shows the controller taking the
validation branch before `save`.

**Status.** Directly tested at the ORM seam: the row is written, the recorder
proves `save` did not call validation, and the same validation rejects when the
controller calls it.

## P3 — A query executes when it is awaited

**Promise.** The builder is inert; `all`, `first` and `count` are the execution
points, and dropping a builder runs nothing.

**Falsifier.** Constructing or dropping a query executes SQL.

**Evidence.** `QueryBuilder::{all, first, count}` in
`crates/iron/src/orm/query.rs` are the only places that reach the adapter;
there is no `Drop` impl. Tests `query::tests::first_last_and_exists` and
`query::tests::count_and_all_returns_both` exercise the builder's execution
points; `sqlite::tests::selects_with_filters_ordering_and_paging` runs the
same kind of query on the SQLite adapter. The test
`orm::tests::falsifiers::a_query_executes_only_when_awaited` wraps a counting
adapter, builds and drops builders with no select or count, then observes
exactly one select after `all().await` and `first().await`, and one count
after `count().await`.

**Status.** Directly tested: construction and drop leave both read counts
unchanged, and only the awaited execution point reaches storage.

## P4 — An action's error becomes an HTTP response at one dispatch edge

**Promise.** An action, filter or CSRF error becomes an HTTP response through
`rescue_from` or the framework error page at dispatch.

**Falsifier.** An action error bypasses dispatch and escapes as a panic or an
unformatted body.

**Evidence.** `dispatch` and `Dispatch::call` in
`crates/iron/src/controller.rs`; `rescue_from_answers_the_errors_it_handles`,
`rescue_from_can_answer_a_csrf_failure`,
`an_around_filter_can_rescue_the_actions_error`;
`application::tests::unmatched_paths_are_404s` and
`production_404s_do_not_name_the_missing_path`; the blog's
`invalid_posts_re_render_the_form_with_errors` for 422.

**Status.** Directly tested for handled errors, 404 and 422. A panic is
explicitly outside the promise (see the not-promised list).

## P5 — The listed defaults are the safe ones

**Promise.** CSRF on for state-changing requests; output escaped unless `<%-`;
SQL values bound; session cookies `HttpOnly`, `SameSite=Lax`, `Secure` in
production; static paths that escape `public/` refused.

**Falsifier.** A default in that list is unsafe, or an escape hatch silently
disables one.

**Evidence.**
- CSRF: `controller::tests::csrf_is_enforced_on_mutations`,
  `csrf_accepts_the_header_as_well_as_the_body`.
- Escaping: `view::engine::tests::interpolates_and_escapes`,
  `view::helpers::tests::link_to_escapes_its_parts`,
  `text_fields_escape_a_hostile_value`, `select_escapes_options_and_falls_back_to_the_value`.
- Cookies: `session::tests::the_cookie_carries_the_attributes_rails_sets`,
  `secure_mode_marks_every_cookie`, `destroying_clears_the_cookie_and_the_entry`.
- Static traversal: `server::tests::static_files_are_served_and_traversal_is_refused`,
  `view::helpers::tests::include_tags_escape_paths_and_refuse_traversal`.
- SQL binding: `crates/iron/src/orm/sqlite/sql.rs` binds every value; the
  test `sql_values_are_bound_on_the_sqlite_route` posts a title that would drop
  the table through the blog's real SQLite route, reads the row back by exact
  title, and keeps all seeded rows.

**Status.** Directly tested, including the route-level SQL-binding case that
was previously a source-level claim.

## P6 — Storage is behind one `Adapter` contract

**Promise.** The framework does not branch on which adapter is loaded.

**Falsifier.** Framework code outside an adapter matches on a concrete
backend, or an adapter-only behaviour leaks into the core.

**Evidence.** `orm::Adapter` is the only storage seam; `Database` holds an
`Arc<dyn Adapter>`; `sqlite::tests::both_adapters_agree_on_the_query_script`
runs the same script on memory and SQLite and compares the answers,
`tests/postgres.rs` and `tests/mysql.rs` each compare their server with
memory, the JSON file and SQLite, and
`like_folds_all_of_unicode_like_the_other_adapters` does the same for `LIKE`.

**Status.** Tested on five adapters: memory, JSON file, SQLite, PostgreSQL and
MySQL/MariaDB. The PostgreSQL and MySQL tests are `#[ignore]`d by default
because they need live servers; set `IRON_POSTGRES_URL` or `IRON_MYSQL_URL`
and run them with `--ignored`. Both network databases run; no adapter card is
open.

## P7 — A limitation is named where it is caused

**Promise.** A limitation is documented next to the code that causes it (or
in the named edge list), not discovered in production.

**Falsifier.** A user can discover a limitation only in production or by
reading the source.

**Evidence.** Module docs beside the transaction code
(`crates/iron/src/orm/`), the file adapter, SQLite strictness, `has_one`, the
template subset, the layer-5 crates' divergence sections; the README's "Not
implemented"; `PORTING.md` for the remaining work.

**Status.** The index in [`LIMITATIONS.md`](LIMITATIONS.md) lists each edge
with the code path that causes it and the prose that names it. The test
`every_limitation_points_at_living_prose` in
`crates/iron/tests/limit_index.rs` fails when an indexed path or sentence is
moved or deleted; the completeness of the prose is still a review property.
The layer-5 limits (single-host `FileBus`, no broker, no spooled uploads) are
recorded in the module docs and in [`AUDIT.md`](AUDIT.md).

## P8 — Tests and the prover are evidence, not decoration

**Promise.** A test can fail, and the prover reports a skipped stage as
skipped rather than proved.

**Falsifier.** A test still passes when its behaviour is deleted, or a skipped
prover stage is reported as proved.

**Evidence.** The workspace suite; `crates/rust-anything` runs the four
stages (`parse`, `build`, `lint`, `test`) and prints `proved` per stage, with
the test count in the `test` line. `cargo run -p rust-anything -- prove .`
is the gate command.

**Status.** The test `every_test_named_in_the_falsifiers_still_exists` in
`crates/iron/tests/falsifier_index.rs` extracts the test names cited in the
Evidence paragraphs above and fails when one is renamed or deleted. That closes
the dead-citation half. The prover still reports stage verdicts, not mutation
coverage: a test that survives deletion of its behaviour would still be
counted, and no mutation harness exists. The claim is evidence-in-good-faith,
not a proof.

## P9 — Transactions are native where possible, snapshots otherwise

**Promise.** SQLite uses `BEGIN`/`COMMIT` and savepoints for nesting; the
memory and file adapters copy the database and restore it on error. Both
serialise writers. Neither claims row-level isolation or MVCC.

**Falsifier.** The docs claim MVCC, or they call a snapshot a native SQL
transaction (or the reverse).

**Evidence.** `Database::transaction`, the native branch, `snapshot`/`restore`,
and the module docs;
`orm::tests::extras::native_transactions_roll_back_commit_and_nest`,
`orm::tests::extras::a_cancelled_transaction_leaves_the_connection_usable`,
`orm::tests::transactions::a_transaction_undoes_every_write_when_it_fails`,
`nested_transactions_are_savepoints`,
`a_panic_rolls_back_before_it_unwinds`, `two_transactions_serialise`,
`a_write_on_another_handle_waits_for_a_rollback`.

**Status.** Directly tested. The native path is one round trip; the fallback's
cost (a full copy and an exclusive write lock) is documented in the same
module.

## P10 — No performance claim without a measurement

**Promise.** The project does not quote a speed, throughput or latency claim
it did not measure.

**Falsifier.** A README, site page, post or issue quotes a speed, throughput
or latency claim the project did not measure.

**Evidence.** `crates/iron/benches/request.rs` measures route lookup,
nested-params parsing, inline and named view rendering, JSON serialisation,
plain and gzip static files, SQLite find, session mint and commit, and
in-process dispatch with a dependency-free harness
(`cargo bench -p iron-framework --bench request`).
`crates/iron/benches/socket.rs` measures the same routes twice, through
`Router::oneshot` and over a real keep-alive loopback socket served by
`axum::serve`, including a bare-axum socket baseline. The README quotes both
sets of measurements as machine-dependent, not as a comparison.

**Status.** The falsifier is the absence of an unmeasured claim, and it holds:
the README publishes the in-process and socket ranges as machine-dependent
measurements, explicitly not a comparison, and no marketing page turns them
into a speed claim. `DOCTRINE.md`'s P10 row now says the same.

## What is not promised

The ledger's boundary list, checked against the tree:

| Not promised | Still accurate? |
|---|---|
| **Production readiness** | Yes. 0.1.0, no deployment story, no security audit, no load test. |
| **Drop-in Rails compatibility** | Yes. Shape, not API; no compatibility suite. |
| **No panics** | Yes. A panic is a bug; `dispatch` does not catch it. |
| **Durable file writes across power loss** | Yes. The ORM file adapter renames but does not `fsync`; the new jobs `FileAdapter` has the same boundary and says so. |
| **SQLite WAL mode and busy timeout** | Yes. The adapter requests both and ignores the results. |
| **Multi-process access to the file adapter** | Yes for the ORM file adapter (in-memory lock). The jobs `FileAdapter` is also documented single-host; the cable `FileBus` is multi-process but single-host and at-least-once. |
| **Streaming for every route** | Partly. A route registered with `stream_bodies` reads a `RequestBodyStream` and its cap is checked per chunk, with no disk spool. Buffered routes still assemble the body with the 8 MiB cap. |
| **Row-level isolation / MVCC** | Yes. SQLite is native; memory and file are snapshots. Neither is MVCC. |
| **Referential integrity and uniqueness at the database level** | Yes. Application-level only. |
| **Encrypted or signed session payloads** | Yes. The cookie is an opaque bearer ID. |
| **A security audit** | Yes. The rounds in [`AUDIT.md`](AUDIT.md) are code reviews by an independent agent, not a security audit. |
| **Stable 1.0 API** | Yes. 0.1.0; the recent stages added breaking changes (see [`UPGRADING.md`](UPGRADING.md)). |
| **Performance parity or superiority** | The boundary still holds, but its stated reason ("No benchmark exists") is stale: in-process and socket suites now exist and have measured numbers, while no same-conditions cross-framework result or parity/superiority claim is made. |
| **A maintained ecosystem** | Yes. One maintainer, one template engine, no plugin API. |
