# ORM scorecard: iron vs ActiveRecord

This directory holds one measurable answer to two questions:

1. When is iron's ORM **on par** with modern ActiveRecord?
2. When has it **surpassed** ActiveRecord by at least 10%?

The answer is a score out of 100, where 100 is ActiveRecord 8.1.4.1 on the
same machine, schema and workloads. `scripts/orm-score.mjs` computes it from
three checked-in files:

| File | What it holds |
|---|---|
| `scorecard.json` | the weighted feature matrix and the performance weights |
| `rails.json` | the measured ActiveRecord 8.1.4.1 run |
| `iron.json` | the measured iron run |

Run it with Bun (the site and the project's other scripts use Bun):

```bash
bun scripts/orm-score.mjs            # human-readable
bun scripts/orm-score.mjs --json     # machine-readable
bun scripts/orm-score.mjs --check    # exit 1 below the +10% target
```

## The formula

```
capability  = 100 * sum(iron points) / sum(Rails points)
performance = 100 * weighted geometric mean(iron throughput / Rails throughput)
total       = 0.60 * capability + 0.40 * performance
```

The weights are 60% capability and 40% speed. Capability gets the larger share
because a fast ORM that cannot express the application is not more powerful.
Speed gets 40% because the work still has to finish: a feature that exists but
is an order of magnitude slower is not parity.

The targets are fixed in `scorecard.json`: `100` is total parity, `110` is
"surpassed by at least 10%", and `capability_parity` is **80**. The script
exits non-zero below 110 or below 80% capability when `--check` is passed, so
both the 80% feature-parity goal and the 10% total goal can gate a release.

## Capability: what counts

`scorecard.json` lists the modern ActiveRecord core-ORM surface in 14
categories and 123 weighted points: CRUD and identity, query composition,
projection and aggregates, batching and bulk writes, associations, callbacks,
validations, dirty tracking, transactions and concurrency, migrations and
schema, adapters, model mapping, query safety, and the Rails-shaped call
surface. It includes the model-mapping features that are still missing
(`normalizes`, custom serialization, composite primary keys, strict loading,
enums and single-table inheritance), so the 86.8 is not produced by leaving
hard features out.

Each item has a weight. `rails` is 1 when Rails 8.1 has the feature (the
baseline). `iron` is 1 for a full equivalent, 0.5 for a partial equivalent,
and 0 for a missing feature. The `why` field on a missing item says what is
missing, in one sentence.

An item with `iron > 0` must name its evidence:

- a test name, which must exist as `fn <name>` under
  `crates/iron/src/orm/`, or
- a source file under `crates/iron/src/orm/`.

The scorer fails when evidence is missing. A feature is not counted because a
doc comment says so; it is counted because a test or the implementation is in
the tree.

Equivalent shapes count as equivalents, and the matrix says when. For example,
`has_many` is a generated method with an ambient database rather than a proxy,
`dependent: :destroy` is an explicit call, and one `validate` method takes the
place of Rails' conditional validation options. Missing features are not
renamed as equivalents: STI, polymorphic associations, enums and foreign keys
are marked 0. Connection pooling is marked 1 for the bounded
PostgreSQL and MySQL pools; SQLite and memory keep a single connection.

## Performance: what is measured

Both scripts create the same SQLite file schema, seed the same rows and run the
same 17 scenarios with the same operation counts:

| Scenario | Work |
|---|---|
| `find_by_id` | 20,000 primary-key finds |
| `where_limit` | 2,000 "published, newest 20" lists |
| `count` | 5,000 filtered counts |
| `pluck` | 300 two-column plucks of 100 rows |
| `preload` | 300 two-query eager loads over 20 parents |
| `find_each` | 3 full walks of 10,000 rows |
| `where_in` | 1,000 queries over 50 ids |
| `exists` | 5,000 existence checks |
| `sum` | 1,000 sums |
| `insert` | 1,000 single-row creates |
| `update` | 1,000 dirty-aware saves through `Tracked` |
| `destroy` | 1,000 single-row deletes |
| `transaction_insert` | 3,000 inserts in one transaction |
| `bulk_insert` | 10,000 rows through `insert_all` |
| `upsert_all` | 10,000 rows through `upsert_all` |
| `update_all` | 300 bulk updates |
| `delete_all` | one delete of 10,000 rows |

Rules that keep the comparison fair:

- Same schema, same indexes, same seed (10,000 posts, 20,000 comments), same
  operation counts. Seed time is not measured.
- `update` uses `Tracked`, iron's explicit dirty tracking, so both sides write
  only the changed attributes. A plain `Model::save` writes the whole row and
  is not measured here.
- File-backed SQLite in WAL mode for both. `synchronous` keeps the SQLite
  default on both sides.
- Both sides run one small warm-up before the timed scenarios, then one timed
  pass. The run order is sequential, never side by side, so the two processes
  do not compete for CPU or disk.
- Ruby 4.0.6 (`x64-mingw-ucrt`), ActiveRecord 8.1.4.1, sqlite3 2.10.2 on the
  SQLite 3.54.1 library, against a Rust release build (`lto = "thin"`, one
  codegen unit) on the bundled SQLite 3.46.0. The library versions differ, so
  a query planner change can move a ratio; the reports record both.
- A scenario's score is `iron throughput / Rails throughput`. The performance
  score is the weighted geometric mean of those ratios, so one slow scenario
  cannot be hidden by an unrelated fast one.
- `upsert_all` passes complete timestamp columns on both sides and disables
  Rails' automatic timestamp maintenance (`record_timestamps: false`), so the
  comparison measures the same write.

## Current result

Measured on Windows x86_64. The performance reports are stamped December 14,
2026 (iron) and December 12, 2026 (Rails), UTC; the capability matrix includes
the A2-11 constraints and callbacks slice (2026-12-20):

```
capability                       86.8 / 100  (target 80.0)
performance (geometric mean)    295.7 / 100
total (60% / 40%)               170.3 / 100
```

That is **86.8% capability parity** and **70.3% above ActiveRecord** on the
total score, against the 80% capability and +10% targets. By item, 85 of the
105 are full, 5 are partial and 15 are missing; the weighted score is higher
than a raw feature count because heavily used features carry more weight. The
result is not a claim that iron implements every Rails feature: it does not. It
is a claim that the combination of supported features and measured speed is
ahead on this expanded core-ORM matrix.

The two slowest scenarios are named rather than hidden:

- `update` 0.80x: the scenario uses `Tracked`, iron's dirty-aware path, so both
  sides write only changed columns. A plain `Model::save` still writes the whole
  row, and that path is not measured here.
- `delete_all` 0.80x: both run one `DELETE`; Rails' run was 13 ms against
  iron's 16 ms in this measurement.

`sum` is within 3% (1.00x when rounded): both run one `SUM`; Rails' run was
337 ms against iron's 348 ms in this measurement.

`insert` is at parity (1.00x). The large gains are in transactions (9.7x),
bulk insert (11.2x) and upsert (8.6x), where multi-row statements replace a
statement per row, and in eager loading (6.1x), where one query replaces one
per parent.

## Rails ORM test port (O-02)

Status: partial, first wave 2026-12-18. Fourteen shared cases under
`conformance/cases/orm/rails_*.json` port or adapt Rails ActiveRecord 8.1.4.1
tests to the shared conformance kit: eleven direct ports and three documented
adaptations. Each case carries its `rails:` source and passes on both the iron
and Go hosts.

| Shared case | Rails 8.1.4.1 source | Mapped behavior |
|---|---|---|
| `orm.rails.persistence.create_post` | `persistence_test.rb#test_create` | save then find a new row with defaults |
| `orm.rails.persistence.update_post` | `persistence_test.rb#test_update_object` | create, read, update title, read back |
| `orm.rails.persistence.destroy_post` | `persistence_test.rb#test_destroy` | find, destroy and find again |
| `orm.rails.timestamps.update_changed_record` | `timestamp_test.rb#test_saving_a_changed_record_updates_its_timestamp` | changed save advances `updated_at`, keeps `created_at` |
| `orm.rails.relations.order_limit_offset` | `relations_test.rb#test_finding_with_order_limit_and_offset` | ordered `limit` and `offset` slices |
| `orm.rails.relations.descending_order` | `relations_test.rb#test_finding_with_assoc_order` | descending `order` on every row |
| `orm.rails.relations.where_hash_conditions` | `relations_test.rb#test_find_on_hash_conditions` | hash equality `where` returns matching rows |
| `orm.rails.associations.has_many_default_order` | `associations/has_many_associations_test.rb#test_finding_default_orders` | association returns PK default order (adapted: Rails declares order in scope) |
| `orm.rails.associations.has_many_where_hash` | `associations/has_many_associations_test.rb#test_counting_with_single_hash` | association filters by a hash condition |
| `orm.rails.associations.has_many_through_desc_order` | `associations/has_many_through_associations_test.rb#test_ordered_has_many_through` | through association ordered descending (adapted: order passed on request) |
| `orm.rails.associations.belongs_to_after_foreign_key_change` | `associations/belongs_to_associations_test.rb#test_reassigning_the_parent_id_updates_the_object` | belongs_to returns new parent after `post_id` changes (adapted: stateless lookup, no cached proxy) |
| `orm.rails.validations.presence` | `validations/presence_validation_test.rb#test_validates_presence_of_non_association` | blank required field fails, set field saves |
| `orm.rails.validations.uniqueness` | `validations/uniqueness_validation_test.rb#test_validate_uniqueness` | duplicate unique value fails, own value and new value save |
| `orm.rails.validations.belongs_to_presence` | `validations/association_validation_test.rb#test_validates_associated_missing` | missing parent fails, existing parent saves |

Source files live under `activerecord/test/cases/` in Rails 8.1.4.1. These 14
cases landed under fixture spec v7 and use the existing models, validation
rules, associations, model operations and clock; no table, route, seed or rule
changed for them. The fixture contract is now v9 after the storage, A2-11 and
A2-12 additions.

Three cases are adaptations, not full ports:

- `has_many_default_order`: Rails' `Firm.clients` declares `order "id"` in the
  association scope; the fixture contract has no association scopes, so the
  case asserts the fixture contract's primary-key default order without a
  request order.
- `has_many_through_desc_order`: Rails declares `order posts.id DESC` on the
  through association and loads with `includes`; the fixture contract has no
  association scopes or server-side includes, so the case passes `order: "-id"`
  on the association request.
- `belongs_to_after_foreign_key_change`: Rails also asserts a loaded proxy
  becomes stale; the fixture model endpoint is stateless, so the case checks
  only the final lookup after the foreign-key update.

### Direct `iron::orm` runner (second wave, 2026-12-18)

The shared model endpoint in `examples/conformance` is a SQLite shim separate
from `iron::orm`. The second wave adds `crates/iron/tests/rails_orm_port.rs`,
which executes 31 Rails ActiveRecord 8.1.4.1 tests directly through the real
`iron::orm` API on both the in-memory adapter and SQLite. It covers persistence
(4), timestamps (2), relations (5), associations (4), validations (2),
callbacks (8), dirty tracking (4), nested attributes (1) and optimistic locking
(1). Each test names its `rails:` source in a doc comment. Run it with:

```bash
cargo test -p iron-framework --test rails_orm_port
```

The direct runner adapts the same differences as the shared cases: no declared
association scope or cached association proxy, explicit validation instead of
`save` validation, hook methods returning `Err` instead of `throw(:abort)`,
`destroy` returning `bool`, and `save_with_nested` as an explicit call. Other
adaptations are documented beside each test. It adds direct proof for
callbacks, dirty tracking, nested attributes and optimistic locking, which the
shared fixture contract does not expose yet.

### ORM constraints and callbacks (A2-11, 2026-12-20)

The ORM depth slice adds three `iron::orm` capabilities with direct proof on
both the in-memory adapter and SQLite:

- **Validation contexts.** `Validate::validate_in(ValidationContext)` adds
  `ValidationContext::Create`, `ValidationContext::Update` and named
  `ValidationContext::Custom` / `ValidationContext::parse` contexts; the
  default delegates to `Validate::validate`, so existing models are unchanged.
  `validate_create()` and `validate_update()` are the common shortcuts.
- **Scoped uniqueness validation.**
  `Database::validate_uniqueness::<M>(field, value)` returns a `Uniqueness`
  builder with `.scoped_by(column, value)`, `.except(id)` /
  `.except_id(Option<i64>)`, `.message(...)` and async `.validate()`. It runs
  one query, returns a normal `Validation` with Rails' `has already been
  taken` message, skips null values, and refuses unknown field or scope
  columns. `Validation::merge` combines it with synchronous rules.
- **Transaction outcome callbacks.** `Model::after_commit` and
  `Model::after_rollback` (and `#[model(after_commit = "method")]` /
  `#[model(after_rollback = "method")]` in the derive) run only after the
  outermost transaction commits or rolls back. A save outside a transaction
  commits immediately and runs `after_commit` before returning. Inside a
  transaction the hooks are deferred until commit; a committed savepoint
  merges its queue into the parent, and a rolled-back savepoint runs
  `after_rollback` for its own records only. Deferred hooks run on a record
  decoded from the row snapshot after the outcome; errors from `after_commit`
  are returned after the commit stands.

The direct runner is `crates/iron/tests/orm_constraints.rs` (10 tests) and is
run with:

```bash
cargo test -p iron-framework --test orm_constraints
```

It proves on memory and SQLite that commit hooks do not run during the
save/inside the transaction, run after commit, rollback hooks replace commit
hooks on failure, savepoint hooks wait for the outer outcome, and a failing
`after_commit` does not undo the commit. The scoped uniqueness and validation
context tests cover create/update/named contexts, duplicate same-scope rows,
different tenants, self-exclusion on update, multiple scope columns and the
default/custom messages.

**Shared ORM cases (fixture spec v11).** The shared contract now exposes the
A2-11 slice on both fixtures:

- Model validation rules may carry optional `scope` columns for uniqueness and
  an optional `on` context list. `save` and `update` accept a `context` string;
  rules without `on` always run, and rules with `on` run only when the context
  matches. Uniqueness skips null values, compares the scoped columns and
  excludes the updated row.
- The model endpoint adds `op: "transaction"` with `outcome: "commit"|"rollback"`
  and `attributes`: the row is inserted inside the transaction, callbacks are
  queued but not run before the outcome (`callbacks_before_outcome: []`), commit
  keeps the row and records `after_commit`, and rollback removes the row and
  records `after_rollback`. Validation failure runs no callbacks.

Two shared cases under `conformance/cases/orm/` pass on iron and Go with the
same `cases_hash`:

- `orm.validation_contexts_scoped_uniqueness` proves create/update/custom
  context messages, default/unknown contexts skipping context-gated rules,
  scoped duplicate refusal, another tenant reusing the value, and
  self-exclusion on update.
- `orm.transaction_callbacks` proves deferred commit and rollback callbacks,
  committed-row retention, rolled-back-row removal and the validation-failure
  no-hook path.

The direct tests above remain the proof on the real `iron::orm` API on memory
and SQLite; the shared fixture model endpoint is still a separate SQLite shim
(Go mirrors it in memory).

O-02 stays partial. The wider Rails ORM model, association, query and
persistence suite, callback variants (conditional/around callbacks), cached
association proxies, association-scope declarations and locking on destroy
are not ported. Validation contexts, scoped uniqueness validation and
`after_commit`/`after_rollback` are implemented in `iron::orm`, directly tested
on memory and SQLite, and covered by the two shared fixture spec v11 cases
above. The Rails suite itself was not run in this workspace; the sources were
read from Rails 8.1.4.1 and mapped to the fixture spec and the `iron::orm` API.

## Reproduce

Prerequisites: Rust, Ruby with the `activerecord`, `activemodel` and `sqlite3`
gems, and Bun or Node 20+ for the scorer. The benchmark scripts pin
ActiveRecord 8.1.4.1 in the checked-in reports.

```bash
# 1. ActiveRecord side (uses a temporary SQLite file)
ruby conformance/orm/rails_bench.rb --out conformance/orm/rails.json

# 2. iron side, release build
cargo run --release -p iron-framework --example orm_bench -- --out conformance/orm/iron.json

# 3. score
bun scripts/orm-score.mjs --check
```

Install the two gems once when they are not present:

```bash
gem install activemodel -v 8.1.4.1 --no-document --ignore-dependencies
gem install activerecord -v 8.1.4.1 --no-document --ignore-dependencies
gem install sqlite3 --no-document
```

`--quick` on the Rails script runs 10% of every scenario for a smoke test; do
not score a `--quick` report.

## Limits, stated plainly

- The performance numbers are one machine, one operating system (Windows
  x86_64), one SQLite file and one run. Absolute throughput will differ on
  another machine; the ratio is the claim.
- Only SQLite is benchmarked. The PostgreSQL and MySQL adapters exist, but a
  fair network database comparison needs a server and a latency budget that
  this repository does not pin.
- `--check` verifies the targets and that every supported item has evidence;
  it does not run the tests. Run `cargo test -p iron-framework --lib orm` (or the wider
  suite) before you trust a score.
- The capability scale is a judgement. The weights and the missing list are in
  `scorecard.json`, so a reader can disagree item by item instead of arguing
  with a single number.
- ActiveRecord is the baseline, not the ceiling. If Rails adds a feature, add
  it to the matrix before claiming more.
