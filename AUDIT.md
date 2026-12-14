# Audit record

This is the external-review record for the port. The reviewer was an
independent auditing agent given the tree, the conversation and the gate; it
read the changed code and tests, ran the gate and reported findings without
editing files. It is a code review, **not a security audit** — the
not-promised list's "A security audit" entry still stands.

Sixteen rounds have been run: three on the Stage 1/Stage 3 tree, three on the
Stage 4–7 wave, three on the final pass that closed stage 5's implicit TLS
gap and criterion 3, three on the finished 1.0 tree, and four around the
network adapters and the embedding/feature work. This file records the rounds
that have reported, not a review that has not happened.

## Round 1 — Stage 3, first pass

Scores: SPEC 7, DESIGN 7, CORRECTNESS 8, QUALITY 7.

| Finding | Answer in the tree |
|---|---|
| Nested rows were extracted from raw params, so a posted `created_at` or an unknown column could reach the child write. | `Params::permit_nested` filters each row; the blog uses it (later replaced by `Params::nested_rows`, which filters and orders in one call). `updating_a_post_filters_nested_comment_attributes` posts a `created_at` on an existing child and asserts the stored timestamp survives. |
| A 422 re-render dropped the comment the user had typed. | `Post::create` carries the first filtered row into `@nested_comment`; `an_invalid_post_keeps_the_typed_nested_comment` asserts it is rendered back. |
| Nested indices were visited lexicographically (`0, 10, 2`), not in form order. | `Params::nested_rows` sorts numeric keys; `nested_rows_are_filtered_ordered_and_drop_non_objects` covers `10` before `2`. |
| A child row was merged without a `Default` starting point, so a partial row could not work. | `NestedAttributes::Child: Default`; new children start from `default()` and the blog's broad `#[serde(default)]` workaround was removed. |
| Stale module docs and `<%- end %>` examples that the engine rejects. | Rewritten; the engine's block terminator is `<% end %>`. |
| A duplicated locale arm (Russian/Ukrainian) and duplicated form assembly. | A shared locale arm and `finish_form`; behaviour unchanged and the 9-locale table still passes. |

## Round 2 — Stage 3, second pass

| Finding | Answer in the tree |
|---|---|
| **Must-fix:** the nested path bypassed `Comment::validate`, so the post form could store a comment the comment route rejects. | `NestedAttributes::validate_child` (defaulted), called before each child write; a non-empty `Validation` is a 422 that rolls back. The blog forwards to `Comment::validate`. `an_invalid_nested_comment_rolls_the_post_back` posts a 2,001-character body and asserts 422, form re-render and rollback; `an_invalid_nested_comment_on_update_keeps_the_edit_form` covers the update branch. |
| Should-fix: row extraction/order lived in the demo controller. | Moved to `Params::nested_rows` with its unit test; the controller's local helper was deleted. |
| Should-fix: the update-path timestamp test was vacuous on insert. | The insert assertion was removed; the update test is the meaningful one. |
| Should-fix: numeric-sort/non-object tests and field-argument docs. | The `nested_rows` test covers both; `form.rs` has the field-argument table. |

## Round 3 — Stage 3, final pass

- **No must-fix remained.** The reviewer re-ran the gate and confirmed the
  nested-validation must-fix was closed.
- Recommended polish: surface a child error on the nested field instead of a
  form-level `@errors.base` message, and add the update-path 422 test. The
  update-path test was added (`an_invalid_nested_comment_on_update_keeps_the_edit_form`);
  the per-field error placement was **not** changed — the base message is
  shown at the top of the builder form. That remains a known rough edge.
- Also noted, not changed: `view/form.rs` and `view/stage_three.rs` are long;
  the blog repeats the 422 catch block in `create` and `update`; `nested_rows`
  filters through a tree then serialises. These are quality observations, not
  correctness findings.

## Round 4 — Stage 4–7, first pass

Scores: SPEC 7, DESIGN 6, CORRECTNESS 7, QUALITY 6.

| Finding | Answer in the tree |
|---|---|
| **Must-fix:** `HEAD /missing` advertised `content-length: 0` while `GET /missing` sent the error page. | The fallback records the error page's length before clearing the body; `the_in_process_and_socket_paths_agree` now compares `HEAD /missing` with the socket and the GET path. |
| `FileBus` started its cursor at the file's byte length, inside a record another process was appending, then skipped the torn line and lost the record. | `FileBus::end` now returns the position after the last newline (0 when no complete record exists); `the_end_cursor_is_the_last_complete_record` covers torn then completed lines. |
| Multipart boundaries were predictable and unchecked, so a body containing the delimiter could break framing. | The range boundary is salted until the delimiter is absent from the payload; mail's alternative and mixed boundaries are chosen the same way. `the_alternative_boundary_is_absent_from_both_bodies` covers mail; the range path is the same loop. |
| A long ASCII `Subject` was never folded, so a line could exceed RFC 5322's comfort limit. | `encode_header_value` folds ASCII at spaces with `\r\n ` (a single over-long token is left alone); `a_long_ascii_subject_is_folded_without_changing_it` asserts the unfolded text and the line limit. |
| Stale 1.0 text: `FALSIFIERS.md` said the README did not quote the measured numbers, and `PORTING.md` claimed every public item was documented including the prover binary. | The README now quotes the nine measurements as machine-dependent; the claim is narrowed to the library crates (`iron`, `iron-mail`, `iron-storage` deny `missing_docs`); `FALSIFIERS.md` P10 is updated. |

## Round 5 — Stage 4–7, second pass

No new product bug was found in range parsing, `If-Range`, per-route limits,
`FileAdapter`, `FileBus`, signed tokens, attachment ordering or mail MIME/AUTH.
The findings were evidence and 1.0-honesty problems:

| Finding | Answer in the tree |
|---|---|
| The HEAD/404 regression test compared HEAD with HEAD, so it would pass with the bug still present. | `the_in_process_and_socket_paths_agree` now also asserts the in-process HEAD length is non-zero and equals GET's page length adjusted by the method name; the type matches GET. |
| The mail-boundary test would pass with the salt helper deleted. | `choose_boundary` is a free function tested with a chosen digest and bodies containing the unsalted and first salted delimiters; `a_boundary_is_salted_until_no_body_contains_it` requires two salts. |
| The range-boundary collision had no test. | `range_boundary` is a free function; `a_range_boundary_is_salted_when_the_file_contains_it` requires two salts. |
| `PORTING.md` claimed six of seven criteria; criterion 1 also asks for a per-item example. | The status was four of seven at that round: criterion 1 partial, criterion 3 partial after re-checking which tests use a separate process, and criterion 2 blocked. Criterion 3 is met as of the final pass. |
| `AUDIT.md` said six rounds had run when four were recorded. | The intro records the rounds that have reported; this section is round 5. |

The quality observation was closed too: an unbroken ASCII token longer than
the limit is split into adjacent encoded words, and tabs are treated as
whitespace (`a_single_long_ascii_token_is_split_as_encoded_words`).

## Round 6 — Stage 4–7, final pass

Scores: SPEC 7, DESIGN 4, CORRECTNESS 8, QUALITY 5. No must-fix and no new
product bug; the reviewer confirmed the round-5 fixes fail without their
behaviour. Two cheap correctness notes were closed:

| Finding | Answer in the tree |
|---|---|
| `fold_ascii` could still exceed 78 columns when a short word preceded a long token, because the encoded-word block started at the current column. | The block always starts on a folded line; the long-token test now puts a short word before it. |
| `If-Range` was tested with a single range only. | `if_range_applies_to_multiple_ranges` covers a matching ETag (206) and a stale one (200, whole file). |

The remaining findings are the documented gaps and quality observations below.
**STARTTLS is now implemented** and tested against a self-signed local server;
plain SMTP remains the default, so a network deployment must call `starttls()`
or `implicit_tls()`, or terminate TLS in front of the transport. Implicit TLS
landed after this round, with the other layer-5 out-of-process tests; see
PORTING.md's stage-5 card.

Not changed, recorded as quality observations: `server.rs` is long and could
extract its range/multipart code; `signed.rs` repeats token parsing/verifying;
`attachments.rs` repeats row construction; `deliver_later` uses one thread per
delivery; per-item doc examples are absent. The known gaps at the time of
writing are:

- **Implicit mail TLS is absent.** STARTTLS and AUTH PLAIN exist and are
  tested against a fake server, but the default transport is plain, and
  `with_credentials` still permits a plaintext connection for local/test use.
- **Cable has a single-host bus, not a broker.** `FileBus` is a shared JSON-lines
  file: single-host, at-least-once, never compacted, and it cannot see a
  same-length truncation/rotation. Redis or another broker is not implemented.
- **Uploads are bounded, not spooled.** The reader checks the cap per chunk,
  but the body is still assembled in memory. The not-promised "Streaming
  uploads" entry is accurate.
- **Postgres/MySQL are blocked.** Stage 2's network-database adapters need a
  live server (none on this host, no Docker/Podman), so the Stage 7
  "three adapters including a network database" criterion is not met. Memory +
  SQLite are the two adapters that run.
- **Per-item doc examples are not added.** Missing-docs cleanup was in
  progress; this record does not claim every public item has a compiling
  example. The crates' module-level examples are `ignore`d where they need a
  database or a server, with the reason stated.
- **Static fallback has no per-route limit.** `Router::limits` applies to
  matched routes; the static/404 fallback uses the application-wide body cap.
- **The benchmark is machine-dependent.** `crates/iron/benches/request.rs`
  measures more than twenty workloads, including a bare-axum baseline, and the
  README quotes the medians as measurements; there is no cross-framework
  ranking and no CI threshold. `iron dev` now exists and is documented in
  [`UPGRADING.md`](UPGRADING.md).

## Rounds 7–9 — the final pass

The last three rounds read the tree that closed stage 5's implicit TLS gap and
criterion 3. The first found three false public claims: the layer-5 count was
stated as 112 where the four crates add to 113, the hand-written landing page
still listed implicit TLS as missing, and the README roadmap said the plan was
landed through Stage 7 where PORTING said five of seven. All three were fixed
and the generated pages regenerated. The second found one stale public doc
sentence — `with_credentials` pointed a port-465 reader at `starttls()`, which
clears implicit mode — and it now names both modes. The third found no product
bug and confirmed the tree at five of seven: criterion 1 (per-item doc
examples) unstarted and named, criterion 2 blocked by the machine.

## Rounds 10–11 — the 1.0 close

Round 10 read the tree that added the PostgreSQL adapter and the per-item doc
examples. It confirmed the gate, the live four-way contract and the counts,
then found three things worth fixing: criterion 1 counted 921 top-level
declarations but 83 of 110 trait methods had no example of their own; nine
`ignore` blocks gave no reason; and a failed `Database::transaction`
rebuilt tables without their indexes, so a `UNIQUE` constraint silently
stopped being enforced. It also found that the PostgreSQL test did not
exercise `ALTER TABLE` or a `Migrator`, and asked for the adapter's
cross-type comparison and one-connection limits to be written down.

Those were fixed rather than argued with. `transaction.rs` now snapshots and
restores indexes, with a memory-and-SQLite regression test that fails without
it; every one of the 110 trait methods has its own example (the doc tests rose
from 979 to 1,062); every `ignore` states its missing state; the live
PostgreSQL test inserts a row before `ALTER TABLE`, proves it survives with a
null new column, runs and rolls back a real migration, and proves a unique
index still rejects duplicates after a failed transaction. The adapter's docs
state the type-coercion and single-connection limits, and the counts moved to
1,828 passing (766 tests + 1,062 doc examples), 33 ignored at that point.

Round 11 read the fixed tree. It found the generated site pages still said
490 unit tests where the README said 491, ten more `ignore` blocks without a
reason (router, `orm/mod`, `query`, `sqlite`, `migrations`), an ALTER
assertion a drop-and-recreate would pass, and audit-marketing wording that
called the code review an audit. All were fixed: the site is regenerated, the
ten reasons are written (the router fragments were deleted where a compiled
example already followed), the ALTER test now proves the row survives, a
PostgreSQL unique index is proven across a rollback, and the not-promised
list says "security audit" everywhere. Round 11 also found the PostgreSQL
`restore` path would silently keep a table if its schema were missing; that
is now an error.

## Round 12 — the final pass

Round 12 read the tree after the fixes above and ran the whole gate: fmt,
clippy, 1,828 tests, the prover's four stages, the live PostgreSQL contract
and the site check. It found no product bug. It found one count that the
round-11 fix itself had made stale: deleting five redundant router fragments
reduced the ignored doc examples from 32 to 27 (iron 21 to 16), while README
and PORTING still said 32 and 21. Both were corrected, the site was
regenerated, and this round was appended. The tree it leaves is the one the
gate reports: seven of seven criteria, 1,828 passing, 27 ignored doc examples
plus the ignored live PostgreSQL test, 1,062 passing doc examples, and
134/134 site links.

## What the review did not find

The rounds did not find a route dispatching to the wrong controller, a
validation hidden inside `save`, a lazy query executing on drop, an action
error escaping dispatch, an unsafe default in the P5 list, or a concrete
adapter matched in framework code. Absence of a finding is not proof; the
falsifiers in [`FALSIFIERS.md`](FALSIFIERS.md) say what would disprove each
promise.

## Round 13 — MySQL, the fifth adapter

Round 13 read the tree after A6 landed both network adapters. It found no
adapter correctness bug: it independently ran the live MySQL and PostgreSQL
contracts and both passed, including the four-way operation script, `ALTER
TABLE`, `Migrator` run and rollback, unique-index rollback, paging, null
ordering and restore. The SQLite `IN`/`NOT IN` NULL regression was exercised on
all three adapters.

The remaining gaps were documentation and missing evidence, and all were
fixed rather than argued with. The README's crate map did not show `mysql/` and
its dependency list did not name `mysql_async`; both now do. The new blog
README said migrations ran on the first request when `prepare` runs them at
startup, claimed three tested adapters when the suite builds only memory and
SQLite, and used a SQLite path that resolved under the repository root; the
wording and path are corrected in the blog README, the root README and the
`blog::build` docs. The MySQL contract now inserts a hostile title and proves
it round-trips with the table still present, and filters a string stored in a
JSON column with `LIKE`, and proves an object containing the same text does not
match, so removing value binding or the `JSON_TYPE` branch would fail the
suite. The module docs now say the MySQL 8 native-JSON path is
documented but not exercised, because the live server is MariaDB. A misplaced
rustdoc comment moved to `check_alter_and_migrations`, and the verification
log was removed from the tree.

After the fixes: fmt and clippy clean, the live MySQL contract passes, the blog
suite passes all 28 tests, and the site regenerates with 134/134 internal
links. The measured tree is 1,834 passing (766 tests and 1,068 doc examples),
926 public declarations, 27 ignored doc examples and the two ignored live
contracts.

## Round 14 — the evidence behind the claims

Round 14 independently re-ran both live contracts, the SQLite unit tests and
the blog suite, and checked the counts and the site. It found no adapter
correctness bug. It did find that the new JSON-`LIKE` test proved only the
positive case: a plain `LIKE` would also match a serialized object containing
`needle`, so removing the `JSON_TYPE` guard would still have passed. It also
caught a remaining blog config-table path that named `db/development.json`
instead of the app-anchored file, README's “interchangeable” overstatement for
adapters that `Config` cannot select, and the PORTING card's uncaveated
“MySQL 8 handled as well.”

Those were fixed: the MySQL contract now inserts `{"needle": true}` and
asserts the same filter returns only the string row, so the guard is
necessary; the blog table names the checked-in path; README says five adapters
behind one contract; PORTING states that the MySQL 8 path is documented but
not exercised because the live server is MariaDB; and the untracked gate log
was moved outside the repository. The duplicated MySQL/PostgreSQL harness and
the per-operation `information_schema` read remain acknowledged costs, not
correctness gaps.

After the fixes: fmt and clippy clean, live MySQL contract 1/1, blog suite
28/28, site 134/134 internal links. The measured tree is unchanged at 1,834
passing (766 tests + 1,068 doc examples) and 27 ignored doc examples plus the
two live contracts.

## Round 15 — the last unexercised claim

Round 15 re-ran the focused surface and found no adapter logic bug, but two
reader-facing gaps were worth closing. The README's adapter-equality paragraph
named only SQLite's limits, so it now names MySQL's as well: `LIKE` folds
through `utf8mb4_unicode_ci`, an `int` column is 32-bit, comparisons coerce to
the column type, one connection is shared behind a mutex, and TLS is not
compiled in. The module docs already said the same next to the code.

The documented `DATETIME` path was asserted but unexercised. The live contract
now creates an existing `legacy_times` table with a real `DATETIME`, inserts a
timestamp through SQL, and asserts `find` returns its text form through the
adapter's `CAST(... AS CHAR)` select list. The table is in the test's cleanup
list, so a failed run cannot poison the next one. That test passes against
MariaDB, and it would fail if the timestamp column stopped being cast.

With those two changes the final gate is green on the committed tree: fmt,
clippy, 1,834 passing (766 tests and 1,068 doc examples), the prover's four
stages, the live PostgreSQL contract and the live MySQL contract. The site
regenerates with 134/134 internal links. Round 15 found nothing else worth
another pass; the duplicated network-database harness and the per-operation
`information_schema` read remain stated simplicity costs, not correctness
gaps.

## Round 16 — embedding across generations, optional drivers, and the site

The review of the embedding work found three real ownership and evidence
gaps, all closed. `Application::services` no longer infers host ownership from
a leading count: host migrations are a separate vector, so a generation's
function pointers cannot escape; `AppServices` now lives in its own
`app_services.rs` module instead of growing the application container.
`build.rs` refuses an unverifiable compiler
instead of falling back to an unknown value. The ABI fingerprint now hashes a
sorted feature set emitted automatically from Cargo, rather than a second
hand-maintained driver-bit list.

The same pass caught a stale `766` in MARKETING, a historical-count ambiguity
in PORTING, and a stale build-script explanation; all are corrected. The site
generator now renders the Falsifiers, Audit, Upgrading and demo pages instead
of leaving the README's links to them as 404s, rewrites the demo's relative
links, and does not treat a loopback example URL as an external dependency.

Gate at that round: fmt and clippy clean; 2,051 passing (881 tests and 1,170 doc
examples), 41 ignored; no-default 401; sqlite-only 517 lib tests and 862 doc
Current gate: fmt and clippy clean; 2,012 passing (912 tests and 1,100 doc
examples), 36 ignored; no-default 377; sqlite-only 493 lib tests and 862 doc
examples. The ABI mismatch path is exercised by the host harness with its
comparator; building two differently-featured workers remains an external
host test, not something this crate can run alone. The site is published with
the new pages and the production link check is the verification.

## Round 17 — extracting the reload boundary

The generation seam was extracted into four crates. `abi-fingerprint` owns the
compiler/feature hash for iron's in-process dynamic adapter. `hotreload-cabi` owns
a stable C-ABI magic, a published C header, a versioned JSON HTTP envelope, a
`repr(C)` response buffer, the dynamic loader, an atomic `Reloader`, cargo
builds and a content watcher. `hotreload-axum` owns the Axum fallback service
and the worker `export!` macro; `hotreload-cli` is the generic server. The
boundary carries bytes and four C symbols, not a Router, String, Vec or
application state, so a wrong magic or protocol is a refused load rather than
an unstable-Rust-ABI call. A C worker compiled from the header is loaded by
the test suite when a C compiler is present.

The review found the important failure mode before it shipped: a host would
have freed a worker allocation with the host allocator. `Buffer` now carries a
pointer, length and capacity, and the worker exports `hot_reload_free`; the
host copies the JSON and calls that function. The loader also hard-links each
artifact to a unique name before loading it, so rebuilding does not fail on
Windows while the previous generation is still mapped.

The evidence is real rather than synthetic. A test compiles a bare `rustc`
`cdylib` with the four symbols, loads it through `libloading`, calls it and
checks the response; a second fixture with a changed ABI is refused before a
call; a C worker built from `include/hotreload.h` is compiled and loaded the
same way on this Windows gate. A swap test holds an old generation while reloading and proves it
still answers. The Axum demo was run on Windows: the first request served, a
source edit swapped in a generation without rebinding the listener, a
deliberately broken build kept the old generation serving, and a fixed build
recovered. The generic `hotreload` CLI was run separately against the same
worker and swapped it too. Both used the shipped `CargoBuilder` and `Watcher`,
not a test-only shortcut.

Gate at that round: 2,051 passing (881 tests and 1,170 doc examples), 41 ignored;
`cargo test -p iron-framework --no-default-features --lib` is 401. The Linux and
Current gate: 2,012 passing (912 tests and 1,100 doc examples), 36 ignored;
`cargo test -p iron-framework --no-default-features --lib` remains 377. The Linux and
macOS dynamic loader paths are not executed by this gate, and arbitrary live
state is still not transferred across a reload; both are stated in
`HOT_RELOAD.md` rather than hidden.
