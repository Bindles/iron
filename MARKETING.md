# Launch kit: talking about iron

> **Read this before pasting anything.** Hacker News' 2026 guidelines forbid
> generated text in submissions and comments — they explicitly say not to use an
> LLM for *any* of the text, "not even to edit it". The drafts below are notes
> and raw material. Rewrite every post in your own words before submitting, and
> write your own replies in the thread. The same courtesy applies on r/rust,
> r/rails, Lobsters and r/programming: generated launch posts are removed or
> read as marketing. On r/rust a bare repo link is treated as a "code dump";
> the current rules expect a substantial project, a full text post and its
> trade-offs, so post the porting notes as a discussion written in your own
> words.

This is the material for introducing the project. It is a kit, not a bot:
posting it requires an account on each platform, a few minutes of reading that
platform's rules, and a person who will answer the comments. No posting is
automated here — that would be spam, it violates most of these communities'
self-promotion rules, and it would poison the first impression of a project
that is asking for technical critique.

**Status of the launch itself:**

- The public repository is live: `github.com/bindles/iron` (GitHub's canonical
  owner casing is `Bindles`); the status refresh is on `main`.
  The README and docs render and every relative link resolves.
- The vision site is published, but its hostname still contains the old
  project name. Freebuff Sites has no rename operation, so the URL is stable
  and the copy is what changes.
- No launch post has been made. No marketing account was used. No community
  has been contacted.
- The project is 0.1.0. It is not production ready, and the launch copy says
  so before anyone can discover it.

The goal of a launch is not traffic. It is **five people who understand the
wager and one who finds a real hole in it.**

---

## Positioning

### The category

**A Rails-shaped web framework in Rust.** Not a Rust web framework with a
router; not a Rails fork; not an ORM. The category is the convention layer
above axum and tokio.

### One line

> Rails' conventions in Rust, on tokio and axum.

### 25 words

> iron is a Rails-shaped web framework in Rust: resource routing, controllers,
> an ActiveRecord-shaped ORM, migrations and ERB-style views, with the
> conventions in the type system.

### 50 words

> iron brings Rails' shape to Rust: `resources` routing, controllers with
> filters, an ActiveRecord-shaped ORM, timestamped migrations and ERB-style
> views on tokio and axum. The conventions live in types and file layout, not
> in runtime lookup. 0.1.0, 3,020 tests and doc examples, five database adapters, four in-process
> in runtime lookup. 0.1.0, 912 tests and 1,100 doc examples, five database adapters, four in-process
> layer-5 crates, and an accurate list of what is missing.

### 100 words

> iron is a Rails-shaped web framework in Rust, built on tokio and axum. It
> gives you the part of Rails an application actually feels: `resources`
> routing, controllers with filters and strong parameters, an
> ActiveRecord-shaped ORM with migrations and callbacks, and ERB-style views
> with layouts, partials and form helpers. The design constraint is that the
> convention must be visible from the call site: a route registers its
> controller type, an association names its target type, and `save` does not
> validate behind your back. 3,020 tests and doc examples, five database adapters, no
> validate behind your back. 912 tests and 1,100 doc examples, five database adapters, no
> `method_missing`, and a README that lists exactly what is not implemented.
> MIT.

### The elevator story

Most Rust web frameworks stop at "here is a handler". Most Rails applications
start at "here is a resource". The distance between those two sentences is
where applications are actually built: a controller, a model, a migration, a
template, a route, a session, a form. iron is an attempt to close that
distance without importing Ruby's runtime.

### What it is not

- **Not a Rails replacement.** It is not API-compatible, and the README says
  so before the first example.
- **Not the fastest framework.** The suite measures more than twenty hot-path
  workloads and a bare-axum baseline on the same runtime. Those are one-machine
  measurements, not a ranking; no "fastest" claim is made.
- **Not production ready.** 0.1.0, no security audit, no operations story.
- **Not "Rust is better than Ruby".** It is a design experiment in what
  survives when a dynamic framework's shape meets a static language.
- **Not a full-stack framework in Rails' deployment shape.** Mail, jobs,
  websockets and uploads are separate crates: no broker, no broker-backed
  cable, no built-in upload endpoint. Assets are
  fingerprinted, not minified.

### The one-sentence why

> Rails is productive because it decides where things go; Rust is safe because
> it checks what you said. iron asks whether those decisions can be checked
> instead of guessed.

---

## The story

### The short narrative

Rails' productivity is not a single feature. It is a shape: a resource route
expands into controller actions, a controller renders a template by convention,
a model maps to a table by name, a migration records a schema change. Rust's
safety is not a single feature either. It is a refusal to guess: ownership,
exhaustive matches, `Result`, traits.

The interesting question is not "which language is better". It is "how much of
Rails' shape is convention, and how much is Ruby?" iron is an answer in code:
move the convention into a type argument, a file layout, a `match` arm or an
explicit call, and see what survives.

### The three ideas behind the shape

1. **A route knows its controller type.** `resources::<PostsController>("posts")`
   is not a string lookup; the route and the handler come from the same type.
   That is the smallest, clearest example of the wager.
2. **`save` saves.** Validation is a line in the controller, not a callback
   registry. A rejected write is a line you can point at, not a stack trace
   through the framework.
3. **One obvious way.** One router, one adapter trait, one template engine,
   one session store. A second mechanism is a design failure, not a
   convenience.

### The honest counter-narrative

The project is not finished, and the gaps are not a secret. The README has a
"Not implemented" section that names database-level constraints,
MVCC, the rest of the query language, brokers and a
cross-framework benchmark ranking. That section is part of the pitch, not an apology: a limitation
read before adoption is a decision, and a limitation discovered in production
is a bug report. Mail, jobs, websockets and uploads are in, but mostly
in-process: the section says what that costs (no durable mail queue, no
broker-backed cable).

### Why now

Rust's web ecosystem is mature enough to make this a convention-layer problem
rather than an infrastructure problem. axum, tokio, rusqlite and serde are
good enough that a framework can spend its novelty on the shape. At the same
time, Rust's application frameworks are still mostly "a handler and a
database", so the distance between a handler and an application is still an
open design question.

### Why not just use Rails

Most applications should. If you need mailers, jobs, a mature ecosystem and a
decade of production hardening, Rails is the right tool today. iron is an
experiment in whether its shape survives without its runtime. That is a
different question from "which framework should I ship this product on".

### Why not just use axum

axum is an HTTP framework, not a convention layer. It gives you a router, a
request and a response; it does not give you a resource route, a controller, a
model, a migration or a template. The bet is that those conventions are worth
a layer, and that the layer can be smaller when it borrows the HTTP stack.

### Why not Diesel or SeaORM

They are ORMs, and they are more capable than this one. The interesting part
of iron is not the query builder; it is the integration of routing,
controllers, views and migrations into one shape, with the ORM following the
same conventions. If you need a mature ORM today, use one of them.

---

## Audience and jobs

| Audience | What they already know | What they want | What to lead with | What not to say |
|---|---|---|---|---|
| **Rust developers who miss Rails** | Rust, maybe Rails | The speed of a Rails app without leaving Rust | The route/model/view shape and the demo | "Rust is faster" |
| **Rails developers curious about Rust** | Rails deeply, Rust lightly | To see which Rails ideas survive | The porting losses, `method_missing`, callbacks, conditioned `through` preloading | "Just rewrite it in Rust" |
| **Framework design people** | Several frameworks | A precise design argument | The doctrine, the promise ledger, the costs | Feature lists |
| **People who need a production framework today** | Their stack | A reason to choose or reject quickly | The "not production ready" line and the honest edges | "Production ready" |
| **Potential contributors** | Rust and maybe Rails | A bounded first card | `PORTING.md`, the gate, the doctrine | "Help wanted" with no scope |

### The job to be done

> "I want to see whether Rails' shape can exist in Rust without pretending
> Ruby's runtime exists, and I want to judge the trade-offs from code and
> tests, not from a benchmark chart."

That job is satisfied by the README, the doctrine and the demo. It is not
satisfied by a landing page that says "blazing fast".

---

## Proof points

Lead with things a reader can check. Every proof point has a caveat, and the
caveat is part of the proof.

| Proof point | What it proves | Caveat |
|---|---|---|
| `resources::<PostsController>("posts")` expands to the RESTful route set, four helpers and the view directory | The convention is real and typed | It is one route DSL, not all of Rails' routing. |
| `save` does not validate; the controller calls `validate` | The explicitness rule is enforced in code | More controller lines than Rails. |
| 3,020 tests and doc examples across framework, derive, CLI, demo and prover | "It works" has a definition | A count is not coverage, and no security audit exists. |
| 912 tests and 1,100 doc examples across framework, derive, CLI, demo and prover | "It works" has a definition | A count is not coverage, and no security audit exists. |
| The same operation script runs against memory, the JSON file, SQLite, PostgreSQL and MySQL | Storage is behind one seam | The contract is the intersection of the adapters, not every database feature. |
| The blog demo runs on JSON, memory or SQLite | The framework can build an application | It is a demo, not a production app. |
| Migrations are reversible or refuse to guess an inverse | The schema story is honest | No `change` magic, no schema diff generator. |
| `rust-anything prove .` reports a skipped stage as skipped | Evidence is explicit | It is a workspace prover, not a formal verification tool. |
| The README's "Not implemented" is accurate | The project does not hide its gaps | The list is the scope, not a promise of a date. |
| The benchmark suite is small and machine-dependent | The project quotes measurements and a same-runtime axum baseline | It cannot prove it is faster than Rails or another full-stack framework. |
| The final pass cut routed request time from 3.34 to 3.19 µs and routed allocations from 26.02 to 20.00, with a 7.9 MiB working set in a 40,000-request fixed-rate load | The performance work is measured, not asserted | One machine and one before/after pair; the 2.5 µs target is still open; not a capacity rating or cross-framework comparison. |
| SQLite uses native transactions; the memory and file adapters snapshot, and the docs say so | The remaining cost is named | O(database size) and serialised writers remain real limitations for the fallback. |

### The numbers we can use

- **0.1.0** — the version.
- **3,020** — tests and doc examples passing at the time of writing.
- **810** — tests passing at the time of writing.
- **1,100** — doc examples passing, across every public library item.
- **5** — storage adapters: memory, JSON file, SQLite, PostgreSQL and MySQL.
- **10** — doctrine principles.
- **0** — `method_missing`.
- **6** — questions in the porting test.
- **10** — promises in the ledger.
- **4** — stages in the prover.
- **8 MiB** — the request-body limit.
- **20.00** — routed request allocations, down from 26.02.
- **3.19 µs** — in-process routed `GET /`, down from 3.34 µs. The 2.5 µs target is still open.
- **7.9 MiB** — server working set in a 40,000-request fixed-rate load.
- **60–66%** — less allocation traffic for form parsing in an earlier measured pass.
- **MIT** — the license.

Do not turn those into a scorecard. "3,020 tests and doc examples" is evidence of a working
Do not turn those into a scorecard. "912 tests and 1,100 doc examples" is evidence of a working
suite, not evidence of correctness. "4 adapters" is a seam, not a benchmark.

### The numbers we cannot use

- Unmeasured requests per second, latency, throughput, memory per request,
  startup time, compile time, lines of code, "x% faster than Rails", "10x
  safer", "zero cost", "production grade", "battle tested", "audited",
  "stable".
- Any comparison with Rails, axum, Actix, Rocket, Diesel or SeaORM that the
  project has not measured under the same conditions.

A single-process median from `cargo bench` is allowed when the command, the
machine caveat and the workload definition travel with it. That is a
measurement, not a ranking. If a winner is needed, the benchmark is still the
first deliverable.

---

## Message architecture

### Master message

> **Rails' shape, checked by Rust.** Not a line-by-line port and not a
> benchmark claim: a convention layer where the route knows its controller,
> the model knows its table, and the reader can see the decision.

### Three pillars

1. **Shape.** The application keeps Rails' skeleton: resources, controllers,
   models, migrations, views, sessions, forms.
2. **Proof.** The skeleton is held by types, tests and a doctrine, not by a
   runtime that guesses. `resources` knows its controller; `save` does not
   validate; a query runs when awaited.
3. **Honesty.** The edges are named before they are hit: no database-level
   constraints, no MVCC, no benchmark claim. The README's
   "Not implemented" is a feature.

### Taglines

Use sparingly; a tagline is not an argument.

- **Rails' shape. Rust's guarantees.** (The site's headline.)
- **Conventions the compiler can hold.**
- **The route knows its controller.**
- **Port the shape, not the archaeology.**
- **One obvious way, and the receipts.**

### Vocabulary

Use the project's words consistently:

- **shape** — the application skeleton Rails provides.
- **convention** — a decision the framework makes and the reader can see.
- **promise** — a public claim with evidence and a falsifier.
- **falsifier** — an observation that would prove a promise false.
- **edge** — a named limitation.
- **seam** — `Adapter`, `Controller`, `ViewEngine`, `Model`, `Router`,
  `Migrator`.
- **snapshot transaction** — the memory and file fallback; not MVCC.
- **theoretical** — a model or complexity argument, not a measurement.

### Words to avoid

- "blazing", "lightning", "zero-cost", "production-ready", "battle-tested",
  "audited", "secure by default" without the list, "drop-in", "Rails
  replacement", "Rails killer", "10x", "faster than".
- "AI-powered", "revolutionary", "game-changing", "next-generation".
- "Just", "simply", "obviously" when describing a trade-off.

---

## Repository metadata

The repository is live and the About description is set; this longer version is
optional copy, not a deployment.

### GitHub description (under 350 characters)

> A Rails-shaped web framework in Rust, on tokio and axum: resource routing,
> controllers, an ActiveRecord-shaped ORM, migrations and ERB-style views,
> with the conventions in the type system. 0.1.0, 3,020 tests and doc examples, five storage
> with the conventions in the type system. 0.1.0, 912 tests and 1,100 doc examples, five storage
> adapters, and an accurate list of what is not implemented. MIT.

### Topics

`rust`, `web-framework`, `rails`, `axum`, `tokio`, `orm`, `migrations`,
`templates`, `convention-over-configuration`, `sqlite`.

Do not add `production-ready`, `benchmark`, `fast` or `security` as topics.

### Pinned issue

**Title:** Design critique: the wager, the promise ledger, and the two biggest
trade-offs

**Body:**

> This project is an experiment in porting Rails' shape to Rust without Ruby's
> runtime. The README and `DOCTRINE.md` are the argument; the demo blog is the
> proof that the shape can build something.
>
> I would like critique of two decisions in particular:
>
> 1. **Transactions.** SQLite now uses native `BEGIN`/`COMMIT`; the memory
>    and file adapters still snapshot, at O(database size) with serialised
>    writers. Is that fallback the right trade for those adapters, or should
>    they grow a native transaction API too?
> 2. **Explicit validation.** `save` saves; the controller calls `validate`.
>    It costs lines and makes a missed validation visible. Is the explicitness
>    worth the repetition, or is there a typed middle ground?
>
> Bug reports are welcome with a failing test. Design disagreements are
> welcome as issues that quote the doctrine sentence they disagree with.

### Release notes: v0.1.0

> **iron 0.1.0 — Rails' shape, in Rust**
>
> The first public version. A working framework and a demo application, not a
> drop-in Rails replacement.
>
> - Resource routing: `resources`, `resources_only`, `except`, namespace,
>   scope, nested resources, member and collection routes.
> - Controllers: filters, strong parameters, flash, sessions, CSRF,
>   `rescue_from`, and one action-error-to-response edge.
> - ORM: `#[derive(Model)]`, chainable queries, timestamps, associations,
>   eager loading, callbacks, validations, and five adapters (memory, JSON
> file, SQLite, PostgreSQL and MySQL).
> - Migrations: schema builder, reversible migrations, rollback and status.
> - Views: an ERB subset with layouts, partials, `content_for`, filters,
>   helper blocks and `form_with`, the form builder, assets and i18n.
> - CLI: `new`, `generate`, `routes`, `console`, `db:migrate`, `db:rollback`,
>   `db:status`.
> - Layer 5: `iron-mail` (mailers, SMTP and captured test delivery),
>   `iron-jobs` (queues, retries, inline adapter), `iron-cable` (channels
>   over WebSockets) and `iron-storage` (disk and memory uploads, variants).
> - Prover: `rust-anything prove` reports evidence per stage and marks a
>   skipped stage as skipped.
>
> **Not in this release:** MVCC, database-level constraints,
> the rest of the query language, a broker-backed cable,
> a built-in upload endpoint, and a cross-framework benchmark ranking. The README's
> "Not implemented" section is the complete list.
>
> 3,020 tests and doc examples. MIT. Benchmarked, not ranked.
> 912 tests and 1,100 doc examples. MIT. No performance claim.

---

## The site and docs

The site is the front door; the README is the manual. Keep them consistent.

### Home page copy

**Title:** iron — Rails' shape, Rust's guarantees

**Description:** iron is a Rails-shaped web framework in Rust: resource
routing, controllers, an ActiveRecord-shaped ORM, migrations and ERB-style
views on tokio and axum.

**Hero:** Rails' shape. Rust's guarantees.

**Lede:** Resource routing, controllers with filters, an ActiveRecord-shaped
ORM, timestamped migrations, ERB-style views, sessions, flash and CSRF —
conventions Rails taught us, rebuilt where the compiler can hold them.

**Hero note:** 3,020 tests and doc examples across the framework, CLI, demo app and prover. On
**Hero note:** 912 tests and 1,100 doc examples across the framework, CLI, demo app and prover. On
tokio and axum. No hidden magic.

**Primary CTA:** See what works. **Secondary CTA:** Read the doctrine.

**Promises section:** Four promises you can check today, with a link to the
promise ledger.

**Doctrine section:** The document we argue with. Ten principles, a decision
hierarchy, a promise ledger, the porting test, and a measured performance
model.

**Edges section:** What is not here, said plainly. Database-level
constraints, MVCC, the rest of the query language, brokers, Redis, in-place hot
swapping, a cross-framework benchmark ranking.

**Final CTA:** Read the code. Argue with the doctrine. MIT, 3,020 tests and doc examples, a demo
**Final CTA:** Read the code. Argue with the doctrine. MIT, 912 tests and 1,100 doc examples, a demo
blog that runs on JSON, memory or SQLite.

### Docs pages

- **README:** the manual. Keep the quick start and the complete "Not
  implemented" list. Add "The promise ledger" and "The theoretical
  performance model" as short summaries linking to the doctrine.
- **Doctrine:** the argument. The wager, the problem, the decision procedure,
  the ten principles, the promise ledger, the porting test, the performance
  model, the security contract and the change protocol.
- **Porting:** the backlog. One card per feature, with the six-question test,
  file ownership and acceptance tests.
- **License:** MIT.

### Metadata to keep current

- Title, description and canonical URL on the home page and every docs page.
- Open Graph title, description, type and URL; Twitter card `summary`.
- `theme-color`, favicon, and the site's language.
- No `og:image` until there is a real, readable social card. A generated
  image with text is worse than no image.

### What not to put on the site

- A benchmark chart, a speed comparison or a "10x" claim.
- A "production ready" badge.
- A logo wall of users; there are none.
- A pricing page or a hosted service.
- A newsletter signup that collects addresses with no content plan.
- A "stars" counter or a vanity metric.

---

## Channel plan

Read each community's current rules before posting. They change, and a removed
post is worse than a late one.

**Primary channel: Hacker News.** The launch is one Show HN now that the public
repository exists. r/rust and Lobsters are the only secondary drafts. Every
other channel is optional and must not delay the first post.

| Channel | Format | Status | Timing | Rule that matters |
|---|---|---|---|---|
| **GitHub** | Public repo, README, description; topics and pinned issue pending | Repo live; metadata partly done | T-7 | The README and links already work before any post. |
| **Vision site** | Published home and docs | Ready to update | T-7 | Keep the copy consistent with the README. |
| **Hacker News** | `Show HN: iron – Rails' conventions in Rust` | Primary | T-0, weekday morning US Pacific | HN bans LLM-written or LLM-edited submissions and comments. Something people can try must exist. Stay for two hours. Never ask for upvotes. |
| **r/rust** | Text post: porting notes, trade-offs, a question | Secondary | T+7 | Bare repo links are code dumps. Full context, disclosure, no generated text. Check the weekly showcase thread. |
| **Lobsters** | Link + first comment with the trade-offs | Secondary | T+14 | Small and technical. A hype title is punished. |
| **r/rails** | Discussion: "I rebuilt Rails' shape in Rust; here is what did not translate" | Optional | T+21 | Frame it as a porting note, not an ad. Rails people care about the losses. |
| **This Week in Rust** | Project submission form | Optional | T+28 | One line: what it is and what is new. Use the current issue's form. |
| **Rust users forum** | "Announcing iron 0.1" in Show and Tell | Optional | T+35 | Long-form is welcome. Link the doctrine and ask for design critique. |
| **dev.to** | Article: the porting notes | Optional | T+42 | Disclose authorship and link the original discussion. |
| **r/programming** | Optional, last | Not planned | Never in this sequence | Broad audience, low signal. Skip unless a good discussion exists to point to. |
| **X / Bluesky / Mastodon** | Short thread | Optional | Not scheduled | Personal account, after the sequence. Do not cross-post the same text. No engagement bait. |

Rules that apply everywhere:

- **One post per community, one community per week.** Do not cross-post the
  same day; it reads as a campaign.
- **Disclose authorship** in the first line or the flair.
- **Write it yourself.** No generated text, no generated edits, no generated
  replies. This kit is raw material.
- **Do not ask for upvotes**, do not use alt accounts, do not buy promotion.
- **Answer every technical question** for the first few hours. "I don't know
  yet, that's a good card" is a fine answer.
- **Do not argue with "just use Rails."** Agree that Rails is the right tool
  for most applications, and say what question this project is exploring.
- **If a moderator removes a post, do not repost it.** Ask what would be
  acceptable, or move on.
- **Do not post a 404.** The repository is public; recheck it before a Show
  HN, an r/rust post or a Lobsters link.

---

## Post drafts

These are notes, not copy. Rewrite them in your own words; see the warning at
the top. A draft is useful for the shape of the argument, not for the exact
sentences. **Show HN is the primary draft. r/rust and Lobsters are the only
secondary drafts. The remaining drafts are optional appendices and must not
delay T-0.**

### Show HN

**Title:** `Show HN: iron – Rails' conventions in Rust, on tokio and axum`

**Body:**

> I like how fast a Rails application takes shape, and I like the guarantees
> Rust gives you. This is an attempt to have both: Rails' conventions moved
> into the type system and the file layout, instead of into a runtime.
>
> A route registers its controller type, so routing and dispatch cannot drift:
>
> ```rust
> app.resources::<PostsController>("posts");
> ```
>
> That expands to the RESTful route set, four path helpers, `views/posts/`, and
> a controller whose `index` renders `views/posts/index.html.erb` by convention.
> The ORM is `#[derive(Model)]` with chainable queries, associations,
> migrations and callbacks. Views are an ERB subset with layouts, partials and
> form helpers.
>
> The interesting part (for me) is what did not translate. Rails' `send` /
> `method_missing` dynamism has no Rust equivalent, so filters are a list plus
> a `match` and callbacks name an inherent method. `around_action` becomes two
> hooks because Rust has no method wrapper to yield; `form_with do |form|` works
> because the view engine now has one owner of its capture state; a
> `rails console` becomes a typed command set, because Rust has no REPL. The
> doctrine document argues those trade-offs explicitly, including the promise
> ledger and a measured performance model with its caveats.
>
> Status: 0.1.0, 3,020 tests and doc examples, five database adapters (memory, JSON file,
> Status: 0.1.0, 912 tests and 1,100 doc examples, five database adapters (memory, JSON file,
> SQLite, PostgreSQL and MySQL), a demo blog that runs on JSON, memory or SQLite, and four in-process layer-5
> crates (mail, jobs, cable, storage). No database-level constraints, no MVCC,
> streaming uploads are opt-in, no broker or Redis, no cross-framework benchmark ranking. The README's "Not implemented" section is accurate.
>
> Repo: https://github.com/bindles/iron
> Doctrine: https://github.com/bindles/iron/blob/main/DOCTRINE.md
>
> I would especially like critique of the transaction model (snapshot
> transactions that serialise writers) and the view engine's expression
> language. Those are the two places I am least sure the trade-off is right.

**What not to add:** "Please upvote", "We're on Product Hunt", a benchmark
chart, or a claim that it is production ready. Do not edit the post with an LLM
after submitting.

### r/rust

**Title:** `What survives when you port Rails' shape to Rust (0.1.0)`

**Body:**

> I have been porting Rails' shape to Rust on tokio + axum. Not a line-by-line
> port — the part an application actually feels: `resources` routing,
> controllers with filters, an ActiveRecord-shaped ORM, migrations, ERB-style
> views, sessions, flash and CSRF.
>
> The design constraint is that nothing may depend on code the reader cannot
> see from the call site. `save` does not validate; the controller calls
> `validate()`. Queries execute when awaited. A filter is a `match` arm, not a
> symbol lookup. The route registers the controller type, so the two cannot
> disagree:
>
> ```rust
> app.resources::<PostsController>("posts");
> ```
>
> What is in: resource routing (nested, shallow, constrained, defaults,
> member/collection), strong parameters, filters (before, around and skip),
> formats and streaming, `rescue_from`, derived models, chainable queries,
> associations (conditions, nested attributes, eager loading proven with a
> counting adapter), reversible migrations with rollback, an ERB subset with
> helper blocks and `form_with`, assets, i18n, sessions, flash, CSRF, static
> files with ETags, compression and ranges, request caps and deadlines, a
> CLI with a typed console, four in-process layer-5 crates, and a prover that
> reports skipped stages as skipped.
>
> What is not: database-level constraints, MVCC, streaming
> uploads, a broker-backed cable, a built-in upload endpoint,
> benchmark claims.
>
> 3,020 tests and doc examples; the demo blog is an end-to-end test and runs on JSON, memory or
> 912 tests and 1,100 doc examples; the demo blog is an end-to-end test and runs on JSON, memory or
> SQLite. MIT.
>
> The source is public: https://github.com/bindles/iron (canonical
> `Bindles/iron`). Start with the README and the doctrine.
>
> Happy to go into any of the trade-offs — particularly snapshot
> transactions, the explicit-validation choice, and where the template engine
> should stop. I am not claiming this is faster than Rails; there is no
> benchmark.

**What not to add:** A bare link. A generated body. A claim that the project
is "production ready". A request for stars.

### r/rails

**Title:** `I rebuilt Rails' shape in Rust. Here is what did not survive the port.`

**Body:**

> This is not "Rails is bad" or "Rust is better." It is a porting note from
> someone who likes Rails' shape and wanted to see which parts of it are
> convention and which parts are Ruby.
>
> What survived cleanly:
>
> - `resources` → a typed DSL that expands to the same RESTful route set and
>   helpers.
> - controllers with `before_action`-style filters, strong parameters, flash,
>   sessions, CSRF.
> - ActiveRecord's model shape: `#[derive(Model)]`, table from the type name,
>   `save`, associations, migrations, callbacks.
> - ERB: layouts, partials, `content_for`, form helpers, escaped output.
>
> What did not:
>
> - `method_missing` / `send`-based dispatch. Filters became an explicit list
>   and a `match`; callbacks name an inherent method.
> - `method_missing` as a dispatch mechanism; an explicit list and a `match`
>   keep the convention readable. `form_with do |form|` did translate, with
>   one owner of the capture state.
> - Conditioned `through` preloading and `belongs_to` preloading. Nested
>   attributes, `has_many` conditions and `around_action` did translate.
> - Real transactions on every adapter. SQLite uses `BEGIN`/`COMMIT` now; the
>   memory and file adapters snapshot and serialise writers, which is exact
>   but does not scale to a large database.
>
> The doctrine document is the interesting artefact: it says what the project
> optimises for and what it refuses to do. I would genuinely like Rails
> people's reaction to it, especially the "port the shape, not the
> archaeology" rule.
>
> Repo: https://github.com/bindles/iron
> Doctrine: https://github.com/bindles/iron/blob/main/DOCTRINE.md

**What not to add:** "Rails is dying." "Ruby is slow." A feature-count
comparison. A demand that Rails maintainers respond.

### Lobsters

**Title:** `iron: Rails' conventions in Rust`

**URL:** https://github.com/bindles/iron

**First comment:**

> Author here. The short version: resource routing, controllers, an
> ActiveRecord-shaped ORM, migrations and ERB-style views on axum/tokio, with
> conventions pushed into types and file layout rather than runtime lookup.
> 0.1.0, MIT, 3,020 tests and doc examples, five database adapters.
> 0.1.0, MIT, 912 tests and 1,100 doc examples, five database adapters.
>
> The two design decisions most worth arguing with:
>
> 1. SQLite transactions are native; the memory and file adapters snapshot
>    through the adapter trait, so every adapter gets transactions. Exact, and
>    O(database) per transaction on the fallback.
> 2. `save` does not validate. Validation is a method the controller calls, so
>    a rejected write is a line you can point at.
>
> The README lists what is missing (database-level constraints, MVCC,
> brokers) rather than implying it exists. There is a
> machine-dependent benchmark suite with a bare-axum baseline; it is measured,
> not ranked, so there is no "fastest" claim.

**What not to add:** A title with "Show", "blazing" or "Rails killer". A first
comment that is only a link.

### This Week in Rust

> **Project:** iron — Rails' conventions in Rust, on tokio and axum
> **Repo:** https://github.com/bindles/iron
> **One line:** Resource routing, controllers, an ActiveRecord-shaped ORM,
> migrations and ERB-style views, with the conventions in the type system;
> 3,020 tests and doc examples and an honest list of what is not implemented.
> 912 tests and 1,100 doc examples and an honest list of what is not implemented.
> **License:** MIT

Use the current issue's submission form. Do not submit the same project every
week.

### Rust users forum

**Title:** `Announcing iron 0.1: Rails' shape, in Rust`

**Body:**

> This is a first public version of a Rails-shaped framework in Rust, built on
> tokio and axum. The point is not "Rails, but Rust"; it is an experiment in
> moving Rails' conventions into the type system and the file layout instead
> of a dynamic runtime.
>
> The README is the manual; `DOCTRINE.md` is the argument. The doctrine has a
> promise ledger with evidence and falsifiers, a six-question porting test, and
> a measured performance model. It is deliberately explicit about the costs:
> `save` does not validate, the memory and file adapters snapshot, there are
> no database-level constraints, and the benchmark suite measures one machine
> rather than ranking frameworks.
>
> I would welcome design critique, especially of the transaction model and the
> template engine's expression language. Bug reports with a failing test are
> the most useful kind.

### dev.to article

**Title:** `What survives when you port Rails' shape to Rust`

**Subtitle:** `A porting note about `method_missing`, `before_action`, `save`
and the parts of Rails that are Ruby rather than shape.`

**Outline:**

1. The question: how much of Rails is convention and how much is Ruby?
2. The shape: a resource, a controller, a model, a migration, a view.
3. What moved into types: the route/controller link, the association target,
   the table name.
4. What became an explicit line: validation, filters, query execution.
5. What did not survive: `method_missing`, lazy queries, conditioned
   `through` preloading, real transactions.
6. The doctrine: a promise ledger and a measured performance model.
7. What is not implemented, and why that list is part of the pitch.
8. What I would like to learn from the next application that tries it.

**Disclosure:** "I wrote iron. This is a porting note, not a review of Rails."
Do not present the article as an independent evaluation.

### Short social drafts

These are notes for a personal account, not a campaign. Do not cross-post the
same text; do not use automated scheduling.

**X / Bluesky / Mastodon:**

> Rails' shape, checked by Rust. A resource route that knows its controller, a
> `save` that does not validate behind your back, one adapter seam, and a
> README that says what is missing. 0.1.0, 3,020 tests and doc examples;
> benchmarked, not ranked. https://github.com/bindles/iron
> README that says what is missing. 0.1.0, 912 tests and 1,100 doc examples, no benchmark claims.
> https://github.com/bindles/iron

**LinkedIn:**

> I have been working on a Rails-shaped web framework in Rust. The interesting
> problem is not HTTP or the ORM; it is how much of Rails' productivity is
> convention and how much is Ruby. The doctrine document is the argument, and
> the README is honest about what is not there yet. If you have ported a
> dynamic framework to a static language, I would like to compare notes.

Do not add "thrilled to announce", "game-changing" or a request for shares.

---

## Objection handling

**"Why not just use Rails?"**
Most applications should. This is not an argument that Rails is wrong; it is
an experiment in whether its conventions survive without a dynamic runtime.
If you need mailers, jobs, a mature ecosystem and a decade of production
hardening, use Rails today.

**"Why not Actix/Axum/Rocket directly?"**
Those are HTTP frameworks. This is the convention layer above one: resources,
controllers, an ORM, migrations, templates. You can use axum directly and keep
more control; the bet here is that the conventions are worth the layer.

**"Rust already has SeaORM/Diesel/sqlx."**
Yes, and they are more capable than this ORM. The interesting part of iron is
not the query builder; it is the integration of routing, controllers, views
and migrations into one shape, with the ORM following the same conventions.

**"Non-SQL transactions are snapshots."**
Yes, for the memory and file adapters, and the docs say so. For a large
database they are the wrong tool. They are exact for the sizes the JSON adapter
is for, and they were a deliberate one-contract fallback while SQLite moved to
native `BEGIN`/`COMMIT`. Native transactions for the remaining adapters are a
task card.

**"0.1.0 and no database-level constraints. Why announce it?"**
Because the design is the thing worth critique, and it is easier to critique
now than after six more subsystems depend on it. The limitations are listed
before anyone hits them.

**"The template engine is not ERB."**
Correct. It is an ERB subset: expressions, conditionals, loops, partials,
`content_for`, filters. No arbitrary Ruby, no block helpers (yet). The subset
is documented tag by tag.

**"You can't call this production ready."**
We don't. The README says 0.1.0 and the launch copy says not production ready
before anyone can discover it. If you need production today, this is not the
tool.

**"Where are the benchmarks?"**
In `crates/iron/benches/request.rs`, with allocation counts in
`crates/iron/benches/alloc.rs` and the load path in
`crates/iron/benches/load.rs`. The final run put a prebuilt routed `GET /` at
3.19 µs with 20.00 allocations and 6,119 bytes, and bare axum at 1.15 µs. A
40,000-request fixed-rate load used 7.9 MiB and measured 99.0 µs p50. The
2.5 µs routed target is still open. An earlier run measured a warm 64 KiB
static file at 2.62 µs and an in-memory SQLite find at 1.42 µs. Those are
one-machine medians, not a ranking. The doctrine has the model and its costs; a cross-framework
comparison is still missing, and that is why there is no "fastest" claim.

**"`method_missing` is what makes Rails productive."**
It is one thing that makes Rails productive, and it is the thing that cannot
survive without a dynamic runtime. The port keeps the shape — a filter list, a
callback order, a resource DSL — and loses the mechanism. The doctrine argues
the cost explicitly.

**"Why is `form_with` a builder, not a second engine?"**
The view engine gives the parser, renderer and capture state one owner, so a
helper can receive a block. `form_tag` still works; `form_with do |form|` is a
builder on that engine, not a reason for a second template engine.

**"Is this secure?"**
The framework has safe defaults (CSRF, escaping, bound SQL, cookie flags,
static path checks) and no security audit. Authentication, authorisation, TLS,
rate limiting and a threat model are the application's job. Do not describe
the project as audited or hardened.

**"Who is this for?"**
Rust developers who miss Rails' shape, Rails developers curious about Rust,
and people interested in convention-over-configuration as a design problem.
It is not for someone who needs a production framework today.

**"Why should I trust the tests?"**
You shouldn't trust a count. Run the suite. The count is a falsifiable claim,
not a guarantee; the adapter contract test and the demo are the evidence that
matters.

**"What if I disagree with the doctrine?"**
Open an issue that quotes the sentence you disagree with, the observation
that contradicts it, and the cost of the change. A design disagreement with a
falsifier is the most useful kind of issue.

---

## Launch sequence

### T-7 days: make it real

- [x] Create the public repository (done: github.com/bindles/iron, canonical
      owner casing `Bindles`).
- [x] From the workspace root, point the existing remote at it and push the
      checked branch:
      `git remote set-url origin https://github.com/Bindles/iron.git`
      `git push -u origin main`  (done: the public repository is current)
- [x] If the push asks for credentials, sign in first with
      `git credential-manager github login`.
- [x] Confirm the README renders and every relative link resolves on GitHub
      (verified: every relative link and heading anchor resolves).
- [ ] Add the repo topics above; the description is set.
- [ ] Create the pinned design-critique issue.
- [x] Check that `LICENSE`, `README.md`, `DOCTRINE.md`, `PORTING.md` and
      `MARKETING.md` are on `main`.
- [ ] Run the gate on a clean checkout: `cargo fmt --check`, `cargo clippy
      --workspace --all-targets -- -D warnings`, `cargo test --workspace`,
      `cargo run -p rust-anything -- prove .`.
- [ ] Run the docs checks: `cd site && bun install && bun run docs && bun run
      check:docs`.
- [ ] Run `bun run check:links` against the published site.
- [ ] Fix the site's old hostname references if the copy still says
      `iron-vision`; do not promise a URL rename.
- [ ] Confirm the site's home and docs pages match the README's claims.
- [ ] Re-read the README's "Not implemented" list and update it.
- [ ] Make sure the demo blog runs from a fresh clone, including migrations,
      on JSON and SQLite.
- [ ] Remove any generated text from the launch drafts and rewrite them in your
      own words.

### T-3 days: rehearse

- [ ] Read the current rules of each channel you plan to use.
- [ ] Use Hacker News as the primary channel; r/rust and Lobsters are the
      only secondary drafts before T+28.
- [ ] Write the post in your own words; do not edit it with an LLM.
- [ ] Prepare three concrete answers: the transaction trade-off, the
      explicit-validation trade-off, and what is not implemented.
- [ ] Prepare one question you genuinely want answered.
- [ ] Ask one trusted person to read the post for claims the project cannot
      support.
- [ ] Decide what you will not argue about (Rails vs Rust, benchmark bait,
      "just use Rails").
- [ ] Check the time zone: a weekday morning US Pacific is a common window,
      but the thread matters more than the minute.

### T-0: publish and stay

- [ ] Publish only when the demo is runnable and the remaining checks pass.
- [ ] Post in one channel.
- [ ] Stay in the thread for two hours.
- [ ] Answer technical questions; say "I don't know yet" when you don't.
- [ ] Save every substantive objection as an issue or a `PORTING.md` card.
- [ ] Do not ask for upvotes.
- [ ] Do not cross-post the same day.
- [ ] Do not edit the post with an LLM after submitting.
- [ ] Do not argue with bad-faith comments; answer the technical ones.

### T+7 to T+21: one community at a time

- [ ] Post in at most one new community per week, after the first thread
      has settled and the documentation gaps it exposed are fixed.
- [ ] Link the first discussion when relevant; do not spam it.
- [ ] Fix the documentation gaps the thread exposed before the next post.
- [ ] Thank the moderators if they engaged.
- [ ] Write a short "what the launch taught us" note and link the issues it
      produced.
- [ ] Do not chase a second wave of attention with the same material.

### T+28 to T+60: turn attention into work

- [ ] Triage every issue; label design, bug, docs, card.
- [ ] Turn the best objection into a doctrine or `PORTING.md` change.
- [ ] Add the missing test or benchmark the thread asked for.
- [ ] Publish a short follow-up only if there is a real result: a fixed bug,
      a new card, a doctrine change.
- [ ] Do not publish a "we got X stars" post.

---

## Launch checklist

### Before the first post

- [x] The GitHub repository is public and the README renders.
- [x] `LICENSE`, `README.md`, `DOCTRINE.md`, `PORTING.md`, `MARKETING.md` are
      on `main`.
- [x] `github.com/bindles/iron` exists (canonical `Bindles/iron`); the README
      and site links resolve.
- [ ] The vision site is published and loads.
- [ ] The site copy and the README agree on 0.1.0, 3,020 tests and doc examples, five adapters
- [ ] The site copy and the README agree on 0.1.0, 912 tests and 1,100 doc examples, five adapters
      and the "not implemented" list.
- [ ] `cargo test --workspace` and `cargo run -p rust-anything -- prove .`
      pass on a clean checkout.
- [ ] `cargo run -p blog` works from a fresh clone, including migrations.
- [ ] The "Not implemented" list is current.
- [ ] A pinned issue invites design critique and says how to report a bug.
- [ ] No benchmark or speed claim appears anywhere.
- [ ] No "production ready" claim appears anywhere.
- [ ] The launch post is written in your own words, not generated.

### Day of

- [ ] Post in one channel, in the morning (US Pacific) on a weekday.
- [ ] Stay in the thread for two hours.
- [ ] Save every substantive objection as an issue or a `PORTING.md` card.
- [ ] Do not cross-post the same text to two communities, and do not post in
      a new community more than once a week.
- [ ] Do not ask for upvotes.
- [ ] Do not edit the post with an LLM.

### After

- [ ] Thank the moderators if they engaged.
- [ ] Write a short "what the launch taught us" note and link the issues it
      produced.
- [ ] Fix the documentation gaps the thread exposed before the next channel.
- [ ] Check that the site still tells the truth after the fixes.

---

## Measurement and learning

The launch is an experiment, not a campaign. Measure what teaches you
something; ignore what only flatters the project.

### Leading indicators

- **A reproduction of the demo** — someone runs it and files a bug with a
  failing test.
- **A precise disagreement** — someone quotes a doctrine sentence and offers a
  falsifier.
- **A porting report** — someone tries a small real application and says where
  the shape hurt.
- **A volunteer card** — someone runs the live PostgreSQL or MySQL contract
  tests against another server version and reports what differs.
- **A docs fix** — someone finds a limitation that was not named.

### Vanity indicators

- Stars, upvotes, impressions, follower counts, "number one on HN" screenshots.
  They are not useless, but they are not the goal, and they do not justify a
  claim.

### What to record

- The channel, the time, the post text, and the first 10 substantive comments.
- Every objection and whether it became an issue, a card, a docs fix or a
  doctrine change.
- The bug reports, with links to the failing tests.
- The repository's issue labels and the first-time contributor count.
- What the thread misunderstood: that is a documentation bug.

### What not to record

- A "conversion rate" from a free framework to a paid product; there is no
  paid product.
- A star velocity chart used as a proxy for quality.
- A competitor comparison the project did not measure.

### The retrospective

After the first month, write one page:

1. What did people understand without explanation?
2. What did they consistently misunderstand?
3. Which objection was right?
4. Which promise was not believed, and why?
5. What did the launch produce that is still useful?

If the answer to (5) is "nothing", the launch was entertainment, not work.
That is a finding, not a failure; do not repeat it without changing something.

---

## Risk register

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| **A stale 404 claim or link when someone posts** | Low now that the repo is live | A misleading first impression | Recheck the README and links before any post; keep this kit's status current. |
| **HN removes a generated post** | High if the draft is pasted | Lost launch and a bad reputation | Rewrite in your own words; no LLM edits; read the 2026 rules. |
| **"Just use Rails" dominates the thread** | High | The design discussion is drowned | Agree that Rails is right for most apps; ask what question the project is exploring. |
| **Benchmark bait** | High | The thread argues about a comparison that does not exist | Say the suite is a small machine-dependent harness, not a comparison; point to the model and the experiment cards. |
| **"Production ready?"** | High | Someone deploys it and gets hurt | Say no in the README, the site and the first paragraph of every post. |
| **A security issue is disclosed publicly** | Low but serious | Reputation and user harm | Have a security policy; do not claim an audit; fix and disclose clearly. |
| **The project looks finished until the edges are hit** | Medium | Users feel misled | Lead with "Not implemented"; put the edges in the README, the site and the post. |
| **The maintainer burns out answering the same question** | Medium | The project stalls | Write the FAQ, link the doctrine, and close duplicate issues with a link. |
| **Scope creep from the thread** | Medium | The roadmap becomes a wish list | Save objections as cards; do not promise dates; the doctrine is the tie-breaker. |
| **The site URL still says `ironrails`** | Certain | A small brand inconsistency | Keep the stable URL; do not promise a rename; the copy uses `iron`. |
| **A generated social card has unreadable text** | Medium | A bad first image | No `og:image` until there is a real, readable card. |
| **A contributor's PR conflicts with the doctrine** | Medium | A hostile review or a silent drift | Point to the doctrine and the porting test; ask for a card, not a drive-by. |

---

## Assets

### What exists

- The public repository — `github.com/bindles/iron` (canonical `Bindles/iron`);
  the current tree is on `main`.
- `README.md` — the manual, the examples and the accurate "Not implemented"
  list.
- `DOCTRINE.md` — the argument, the promise ledger, the porting test and the
  performance model.
- `PORTING.md` — the task cards and acceptance tests.
- `MARKETING.md` — this kit.
- `site/public/index.html` — the vision site; home copy, promises, doctrine
  summary and honest edges.
- `site/public/docs/*.html` — the HTML edition of the README, doctrine,
  porting backlog and license.
- `site/public/style.css`, `site/public/docs.css` — the site styling.
- `site/public/favicon.svg` — the rail mark.
- The demo blog — the proof that the shape can build an application.

### What is missing, and why

- **A social preview image.** A generated image with exact text is unreliable;
  use a real screenshot or a designed card, not a generated one.
- **A logo system.** The rail mark exists; a full identity does not. Do not
  invent one for a launch.
- **A cross-framework benchmark.** The same-host Iron and axum harness exists;
  a fair comparison with Rails or another full-stack framework does not.
- **A screencast.** A terminal recording of the demo would help, but it is not
  a substitute for a runnable repository.
- **A mailing list.** No list until there is a content plan and a privacy
  story.
- **A contributor guide.** `PORTING.md` and the gate are the start; a
  `CONTRIBUTING.md` is a later card.

---

## Final readiness statement

This kit is ready to use when all of these are true:

- [x] The repository is public, the README renders, and every link in it
      resolves.
- [ ] The site is published and its copy matches the README.
- [ ] The gate passes on a clean checkout.
- [ ] The demo runs from a fresh clone.
- [ ] The "Not implemented" list is current.
- [ ] The doctrine's promise ledger matches the code and the tests.
- [ ] The launch post is written in your own words and contains no performance
      claim.
- [ ] You have read the current rules of the channel you chose.
- [ ] You have two hours to answer comments and no expectation of a front page.
- [ ] You are ready to hear that the transaction model is wrong.

The current status: **the copy, docs and site are ready and the public
repository is live; the open work is topics, the pinned issue, the remaining
gate checks and writing the launch post in your own words.**

No posting is automated by this document. No account is used. No community is
contacted. The next action is a person reading the channel's rules, writing the
post in their own words, and finishing the remaining gate checks.
