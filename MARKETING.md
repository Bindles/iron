# Launch kit: talking about ironrails

> **Read this before pasting anything.** Hacker News' 2026 guidelines forbid
> generated text in submissions and comments — they explicitly say not to use an
> LLM for *any* of the text, "not even to edit it". The drafts below are
> notes and raw material. Rewrite every post in your own words before
> submitting, and write your own replies in the thread. The same courtesy
> applies on r/rust, r/rails, Lobsters and r/programming too: generated
> launch posts are removed or read as marketing. On r/rust a bare repo link is
> treated as a "code dump"; the current rules expect a substantial project, a
> full text post and its trade-offs, so post the porting notes as a discussion
> written in your own words, and only once the repository exists.

This is the material for introducing the project. It is a kit, not a bot:
posting it requires an account on each platform, a few minutes of reading that
platform's rules, and a person who will answer the comments. No posting is
automated here — that would be spam, it violates most of these communities'
self-promotion rules, and it would poison the first impression of a project
that is asking for technical critique.

**Status of the posting itself:** nothing has been posted and no marketing
account was used. The four channel drafts below (Show HN, r/rust, r/rails,
Lobsters), the This Week in Rust submission and the objection handling are
ready for a person with accounts; the launch checklist is the sequence. That is
the closest this kit can honestly get to "assign marketing agents" without
credentials and without spamming communities.

The goal of a launch is not traffic. It is **five people who understand the
wager and one who finds a real hole in it.**

---

## The one-paragraph pitch

> ironrails is a Rails-shaped web framework in Rust, built on tokio and axum.
> It gives you `resources` routing, controllers with filters and strong
> parameters, an ActiveRecord-shaped ORM with migrations, and ERB-style
> templates — with the conventions moved into the type system instead of a
> runtime. No `method_missing`, no open classes, no implicit template lookup.
> 418 tests, three storage adapters, and a README that lists exactly what is
> not implemented. MIT.

Shorter, for a title or a bio line:

> Rails' conventions in Rust, on tokio and axum. 418 tests, honest limitations.

---

## Who this is for

- Rust developers who like Rust but miss how quickly a Rails app takes shape.
- Rails developers who have looked at Rust web frameworks and found the
  distance between "a handler" and "an application" too large.
- People interested in convention-over-configuration as a design problem in a
  statically typed language, whether or not they write Rust.

It is **not** for someone who needs a production framework today. Say that
plainly in the post, and the comments will be about the design instead of
about the missing mailer.

---

## What to lead with

1. **The wager.** Rails' conventions can live in the type system and the file
   layout. The route registers its controller type; the association names its
   target type. That is the interesting idea.
2. **The shape.** A side-by-side of `resources` → controller → model → view is
   more convincing than any feature list.
3. **Honesty.** The README's "Not implemented" section is a feature of the
   project, not an apology. Lead with it and the thread stays technical.
4. **The doctrine.** `DOCTRINE.md` is the argument, including its costs. Link
   it for the people who want to disagree in detail.
5. **The demo.** A blog with CRUD, nested comments, validation, flash, CSRF
   and migrations that runs on JSON, memory or SQLite.

## What not to lead with

- Performance. There is no benchmark suite and no claim.
- "Rails replacement." It is not one, and saying so invites a fight it loses.
- Feature-count comparisons with Rails. Rails wins, and that is not the point.
- "Production ready." It is version 0.1.0.

---

## Channels and their rules

Read each community's current rules before posting; they change, and a removed
post is worse than a late one.

| Channel | Format | Notes |
|---|---|---|
| **Hacker News** (Show HN) | `Show HN: ironrails – Rails' conventions in Rust` | Submit at https://news.ycombinator.com/submit; the title must begin "Show HN". It must be something people can try (the public repo), so wait until the repo exists. Write the text yourself — HN bans LLM-written or LLM-edited posts and comments. Be present for the first two hours. Never ask for upvotes or comments. |
| **r/rust** | Text post: the porting notes, the trade-offs and a question — not a repo link drop | Bare repo links are treated as code dumps; the rules expect substantial work, full context and trade-offs. Check the current rules and any weekly showcase thread, flair it, disclose that you wrote it, and write the text yourself (no generated text). |
| **r/rails** | Discussion post, not an ad: "I rebuilt Rails' shape in Rust; here is what did not translate" | Frame it as a porting post. Rails people will care about the losses (`method_missing`, callbacks with symbol lookup, `form_with` blocks) more than the wins. |
| **Lobsters** | `ironrails: Rails' conventions in Rust` under `rust` / `web` | Lobsters is small and technical. A title without hype and a comment with the trade-offs works better than a sales pitch. |
| **This Week in Rust** | Submit the repo to the weekly "crates" / project section | Use the submission form linked in the latest issue. One line: what it is, what is new. |
| **Rust users forum** | "Announcing ironrails 0.1" in *Show and Tell* | Long-form is welcome there. Post the doctrine link and ask for design critique. |
| **r/programming** | Optional, last | Broad audience, low signal. Skip it unless the other threads produce a good discussion you can point to. |

Rules that apply everywhere:

- **One post per community, one community per week.** Do not cross-post the
  same day; it reads as a campaign.
- **Disclose authorship** in the first line or the flair.
- **Do not ask for upvotes**, do not use alt accounts, do not buy promotion.
- **Answer every technical question** for the first few hours. "I don't know
  yet, that's a good card" is a fine answer.
- **Do not argue with "just use Rails."** Agree that Rails is the right tool
  for most applications, and say what question this project is exploring.
- If a moderator removes a post, do not repost it. Ask what would be
  acceptable, or move on.

---

## Show HN draft

**Title:** `Show HN: ironrails – Rails' conventions in Rust, on tokio and axum`

**Body (notes only — rewrite this in your own words; see the warning above):**

> I like how fast a Rails application takes shape, and I like the guarantees
> Rust gives you. This is an attempt to have both: Rails' conventions moved
> into the type system and the file layout, instead of into a runtime.
>
> A route registers its controller type, so routing and dispatch cannot drift:
>
> ```rust
> app.routes().resources::<PostsController>("posts");
> ```
>
> That expands to the RESTful route set, four path helpers, `views/posts/`, and
> a controller whose `index` renders `views/posts/index.html.erb` by
> convention. The ORM is `#[derive(Model)]` with chainable queries,
> associations, migrations and callbacks. Views are an ERB subset with
> layouts, partials and form helpers.
>
> The interesting part (for me) is what did not translate. Rails' `send` /
> `method_missing` dynamism has no Rust equivalent, so filters are a list plus
> a `match`, callbacks name an inherent method, and `form_with do |form|` is
> still missing because the template engine cannot pass a block to a helper.
> The doctrine document argues those trade-offs explicitly.
>
> Status: 0.1.0, 418 tests, three storage adapters (memory, JSON file, SQLite),
> a demo blog that runs on all of them. No Postgres, no mail, no jobs, no
> websockets, no benchmark claims. The README's "Not implemented" section is
> accurate.
>
> Repo: https://github.com/bindles/ironrails
> Doctrine: https://github.com/bindles/ironrails/blob/main/DOCTRINE.md
>
> I would especially like critique of the transaction model (snapshot
> transactions that serialise writers) and the view engine's expression
> language. Those are the two places I am least sure the trade-off is right.

---

## r/rust draft

**Title:** `What survives when you port Rails' shape to Rust (0.1.0)`

**Body (rewrite in your own words; this is a discussion post, not a repo link drop):**

> I have been porting Rails' shape to Rust on tokio + axum. Not a line-by-line
> port — the part an application actually feels: `resources` routing,
> controllers with filters, an ActiveRecord-shaped ORM, migrations, ERB-style
> views, sessions, flash and CSRF.
>
> The design constraint is that nothing may depend on code the reader cannot
> see from the call site. `save` does not validate; the controller calls
> `validate()`. Queries execute when awaited. A filter is a `match` arm, not a
> symbol lookup. The route registers the controller type, so the two cannot
> disagree.
>
> ```rust
> app.routes().resources::<PostsController>("posts");
> ```
>
> What is in: resource routing (nested, namespace, scope, member/collection),
> strong parameters, filters, `rescue_from`, derived models, chainable queries,
> associations, eager loading proven with a counting adapter, reversible
> migrations with rollback, an ERB subset, sessions, flash, CSRF, static files
> with ETags, a CLI, and a prover that reports skipped stages as skipped.
>
> What is not: Postgres/MySQL, mail, jobs, websockets, uploads, `form_with`
> blocks, MVCC, hot reload for Rust code, benchmark claims.
>
> 418 tests; the demo blog is an end-to-end test and runs on JSON, memory or
> SQLite. MIT.
>
> The source is not public yet; I will add the repository link in a comment
> once it exists, rather than ask you to judge a 404.
>
> Happy to go into any of the trade-offs — particularly snapshot transactions,
> the explicit-validation choice, and where the template engine should stop.

---

## r/rails draft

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
> - `form_with do |form|`. The template engine has no block-parameter support
>   yet, so it is `form_tag` plus field helpers. This is the next card.
> - `accepts_nested_attributes_for`, dirty tracking, `has_many ... through`
>   conditions, eager loading of `through`, `around_action`.
> - Real transactions. This implementation uses snapshot transactions that
>   serialise writers, not MVCC. It is exact and it does not scale to a large
>   database.
>
> The doctrine document is the interesting artefact: it says what the project
> optimises for and what it refuses to do. I would genuinely like Rails
> people's reaction to it, especially the "port the shape, not the
> archaeology" rule.
>
> Repo: https://github.com/bindles/ironrails
> Doctrine: https://github.com/bindles/ironrails/blob/main/DOCTRINE.md

---

## Lobsters draft

**Title:** `ironrails: Rails' conventions in Rust`

**URL:** https://github.com/bindles/ironrails (once it is public)

**First comment (rewrite in your own words):**

> Author here. The short version: resource routing, controllers, an
> ActiveRecord-shaped ORM, migrations and ERB-style views on axum/tokio, with
> conventions pushed into types and file layout rather than runtime lookup.
> 0.1.0, MIT, 418 tests, three storage adapters.
>
> The two design decisions most worth arguing with:
>
> 1. Transactions are snapshots that serialise writers, built on the adapter
>    trait so every adapter gets them. Exact, and O(database) per transaction.
> 2. `save` does not validate. Validation is a method the controller calls, so
>    a rejected write is a line you can point at.
>
> The README lists what is missing (Postgres, mail, jobs, websockets,
> `form_with` blocks, MVCC) rather than implying it exists.

---

## This Week in Rust submission

> **Project:** ironrails — Rails' conventions in Rust, on tokio and axum
> **Repo:** https://github.com/bindles/ironrails
> **One line:** Resource routing, controllers, an ActiveRecord-shaped ORM,
> migrations and ERB-style views, with the conventions in the type system;
> 418 tests and an honest list of what is not implemented.
> **License:** MIT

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
Yes, and they are more capable than this ORM. The interesting part of
ironrails is not the query builder; it is the integration of routing,
controllers, views and migrations into one shape, with the ORM following the
same conventions.

**"Snapshot transactions are a toy."**
For a large database, they are the wrong tool, and the docs say so. They are
exact for the sizes the JSON adapter is for, they work identically on every
adapter, and they were a deliberate trade to get one tested contract instead
of three divergent `BEGIN` implementations. A real SQL transaction is a task
card.

**"0.1.0 and no Postgres. Why announce it?"**
Because the design is the thing worth critique, and it is easier to critique
now than after six more subsystems depend on it. The limitations are listed
before anyone hits them.

**"The template engine is not ERB."**
Correct. It is an ERB subset: expressions, conditionals, loops, partials,
`content_for`, filters. No arbitrary Ruby, no block helpers (yet). The
subset is documented tag by tag.

---

## Launch checklist

Before the first post:

- [ ] The GitHub repository is public and the README renders.
- [ ] `LICENSE`, `README.md`, `DOCTRINE.md`, `PORTING.md`, `MARKETING.md` are
      on `main`.
- [ ] `github.com/bindles/ironrails` exists (the README and site links
      point at it; until it is created they return 404).
- [ ] The vision site is published and loads at
      https://ironrails-vision-rhkd1q.freebuff.site.
- [ ] `cargo test --workspace` and `cargo run -p rust-anything -- prove .`
      pass on a clean checkout.
- [ ] `cargo run -p blog` works from a fresh clone, including migrations.
- [ ] The "Not implemented" list is current.
- [ ] A pinned issue invites design critique and says how to report a bug.

Day of:

- [ ] Post in one channel, in the morning (US Pacific) on a weekday.
- [ ] Stay in the thread for two hours.
- [ ] Save every substantive objection as an issue or a `PORTING.md` card.
- [ ] Do not cross-post until the first thread has settled.

After:

- [ ] Thank the moderators if they engaged.
- [ ] Write a short "what the launch taught us" note and link the issues it
      produced.
- [ ] Fix the documentation gaps the thread exposed before the next channel.

---

## What success looks like

- Someone reproduces the demo and files a bug with a failing test.
- Someone disagrees with a doctrine principle precisely enough to improve it.
- Someone ports a small real application and reports where the shape hurt.
- A Postgres adapter, `form_with` blocks, or dirty tracking gets a volunteer.

Not: a spike in stars that produces no issues, or a front-page thread that
argues about benchmark numbers the project never claimed.
