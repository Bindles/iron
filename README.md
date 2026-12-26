# iron

iron is a Rails-shaped web framework for Rust on tokio and axum: routes, controllers, an ORM, migrations and ERB views, with live reload in development.

**Live site:** <https://iron-docs-hom6sa-preview.freebuff.site/> — current site "Iron docs" (site id `8daaa0b8-a91e-4414-857c-43d2bee8407e`), serves the newest build on the branch; production <https://iron-docs-hom6sa.freebuff.site/> serves the same build. Read `/build.json` on either host (for example <https://iron-docs-hom6sa-preview.freebuff.site/build.json>) for the current commit. Old host `https://iron.freebuff.site` is stale: it belongs to a site id this account cannot see; do not link it as current.

**Where things stand:** [`ROADMAP.md`](ROADMAP.md) is the source of truth for what iron is now, the finished rounds R11–R21, the next open card (R14) and the doc map. Every finished round updates it and `LOCAL_NOTES.md` in the same turn.

## Try hot reload

Rust stable is the only prerequisite (on Windows, see [Windows](#windows)). From the repository root, run:

```sh
bash examples/hello-hot-reload/run.sh
```

Open <http://127.0.0.1:3000>. Edit `examples/hello-hot-reload/views/home/index.html.erb`, change `Hello from iron` to `Hello from hot reload`, and save. The browser updates the text in place without a full reload.

The example page also shows a CSS style change, a keyed list insert and a form value that survives a full page reload. The exact edits are in [`examples/hello-hot-reload/README.md`](examples/hello-hot-reload/README.md).

## Trace and replay

`iron dev --refresh` keeps a small trace ring of reload events at `/__hotreload/trace`. Replay a saved trace file or a live URL against the browser client state model:

```sh
node scripts/hotreload-trace-replay.mjs crates/hotreload-axum/tests/fixtures/trace-r11-stale-generation.json
```

```text
trace: r11-stale-generation
initial: connecting
1. change gen 1 [r1:g1:change:1]: connecting -> reloading
2. stale-change gen 0 [r1:g0:change:2]: reloading -> reloading
final: reloading
summary: events=2 stages=change,stale-change firstTag=r1:g1:change:1 lastTag=r1:g0:change:2 final=reloading bad=no
```

For a running example, click **Save trace** in the page, or replay the live ring with `node scripts/hotreload-trace-replay.mjs http://127.0.0.1:3000/__hotreload/trace`. See [`HOT_RELOAD.md`](HOT_RELOAD.md#trace-tags-the-trace-ring-and-replay) for the tag format, save flow and limits.

## Windows

The example, `iron dev --refresh`, the native file watcher, trace files and the Chromium gates work on Windows. Run the example from Git Bash (Git for Windows). In PowerShell, run `cargo build -p iron-cli`, then from `examples\hello-hot-reload` run `..\..\target\debug\iron.exe dev --refresh`.

The `windows-hot-reload-tests` job in `.github/workflows/browser-gate.yml` runs the cargo set, the four Bun test files, the Chromium browser gate and the hello example gate on `windows-latest`.

Install Rust stable and either Visual Studio Build Tools with **Desktop development with C++** (MSVC) or the GNU toolchain with WinLibs (see [Quick start](#quick-start)). Playwright is needed only for the browser gates. The first build is slower than on Linux or macOS.

In Git Bash, quote a path with backslashes (`--trace-file 'C:\work\trace.json'`) or use forward slashes. The example gate accepts `--iron target/debug/iron` and finds `iron.exe`. The dev loop stages a hard link of the running `.exe` so a rebuild can replace it; the gates stop the process tree with `taskkill` and wait.

Unix only: the replay snapshot private-file-mode test (`0600`), plus the Linux `/proc/self/maps` and macOS `dyld` unload probes.

<sub>iron is independent of the original Iron framework (2014-2019); the crates.io package is `iron-framework`, the library import is `iron`.</sub>

---

## Contents

- [Docs map](#docs-map)
- [Try hot reload](#try-hot-reload)
- [Trace and replay](#trace-and-replay)
- [Windows](#windows)
- [What this is](#what-this-is)
- [What this is not](#what-this-is-not)
- [Batteries](#batteries)
- [The wager](#the-wager)
- [The promise ledger](#the-promise-ledger)
- [Quick start](#quick-start)
- [A ten-minute tour](#a-ten-minute-tour)
- [Architecture](#architecture)
- [Routing](#routing)
- [Controllers](#controllers)
- [Models and the ORM](#models-and-the-orm)
- [Migrations](#migrations)
- [Transactions](#transactions)
- [Storage adapters](#storage-adapters)
- [Views](#views)
- [Sessions, flash, CSRF](#sessions-flash-csrf)
- [Authentication](#authentication)
- [Pagination](#pagination)
- [Caching](#caching)
- [Host adapters](#host-adapters)
- [Authorization](#authorization)
- [Go port](#go-port)
- [Static files and the server](#static-files-and-the-server)
- [Logging and configuration](#logging-and-configuration)
- [The CLI](#the-cli)
- [Iron Core Studio](#iron-core-studio)
- [Agent and production lifecycle](#agent-and-production-lifecycle)
- [The demo application](#the-demo-application)
- [Testing](#testing)
- [Proving](#proving)
- [Design decisions](#design-decisions)
- [Rails → iron](#rails--iron)
- [The porting doctrine](#the-porting-doctrine)
- [The measured performance model](#the-measured-performance-model)
- [Not implemented](#not-implemented)
- [Roadmap](#roadmap)
- [Contributing](#contributing)
- [License](#license)

---

## Docs map

- [`ROADMAP.md`](ROADMAP.md) — source of truth: what iron is now, finished rounds R11–R21, next open card R14 and the update rule.
- [`README.md`](README.md) — this manual: install, the ten-minute tour, API reference and limits.
- `LOCAL_NOTES.md` — work log for the current branch and its push state.
- [`HOT_RELOAD.md`](HOT_RELOAD.md) — hot reload design, trace ring and replay, browser client, safeguards and limits.
- [`HOT_RELOAD_ADOPTION.md`](HOT_RELOAD_ADOPTION.md) — adopt the generic `hotreload` host in another project.
- [`examples/hello-hot-reload/README.md`](examples/hello-hot-reload/README.md) — the four edits to try in the runnable example.
- [`scripts/README.md`](scripts/README.md) — browser gate, example gate, trace replay, agent scripts and checks.
- [`TESTING.md`](TESTING.md) — deep checks (Miri, Kani, fuzz).
- [`ROADMAP_2.0.md`](ROADMAP_2.0.md), [`KANBAN.md`](KANBAN.md), [`RELEASE.md`](RELEASE.md) — the 2.0 plan, broader card board and completion record.
- [`CHANGELOG.md`](CHANGELOG.md) — dated change log.
- [`site/DEPLOY.md`](site/DEPLOY.md) — build, preview and deploy the static docs site.

---

## What this is

A convention layer for Rust web applications. It gives you:

- **A resource router** that expands `resources::<PostsController>("posts")`
  into the RESTful route set Rails generates, with path helpers, nested
  resources, namespaces, scopes and member/collection routes.
- **Controllers** as ordinary Rust types implementing a `Controller` trait,
  with filters, strong parameters, sessions, flash, CSRF and error rendering
  handled by one pipeline.
- **An ActiveRecord call surface**: `#[derive(Model)]`, chainable queries,
  `ar!(Post.find_by(id: 1))`, named-attribute macros, associations, eager
  loading, callbacks and validations, on
  five adapters behind one `Adapter` contract: memory, JSON file, SQLite,
  PostgreSQL and MySQL.
- **Migrations** with schema building, reversible migrations, rollback and
  status.
- **An ERB subset** with layouts, partials, `content_for`, form helpers and a
  deliberately small expression language.
- **A CLI** that generates an application, models, controllers, scaffolds,
  admins and migrations, removes the files it wrote, and runs the database
  commands.
- **A prover** (`rust-anything`) that reports evidence — parse, type-check,
  lint, test — about a Rust workspace, stage by stage.
- **A byte cache** for fragments, query results and counters, with memory and
  file stores, TTL, async `fetch`, JSON helpers and atomic counters. It is
  framework-neutral: the crate does not depend on iron or axum.

The point is not "Rails, but Rust". The point is that the *shape* of a Rails
application — resources, controllers, models, migrations, templates — is a good
shape, and Rust can hold it with fewer runtime surprises.

## What this is not

- **Not a line-by-line port of Rails.** Rails is roughly twenty years and half
  a million lines across dozens of libraries. This is the convention layer an
  application actually feels, plus the pieces needed to make it real.
- **Not Ruby semantics in Rust.** No open classes, no `method_missing`, no
  `const_missing`, no monkey-patching. Where Rails relies on runtime lookup,
  iron uses a trait, a match or an explicit registration.
- **Not a drop-in replacement.** An existing Rails application does not move
  here unchanged; [Not implemented](#not-implemented) is the list of why.
- **Not the fastest framework.** The suite measures more than twenty hot-path
  workloads, including a bare-axum baseline on the same runtime. Those numbers
  are from one machine, not a ranking, and no "fastest" claim is made.
- **Not finished.** The framework is young, the surface is honest, and the
  missing pieces are written down instead of implied.

Everything here compiles, runs and is exercised by tests. The list of what is
*not* here is at the bottom of this file, and it is accurate.

## Batteries

A battery is one app capability that you can add or remove without editing your
own code: auth, mail, jobs, storage. The rule, the full map and the done test
are in [`BATTERIES.md`](BATTERIES.md). The router, the ORM and the view engine
are core, not batteries.

The short version: one crate, one import path, one generator and one doc page.
If a capability changes the app's architecture, it is not a battery.

## The wager

Rails is productive because it makes decisions and stays out of the way.
Rust is safe because it makes you say what you mean and checks it.

iron bets those are compatible: move the convention into the type system
and the file layout, so the application keeps Rails' shape while the compiler
keeps Rust's promises. The consequences are written down in
[`DOCTRINE.md`](DOCTRINE.md): convention that can be read, explicit over magic,
the type system as the DSL, one obvious way, honest edges, prove-don't-assert,
secure defaults, errors as values, boring infrastructure.

If you want the short version of the design:

| Rails | iron |
|---|---|
| `resources :posts` | `resources::<PostsController>("posts")` |
| `class PostsController < ApplicationController` | `#[iron::controller] impl PostsController` |
| `before_action :set_post` | `fn filters()` + `run_filter("set_post")` |
| `validates :title, presence: true` | `Validation::new().presence("title", &post.title)` |
| `Post.find(params[:id])` | `Post::find(ctx.db(), id).await?` |
| `views/posts/index.html.erb` | `views/posts/index.html.erb` |

The full mapping is [below](#rails--iron).

### Why the bet, in one paragraph

Rails' shape is mostly naming and placement: where a resource's routes go, what
a controller action renders, what a model's table is called. Those decisions do
not need a dynamic runtime; they need a convention that can be read. Rust's
guarantees are compile-time checks, not a faster interpreter. **The wager is
that the first can be held by the second, and that the shape is worth the
dynamism it costs.** It is not a performance bet. What would falsify it is a
real application that needs a second router or ORM, a convention that cannot be
read from the call site, or a safe default that has to be weakened for a
feature.

## The promise ledger

A promise here is a public claim about behaviour the project controls, not a
warranty of production fitness. Each promise has evidence in the code or tests
and a falsifier: the observation that would prove it false. A claim without a
falsifier is marketing.

**Excerpt from the promise ledger.** The canonical ten, with every cost, the
not-promised list and the full falsifiers, are in
[the doctrine](DOCTRINE.md#the-promise-ledger).

| # | Promise | Evidence | Falsifier |
|---|---|---|---|
| P1 | A resource route dispatches to the controller it names. | `resources::<C>` builds `dispatch::<C>` and the controller name from one type. | A resource route that dispatches to another controller. |
| P2 | `save` writes; it does not validate. | `Model::save` calls the adapter; validation is an explicit controller call. | `save` invokes a validation. |
| P3 | A query executes when it is awaited. | The query builder has explicit `all`, `first` and `count` execution points. | Constructing or dropping a query runs SQL. |
| P4 | Action errors become HTTP responses at one dispatch edge. | `dispatch` maps an action's `Err` through `rescue_from` or the error page; actions use `?`. | An action error escapes dispatch as a panic or an unformatted body. |
| P5 | The listed defaults are the safe ones. | CSRF verification, escaped output, bound SQL, `HttpOnly`/`SameSite` cookies and refused static path escapes. | A default in that list is unsafe, or an escape hatch silently disables one. |
| P6 | Storage is behind one `Adapter` contract. | The same operation script runs against memory, the JSON file, SQLite, PostgreSQL and MySQL and compares answers. | Framework code branches on a concrete backend. |

The full ledger has ten promises, each with its cost and falsifier, and a
separate list of what is **not** promised: production readiness, MVCC, durable
file writes, a security audit, 1.0 and performance. See
[the promise ledger](DOCTRINE.md#the-promise-ledger) and
[what is not promised](DOCTRINE.md#what-is-not-promised).

---

## Quick start

### Prerequisites

Rust stable. The workspace pins the channel and the components the commands in
this file use (`clippy`, `rustfmt`) in `rust-toolchain.toml`, so `rustup`
installs the same compiler everywhere.

On Linux and macOS, and on Windows with Visual Studio's C++ tools installed,
that file is the only prerequisite.

On Windows **without** MSVC the GNU host needs the MinGW linker, which `rustup`
does not install:

```sh
winget install BrechtSanders.WinLibs.POSIX.UCRT   # GCC and binutils
rustup default stable-x86_64-pc-windows-gnu
```

and `mingw64\bin` on `PATH`. Without it the crates with C dependencies
(`rusqlite` here) fail to link with `dlltool.exe: program not found`.

### From source

```bash
cargo build --workspace                       # framework, CLI, demo, prover
cargo test  --workspace                       # full gate (see Testing)
cargo run   -p blog                           # http://127.0.0.1:3000
cargo run   -p rust-anything -- prove .       # prove the workspace, stage by stage
```

The demo app is a small blog: post CRUD with validation, nested comments,
flash messages, CSRF-protected forms, a `before_action` filter, ERB partials
and a layout, migrations, and a JSON-file database.

It runs unchanged on SQLite, because storage is behind the `Adapter` trait:

```bash
IRON_DATABASE=sqlite:examples/blog/db/development.sqlite3 cargo run -p blog migrate
IRON_DATABASE=sqlite:examples/blog/db/development.sqlite3 cargo run -p blog
```

### SQL drivers are optional features

The three SQL adapters are default-on Cargo features on the `iron-framework` package:
`sqlite`, `postgres` and `mysql`. A build that uses only the in-memory or
JSON-file adapter can leave all three out:

```toml
[dependencies]
iron = { package = "iron-framework", path = "../iron", default-features = false }
```

`Database::sqlite`, `Database::postgres`, `Database::mysql` and their modules
exist only when the matching feature is on. A build without `sqlite` that is
configured with `IRON_DATABASE=sqlite:...` (or `Config::with_sqlite_database`)
fails at startup with an error naming the feature; it never falls back to a
different adapter. The demo app uses `sqlite` for its end-to-end test.

### Generate an application

From the workspace root, install the CLI once, then generate an application:

```bash
cargo install --path crates/iron-cli   # puts `iron` on PATH
iron new myapp --iron-path ../crates/iron
cd myapp
cargo run                                  # http://127.0.0.1:3000
```

If you would rather not install it, use the CLI from the workspace as
`cargo run -p iron-cli -- <command>` instead of `iron <command>`.
Every `iron …` command below means the installed CLI.

`--iron-path` is written verbatim into the generated `Cargo.toml`, so it is
relative to the directory you run the command from. Omit it and the CLI falls
back to `$IRON_PATH`, then to `../iron`; the command above passes
the workspace path explicitly instead of relying on that default.

Then scaffold a resource:

```bash
iron generate scaffold post title:string body:text published:boolean
iron db:migrate
```

`iron --help` lists every command and field type. Database commands
inside the generated application also have a `cargo run --` form
(`cargo run -- migrate`), which is what the CLI runs for you.

### Commands you will actually type

```bash
cargo run                                  # start the app
cargo run -- migrate                       # apply migrations
cargo run -- rollback 2                    # undo the last two
cargo run -- status                        # every migration, up or down
iron routes                           # what src/routes.rs declares
iron describe --json                  # version, routes, models, tables, auth scopes, files
```

Every `iron` command accepts `--json`. On a failure it prints one JSON object
to stdout (`schemaVersion`, `ok`, `exitCode`, `error: {code, summary, where,
nextActions}`) instead of the `error:` line; human output stays the same
without the flag. Usage errors and unknown commands exit 2; runtime failures
exit 1. `iron trace --json` prints the trace document on success. Long-running
`iron dev` startup output stays on stdout. See [`TRACE.md`](TRACE.md) for the
trace contract.

---

## A ten-minute tour

This section follows a generated scaffold from the database to the browser.

### 1. The layout a generator creates

```text
myapp/
  Cargo.toml
  src/
    main.rs                 the entry point and the database commands
    routes.rs               config/routes.rb
    controllers/
      mod.rs
      home_controller.rs
      posts_controller.rs
    models/
      mod.rs
      post.rs
    migrations/
      mod.rs                the list the migrator runs
      m20261203120000_create_posts.rs
  views/
    layouts/application.html.erb
    home/index.html.erb
    posts/{index,show,new,edit,_form}.html.erb
  public/
  db/development.json       created on first run
```

### 2. The migration

```rust
// src/migrations/m20261203120000_create_posts.rs
use iron::prelude::*;

pub fn up(schema: &mut Schema) {
    schema.create_table("posts", |t| {
        t.timestamps();
        t.string("title", 255);
        t.text("body");
        t.boolean("published");
    });
}

pub fn down(schema: &mut Schema) {
    schema.drop_table("posts");
}
```

The registry in `src/migrations/mod.rs` registers it as a reversible migration,
so `db:rollback` can undo it:

```rust
pub fn all() -> Vec<Migration> {
    vec![Migration::reversible(
        "20261203120000",
        "create_posts",
        m20261203120000_create_posts::up,
        m20261203120000_create_posts::down,
    )]
}
```

### 3. The model

```rust
#[derive(Debug, Clone, Default, Serialize, Deserialize, Model)]
pub struct Post {
    pub id: Option<i64>,
    pub title: String,
    pub body: String,
    pub published: bool,
    pub created_at: String,
    pub updated_at: String,
}
```

`#[derive(Model)]` supplies `COLUMNS`, the primary key accessors and row
serialisation. Conventions supply the rest: `Post` → table `posts`,
`id: Option<i64>` is assigned on insert, `created_at`/`updated_at` are
maintained by `save`. `#[model(table = "people")]` overrides the table name.

### 4. The routes

```rust
pub fn draw(app: &mut Application) {
    app.root::<HomeController>("index");
    app.resources::<PostsController>("posts");
}
```

That is eight route entries — the seven RESTful actions plus the form's
`_method` POST — and four path helpers (`posts`, `new_post`, `post`,
`edit_post`), the same set Rails' `resources` produces.

### 5. A controller

```rust
pub struct PostsController { ctx: Context }

#[iron::controller]
impl PostsController {
    fn filters(&self) -> Vec<Filter> {
        vec![Filter::new("set_post").only(&["show", "edit", "update", "destroy"])]
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        if name == "set_post" {
            let post = Post::find(self.ctx.db(), self.ctx.id()?).await?;
            self.ctx.assign_json("post", &post)?;
        }
        Ok(())
    }

    async fn index(&mut self) -> Result<Response> {
        let posts = Post::query(self.ctx.db()).order_desc("created_at").all().await?;
        self.ctx.assign_json("posts", &posts)?;
        self.ctx.render()
    }

    async fn create(&mut self) -> Result<Response> {
        let params = strong_params!(self.ctx, post: title, body, published);
        let mut post = Post {
            id: None,
            title: params.string("title"),
            body: params.string("body"),
            published: params.bool_field("published"),
            created_at: String::new(),
            updated_at: String::new(),
        };

        let errors = post.validate();
        if !errors.is_empty() {
            self.ctx.assign("errors", errors.to_json());
            self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
            return self.ctx.render_template("posts/new");
        }

        post.save(self.ctx.db()).await?;
        self.ctx.flash_mut().notice("Post was created.");
        Ok(self.ctx.redirect_to("/posts"))
    }
}
```

A filter that returns `Err` halts the action. `Error::not_found` becomes a 404
page, `Error::bad_request` 400, `Error::unauthorized` 401, `Error::forbidden`
403, `Error::conflict` 409, `Error::unprocessable` 422 — actions use `?` freely
and the framework renders the error. A controller that wants to answer an
error itself overrides `rescue_from`.

### 6. The views

```erb
<%# views/posts/index.html.erb %>
<h1>Posts</h1>
<%- link_to "New post", urls.new_post %>

<% if @posts.empty? %>
  <p>Nothing here yet.</p>
<% else %>
  <ul>
    <% @posts.each do |post| %>
      <li>
        <a href="<%= join_path(urls.posts, post.id) %>"><%= post.title %></a>
        · <%= time_ago(post.created_at) %>
      </li>
    <% end %>
  </ul>
<% end %>
```

```erb
<%# views/posts/_form.html.erb %>
<%- form_tag(@form_action, @form_method, "stack") %>
  <%= label("post", "title", "Title") %>
  <%= text_field("post", "title", @post.title) %>
  <%= text_area("post", "body", @post.body) %>
  <%= check_box("post", "published", @post.published) %>
  <%= submit("Save post") %>
<%- form_end() %>
```

HTML is escaped by default (`<%=`), raw output is explicit (`<%-`), and a
missing value is a hard error in output rather than a silent blank. A partial
is `render "form", post: @post`; a layout is `views/layouts/application.html.erb`
with `<%= yield %>`.

### 7. Sessions, flash and CSRF

Forms carry the session's authenticity token automatically; every
state-changing request is verified. A redirect can carry a flash message, and
the layout renders it:

```erb
<% if flash.notice %><p class="flash notice"><%= flash.notice %></p><% end %>
```

Session data stays on the server; the cookie carries an opaque id, is
`HttpOnly`, `SameSite=Lax`, and `Secure` in production.

### 8. The database commands

```bash
iron db:migrate     # apply pending migrations
iron db:rollback 2  # undo the last two (they need a `down`)
iron db:status      # every migration, `up` or `down`
```

---

## Architecture

iron sits where Rails sits, one layer down:

| Layer | Rails | iron |
|---|---|---|
| HTTP + routing engine | Rack + Puma | axum + hyper |
| Async runtime | — (threads) | tokio |
| Conventions | Rails | iron |
| App | `app/` | `src/` + `views/` |

`resources` compiles into real axum routes, so request matching — including
axum's static-beats-dynamic priority, 405s and path parameter extraction — is
axum's implementation, not a reimplementation. iron adds the controller
pipeline around it.

### Request lifecycle

```text
request
  │
  ├─ axum router: method + path match, path parameters extracted
  │
  ├─ body cap (`413`) and a whole-request deadline (`408`)
  │
  ├─ constraints: a failed segment constraint is a 404 before any filter
  │
  ├─ params: query string, form body, JSON body, route defaults, path params
  │   (path wins over query, query over route defaults)
  │
  ├─ Rack::MethodOverride: POST + `_method=patch|put|delete` on a member route
  │
  ├─ session load (cookie → server-side session, idle check)
  │
  ├─ CSRF verification for state-changing methods
  │
  ├─ before filters (minus `skip_before_action`), then around filters
  │
  ├─ action (index/show/new/create/edit/update/destroy, or a custom method)
  │      ├─ render template, stream chunks, redirect, XML/text/JSON, or head
  │      └─ `Err` → rescue_from → framework error page
  │
  ├─ around after hooks, then session commit (flash consumed, cookie written)
  │
  └─ response + request log line
```

In-process, `Application::call(Request)` runs this exact pipeline — same axum
router, same controller, no socket. That is how the demo's integration tests
drive form submissions, flash and redirects.

### Crates

```text
crates/
  iron-foundation/ shared vocabulary: Error, HTTP types, inflect, time
  iron-orm/        Model, query builder, associations, migrations, 5 adapters
  iron-view/       template engine (ERB subset), helpers, forms, assets, i18n
  iron/            the framework
    src/params.rs        nested params (`post[tags][]`), strong parameters
    src/multipart.rs     multipart/form-data parts, file uploads
    src/router.rs        the `resources` DSL → axum routes, path helpers
    src/controller.rs    Controller trait, Context, filters, CSRF, dispatch
    src/application.rs   wiring, in-process `call`, axum router, server
    src/server.rs        axum ↔ iron bridge, static files, compression, ranges
    src/session.rs       server-side sessions + CSRF tokens
    src/flash.rs         messages that survive one redirect
    src/view/            template engine (ERB subset), helper blocks, helpers
      mod.rs             `ViewEngine`: roots, cache and embedded templates
      engine.rs          parser, renderer and the one capture owner
      helpers.rs         formatting/markup helpers, assets and i18n dispatch
      form.rs            `form_with` and the form builder
      assets.rs          fingerprinting, the manifest, `asset_path`
      i18n.rs            translations and per-locale plural rules
    src/orm/             Model, query builder, adapters, migrations
      mod.rs             module docs and the public re-exports
      model.rs           the `Model` trait: save, find, query, destroy
      database.rs        the handle: one adapter, one writer at a time
      associations.rs    `has_many`, `has_one`, `belongs_to`, `through`,
                         conditioned `has_many`, `preload`, `preload_belongs_to`,
                         `preload_has_one`, `preload_through`
      callbacks.rs       Rails' callback order around a write
      dirty.rs           `Tracked<M>`: changes, direct updates, reload
      nested.rs          `accepts_nested_attributes_for`, blank-row rejection
      transaction.rs     native SQLite transactions, snapshot fallback, savepoints
      validation.rs      collected validation failures, with its tests
      adapter.rs         the storage contract, and the JSON row semantics
      memory.rs          in-memory adapter (tests)
      file.rs            JSON-file adapter, atomic rewrites
      sqlite/            SQLite adapter: real SQL, schema from PRAGMA
        sql.rs           quoting, declared types, bound values, clauses
        schema.rs        `PRAGMA table_info`, `CREATE TABLE`, inference
        rows.rs          insert/find/update/select/count/delete/restore
        tests.rs          CRUD, schema round-trips, adapter agreement
      postgres/          PostgreSQL adapter: network SQL, catalogue schema
        sql.rs           quoting, declared types, bound values, clauses
        schema.rs        `information_schema`, CREATE/ALTER TABLE, indexes
        rows.rs          insert/find/update/select/count/delete/restore
      mysql/             MySQL/MariaDB adapter: network SQL, information_schema
        sql.rs           backtick quoting, declared types, bound values, clauses
        schema.rs        catalogue schema, CREATE/ALTER TABLE, indexes
        rows.rs          insert/find/update/select/count/delete/restore
      testing.rs         models, counting adapter and seed data for the tests
      tests.rs           the ORM's own tests, one file per subject
    src/inflect.rs       pluralize/singularize/camelize/underscore
    src/time.rs          RFC 3339 timestamps and strftime, no date crate
  iron-derive/     `#[derive(Model)]` and `#[iron::controller]`
  iron-derive/     `#[derive(Model)]`
  iron-cli/        `new`, `generate`, `routes`, `db:*`, `console`
  iron-admin/      ActiveAdmin-shaped CRUD; the app owns the guard
  iron-mail/       mailers, SMTP delivery and captured test delivery
  iron-jobs/       jobs, queues, retries and the inline test adapter
  iron-cable/      channels over WebSockets and broadcasting
  iron-storage/    uploads, disk/memory services and variants
  iron-pagination/ Kaminari-shaped pages, metadata and accessible navigation
  iron-policy/     Pundit-shaped policies, scopes and 403 denials
  iron-cache/      Rails.cache-style caching: memory and file stores, TTLs
  iron-throttle/   Rate limits over a cache: fixed windows, 429, Retry-After
  iron-admin/      ActiveAdmin-shaped CRUD screens, with no auth in the crate
  rust-anything/        the prover: `prove`, `prove-fn`, `explain`
  abi-fingerprint/      compiler/feature ABI identity for iron's dynamic adapter
  hotreload/             `hotreload-cabi`: stable C ABI, loader, builder, watcher
  hotreload-axum/        Axum fallback service, worker `export!` macro, swappable route table and `LiveReload`
  hotreload-cli/         generic `hotreload` server: build, watch and serve a worker
  iron-auth-core/        neutral auth rules, models, stores and pages
  iron-auth-http/        neutral status, headers, cookies and sanitised body bytes
  iron-auth-passkey/     WebAuthn ceremonies, credential store and factor guards
  iron-auth-axum/        Axum router, tower-sessions bridge and current user
  iron-auth-actix/       Actix scope, actix-session bridge, CurrentUser, bearer extractor
  iron-auth-poem/        Poem route, poem::session bridge, CurrentUser, bearer extractor
  iron-auth-rocket/      Rocket routes, fairing session store, CurrentUser, bearer extractor
examples/
  axum-view/            a plain Axum page rendered by `iron-view`
  blog/                 the demo application and its end-to-end tests
  hot-reload/           host + reloadable Axum guest and a Tower/Hyper guest
```

Dependencies are deliberately few: axum, tokio, serde/serde_json, async-trait,
percent-encoding, uuid, futures-util, and the two codecs (flate2, brotli)
static compression names. The SQL drivers — rusqlite, tokio-postgres and
mysql_async — are default-on optional features, so a memory/file build does not
link them. `iron-cable` adds tokio-tungstenite because
ActionCable is WebSockets; `iron-mail` adds rustls, tokio-rustls and
webpki-roots because STARTTLS and implicit TLS need a TLS stack.
`iron-pagination` and `iron-policy` add no packages of their own: each is a
thin, typed convention over iron's query builder and error type. `iron-cache`
adds async-trait and tokio's `fs`/`sync` features, which the graph already has;
`iron-throttle` adds no new package beyond the cache. There is no date library,
no template parser dependency and no ORM crate.

### Startup

```rust
#[tokio::main]
async fn main() -> Result<()> {
    let config = Config::from_env("blog").with_database("db/development.json");
    let mut app = Application::with_config(config)?;

    routes::draw(&mut app);
    app.add_migrations(migrations::all());

    app.run_default().await           // IRON_DATABASE, PORT, HOST
}
```

`Application::with_config` creates the database handle and the view engine;
`build_router` translates the route table into axum routes; `run` serves until
SIGINT or SIGTERM (Ctrl-C on Windows). The accept loop sets a header-read
timeout, a bounded header buffer, a connection cap and a maximum connection
age with jitter; a slow or excess connection does not stop the listener. In
production, templates are parsed eagerly at boot so a typo fails before the
first request.

### Embedding across generations

`Application::with_config` is the one-shot path. A host that rebuilds
application code in the same process can own the infrastructure once and make a
fresh `Application` for each generation:

```rust
let mut services = AppServices::new(Config::from_env("blog"))?;
services.migrations.extend(host_migrations());

// Once per rebuild, against code compiled into the generation.
let mut app = Application::from_services(services.clone());
routes::draw(&mut app);
app.add_migrations(generation_migrations());
app.migrate().await?;
let router = app.build_router();
```

The database, view engine, session store, configuration and host-owned
migrations survive; routes, controllers and generation migrations are replaced.
`Application::swap_route_table` publishes a new route table into an existing
built router without rebuilding axum, so a route-table generation change keeps
the router and host state.
`Application::services` returns only the host-owned migrations: a migration
registered by a generation holds function pointers into that generation's code,
so it must not outlive it.

This is the in-process library seam for a host that owns iron's infrastructure.
A host that loads a new copy of iron's dynamic library should compare
`ABI_FINGERPRINT` first — it covers the crate version, the enabled SQL drivers
and the compiler that built each copy. A mismatch means the two copies disagree
about layout or behaviour and the worker must not be called. Changing iron's
source or manifest still requires a host restart; the fingerprint is the last
check before a load, not a substitute for rebuilding the host.

### Hot reload across frameworks

The generation boundary is also extracted as `hotreload-cabi` (imported as
[`hotreload`](HOT_RELOAD.md)), a framework-neutral crate with a stable C ABI and
a versioned HTTP envelope. It
does not pass `Router`, `String`, `Vec` or application state across the
dynamic-library edge; a host keeps its listener and runtime while a rebuilt
`cdylib` serves the next generation. `hotreload-axum` supplies the Axum host
service and the worker macro, so iron (which builds on Axum) can use it without
an iron-only adapter. A warm scan of 1,000 files takes 1.2 ms and 10,000 files
take a median 4.95 ms (4.83–5.25 ms across five runs; one earlier run
5.97 ms), because the watcher re-reads only a file whose stamp moved. A
burst of saves becomes one build (twenty saves cost two builds), a 100 MiB
build is copied in 34 ms before loading so an in-place rebuild cannot change a
loaded generation, a worker can export
`hot_reload_warm` and an optional `hot_reload_shutdown` hook, the first request
after a load takes 0.64 ms, and a dev build adds `debuginfo=1` and split debug
info through `--config` so the demo worker is 18.5 MiB instead of 32.2 MiB. A second,
hand-written C implementation passes the same six protocol fixtures as the Rust
guest. A v2 worker streams the response head and body chunks; an SSE route
arrives as it is produced, and a route that returns `101` plus a body stream is
served as binary WebSocket messages. The request body is still complete before
the call:

```rust
// worker
fn app() -> axum::Router {
    let mut app = iron::Application::new("blog");
    routes::draw(&mut app);
    app.build_router()
}
hotreload_axum::export!(app());
```

A route-table generation change can skip the router rebuild.
`hotreload_axum::routes::{RouteTable, swappable}` builds one stable router
around a live table; `guest::route_handlers` registers it and
`guest::swap_route_table` replaces the table, dropping the old one when its
last request ends. On the iron side, `Application::swap_route_table` does the
same for a built router, and the thin dev host now swaps the table on
full-plugin as well as hot-slice activations. Benches at `591f998b`: iron route
table swap 1,302.1 ns/op vs router rebuild 7,217.6 ns/op; `hotreload-axum` swap
118.3 ns/op vs router rebuild 25,521.0 ns/op
(`benchmarks/results/2026-12-25-windows-route-table-swap.txt`,
`benchmarks/results/2026-12-25-windows-hotreload-route-table.txt`). Routes
can also come from `routes.iron` text: `Application::apply_routes_data`
parses and swaps it with no compile, and `iron dev` watches the file. At
`3073d93d` route data apply measured 16,878.5 ns/op and a route data reload
measured 5.5 ms total against 313.9 ms for the full-plugin fallback
(`benchmarks/results/2026-12-26-windows-routes-data-reload.json`).

The host is `hotreload_axum::HotReload`; `hotreload::CargoBuilder` and
`hotreload::Watcher` provide the rebuild loop, and the `hotreload` CLI serves
any worker without a bespoke host. The CLI also injects a live-refresh client
into HTML, so Axum, iron, Laravel-Rust and any other worker get an automatic
browser refresh after a successful swap, a `--markup` template edit, a `--css`
stylesheet edit or a `--refresh` asset change, and a failed build does not
refresh. `--markup` edits patch changed text, attributes and `<template>`
content in the live page in place, so page scripts keep their state; a public
asset change or a changed script, head, shape or guarded inline style reloads
with a reason code. `iron dev --refresh` also swaps styles, patches inline
`<style>` text and scopes notices to the changed view routes. The client uses
a server-sent event stream with a heartbeat and falls back to a status poll when
the stream is silent. A page with a Content-Security-Policy is included: one
that already allows the client, overlay style and host connections is
unchanged, and another gains only hashes for the exact client and overlay style
(never `'unsafe-inline'`) plus narrow paths for the push stream, status poll
and report endpoint. The CLI shows the compiler error in a browser overlay and
keeps the old page serving. `--refresh` watches asset paths and reloads the
page without a rebuild; `--markup` watches template paths and `--css` watches
stylesheet paths, and a path may belong to only one lane. `--open` opens the
page after binding, and `--poll` sets the watcher interval for slow
filesystems. The `hotreload` watcher hashes files in parallel with a fixed
four-lane block mix and 128 KiB read blocks; a full scan-benchmark run measured
7.7x on 2,000 small files and 18.5x on 32 MiB of large files. That bench uses a
new tree, so it re-reads every file; the warm scan is the 1.2/5.0 ms figure. On
`examples/reference` through `iron dev --refresh`, the clean seven-trial run at
`109abf9` measured detect 4.0 ms, rebuild 2.1 ms, swap/warm 1.6 ms and paint
10.0 ms (total 30.3 ms; all four stages and the total inside budget; paint is a
0 ms timer after the first animation frame following the DOM change, after that
frame's renderer paint, with the old two-frame probe as the diagnostic 25.0 ms;
raw detect trials include shared-host outliers at 53 and 67 ms). Trial 1 was a
length-changing controller edit on the controller worker (rebuild 180.3 ms);
trials 2-7 were same-length string literal edits in a direct const initializer
on the guarded literal fast path (rebuild 1.7-2.6 ms, literal patch 0.2-0.4 ms).
General non-literal controller compiles run warm on the persistent worker at
about 130-157 ms (soak unloaded compile median 149.8 ms at `8b7d1d1`, 131.8 ms
at normal priority), down from the roughly 180-210 ms fresh-rustc floor. Pass 16
(`8b7d1d1`) covers every simple controller listed in `src/controllers/mod.rs`
with shared slots, compiles routes on
the persistent route worker, accepts decoded same-length plain, escaped and raw
string literals on the literal path, reports a failed controller compile
without a full-plugin retry while keeping a prestarted replacement worker,
stops idle workers after five minutes, and samples both workers in the soak
(memory delta +3.62 / +2.49 MiB combined in the default run; worker idle stop
and restart passed). Raw controller trials are in
`benchmarks/reload/results/109abf9.json`. A clean route-edit run at `8b7d1d1`
(`benchmarks/reload/routes.mjs`) measured total 147.5 ms (detect 3.0, rebuild
139.1, compile 138.0, swap 1.4, request 4.0) against 545.9 ms for a full plugin
fallback edit; the pass 15 run at `0511ae3` measured 148.0 ms against 531.8 ms.
The ten-phase local soak `benchmarks/reload/soak.mjs` passed at `8b7d1d1`
(default above-normal worker priority): 15 unloaded controller reloads median
157 ms (rebuild 152.0 ms), 15 literal patches median 6 ms, 3,095 concurrent
requests through 15 mixed reloads with 0 bad responses and 14 editions,
failed controller edit 884 ms with no full-plugin retry and 241 ms recovery on
the prestarted worker, route add/remove 161/147 ms, worker idle stop and
restart at 10 s (8.8 s observed) with the page still served; raw results are in
`benchmarks/reload/results/soak-8b7d1d1.json` with the normal-priority
comparison in `benchmarks/reload/results/soak-normal-8b7d1d1.json`. These are
local Windows reference-host runs; the live CI Reload gate passed on
2026-12-20 in run `50629977150` (job `156226328109`, commit `f4d513c`) with 11
gate tests, live medians detect 1.0 / rebuild 1.3 / swap+warm 1.5 / paint
10.0 / total 12.9 ms vs 270 ms, both safety checks and the `reload-live`
artifact, closing A2-08. The method is in
[`benchmarks/reload/README.md`](benchmarks/reload/README.md) and
[`benchmarks/reload/ROUTES.md`](benchmarks/reload/ROUTES.md). A
custom Axum host can use
`hotreload_axum::LiveReload` for the same refresh routes, injection and
build-error overlay without the CLI. The
same byte protocol lets other frameworks implement the required C functions,
plus the optional v2 stream call, from
[`include/hotreload.h`](crates/hotreload/include/hotreload.h) and reuse the
host; the test suite builds and loads a real C worker and a real v2 `cdylib`. See
[`HOT_RELOAD.md`](HOT_RELOAD.md) for the protocol, the Axum quick start, the
ecosystem extraction plan, the iron seam comparison and the limits. Install,
cargo-watch migration and the external-project checklist are in
[`HOT_RELOAD_ADOPTION.md`](HOT_RELOAD_ADOPTION.md).

---

## Routing

`src/routes.rs` is a function that receives the router. Every route registers a
controller type, so routing and dispatch cannot drift apart.

```rust
pub fn draw(app: &mut Application) {
    app.root::<HomeController>("index");
    app.resources::<PostsController>("posts");
}
```

### The `resources` set

| Helper | Method | Path | Action |
|---|---|---|---|
| `posts` | GET | `/posts` | `index` |
| `new_post` | GET | `/posts/new` | `new` |
| — | POST | `/posts` | `create` |
| `post` | GET | `/posts/:id` | `show` |
| `edit_post` | GET | `/posts/:id/edit` | `edit` |
| — | PATCH/PUT | `/posts/:id` | `update` |
| — | DELETE | `/posts/:id` | `destroy` |
| — | POST | `/posts/:id` | `_method` override for forms |
| `cover_post` | GET | `/posts/:id/cover` | `cover` (the demo's member route) |

HTML forms cannot send PATCH, PUT or DELETE, so the POST member route exists
for `_method`; a route whose method is not overridden reaches `update`. A
method and path may only be registered once — a duplicate is rejected with a
message that names the resource, before axum would panic.

### The DSL

The common routes forward from `Application`, so a route file does not start
every line with `.routes()`. Block forms such as `scope`, `namespace` and
`shallow` stay on `app.routes()`, where they receive the router.

```rust
app.resources::<PostsController>("posts");
app.resources_only::<PostsController>("posts", &["index", "show"]);
app.resources_except::<PostsController>("posts", &["destroy"]);
app.nested::<CommentsController>("posts", "comments");
app.member::<PostsController>("posts", "preview", "preview");
app.collection::<PostsController>("posts", "search", "search");
app.get::<PostsController>("/about", "about");
app.get_named::<PostsController>("/health", "health", "health");
app.redirect("/old", "/new");

// Rails: shallow do resources :posts do resources :comments end end
app.routes().shallow(|routes| {
    routes
        .resources::<PostsController>("posts")
        .nested_resources::<CommentsController>("posts", "comments");
});

// Rails: constraints(id: /\d+/) do resources :posts end
app.routes().constrain(&[("id", Constraint::Integer)], |routes| {
    routes.resources::<PostsController>("posts");
});

// Rails: get "preview/:id", defaults: { format: "json" }
app.routes().get_with_defaults::<PostsController>(
    "/preview/:id",
    "preview",
    &[("format", "json")],
);

// Rails: get "files/*path"
app.routes().get::<FilesController>("/files/*path", "show");
```

`only` and `except` reject a name that is not a RESTful action, because a typo
would otherwise produce a route that never matches.

`shallow` keeps collection routes under the parent (`/posts/:post_id/comments`,
`post_comments`) and moves member routes to `/comments/:id` (`comment`,
`edit_comment`), as Rails does. `constrain` checks only the named path
segments, before any filter: `/posts/12` matches `Integer`, `/posts/abc` is a
404 and the controller never runs. The built-ins are `Integer`, `Uuid` and
`Slug`; arbitrary regexes are not supported. A route default is used only when
the request did not supply the key, and a wildcard (`*path`) captures the rest
of the path and must be the last segment. A wildcard helper needs the tail.

### Routes as data

A route table can also come from a text file, `routes.iron` at the
application root. Register each controller type once, then load the text:

```rust
app.register_controller::<HomeController>();
app.apply_routes_data("root HomeController index\nget /about HomeController index\n")?;
```

One command per line: `root <Controller> <action>`,
`get|post|put|patch|delete|head|options <path> <Controller> <action> [as <helper>]`,
`resources <name> <Controller>` and `redirect <from> <to>`. Blank lines and
`#` comments are ignored. A controller is named by its route name (`home`) or
its Rust type name (`HomeController`). The table is built and validated
before it replaces the live one: a bad line, unknown controller, duplicate
route or conflicting pattern returns an error and the old routes keep
serving. Under `iron dev`, a `routes.iron` edit loads through the thin host
without compiling `routes.rs`; the reference app uses this file.

### Namespaces and scopes

```rust
app.routes().namespace("admin", |routes| {
    routes.resources::<PostsController>("posts");
});

app.routes().scope("/api", |routes| {
    routes.resources::<CommentsController>("comments");
});
```

A namespace prefixes the path, the helper names and the controller name:
`/admin/posts`, `admin_post`, `new_admin_post`, and views under
`views/admin/posts/`. The handler is keyed by `admin/posts`, so the same
controller type can be mounted in two namespaces with different view trees. A
scope prefixes only the path.

### Path helpers

The route table knows every helper it registered:

```rust
table.path("posts")?;                         // "/posts"
table.path_for("post", 7)?;                   // "/posts/7"
table.path_with("post_comments", &[("post_id", "4")])?;  // "/posts/4/comments"
```

Controllers expose the helpers that can be resolved with the current request's
params as `urls`, so a template writes `<%= urls.posts %>` or
`<%= join_path(urls.posts, post.id) %>`.

`iron routes` prints the routes it can see in `src/routes.rs`; the running
app's `routes_listing()` prints the compiled table.

---

## Controllers

A controller is a type implementing `Controller`. The `#[iron::controller]`
attribute writes that implementation from the methods you would write anyway;
the trait supplies one method per RESTful action, each defaulting to a 404, so
a controller implements what it serves.

```rust
pub struct PostsController { ctx: Context }

#[iron::controller]
impl PostsController {
    ...
}
```

`Context` is the request's world:

| Area | API |
|---|---|
| Params | `params`, `params.dig`, `id()`, `require`, `permit` |
| Database | `db()` |
| Assigns | `assign`, `assign_json` |
| Render | `render()`, `render_template(name)`, `render_template_with_status(name, status)`, `render_template_with_content_type(name, status, content_type)`, `render_json(value)`, `head(status)` |
| Redirect | `redirect_to`, `redirect_to_see_other`, `redirect_back` |
| Status / headers | `set_status`, `render_template_with_content_type` (the response builders cover the rest) |
| Session | `session`, `session_mut`, `session_mut().regenerate()`, `session_mut().destroy()` |
| Flash | `flash`, `flash_mut` |
| CSRF | `csrf_token()` |
| Views | `set_layout`, `without_layout`, `view_assigns` |

`render()` renders `views/<controller>/<action>.html.erb` inside the layout;
`render_template("posts/new")` renders explicitly (a failed create re-renders
the form with a 422). `render_template_with_status` and
`render_template_with_content_type` let an action choose the status and
content type.
`head(Status::NO_CONTENT)` answers with no body.

### Filters

```rust
fn filters(&self) -> Vec<Filter> {
    vec![
        Filter::new("set_post").only(&["show", "edit", "update", "destroy"]),
        Filter::new("require_login").except(&["index", "show"]),
    ]
}

async fn run_filter(&mut self, name: &str) -> Result<()> {
    match name {
        "set_post" => {
            let post = Post::find(self.ctx.db(), self.ctx.id()?).await?;
            self.ctx.assign_json("post", &post)?;
            Ok(())
        }
        "require_login" => {
            if self.ctx.session().get("user_id").is_none() {
                return Err(Error::unauthorized("Please sign in"));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
```

A filter that returns `Err` halts the action and renders the error.

`skip_before_action` removes a named before filter for chosen actions, even
when the default `filters()` lists it:

```rust
fn skipped_filters(&self) -> Vec<FilterSkip> {
    vec![FilterSkip::new("require_login").only(&["index"])]
}
```

An around filter wraps the action. Because the action needs `&mut self`, the
shape is two hooks rather than a `Next` value: `around_filter(name)` runs
before the action and may answer without yielding (`AroundDecision::Respond`),
and `after_around_filter(name, result)` runs after it, including after an
error, and can replace the result. Around filters nest outermost-first. The
action runs exactly once; a before hook that answers early skips the action
and its own after hook, while outer after hooks still run.

### Errors and `rescue_from`

Actions use `?`. The dispatcher converts an error into a response:

| Error | Status |
|---|---|
| `Error::bad_request` | 400 |
| `Error::unauthorized` | 401 |
| `Error::forbidden` | 403 |
| `Error::not_found` | 404 |
| `Error::conflict` | 409 |
| `Error::request_timeout` | 408 |
| `Error::payload_too_large` | 413 |
| `Error::unprocessable` | 422 |
| anything else | 500 |

In development, error pages carry the message; in production they carry the
status only. A controller can answer an error itself:

```rust
fn rescue_from(&mut self, error: &Error) -> Option<Response> {
    if error.status() == Status::NOT_FOUND {
        self.ctx.assign("message", json!("That post is gone."));
        return self
            .ctx
            .render_template_with_content_type("errors/not_found", Status::NOT_FOUND, "text/html; charset=utf-8")
            .ok();
    }
    None
}
```

`rescue_from` is consulted before the framework's error page, for action
errors and CSRF failures alike.

### Formats and streaming

`ctx.format()` negotiates `Html`, `Json`, `Xml` or `Text` from the `Accept`
header (and the request content type); HTML still wins when the client accepts
it. `ctx.respond_to(|format| ...)` branches once on the negotiated format, the
Rust-shaped `respond_to` block. `render_json`, `render_xml` and `render_text`
set the matching content type, and an error gets the negotiated error body.

A body can be buffered or streamed. `Response::stream` takes a
`futures_util::Stream` of byte chunks and the server sends it with
`Body::from_stream`, without collecting it first; `ctx.stream(chunks)` is the
action-shaped helper. A buffered `Response` keeps its `body: Vec<u8>` and its
old equality; a clone of a streamed response shares the one stream, which can
only be consumed once. Buffered and streamed responses are not equal.

A request body is buffered by default. A route registered inside
`stream_bodies` does not read it; the action takes a `RequestBodyStream` and
pulls chunks with `next_chunk().await`:

```rust
app.routes().stream_bodies(|routes| {
    routes.post::<UploadsController>("/uploads", "create");
});

// in the action
let mut body = self
    .ctx
    .take_body_stream()
    .ok_or_else(|| Error::bad_request("this route buffers its body"))?;
while let Some(chunk) = body.next_chunk().await {
    let bytes = chunk?;
    // write, hash or forward `bytes`
}
```

The route's body cap is enforced as chunks arrive: the chunk that would cross
it becomes a 413. Query and path params still parse, but a form, JSON or
multipart body is not parsed into `Params`; read those from the stream if the
action needs them. For a state-changing streaming route, send the CSRF token
in the `X-CSRF-Token` header, because the form field is not read. The
hot-reload request body is still complete, but a v2 worker can stream the
response body. A standard Axum `WebSocketUpgrade` handler is not bridged; the
supported WebSocket contract is `101` plus a body stream, server to client.

### Live updates, API errors and CORS

Three opt-in pieces cover the modern browser and API edges. They add no
dependency and are off until an action or the application uses them.

**Server-sent events.** `ctx.sse` takes a stream of `SseEvent` values and
returns a `text/event-stream` response. A browser reads it with `EventSource`;
the server sends each event as it is produced. An event can carry a name, an
id, a retry hint, multi-line data or JSON, and a comment heartbeat:

```rust
async fn updates(&mut self) -> Result<Response> {
    Ok(self.ctx.sse(futures_util::stream::iter(vec![
        SseEvent::data("post 7 changed").event("post").id("7"),
        SseEvent::json(&json!({"post": 7})).unwrap(),
        SseEvent::comment("keep-alive"),
    ])))
}
```

The response sets `cache-control: no-cache` and `x-accel-buffering: no`. The
stream ends when the client disconnects and the response is dropped. `event`
and `id` replace line breaks with spaces, so an untrusted value cannot add a
protocol field; multi-line `data` is written as one `data:` line per line.

**Problem details.** `Problem` writes RFC 9457's `application/problem+json`
shape. The status is both the response status and the `status` member, and an
extension member can carry field errors or a retry time:

```rust
Problem::new(Status::UNPROCESSABLE_ENTITY, "Validation failed")
    .detail("The title cannot be blank.")
    .extension("errors", json!({"title": ["cannot be blank"]}))
    .response()
```

`ctx.render_problem(&problem)` is the action-shaped helper. The five standard
members cannot be replaced by an extension. `Problem::from_status` uses the
canonical reason for the title.

**CORS.** CORS is off by default. Turn it on with exact origins; the policy is
checked at startup and covers controller routes, mounted routers and the
static-file fallback:

```rust
app.cors(
    Cors::new()
        .allow_origin("https://app.example.com")
        .allow_methods([Method::Get, Method::Post])
        .allow_headers(["content-type", "authorization"])
        .max_age(std::time::Duration::from_secs(600)),
)?;
```

Preflight requests are answered before the router. A normal response gets
`access-control-allow-origin` and `vary: origin`, so a cache cannot serve one
origin's answer to another. `allow_any_origin` is for public, unauthenticated
data; `allow_credentials` is refused with it because that pair would let any
site read a signed-in user's response.

### Strong parameters

```rust
let params = strong_params!(self.ctx, post: title, body, published);
let title = params.string("title");
let published = params.bool_field("published");
```

`Params` nests `post[title]`, `post[tags][]` and JSON bodies; a missing root is
a 400. `strong_params!` requires the object and keeps only the named keys, so a
field the form does not own cannot be mass-assigned; it reads like Rails'
`params.require(:post).permit(:title, :body, :published)`, without repeating
the strings. A nested collection has its own filter:
`nested_params!(params, comments_attributes: id, body)` keeps only those keys in
each row — Rails' `permit(comments_attributes: [:id, :body])` — drops a row
that is not an object, and returns the rows in numeric index order, ready for
`save_with_nested`. `Params::permit`, `Params::nested_rows` and
`Params::permit_nested` remain available for dynamic field lists. A posted
`created_at` or a future column cannot be written.

A form with a file input submits `multipart/form-data`, not a url-encoded
body. Its text parts reach `Params` by the same names, and its uploads are
read as bytes rather than strings:

```rust
let form = self.ctx.multipart()?;
if let Some(cover) = form.file("post[cover]") {
    let blob = Blob::new(
        cover.filename().unwrap_or("upload"),
        cover.content_type().unwrap_or("application/octet-stream"),
        cover.data(),
    );
}
```

An upload never appears in `Params`, so a file cannot stand in for a value the
controller stores. `MultipartForm` parses the boundary (quoted or not), quoted
parameter values and each part's own `Content-Type`; a body with no boundary,
a part with no `Content-Disposition`, an unterminated part or more than 1024
parts is a 400. `filename=""` — a file input left alone — reads as no file, so
a blank upload is `None` rather than a zero-byte attachment. Two limits are
stated rather than guessed at: a part's data ends at the first
`\r\n--boundary`, so the client must choose a boundary absent from its payload
(as a browser does), and `filename*=` (RFC 5987) is not decoded.

---

## Models and the ORM

### Defining a model

```rust
#[derive(Debug, Clone, Default, Serialize, Deserialize, Model)]
pub struct Post {
    pub id: Option<i64>,
    pub title: String,
    pub body: String,
    pub published: bool,
    pub created_at: String,
    pub updated_at: String,
}
```

- `Post` → table `posts`; irregular plurals come from the inflector
  (`Person` → `people`).
- `id: Option<i64>` is the primary key, assigned on insert.
- `created_at`/`updated_at`, when present as `String`, are maintained by
  `save`; `created_at` is preserved on update.
- `#[model(table = "articles")]` overrides the table.
- Every other field is a column; `serde` moves rows in and out.

### Reading and writing

```rust
let post = Post::find(db, 7).await?;           // 404 when missing
let post = Post::find_optional(db, 7).await?;  // None when missing
let posts = Post::all(db).await?;
let count = Post::count(db).await?;
let exists = Post::exists(db, 7).await?;

post.title = "Edited".into();
post.save(db).await?;                          // update, timestamps maintained
post.destroy(db).await?;                       // true if a row was deleted
```

`save` inserts when `id` is `None` and updates otherwise. It does **not**
validate: validation is the model's own method, called by the controller, so
nothing hidden can reject a write.

### Rails-style calls

Rust has no Ruby keyword arguments, so `Post.find_by(id: 1)` is not a valid
Rust expression. The `ar!` macro accepts that literal shape and expands it to
the typed call:

```rust
use iron::prelude::*;

let post = ar!(Post.find_by(id: 1)).await?;
let post = ar!(Post.find(7)).await?;
let posts = ar!(Post.where(published: true))?
    .order_desc("created_at")
    .all()
    .await?;
let post = ar!(Post.create(title: "Hello", published: true)).await?;
ar!(post.update(title: "Edited")).await?;
ar!(post.destroy).await?;
```

Outside `ar!`, the same calls use Rust macro syntax:

```rust
let post = find_by!(Post, id: 1).await?;
let posts = where_!(Post, published: true)?.all().await?;
let post = create!(Post, title: "Hello", published: true).await?;
update!(post, title: "Edited").await?;
destroy!(post).await?;
```

A controller action already runs with its application database in scope, so a
`find_by!` needs no `ctx.db()`. A console, job or test can call
`active_record::connect(db)` once, or run inside
`active_record::with_database(db, async { ... }).await`.

The trailing `!` on `find_by!`, `create!`, `save!` and the others is Rust's
macro marker, not Rails' bang. `find_by!` returns `Option` like Rails'
`find_by`; use `find!` for the 404-raising `find`. `create!`, `update!` and
`save!` still do not validate or open a transaction; call the model's own
`validate` method and wrap a transaction when the application needs that.
These rules are the existing ORM rules, now reachable through shorter calls.
The named attributes are application code, not request input; `strong_params!`
remains the filter for a user-supplied hash, including `id`, timestamps and
foreign keys.

Associations can be declared on the model and then called with the ambient
database:

```rust
#[derive(Debug, Clone, Serialize, Deserialize, Model)]
#[model(has_many = "comments:Comment:post_id")]
#[model(belongs_to = "author:Author:author_id")]
struct Post {
    id: Option<i64>,
    author_id: Option<i64>,
    title: String,
}

let comments = ar!(post.comments).await?;  // the generated comments() method
let author = ar!(post.author).await?;      // Option<Author>
```

The three declaration forms are `has_many`, `has_one` and `belongs_to`, each
written as `"name:TargetType:foreign_key"`. A `belongs_to` foreign key is a
field on the model and must be `Option<i64>`; the other two name a child
column. The generated methods use the active database, so they work in a
controller action without extra arguments.

This is a call surface, not a byte-for-byte Ruby port. Association access is a
method call (`post.comments()`, or inside `ar!`), not a field, because a Rust
field cannot start an async query. STI, polymorphic associations, counter
caches and generated dynamic finders are not implemented.
The literal `Post.find_by(id: 1)` text is valid only inside `ar!`; the plain
Rust spelling is `find_by!(Post, id: 1)`.

### Queries

```rust
let drafts = Post::query(db)
    .where_eq("published", false)
    .where_like("title", "%rust%")
    .where_gt("views", 10)
    .order_desc("created_at")
    .page(1, 20)
    .all()
    .await?;
```

| Group | Methods |
|---|---|
| Conditions | `where_eq`, `where_not`, `where_gt`, `where_gte`, `where_lt`, `where_lte`, `where_like`, `where_in`, `where_not_in`, `where_null`, `where_not_null` |
| Composition | `or(other_query)`, `joins::<Other>(left, right)`, `distinct()`, `merge(other)` |
| Chain surgery | `unscope(column)`, `unscope_where()`, `except_where()`, `unscope_order()`, `unscope_limit()`, `unscope_offset()` |
| Order | `order`, `order_asc`, `order_desc`, `reorder`, `reorder_asc`, `reorder_desc` |
| Window | `limit`, `offset`, `page(page, per_page)` |
| Fetch | `all`, `first`, `last`, `one`, `sole`, `find_sole_by`, `any`, `none`, `count`, `exists`, `count_and_all`, `find_by`, `find_or_create_by`, `create_or_find_by`, `find_or_initialize_by`, `find_each(batch, f)`, `in_batches(batch, f)` |
| Projection | `pluck`, `pluck_many(columns)` |
| Aggregates | `sum`, `average`, `minimum`, `maximum`, `group_by(column)` + `counts` (with `having`) |
| Bulk | `insert_all(rows)`, `upsert_all(rows)`, `update_all`, `delete_all` |

Queries execute when you await them; there is no lazy query object with a
hidden lifetime. On SQLite the aggregates are `SUM`, `AVG`, `MIN` and `MAX` in
the statement, and `pluck`/`pluck_many` select only the named columns; the
memory and file adapters read the rows and compute there. Both paths answer the
same. `minimum` and `maximum` order any stored value; `sum` and `average` need a
number.

`sole()` is Rails 7.1's exactly-one rule: no row is a 404, two rows are a 409,
and the query stops after two. `any()`/`none()` answer the collection question
without counting every match. `distinct()` makes `count()` count distinct rows
and makes `pluck`/`pluck_many` return each value or tuple once.
`create_or_find_by` inserts first and reads only on a conflict, which needs a
unique index; `find_or_initialize_by` returns the built row without saving it.
`in_batches` hands over a `Vec` per batch instead of one row at a time.

`insert_all` and `upsert_all` are multi-row statements on SQLite and one
insert per row on the memory and file adapters. The SQLite chunks run inside
one savepoint, so a failure in a later chunk leaves no earlier chunk behind.
Every row in a call must name the same columns. `upsert_all` needs an `id` in
every row, because that is its conflict target. Neither runs callbacks or
timestamps, which is what makes a bulk write cheap; `update_all` and
`delete_all` have the same rule. A filtered builder is refused, because a
bulk write has no rows to filter. The `conformance/orm` benchmark and
`scripts/orm-score.mjs` measure these paths against ActiveRecord 8.1; the
result is in `ORM_SCORECARD.md`.

`or` ORs another query's conditions with this one's. `joins::<Other>(left,
right)` keeps rows that have a matching row in another table without
duplicating them: it is an EXISTS-style predicate, not a row multiplier.
`group_by("published").counts()` returns a map from value to count, and
`having(op, n)` filters groups; `all`, `count` and the aggregates ignore the
grouping. `find_or_create_by(column, value, build)` is a find and then an
insert, so two callers can both miss and both insert; a unique index (below)
is what makes the column unique. When the table has a declared schema, its
lookup value is coerced to the column's type, so `"10"` finds the number 10.
`or` needs both sides to carry the same joins.

`find_each(batch, f)` walks a filtered query in id order, one batch at a time,
and calls `f` for every row; `in_batches` passes the batch itself. The query's
own order, limit and offset are ignored, as they are in Rails; the cursor is
the last id, so a later page does not skip or repeat a row. `update_all` keeps
its signature and writes one SQL statement when the query has no limit or
offset; with paging it updates the selected rows one by one. `update_all`
refuses a joined query.

### Associations

```rust
let comments = db.has_many::<Comment>("post_id", post_id).await?;
let published = db.has_many_where_eq::<Comment>("post_id", post_id, "published", true).await?;
let author = db.has_one::<Author>("post_id", post_id).await?;
let parent = db.belongs_to::<Post>(comment.post_id).await?;
let tags = db.has_many_through::<Tagging, Tag>("post_id", post_id, "tag_id").await?;
let tags = db.has_and_belongs_to_many::<Tag>("posts_tags", "post_id", post_id, "tag_id").await?;
let count = db.has_many_count::<Comment>("post_id", post_id).await?;
let deleted = db.has_many_dependent::<Comment>("post_id", post_id).await?;  // dependent: :destroy
```

`preload` is Rails' `includes` for `has_many`:

```rust
let comments = db.preload::<Comment>("post_id", &post_ids).await?;  // one query
```

A test wraps the adapter in a counting adapter and proves two queries for any
number of parents, so the N+1 is gone rather than moved.

`preload_belongs_to` is `includes` for `belongs_to`:

```rust
let posts = db.preload_belongs_to::<Post>(&post_ids).await?;  // one query
```

The map is keyed by parent id: every id that names a row gets an entry, and a
stale foreign key is left out, which is the `nil` Rails' `belongs_to` returns.

`preload_has_one` is `includes` for `has_one`:

```rust
let authors = db.preload_has_one::<Author>("post_id", &post_ids).await?;  // one query
```

The map is keyed by parent id, and a parent with no child is absent. When two
rows share a foreign key, the first by `id` wins, as `has_one` reads it. No
parents means no query and an empty map.

A conditioned association is explicit at the call site, because iron has no
association proxy: `has_many_where` and `has_many_where_eq` are Rails'
`has_many :comments, -> { where(...) }`, and `preload_through_where` is the
same scope when eagerly loading a `through` association. `preload_through` is
`includes` for a `through` association: all join rows, then all targets, two
queries for any number of parents, grouped into a complete `BTreeMap`,
deduplicated and ordered by target id. `preload_nested` adds one more level
for a plain `has_many` (Rails' `includes(comments: :replies)`): two queries,
each child paired with its own grandchildren.

```rust
let rust_tags = db
    .preload_through_where::<Tagging, Tag>(
        "post_id",
        &post_ids,
        "tag_id",
        &[Where::new("name", WhereOp::Eq, json!("rust"))],
    )
    .await?;
let nested = db
    .preload_nested::<Comment, Reply>("post_id", &post_ids, "comment_id")
    .await?;
```

What is **not** here: an association proxy that could be chained
(`post.comments.published`), or includes deeper than two levels. `has_one`
reads the first child by id — it does not enforce uniqueness.

### Callbacks

The eight write hooks run around a write in Rails' order:

| Around | Order |
|---|---|
| insert | `before_save`, `before_create`, write, `after_create`, `after_save` |
| update | `before_save`, `before_update`, write, `after_update`, `after_save` |
| destroy | `before_destroy`, delete, `after_destroy` |

A derived model declares them by naming an inherent method:

```rust
#[derive(Debug, Clone, Serialize, Deserialize, Model)]
#[model(before_save = "trim_title")]
struct Post { … }

impl Post {
    fn trim_title(&mut self) -> iron::Result<()> {
        self.title = self.title.trim().to_string();
        Ok(())
    }
}
```

A hand-written `Model` impl overrides the trait method directly. A `before_*`
error stops the write (`throw(:abort)`); an `after_*` error returns with the
write applied unless the save runs inside a transaction. Hooks are synchronous
and get no database handle, so a callback that writes another record is done
after `save` returns — there is no `around_*`.

`after_find` and `after_initialize` run after every row is loaded, in that
order. A derived model names each with `#[model(after_find = "method",
after_initialize = "other")]`; `from_row_loaded` and the SQLite typed path call
both, and `find`, `all`, queries and association loads use those paths.
`from_row` stays a pure codec, so a direct write and a new
`find_or_initialize_by` record do not run the load hooks.

A new record runs `after_initialize` once, when it is first saved: `save`
calls `Model::initialize_new` before `before_save`, so a literal plus `create`
or `save` is the Rails `new` shape:

```rust
let post = Post { id: None, title: "Hello".into(), initialized: false }
    .create(&db)
    .await?;
assert!(post.initialized);   // after_initialize only; no row was loaded
```

A literal that is never saved does not run it, and `after_find` does not run
for a new record. `Model::initialize_new` runs it on an unsaved record when
you need it before the save; the save then runs it again.

### Dirty tracking and direct updates

Rails records a dirty attribute when its setter runs. A Rust field has no
setter to intercept, so iron's shape is explicit: `Tracked<M>` keeps the row
the model was loaded from (or last saved to) and diffs the model against it.

```rust
let mut post: Tracked<Post> = Tracked::load(&db, 7).await?;
post.model_mut().title = "Edited".to_string();

assert_eq!(post.changed()?, vec!["title".to_string()]);
let changes = post.changes()?;
assert_eq!(changes.get("title").unwrap().old, json!("Hello"));
assert_eq!(changes.get("title").unwrap().new, json!("Edited"));

post.save(&db).await?;
assert!(!post.is_changed()?);
assert!(post.saved_changes().contains("title"));
```

`changed?` is `is_changed()`; `changed` is `changed()`; `changes` and
`saved_changes` have Rails' old/new shape for columns changed through
`Tracked`. A new `Tracked` treats its current values as clean, so an insert
reports the timestamps it added, not the initial fields or the adapter-assigned
id (Rails reports those too; that difference is deliberate). `update_columns`
writes only the named columns, with no callbacks and no timestamp, so local changes to other
columns stay local; unlike Rails, the written columns are also recorded in
`saved_changes`, so a direct write stays observable. `reload` takes an
explicit policy:
`Reload::DiscardChanges` is Rails' reload, and `Reload::KeepChanges`
refreshes unchanged columns while keeping local values for changed ones.
`saved_changes` survives later local edits until the next write.
`attribute_was(column)` is Rails' `attribute_was`: the baseline value when the
column changed, or the current one when it did not. `restore_attributes()`
puts every field back to the baseline and clears the local changes.

A bare model has two direct-write methods with the same no-callback rule:
`Model::touch` writes only `updated_at`, and `Model::update_columns` writes only
the named columns after checking that each is one of `COLUMNS`. Both leave
local edits to other fields local.

What is not here: dirty tracking on a bare model — the baseline is
`Tracked`'s. `save` still writes the whole row; dirty tracking records what
changed, it does not make `save` partial.

### Optimistic locking

A model with a `lock_version: i64` column turns on Rails' optimistic locking.
`save` sends the guard in the same `UPDATE`:

```rust
#[derive(Debug, Clone, Serialize, Deserialize, Model)]
struct Post { id: Option<i64>, title: String, lock_version: i64 }

let mut first = Post { id: None, title: "Hello".into(), lock_version: 0 }
    .create(&db)
    .await?;
let mut second = Post::find(&db, first.id.unwrap()).await?;

first.title = "First".into();
first.save(&db).await?;             // lock_version is now 1
second.title = "Second".into();
let stale = second.save(&db).await; // Err: starts with "stale object"
assert!(stale.is_err());
```

`save` sets `lock_version = old + 1` and matches `id` and the old version.
Zero matching rows means another write moved the version, or the row is gone,
and the call returns an error that starts with `stale object`. SQL adapters run
the check and the write as one statement; the memory and file adapters run it
under the database write lock. `update_columns` and `touch` do not check or
bump the version, as in Rails. A new row keeps the value you set, usually `0`.

### Nested attributes

Rails' `accepts_nested_attributes_for :comments` is an explicit trait impl,
and the save is an explicit call, so `Model::save` still writes no children:

```rust
impl NestedAttributes for Post {
    type Child = Comment;
    fn foreign_key() -> &'static str {
        "post_id"
    }
}

let count = db
    .save_with_nested(
        &mut post,
        vec![json!({ "body": "one" }), json!({ "body": "two" })],
    )
    .await?;
```

The parent is saved first, blank rows are rejected with Rails' `:all_blank`
rule, each remaining row is merged into an existing child (by `id`) or a new
one, the foreign key is set, and everything is one transaction: a bad row
rolls the parent and earlier children back, and the Rust parent value is
restored too. An id that names another parent's child is a 404, not a
re-parented row. `_destroy` is ignored because there is no `allow_destroy`
declaration, exactly as Rails ignores it without one.

The child type must be `Default`, because a posted row may name only the
fields the form shows: a new child starts from `Comment::default()` before the
posted attributes are written over it, as Rails' `Comment.new(attributes)`
does. `validate_child` is the hook that applies the child's own rules to the
nested path; a failure is a 422 that rolls the parent and earlier children
back. There is no association proxy to read back, no deeper nesting and no
automatic `comments_attributes` extraction: `Params::nested_rows` supplies the
rows the caller passes.

### Validations

```rust
pub fn validate(&self) -> Validation {
    Validation::new()
        .presence("title", &self.title)
        .length_in("title", &self.title, 3, 140)
        .presence("body", &self.body)
        .inclusion("status", &self.status, &["draft", "published"])
        .numeric("views", &self.views.to_string())
        .greater_than_or_equal_to("views", &self.views.to_string(), 0.0)
}
```

`Validation` collects `presence`, `absence`, `acceptance`,
`length_min`/`length_max`/`length_in`, `numeric` (and `only_integer`,
`greater_than`, `greater_than_or_equal_to`, `less_than`,
`less_than_or_equal_to`), `inclusion`, `exclusion`, `format` (a predicate, not
a regex) and `confirmation`. The `Validation` it returns is
`to_json()`-able for a form and carries Rails' message wording where the
project has adopted it.

Validation is explicit: the controller calls it and decides what to do. `save`
never validates behind your back.

---

## Migrations

```rust
pub fn up(schema: &mut Schema) {
    schema.create_table("posts", |t| {
        t.timestamps();
        t.string("title", 140);
        t.text("body");
        t.boolean("published");
        t.references("author");
    });
}

pub fn down(schema: &mut Schema) {
    schema.drop_table("posts");
}
```

`Schema` supports `create_table`, `drop_table`, `add_column`, `remove_column`,
`rename_column`, `change_column`, `change_column_with_limit`, `add_index`,
`add_unique_index`, `add_named_index`, `remove_index` and `remove_named_index`.
`remove_index` drops the index `add_index` created, by the same generated name,
and a missing index is an error that names it. `remove_column`, `rename_column` and
`change_column` rebuild the table (schema + rows) through the `Adapter`
contract, because the contract has no `ALTER` for them; the cost is O(rows),
it is documented, and declared indexes are put back after the rebuild — one
on a renamed column is rewritten to the new name, and one on a removed column
is dropped with it. Every adapter records an index and enforces `unique`;
SQLite also creates a real SQL index. Adding a unique index over rows that
already contain a duplicate fails on every adapter, as it does in SQL, and a
unique index is the supported way to make `find_or_create_by` safe, though the
racing caller of a concurrent insert gets an error rather than the row.
`change_column` converts existing values to the new type, and fails before
dropping anything when a value cannot convert.

`TableBuilder` has `string(name, len)`, `text`, `integer`, `bigint`, `float`,
`boolean`, `timestamp`, `json`, `required_string`, `references` and
`timestamps`; column types and string lengths are enforced on write by every
adapter.

`Migrator` runs the list in version order, records applied versions in the
`_iron_migrations` table and exposes `run`, `migrate`, `rollback`,
`history`, `applied_versions`, `is_applied` and `count_where`. A migration
is a sequence, not a transaction: a failure in a later operation leaves the
earlier ones applied and the version unrecorded, so keep each migration to
one change or make it safe to retry. A migration
registered with `Migration::reversible(version, name, up, down)` can be rolled
back; one registered with `Migration::new` cannot, and rollback says so before
undoing anything.

`db.schema_dump()` returns every table's schema and indexes as JSON.
`db.restore_schema(&dump)` creates the tables and missing indexes without
dropping data, so a dump can seed a new database or be checked into a test
fixture. It is idempotent; it is not a migration history.

```bash
iron db:migrate
iron db:rollback 2
iron db:status
```

---

## Transactions

```rust
let result = db
    .transaction(|db| async move {
        post.save(&db).await?;
        comment.save(&db).await?;
        charge_card().await?          // a plain `Err` rolls both writes back
    })
    .await?;
```

SQLite runs the database's own `BEGIN IMMEDIATE` and `COMMIT`, and a nested
transaction is a `SAVEPOINT` (released on commit, rolled back to and released
on error). That makes a transaction one round trip instead of a copy. A SQL
adapter opts in through `Adapter::supports_transactions`; the memory and file
adapters keep the snapshot path.

The **snapshot transaction** copies the database before the closure runs and
restores that copy if the closure returns an error, rebuilding tables from
their schemas so a migration inside is undone too. It is built entirely on the
`Adapter` trait, so it works on every adapter, including ones written later,
and it restores ids exactly, so a rollback cannot leave a foreign key pointing
at a row that no longer exists.

The cost is stated plainly: a snapshot transaction copies the database, and
writers through this handle are serialised (a `Model::save` or a migration
outside a transaction takes the same lock). A reader through a snapshot path is
never blocked but sees committed data only — a reader that runs during a
rollback can see the database mid-restore, which is not MVCC. On SQLite the
shared connection serialises reads while the transaction is open.

Nesting is supported: on SQLite a nested transaction is a savepoint; on the
snapshot path it takes its own snapshot, restores only that snapshot when it
fails, and leaves the outer transaction running. A panic inside the closure
rolls back and then resumes unwinding, because a panic is a bug and must stay
visible without leaving half a write applied.

If the future is dropped before it finishes — a request deadline, a `select!`
— a drop guard rolls the transaction back. When the connection is busy, the
adapter marks it for recovery and the next operation rolls back first, so one
timed-out request cannot poison the shared SQLite connection.

---

## Storage adapters

| Adapter | Backing | Use |
|---|---|---|
| `Database::memory()` | `BTreeMap`s | tests, and getting started |
| `Database::file(path)` | one JSON document | development; atomic temp file + rename |
| `Database::sqlite(path)` | SQLite | real SQL; WAL when supported |
| `Database::postgres(url)` | PostgreSQL | real SQL over the network; live contract test |
| `Database::mysql(url)` | MySQL or MariaDB | real SQL over the network; live contract test |

Nothing above the trait knows which one is in use: `Model`, the query builder,
migrations, tokens and the adapter's own tests are shared. The same operation
script runs on the in-memory, JSON-file, SQLite, PostgreSQL and MySQL adapters
and asserts they answer identically: each network adapter is compared with the
local three, and one end-to-end test runs the whole blog on SQLite.

That equality has limits, named in `sqlite/mod.rs`'s module docs: a comparison
is SQL's comparison, so `views = '1'` is true against an integer column on
SQLite and false in memory (column affinity against JSON types); `LIKE` does
agree, because the adapter registers its own `like_matches` as an SQL function
so a pattern folds all of Unicode like every other adapter (which costs the
`LIKE` index); and SQLite enforces `NOT NULL` where the memory and JSON-file
adapters accept a missing value, so a swap can turn a passing suite into a
failing one — stricter, not wrong.

MySQL's limits are different, and stated in `mysql/mod.rs` too: `LIKE` folds
through `utf8mb4_unicode_ci`, an `int` column is 32-bit, a comparison coerces
to the column's declared type, one connection serves the adapter behind a
mutex, and the driver is compiled without TLS.

The SQLite adapter binds every value as a parameter and quotes identifiers, so
a title of `'; DROP TABLE posts; --` is stored as a title; it reads schemas back
from `PRAGMA table_info`, so `t.string "title", 140` is created as
`VARCHAR(140)` and the limit comes back with it; and it does its blocking
`rusqlite` work on tokio's blocking pool instead of a reactor thread for file
databases. The in-memory test adapter runs its short statements inline, because
moving them to another thread costs more than the statement.

`SqliteAdapter::select_raw(sql, params)` is the raw escape hatch: it binds
every parameter, returns rows keyed by column name, and refuses a statement
with no result columns. The SQL text is the caller's responsibility, and this
path exists only on SQLite; the memory and file adapters have no raw statement
path.

WAL is requested when the connection opens, but the pragma's result is not
checked: if SQLite refuses it, the adapter continues in its default journal
mode. The five-second busy timeout is best-effort too: if SQLite refuses it,
the adapter continues with the default timeout. Those are edges, not durability
guarantees.

PostgreSQL is the first network adapter: `Database::postgres(url)` connects
through `tokio-postgres`, reads its schema from `information_schema`, and binds
every value as a `$n` parameter. Its contract test is ignored by default
because it needs a live server; point `IRON_POSTGRES_URL` at a disposable
database and run `cargo test -p iron-framework --test postgres -- --ignored` to compare
the operations on memory, JSON file, SQLite and PostgreSQL line for line. The
adapter negotiates no TLS (`NoTls`); terminate TLS in front of the server when
the network is not trusted.

MySQL is the second: `Database::mysql(url)` connects through `mysql_async`,
reads its schema from `information_schema`, quotes identifiers with backticks
and binds every value as a `?` parameter. It is tested against MariaDB 11.4 the
same way — `IRON_MYSQL_URL=mysql://root@127.0.0.1:3306/iron_test cargo test -p
iron-framework --test mysql -- --ignored` compares memory, the JSON file, SQLite and
MySQL. MariaDB stores `JSON` as checked `LONGTEXT`; the adapter detects that
and parses it back. Ordering uses MySQL's default null placement (first
ascending, last descending), which agrees with the local adapters. The module
docs state those limits and the remaining divergences next to the code.

---

## Views

Templates live under `views/` and are named by controller and action:

```text
views/layouts/application.html.erb
views/posts/index.html.erb
views/posts/show.html.erb
views/posts/_form.html.erb      <- partial
```

A controller action renders `posts/index` by convention. In production,
templates are parsed once and cached (and eagerly at boot when configured); in
development they are re-read per request, so edits appear without a restart.

### Syntax

| Tag | Meaning |
|---|---|
| `<%= expr %>` | evaluate, HTML-escape, print |
| `<%- expr %>` | evaluate, print raw |
| `<%# … %>` | comment |
| `<% if %> / <% elsif %> / <% else %> / <% unless %> / <% end %>` | conditionals |
| `<% @posts.each do \|post\| %>` or `<% each post in @posts do %>` | loops |
| `<%= render "form", post: @post %>` | partials with locals |
| `<% content_for :head do %> … <% end %>` | capture a block for the layout |
| `<%= yield %>` | layout body |
| `<%= yield :head %>` | a captured block, raw |

`yield` is always raw: a layout must not escape the page it wraps.

Expressions support dotted paths (`@post.title`), collection methods
(`.len`, `.first`, `.empty?`), filters (`| upcase`, `| truncate: 60`), helper
calls, comparisons and `&&`/`||`/`!` in conditions. A missing value is `nil`
inside a condition (so `<% if flash.notice %>` works on the first request) but
a **hard error** in output, so typos surface instead of silently rendering
blank text.

### Helpers

Formatting: `pluralize`, `truncate`, `upcase`, `downcase`, `capitalize`,
`titleize`, `humanize`, `slugify`, `escape`, `default`, `number_with_delimiter`,
`number_to_currency`, `number_to_percentage`, `number_with_precision`,
`join_path`, `time_ago`, `date`, `year`, `tag`.

Markup: `link_to`, `button_to`, `content_tag`, `image_tag`, `simple_format`,
`dom_id`, `form_tag`/`form_end` and field helpers `text_field`, `text_area`,
`hidden_field`, `label`, `check_box`, `select`, `submit`.

`content_tag` accepts only the semantic tags a page uses; `script`, `style`
and an unknown name are refused. `simple_format` escapes its input before it
splits paragraphs, so no HTML in the text reaches the page. `dom_id("BlogPost",
7)` is `blog_post_7`, and a missing id is an error.

A helper that returns markup must be printed raw — `<%- button_to(...) %>` or
`<%- text_field(...) %>` — because `<%= %>` escapes what it prints.

`form_tag` emits the CSRF token and, for a non-GET method, the hidden
`_method`. It refuses a method it does not understand rather than tunnelling a
typo into `update`. `check_box` deliberately does not emit Rails' hidden `"0"`
companion: this framework's params read a repeated scalar key as a list, so the
pair would not mean "unchecked".

### Helper blocks, `form_with` and nested forms

The engine passes a block to a helper (the parser, the renderer and the one
capture owner are separate), so the form builder has Rails' `do |form|` shape:

```erb
<%- form_with_resource("posts", @post, "", "stack") do |form| %>
  <%- form.label("title", "Title") %>
  <%- form.text_field("title", @post.title, "A clear headline") %>
  <%- form.select("status", @status_options) %>
  <%- form.file_field("cover", "image/*") %>
  <%- form.rich_text_area("body") %>
  <%- fields_for(form, "comments_attributes", 0) do |comment| %>
    <%- comment.text_field("author") %>
  <% end %>
  <%- form.submit("Save post", "button") %>
<% end %>
```

`form_with(model, url[, method][, class][, options])` infers `patch` when the
model has an id and `post` otherwise, emits the CSRF field and the `_method`
override, and names fields `post[title]` with ids `post_title`.
`form_with_resource("posts", @post, ...)` is the same builder when the caller
names the model's class — the collection segment — instead of the URL: it
derives `/posts` or `/posts/7` and the method from the id. Rust has no runtime
class, so that name is the one thing Rails infers and iron is told.

The builder adds `select` (options prepared by the controller as a JSON array,
as the blockless helper takes them), `file_field` (which makes the form
`multipart/form-data`, because the builder sees the field it wrote),
`rich_text_area` (a textarea marked `data-rich-text` for a client editor,
since no editor ships), `number_field`, `email_field`, `password_field`,
`date_field` and `radio_button`, and `fields_for`, which writes
`post[comments_attributes][0][body]` — the names `Params` nests and
`accepts_nested_attributes_for` reads. `fields_for` is a top-level helper, not
`form.fields_for`, because the engine's block syntax has no receiver. The fifth
argument is an options object (`@form_options`) with `remote`, which writes
`data-remote="true"` for a client library; without one the browser submits the
form the ordinary way. A block helper is a seam (`form::call_block`); an
unknown block helper is a template error that names the template. The blog's
post and comment forms are the end-to-end proof, and a nested comment posted
with a post round-trips through `Params` into `save_with_nested`.

`number_field` takes an optional step (default `1`) and a value; `email_field`
and `password_field` read the model, and a password value is never written back
into the HTML. `date_field` cuts an RFC 3339 timestamp to `YYYY-MM-DD` and
checks the calendar, so `2026-02-30` is a template error. `radio_button` needs
the value it stands for and is checked when the model has it.

### Embedded templates

A crate can ship templates with `include_str!` and let an application override
any of them on disk:

```rust
const ADMIN: &[(&str, &str)] = &[
    ("admin/index", include_str!("../templates/admin/index.html.erb")),
    ("layouts/admin", include_str!("../templates/layouts/admin.html.erb")),
];

let engine = ViewEngine::new("views", true).with_embedded(ADMIN);
```

Disk is read first, then the embedded set; `template_path` returns `None` for
an embedded template because there is no file to name. `exists`, `preload` and
the cache account for both sources, and a missing template error names the disk
root and the embedded set.

### Assets

`assets::fingerprint(public, "app/assets")` copies sources to
`public/assets/<stem>-<fnv>.ext`, writes `public/assets/manifest.json`, and
works for nested files too. `asset_path(name)` reads the manifest and returns
the fingerprinted `/assets/...` path, falling back to `/<name>` in development
when no manifest entry exists; traversal and absolute names are refused.
`javascript_include_tag` and `stylesheet_include_tag` emit escaped tags. FNV
is a cache fingerprint, not a security token. `compile` expands `//= require`
and `*= require` directives and writes the expanded bytes unchanged; it does
not minify. Boot-time compile and `assets:clobber` are part of the same
pipeline, and minification belongs to the application's build tool.

### i18n

`Translations` loads flat JSON locale trees and `PluralRule` selects the form
from the count for English, French, Russian, Arabic, Japanese, Polish, Czech,
Ukrainian and Chinese; an unsupported locale falls back to English.
`t("posts.count", 3, {...})` interpolates `%{count}`/named variables and uses
the render's configured locale (`ViewEngine::with_i18n`, `with_locale`); a
per-call locale is the fourth argument and a fallback the fifth
(`t("posts.title", 0, @vars, "fr", "Posts")`). A missing key is a visible
`translation missing` marker inside a template while `translate` returns an
error. Locale files are JSON, not YAML — the tree is the same, and a YAML file
converts with
`ruby -ryaml -rjson -e 'puts JSON.pretty_generate(YAML.load_file(ARGV[0]))'`;
parsing YAML would be a dependency for a format the tree does not need.
`scope:` is not implemented, and a `default` is one string rather than a chain
of keys.

---

## Sessions, flash, CSRF

The cookie carries an opaque random session id; data stays on the server, so a
client cannot forge session contents. The cookie is `HttpOnly`,
`SameSite=Lax` by default (`SessionStore::same_site` picks `Strict` or `None`,
and `None` forces `Secure`), and `Secure` in production. A stored session that
has been idle longer than `max_age` (14 days by default) is not resumed.

Every state-changing request must carry the session's authenticity token,
either as `authenticity_token` in the body or as an `X-CSRF-Token` header for
JSON clients. HTML forms get it from `form_tag`, `button_to` and
`ctx.csrf_token()`. `Config::without_csrf()` turns verification off for tests
and says so.

Flash messages are stored with the session and consumed by the next request, so
a message survives exactly one redirect. `flash.now` shows a message in the
current request without carrying it on:

```rust
self.ctx.flash_mut().notice("Saved.");          // next request
self.ctx.flash_mut().now("notice", "Saved.");   // this request only
```

`_method=patch|put|delete` in a form body is honoured on the member route that
exists for it, so HTML forms can reach `update` and `destroy`
(`Rack::MethodOverride`, in Rust). An override the dispatcher does not
recognise is not silently treated as another method.

---

## Authentication

Rails without Devise is a pile of authentication code with no shared shape.
iron ships `iron::auth` as part of the framework: registration, Argon2id
passwords, server-side sessions, password recovery, confirmation, lockout,
remember-me, tracking, passwordless magic links, account editing and TOTP with
recovery codes. It is one `install_auth` call, and the same router mounts in an
axum service. The core rules, the neutral HTTP seam and the Axum adapter are extracted crates;
iron's module is the core-backed adapter over iron's database and session
store. Optional Google, GitHub and Microsoft OAuth sign-in is behind the
non-default `oauth` feature, so the simple build pays nothing for it.

**Build status, December 25, 2026.** The core rules, the typed
`Principal`/`Decision` API, the neutral `iron-auth-http` seam, the Axum adapter
and the full Actix, Poem and Rocket browser-route adapters are in the tree.
`iron-auth-axum` owns the `tower-sessions` bridge and `current_user`;
`iron-auth-actix` owns `scope(auth)`, the `actix-session` bridge,
`CurrentUser`, `current_user` and the native bearer extractor and challenge
response; `iron-auth-poem` owns `route(auth)`, the `poem::session` bridge,
`CurrentUser`, `current_user` and its bearer extractor and challenge response;
`iron-auth-rocket` owns `routes(auth)`, the `Fairing`/`RocketSessions` bridge,
`CurrentUser`, `current_user` and its bearer guard and challenge response.
`iron-auth-sqlx` owns the SQLite, PostgreSQL and MySQL stores, their SQL
migrations and schema parity checks. `examples/auth-actix`, `examples/auth-poem`
and `examples/auth-rocket` are the runnable demos. `iron-auth-http` owns status,
headers, cookies, security headers and body bytes. API tokens now carry optional
scopes
and can rotate with an explicit overlap. `iron-auth-passkey` adds WebAuthn
registration and authentication ceremonies, wired into the main auth router
behind the non-default `passkey` feature and `AuthConfig::passkey`
(account-known enrollment, sign-in and step-up; no built-in browser script and
no username-less sign-in). The reference app (`examples/reference`) enables
passkeys on the `user` scope, and `scripts/passkey-ceremony.mjs` drives a
Playwright 1.55.0 Chromium CDP virtual authenticator through enroll, sign-out
and passkey sign-in. That ceremony passed locally on 2026-12-20 and in live CI
(Passkey ceremony run `50629977190`, job `156226327986`, commit `f4d513c`;
again run `50632354672`, job `156233818302`, commit `ef7e5fc`).
[`AUTH.md`](AUTH.md) documents the passkey routes and ceremony. The SeaORM and
Diesel stores are still open. Read
[the product map](AUTH_MULTI_FRAMEWORK.md),
[the kickoff story](AUTH_MULTI_FRAMEWORK_BLOG.md) and
[the build log](AUTH_BUILD_LOG.md).

```rust
let mut app = Application::new("blog");
let config = AuthConfig {
    base_url: "https://blog.example".to_string(), // where mail links point
    ..AuthConfig::default()
};
app.install_auth(config)?;   // adds five migrations and /auth routes
app.migrate().await?;
```

Use `install_auth_with_mailer` when recovery, confirmation or magic links need
to deliver mail. `MemoryMailer` is available for tests and local development;
`iron_mail::AuthMailer` reuses the application's SMTP transport in production:

```rust
use std::sync::Arc;
let mailer = Arc::new(MemoryMailer::new());
app.install_auth_with_mailer(AuthConfig::default(), mailer.clone())?;
```

Controllers get `ctx.current_user()` and `ctx.auth()`; a filter can reject an
unauthenticated request in the usual iron pipeline. The routes serve HTML forms
and JSON from the same paths, so a browser and a mobile client use one auth
implementation. Every state-changing form POST is CSRF-protected, one-time
tokens are hashed and single-use, and a password reset revokes older sessions
and remember cookies. The `/auth/account` page changes an email or password,
manages the Google link, and turns on TOTP with recovery codes; the second
factor gates password, magic-link and Google sign-in alike. A remember cookie
never skips it: a remembered browser must sign in again and pass the challenge.

The hot paths are measured, not guessed. `cargo bench -p iron-auth-core --bench
auth` signs in real accounts, then samples `current_user` and API-token auth.
On this Linux workspace, seven interleaved rounds put the median session check
at 0.61 µs p50 and API-token auth at 1.35 µs p50. Sign-in is about 17 ms because
Argon2id is deliberate. A request with no remember cookie and no `current_user`
call now performs no auth read at all, and repeated `current_user` calls in one
request reuse the first result. A successful API request writes `last_used_at` at most once a minute,
and does not count recovery codes when TOTP is off.

### How the flow works

1. **Register.** The email is normalized, the password is hashed with Argon2id,
   and the account row is written through the application's database adapter.
2. **Sign in.** A valid password rotates the session id and CSRF token, then
   writes the server-side session. A TOTP account stops at a five-minute
   challenge instead; no authenticated session exists until the code succeeds.
3. **Stay signed in.** The browser holds only an opaque session id. A separate
   remember cookie stores a hashed token that can be revoked. It is one factor
   only, never a TOTP bypass.
4. **Recover.** Recovery, confirmation, unlock and magic links are random,
   expiring, single-use and stored as SHA-256 digests. Using one deletes it.
5. **Add a second factor.** TOTP enrollment is inert until a code confirms it.
   Each recovery code is its own `totp_recovery` token row, spent by one atomic
   delete.

### Try it

```bash
cargo run -p auth-demo
# open http://127.0.0.1:3000/auth
```

The demo is a real iron application with the auth router and migrations. It
uses memory, so a restart clears the accounts. [`AUTH_DEMO.md`](AUTH_DEMO.md)
has the five-minute script and the limits.

`AUTH.md` is the full manual: route table, configuration defaults, JSON shapes,
the Devise mapping and the security model. [`AUTH_PORTS.md`](AUTH_PORTS.md)
compares this implementation with the Go package, including the different
data models and the recovery-code atomicity rule. Nothing else needs to be
installed: the `auth` feature is on by default. For the optional Google flow,
`AUTH_GOOGLE_SETUP.md` includes the exact free console steps and a brief you can
hand to a free coding agent.

---

## Pagination

Rails' index pages get pagination from Kaminari or `will_paginate`.
`iron-pagination` brings the same shape without a global configuration: a
`Page` is the request, a `Paginator` is the answer, and the renderer writes
accessible HTML with stable classes.

```rust
use iron_pagination::{Page, Paginator};

async fn index(&mut self) -> Result<Response> {
    let page = Page::from_params(&self.ctx.params); // ?page=2&per=10
    let posts = Paginator::load(
        Post::query(self.ctx.db()).order_desc("created_at"),
        page,
    )
    .await?;

    self.ctx.assign_json("posts", posts.items())?; // a slice is Serialize
    self.ctx.assign(
        "pagination",
        json!(posts.render(|page| format!("/posts?page={page}"))),
    );
    self.ctx.render()
}
```

The page is normalized, never trusted: page 0 becomes page 1, a missing or
non-numeric size becomes 25, and a query-string size above 100 is capped
before it reaches the ORM. `Page::new` is the trusted constructor for a
deliberately larger internal page. `total`, `total_pages`, `previous_page`, `next_page`, `is_first` and
`is_last` are available when a template wants its own markup, and
`page_items` returns the same first/current/last window with gaps. The default
renderer returns an empty string for zero or one page and for a page past the
end, so a normal index does not grow a one-link pager.

Pagination is offset-based because that is what the ORM supports and what Rails
applications use. A deep page is still an `OFFSET`; keyset pagination is a
different query shape, not a hidden mode. Loading counts first and fetches
second, so a concurrent insert can make the total and rows disagree by one for
that request.

---

## Caching

Rails' `Rails.cache` gets a small, framework-neutral equivalent in
`iron-cache`: one asynchronous `Store` seam, a `Cache` handle, a memory store
and a file store. The cache is a value you pass around, not a global
configuration.

```rust
use std::time::Duration;
use iron_cache::{Cache, MemoryStore};

let cache = Cache::new(MemoryStore::new())
    .with_prefix("blog")
    .with_ttl(Duration::from_secs(30));
let html = cache
    .fetch("posts:index", || async { Ok(b"<h1>Posts</h1>".to_vec()) })
    .await?;
```

`read`, `write`, `write_with_ttl`, `delete`, `clear` and `increment` are the
call surface. `fetch` returns a hit or computes and stores a miss; `put` and
`get` add a serde JSON layer. `MemoryStore` is process-local and `FileStore`
survives a restart on one host. An expired entry is a miss. `clear` removes
every prefix; `fetch` does not hold a lock across the computation.

The crate depends on `async-trait`, serde, serde_json and tokio's `fs` and
`sync` features; tokio is already in the workspace. It does not ship a Redis or NATS adapter:
implement `Store` for a broker when the application needs one. Counters are
atomic inside one store; the file store does not lock across hosts.
[`CACHE.md`](CACHE.md) has the store table, the JSON and counter examples, and
every limit.

---

## Host adapters

Twelve host surfaces now sit on the framework-neutral cores. Each one has an
end-to-end test through a real `Application` request, and each one names its
limit instead of implying a capability it does not have.

The shared host stores live in `HostServices`, carried by `AppServices`,
`Application` and `AppState`. Audit is a separate `AppServices.audit` field,
and health is the `Application` health registry. A host builds one
`AppServices`, hands it to
`Application::from_services`, and keeps the same flags, tenants, deliveries,
uploads, documents, redirects and state records after a hot reload. Nothing is
global.

```rust
use iron::prelude::*;

let mut app = Application::new("blog");
app.flags().write().unwrap().insert(
    iron::flags::Flag::new("beta")
        .unwrap()
        .with_enabled(true)
        .with_percentage(100)
        .unwrap(),
);
app.get::<PostsController>("/posts", "index");
```

The full manual, including the failure cases and the test names, is
[`HOSTS.md`](HOSTS.md). The story behind the batch is
[`HOSTS_BLOG.md`](HOSTS_BLOG.md). `UPGRADING.md` records the `AppState` fields.
The list is not finished: the Axum and Laravel hosts, durable stores, object
storage, a search service, webhook delivery and automatic guard middleware
remain. `LISTX.md` names each one.

---

## Authorization

Devise authenticates; Pundit authorizes. `iron-policy` keeps that split: a
policy is an ordinary type holding the actor, `Action` is one of Rails' seven
RESTful actions (or a typed custom action), and a refusal is a `403` through
iron's ordinary error path.

```rust
use iron_policy::{authorize, Action, Policy};

struct PostPolicy {
    user_id: i64,
}

impl Policy for PostPolicy {
    type Resource = Post;

    fn authorize(&self, action: Action, post: &Post) -> bool {
        match action {
            Action::Index | Action::Show => true,
            Action::New | Action::Create => self.user_id != 0,
            Action::Edit | Action::Update | Action::Destroy => {
                post.author_id == self.user_id
            }
            Action::Custom(_) => false,
        }
    }
}

let policy = PostPolicy { user_id: current_user.id };
let post = Post::find(self.ctx.db(), self.ctx.id()?).await?;
authorize(&policy, Action::Update, &post)?; // 403 when false
```

`Policy::scope` is Pundit's second half: it filters a `Vec` of records. Its
default is an empty vector, so forgetting a scope fails closed rather than
showing every row. It is deliberately not a query relation — iron's query
builder is typed, not a dynamic relation — so a large collection should add
its visibility conditions to the query and use the policy for the per-record
decision. Do not paginate first and then scope the loaded page: the total was
counted before the scope, so both the total and the page size would be wrong.
Apply the visibility conditions to the query, then pass that query to
`Paginator::load`. `Denied::action` lets a caller branch on a refusal instead
of losing the action in a string; `?` converts it to `Error::forbidden`, so
controllers keep their normal error rendering.

---

## Admin

`crates/iron-admin` is an ActiveAdmin-shaped CRUD layer. One `AdminResource`
impl describes one model; the controller gives it an index with search, sort
and pagination, a show page, a form with the model's `Validate` errors, and
create/update/delete. The HTML and stylesheet are built in, so an admin needs
no view files.

The crate has no authentication and no policy on purpose. Mount it behind the
application's own guard; `Context::current_user()` from `iron::auth` is the
usual check, and `iron-policy` supplies per-record decisions. The demo blog
installs auth, gates `/admin/posts` on `IRON_ADMIN_EMAIL` (default
`admin@example.com`), and exercises the admin on memory, JSON and SQLite in
`examples/blog/tests/admin.rs`.

## Go port

The same Devise-shaped core auth surface ships for Go's `net/http` as a standalone
module, [`github.com/Bindles/ironauth`](https://github.com/Bindles/ironauth),
with its own [documentation site](https://ironauth.freebuff.site/). One
command adds it to another project:

```bash
go get github.com/Bindles/ironauth/auth@v0.2.2
```

It has Argon2id passwords, server-side sessions, CSRF, recovery, confirmation,
lockout, throttling, remember-me, magic links, account editing, TOTP with
recovery codes, and SMTP or queued mail; Google one-click is optional and off
by default. A `Store`/`Mailer` seam replaces the ORM, so it drops into a normal
`http.Handler` stack. The module has 39 tests and no framework dependency.

The [`go/`](go/) directory in this repository is the original v0.1.0 core, kept
for the porting record and existing users. It has no TOTP, API tokens or
account editing; those are in the canonical module above. It now carries its
own benchmarks: a session check is 571–589 ns (438–461 ns under parallel load)
on the same reference machine. The in-repo copy also carries the Go
conformance runner and fixture (shared kit: 100/100 on both hosts, 99/99 core,
fixture spec v11), the reusable `go/host` HTTP and trace layer, `go/trace`, the
shared storage adapter, in-repo scoped auth (`GO-AUTH-01`) and a measured A2-19
reload spike comparing restart with readiness-gated handoff. GO-04, GO-05 and
GO-06 (Go HTTP/trace host parity) shipped in-repo on 2026-12-20; GO-RELOAD-01
stays open. The spike is evidence only and adds no hot-reload implementation; see
[`GO_RELOAD_SPIKE.md`](GO_RELOAD_SPIKE.md). The canonical `Bindles/ironauth`
module is still the parity target: GSC-00..GSC-30, a `go/v1.0.0` tag and Go
passkey parity remain open (`GO-PARITY.md`); the browser passkey ceremony in
this tree covers the Rust reference app only.

The two versions share a behaviour contract, not a database or source code:

| | Rust `iron::auth` | Go `ironauth` |
|---|---|---|
| Lives in | The `iron` crate, on by default | A standalone module |
| Storage | `Database` with five adapters, plus migrations | `Store` interface; SQL schema is application code |
| Host | iron controllers, or axum with iron's database and session store | `net/http` with `a.Handler()` |
| Standalone use | Router-only: `auth.router()` mounts in axum, but `Auth` needs iron's `Database` and `SessionStore` | Yes: a module with no framework, ORM or Rust toolchain |
| Recovery codes | One `auth_tokens` row each, atomic delete | User-row digests plus optional `TOTPRecoveryConsumer` |
| Tests | 45 auth tests with `oauth` | 39 tests |

They do not share a schema. Moving an application between them is a data
migration, not a configuration change. The full comparison is
[`AUTH_PORTS.md`](AUTH_PORTS.md).

- [Manual](https://ironauth.freebuff.site/docs/readme) — every route, field and rule.
- [Tutorial](https://ironauth.freebuff.site/docs/tutorial) — a working app in 15 minutes.
- [Guides](https://ironauth.freebuff.site/docs/guides) — SQL store, mailer, proxies, sessions and testing.
- [How it was made](https://ironauth.freebuff.site/docs/porting) — the mapping from the Rust implementation.
- [Rust vs Go](AUTH_PORTS.md) — the same contract, the different seams and data models.
- [Auth blog](AUTH_BLOG.md) — why there are two ports and what the port taught the original.
- [Rust port](https://ironauth.freebuff.site/docs/rust) — where `iron::auth` lives.

---

## Static files and the server

Anything in `public/` is served as-is, with the content type inferred from the
extension and `Cache-Control: public, max-age=3600`. Every static file answer
carries a strong `ETag` and a `Last-Modified` date, so `If-None-Match` or
`If-Modified-Since` gets `304 Not Modified` with no body — the validator is a
fingerprint of the bytes for caching, not a security token — and `HEAD` answers
like `GET` with the body dropped. A path that escapes `public/` is refused.

The first request for a path canonicalises, reads and hashes the file. The
candidate, canonical target, bytes and ETag are cached for 500 ms; after that
the cache canonicalises the candidate again, checks it against the public root,
and compares modification time and length. A changed file is visible within
half a second, and a candidate replaced by a symlink outside `public/` is
refused. The cache is capped at 64 files and 16 MiB, and files larger than 2
MiB are not cached.

The same answer is compressed when the client accepts `br` or `gzip` (q-values
and `*` are honoured, `br` wins a tie) and the body is at least 256 bytes; the
response carries `content-encoding` and `vary: accept-encoding`, and the strong
ETag remains the validator of the uncompressed bytes. A single
`Range: bytes=…` (start-end, start- or -suffix) is sliced from the
uncompressed file and answered with `206` and `content-range`; two or more
satisfiable ranges get a `multipart/byteranges` body; an unsatisfiable range is
`416`; a malformed range is ignored and the full file is sent. A conditional
`304` wins over the range, and `If-Range` is honoured.

Every request has a configurable body cap (`Config::with_max_body_bytes`,
`IRON_MAX_BODY_BYTES`, 8 MiB by default; larger bodies get `413`) and a
whole-request deadline (`Config::with_request_timeout`,
`IRON_REQUEST_TIMEOUT_SECONDS`, 30 seconds by default; a request that
outlives it gets `408`). The deadline includes the body read and the action,
and the action future is dropped; it is not a per-byte idle timer because
hyper exposes no header-read knob through this router.

Unknown paths get an HTML 404 page or a JSON error object, depending on the
request. In development the page names the error; in production it does not.

`Application::run(address)` serves until SIGINT on every platform and SIGTERM
on Unix (`shutdown_signal`). `run_default()` reads `PORT` (default 3000) and
`HOST` (default `127.0.0.1`). Shutdown is bounded by `Config::drain_timeout`
(30 seconds by default, `IRON_DRAIN_TIMEOUT_SECONDS`); while draining, `/ready`
answers 503 and `/health` stays up until in-flight requests finish or the
budget expires. Generated apps call `mount_health()`; see [`METRICS.md`](METRICS.md)
for the health/drain sequence and the dependency-free HTTP metrics seam.

---

## Logging and configuration

Development logs one block per request:

```text
Started GET "/posts/1"
Processing by PostsController#show as HTML
  Parameters: {"id" => "1"}
Completed 200 OK in 4ms
```

`filter_parameters` redacts `password`, `password_confirmation`, `token` and
`secret` by default. `log_requests` turns the block off (it is off in the test
environment); `Logger::info` prints a message when logging is on.

`Config` is the whole environment:

| Field | Default | Override |
|---|---|---|
| `app_name` | — | `Config::new(name)` |
| `environment` | development | `IRON_ENV` or `RAILS_ENV` |
| `views_path` | `views` | `IRON_VIEWS`, `Config::with_views` |
| `public_path` | `public` | `Config::with_public` |
| `storage_path` | `storage` | `Config::with_storage_path` |
| `database_path` | none (memory) | `IRON_DATABASE` (`sqlite:path` for SQLite), `Config::with_database` |
| `session_cookie` | `_iron_<app>_session` | `Config` field |
| `session_max_age` | 14 days | `Config` field |
| `protect_from_forgery` | on | `Config::without_csrf` (tests) |
| `show_exceptions` | on except production | `Config` field |
| `log_requests` | on except tests | `Config` field |
| `server_host` / `server_port` | `127.0.0.1` / `3000` | `HOST`, `PORT` |
| `default_layout` | `application` | `Config` field |
| `eager_load_views` | on in production | `Config` field |
| `secure_session_cookie` | on in production | `Config::with_secure_cookies` |
| `max_body_bytes` | 8 MiB | `IRON_MAX_BODY_BYTES`, `Config::with_max_body_bytes` |
| `request_timeout` | 30 s | `IRON_REQUEST_TIMEOUT_SECONDS`, `Config::with_request_timeout` |
| `drain_timeout` | 30 s | `IRON_DRAIN_TIMEOUT_SECONDS`, `Config::with_drain_timeout` |

`Config::from_env(name)` reads the variables at startup;
`Config::new(name)` is what tests and the CLI use.

---

## The CLI

```text
iron <command> [arguments]

new NAME [DIR]                       Create an application (default DIR: NAME)
    --iron-path PATH            Path to the iron crate, or $IRON_PATH
    --force                          Write into a non-empty directory

generate model NAME field:type ...   src/models/<name>.rs and a migration
generate controller NAME action ...  src/controllers/<name>_controller.rs and views
generate scaffold NAME field:type ... model, controller, views and migration
generate admin NAME                  src/admin.rs and the /admin/NAME routes;
                                     the model must exist first
generate migration NAME [field:type ...]
                                     an empty or typed, reversible migration

destroy model NAME field:type ...    remove what `generate model` wrote
destroy controller NAME action ...   remove the controller and its views
destroy scaffold NAME field:type ... remove the model, controller, views and migration
destroy admin NAME                   remove the admin resource; print the routes to remove
destroy migration NAME [field:type ...]
                                     remove a generated migration

--pretend                            print the paths; write and delete nothing

routes                               print the routes declared in src/routes.rs
describe [--json]                    version, routes, models, tables, auth scopes and files
console                              open the app console (`cargo run -- console`)
dev [--refresh]                      rebuild and restart on Rust, config or manifest changes;
                                     --refresh adds browser reload; starts the loopback MCP bridge
core sync [--from VIEW] [--check] [--dry-run]
                                     print core/views, src/generated_core.rs and the routes block
                                     from core/app.up or VIEW; --check writes nothing;
                                     --dry-run lists the files a sync would change
core verify --base URL               replay the core/app.up behavior script against a running app
core openapi                         print the OpenAPI 3.1 document for core/app.up
core script                          print the behavior script as JSON steps
deploy:init [--force]                write Dockerfile, .dockerignore and deploy.json
smoke                                build and boot the app; check /, /health, /ready and one route
agents sync                          refresh the managed AGENTS.md block
certify [--host HOST] [--cases DIR] [--fixture URL|COMMAND] ...
                                     run the shared conformance suite; --json prints the report
trace [--json] [--request-id ID] [--url URL]
                                     print the latest development request trace
doctor                               report database, port, migration, reload and battery state
assets:clobber                       remove the compiled public/assets directory
db:migrate / db:rollback [N] / db:status / db:seed
                                     database commands (`db:seed` loads src/db/seeds.rs)
```

`iron destroy ...` removes a file only when its first line says the CLI
generated it. It never edits `src/routes.rs`; it prints the route lines to
remove. `--pretend` prints the paths and changes nothing.

Field types: `string`, `text`, `integer`, `bigint`, `boolean`, `float`,
`timestamp`, `references` (`author:references` → `author_id`). A reference also
wires `#[model(belongs_to = ...)]`, an index on the foreign key and a form
select. `author:references:User` names the target type, and a full path such as
`author:references:crate::models::user::User` works when the model is not at
`src/models/user.rs`.

A scaffolded migration is registered with `Migration::reversible` and emits a
`down`, so `db:rollback` works on a project the CLI just generated. Running
`generate model` again for an existing model refuses and writes nothing: the
struct is the source of truth, and the error names the explicit path. A schema
change is a typed migration: `iron generate migration add_body_to_posts
body:text` writes a reversible `up`/`down`, and `remove_body_from_posts`
removes a column with a reversible restore. The table comes from the
`_to_`/`_from_` name; a name with fields that does not match either shape is
refused rather than guessed.

`iron dev` builds the app and watches `src/`, `views/`, `core/`, `public/`, `config/`,
`.env` and `Cargo.toml`. It also starts the loopback-only read-only MCP bridge
described in [`DEV_MCP.md`](DEV_MCP.md). It loads `.env` into the child process (an
existing environment variable wins) so a changed `IRON_DATABASE` reaches
`Config::from_env`. Rust, config, `.env` and manifest changes restart the child;
view and compiled-asset changes are hot-reloaded and do not restart it. Add
`--refresh` to put a loopback proxy in front of the child: a template edit
patches the live page in place (only the pages whose view changed fetch new
HTML), a stylesheet-only edit swaps the stylesheet link, a template plus
stylesheet edit swaps then patches, an asset edit or a successful restart
reloads the page, and a failed build shows the compiler error in a styled
overlay. A full reload saves and restores safe form values, focus, selection
and scroll; password, file and hidden fields are skipped. Without the flag no
proxy runs and the application response is unchanged; production never imports
the refresh client. `iron assets:clobber` removes the compiled
`public/assets` directory and never the sources.

In an app with a `core/` folder, `iron dev` runs a startup core sync before the
first build and watches `core/` beside the other inputs. An edit to `core/app.up`
wins over a view edit in the same scan; one changed view becomes the input; two
changed views, a removed view, unknown files and out-of-core source are refused
while the last good tree and the serving app stay up. A sync that changes
`src/generated_core.rs` or the `iron:core` block rebuilds and restarts the app;
a comment-only edit changes the revision without a restart. The bridge reports
the loop through `get_core_state`; see [`CORE_STUDIO.md`](CORE_STUDIO.md).

`iron routes` is a static scan of `src/routes.rs`: it reports what it can
see in the source, not a compiled route table.

`iron console` runs the generated app's `cargo run -- console`, because only
the application crate has its routes, models and migrations compiled. The
console loads the `Application` and accepts `routes`, `migrate`, `db`/`database`,
`help` and `quit`/`exit`; an unknown command is reported without ending the
session. Rails' console evaluates arbitrary Ruby; Rust has no interpreter here,
so this is a typed command language — a documented divergence, not an
equivalent.

---

## Iron Core Studio

Iron Core Studio is the core vertical slice: an agent edits a small app in UP
or Ruby, the translator prints Iron Rust, `iron dev` hot-reloads it, and the
agent reads the live state, the request trace and errors over the read-only MCP
bridge. Runtime truth is Rust. The manual is [`CORE_STUDIO.md`](CORE_STUDIO.md),
the story is [`CORE_STUDIO_BLOG.md`](CORE_STUDIO_BLOG.md), the Phase 2 record is
[`CORE_STUDIO_2.md`](CORE_STUDIO_2.md), the Phase 3 closure record is
[`CORE_STUDIO_3.md`](CORE_STUDIO_3.md) and the round-trip evidence is
[`crates/up/REPORT.md`](crates/up/REPORT.md).

Two different things use the "Iron Core" name:

- **Iron Core Studio** (this tree): the `iron-up` crate, `iron core sync`, the
  `core/` loop in `iron dev`, `get_core_state` over MCP and the proof app in
  `examples/core-studio/` (its guide is
  [`examples/core-studio/README.md`](examples/core-studio/README.md)).
- **Iron Core lab** (standalone experiment): the older UP showcase in
  `tools/iron-core/`, published at <https://bindles.github.io/iron-core/>. It is
  independent of the framework runtime and of Core Studio.

Three rules hold for every part of the slice:

- **Exact or refuse.** Every refusal starts with `Rust-only: `, names the file
  and, when the parser knows it, the line. Nothing is approximated or guessed,
  and a refusal before the write step writes no file.
- **No AI in the translation path.** Parsing, printing, emitting and checking
  are plain deterministic Rust. No metaprogramming is accepted.
- **Read-only MCP.** The bridge has no write tool and no shell tool.

What core v0 covers:

| Piece | v0 support |
|---|---|
| Model | One to three units, each one model: `id: integer` plus `integer`, `string` or `boolean` fields |
| Validation | Up to four rules per model, one per kind, in declared order with an optional message: `presence` and `length min N max M` on a string field, `range min N max M` on an integer field, `unique` on a string or integer field |
| Relations | `belongs_to Parent <fk> delete cascade\|restrict` and `has_many Child`, agreed in both directions, with nested routes `app.nested::<ChildController>("<parent>", "<child>")` |
| Route | One REST resource per unit: `GET` list (`?limit=&offset=` plus declared `filter`/`sort` query parameters) and show, `POST`, `PATCH`/`PUT`, `DELETE`; HTML controllers add `GET new` and `GET <id>/edit` |
| Controller | One controller per unit with `index`, `show`, `create`, `update`, `destroy` and optional `respond html` (Ruby/Python `RESPOND_HTML = true`, Rust `<MODEL>_RESPOND_HTML`) |
| Guard | A `destroy` guard always, and an optional `update` guard: `if field is literal`, reject with a 4xx-5xx status and message; the update guard runs before validation |
| Views | `core/views/*.rb`, `.py`, `.rs`: editable printings of the one tree |
| Store | In memory by default; `IRON_CORE_DATA` set to a JSON path or folder keeps the Phase 2 JSON store (lock file, fresh reload on write, atomic temp-file rename; 500 on a bad file or failed save); `IRON_CORE_DATA=sqlite://<path>` selects SQLite schema v1 with foreign keys, indexes, `BEGIN IMMEDIATE` transactions and bound parameters through `iron::rusqlite` |
| Header | Every JSON answer, HTML answer and the `204` carries `x-iron-core-revision: <canonical revision>` |
| Output | `src/generated_core.rs` and the `iron:core` block in `src/routes.rs`, one `resources_only` line per unit (plus `nested` lines for children); `iron core graduate` hands both files to the app as hand-written Rust and writes `.iron/core-graduated.json` |

Try the example (`examples/core-studio`, the blog app with revision
`13a449ecf83c`):

```sh
cargo build -p iron-cli
cd examples/core-studio
../../target/debug/iron core sync --check    # write nothing; fail when a file is out of date
../../target/debug/iron core sync --dry-run  # list the files a sync would change
../../target/debug/iron core sync           # regenerate views, src/generated_core.rs and the routes block
../../target/debug/iron core sync --from core/views/blog.py   # accept one view as the input
../../target/debug/iron core openapi        # print the OpenAPI 3.1 document
../../target/debug/iron core script         # print the behavior script as JSON steps
../../target/debug/iron core verify --base http://127.0.0.1:3000   # replay the script (fresh store)
../../target/debug/iron dev                 # serve on 127.0.0.1:3000, MCP on 127.0.0.1:3001
sh smoke.sh                                 # sync checks, crate tests, live HTTP run and verify
```

A new core app is `iron new NAME --core [DIR]`: it writes the starter files,
`core/app.up` and `core/views/blog.rb` and runs the first sync.

Phase 3 adds relations, query filters and sorts, `unique` and `range`
validation, the SQLite store, opt-in HTML views, Ruby and Python behavior
parity and whole-app graduation. `examples/core-catalog/` (revision
`8e610928d3f4`) is the related-units example: Post has comments (cascade) and
notes (restrict), four validation rules, filters and sorts, HTML responses and
three checked-in views. `iron core graduate` requires the generated files to
be in sync, rewrites the generated header and routes markers as hand-written
and writes `.iron/core-graduated.json`; after that `sync`, `restore`, `preview`
refuse and `iron dev` leaves the Rust files alone. The details, test matrix and
limits are in [`CORE_STUDIO_3.md`](CORE_STUDIO_3.md).

While `iron dev` runs, an edit to `core/app.up` wins over a view edit in the
same scan (the losing views are named in `last_sync.superseded_views`); an edit
to exactly one view becomes the input; two changed views, a removed view, an
unknown file or out-of-core source are refused, and the last good tree and the
serving app stay up. The revision is embedded in `src/generated_core.rs` as
`CORE_REVISION`, so any canonical edit triggers the normal rebuild and restart;
`serving.in_sync` is true only when the process that is actually serving was
built from the current revision: a failed first build or a failed rebuild is
never adopted.

The MCP bridge reports the core loop through `get_core_state` (revision,
serving generation and revision, `in_sync`, canonical path and SHA-256, views,
generated outputs, concepts for every unit, last sync including
`superseded_views`, and any standing refusal with a `hint`), and `get_errors`
adds a `kind: "core"` entry while a refusal stands. `get_core_openapi` returns
the OpenAPI 3.1 document and `preview_core_edit` validates a candidate edit in
memory without writing. `list_routes` and `check_route` see every unit's six
routes from the generated `resources_only` lines. Tool shapes, port selection
and the transport are in [`DEV_MCP.md`](DEV_MCP.md); edit rules, the runtime
contract and the refusal list are in [`CORE_STUDIO.md`](CORE_STUDIO.md).

By default the generated stores are in memory. With `IRON_CORE_DATA` set to a
a JSON path (a folder for several resources), each store loads `next_id` and
the records at first use and saves after create, update and destroy. Every
write locks `.<name>.lock` beside the store and reloads the file fresh under the
lock; a save writes a temporary file renamed over the target. A missing file
starts empty; a corrupt or unreadable file answers
`500 {"error":"core store: <detail>"}` and is left alone until fixed (the next
request reloads it); a failed save restores the in-memory state; when `next_id`
is already `i64::MAX`, `create` answers
`500 {"error":"core store: record id space is exhausted"}`. The folder must
exist. Details and limits are in
[`CORE_STUDIO.md`](CORE_STUDIO.md#durable-json-store).

`iron deploy:init` detects `core/app.up` and sets `IRON_CORE_DATA` to
`/app/db/core.json` (single resource) or `/app/db/core` (several) in
`deploy.json` and the Dockerfile; `iron smoke` gives a core app a temporary
store, checks `GET /<segment>` (`200`, JSON array, `x-iron-core-revision`) for
every resource beside `/health` and `/ready`, and replays the full
`iron core verify` behavior script against the running app (5 checks on the
example). `iron dev` keeps the last 5 synced revisions in
`.iron/core-history/`, lists them in `get_core_state.history`, and
`iron core restore <revision>` puts a kept tree back on disk (a running dev
loop rebuilds and serves it).

Checks on 2026-12-21: `cargo test -p iron-up --tests` (46 pass: 6 unit, 11
behavior, 3 demo, 12 emitter, 6 refusals, 8 round-trip), `cargo test -p
core-studio` (10 pass), `cargo test -p core-catalog` (5 pass: generated layout
and views, interpreter parity over the full script, SQLite persistence and
migrations, HTML forms, escaping, redirects, opt-in negotiation and nested
routes), `cargo test -p iron-cli --test core_parity` (1 pass: printed Ruby and
Python views each replay all 119 steps of the studio script). The full
workspace and release checks are recorded in [`RELEASE.md`](RELEASE.md) and
[`CORE_STUDIO_3.md`](CORE_STUDIO_3.md). The `iron-up` crate stays unpublished.
Core v0 limits, Phase 2 (CS-01 to CS-08) and Phase 3 are in
[`CORE_STUDIO_2.md`](CORE_STUDIO_2.md) and
[`CORE_STUDIO_3.md`](CORE_STUDIO_3.md).

---

## Agent and production lifecycle

The Iron 2.0 slice gives generated apps and their agents one discoverable
surface and a production shape by default. These pieces are in this working
tree and covered by the checks in [`RELEASE.md`](RELEASE.md); items that need a
live service or external review stay open there.

- **Agent pack.** `iron new` writes a managed block in `AGENTS.md` with the
  commands, architecture and conformance rule; `iron agents sync` refreshes
  only that block, keeps edits outside the markers, is idempotent and refuses
  broken or duplicate markers. The site publishes `/llms.txt` from the same
  docs registry as its pages. `iron describe --json` returns the app's routes,
  models, tables, auth scopes and files as schema-1 JSON.
- **Read-only dev MCP bridge.** `iron dev` starts a loopback-only MCP endpoint
  with `get_reload_status`, `get_errors`, `get_core_state`, `get_request_trace`,
  `list_routes`, `check_route`, `get_core_openapi` and `preview_core_edit`
  (eight tools). It is read-only, never binds a public interface and has no
  shell tool; `preview_core_edit` writes no file. Tool shapes, port selection
  and the JSON-RPC transport are in [`DEV_MCP.md`](DEV_MCP.md).
- **Iron Core Studio.** `crates/up` (`iron-up`) holds Iron core v0 as one tree
  with exact UP, Ruby, Python and Rust printings; every refusal starts with
  `Rust-only: `. A tree holds one to three units, up to four validation rules
  per model (presence, length, range, unique), relations (`belongs_to`,
  `has_many`, cascade/restrict), filters and sorts, optional HTML views, an
  optional update guard and a destroy guard per unit. `iron core sync` prints
  canonical UP, the views, `src/generated_core.rs` and the `iron:core` block in
  `src/routes.rs`; `iron core openapi`, `iron core script`, `iron core verify
  --base URL` and `iron core graduate` expose, replay and graduate the
  contract; `iron dev` applies core edits, rebuilds on runtime changes and
  shares the state with `get_core_state`. `IRON_CORE_DATA=sqlite://<path>`
  selects the SQLite store. `iron new --core` starts a core app. The proof apps
  are `examples/core-studio/` and `examples/core-catalog/`. See
  [`CORE_STUDIO.md`](CORE_STUDIO.md), [`CORE_STUDIO_BLOG.md`](CORE_STUDIO_BLOG.md),
  [`CORE_STUDIO_2.md`](CORE_STUDIO_2.md) and
  [`CORE_STUDIO_3.md`](CORE_STUDIO_3.md).
- **`iron certify --json`.** Runs the shared conformance suite against the
  workspace fixture through the `iron` host adapter (default core level; `--host go`
  is not supported yet) and returns the schema-1 report with a one-line verdict
  and next actions. A plain generated app needs `--cases` / `--fixture` supplied
  for now. See [`conformance/README.md`](conformance/README.md) for the shared
  kit and [`CONFORMANCE.md`](CONFORMANCE.md) for the full contract.
- **Deploy and smoke.** `iron deploy:init` writes `Dockerfile`,
  `.dockerignore` and `deploy.json` with a `/health` check; `iron smoke` boots
  the built app on a loopback port and checks `/`, `/health`, `/ready` and one
  application route, with no cloud credentials. Details are in
  [`DEPLOY.md`](DEPLOY.md).
- **Bounded shutdown and metrics.** The server drains for a configurable
  budget (default 30 s, `IRON_DRAIN_TIMEOUT_SECONDS`), `/ready` answers 503
  while `/health` stays up, and the process exits when the budget expires. A
  dependency-free metrics seam records request method, route name, status and
  duration; the optional `metrics-otel` feature adds an OTel-shaped bridge
  without linking an OTel crate. See [`METRICS.md`](METRICS.md).
- **Go runtime evidence.** Shared trace and storage cases run on both hosts,
  and the A2-19 spike measured restart versus readiness-gated handoff for Go
  (spike only; no hot-reload implementation claim). See
  [`GO_RELOAD_SPIKE.md`](GO_RELOAD_SPIKE.md) and [`GO-PARITY.md`](GO-PARITY.md).
- **Release provenance.** [`release/README.md`](release/README.md) explains the
  unsigned in-repo records: `release/provenance.json` and
  `release/SHA256SUMS` cover the full source snapshot (excluding the generated
  release records), and `release/built-artifacts.json` with
  `release/BUILT_ARTIFACTS.sha256` records the sizes and SHA-256 checksums of
  the locally built `target/release/iron.exe` and its 474-component CycloneDX
  SBOM at `target/sbom.cdx.json`. Neither record is external attestation or a
  reproducible-build proof; crate tarballs are not covered. Both records are
  regenerated on a clean source commit (`dirty: false`) and committed as a
  records-only follow-up; `bun scripts/release-provenance.mjs --check` and
  `bun scripts/release-artifacts.mjs --check` pass on the branch HEAD and accept
  a recorded commit equal to `HEAD` or one records-only follow-up commit, and
  reject `dirty: true` records and uncommitted source changes outside generated
  records.

---

## The demo application

`examples/blog` is a complete application used as the framework's integration
test:

- `home#index` with counts and recent posts;
- post CRUD behind sign-in with a `before_action`-style filter, strong
  parameters, validation errors re-rendered with a 422, flash messages and
  redirects; only the author or an administrator may edit or delete a post;
- nested comments under posts, with a partial;
- a paginated post index using `iron-pagination`, with a real `?page=&per=`
  integration test and the same escaped renderer an application would use;
- CSRF-protected forms, including a raw `button_to` delete;
- the post form is a `form_with ... do |form|` builder, so a block helper is
  exercised by the end-to-end suite; a status `select` chooses draft,
  scheduled or published, `date_field` writes the publish date, and the show
  page formats the body with `simple_format`; the form marks invalid fields
  through `error_summary`, `field_error`, `aria-invalid` and
  `aria-describedby`;
- a cover image uploaded as `multipart/form-data`, stored through
  `iron-storage`'s `DiskService` and served back by the `cover` member route.
  `form.file_field` makes the form multipart, `Params` reads the text parts,
  `MultipartForm::file("post[cover]")` hands the bytes to `attach_one`, and the
  page links the stored object — so the demo proves the upload path rather
  than a filename. The accepted types are PNG, JPEG, GIF and WebP; the stored
  type is served back as a `content-type` with `nosniff`, because a type the
  client chose freely would let one upload be a document that scripts another.
  The file field offers exactly those four, and a refused upload re-renders the
  form with the message rather than losing the typed post:
- drafts and future-dated posts stay out of the index, home page, comments
  and Atom feed; a per-post preview token opens one draft for sharing;
- a category `select` and a `?category=` index filter whose pagination keeps
  the filter;
- a layout with `content_for`, flash, path, `stylesheet_link_tag` and
  `image_tag` helpers; the cover carries alt text, width and height;
- comments formatted with `simple_format` and anchored with `dom_id`;
- migrations for posts, comments, the publish date, author, owner, category,
  preview token and iron-storage's `attachments` table;
- a JSON-file database by default, and one end-to-end test that runs the
  whole app on SQLite.

Its 38 end-to-end tests drive `Application::call`: routing → params → CSRF →
- a layout with `content_for`, flash and path helpers;
- migrations for posts, comments and iron-storage's `attachments` table;
- a guarded admin at `/admin/posts` from `iron-admin`: a demo session password
  stands in for real authentication, the guard refuses before any query, and
  create, edit, search and pagination work without JavaScript;
- a JSON-file database by default, and end-to-end tests that run the whole app
  on SQLite and JSON.

Its 35 end-to-end tests drive `Application::call`: routing → params → CSRF →
filters → controller → ORM → template → session. Nothing is mocked. Run it with
`cargo run -p blog`, or its tests with `cargo test -p blog`. The demo has its
own guide: [`examples/blog/README.md`](examples/blog/README.md).

---

## Testing

```bash
cargo test --workspace

# the framework's own suite, one subject at a time
cargo test -p iron-framework router
cargo test -p iron-framework orm
cargo test -p iron-framework view
cargo test -p iron-framework --test derive_model
cargo test -p iron-cli
cargo test -p blog
cargo test -p iron-admin
cargo test -p iron-mail
cargo test -p iron-jobs
cargo test -p iron-cable
cargo test -p iron-storage
cargo test -p iron-pagination
cargo test -p iron-cache
cargo test -p iron-policy
```

### Hot reload, gate and site checks

The hot reload checks run on Windows, Linux and macOS; Playwright 1.55.0 is installed outside the repository. From the repository root:

```sh
# Bun client, fuzzer, replay and gate-regression tests
bun test crates/hotreload-axum/tests/live_client.test.mjs \
  crates/hotreload-axum/tests/live_fuzz.test.mjs \
  crates/hotreload-axum/tests/trace_replay.test.mjs \
  scripts/browser-gate.test.mjs

# the cargo set in the Windows CI job
cargo test -p hotreload-cabi -p hotreload-axum -p hotreload-cli -p hotreload-testkit -p iron-cli --no-fail-fast
cargo clippy -p hotreload-cabi -p hotreload-axum -p hotreload-cli -p hotreload-testkit --all-targets -- -D warnings
cargo clippy -p iron-cli --all-targets -- -D warnings
cargo fmt --all -- --check

# trace replay: saved fixture or live ring
node scripts/hotreload-trace-replay.mjs crates/hotreload-axum/tests/fixtures/trace-r11-stale-generation.json
node scripts/hotreload-trace-replay.mjs http://127.0.0.1:3000/__hotreload/trace

# browser gate and the runnable example gate (see scripts/README.md for setup)
cargo build -p iron-cli
node scripts/hello-hot-reload-gate.mjs --iron target/debug/iron \
  --playwright-dir /tmp/gate-tools --artifacts-dir /tmp/example-gate-artifacts \
  --server-log /tmp/example-gate-artifacts/server.log --browser chromium --port 3101
```

[`scripts/README.md`](scripts/README.md) has the browser gate setup, its 30 steps and the three browsers. The static site checks are:

```sh
cd site
bun run test:docs
bun run check:docs
```

The last recorded full workspace run for the 1.0 baseline passed 3,971 tests and doc examples in 145 suites, 0 failures, on 2026-12-14. The breakdown below is from that pass; later 2.0, Core Studio and hot-reload tests are listed with their commands in [`ROADMAP.md`](ROADMAP.md), [`RELEASE.md`](RELEASE.md) and [`HOT_RELOAD.md`](HOT_RELOAD.md) and are not folded into these 1.0 counts yet. The tests include, among others:

- **667 unit tests** across params, routing (including shallow nesting,
  constraints, defaults and wildcards), controllers (around/skip filters,
  formats and streaming), the ORM (associations and conditions, nested
  attributes, callbacks, dirty tracking), all five adapters, transactions,
  eager loading, migrations, the template engine and its helper blocks, the
  form builder, assets, i18n, sessions, flash, static files (compression,
  ranges, caps and deadlines), inflections and time formatting;
- **3 tests** for the Rails-style call surface, including a controller that
  uses `find_by!` without passing a database (`crates/iron/tests/active_record.rs`);
- **8 tests** for the code `#[derive(Model)]` generates
  (`crates/iron/tests/derive_model.rs`);
- **8 unit tests** inside the demo app (models, routes, migrations), **38
  blog end-to-end tests** through the real pipeline, one running the whole app
  on SQLite, and **8 admin end-to-end tests** on memory, JSON and SQLite;
- **41 tests** for `iron-admin`: the index, search, sort and pagination; form
  resolution from `M::FIELDS`; validation errors; create, update and delete;
  CSRF; and the guard wrapper's context hand-back;
- **100 CLI tests**, one of which generates a project with `new` + `generate
  scaffold` and runs `cargo check` on it, one that generates a typed
  migration and builds the changed project, and one that adds an admin and
  builds the result;
- **The extracted crates** (`iron-foundation`, `iron-orm`, `iron-view`) and the
  hotreload crates, each with its own suite;
- **113 tests** in the layer-5 crates: 40 mail (implicit TLS, and a fake SMTP
  server in another OS process), 21 jobs (a queue file performed by another
  process), 26 cable (WebSockets and a file bus crossing an OS-process
  boundary) and 26 storage (signed URLs, direct uploads, and a blob written
  and read across a process boundary);
- **18 tests** in the two batteries: 10 pagination (normalization, page
  windows, escaping and a real adapter query) and 8 policy (owner/admin
  decisions, scopes and the 403 conversion);
- **58 tests** for the prover described below.

The 1.0 criteria are tracked by [FALSIFIERS.md](FALSIFIERS.md) (one
falsifier per promise), [`AUDIT.md`](AUDIT.md) (the review record and the
remaining gaps) and [`UPGRADING.md`](UPGRADING.md) (every
source-compatibility change since 0.1).

These counts, the route set and the storage table also appear in
[`DOCTRINE.md`](DOCTRINE.md), [`MARKETING.md`](MARKETING.md) and the site.
When one changes, change all four — the duplication is deliberate for the
launch documents, not a source of truth.

### Performance and supply-chain gates

```bash
node scripts/perf-budget.mjs              # request, allocation, auth and load budgets
cargo bench -p iron-framework --bench load -- --accept iron --smoke --rate 200 --json load.json
node scripts/bench-harness.mjs --allow-unavailable  # allocator and accept-loop A/B
cargo deny check                          # when cargo-deny is installed
node scripts/sbom.mjs target/sbom.cdx.json
bun scripts/release-provenance.mjs --check   # unsigned source checksums and provenance (release/README.md)
bun scripts/release-artifacts.mjs --check    # unsigned checksum of the built CLI when it exists
```

`PERFORMANCE_BUDGET.md` records the ceilings and the override policy;
[`benchmarks/README.md`](benchmarks/README.md) records the baseline and the
Phase 0 A/B. The `bench` workflow runs the hot-path and load budgets, and the
`supply-chain` workflow
runs cargo-deny, cargo-audit, an auditable binary build and the SBOM job. A
budget failure or a new advisory fails the gate; neither is a warning.

The release profile keeps thin LTO and one codegen unit, splits line-table
debug info and strips the shipped executable. Static musl builds and PGO/BOLT
are not release requirements.

Some conventions worth knowing:

- Tests live next to their subject; the ORM's bigger suites are under
  `orm/tests/`.
- A test that claims adapter parity runs on every adapter, not one.
- A test that claims a generated project works generates one.
- Tests do not mock the router or the controller pipeline; they call the real
  `Application`.

---

## Proving

`rust-anything` is the proving counterpart to a reverse-engineering tool: it
takes Rust and comes back with evidence instead of opinions.

```bash
cargo run -p rust-anything -- prove .                       # syntax, types, lints, tests
cargo run -p rust-anything -- prove crates/iron --stages parse,build --json
cargo run -p rust-anything -- prove-fn src/math.rs --fn abs --domain -100..=100 \
    --invariant "result >= 0" --invariant "result >= x"
cargo run -p rust-anything -- explain
```

Each stage makes exactly one claim, and every claim has a verdict — `proved`,
`failed`, or `skipped` with the reason it could not run. A stage that did not
run is never reported as proved, because "not checked" and "checked and fine"
are different answers. A report carries a SHA-256 digest of the sources it is
about, so a certificate cannot be mistaken for one about different code.

`prove-fn` is the stage that reasons about inputs: it copies one plain function
into a generated harness and checks **every** integer in a declared domain — no
panic, deterministic (called twice, results compared), and every `--invariant`
you give, where `x` and `result` are in scope. The invariants are ordinary
Rust: a false one is a refutation and prints the input that broke it; a panic
in the function under proof is also a refutation, and the report names the input
that panicked (`panic at x = 0`, not "did not finish"); and an invariant that
does not type-check is an error — nothing was proved — never a quiet pass and
never blamed on the code.

What no stage proves: that the code is correct. No stage runs Miri or a
sanitizer, proves termination, or proves that a panic cannot happen on inputs
the tests do not use. `build` is `cargo check`, which type-checks without
linking; `test` proves only what the tests assert. `explain` prints that list
from the tool itself.

---

## Design decisions

| Decision | Alternative | Why |
|---|---|---|
| axum for routing and HTTP | a bespoke router | matching, 405s, extractors and upgrades are axum's job; iron only translates the DSL |
| `#[derive(Model)]` + conventions | a schema DSL / compile-time ORM | derive is mechanical, readable and has one escape hatch (`table`) |
| `save` does not validate | Rails' `save` runs validations | hidden rejection is the thing this project avoids; the controller calls `validate()` |
| explicit query execution | lazy queries | no work happens after the line you wrote |
| native SQLite transactions, snapshot fallback | `BEGIN`/`COMMIT` per transaction | SQLite pays one round trip; the memory and file adapters keep the one-contract copy |
| five adapters behind one trait | SQL everywhere | tests can be fast, and a new adapter is a real seam |
| server-side sessions | signed cookie sessions | a client cannot forge contents; the cost is a store |
| ERB subset, no dependency | a full template engine | layouts, partials, blocks and escaping are enough for the demo, and the parser is auditable |
| filters as a list + `run_filter` | `before_action :sym` lookup | Rust has no method lookup by symbol; the match arm is the honest equivalent |
| `check_box` without hidden `"0"` | Rails' pair | repeated scalar keys read as lists here; the divergence is documented |
| one capture owner in the view engine | a parser that captures helper output | a helper block has one owner, so the parser, renderer and `form_with` cannot disagree |
| around filters as two hooks | Rails' `around_action` yielding a block | Rust has no method wrapper to yield; `around_filter` + `after_around_filter` keeps the action running once |
| `iron console` is a typed command set | a Rust REPL | Rust has no interpreter; `routes`, `migrate`, `db`, `help` are the commands the app needs |

Trade-offs we accept, stated so they can be argued with:

- More controller lines than Rails; fewer surprises.
- No dynamic finders, no `method_missing`, no open classes.
- A native SQLite transaction is one round trip; the snapshot fallback is exact but expensive on large datasets.
- The template engine is small on purpose; complex views may want more.
- One obvious way means some edge cases are awkward rather than handled twice.

### API breaks in this version

Version 0.1.0 makes no compatibility promise, but the breaks below are
deliberate and named rather than buried. [`UPGRADING.md`](UPGRADING.md) is the
complete list, including the additive/defaulted changes:

- **`Response` no longer accepts an external struct literal.** It gained a
  private `stream` field so a body can be sent as chunks; `Response::stream`
  builds one. Buffered construction through `Response::new`, `Response::ok`,
  `Response::html`, `Response::json` and their siblings is unchanged, and
  `Response::body` is still public. The break is the price of streaming; a
  second response type would be the second mechanism this project refuses.
  A streamed response is equal only to a clone that shares its stream handle,
  because two streams cannot be compared without consuming them.
- **`Route` gained public `defaults` and `constraints` fields.** A struct
  literal written outside the crate no longer compiles. Routes are built by
  the DSL (`get_with_defaults`, `constrain`, `shallow`), which is where those
  fields are meant to be set; a `Route` is not a second, unchecked way to
  declare a route. The fields are public so the dispatcher and a listing can
  read them.

The Stage 3–7 additions add two more source-compatibility changes worth
naming here: `NestedAttributes::Child` now requires `Default` (a posted row
may name only the fields the form shows), and `Outcome` gained a `Discarded`
variant (so an exhaustive match needs an arm). `Route` gained
`request_timeout`/`max_body_bytes`, and the static file `ETag` is now strong
so `If-Range` can match it. All are listed with their migration action in
[`UPGRADING.md`](UPGRADING.md). The breaks are pre-1.0 and argued here rather
than left for a user to discover from a compiler error.

---

## Rails → iron

| Rails | iron |
|---|---|
| `resources :posts` | `app.resources::<PostsController>("posts")` |
| `resources :comments` nested | `app.nested::<CommentsController>("posts", "comments")` |
| `namespace :admin do ... end` | `namespace("admin", \|routes\| ...)` |
| `scope "/api" do ... end` | `scope("/api", \|routes\| ...)` |
| `resources :posts, only: [:index, :show]` | `resources_only::<PostsController>("posts", &["index", "show"])` |
| `resources :posts, except: [:destroy]` | `resources_except::<PostsController>("posts", &["destroy"])` |
| `get :preview, on: :member` | `member_route::<PostsController>("posts", "preview", "preview")` |
| `get :search, on: :collection` | `collection_route::<PostsController>("posts", "search", "search")` |
| `rescue_from RecordNotFound, with: :not_found` | `fn rescue_from(&mut self, error: &Error) -> Option<Response>` |
| `head :ok` | `ctx.head(Status::OK)` |
| `PostsController < ApplicationController` | `#[iron::controller] impl PostsController` |
| `params[:post][:title]` | `ctx.params.require("post")?.str("title")` |
| `params.require(:post).permit(:title)` | `strong_params!(ctx, post: title)` |
| `permit(comments_attributes: [:id, :body])` | `nested_params!(params, comments_attributes: id, body)` |
| `before_action :set_post, only: [...]` | `fn filters()` + `run_filter(name)` |
| `Post.find(params[:id])` | `ar!(Post.find(id)).await?` or `find!(Post, id).await?` |
| `Post.find_by(id: 3)` | `ar!(Post.find_by(id: 3)).await?` or `find_by!(Post, id: 3).await?` |
| `Post.pluck(:title)` / `Post.sum(:views)` | `.pluck("title").await?` / `.sum("views").await?` |
| `Post.where(published: true).order(created_at: :desc)` | `ar!(Post.where(published: true))?.order_desc("created_at").all().await?` |
| `post.save` | `ar!(post.save).await?` or `post.save(ctx.db()).await?` |
| `has_many :comments` / `post.comments` | `#[model(has_many = "comments:Comment:post_id")]`; `ar!(post.comments).await?` |
| `belongs_to :author` / `post.author` | `#[model(belongs_to = "author:Author:author_id")]`; `ar!(post.author).await?` |
| `post.comments` with a preloaded batch | `db.has_many::<Comment>("post_id", id).await?` |
| `post.author` (`has_one`) | `db.has_one::<Author>("post_id", id).await?` |
| `Post.all.includes(:author)` (`has_one`) | `db.preload_has_one::<Author>("post_id", &ids).await?` |
| `has_many :comments, dependent: :destroy` | `db.has_many_dependent::<Comment>("post_id", id).await?` |
| `has_and_belongs_to_many :tags` | `db.has_and_belongs_to_many::<Tag>("posts_tags", "post_id", id, "tag_id").await?` |
| `Post.all.includes(:comments)` | `db.preload::<Comment>("post_id", &ids).await?` |
| `Post.all.includes(:author)` (`belongs_to`) | `db.preload_belongs_to::<Author>(&ids).await?` |
| `has_many :tags, through: :taggings` | `db.has_many_through::<Tagging, Tag>("post_id", id, "tag_id").await?` |
| `Post.transaction do ... end` | `db.transaction(\|db\| async move { ... }).await?` |
| `config/database.yml` adapter | `Database::memory()`, `Database::file()`, `Database::sqlite()` |
| `db/migrate/*.rb` | `Migration::new(version, name, run_fn)`; `Migration::reversible(up, down)` + `Migrator::rollback` |
| `remove_column` / `rename_column` | `Schema::remove_column` / `Schema::rename_column` |
| `change_column` / `add_index` | `Schema::change_column` / `Schema::add_index` (and `add_unique_index`) |
| `remove_index :posts, [:title]` | `Schema::remove_index` (or `remove_named_index`) |
| `views/posts/index.html.erb` | `views/posts/index.html.erb` (same) |
| `render "form"` / layouts / `yield` | same |
| `content_for :head` | `<% content_for :head do %> … <% end %>` |
| `redirect_to post_path(post)` | `ctx.redirect_to(format!("/posts/{}", id))` |
| `flash[:notice] = "..."` | `ctx.flash_mut().notice("...")` |
| `flash.now[:notice] = "..."` | `ctx.flash_mut().now("notice", "...")` |
| `button_to "Delete", post_path(post), method: :delete` | `<%- button_to("Delete", post_path, "delete") %>` |
| `form_tag` and its fields | `<%- form_tag(...) %>`, `<%- text_field(...) %>`, … `<%- form_end() %>` |
| `form_with do \|form\|` | `<%- form.text_field(...) %>` inside `form_with(...) do \|form\|` |
| `form.fields_for :comments` | `fields_for(form, "comments_attributes", 0)` |
| `protect_from_forgery` | on by default; `authenticity_token` in every form |
| `devise_for :users` | `app.install_auth(AuthConfig::default())` |
| `current_user` / `user_signed_in?` | `ctx.current_user().await?` |
| `authenticate_user!` | a filter that rejects `current_user() == None` |
| `session[:user_id]` | `ctx.session_mut().set("user_id", id)` |
| `rails generate scaffold` | `iron generate scaffold` |
| `rails routes` | `app.routes_listing()` / `iron routes` |
| `rails db:migrate` / `db:rollback` / `db:status` | `iron db:migrate` / `db:rollback [N]` / `db:status` |

`form_with(model, url[, method][, class][, options]) do |form|`,
`form_with_resource("posts", @post, ...) do |form|` and its builder helpers are
in, on one capture owner in the view engine.

---

## The porting doctrine

The design rules live in [`DOCTRINE.md`](DOCTRINE.md), and the remaining work is
cut into bounded task cards in [`PORTING.md`](PORTING.md). The short version:

1. Convention over configuration — but the convention is visible.
2. Explicitness over magic: `save` saves, validation is a line you wrote.
3. The type system is the DSL: routes register a controller type, associations
   name a target type.
4. One obvious way: one router, one adapter trait, one session store.
5. Honest edges: every limitation named next to the code that causes it.
6. Prove, don't assert: a test that would fail without the change, and a prover
   that reports skipped stages as skipped.
7. Security is the default: CSRF on, escaped output, bound SQL, safe cookies.
8. Errors are values: `Result` everywhere; an action error is converted at dispatch, a request error at entry.
9. Boring infrastructure: axum, tokio, rusqlite; novelty goes into conventions.
10. Port the shape, not the archaeology: build what a new app needs.

The [promise ledger](DOCTRINE.md#the-promise-ledger) is what those principles
commit to; the [decision procedure](DOCTRINE.md#the-decision-procedure) is what
happens when they collide. If a feature cannot pass the [porting
test](DOCTRINE.md#the-porting-test), the next artefact is a task card, not a pull
request.

---

## The measured performance model

### Final measured pass

The final allocation pass measured these values on the Windows reference host.
They are one-host medians, not a cross-framework ranking.

| Workload | Final measured | Before this pass |
|---|---:|---:|
| In-process routed `GET /`, prebuilt router | 3.19 µs | 3.34 µs |
| Iron overhead over bare axum | 2.04 µs | 2.23 µs |
| Bare axum route, same runtime | 1.15 µs | 1.11 µs |
| Routed request allocations | 20.00 | 26.02 |
| Routed allocation bytes | 6,119 | 6,890 |
| Load p50 / p99, logging off, fixed 20k/s | 99.0 / 194.9 µs | — |
| Working set after load | 7.9 MiB | — |

The 20-allocation target is met. The 5,500-byte allocation target is still
open. A later header-capacity pass moved the routed allocation bytes from
6,559 to 6,119, with the allocation count unchanged; it reserves room for the
content type and the length in an HTML response. The 2.5 µs routed target is
still open. The fixed-rate load run uses the production hyper-util loop and the
system allocator. The allocator A/B and its raw samples are in
[`benchmarks/README.md`](benchmarks/README.md).

The ranges below are earlier passes. They are kept as a record; do not mix a
row from one period with a row from another.

### What repeated runs measured

`crates/iron/benches/request.rs` measures more than twenty hot-path workloads
with a dependency-free harness (`cargo bench -p iron-framework --bench request`). The
development machine was shared, so repeated runs give ranges, not one stable
score. Repeated runs measured:

| Workload | Measured range |
|---|---|
| HTTP method parse | 3.7–4.0 ns |
| Header lookup | 19.2–19.6 ns |
| Nested form `Params` parse | 2.83–2.88 µs |
| Cached named view render | 2.82–2.93 µs |
| JSON response | 0.60–0.65 µs |
| 64 KiB static file, warm cache | 2.89–3.10 µs |
| SQLite find, one row, in memory | 1.86–1.90 µs |
| In-process test `GET /`, cached router | 5.63–5.71 µs |
| In-process routed `GET /`, prebuilt router | 4.66–4.77 µs |
| Same route with an existing session | 4.51–4.58 µs |
| Anonymous session mint + commit | 0.89–0.95 µs |
| Bare axum route, same runtime | 1.57–1.67 µs |

The dispatch rows and the axum row are same-runtime comparisons, not a
cross-framework ranking. The axum case is a lower bound: it has no controller,
session, params or HTML response. The gap between iron and that lower bound is
the controller, request/response, session and timeout pipeline; it is the price
of the conventions in this README. The test helper reuses one router after its
first call. Before this pass it rebuilt the router on every call, so its old
number measured setup, not routing.

The static and SQLite rows are warm-cache figures. The first static read pays
the disk read and the hash. The in-memory SQLite row runs inline because that
database is private and its statements are short; a file-backed database still
leaves the reactor for the blocking pool, so its latency is higher.

The rows are the min–max of three runs on the same shared host, with the same
bench file. The later runs above were made when that host was slower than in
the earlier period: the previous commit's logging-off phase fell from 92.4–92.8k
to 56.9k requests/s in the same session, and these rows moved with it. The
static rows improved anyway; the rest are a current snapshot, not a regression
claim. Each range is machine-dependent, so compare values within a suite, not
across periods. These are not a comparison with Rails or another full-stack
framework, and the project does not claim to be the fastest. A winner's claim
needs a same-conditions comparison across frameworks, which this suite does not
run.

A second target, `cargo bench -p iron-framework --bench socket`, sends the same work
through a real TCP socket. It serves the router with `axum::serve` on
`127.0.0.1`, keeps one HTTP/1.1 connection open, and prints each workload
twice: through `Router::oneshot` (in process) and as one request over the
socket. Both servers share one worker thread. The connection is accepted and
warmed before timing. The timed socket column includes the client's request
write, response read and header parse, plus the server's HTTP parse, dispatch
and write; it excludes `accept`, TLS and a proxy. Repeated runs on the same
shared host measured:

| Workload | In process | Socket |
|---|---|---|
| `GET /`, new session | 4.9–6.3 µs | 61–73 µs |
| `GET /`, existing session | 3.9–5.4 µs | 59–68 µs |
| `GET /app.css`, 64 KiB | 7.6–11.1 µs | 95–107 µs |
| `GET /` (bare axum route) | 1.5–1.8 µs | 52–60 µs |

The socket bench prints the median of seven rounds; a round is 1,000 requests
(300 for the 64 KiB file), and it prints those counts. On this host a bare
loopback round trip costs about 52–60 µs, so the transport dominates the
framework's microseconds. iron's `GET /` is 8–15 µs slower than the bare route
over the socket; in process the gap is about 3.5–5 µs. Part of the socket
difference is the new session and its `Set-Cookie` header, which the bare route
does not send; the rest is transport and scheduling on this host. The in-process column is from the same run as its socket column. The tables
come from different periods, and the shared host's speed changes between them:
each table is a same-run comparison, not one shared baseline. The socket target
runs no TLS, proxy, external load generator or cross-framework comparison.

A third target, `cargo bench -p iron-framework --bench load`, runs the production
picture: 8 keep-alive connections against a fresh server process, 8 worker
threads, 40,000 `GET /` requests per phase. It now measures three phases: the
verbose three-line log, the production one-line log, and logging off. The
client and server share one host, and the log goes to a local file, which is
faster than a container's stdout pipe. On a later, busier run of that shared
host, the previous commit measured 20.3k requests/s at p50 355.8 µs with three
log lines and 56.9k at p50 129.7 µs with logging off. The same bench on this
pass measured 40.9–43.2k at p50 166.3–174.4 µs with three lines, 40.8–43.7k at
p50 164.7–170.7 µs with the one-line production log, and 53.4–55.5k at p50
131.2–135.7 µs with logging off. The host was slower than the earlier period
(its logging-off rate fell from 92.4–92.8k to 56.9k), so compare these rows to
each other: batching the three lines halves the logged p50 and doubles its
throughput, and the logging-off path is within host noise. The load target runs
no TLS, proxy or external generator either. `--accept iron` uses the production
hyper-util loop and is the load bench default; `--accept axum` keeps the old
`axum::serve` baseline. The repeatable A/B harness is
`node scripts/bench-harness.mjs`; its Phase 0 result and the allocator decision
are in [`benchmarks/README.md`](benchmarks/README.md).

A fresh three-run check of this tree, on a slower host, measured the same three
phases: three lines 26.2–28.0k requests/s at p50 214.2–221.9 µs, one line
27.7–28.6k at p50 210.0–214.5 µs, and off 34.0–38.8k at p50 166.1–177.9 µs.
The one-line phase wrote 40,000 lines for 40,000 requests; the three-line phase
wrote 120,000; off wrote none. Against off in the same run, the one-line log
cost 32–48 µs at p50 and 16–29% of throughput, and the three-line log cost
41–53 µs and 21–32%. The one-line form was at or slightly ahead of the
three-line form in each run, and it keeps `Processing` and `Parameters` off
unless `Config::log_verbose_requests` is set. Both forms now share one buffered
write, so the one-line mode's clear win is one third of the lines and bytes;
the throughput gap is small. The host was slower again (off
fell from 53.4–55.5k to 34.0–38.8k), so compare phases within this run, not to
the earlier one.

### What this pass made faster

Request logging now formats a request's lines into one buffer and writes them
with one stdout lock. The verbose Rails log (three lines) went from 20.3k
requests/s and p50 355.8 µs on this host in the previous commit to 40.9–43.2k
and p50 166.3–174.4 µs in three runs of this pass. Production now defaults to
one terse `Completed GET / 200 OK in 0.2ms` line per successful request; a 5xx
adds one `Error in ...` line to the same write: 40.8–43.7k at p50 164.7–170.7
µs, 1.00 line per request on a 200. Logging off stayed within host noise (53.4–55.5k at p50
131.2–135.7 µs against 56.9k at p50 129.7 µs for the previous commit), so the
gain is the log path, not a faster server overall. `Config::log_verbose_requests`
restores the three-line log in production; development keeps it by default.

A request's warning deadline is no longer armed when `Config::request_timeout`
is zero: the handler skips the per-request timer as well as the deadline. The
30-second default is unchanged.

A bounded static-file cache now holds the bytes and ETag of up to 64 files (16
MiB total, files up to 2 MiB). A warm 64 KiB asset fell from 0.51–0.57 ms to
6.33–6.95 µs. This pass removed the per-response copy: the cache stores
`Arc<[u8]>`, a full response shares it through `Bytes`, and a range is a slice
of the same allocation. The warm 64 KiB asset fell again, from 6.33–6.95 µs to
2.89–3.10 µs; the gzip variant fell from 6.78–7.03 µs to 3.05–3.19 µs. The
cache rechecks the canonical path, modification time and length at most every
500 ms, so a changed asset appears within half a second. Within that window it
can serve the old inside bytes, never a file from outside the public root; a
candidate replaced by an outside symlink is refused at the next refresh.

Header names and values now move between axum and iron as validated HTTP
types, so a request no longer allocates a `String` per header or copies the
map entry by entry. The request edge measured 1.08–1.23 µs in three runs at
the end of this pass; the earlier commit measured 752.6–790.3 ns when the host
was faster, so treat the difference as host movement, not a claim about the
header change. The move removes per-header allocations and a per-entry copy;
it has no measured latency win on this host.

The in-memory SQLite adapter no longer sends each statement through the
blocking pool, and it skips `PRAGMA schema_version` because no other connection
can change a private memory database. The parsed table schema is shared through
an `Arc`, the find SQL is built once per schema generation, and a row becomes
JSON in one pass without an intermediate value vector. A find measured
1.86–1.90 µs on the later, slower host (1.54–1.61 µs when the host was faster).
Against this pass's starting point of 5.2–6.6 µs that is about 2.8–3.5 times
faster; against the earlier 54–63 µs baseline it is about 28–34 times faster
cumulatively. An update also returns its row from the same `UPDATE ... RETURNING`
statement now, instead of running a second `SELECT`. File-backed SQLite still
checks the version and still leaves the reactor.

The earlier session pass stopped a clean commit from cloning its data and
reinserting an identical entry; it now refreshes the idle clock in place. This
pass cut the mint itself. Entries are keyed by the id's 128 bits, not by a second copy of the
32-character string; the CSRF token keeps its 32-character hex UUID value but
its text is built only when a form or the verifier asks for it; and the cookie
header is built with one allocation. The store is now sharded 16 ways, and the
data map is shared through an `Arc` until a mutation, so a clean load is a
refcount bump instead of a clone. The public session API and the CSRF token's
form are unchanged. On the later, slower host, mint alone measured 0.49–0.54
µs, mint plus commit 0.89–0.95 µs, and load plus commit 0.24–0.28 µs; the
earlier 0.33–0.40, 0.64–0.74 and 0.21–0.23 µs are from the faster period, so
the absolute movement includes the host change.

`Application::call` now caches the router it builds for tests. The helper fell
from about 52 µs to 5.63–5.71 µs on the later, slower host (4.60–4.74 µs when
the host was faster); every builder method invalidates the cache, so a route
added after a call is still visible. Form parsing also stopped building a path
vector for flat keys and one-level `post[title]` keys; the simple form fell
from 1.6 µs to about 0.67–0.71 µs and the nested form from 7.2 µs to 2.83–2.88
µs in the later runs.

### The earlier allocation and release pass

The earlier pass stores each `Params` level in one sorted allocation instead of
one tree node per key, stops an empty session and a disabled request log from
allocating on every request, and lets dispatch reuse the method, path and
format it already parsed. The final pass and its numbers are at the top of this
section. Release and bench builds now use one codegen unit
and thin LTO. The same machine measured:

| Workload | Before | After | Change |
|---|---|---|---|
| In-process routed `GET /`, prebuilt router | 4.52 µs | 3.34 µs | -26% |
| Same route, existing session | 4.45 µs | 3.49 µs | -21% |
| Simple four-field form parse | 0.62 µs | 0.47 µs | -24% |
| Nested form parse | 2.43 µs | 2.12 µs | -13% |
| Anonymous session mint + commit | 0.90 µs | 0.69 µs | -24% |
| SQLite find, one row, in memory | 1.73 µs | 1.42 µs | -18% |
| `Application::call` test helper | 6.00 µs | 3.91 µs | -35% |
| Bare axum route, same runtime | 1.62 µs | 1.11 µs | -32% |

The bare-axum row moved with the same host and release profile, so the change
column is not a framework comparison. The iron/axum gap fell from 2.90 µs to
2.23 µs, about 23% lower. The `params` allocation target was met: a simple form
moved from 669 bytes over 9 allocations to 229 bytes over 9 allocations (-66%
bytes), and a nested form from 3,666 bytes over 29 allocations to 1,466 bytes
over 29 allocations (-60%). Allocation count stays because each key and value
still owns its text; one sorted vector replaces the per-key tree nodes. A level
promotes to a `BTreeMap` above 32 keys, so a very wide form keeps logarithmic
insertion instead of quadratic vector shifts. A routed `GET /` moved from 30
allocations and 7,180 bytes to 27 allocations and 7,067 bytes (-10%
allocations, -1.6% bytes); the count fell by three, and
two of the removed allocations are the empty session's data map and the
disabled request log's buffer.

A 40,000-request load phase on the same host measured 76,179 to 85,001
requests/s (+11.6%) and p50 100.9 to 90.2 µs (-10.6%) with logging off. The
one-line production log measured 54,419 to 64,273 requests/s (+18.1%); the
three-line verbose log 57,312 to 62,098 (+8.3%). The server's working set after
the phase fell from 19.8 to 11.5 MiB (-42%) with logging off and with the terse
log, and from 9.0 to 7.6 MiB with the verbose log; the peak followed the same
reduction. The client and server shared one machine, so throughput is a lower
bound and the working set is one run, not a capacity guarantee. The 50% target
was met for parameter allocation bytes (60–66% lower) and nearly met for load
working set (42% lower); routed request time fell 26%, not 50%. Release builds
take longer to compile because of LTO.

The allocation target is `cargo bench -p iron-framework --bench alloc`; it reports
allocator calls and requested bytes beside each operation. The time targets
are `request` and `load` above. All three are machine-dependent.

### What the earlier pass removed

Method parsing and header lookups no longer allocate a `String` before a
compare. Path normalisation now allocates once. The in-process dispatcher moves
the request body instead of cloning it. The session store used to scan its
entire map on every commit once it held 10,000 sessions; it now sweeps at most
once every five minutes, so an anonymous or signed-in request does not pay for
the whole session map. In the prebuilt-dispatch benchmark the anonymous case
fell from 1.68 ms to 4.66–4.77 µs in the later, slower runs (4.10–4.18 µs when
the host was faster), once the sweep left the commit path; a map that keeps
growing no longer slows every request that follows.

The model below is a map of where work still goes; the benches above are the
evidence for the rows that have been measured.

- The route table is built once. Each request now clones an `Arc<Route>`, not
  every route string; it still reads the whole body, parses every parameter,
  and loads the session. A clean session commit now only refreshes its idle
  clock.
- Templates are parsed once per process in production and per request in
  development. The production cache is keyed by the resolved file and aliases
  each requested name to the same parsed template, so preload and a later
  partial render share one parse and a warm render pays one lookup. A loop
  clones the assigns map once instead of once per item. Expression evaluation
  still returns owned JSON values.
- In-memory SQLite runs inline; a file-backed database leaves the reactor for
  tokio's blocking pool. A connection shares table schemas by `Arc`, caches the
  fixed find SQL, invalidates both on adapter DDL, and uses a bounded prepared-
  statement cache; an update returns its row from the same `UPDATE ... RETURNING`
  statement.
- SQLite pushes `SUM`, `AVG`, `MIN` and `MAX` into the statement. The memory
  and file adapters read the matching rows and compute in Rust.
- SQLite transactions are `BEGIN`/`COMMIT`; the memory and file adapters copy
  the database. The copy is exact and O(database size), it serialises writers,
  and a reader can observe a restore.
- A static file is still read and hashed in full, and a large file is not
  streamed. The public root is canonicalised once, a warm full body shares the
  cached allocation through `Bytes`, and compressed variants are cached by
  strong ETag in a bounded process cache.

| Cost | Why it is there | Theoretical improvement | What the improvement costs |
|---|---|---|---|
| Snapshot fallback transactions | One contract for the memory and file adapters | Native `BEGIN`/`COMMIT` everywhere (SQLite has it) | A bigger adapter contract and crash recovery |
| Template resolution | A file can be added or renamed | Cache the resolved name (done for eager engines) | Invalidation, especially in development |
| Schema reads and the second `SELECT` | The adapter caches its schema per connection; an update decodes `RETURNING` in one statement (done) | A `schema_version` check remains for a file database | Invalidation and a higher SQLite minimum (met) |
| Whole-file static reads | One simple response path | Stream the body; precompute the ETag (root cache, shared body and ETag cache done) | A different response API and cache invalidation |
| Eager body and params | One request object and one action-error edge | Stream the body on opt-in routes (done); parse parameters lazily | A changed action contract and error timing |

**Where the model predicts an advantage:** no interpreter, no runtime method
lookup, a route table built once, and templates parsed once in production.
**Where it predicts a disadvantage:** whole-body buffering by default (streaming
is opt-in), eager parameter parsing, a session lookup, one boxed future per
action, a filesystem probe per template render, schema reads per SQLite row
operation, the snapshot fallback, and whole-file static reads.

The long version, including the request equation, the layer-by-layer analysis
and the seven benchmark cards that would falsify it, is [the performance
model](DOCTRINE.md#the-performance-model).

If you need numbers, write the benchmark first; the project will not quote one
it did not run. If you need a winner, run the same conditions against every
framework you care about; this suite will not declare one.

---

## Not implemented

Honest omissions, roughly in order of how much you would miss them. Each limit is
indexed with the code that causes it and the prose that names it in
[`LIMITATIONS.md`](LIMITATIONS.md); the link is checked by a test.

- **A multi-provider social table and administrator UI.** `iron::auth` covers
  the Devise core (password, sessions, recovery, confirmation, lockout,
  remember-me, tracking and magic links), account editing, TOTP with recovery
  codes and optional Google, GitHub and Microsoft OAuth behind one provider
  seam. Passkey enrollment, account-known sign-in and step-up routes mount only
  with the non-default `passkey` feature and `AuthConfig::passkey`; there is no
  built-in WebAuthn browser script, no username-less sign-in and no browser
  ceremony test yet. It also does not ship a generic OpenID Connect provider
  beyond that seam, SMS/push second factors or an administrator UI; `AUTH.md`
  records the seam and the passkey routes.

- **Database-level constraints, and MVCC.** Foreign keys are application-level
  only, and there is no `CHECK` constraint. Uniqueness is enforced by a declared
  unique index on every adapter, but it is an index rule, not a replacement for
  foreign keys. Column types and declared string lengths are the only other
  schema rules enforced on write. SQLite transactions are native; the memory
  and file adapters snapshot, and all of them serialise writers. None is
  row-level isolation. This is the documented limit of the single-writer
  adapter, not an omission waiting for a card.
- **The edges of the query language.** `group_by`/`having` only drive
  `counts`, not `all`; `joins` is a presence filter, so it does not duplicate
  rows the way SQL's `JOIN` can; `find_or_create_by` does not make its column
  unique. There is no association proxy that chains
  (`post.comments.published`), and includes stop at two levels. Those are the
  call-site helpers: `has_many_where`, `preload`, `preload_belongs_to`,
  `preload_has_one`, `preload_through`, `preload_through_where` and
  `preload_nested`.
- **The form builder's remaining edges.** `fields_for` is a top-level helper
  because a block head has no receiver; `remote` writes a marker but no client
  script ships; `rich_text_area` is a marked textarea with no editor; and the
  URL is explicit in `form_with` (use `form_with_resource` to infer it from a
  named class). Pressing a nested collection beyond one level is a sequence of
  `save_with_nested` calls. A callback still cannot save another record: it is
  synchronous with no database handle, so Rails' `after_create :create_profile`
  is done after `save` returns.
- **Keyset pagination and database-side policy scopes.** `iron-pagination` is
offset-based, and `iron-policy::Policy::scope` filters an in-memory `Vec`.
Both are documented limits, not hidden fallbacks: a deep-page workload or a
large policy scope adds those conditions to its own query.
- **A cache broker and tag invalidation.** `iron-cache` ships memory and file
  stores with TTL, async `fetch`, JSON and counters. There is no Redis or NATS
  adapter, no tag or namespace invalidation, and the file store is one host.
  [`CACHE.md`](CACHE.md) records the store choice and the rest of the limits.
- **A mail broker.** SMTP, STARTTLS, implicit TLS, SMTP AUTH, attachments,
  encoded-word headers and `deliver_later` ship and are tested; each TLS mode
  is checked against a self-signed local server, and a delivery is proven to
  cross an OS-process boundary. There is no broker behind the queue:
  `deliver_later` enqueues into the job adapter you supply, so durability is
  that adapter's. Plain SMTP remains the default; a network deployment should
  call `starttls()` or `implicit_tls()`.
- **A broker-backed cable adapter.** `FileBus` broadcasts across processes on
  one host through a shared JSON-lines file; there is no Redis or NATS
  adapter, and a same-length file rotation is not detected. The connection
  authentication hook and the per-connection `ping` timer are implemented.
- **Spooled uploads and per-route fallback caps.** `multipart/form-data` is
  parsed into fields and file parts, but the body is read whole into memory
  first: the reader checks the cap per chunk, so memory is bounded by the cap,
  but a disk-spooled request needs a `Request`/`Params` restructure.
  `Router::limits` applies to matched routes, while the static/404 fallback
  uses the application-wide cap.
- **Image processing.** Storage has the `Transformer` seam and variants; no
  image library ships, so the application supplies one.
- **i18n beyond nine plural rules and flat JSON.** English, French, Russian,
  Arabic, Japanese, Polish, Czech, Ukrainian and Chinese are implemented;
  another locale falls back to English. Locale files are JSON, not YAML, there
  is no `scope:`, and `default:` is one string rather than a chain of keys.
- **A `rails console` that evaluates application code.** `iron console` is a
  typed command language (`routes`, `migrate`, `db`, `help`), not a Rust REPL.
- **A cross-framework benchmark ranking.** The suite measures more than twenty
  workloads and includes a same-runtime axum baseline; there is no Rails/Actix
  comparison, no CI threshold and no "fastest" claim.

---

## Roadmap

**Current state:** [`ROADMAP.md`](ROADMAP.md) is the living roadmap for this branch: what iron is now, the finished hot reload rounds R11–R21 (ending with artifact identity at `1f2bacfb`, roadmap card R13), the next open card R14 (adoption loop: `hotreload.toml`, scaffold and two external adopters), and the rule that each finished round updates it and `LOCAL_NOTES.md` in the same turn. The text below records the 1.0 and 2.0 horizon.

The pagination and policy cards are landed; the ranking that chose them and
the limits they keep are in [`PORTING.md`](PORTING.md#card--the-next-batteries-ranking-and-two-ports-done-853-tests-green).
No other porting card is open. The cache crate is the first post-1.0 battery:
it sits outside the 38-card 1.0 board, adds no new package, and keeps the same
store seam and named limits in [`CACHE.md`](CACHE.md). **A6** landed both network adapters: PostgreSQL and
MySQL are proven against live servers, and the same operation script produces
the same answers on memory, the JSON file, SQLite and each of them. **D1** is
not a card: it is the documented limit of the one-writer adapter above, and
lifting it would be a different storage engine.

The plan in [`PORTING.md`](PORTING.md#a-plan-to-a-finished-port) is landed
through Stage 6, and all seven Stage 7 criteria are met. Criterion 1 is the
per-item doc examples: 926 public declarations and 110 trait methods across
the five original library crates, and 1,100 passing doc examples, 36 `ignore`d
with a stated reason; the only exceptions are
macro-generated status constants, module re-exports documented in their module
files, and `#[doc(hidden)]` test helpers. Criterion 2 is the PostgreSQL and
MySQL adapters' four-way contract tests, which need `IRON_POSTGRES_URL` or
`IRON_MYSQL_URL` and are ignored by default. Criterion 3 is the cross-process tests; criteria 4–7 are
checked by [`FALSIFIERS.md`](FALSIFIERS.md), [`AUDIT.md`](AUDIT.md), the
benchmark suite and [`UPGRADING.md`](UPGRADING.md). The remaining feature gaps
are the list above, not undecided cards. The extracted `hotreload` crates are
outside this five-crate criterion; their one runnable example and seven
`ignore`d examples bring the workspace to 1,257 doc examples.

Everything the earlier roadmap promised — helper blocks, nested attributes,
conditioned associations and preloading, mail, jobs, cable, storage, i18n,
assets, formats and streaming, compression, ranges, caps and deadlines,
shallow routes, constraints and route defaults, and the console — is
implemented and covered by the tests counted above. Nothing beyond them is
promised by this version; the version is what the tests prove.

The next-horizon research — performance, lightweight deployment, stability,
hot reload, auth and the framework-agnostic seam — is in
[`RESEARCH_2027.md`](https://github.com/Bindles/iron/blob/main/RESEARCH_2027.md). It is a proposal, not a promise; none
of its targets are part of the 1.0.0 gate. The ranked card board for the next
layer is [`SUPREMACY.md`](https://github.com/Bindles/iron/blob/main/SUPREMACY.md);
Wave 1 is done, and the later waves are not. The 1.0 close board is 36 of 38
shipped (95%), with H17 and D10 open as external horizon items. The 2.0 plan —
one executable contract, two certified runtimes, agent-native by default — is
[`ROADMAP_2.0.md`](ROADMAP_2.0.md), with its 19-card board in
[`site/public/design/card-board/roadmap-2.0.json`](site/public/design/card-board/roadmap-2.0.json)
and the rendered board at `/roadmap-2.0`. The 19 cards are 16 shipped (A2-06 and
A2-08 closed on live CI at commit `f4d513c`), 0 open in Now, 1 open in Later
(A2-19 spike complete, GO-04..GO-06 shipped in-repo; canonical brief returned
404) and 2 blocked (A2-05/A2-20 need owner writes in the canonical
`Bindles/ironauth` repo, whose ADR-001 keeps passkeys out of scope for 1.x);
A2-14 is merged into A2-11 and A2-18 is deferred out of 2.0.
The 2.0 cards completed on `feat/iron-core-roundtrip`, the checks behind them
and the items still open (the external Go repo, live S3, external security
review and Go passkeys) are recorded in [`RELEASE.md`](RELEASE.md).
The long-term port program for
the batteries and host bridges is
[`LONGTERM_GOALS.md`](https://github.com/Bindles/iron/blob/main/LONGTERM_GOALS.md).

---

## Contributing

The gate:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p rust-anything -- prove .
```

A change is ready when the gate passes, the public API is additive (or the
break is argued), the new behaviour has a test that would fail without it, and
the docs say what changed — including any new limitation.

Layout of a change:

- one owner per file; a change that needs a file outside its scope is a task
  card, not a drive-by edit;
- conventions over configuration, but the convention must be readable from the
  call site;
- no new dependency without a reason stated in the change;
- no `#[allow]` to silence a lint that points at a real question;
- security defaults do not loosen silently.

`DOCTRINE.md` is the tie-breaker. `PORTING.md` is the backlog.

---

## License

MIT. See [`LICENSE`](LICENSE).

Rails, axum, tokio and rusqlite are the shoulders this stands on; none of them
endorses it.
