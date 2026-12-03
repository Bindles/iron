# The ironrails doctrine

This is the document we argue with. It says what the project optimises for,
what it refuses to do, and how to decide when a Rails feature has no obvious
Rust translation. When a pull request and this document disagree, one of them
has to change on purpose — silently drifting from it is the failure mode.

## The wager

Rails is productive because it makes a small number of decisions for you and
then stays out of the way: a file layout, a naming convention, a resource
route, a controller action, a template path. Rust is safe because it makes you
say what you mean and checks it.

**ironrails is the bet that those two things are compatible** — that Rails'
conventions can be moved into the type system and the file layout instead of
into runtime magic, so an application keeps Rails' shape while the compiler
keeps Rust's promises.

Everything below follows from that bet.

---

## 1. Convention over configuration — but the convention is visible

Rails infers. We infer too, but only where the inference is written down and
can be read from the code that depends on it.

**In the code.** `resources::<PostsController>("posts")` derives the RESTful
route set (seven actions plus the form's `_method` POST), four helper names,
the view directory `views/posts`, the log label and the error page — all from
one argument. `#[derive(Model)]` derives the table name
from the type (`Post` → `posts`), and `#[model(table = "people")]` overrides
it. You can always see where a name came from.

**What it costs.** A convention that guesses wrong needs an escape hatch, and
the escape hatch needs a name. That is why every derivation has an override
rather than a "just rename the file" workaround.

**The rule.** Infer from something the developer wrote in the same file. Never
infer from state that exists only at runtime.

---

## 2. Explicitness over magic

The framework never does something on your behalf that you cannot see in the
call you made.

**In the code.**

- `save` saves. It does not validate. Validation is a method the controller
  calls, so a failed validation is a line you can point at.
- Queries execute when you ask: `.all().await`, `.first().await`, `.count().await`.
  There is no lazy query object that fires at an unexpected time.
- Callbacks are ordinary methods, defaulted on `Model`, declared with
  `#[model(before_save = "method")]`. There is no `method_missing`, no symbol
  table, no `const_missing`.
- Partials are rendered by an explicit `render "form", post: @post`, not by an
  implicit template lookup that falls through three directories.

**What it costs.** More lines than Rails in a controller. A Rails controller
gets `@post = Post.find(params[:id])` before the action for free; here
`run_filter("set_post")` is a match arm you write. The trade is that a reader
can follow the program top to bottom.

**The rule.** If a feature's behaviour depends on code the reader cannot see
from the call site, it is not allowed in the core.

---

## 3. The type system is the DSL

Rails' DSLs are method calls on open classes. Rust's equivalent is traits,
generics and derives. We use them instead of emulating Ruby.

**In the code.**

| Rails | ironrails | Why |
|---|---|---|
| `class PostsController < ApplicationController` | `impl Controller for PostsController` | one trait, checked methods |
| `resources :posts` | `resources::<PostsController>("posts")` | the route knows its handler type |
| `has_many :comments` | `db.has_many::<Comment>("post_id", id)` | the target type is an argument |
| `validates :title, presence: true` | `Validation::new().presence("title", &post.title)` | validations are plain code |
| `before_action :set_post` | `fn filters()` + `run_filter` | no implicit method lookup |

**What it costs.** Rust cannot express "call the method named by this symbol".
Anything Rails does with `send`, `method_missing` or `const_get` has to become
an explicit enumeration — a `match`, a trait method, a registration. That is a
real loss, and pretending otherwise produces worse code, not more compatible
code.

**The rule.** When Ruby's dynamism is the feature, port the *shape* (a filter
list, a callback order) and not the mechanism.

---

## 4. One obvious way

There is one router, one `Adapter` trait, one session store, one template
engine, one error type. A second way to do the same thing is a design failure,
not a convenience.

**In the code.** `resources` is the only RESTful route generator; `nested_resources`
composes it. Storage is one `Adapter` trait with three implementations, and
nothing above the trait knows which one is loaded. Sessions are server-side
only. Templates have one syntax.

**What it costs.** Some use cases are awkward. A read-only resource still goes
through `resources_only`; a custom storage engine means implementing the
`Adapter` contract rather than monkey-patching the ORM.

**The rule.** A new mechanism must replace an existing one, not sit beside it.
If both must exist, the seam between them is the deliverable.

---

## 5. Honest about the edges

Every limitation is named in the README, in the module docs, or in
[`PORTING.md`](PORTING.md). "Not implemented" is a first-class section, not an
embarrassment to hide.

**In the code.** The README states that transactions are snapshots that
serialise writers, not MVCC. It states that SQLite is stricter about `NOT NULL`
than the JSON adapters. It states that a `has_one` reads the first row rather
than enforcing uniqueness. It states that Postgres, mailers, jobs, websockets
and uploads do not exist.

**What it costs.** The project looks less finished than one that hides its
gaps. That is the point: a user who discovers a limitation in production is a
bug report; a user who reads it in the README is a decision.

**The rule.** A behaviour that is surprising must be documented next to the
code that causes it, in the same commit that introduces it.

---

## 6. Prove, don't assert

Tests are evidence, not decoration. A test that cannot fail is not a test.

**In the code.** 418 tests across the framework, the derive, the CLI, the demo
and the prover. The adapter contract is tested by running the *same* operation
script against the in-memory and SQLite adapters and comparing answers. The
blog's 15 end-to-end tests drive the real pipeline — routing, params, CSRF,
filters, controller, ORM, template, session — and one of them runs the whole
app on SQLite. `rust-anything prove .` runs four stages and reports a verdict
per stage; a stage that did not run is **skipped**, never "proved".

**What it costs.** The suite is slower than a unit-only suite and some tests
are integration-heavy. The payoff is that "it works" has a definition.

**The rule.** A new behaviour ships with a test that would fail without it.
When a test cannot be written, say why in the same place you describe the
feature.

---

## 7. Security is the default

The unsafe configuration has to be asked for, by name.

**In the code.** CSRF verification is on for every state-changing request;
`Config::without_csrf()` exists for tests and says so. The session cookie is
`HttpOnly`, `SameSite=Lax`, and `Secure` in production. HTML output is escaped
unless you write `<%-`; a missing value is a hard error in output rather than
a silent blank. SQL values are bound, identifiers quoted, and `PRAGMA
table_info` is the schema source. Static paths that escape `public/` are
refused.

**What it costs.** Some templates need `raw`, and the syntax makes that
visible. Some development setups need `wipe_csrf` or a relaxed cookie, and the
API names the risk.

**The rule.** A default must be the safe one. An escape hatch must say what it
turns off.

---

## 8. Errors are values

There are no exceptions. Every fallible operation returns `Result`, and the
framework converts an error into an HTTP response at exactly one edge.

**In the code.** `Error::not_found` becomes a 404 page, `Error::unauthorized`
a 401, `Error::unprocessable` a 422. Actions use `?` freely. A controller that
wants a different answer overrides `rescue_from`, which the dispatcher consults
before the framework's error page. Inside a transaction, a returned `Err` rolls
the snapshot back; a panic rolls it back *and* resumes unwinding, because a
panic is a bug and must stay visible.

**What it costs.** Error mapping is explicit, and some plumbing is repetitive.
The alternative — exceptions that bypass the code you are reading — is the
thing Rust exists to remove.

**The rule.** No error is swallowed silently. If a failure is ignored, the
code says `let _ =` and a comment says why.

---

## 9. Boring infrastructure, novel conventions

We do not write an HTTP server, a TLS stack, an async runtime or a database
driver. We write the part Rails actually is.

**In the code.** axum + hyper for HTTP and routing, tokio for async, rusqlite
for SQLite, serde for rows. The framework owns the conventions: the resource
DSL, the controller pipeline, the ORM, the template engine, migrations,
sessions, CSRF, the request log.

**What it costs.** We inherit axum's constraints (route overlap panics, matcher
semantics) and tokio's (blocking work must be moved off the reactor). Both are
visible in the code: `rusqlite` work runs on the blocking pool; duplicate routes
are rejected with a message that names the resource.

**The rule.** Spend novelty on the convention layer. Infrastructure is a
dependency unless there is a measured reason it cannot be.

---

## 10. Port the shape, not the archaeology

Rails has twenty years of compatibility layers. We port what a new application
actually uses, in the order a new application needs it.

**In the code.** `resources`, filters, validations, callbacks, associations,
migrations, ERB, flash, sessions, CSRF and a CLI are in. ActionMailer,
ActiveJob, ActionCable, ActiveStorage, the asset pipeline and a console are
out, and listed. Within features, we take the modern shape: `form_tag` and
field helpers rather than `form_for`, `has_many_through` with a join model,
reversible migrations rather than `change` magic.

**What it costs.** A Rails application with mailers cannot move here unchanged.
The README says so before you try.

**The rule.** Port what the demo application would use. A feature that exists
only to support a legacy idiom waits until someone needs it.

---

## The porting test

Before writing a card for a new Rails feature, answer these six questions in
the card itself:

1. **Is it convention or implementation detail?** Convention is in scope;
   `ActiveSupport`'s string extensions mostly are not.
2. **Can the type system express it?** If not, the runtime shape must be one a
   reader can see (a list, a match, an explicit call).
3. **Which seam does it belong to?** `Adapter`, `Controller`, `ViewEngine`,
   `Model`, `Router`, `Migrator`. A feature that needs a new seam needs a
   doctrine discussion first.
4. **Can it be tested at the level the claim is made?** End-to-end for
   behaviour, adapter-contract for storage, unit for formatting. A claim about
   a generated app needs a generated app in the test.
5. **Can it be undone?** Migrations get a `down`; public API changes are
   additive; a new default gets an opt-out.
6. **What does it cost at the edges?** Snapshot transactions cost a copy;
   eager loading costs a query; a convention costs an escape hatch. Write the
   cost down next to the feature.

If the answers are not clear, the next artefact is a task card in
[`PORTING.md`](PORTING.md), not a pull request.

---

## Non-goals

These are decisions, not a backlog:

- **Ruby semantics.** No open classes, no `method_missing`, no runtime symbol
  lookup, no monkey-patching.
- **A line-by-line port.** Feature parity is measured by what an application
  needs, not by the size of the Rails source tree.
- **Hot code reloading for Rust.** Templates reload in development; Rust code
  needs a rebuild. Pretending otherwise would be a lie about the language.
- **Performance claims without measurement.** There is no benchmark suite, so
  the README makes no speed claim.
- **Database-level constraints and MVCC.** Column types and string lengths are
  enforced on write; uniqueness and foreign keys are application-level.
  Transactions are snapshots. A real MVCC engine is an adapter project, not a
  patch.
- **A plugin ecosystem before the core is honest.** Extensibility follows
  stable seams; it does not precede them.

---

## What "done" means

A change is done when all of these are true:

- Existing public paths and behaviour still work.
- New behaviour has a test that fails without the change.
- The gate passes: `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo test --workspace`,
  `cargo run -p rust-anything -- prove .`.
- Documentation is updated in the same change — README, module docs, or
  `PORTING.md`.
- Every limitation the change introduces is named.
- A generated application can use it.

The last one is not ceremony. A framework that works only in its own tests is
a library, not a framework.

---

## How we review

A review asks, in order:

1. Does this match an existing seam, or invent a parallel one?
2. Is the public API additive? If not, is the break argued in the description?
3. Does the test prove the claim, or merely execute the code?
4. Are failure modes and limitations documented where a user will hit them?
5. Did any security default loosen? If so, is the new default named?
6. Is there a performance claim? Where is the measurement?
7. Does the README still tell the truth?

"Looks fine" is not a review. Neither is a green CI run.

---

## The name

**iron** for Rust — the language, the guarantees, the tooling. **rails** for the
shape: a convention layer that lets an application be described by its
resources, its routes, its models and its templates.

The project is not Rails in Rust. It is what Rails taught us, rebuilt where
the compiler can hold it.
