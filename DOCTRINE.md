# The iron doctrine

This is the document we argue with. It says what the project optimises for,
what it refuses to do, and how to decide when a Rails feature has no obvious
Rust translation. When a pull request and this document disagree, one of them
has to change on purpose — silently drifting from it is the failure mode.

It is also not a brochure. A promise in this document is a public claim about
behaviour the project controls. A claim without code and a test behind it is
marketing, and marketing belongs in [`MARKETING.md`](MARKETING.md), where it
can be labelled as such.

The batteries half of this doctrine is [`BATTERIES.md`](BATTERIES.md): what a
battery is, the current map and the done test. The product half is
[`SUBDOCTRINE.md`](SUBDOCTRINE.md).

**Status:** pre-1.0, version 0.1.0. The document is part of the project's
public surface: changing a promise is a breaking change even when no Rust type
changes. Clarifying a sentence is not. Section [How this document
changes](#how-this-document-changes) is the procedure.

The document is long because the reasoning is the product. If you only read one
section, read [The promise ledger](#the-promise-ledger). If you only read one
paragraph, read this one:

> **iron is the bet that Rails' shape can be held by Rust's type system
> instead of by a dynamic runtime — and that the shape is worth more than the
> dynamism it costs.**

## The wager

Rails is productive because it makes a small number of decisions for you and
then stays out of the way: a file layout, a naming convention, a resource
route, a controller action, a template path. The decisions are not decoration.
They are the application's skeleton. A Rails developer does not decide where
`index` lives; the framework does, once, and every application inherits the
answer.

Rust is safe because it makes you say what you mean and checks it before the
program runs. Ownership, exhaustive matches, `Result`, and traits are not
features bolted onto a language; they are the language refusing to guess. The
compiler is not a linter. It is a proof checker with a linker attached.

**iron is the bet that those two things are compatible.** The conventions can
be moved into the type system and the file layout instead of into runtime
magic, so an application keeps Rails' shape while the compiler keeps Rust's
promises.

That is the whole thesis. Everything below is the accounting.

### Why the bet is plausible

The bet is not that Rust is faster than Ruby, or that Rails is wrong. It is
narrower and more interesting:

1. **Most of Rails' shape is naming and placement.** A resource route, a
   controller action, a view path, a table name, an association name. These are
   decisions about where code lives and what it is called. They do not require
   `method_missing`; they require a convention that can be written down.
2. **Most of Rails' convenience is repetition.** `resources :posts` expands the
   same seven routes every time. A form helper expands the same HTML every
   time. Repetition is exactly what a library can absorb without a dynamic
   runtime.
3. **Most of Rails' runtime magic is a lookup.** `constantize`, `send`,
   `method_missing`, `const_get`, a symbol-named filter, a lazy association.
   A lookup can often become a type argument, a `match` arm, or an explicit
   call. The shape survives; the mechanism changes.
4. **The hard parts are already libraries.** HTTP, async I/O, TLS, SQLite and
   serialisation are not the interesting problem. axum, tokio, rusqlite and
   serde are better at those than a new framework would be. The convention
   layer is the part Rails actually is.

None of those four statements is a performance claim. They are claims about
where complexity lives.

### What the bet is not

- **It is not "Rails, but Rust."** The port is not line-by-line, and the
  README says so before the first example.
- **It is not a drop-in replacement.** An existing Rails application does not
  move here unchanged. Some of it cannot move at all, and
  [`PORTING.md`](PORTING.md) is the list.
- **It is not "no magic."** axum's matcher, serde's derives, SQLite's query
  planner and tokio's scheduler are all magic from the application's point of
  view. The claim is narrower: the framework's own conventions are visible
  from the call site. Borrowed magic is still magic.
- **It is not "zero cost."** Every abstraction has a cost. The doctrine names
  the ones this project accepts; it does not pretend they disappeared.
- **It is not a performance bet.** The benchmark suite is a small,
  dependency-free harness that prints machine-dependent numbers; no speed
  claim is made from it. The theoretical model is in
  [The performance model](#the-performance-model), and it is explicitly a
  model, not a result.

### What would falsify the bet

A wager that cannot lose is a slogan. These observations would count against
it:

- **A real application needs a second mechanism for the same thing.** If two
  routers, two query builders or two template engines are required for ordinary
  code, "one obvious way" has failed.
- **The conventions stop being readable.** If a developer cannot tell from the
  call site which controller, table or template will be used, the convention
  has become magic with a Rust accent.
- **The type system cannot express the shape without lying.** If a `Model`
  derive has to hide a dynamic schema, or a route has to erase its controller
  to fit the router, the bet is being paid for with the thing it was supposed
  to buy.
- **A safe default has to be weakened for a feature.** If a convenience
  requires turning CSRF off, escaping output by default, or interpolating SQL,
  the feature is not worth the default.
- **The theoretical costs are measured and dominate ordinary requests.** A
  benchmark is the only honest way to establish this. The model predicts
  where to look; it does not predict the answer.

If one of those happens, the doctrine changes. It does not get quietly
reinterpreted in a pull request description.

### The price we knowingly pay

- **More code in controllers.** A Rails controller gets `@post` from a
  `before_action` for free. Here a filter is a `match` arm and a validation is
  a line. That is not an accident; it is the readability we are buying.
- **Fewer features.** No database-level constraints, no
  arbitrary query language. Mail, jobs, websockets and uploads live in their
  own crates: no broker persistence and no broker-backed cable; a `FileBus`
  crosses OS processes on one host. Mail has STARTTLS, implicit TLS and AUTH. The list is in
  [the README's "Not implemented"](README.md#not-implemented), and it is
  accurate.
- **No Ruby dynamism.** No `method_missing`, no open classes, no runtime
  symbol lookup. Some Rails libraries are impossible to port in spirit, not
  merely in syntax.
- **No performance marketing.** The project cannot say "fast" without running a
  benchmark, so it does not say it.
- **A smaller ecosystem.** A framework with one adapter contract and one
  template engine is easier to reason about and harder to extend. That is the
  trade.

## The problem the wager solves

Rails' productivity is real, and it is bought with runtime decisions. That is
not a criticism. It is an accounting.

A **runtime decision** is any behaviour chosen by a string, a file convention
or a callback rather than by a type at the call site. Rails is full of them,
and most of the time they are exactly right: they are what let a small
application stay small.

The cost appears when the decision is wrong or when a reader needs to know
what happened. The application still runs, but the answer is in a reflection
table, a callback chain or a template lookup order rather than in the function
being read.

| Rails decision | Where it happens | What it buys | What it costs | The iron move |
|---|---|---|---|---|
| `resources :posts` | A route DSL expands at boot | Seven routes and helpers from one line | The controller constant is resolved separately from the route's name | `resources::<PostsController>("posts")` builds both from one type |
| `before_action :set_post` | A symbol is looked up at dispatch | Shared setup without inheritance | Control flow is not visible in the action; a typo is a runtime error | `fn filters()` plus `run_filter("set_post")` — a list and a `match` |
| `validates :title, presence: true` | A validation callback registry | Declarative, reusable rules | `save` can fail for a reason not visible at the call site | `Validation::new().presence(...)` called by the controller |
| `Post.find(params[:id])` | A finder method on a dynamic class | Terse reads | The query is implicit in a method name; N+1 is easy | `Post::find(ctx.db(), id).await?` |
| `has_many :comments` | Association reflection | A method per association | The target type is a symbol; eager loading is a separate decision | `db.has_many::<Comment>("post_id", id)` |
| `render "form"` | Template lookup across directories | A partial without a path | The resolved file depends on a search order | An explicit path, with the convention documented |
| `change` in a migration | Rails infers the inverse | Less code | The inverse can be impossible to infer | `Migration::reversible` or an explicit `down` |
| A lazy query | The relation executes when used | Composition | The query fires at a distance | Await the operation explicitly |

**The important claim is not that Rails is wrong.** It is that the decisions
can move. The route's decision can move into a generic argument. The filter's
decision can move into a list and a `match`. The validation's decision can
move into a method call. The association's decision can move into a type
argument. The template's decision can move into a file path with a documented
convention.

What cannot move is kept as an explicit mechanism or refused. `method_missing`
does not become a macro that pretends to be Ruby. `form_with do |form|` does
not become a second template engine. A lazy query does not become a query that
fires at an unexpected time but is called "explicit" in the docs.

**The rule behind the rule:** the compiler is not a runtime. It is a proof
checker before the runtime. Every decision moved into it is a decision that
cannot be wrong at 3 a.m.

## The ten principles

The principles are commitments, not a flat list of preferences. Each one has a
cost, a rule, and a way it can fail. They are listed in the order they were
adopted; the hierarchy in [The decision procedure](#the-decision-procedure) is
the order in which they win when they collide.

## 1. Convention over configuration — but the convention is visible

Rails infers. We infer too, but only where the inference is written down and
can be read from the code that depends on it.

**In the code.** `resources::<PostsController>("posts")` derives the RESTful
route set (seven actions plus the form's `_method` POST), four helper names,
the view directory `views/posts`, the log label and the error page — all from
one argument. `#[derive(Model)]` derives the table name from the type
(`Post` → `posts`), and `#[model(table = "people")]` overrides it. You can
always see where a name came from.

**Why this convention and not another.** The convention exists to remove a
decision, not to hide one. A route's name is plural because the resource is a
collection; the controller is the type because the route already knows it; the
template is under the resource because the action is `index`. Each rule can be
stated in one sentence, which is the test: if the convention needs a paragraph
and an exception, it is not a convention, it is a guess.

**What it costs.** A convention that guesses wrong needs an escape hatch, and
the escape hatch needs a name. That is why every derivation has an override
rather than a "just rename the file" workaround. The override is part of the
public API and needs a test.

**The rule.** Infer from something the developer wrote in the same file. Never
infer from state that exists only at runtime.

**Falsifier.** A convention whose result cannot be seen from the call site, or
an override that changes behaviour without appearing in the code that depends
on it.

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
- A migration's inverse is written down with `Migration::reversible`, or the
  migration is forward-only and `rollback` refuses to guess.

**Why this is the hard line.** Magic is not bad because it is clever. It is bad
because it moves the explanation away from the call site. A framework is a
library, and a library's job is to make the caller's code readable. If the
caller has to open the framework source to know what a method did, the
abstraction has failed even if it saved ten lines.

**What it costs.** More lines than Rails in a controller. A Rails controller
gets `@post = Post.find(params[:id])` before the action for free; here
`run_filter("set_post")` is a match arm you write. The trade is that a reader
can follow the program top to bottom. It also costs some convenience: a
`before_action` can be added in a module and forgotten; a filter list is
visible in the controller and cannot be forgotten without deleting a line.

**The rule.** If a feature's behaviour depends on code the reader cannot see
from the call site, it is not allowed in the core.

**Falsifier.** A framework method whose effect depends on a registry, a
convention fallback or a callback the caller did not name.

---

## 3. The type system is the DSL

Rails' DSLs are method calls on open classes. Rust's equivalent is traits,
generics and derives. We use them instead of emulating Ruby.

**In the code.**

| Rails | iron | Why |
|---|---|---|
| `class PostsController < ApplicationController` | `#[iron::controller] impl PostsController` | one trait, checked methods |
| `resources :posts` | `resources::<PostsController>("posts")` | the route knows its handler type |
| `has_many :comments` / `post.comments` | `#[model(has_many = "comments:Comment:post_id")]`; `ar!(post.comments)` | the target type is in the declaration |
| `validates :title, presence: true` | `Validation::new().presence("title", &post.title)` | validations are plain code |
| `before_action :set_post` | `fn filters()` + `run_filter` | no implicit method lookup |
| `Post.find_by(id: 1)` | `ar!(Post.find_by(id: 1))` or `find_by!(Post, id: 1)` | Ruby-looking tokens expand to the same query builder |

**Why a generic argument and not a string.** A string can be renamed in one
place and not the other; a generic argument cannot. `resources::<C>` does not
merely look up `C` at runtime and hope. It registers `dispatch::<C>` as the
handler and derives the controller name from the same `C`. The route has no
independent controller string to edit, so the two cannot drift.

**What it costs.** Rust cannot express "call the method named by this symbol".
Anything Rails does with `send`, `method_missing` or `const_get` has to become
an explicit enumeration — a `match`, a trait method, a registration. That is a
real loss, and pretending otherwise produces worse code, not more compatible
code. It also means the route table is built through generic functions, which
adds monomorphised code and compile time; the alternative is runtime lookup,
which is the thing the project exists to avoid.

The Rails-style call surface is the one exception, and it is a syntax layer,
not a second ORM. `ar!` accepts the token stream `Post.find_by(id: 1)` and
`find_by!` accepts Rust's named-attribute spelling; both reach the same
`QueryBuilder`. A controller gets its database from the dispatch scope. Models
still use the explicit `Model` and `QueryBuilder` methods underneath.


**The rule.** When Ruby's dynamism is the feature, port the *shape* (a filter
list, a callback order) and not the mechanism. If the type system cannot
express the shape, the shape must be one a reader can see: a list, a `match`,
an explicit call.

**Falsifier.** A feature that claims to use the type system but resolves its
important decision from a string, a filename or a registry at runtime. The one
named exception is the Rails-style call surface: its field names are tokens
checked against `COLUMNS` before the query runs, not a runtime method lookup.

---

## 4. One obvious way

There is one router, one `Adapter` trait, one session store, one template
engine, one error type. A second way to do the same thing is a design failure,
not a convenience.

**In the code.** `resources` is the only RESTful route generator;
`nested_resources` composes it. Storage is one `Adapter` trait with five
implementations, and nothing above the trait knows which one is loaded.
Sessions are server-side only. Templates have one syntax. Errors are
`Result<T, Error>` everywhere; there is no exception path beside it.

**Why this is worth the missing options.** A second mechanism doubles the
documentation, the tests and the ways a bug can appear. It also makes every
question have two answers: "which router?", "which adapter?", "which session
store?". A framework's value is that the obvious thing is the right thing. If
there is always an alternative, the obvious thing is no longer obvious.

**What it costs.** Some use cases are awkward. A read-only resource still goes
through `resources_only`; a custom storage engine means implementing the
`Adapter` contract rather than monkey-patching the ORM; a session store with a
different backend is not a configuration option. Those are deliberate.

**The Rails-style layer is sugar, not a mechanism.** `ar!`, `find_by!` and
`where_!` expand to the same `Model` and `QueryBuilder` calls; there is no
second query engine and no second database path. The seam is those methods,
and both spellings run the same code and tests.

**The rule.** A new mechanism must replace an existing one, not sit beside it.
If both must exist, the seam between them is the deliverable, and the seam
needs the same tests and documentation as the mechanism.

**Falsifier.** Two public ways to do the same thing with no documented seam
and no plan to remove one.

---

## 5. Honest about the edges

Every limitation is named in the README, in the module docs, or in
[`PORTING.md`](PORTING.md). "Not implemented" is a first-class section, not an
embarrassment to hide.

**In the code.** The README states that SQLite transactions are native, that
the memory and file adapters snapshot and serialise writers, and that neither
claims MVCC. It states that SQLite is stricter about `NOT NULL`
than the JSON adapters. It states that a `has_one` reads the first row rather
than enforcing uniqueness. It states that database-level constraints and
MVCC do not exist, and that mail, jobs, websockets and uploads are
separate crates with no broker and no built-in upload
endpoint. Module
docs repeat the limitation next to the code that causes it, not in a separate
wiki that drifts.

**Why "honest edges" is a principle and not a disclaimer.** A disclaimer
protects the author. A limitation next to the code protects the user. If a
user discovers the limitation in production, it is a bug report and a broken
promise; if they read it before choosing the framework, it is a decision. The
project prefers decisions.

**What it costs.** The project looks less finished than one that hides its
gaps. It also creates a documentation burden: every new edge must be named in
the same change that introduces it, which is work that does not show up in a
feature list. That is the price of not lying.

**The rule.** A behaviour that is surprising must be documented next to the
code that causes it, in the same commit that introduces it.

**Falsifier.** A limitation that a user can discover only by reading the
source or by hitting it in production.

---

## 6. Prove, don't assert

Tests are evidence, not decoration. A test that cannot fail is not a test.

**In the code.** 3,020 tests and doc examples across the framework, the derive,
the CLI, the demo and the prover. The adapter contract is tested by running the *same* operation
**In the code.** 912 tests across the framework, the derive, the CLI, the demo
and the prover. The adapter contract is tested by running the *same* operation
script against the in-memory and SQLite adapters and comparing answers. The
blog's end-to-end tests drive the real pipeline — routing, params, CSRF,
filters, controller, ORM, template, session — and one of them runs the whole
app on SQLite. `rust-anything prove .` runs four stages and reports a verdict
per stage; a stage that did not run is **skipped**, never "proved".

**Why test counts are in the README.** A count is not proof by itself, but it
is a falsifiable claim: a reader can run the suite and get a different number.
That is more honest than "well tested". The count also makes the suite's growth
visible; a feature that adds no test is conspicuous.

**What it costs.** The suite is slower than a unit-only suite and some tests
are integration-heavy. The blog tests are slower still because they exercise
the actual pipeline. The payoff is that "it works" has a definition.

**The rule.** A new behaviour ships with a test that would fail without it.
When a test cannot be written, say why in the same place you describe the
feature. A skipped stage is reported as skipped.

**Falsifier.** A test that still passes when the behaviour it names is
deleted; a prover that reports a skipped stage as proved.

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

**Why default and not opt-in.** A secure default protects the application that
does not read the documentation. An insecure default protects only the
developer who remembered to turn it on. The framework cannot make an
application secure — authorisation, TLS, edge rate limiting and a threat model
are the application's job — but it can avoid handing out an insecure baseline,
and `iron::auth` now supplies the authentication half.

**What it costs.** Some templates need `raw`, and the syntax makes that
visible. Some development setups need `wipe_csrf` or a relaxed cookie, and the
API names the risk. The security defaults also constrain convenience: a form
helper has to include `authenticity_token`; a redirect has to preserve the
session; a static file has to be inside `public/`.

**The rule.** A default must be the safe one. An escape hatch must say what it
turns off.

**Falsifier.** A default that makes an application less safe without saying
so; an escape hatch whose name does not describe what it disables.

---

## 8. Errors are values

There are no exceptions. Every fallible operation returns `Result`. An
action's error is converted into an HTTP response at the dispatch edge; a
request that fails before dispatch is converted at the entry edge, never
inside an action.

**In the code.** `Error::not_found` becomes a 404 page, `Error::unauthorized`
a 401, `Error::unprocessable` a 422. Actions use `?` freely. A controller that
wants a different answer overrides `rescue_from`, which the dispatcher consults
before the framework's error page. Inside a transaction, a returned `Err` rolls
the transaction back; a panic rolls it back *and* resumes unwinding, because a
panic is a bug and must stay visible.

**Why this is not just Rust idiom.** With exceptions, an error can leave the
function you are reading and land in a handler you did not know existed. With
`Result`, the possible failure is part of the signature and the `?` is part of
the flow. The conversion of an action's error is still a decision, but it is
made in dispatch; a request error is converted at entry. Neither is left to
every action to make differently.

**What it costs.** Error mapping is explicit, and some plumbing is repetitive.
Every action that can fail has to return `Result<Response>`; every helper that
can fail has to use `?`. The alternative — exceptions that bypass the code
you are reading — is the thing Rust exists to remove.

**The rule.** No error is swallowed silently. If a failure is ignored, the
code says `let _ =` and a comment says why.

**Falsifier.** An action error that bypasses dispatch, a request error that
bypasses the entry conversion, or a failure that is discarded without a named
reason.

---

## 9. Boring infrastructure, novel conventions

We do not write an HTTP server, a TLS stack, an async runtime or a database
driver. We write the part Rails actually is.

**In the code.** axum + hyper for HTTP and routing, tokio for async, rusqlite
for SQLite, serde for rows. The framework owns the conventions: the resource
DSL, the controller pipeline, the ORM, the template engine, migrations,
sessions, CSRF, the request log.

**Why "boring" is an advantage, not a compromise.** The infrastructure is the
part where a new implementation is least likely to be better and most likely to
be dangerous. The convention layer is where the project's ideas live, and it is
also where the tests can be strongest because it depends on a small set of
traits (`Adapter`, `Controller`, `TemplateLoader`). Novelty is spent where it
can be argued with.

**What it costs.** We inherit axum's constraints (route overlap panics, matcher
semantics) and tokio's (blocking work must be moved off the reactor). Both are
visible in the code: `rusqlite` work runs on the blocking pool; duplicate
routes are rejected with a message that names the resource. A bug in axum or
rusqlite is not ours to fix, and a change in their behaviour can change ours.

**The rule.** Spend novelty on the convention layer. Infrastructure is a
dependency unless there is a measured reason it cannot be.

**Falsifier.** A new HTTP parser, async runtime or SQL driver in the core
without a measured reason and a plan to maintain it.

---

## 10. Port the shape, not the archaeology

Rails has twenty years of compatibility layers. We port what a new application
actually uses, in the order a new application needs it.

**In the code.** `resources`, filters (before, around and skip), validations,
callbacks, associations (including conditions and `preload_through`), nested
attributes, migrations, ERB with helper blocks and `form_with`, assets, i18n,
flash, sessions, CSRF, response formats and streaming, static compression and
ranges, request limits, and a CLI with a typed console are in; mail, jobs,
websockets and uploads are separate crates. Within features, we take the modern
shape: `form_with` and a form builder rather than `form_for`, `has_many_through`
with a join model, reversible migrations rather than `change` magic. `rails
console` becomes a typed command set rather than a Rust REPL. The layer-5
crates have no broker; STARTTLS, implicit TLS and a single-host file bus are
implemented.

**Why "a new application" is the test.** Compatibility is a program with no
end: every legacy idiom is a reason to add another. A new application is a
falsifiable scope: it has a demo, a test and a list of missing pieces. If a
feature exists only to keep a 2012 application working unchanged, it is not
part of this shape.

**What it costs.** A Rails application that relies on a mail broker, a
broker-backed cable or a built-in upload endpoint cannot move here unchanged. The README says so before you try. `form_with` blocks, nested
attributes, association conditions and `around_action` did translate;
conditioned `through` preloading is still missing and is listed rather than
implied.

**The rule.** Port what the demo application would use. A feature that exists
only to support a legacy idiom waits until someone needs it and can test it.

**Falsifier.** A compatibility layer with no application that needs it and no
test that proves it.

---

## The decision procedure

The ten principles are not a flat list. When two collide, the higher one wins.
This hierarchy is the tie-breaker, and changing it is a doctrine change.

| Rank | Principle | What it protects | When it wins | When it loses |
|---|---|---|---|---|
| 1 | **Security and correctness** | Users and data | Always. No feature buys an unsafe default | Never traded for convenience, speed or compatibility |
| 2 | **Visible convention** | A reader's ability to follow the code | A convention cannot be read from the call site | The convention is removed or made explicit |
| 3 | **Explicitness** | The call site as the explanation | Magic would move the explanation out of sight | A measured performance need and an explicit opt-in |
| 4 | **The type system** | Decisions checked before runtime | The decision can be expressed in a type | The type system cannot express it; use a visible runtime shape |
| 5 | **One obvious way** | A single answer to a question | A second mechanism would be added | The second mechanism replaces the first, with a seam |
| 6 | **Honest edges** | The user's ability to decide | A limitation would be hidden | Never; hiding it is the failure |
| 7 | **Prove, don't assert** | The meaning of "it works" | A claim has no failing test behind it | Never; the claim is reduced or the test is written |
| 8 | **Boring infrastructure** | The project's focus and safety | A new infrastructure component is proposed | A measured reason and a maintenance plan exist |
| 9 | **Port the shape** | Scope and falsifiability | A legacy idiom asks for compatibility for its own sake | A new application needs the shape and has a test |
| 10 | **Performance, only measured** | Honesty about speed | A performance claim is made without a benchmark | A benchmark in the same change proves the claim |

### How to use the hierarchy

The hierarchy is not a scorecard. It is a set of questions, in order:

1. **Does this weaken a security default or a correctness contract?** If yes,
   stop. A faster or more convenient version of an insecure feature is not a
   feature.
2. **Can a reader see the convention from the call site?** If no, make it
   visible or remove it.
3. **Does the feature move the explanation away from the call site?** If yes,
   it needs a named opt-in and a documented cost.
4. **Can the type system hold the decision?** If yes, put it there. If no, use
   a list, a `match` or an explicit call, not a registry.
5. **Is this a second way to do something?** If yes, replace the first or write
   the seam as the deliverable.
6. **Is a limitation being hidden?** If yes, write it down before shipping.
7. **Is a claim being made without a test?** If yes, write the test or reduce
   the claim.
8. **Is new infrastructure being written?** If yes, name the measured reason.
9. **Is this archaeology or a new application's need?** If archaeology, card
   it.
10. **Is a performance claim being made?** If yes, benchmark it in the same
    change, or delete the claim.

### Worked collisions

- **Explicitness vs performance.** Reading the whole body and parsing every
  parameter is explicit: the action receives one request object and one params
  map, and action errors happen at one dispatch edge (request errors at
  entry). Streaming a large upload is faster because it does not hold the body,
  but it changes when errors happen and what the action can see. `stream_bodies`
  is the explicit opt-in; buffered routes keep the one-request/one-params shape.
  The performance cost is named in
  [The performance model](#the-performance-model).
- **One obvious way vs porting the shape.** A second template engine would
  make helper blocks easier to port. It loses: one template engine with one
  capture owner is the promise, and `form_with` is a builder on that engine,
  not a second engine.
- **Honest edges vs marketing.** The launch copy wants "production ready".
  Honest edges wins; the README says pre-1.0 and the marketing kit says the
  same.
- **Security vs convenience.** A session cookie without `HttpOnly` is easier to
  debug in the browser. Security wins; the debug path uses the server-side
  store, not an insecure cookie.
- **Type system vs performance.** A statically dispatched handler could avoid
  one boxed future, but it would make the route table generic over every
  handler type and explode compile time. The type system does not require the
  optimisation; performance loses until measured.
- **Visible convention vs compatibility.** Rails' `form_for` is a convention
  many applications use. It loses to the modern shape and to "one obvious
  way"; the porting card is the answer.

**A feature that cannot say which principle it serves is not ready.** A feature
that needs two principles to win at once is a doctrine discussion.

## The promise ledger

A **promise** is a public statement about behaviour the project controls. It is
not a warranty of production fitness, and it is not a claim about performance.
Each promise has four parts:

- **Promise:** what the project commits to.
- **Evidence:** the code and test that keep it.
- **Cost:** what the project pays to keep it.
- **Falsifier:** the observation that would prove the promise false.

A promise without a falsifier is marketing. A promise without evidence is a
wish. A promise that is inconvenient is still a promise until this document
changes.

### The ten promises

| # | Promise | Evidence | Cost | Falsifier |
|---|---|---|---|---|
| P1 | **A resource route dispatches to the controller it names.** `resources::<C>` builds the handler and the controller name from the same `C`. | `resources::<C>` registers `dispatch::<C>`; the route table and the endpoint carry the same controller; tests cover namespaced and nested resources. | The route is generic over `C`; a dynamically named controller is not supported. | A route built through `resources` dispatches to a controller other than the one it names. |
| P2 | **`save` writes; it does not validate.** | `Model::save` calls the adapter; validation is a separate controller call. `orm::tests::falsifiers::save_writes_a_row_that_validation_would_reject` records that `save` never invokes the model's `Validate` impl and that a direct call does. | Every controller that validates writes the call; a missed validation is a missed line, not a hidden failure. | `save` invokes a validation. |
| P3 | **A query executes when it is awaited.** | The query builder returns a builder; `all`, `first`, `count` are the execution points; no `Drop` or lazy execution path exists. `orm::tests::falsifiers::a_query_executes_only_when_awaited` observes zero selects after construction and drop, then one after `all().await` and `first().await`, plus one count after `count().await`. | Every read has an `.await`; composition is more verbose than a lazy relation. | Constructing a query, or dropping it, executes SQL. |
| P4 | **An action's error becomes an HTTP response at one dispatch edge.** | `dispatch` converts an action's, filter's or CSRF `Err` through `rescue_from` or the framework error page; request-build and parameter-parse errors are converted before dispatch; tests cover 404, 422 and a custom `rescue_from`. | Errors must be `Result`; a panic is not an error response and is not promised to be caught. | An action error bypasses dispatch and escapes as a panic or an unformatted body. |
| P5 | **The listed defaults are the safe ones.** CSRF is on for state-changing requests; output is escaped unless `<%-`; SQL values are bound; session cookies are `HttpOnly` and `SameSite=Lax`, and `Secure` in production; static paths that escape `public/` are refused. | `verify_csrf` with a constant-time comparison; the template engine's escape path; the SQL `bind` path plus the blog's `sql_values_are_bound_on_the_sqlite_route`; `SessionStore::cookie_header`; `serve_public_with`'s canonical check. | `raw` is a visible opt-out; tests need `without_csrf`; some deployments need a relaxed cookie; the defaults constrain convenience. | A default in that list is unsafe, or an escape hatch silently disables one. |
| P6 | **Storage is behind one `Adapter` contract.** The framework does not branch on which adapter is loaded. | `Adapter` is the only storage seam; the same operation script runs against memory, the JSON file, SQLite, PostgreSQL and MySQL and compares answers; `Database` holds an adapter, not a concrete backend. | The contract is the intersection of the adapters' capabilities; there is no backend-only feature and no adapter-specific shortcut above the seam. | Framework code outside an adapter matches on a concrete backend, or an adapter-only behaviour leaks into the core. |
| P7 | **A limitation is named where it is caused.** | The README's "Not implemented"; module docs next to the transaction fallback, file writes, SQLite strictness, `has_one`, and the template subset; [`LIMITATIONS.md`](LIMITATIONS.md) indexes each edge and `every_limitation_points_at_living_prose` checks its links; `PORTING.md` for the remaining work. | The project looks less finished; every new edge adds documentation work to the same change. | A user can discover a limitation only in production or by reading the source. |
| P8 | **Tests and the prover are evidence, not decoration.** A test can fail; a skipped prover stage is reported as skipped. | The workspace suite (counted in the README); the five-adapter contract tests; the blog's end-to-end tests; the prover's per-stage verdicts; `every_test_named_in_the_falsifiers_still_exists` checks that the evidence names in `FALSIFIERS.md` still exist. | The suite is slower and integration-heavy; a feature without a failing test is conspicuous. | A test still passes when its behaviour is deleted, or a skipped stage is reported as proved. |
| P9 | **Transactions are native where the adapter supports them, snapshots otherwise.** SQLite uses `BEGIN`/`COMMIT` and savepoints; the memory and file adapters copy and restore, serialise writers, and nest as savepoints. Neither claims MVCC. | `Database::transaction` and its native branch; `snapshot` and `restore`; the module docs state both costs; tests cover rollback, nesting, panic rollback and a dropped future. | SQLite pays one round trip. The fallback is O(database size) with an exclusive write lock, and a reader can observe a restore. | The docs claim MVCC, or they call a snapshot a native SQL transaction (or the reverse). |
| P10 | **No performance claim without a measurement.** A dependency-free suite measures more than twenty hot-path workloads and prints machine-dependent numbers; a socket target measures the same routes in process and over a real keep-alive loopback socket; both include a bare-axum baseline on the same runtime, and the README quotes the results as measurements, not as a ranking. | `crates/iron/benches/request.rs`, `crates/iron/benches/socket.rs`; the README's measured numbers; the site's "Performance ranking" edge; this document's [performance model](#the-performance-model). | The project cannot market speed and cannot justify an optimisation by intuition alone. | A README, site page, post or issue quotes a speed, throughput or latency claim the project did not measure, or turns a one-machine baseline into a "fastest" claim. |
| P7 | **A limitation is named where it is caused.** | The README's "Not implemented"; module docs next to snapshot transactions, file writes, SQLite strictness, `has_one`, and the template subset; `PORTING.md` for the remaining work. | The project looks less finished; every new edge adds documentation work to the same change. | A user can discover a limitation only in production or by reading the source. |
| P8 | **Tests and the prover are evidence, not decoration.** A test can fail; a skipped prover stage is reported as skipped. | 912 tests and 1,100 doc examples across the workspace; the five-adapter contract tests; the blog's end-to-end tests; the prover's per-stage verdicts. | The suite is slower and integration-heavy; a feature without a failing test is conspicuous. | A test still passes when its behaviour is deleted, or a skipped stage is reported as proved. |
| P9 | **Transactions are snapshots, not MVCC.** They copy the database before the work, restore it on error, serialise writers, and nest as savepoints. | `Database::transaction`, `snapshot` and `restore`; the module docs state the cost and the reader window; tests cover rollback, nesting and panic rollback. | O(database size) per transaction, an exclusive write lock, and a reader can observe a restore. | The docs claim row-level isolation or MVCC, or the code calls the snapshot a real SQL transaction. |
| P10 | **No performance claim without a measurement.** A dependency-free suite measures five hot-path workloads and prints machine-dependent numbers; the README quotes them as measurements, not as a comparison, and the site makes no speed claim. | `crates/iron/benches/request.rs`; the README's measured numbers; the site's "Benchmarks" edge; this document's [performance model](#the-performance-model). | The project cannot market speed and cannot justify an optimisation by intuition alone. | A README, site page, post or issue quotes a speed, throughput or latency claim the project did not measure. |

### What is not promised

These are not gaps in the ledger; they are deliberate boundaries. If you need
one of them today, the honest answer is another tool or a task card — not a
sentence in the README that implies it exists.

| Not promised | Why | What would make it a promise |
|---|---|---|
| **Production readiness** | 0.1.0, no deployment story, no security audit, no load test. | A deployed application, an operational runbook, a security review and a benchmark. |
| **Drop-in Rails compatibility** | The shape is ported, not the API. | A real compatibility suite and a decision to pay for the archaeology. |
| **No panics** | A panic is a bug; the framework does not catch every bug and should not pretend to. | A panic audit and a catch boundary with a defined response. |
| **Durable file writes across power loss** | The file adapter writes a temporary file and renames it, but does not `fsync` the file or the directory. | `fsync`, a directory sync, and a crash test. |
| **SQLite WAL mode and busy timeout** | The adapter requests both but ignores the results; if SQLite refuses either, the database continues with its default journal mode or timeout. | Return both errors, or prove the settings with tests. |
| **Multi-process access to the file adapter** | The write lock is in memory; two processes do not coordinate. | An OS file lock and a concurrency test. |
| **Streaming for every route** | Buffered bodies are the default and keep the 8 MiB cap. A route registered inside `stream_bodies` reads a `RequestBodyStream`; the action contract changes. | Making streaming the default, or applying it to form/JSON/multipart routes without a parse. |
| **Row-level isolation / MVCC** | SQLite and fallback transactions serialise writers; neither is row-level isolation. | A real MVCC adapter; that is an adapter project. |
| **Referential integrity and uniqueness at the database level** | Uniqueness and foreign keys are application-level; column types and lengths are enforced. | Database constraints in the adapter contract, with migration support. |
| **Encrypted or signed session payloads** | The server-side store holds data; the cookie is an opaque random ID. The ID is a bearer token. | Encryption at rest, a key-management story and a threat model. |
| **A security audit** | No security audit exists. | An audit, published findings and fixes. |
| **Stable 1.0 API** | The version is 0.1.0. | A compatibility policy and a 1.0 release. |
| **Performance parity or superiority** | Benchmark suites exist, but no same-conditions cross-framework comparison or published result does. | A reproducible cross-framework benchmark and a published result. |
| **A maintained ecosystem** | One maintainer, one template engine, no plugin API. | A governance story and more than one implementer. |

### The cost ledger

Every promise has a price. The price is not a bug; it is the reason the
promise is credible.

| Promise | The price the project pays |
|---|---|
| P1 route/controller identity | A generic route; no dynamic controller names. |
| P2 explicit `save` | More controller lines; the caller must validate. |
| P3 eager execution | `.await` everywhere; no lazy composition. |
| P4 one action-error edge | `Result` plumbing; no exceptions. |
| P5 safe defaults | Escape hatches, test-only configuration, stricter output rules. |
| P6 one adapter contract | The intersection of capabilities; no backend-only features above the seam. |
| P7 named edges | Documentation work in every change; a less finished-looking project. |
| P8 evidence | A slower, integration-heavy suite. |
| P9 snapshot fallback | SQLite is one round trip; memory and file copy and serialise writers. |
| P10 no unmeasured claim | No speed marketing. |

## The porting test

Before writing a card for a new Rails feature, answer these six questions in
the card itself. The test is not a scorecard; one hard "no" is enough to stop
or reshape the feature.

1. **Is it convention or implementation detail?** Convention is in scope;
   `ActiveSupport`'s string extensions mostly are not. A feature that exists
   because Ruby has open classes is an implementation detail, not a shape.
2. **Can the type system express it?** If not, the runtime shape must be one a
   reader can see: a list, a `match`, an explicit call. A registry or a
   filename lookup is not a fallback; it is the thing this project refuses.
3. **Which seam does it belong to?** `Adapter`, `Controller`, `ViewEngine`,
   `Model`, `Router`, `Migrator`. A feature that needs a new seam needs a
   doctrine discussion first, not a pull request.
4. **Can it be tested at the level the claim is made?** End-to-end for
   behaviour, adapter-contract for storage, unit for formatting. A claim about
   a generated app needs a generated app in the test.
5. **Can it be undone?** Migrations get a `down`; public API changes are
   additive; a new default gets an opt-out. A feature that cannot be undone
   needs a written argument, not a hope.
6. **What does it cost at the edges?** The snapshot fallback costs a copy;
   eager loading costs a query; a convention costs an escape hatch. Write the
   cost down next to the feature, not in a follow-up issue.

### The seventh question

7. **Would a reader ask "why did it do that?"** If the answer is "because a
   convention said so", the convention must be visible from the call site. If
   the answer is "because the framework has a registry", the feature fails
   [Explicitness over magic](#2-explicitness-over-magic).

### The verdicts

| Verdict | Meaning | Next artefact |
|---|---|---|
| **In** | Conventional shape, expressible in types, testable at the seam. | A pull request with a failing test and docs. |
| **Shape** | The behaviour is right, the mechanism is not. | A pull request that ports the shape with a named mechanism. |
| **Card** | Needs a seam, a test harness or a design decision. | A task card in [`PORTING.md`](PORTING.md). |
| **No** | Needs Ruby semantics, a second mechanism or an unsafe default. | A non-goal entry, with the reason. |

A "no" is a feature. It keeps the surface small enough to document.

### Worked examples

- **`resources` — in.** The route set is a convention, the controller is a
  type argument, and the generated app tests it end to end.
- **`before_action` — shape.** The filter list and `match` arm are the shape;
  symbol lookup is the mechanism that does not survive.
- **`method_missing` — no.** There is no Rust equivalent that is not a macro
  pretending to be Ruby; emulating it would break both explicitness and the
  type system.
- **`form_with do |form|` — shape.** The engine passes a block to a helper
  with one owner of the capture state; the builder is `form_with`, not a second
  engine.
- **`accepts_nested_attributes_for` — shape.** An explicit trait impl and an
  explicit `save_with_nested` call, not a runtime reflection shortcut.
- **`has_many :through` with conditions — shape.** The join model,
  association-level `has_many_where`, and `preload_through_where` for eager
  loading are in. There is still no association proxy to chain them on.
- **`around_action` — shape.** Two hooks (`around_filter` and
  `after_around_filter`) because Rust has no method wrapper to yield to, and
  the action still runs exactly once.
- **`change` migrations — no.** Inferring an inverse is a guess. Use
  `Migration::reversible` or a forward-only migration.
- **A lazy relation — no.** It moves the query away from the call site. The
  explicit builder is the shape.
- **MySQL adapter — landed.** PostgreSQL and MySQL are behind the same
  contract and each is proven against a live server; the remaining database
  item is D1, the documented transaction-fallback limit.

## The performance model

This section exists because "faster" is the easiest lie in software. It is a
model, not a result. The benchmark suite measures more than twenty workloads on
one machine and includes a bare-axum baseline on the same runtime. A second
target runs the same routes through `axum::serve` on a loopback socket and
prints the in-process and socket columns together. That is a baseline, not a
ranking: the project makes no "fastest" claim, and nothing in this section
should be quoted as one.

The model has three rules:

1. **No number without measurement.** A complexity argument is not a benchmark.
   An allocation is not a latency. A microbenchmark of the wrong layer is not a
   result.
2. **Complexity is not speed.** An O(1) operation can be slower than an O(n)
   one for the sizes that matter. The model predicts where to look, not what
   will win.
3. **Every win has a cost.** A cache costs coherence; a stream costs an API;
   a static dispatch costs compile time and binary size. A performance change
   that does not name its cost is not ready.

### The request equation

For an ordinary HTML request that reaches a controller, the time can be
decomposed as:

```text
T_request = T_route + T_build + T_params + T_session
          + T_dispatch + T_action + T_render + T_db
          + T_response + T_log
```

The terms are not independent, and the equation is not a benchmark. It is a
map of where the work goes:

| Term | What happens in this implementation | Grows with | Theoretical opportunity |
|---|---|---|---|
| `T_route` | axum matches the method and path; the route's `Endpoint` is cloned; path parameters are extracted. | Number of routes (match), length of controller/action strings (clone), number of path parameters. | Store an `Arc<Route>` or `Arc<str>` in the endpoint; the clone becomes a refcount bump. O(1) with a constant factor; no asymptotic change. |
| `T_build` | A buffered route reads the full body into a `Vec`; a streaming route leaves it unread. Validated headers move in, the path is normalised, the query string is copied, path parameters are sorted (an empty map skips the sort). | Request body size (buffered route), header count. | Streaming (done, opt-in); lazy params remain. O(body) → O(buffer), but changes the action contract and error timing. |
| `T_params` | Query, form and JSON parameters are parsed eagerly into a `BTreeMap`; path parameters are inserted over them. | Parameter bytes, number of parameters, nesting depth. | Lazy parsing, or a borrowed param view. O(bytes) → O(accessed), but errors move from one edge to the action and the API changes. |
| `T_session` | The cookie is read; one of 16 shards is locked; the data map is shared through an `Arc` and copied only when the session changes. At commit, a changed session replaces the map; a clean one only refreshes `last_seen`. | Session data size (on a write), number of concurrent requests, shard contention. | In-place mutation with a well-defined commit remains. COW and sharding are done; O(session) → O(1) on a clean request. |
| `T_dispatch` | One boxed future is created through `async_trait`; the handler is called through `Arc<dyn Fn>`; CSRF is checked; filters are collected and matched by name. | Number of filters, number of parameters in CSRF lookup. | Static dispatch would remove the box and the indirect call, but the route table is type-erased; monomorphising every route would grow compile time and binary size. |
| `T_action` | The application's code, including database and template work. | The application. | Not the framework's to optimise, except through `T_db` and `T_render`. |
| `T_render` | An eager engine serves a requested name from an alias cache and a resolved file from the parsed-template cache; development resolves and re-reads every render. Rendering walks the nodes, clones the assigns map per loop and per partial scope, and appends to a `String`. | Template size, loop iterations, assigns size, output size, filesystem probes. | Cache the resolution; reuse a loop scope instead of cloning; preallocate the output. The first two are O(candidates) and O(assigns × iterations), not micro-optimisations. |
| `T_db` | SQLite prepares a statement, reads the cached schema, executes, and decodes rows; an update runs `UPDATE ... RETURNING` and decodes the returned row in one statement. | Rows, columns, schema size, statement preparation. | Cache the schema, fixed SQL and prepared statements (done); `RETURNING` is done; compute aggregates in SQL. O(rows) → O(1) for aggregates; O(schema) → O(1) with a cache. |
| `T_response` | Headers and body are built; the session is committed; the response is converted. | Output size, session size. | Avoid copying the body where the types allow; stream the body. Changes the response API. |
| `T_log` | A request formats its lines into one buffer and makes one write; production keeps one terse `Completed` line, plus an error line on a 5xx. | Log volume, request metadata. | The level check and buffer are done; the remaining cost is formatting. Small, and only if measured. |

### Fixed and variable costs

The model separates the cost that every request pays from the cost that grows
with the request:

- **Fixed per request:** the state clone, the endpoint clone, the body vector,
  the header map, the parameter map, the context and assigns map, the boxed
  future, the session load, the response conversion, the log call.
- **Variable:** body size, parameter count, session size, template size, loop
  iterations, rows returned, file size.
- **Superlinear:** the snapshot transaction fallback (O(database size)), a file-adapter
  write (O(database size)), repeated string growth in a large template
  (amortised O(output²) in the worst case if not preallocated), and a schema
  read per row operation (O(operations × schema)).

The fixed cost dominates a trivial route. The variable cost dominates a real
application. That is why micro-optimising the endpoint clone before measuring
a template loop is the wrong order.

### Layer by layer

#### Routing and endpoint

**What happens.** `build_router` runs once per application. It builds an
`Arc<RouteTable>` and, for each route, captures an `Endpoint` containing the
handler, the table and an `Arc<Route>`. The axum closure clones the state and
the endpoint for each request; that route clone is now a refcount bump.
`handle_request` still clones the controller and action strings into `Action`.

**What is implemented.** The route itself is behind an `Arc`, so the old
per-request copy of its pattern, defaults and constraints is gone.

**Theoretical improvement.** Store `Arc<str>` for the controller and action
so `Action` also stops copying two small strings. The expected saving is a
small constant, not an asymptotic change.

**Cost and risk.** One more allocation per route at boot and an indirection on
every access. The two remaining strings are small; do not add an indirection
for them unless a benchmark shows it.

#### Request body and parameters

**What happens.** A buffered route reads the whole body into a `Vec` and
refuses bodies over 8 MiB; it moves the validated headers, normalises the path,
copies the query string, and sorts the path parameters (an empty map skips the
sort). `Params::from_request` parses the query and the body eagerly, so every
parameter is parsed even when the action reads one. A route registered inside
`stream_bodies` leaves the body unread; the action reads it from
`RequestBodyStream` in chunks.

**What is implemented.** Percent and `+` decoding now happens in one pass into
a byte buffer, nested keys borrow their slices instead of building a
`Vec<String>`, and a JSON body is converted into params by taking ownership of
its keys and values instead of cloning them. The request format is read from
the axum headers once, without building a probe request.

**Streaming is opt-in.** A route registered inside `stream_bodies` leaves the
body unread and the action reads a `RequestBodyStream`; the route cap is
enforced per chunk, and an over-cap chunk becomes a 413. Buffered routes still
assemble the body and parse it eagerly.

**Theoretical improvement.** For a buffered route, parse parameters lazily on
access. `stream_bodies` already removes O(body) work and memory for the actions
that opt in; it is not the default because it changes the action contract,
error timing and CSRF form handling.

**Cost and risk.** Streaming changes what an action can do, when a parse error
is reported, and how a middleware sees the request. Lazy parsing moves a
malformed-parameter error from the dispatcher into the action, which changes
the response path. Neither is a free optimisation.

**Falsifier.** A params benchmark shows that the request is dominated by the
network or the action's database work; then eager parsing is not the place to
optimise.

#### Session

**What happens.** `SessionStore::load` reads the cookie, locks one of 16
shards, and shares the stored data map through an `Arc`; a write copies the
map once (copy-on-write) and takes the pending flash into the `Session`.
`commit` locks the shard again; a changed session replaces the map, while a
clean one only refreshes `last_seen`. The commit performs opportunistic
garbage collection only when the map exceeds 10,000 entries.

**Theoretical improvement.** In-place mutation with a commit barrier would
remove the copy-on-write clone; the shards and COW are implemented.

**Cost and risk.** A session is mutable state shared by concurrent requests
from the same client. In-place mutation needs a defined conflict rule; the
current copy-on-write map makes a last-commit-wins rule implicit. A sharded
map changes the GC's view of the total and the iteration order.

**Falsifier.** A session benchmark with realistic payloads shows the clone is
small relative to the action; then the complexity is not justified.

#### Dispatch and filters

**What happens.** `dispatch::<C>` creates the controller, clones the target
action string, checks CSRF, calls `filters()` (a `Vec<Filter>`), matches each
filter name, and awaits one boxed future produced through `async_trait`. The
route table is type-erased: `Handler` is an `Arc<dyn Fn(Context) ->
Pin<Box<Future>>>`.

**Theoretical improvement.** Static dispatch would remove the box and the
indirect call. It would require the router to be generic over every route's
handler, or a macro to generate the dispatch tree. That is a compile-time and
binary-size cost, not a runtime-only change.

**Cost and risk.** More monomorphised code, a slower build, a bigger binary,
and a route table that is harder to extend. The boxed future is one allocation
per request; that is the current price of a type-erased router.

**Falsifier.** A dispatch microbenchmark shows the boxed future is a small
fraction of a request that touches a template or a database; then static
dispatch is not worth the compile-time cost.

#### Templates

**What happens.** Production (`eager`) caches the parsed `Template` by resolved
file name and aliases each requested name to the same `Arc`; development still
probes and re-reads so an edit appears without a restart. Rendering walks the parsed nodes, clones the
assigns map once per loop (not once per item), reuses a helper block's scope
across yields, and preallocates the output from the source length. Strings are
escaped straight into the output instead of through two temporary strings.

**What remains.** A partial with locals clones the assigns once, expression
evaluation still returns owned JSON values, and development renders still pay
the filesystem probe by design.

**Cost and risk.** The alias and parsed caches are cleared together; in
development neither is used, because a new file must win without a restart.

**Falsifier.** A template benchmark with realistic assigns and loop sizes
shows that resolution and cloning are below the parse/render cost; then the
cache is not the first place to optimise.

#### SQLite and the ORM

**What happens.** Each row operation goes through `rusqlite`. The connection
now keeps a table-schema memo and uses a bounded prepared-statement cache.
`insert`, `find`, `select` and `update` read the schema from the memo instead
of running `table_exists` plus `PRAGMA table_info` for every operation. An
`update` runs the `UPDATE` with `RETURNING` and decodes the returned row in
one statement. File-backed work runs on tokio's blocking pool; an
in-memory database runs its short statements inline, because the scheduling
cost of another thread is larger than the statement.

**Invalidation.** `ensure_table` and `drop_table` clear the schema memo and
flush the statement cache, because both can change a column list; an inferred
`CREATE TABLE` does the same. For a file database, before a memo hit, the
connection reads `PRAGMA schema_version`. DDL from another connection to the
same file changes that number, so the next operation clears the memo and the
statements instead of decoding a stale column list. An in-memory database is
private to its adapter, so no other connection can change its schema and the
version query is skipped.

**Theoretical improvement.** Use `UPDATE ... RETURNING *` to remove the second
`SELECT`, if the minimum SQLite version allows it. Encode less: decode only
the columns the model uses, not every column.

**Cost and risk.** A schema cache must be invalidated on every DDL path; a
stale cache produces the wrong types. The version read adds one small query
per file-backed operation; a private memory database skips it. The statement
cache is bounded. A prepared statement for `SELECT *` must not survive a schema
change, which is why DDL flushes it.

**Falsifier.** A database benchmark with a warm connection shows that schema
reads and statement preparation are a small fraction of the query; then the
cache is not the first place to optimise.

#### Query aggregates

**What happens.** Aggregates currently read the matching rows and compute in
Rust instead of asking SQL for `SUM`, `AVG`, `MIN` or `MAX`. That is O(rows)
transferred and O(rows) memory, not O(1).

**Theoretical improvement.** Push the aggregate into SQL and return one row.
The transfer and memory become O(1); the database still reads the rows, but
the application does not.

**Cost and risk.** Each adapter must agree on null handling, integer versus
float results, and the shape of a missing aggregate. The `Adapter` contract
grows; a test must run against every adapter.

**Falsifier.** A benchmark on a small table shows the Rust computation is
cheaper than the SQL round trip; then the aggregate belongs in Rust for that
size. The crossover is what the benchmark is for.

#### Transactions

**What happens.** `Database::transaction` takes the exclusive write lock.
When the adapter supports native transactions, SQLite runs
`BEGIN IMMEDIATE`/`COMMIT` and uses `SAVEPOINT` for nesting. Otherwise it
copies every table's schema and rows into a JSON snapshot, runs the work, and
on error restores the snapshot. Restoring drops tables that appeared after
the snapshot, rebuilds every table from its schema, and restores its rows.
Nested fallback transactions take their own snapshot and act as savepoints.
On the fallback, readers are not blocked but a reader can observe the database
mid-restore. The cost is one round trip on SQLite, and O(database size) plus
serialised writers on the fallback.

**Theoretical improvement.** The native contract exists for SQLite. The
remaining work is a native transaction for PostgreSQL and MySQL, and a lock
plus a write-ahead log or copy-on-write file for the file adapter. A real MVCC
engine would remove the fallback reader window too, but that is an adapter
project, not a patch.

**Cost and risk.** The `Adapter` contract has the transaction API, with
defaults for adapters that cannot use it yet. The file adapter needs durability
and crash recovery, not just a temp file rename. The in-memory adapter's
snapshot is already cheap; a native transaction must not make it slower. A
reader-visible restore is a correctness limitation; a native transaction must
not claim MVCC without implementing it.

**Falsifier.** A transaction benchmark on the database sizes the JSON adapter
is meant for shows the snapshot is acceptable; then the native transaction is
a card, not an emergency.

#### File adapter

**What happens.** Every mutation snapshots the in-memory store, encodes the
whole store as pretty JSON, writes a temporary file, and renames it. The write
is serialised by an in-process mutex. There is no `fsync`, and two processes
do not coordinate. The cost is O(total database size) per write, plus the
temporary file's disk I/O.

**Theoretical improvement.** An append-only log or a copy-on-write file would
make a write O(changes); periodic compaction would bound the log. The simplest
honest alternative is SQLite, which already ships and has a real transaction
log.

**Cost and risk.** An append-only format needs compaction, crash recovery and
a format version. A copy-on-write file needs free-space management and a
durability story. The current format's virtue is that it is a readable JSON
document a developer can inspect; a binary format loses that.

**Falsifier.** A file-adapter benchmark at the sizes the demo uses shows the
full rewrite is acceptable; then the format is not the bottleneck. At larger
sizes it is the wrong tool, and the docs already say so.

#### Static files

**What happens.** The first request for a path canonicalises it, reads the
whole file, computes a strong ETag with an FNV-1a hash over every byte, and
returns the body. The canonical public root is remembered. A candidate path,
its canonical target, the bytes and the ETag are cached for 500 ms after a
containment check. A warm request pays a cache lookup and a refcount bump, not
a read, a hash or a body copy: a full response shares the cached `Arc<[u8]>`
through `Bytes`, and a range is a slice of the same allocation. The cache is
capped at 64 files and 16 MiB, and files larger than 2 MiB are not cached. Compressed full bodies are memoised by canonical
path, strong ETag and coding in a separate bounded process cache. At every
refresh the candidate is canonicalised again and checked against the root, so
a file replaced by a symlink outside `public/` is refused. Within the 500 ms
window the cache can serve the old inside bytes. `HEAD` clears the body after
the headers are built. A `304` can answer from the cache without reading the
file.

**Theoretical improvement.** Stream the body instead of buffering it. Move the
first blocking read to the blocking pool, or use async file I/O. A metadata-only
validator would remove the first-read hash, at the cost of missing a rewrite
inside the filesystem's timestamp resolution.

**Cost and risk.** A metadata-based ETag can miss a rewrite inside the
filesystem's timestamp resolution; the content hash cannot. The 500 ms freshness
window means a changed file or a retargeted symlink can be served stale for up
to half a second. The bytes served in that window came from a path that passed
containment, never from outside the root. A local process can still race
between canonicalisation and opening the file; deployment permissions, not
this cache, are the boundary there. Streaming changes the response type and
the body's error
behaviour. The compression cache is capped at 64 entries and 8 MiB, and only a
full-body response uses it; a range keeps its file ETag but is a different
representation, so it compresses without the cache. Moving the read to the
blocking pool does not make it faster; it stops it blocking the reactor.

**Falsifier.** A static benchmark shows a warm file is dominated by HTTP
overhead, not by the cache; then the cache is fine. A large, always-changing
file is where the whole-file read and hash become the problem.

#### Logging

**What happens.** The request pipeline formats the enabled lines into one
per-request buffer and writes that buffer with one stdout lock. Production
defaults to one terse `Completed` line (method, path, status and duration);
a 5xx adds one `Error in ...` line to the same write; `log_verbose_requests`
restores the Rails-style "Started", "Processing",
"Parameters" and "Completed" lines. The test logger is disabled, so no line
is formatted. The cost grows with the amount of request metadata and the log
level.

**Measured improvement.** Buffering the lines and writing once cut the
three-line path's p50 from 355.8 µs to 166.3–174.4 µs and doubled its
throughput on the same host; the one-line production path is 164.7–170.7 µs
at p50. The logging-off path stayed within host noise. See the README's load
target.

**Falsifier.** A request-floor benchmark shows logging is noise; then leave it.

### Where the model predicts an advantage

These are theoretical, not measured:

- **No interpreter.** A controller action is compiled Rust, not Ruby bytecode
  interpreted by a VM. The model predicts a lower fixed cost for the action
  itself; it does not predict the whole request, which is dominated by I/O,
  templates and the database.
- **No runtime method lookup.** A route's handler is a function pointer behind
  an `Arc`, not a `constantize` plus `send`. The model predicts less work per
  dispatch; the boxed future is still there.
- **No lazy-query surprise.** A query that is not awaited does not run. The
  model predicts fewer accidental queries; it does not predict that a
  well-written Rails application is slower.
- **A compile-time route table.** The route table is built once, not per
  request. axum still matches each request; the table is not scanned for a
  controller constant.
- **Templates parsed once in production.** A production process parses each
  template once. Rails also caches templates; this is not a unique advantage,
  and the model does not claim one.
- **A small dependency surface.** axum, tokio, rusqlite and serde are the
  infrastructure. A smaller surface is easier to audit; it is not
  automatically faster.

### Where the model predicts a disadvantage

These are also theoretical, and they are the reason the project does not say
"fast":

- **Whole-body buffering by default.** A buffered request body is read before
  the action, so a large upload costs memory and time up front. A route can opt
  into `stream_bodies` to start the action earlier; the default still buffers.
- **Eager parameter parsing.** Every parameter is parsed, even if the action
  reads one. A lazy framework can defer the work.
- **A session copy-on-write.** A request locks a shard and a changed session
  copies its data map. A framework that mutates in place does less work.
- **A boxed future and dynamic dispatch.** The route table is type-erased; each
  request pays for one boxed future and one indirect call.
- **A filesystem probe per template render.** The eager cache still resolves
  the template name by probing the filesystem. A framework with a precomputed
  map does not.
- **A schema-version check on file databases.** The schema memo removes
  `PRAGMA table_info`; a file database still reads `PRAGMA schema_version`
  before a hit so out-of-process DDL is seen.
- **Transaction fallback.** SQLite runs a native transaction; the memory and
  file adapters copy the whole database.
- **Whole-file static reads and hashes.** A large static file is read and
  hashed in full before the response; a streaming server can do less.

The point of the two lists is not that one wins. It is that the model has both
signs. A project that can only name advantages is not modelling; it is
advertising.

### The experiment cards

The committed `request`, `socket` and `load` benches now answer parts of this
model; these cards name the experiments that go beyond them. They are cards,
not claims; each one has a falsifier.

**Method for every card.** Release build, same machine and power profile, warm
up, at least 30 seconds or 10,000 requests, report p50 and p99 latency,
throughput, allocations, peak RSS and CPU profile, pin the dependency
versions, commit the harness, and publish the raw output. A benchmark that
cannot be reproduced is an anecdote.

| Card | Question | Setup | Metrics | Falsifier |
|---|---|---|---|---|
| **B1 — Request floor** | How much fixed cost does the convention layer add to a request that does nothing? | Static text response from axum; a no-op iron controller; an iron controller that renders a tiny template; GET and HEAD. | Requests/s, p50/p99, allocations per request, CPU profile. | Iron's overhead is a small fraction of a real request; then endpoint/dispatch micro-optimisation is not worth it. |
| **B2 — Params and body** | What does eager parsing cost as a request grows? | GET with 1 and 50 query parameters; POST with 1 KiB, 100 KiB and 1 MiB JSON; an action that reads one parameter and an action that reads all. | Latency, peak RSS, allocations, parse time. | The action's database or template work dominates; then lazy parsing is not the first optimisation. |
| **B3 — Templates** | What do resolution probes and scope clones cost? | Warm and cold cache; 1, 100 and 10,000 rows; a loop with one assign and with 50 assigns; a partial per row and no partial. | Parse time, render time, allocations, peak RSS. | The filesystem probe is below noise; then cache resolution only for cold starts, not every render. |
| **B4 — ORM and SQLite** | What do schema reads, statement preparation and the second `SELECT` cost? | Warm connection; insert/find/update/select/count on 1, 1,000 and 100,000 rows; schema cache on and off; the old second `SELECT` vs `RETURNING` (now the default). | Queries/s, p50/p99, schema reads per operation, allocations. | Schema reads and preparation are a small fraction; then cache them only for large schemas or many operations. |
| **B5 — Transactions** | Where does a snapshot stop being acceptable? | 100, 10,000 and 1,000,000 rows; one writer and one reader; nested savepoints; snapshot vs a native SQLite `BEGIN IMMEDIATE` prototype. | Transaction latency, throughput, peak RSS, reader-observed consistency, writer wait time. | Snapshot cost is acceptable at the JSON adapter's intended size; then a native transaction is a card, not a release blocker. |
| **B6 — Static files** | What do the whole-file read and content hash cost? | 1 KiB, 1 MiB and 100 MiB files; first request, `If-None-Match` 304, `HEAD`; precomputed ETag prototype. | Latency, throughput, peak RSS, reactor blocking time. | HTTP overhead dominates small files; then the content hash is fine for them and streaming matters only for large files. |
| **B7 — Sessions** | What does the session clone cost under concurrency? | 1 KiB and 100 KiB session data; 10 and 10,000 sessions; 1 and 64 concurrent clients; the shared-map, 16-shard store (now the default) vs a single-lock prototype. | Latency, throughput, lock wait, allocations, peak RSS. | Session data is small relative to the action; then the clone is not the bottleneck. |

### What would change the model

The model is falsifiable by the cards above. Some specific outcomes and what
they would mean:

- **B1 shows the convention layer is a small fraction of a real request.**
  Then endpoint clones and the boxed future are not worth optimising; the
  model's fixed-cost section is true but unimportant.
- **B3 shows the filesystem probe dominates a warm render.** Then cache the
  resolution before touching the renderer's loop scope.
- **B4 shows schema reads and the second `SELECT` dominate an update.** Then
  cache the schema and use `RETURNING` before considering a query-language
  change.
- **B5 shows the snapshot is unacceptable at 10,000 rows.** Then a native
  transaction moves from card to priority, and the README's limitation becomes
  the headline, not a footnote.
- **B6 shows a large file blocks the reactor.** Then the blocking read moves
  to the blocking pool or a streaming response, regardless of throughput.
- **B7 shows lock contention, not the clone, is the cost.** Then shard the
  store; do not rewrite the session data model.

### Performance budgets, not claims

A budget is a rule for changing the code, not a promise to a user:

- No optimisation merges without a before/after benchmark in the same change.
- No benchmark is quoted without its harness, hardware and dependency
  versions.
- No regression is accepted above the measurement noise without an argument.
- No optimisation may weaken a security default or a correctness contract.
- No performance claim appears in the README, the site or a launch post until
  the benchmark is reproducible.
- A performance change that adds a cache must name its invalidation; one that
  adds a dependency must name its maintenance cost.

If a benchmark is not written, the honest answer is "we do not know", not "it
should be faster".

## Security and correctness contracts

The framework's security defaults are promises about its own behaviour, not a
security guarantee for an application. Authentication, authorisation, TLS,
rate limiting, a threat model and a deployment review are the application's
job.

### What the framework does

- **CSRF.** State-changing requests are verified by default. The token is
  compared in constant time against the session's token. A token can arrive in
  the body (`authenticity_token`) or in `X-CSRF-Token`. A missing token is a
  422, not a silent pass.
- **Cookies.** The session cookie is `HttpOnly`, `SameSite=Lax`, and `Secure`
  in production. The value is a random session id; the data lives in the
  server-side store. The id is a bearer token: anyone who has it has the
  session, so TLS is not optional in a real deployment.
- **Output escaping.** HTML output is escaped by default. `<%-` is the raw
  escape hatch and is visible in the template. A missing value in output is an
  error, not an empty string.
- **SQL.** Values are bound. Identifiers are quoted. The schema comes from
  `PRAGMA table_info`. Table and column names are code-controlled; strong
  parameters (`permit`) are the whitelist for user-supplied fields.
- **Static files.** A path that escapes `public/` after canonicalisation is
  refused. A path containing `..` or a NUL byte is refused before the
  filesystem is touched.
- **Transactions.** A returned `Err` restores the snapshot. A panic restores
  it and resumes unwinding, because a panic is a bug and must stay visible.
- **File writes.** A mutation writes a temporary file and renames it, so a
  crash during the write does not leave a half-written JSON document. There is
  no `fsync`; durability across power loss is not promised.

### What the framework does not do

- **No authorisation.** `iron::auth` supplies authentication: Argon2id
  passwords, server-side sessions, recovery, confirmation, lockout, remember-me
  and magic links. Authorisation — roles, policies and object ownership — is
  still application code.
- **No TLS.** The server binds a plain HTTP listener. A real deployment needs
  a TLS terminator or a proxy.
- **No edge-wide rate limiter.** Auth throttles password and magic-link attempts
  per email and regenerates the session on login; a global limiter belongs in
  the proxy or a middleware layer.
- **No template sandbox.** Templates are trusted code. A template that renders
  user-supplied template source is remote code execution; do not do it.
- **No encryption at rest for the session store or the JSON file.** File
  permissions are the operating system's job.
- **No SQL injection guarantee for dynamic identifiers.** Values are bound;
  a table or column name built from user input is the application's mistake.
  `permit` is a whitelist, not a schema validator.
- **No security audit.** There has been no security review. Do not describe
  the project as audited or hardened.
- **No panic boundary.** A panic in an action or a template is not converted
  into a clean error page; it unwinds. A panic is a bug, not a supported
  response.

## Non-goals

These are decisions, not a backlog:

- **Ruby semantics.** No open classes, no `method_missing`, no runtime symbol
  lookup, no monkey-patching.
- **A line-by-line port.** Feature parity is measured by what an application
  needs, not by the size of the Rails source tree.
- **A second mechanism for the same thing.** No second router, ORM, session
  store, template engine or error type. A replacement is allowed; a
  coexistence without a seam is not.
- **Hot code reloading for Rust without a rebuild.** `iron dev` rebuilds and
  restarts on Rust changes; templates reload in place. Live Rust state is not
  preserved across a restart, and pretending otherwise would be a lie about
  the language. The Windows GNU thin-plugin and guarded hot-slice fast path is
  not ported to Unix; Linux and macOS use the supported replay/child-process
  restart fallback until measurements justify a port.
- **Performance claims without measurement.** The suite is small and
  machine-dependent and makes no cross-framework ranking, so the README makes
  no "fastest" claim. The model is not a result.
- **Database-level constraints and MVCC.** Column types and string lengths are
  enforced on write; uniqueness and foreign keys are application-level.
  SQLite transactions are native; the memory and file adapters snapshot. A
  real MVCC engine is an adapter project, not a patch.
- **A plugin ecosystem before the core is honest.** Extensibility follows
  stable seams; it does not precede them.
- **A Rails compatibility suite.** The shape is ported; the archaeology is not.
- **A production operations story.** No deploy, backup, migration rollback in
  production, monitoring or incident runbook.

## What "done" means

A change is done when all of these are true:

- Existing public paths and behaviour still work.
- New behaviour has a test that fails without the change.
- The gate passes: `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo test --workspace`,
  `cargo run -p rust-anything -- prove .`.
- Documentation is updated in the same change — README, module docs, or
  `PORTING.md` — including the limitation the change introduces.
- Every limitation the change introduces is named where a user will hit it.
- A generated application can use it.
- If the change touches a promise in [The promise ledger](#the-promise-ledger),
  the ledger and the evidence are updated, or the change is a doctrine change.
- If the change touches performance, it has a benchmark in the same change,
  and the README still makes no claim the benchmark does not support.

The last one is not ceremony. A framework that works only in its own tests is
a library, not a framework. A promise that is not tested is a slogan.

## How we review

A review asks, in order:

1. Does this match an existing seam, or invent a parallel one?
2. Is the public API additive? If not, is the break argued in the description,
   and does it follow [How this document changes](#how-this-document-changes)?
3. Does the test prove the claim, or merely execute the code?
4. Are failure modes and limitations documented where a user will hit them?
5. Did any security default loosen? If so, is the new default named?
6. Is there a performance claim? Where is the measurement?
7. Which promise in the ledger does this change, and is the ledger updated?
8. Does the README still tell the truth?

"Looks fine" is not a review. Neither is a green CI run. A review that cannot
name the promise a change touches is not finished.

## How this document changes

The doctrine is part of the public surface. A change to a promise is a breaking
change even when no Rust type changes.

To change the doctrine:

1. **Write the disagreement.** Quote the sentence or principle that is wrong,
   and state the observation or requirement that contradicts it.
2. **Name the cost.** A doctrine change is not free; say what becomes harder,
   slower or less compatible.
3. **Add a falsifier.** What observation would show the new version is also
   wrong?
4. **Update the ledger and the tests.** If a promise changes, its evidence and
   falsifier change in the same change.
5. **Keep the old version in the history.** The version control history is the
   record; do not silently rewrite the doctrine in a pull request that is
   "just cleanup".

A clarification that does not change behaviour is not a doctrine change. A
rename that changes an anchor is a docs change, not a promise change. When in
doubt, treat it as a promise change.

## The name

**iron** is the project: the convention layer, the CLI, the ORM, the views —
the whole framework this document governs. **rails** is the shape it ports:
resources, routes, models and templates.

The project is not Rails in Rust. It is what Rails taught us, rebuilt where
the compiler can hold it.

## Further reading

- [`README.md`](README.md) — the manual, the examples and the accurate list of
  what is not implemented.
- [`PORTING.md`](PORTING.md) — the task cards, the landed work and the
  acceptance tests for each wave.
- [`MARKETING.md`](MARKETING.md) — the launch kit, the claims that are allowed
  and the claims that are not.
