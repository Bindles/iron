# iron

**Rails' conventions, in Rust, on [tokio](https://tokio.rs) and [axum](https://github.com/tokio-rs/axum).**

`iron` is a web framework built around the parts of Rails that make it
productive — `resources` routing, controllers with filters, an
ActiveRecord-shaped ORM, timestamped migrations, ERB templates, flash,
sessions and CSRF — expressed in Rust and sitting on axum's HTTP stack.

```rust
// src/routes.rs
pub fn draw(app: &mut Application) {
    app.routes().root::<HomeController>("index");
    app.routes().resources::<PostsController>("posts");
    app.routes().nested_resources::<CommentsController>("posts", "comments");
}
```

```rust
// src/controllers/posts.rs
pub struct PostsController { ctx: Context }

#[iron::async_trait]
impl Controller for PostsController {
    iron::controller_context!();

    fn filters(&self) -> Vec<Filter> {
        vec![Filter::new("set_post").only(&["show", "edit", "update", "destroy"])]
    }

    async fn index(&mut self) -> Result<Response> {
        let posts = Post::query(self.ctx.db()).order_desc("created_at").all().await?;
        self.ctx.assign_json("posts", &posts)?;
        self.ctx.render()            // renders views/posts/index.html.erb
    }
}
```

```erb
<% @posts.each do |post| %>
  <a href="<%= join_path(urls.posts, post.id) %>"><%= post.title %></a>
<% end %>
```

- **Status:** 0.1.0, a working framework and a demo application, not a
  drop-in Rails replacement.
- **Tests:** 418 passing — framework, derive, CLI, demo app and prover.
- **License:** MIT.

---

## Contents

- [What this is](#what-this-is)
- [What this is not](#what-this-is-not)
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
- [Static files and the server](#static-files-and-the-server)
- [Logging and configuration](#logging-and-configuration)
- [The CLI](#the-cli)
- [The demo application](#the-demo-application)
- [Testing](#testing)
- [Proving](#proving)
- [Design decisions](#design-decisions)
- [Rails → iron](#rails--iron)
- [The porting doctrine](#the-porting-doctrine)
- [The theoretical performance model](#the-theoretical-performance-model)
- [Not implemented](#not-implemented)
- [Roadmap](#roadmap)
- [Contributing](#contributing)
- [License](#license)

---

## What this is

A convention layer for Rust web applications. It gives you:

- **A resource router** that expands `resources::<PostsController>("posts")`
  into the RESTful route set Rails generates, with path helpers, nested
  resources, namespaces, scopes and member/collection routes.
- **Controllers** as ordinary Rust types implementing a `Controller` trait,
  with filters, strong parameters, sessions, flash, CSRF and error rendering
  handled by one pipeline.
- **An ActiveRecord-shaped ORM**: `#[derive(Model)]`, chainable queries, `save`
  with timestamps, associations, eager loading, callbacks and validations, on
  three interchangeable adapters.
- **Migrations** with schema building, reversible migrations, rollback and
  status.
- **An ERB subset** with layouts, partials, `content_for`, form helpers and a
  deliberately small expression language.
- **A CLI** that generates an application, models, controllers, scaffolds and
  migrations, and runs the database commands.
- **A prover** (`rust-anything`) that reports evidence — parse, type-check,
  lint, test — about a Rust workspace, stage by stage.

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
- **Not a benchmark winner.** There is no benchmark suite, so no performance
  claim is made.
- **Not finished.** The framework is young, the surface is honest, and the
  missing pieces are written down instead of implied.

Everything here compiles, runs and is exercised by tests. The list of what is
*not* here is at the bottom of this file, and it is accurate.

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
| `class PostsController < ApplicationController` | `impl Controller for PostsController` |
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
| P6 | Storage is behind one `Adapter` contract. | The same contract test runs against memory and SQLite and compares answers. | Framework code branches on a concrete backend. |

The full ledger has ten promises, each with its cost and falsifier, and a
separate list of what is **not** promised: production readiness, MVCC, durable
file writes, streaming uploads, an audit, 1.0 and performance. See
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
cargo test  --workspace                       # 418 tests
cargo run   -p blog                           # http://127.0.0.1:3000
cargo run   -p rust-anything -- prove .       # prove the workspace, stage by stage
```

The demo app is a small blog: post CRUD with validation, nested comments,
flash messages, CSRF-protected forms, a `before_action` filter, ERB partials
and a layout, migrations, and a JSON-file database.

It runs unchanged on SQLite, because storage is behind the `Adapter` trait:

```bash
IRON_DATABASE=sqlite:db/development.sqlite3 cargo run -p blog migrate
IRON_DATABASE=sqlite:db/development.sqlite3 cargo run -p blog
```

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
```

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
    app.routes().root::<HomeController>("index");
    app.routes().resources::<PostsController>("posts");
}
```

That is eight route entries — the seven RESTful actions plus the form's
`_method` POST — and four path helpers (`posts`, `new_post`, `post`,
`edit_post`), the same set Rails' `resources` produces.

### 5. A controller

```rust
pub struct PostsController { ctx: Context }

#[iron::async_trait]
impl Controller for PostsController {
    iron::controller_context!();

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
        let params = self.ctx.permit("post", &["title", "body", "published"])?;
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
  ├─ session load (cookie → server-side session, idle check)
  │
  ├─ params: query string, form body, JSON body, path params (path wins)
  │
  ├─ Rack::MethodOverride: POST + `_method=patch|put|delete` on a member route
  │
  ├─ CSRF verification for state-changing methods
  │
  ├─ filters (before actions, `only`/`except`)
  │
  ├─ action (index/show/new/create/edit/update/destroy, or a custom method)
  │      ├─ render template, or redirect, or JSON, or head
  │      └─ `Err` → rescue_from → framework error page
  │
  ├─ session commit (flash consumed, new session cookie if needed)
  │
  └─ response + request log line
```

In-process, `Application::call(Request)` runs this exact pipeline — same axum
router, same controller, no socket. That is how the demo's integration tests
drive form submissions, flash and redirects.

### Crates

```text
crates/
  iron/            the framework
    src/http.rs          Method/Status/HeaderMap/Request/Response
    src/params.rs        nested params (`post[tags][]`), strong parameters
    src/router.rs        the `resources` DSL → axum routes, path helpers
    src/controller.rs    Controller trait, Context, filters, CSRF, dispatch
    src/application.rs   wiring, in-process `call`, axum router, server
    src/server.rs        axum ↔ iron bridge, static files, error pages
    src/session.rs       server-side sessions + CSRF tokens
    src/flash.rs         messages that survive one redirect
    src/view/            template engine (ERB subset) + helpers
    src/orm/             Model, query builder, adapters, migrations
      mod.rs             module docs and the public re-exports
      model.rs           the `Model` trait: save, find, query, destroy
      database.rs        the handle: one adapter, one writer at a time
      associations.rs    `has_many`, `has_one`, `belongs_to`, `through`, `preload`
      callbacks.rs       Rails' callback order around a write
      transaction.rs     snapshot transactions and savepoints
      validation.rs      collected validation failures, with its tests
      adapter.rs         the storage contract, and the JSON row semantics
      memory.rs          in-memory adapter (tests)
      file.rs            JSON-file adapter, atomic rewrites
      sqlite/            SQLite adapter: real SQL, schema from PRAGMA
        sql.rs           quoting, declared types, bound values, clauses
        schema.rs        `PRAGMA table_info`, `CREATE TABLE`, inference
        rows.rs          insert/find/update/select/count/delete/restore
        tests.rs          CRUD, schema round-trips, adapter agreement
      testing.rs         models, counting adapter and seed data for the tests
      tests.rs           the ORM's own tests, one file per subject
    src/inflect.rs       pluralize/singularize/camelize/underscore
    src/time.rs          RFC 3339 timestamps and strftime, no date crate
  iron-derive/     `#[derive(Model)]`
  iron-cli/        `new`, `generate`, `routes`, `db:*`
  rust-anything/        the prover: `prove`, `prove-fn`, `explain`
examples/
  blog/                 the demo application and its end-to-end tests
```

Dependencies are deliberately few: axum, tokio, serde/serde_json, rusqlite,
async-trait, percent-encoding, uuid and futures-util. There is no date
library, no template parser dependency and no ORM crate.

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
Ctrl-C. In production, templates are parsed eagerly at boot so a typo fails
before the first request.

---

## Routing

`src/routes.rs` is a function that receives the router. Every route registers a
controller type, so routing and dispatch cannot drift apart.

```rust
pub fn draw(app: &mut Application) {
    app.routes().root::<HomeController>("index");
    app.routes().resources::<PostsController>("posts");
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

HTML forms cannot send PATCH, PUT or DELETE, so the POST member route exists
for `_method`; a route whose method is not overridden reaches `update`. A
method and path may only be registered once — a duplicate is rejected with a
message that names the resource, before axum would panic.

### The DSL

```rust
app.routes().resources::<PostsController>("posts");
app.routes().resources_only::<PostsController>("posts", &["index", "show"]);
app.routes().resources_except::<PostsController>("posts", &["destroy"]);
app.routes().nested_resources::<CommentsController>("posts", "comments");
app.routes().member_route::<PostsController>("posts", "preview", "preview");
app.routes().collection_route::<PostsController>("posts", "search", "search");
app.routes().get::<PostsController>("/about", "about");
app.routes().get_named::<PostsController>("/health", "health", "health");
app.routes().redirect("/old", "/new");
```

`only` and `except` reject a name that is not a RESTful action, because a typo
would otherwise produce a route that never matches.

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

A controller is a type implementing `Controller`. The trait supplies one method
per RESTful action, each defaulting to a 404, so a controller implements what
it serves.

```rust
pub struct PostsController { ctx: Context }

#[iron::async_trait]
impl Controller for PostsController {
    iron::controller_context!();   // `new`, `context`, `context_mut`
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

### Errors and `rescue_from`

Actions use `?`. The dispatcher converts an error into a response:

| Error | Status |
|---|---|
| `Error::bad_request` | 400 |
| `Error::unauthorized` | 401 |
| `Error::forbidden` | 403 |
| `Error::not_found` | 404 |
| `Error::conflict` | 409 |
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

### Formats

`ctx.format` reports `Html`, `Json` or `Other`, from the route suffix or the
`Accept` header. `render_json` sets `application/json`; a JSON request that
errors gets a structured JSON error body instead of an HTML page. There is no
`respond_to` block DSL beyond this.

### Strong parameters

```rust
let params = self.ctx.permit("post", &["title", "body", "published"])?;
let title = params.string("title");
let published = params.bool_field("published");
```

`Params` nests `post[title]`, `post[tags][]` and JSON bodies; a missing root is
a 400. `permit` returns a copy with only the allowed keys, so a field the form
does not own cannot be mass-assigned.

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
| Order | `order`, `order_asc`, `order_desc`, `reorder`, `reorder_asc`, `reorder_desc` |
| Window | `limit`, `offset`, `page(page, per_page)` |
| Fetch | `all`, `first`, `last`, `one`, `count`, `exists`, `count_and_all`, `find_by` |
| Projection | `pluck` |
| Aggregates | `sum`, `average`, `minimum`, `maximum` |
| Bulk | `update_all`, `delete_all` |

Queries execute when you await them; there is no lazy query object with a
hidden lifetime. Aggregates read the matching rows and compute in Rust, so they
are correct on every adapter at the cost of not using SQL's aggregate functions
for now.

### Associations

```rust
let comments = db.has_many::<Comment>("post_id", post_id).await?;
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

What is **not** here: `where` on an association, eager loading of a `through`
association for many parents, and `belongs_to` preloading. `has_one` reads the
first child by id — it does not enforce uniqueness.

### Callbacks

The eight Rails hooks run around a write in Rails' order:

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

`Validation` collects `presence`, `length_min`/`length_max`/`length_in`,
`numeric` (and `only_integer`, `greater_than`, `greater_than_or_equal_to`,
`less_than`, `less_than_or_equal_to`), `inclusion`, `exclusion`, `format` (a
predicate, not a regex) and `confirmation`. The `Validation` it returns is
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

`Schema` supports `create_table`, `drop_table`, `add_column`, `remove_column`
and `rename_column`. `remove_column` and `rename_column` rebuild the table
(schema + rows) through the `Adapter` contract, because the contract has no
`ALTER` for them; the cost is O(rows) and it is documented.

`TableBuilder` has `string(name, len)`, `text`, `integer`, `bigint`, `float`,
`boolean`, `timestamp`, `json`, `required_string`, `references` and
`timestamps`; column types and string lengths are enforced on write by every
adapter.

`Migrator` runs the list in version order, records applied versions in the
`_iron_migrations` table and exposes `run`, `migrate`, `rollback`,
`history`, `applied_versions`, `is_applied` and `count_where`. A migration
registered with `Migration::reversible(version, name, up, down)` can be rolled
back; one registered with `Migration::new` cannot, and rollback says so before
undoing anything.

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

This is a **snapshot transaction**: it copies the database before the closure
runs and restores that copy if the closure returns an error, rebuilding tables
from their schemas so a migration inside is undone too. It is built entirely on
the `Adapter` trait, so it works on every adapter, including ones written
later, and it restores ids exactly, so a rollback cannot leave a foreign key
pointing at a row that no longer exists.

The cost is stated plainly: a transaction copies the database, writers through
this handle are serialised (a `Model::save` or a migration outside a
transaction takes the same lock), and readers are never blocked but see
committed data only — a reader that runs during a rollback can see the database
mid-restore. That is not MVCC. On a large database, a real
`BEGIN`/`COMMIT` on a connection pool would be better; for a JSON-file
database, or any database whose size makes a copy cheap, it is exact.

Nesting is supported: a nested transaction is a savepoint. It takes its own
snapshot, restores only that snapshot when it fails, and leaves the outer
transaction running. A panic inside the closure rolls back and then resumes
unwinding, because a panic is a bug and must stay visible without leaving half
a write applied.

---

## Storage adapters

| Adapter | Backing | Use |
|---|---|---|
| `Database::memory()` | `BTreeMap`s | tests, and getting started |
| `Database::file(path)` | one JSON document | development; atomic temp file + rename |
| `Database::sqlite(path)` | SQLite | real SQL; WAL when supported |

Nothing above the trait knows which one is in use: `Model`, the query builder,
migrations, tokens and the adapter's own tests are shared. One test runs the
same operation script against the in-memory and SQLite adapters and asserts
they answer identically, and one end-to-end test runs the whole blog on
SQLite.

That equality has limits, named in `sqlite/mod.rs`'s module docs: a comparison
is SQL's comparison, so `views = '1'` is true against an integer column on
SQLite and false in memory (column affinity against JSON types); `LIKE` does
agree, because the adapter registers its own `like_matches` as an SQL function
so a pattern folds all of Unicode like every other adapter (which costs the
`LIKE` index); and SQLite enforces `NOT NULL` where the other two accept a
missing value, so a swap can turn a passing suite into a failing one —
stricter, not wrong.

The SQLite adapter binds every value as a parameter and quotes identifiers, so
a title of `'; DROP TABLE posts; --` is stored as a title; it reads schemas back
from `PRAGMA table_info`, so `t.string "title", 140` is created as
`VARCHAR(140)` and the limit comes back with it; and it does its blocking
`rusqlite` work on tokio's blocking pool instead of a reactor thread.

WAL is requested when the connection opens, but the pragma's result is not
checked: if SQLite refuses it, the adapter continues in its default journal
mode. The five-second busy timeout is best-effort too: if SQLite refuses it,
the adapter continues with the default timeout. Those are edges, not durability
guarantees.

Postgres and MySQL are not implemented. The `Adapter` trait is the seam, and
its contract is tested between two adapters; a Postgres adapter is a task card,
not a claim.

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
`number_to_currency`, `join_path`, `time_ago`, `date`, `year`, `tag`.

Markup: `link_to`, `button_to`, `form_tag`/`form_end` and field helpers
`text_field`, `text_area`, `hidden_field`, `label`, `check_box`, `select`,
`submit`.

A helper that returns markup must be printed raw — `<%- button_to(...) %>` or
`<%- text_field(...) %>` — because `<%= %>` escapes what it prints.

`form_tag` emits the CSRF token and, for a non-GET method, the hidden
`_method`. It refuses a method it does not understand rather than tunnelling a
typo into `update`. `check_box` deliberately does not emit Rails' hidden `"0"`
companion: this framework's params read a repeated scalar key as a list, so the
pair would not mean "unchecked".

There is no `form_with do |form|` yet: the engine cannot pass a block to a
helper. That is the [next structural card](#roadmap).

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

## Static files and the server

Anything in `public/` is served as-is, with the content type inferred from the
extension and `Cache-Control: public, max-age=3600`. Every static file answer
carries an `ETag` and a `Last-Modified` date, so `If-None-Match` or
`If-Modified-Since` gets `304 Not Modified` with no body — the validator is a
fingerprint of the bytes for caching, not a security token — and `HEAD` answers
like `GET` with the body dropped. A path that escapes `public/` is refused.

Unknown paths get an HTML 404 page or a JSON error object, depending on the
request. In development the page names the error; in production it does not.

`Application::run(address)` serves until Ctrl-C (`shutdown_signal` handles
SIGINT/CTRL_C). `run_default()` reads `PORT` (default 3000) and `HOST`
(default `127.0.0.1`).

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
generate migration NAME              an empty timestamped migration

routes                               print the routes declared in src/routes.rs
db:migrate                           run `cargo run -- migrate` here
db:rollback [N]                      undo the last N applied migrations (default 1)
db:status                            show every migration as up or down
```

Field types: `string`, `text`, `integer`, `bigint`, `boolean`, `float`,
`timestamp`, `references` (`author:references` → `author_id`).

A scaffolded migration is registered with `Migration::reversible` and emits a
`down`, so `db:rollback` works on a project the CLI just generated.

`iron routes` is a static scan of `src/routes.rs`: it reports what it can
see in the source, not a compiled route table.

---

## The demo application

`examples/blog` is a complete application used as the framework's integration
test:

- `home#index` with counts and recent posts;
- post CRUD with a `before_action`-style filter, strong parameters, validation
  errors re-rendered with a 422, flash messages and redirects;
- nested comments under posts, with a partial;
- CSRF-protected forms, including a raw `button_to` delete;
- a layout with `content_for`, flash and path helpers;
- migrations for posts and comments;
- a JSON-file database by default, and one end-to-end test that runs the
  whole app on SQLite.

Its 15 end-to-end tests drive `Application::call`: routing → params → CSRF →
filters → controller → ORM → template → session. Nothing is mocked. Run it with
`cargo run -p blog`, or its tests with `cargo test -p blog`.

---

## Testing

```bash
cargo test --workspace

# the framework's own suite, one subject at a time
cargo test -p iron router
cargo test -p iron orm
cargo test -p iron view
cargo test -p iron --test derive_model
cargo test -p iron-cli
cargo test -p blog
```

418 tests, including:

- **290 unit tests** across params, routing, controllers, the ORM, all three
  adapters, transactions, eager loading, migrations, the template engine,
  sessions, flash, static files, inflections and time formatting;
- **8 tests** for the code `#[derive(Model)]` generates
  (`crates/iron/tests/derive_model.rs`);
- **8 unit tests** inside the demo app (models, routes, migrations) and **15
  end-to-end tests** through the real pipeline, one running the whole app on
  SQLite;
- **38 CLI tests**, one of which generates a project with `new` + `generate
  scaffold` and runs `cargo check` on it;
- **58 tests** for the prover described below, and **one doc test**.

These counts, the route set and the storage table also appear in
[`DOCTRINE.md`](DOCTRINE.md), [`MARKETING.md`](MARKETING.md) and the site.
When one changes, change all four — the duplication is deliberate for the
launch documents, not a source of truth.

Some conventions worth knowing:

- Tests live next to their subject; the ORM's bigger suites are under
  `orm/tests/`.
- A test that claims adapter parity runs on both adapters, not one.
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
| snapshot transactions | `BEGIN`/`COMMIT` per transaction | one contract for all adapters; the cost is a copy and serialised writers |
| three adapters behind one trait | SQL everywhere | tests can be fast, and a new adapter is a real seam |
| server-side sessions | signed cookie sessions | a client cannot forge contents; the cost is a store |
| ERB subset, no dependency | a full template engine | layouts, partials, blocks and escaping are enough for the demo, and the parser is auditable |
| filters as a list + `run_filter` | `before_action :sym` lookup | Rust has no method lookup by symbol; the match arm is the honest equivalent |
| `check_box` without hidden `"0"` | Rails' pair | repeated scalar keys read as lists here; the divergence is documented |
| `form_tag` + field helpers | `form_with do \|form\|` | the engine has no helper block parameters yet; the next card fixes it |

Trade-offs we accept, stated so they can be argued with:

- More controller lines than Rails; fewer surprises.
- No dynamic finders, no `method_missing`, no open classes.
- Snapshot transactions are exact but expensive on large datasets.
- The template engine is small on purpose; complex views may want more.
- One obvious way means some edge cases are awkward rather than handled twice.

---

## Rails → iron

| Rails | iron |
|---|---|
| `resources :posts` | `app.routes().resources::<PostsController>("posts")` |
| `resources :comments` nested | `nested_resources::<CommentsController>("posts", "comments")` |
| `namespace :admin do ... end` | `namespace("admin", \|routes\| ...)` |
| `scope "/api" do ... end` | `scope("/api", \|routes\| ...)` |
| `resources :posts, only: [:index, :show]` | `resources_only::<PostsController>("posts", &["index", "show"])` |
| `resources :posts, except: [:destroy]` | `resources_except::<PostsController>("posts", &["destroy"])` |
| `get :preview, on: :member` | `member_route::<PostsController>("posts", "preview", "preview")` |
| `get :search, on: :collection` | `collection_route::<PostsController>("posts", "search", "search")` |
| `rescue_from RecordNotFound, with: :not_found` | `fn rescue_from(&mut self, error: &Error) -> Option<Response>` |
| `head :ok` | `ctx.head(Status::OK)` |
| `PostsController < ApplicationController` | `impl Controller for PostsController` |
| `params[:post][:title]` | `ctx.params.require("post")?.str("title")` |
| `params.require(:post).permit(:title)` | `ctx.permit("post", &["title"])?` |
| `before_action :set_post, only: [...]` | `fn filters()` + `run_filter(name)` |
| `Post.find(params[:id])` | `Post::find(ctx.db(), id).await?` |
| `Post.find_by(id: 3)` | `Post::query(db).find_by("id", 3).await?` |
| `Post.pluck(:title)` / `Post.sum(:views)` | `.pluck("title").await?` / `.sum("views").await?` |
| `Post.where(published: true).order(created_at: :desc)` | `Post::query(db).where_eq("published", true).order_desc("created_at").all().await?` |
| `post.save` | `post.save(ctx.db()).await?` |
| `post.comments` | `db.has_many::<Comment>("post_id", id).await?` |
| `post.author` (`has_one`) | `db.has_one::<Author>("post_id", id).await?` |
| `has_many :comments, dependent: :destroy` | `db.has_many_dependent::<Comment>("post_id", id).await?` |
| `has_and_belongs_to_many :tags` | `db.has_and_belongs_to_many::<Tag>("posts_tags", "post_id", id, "tag_id").await?` |
| `Post.all.includes(:comments)` | `db.preload::<Comment>("post_id", &ids).await?` |
| `has_many :tags, through: :taggings` | `db.has_many_through::<Tagging, Tag>("post_id", id, "tag_id").await?` |
| `Post.transaction do ... end` | `db.transaction(\|db\| async move { ... }).await?` |
| `config/database.yml` adapter | `Database::memory()`, `Database::file()`, `Database::sqlite()` |
| `db/migrate/*.rb` | `Migration::new(version, name, run_fn)`; `Migration::reversible(up, down)` + `Migrator::rollback` |
| `remove_column` / `rename_column` | `Schema::remove_column` / `Schema::rename_column` |
| `views/posts/index.html.erb` | `views/posts/index.html.erb` (same) |
| `render "form"` / layouts / `yield` | same |
| `content_for :head` | `<% content_for :head do %> … <% end %>` |
| `redirect_to post_path(post)` | `ctx.redirect_to(format!("/posts/{}", id))` |
| `flash[:notice] = "..."` | `ctx.flash_mut().notice("...")` |
| `flash.now[:notice] = "..."` | `ctx.flash_mut().now("notice", "...")` |
| `button_to "Delete", post_path(post), method: :delete` | `<%- button_to("Delete", post_path, "delete") %>` |
| `form_tag` and its fields | `<%- form_tag(...) %>`, `<%- text_field(...) %>`, … `<%- form_end() %>` |
| `protect_from_forgery` | on by default; `authenticity_token` in every form |
| `session[:user_id]` | `ctx.session_mut().set("user_id", id)` |
| `rails generate scaffold` | `iron generate scaffold` |
| `rails routes` | `app.routes_listing()` / `iron routes` |
| `rails db:migrate` / `db:rollback` / `db:status` | `iron db:migrate` / `db:rollback [N]` / `db:status` |

`form_with do |form|` has no equivalent yet; see the roadmap.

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

## The theoretical performance model

There is no benchmark suite, so there is no performance claim. The model below
is a map of where work goes, not a result: it has both signs, and a benchmark is
the first deliverable for any speed claim.

- The route table is built once, but each request clones its endpoint and route
  strings, reads the whole body, parses every parameter, and loads and clones
  the session.
- Templates are parsed once per process in production and per request in
  development, but a cached render still probes the filesystem to resolve the
  template, and a loop clones the assigns map per iteration.
- SQLite work runs on tokio's blocking pool, but each row operation reads the
  schema and prepares a statement; an update also reads the row again with a
  second `SELECT`.
- Query aggregates read matching rows and compute in Rust; they do not use SQL
  aggregate functions.
- A transaction copies the database. It is exact and O(database size), it
  serialises writers, and a reader can observe a restore.
- A static file is read and hashed in full; a large file is not streamed.

| Cost | Why it is there | Theoretical improvement | What the improvement costs |
|---|---|---|---|
| Snapshot transactions | One contract for every adapter | A native `BEGIN`/`COMMIT` and savepoints | A bigger adapter contract and crash recovery |
| Template resolution | A file can be added or renamed | Cache the resolved name | Invalidation, especially in development |
| Schema reads and the second `SELECT` | The adapter reads its schema per row operation | Cache schemas and prepared statements; use `RETURNING` | Invalidation and a higher SQLite minimum |
| Whole-file static reads | One simple response path | Stream the body; precompute the ETag | A different response API and cache invalidation |
| Eager body and params | One request object and one action-error edge | Stream the body; parse parameters lazily | A changed action contract and error timing |

**Where the model predicts an advantage:** no interpreter, no runtime method
lookup, a route table built once, and templates parsed once in production.
**Where it predicts a disadvantage:** whole-body buffering, eager parameter
parsing, a session clone, one boxed future per action, a filesystem probe per
template render, schema reads per SQLite row operation, snapshot transactions,
and whole-file static reads.

The long version, including the request equation, the layer-by-layer analysis
and the seven benchmark cards that would falsify it, is [the performance
model](DOCTRINE.md#the-performance-model).

If you need numbers, write the benchmark first; the project will not quote one
it did not run.

---

## Not implemented

Honest omissions, roughly in order of how much you would miss them:

- **Postgres and MySQL adapters.** SQLite, JSON file and in memory ship; the
  two network databases do not. `Adapter` is the seam, and its contract is
  tested between two adapters, but a Postgres adapter is not written.
- **ActionMailer, ActiveJob, ActionCable, ActiveStorage.** No mail, jobs,
  websockets or file uploads.
- **`form_with do |form|` and helper blocks.** `form_tag` and the field helpers
  work; the engine cannot pass a block to a helper yet.
- **`has_many :through` with conditions, and `belongs_to` preloading.**
  `has_many`, `has_one`, `belongs_to`, `preload`, `has_many_through`,
  `has_and_belongs_to_many` and `dependent: :destroy` as an explicit call work;
  there is no `where` on an association and no eager loading of a `through`
  association for many parents. `preload` is explicit — forgetting it is still
  an N+1.
- **Saving another record from a callback, `around_action`,
  `skip_before_action`.** A callback is synchronous with no database handle, so
  Rails' `after_create :create_profile` is done after `save` returns.
- **Database-level constraints, and MVCC.** Uniqueness and foreign keys are
  application-level only; column types and declared string lengths are the only
  schema rules enforced on write. Transactions are snapshots that serialise
  writers, not row-level isolation.
- **The rest of the query language.** No `or`, `group`, `having`, `joins`,
  `find_or_create_by`; no `change_column` or `add_index` in migrations; no
  `shallow` nesting, router constraints or defaults.
- **Dirty tracking and nested attributes.** No `changed?`, `saved_changes`,
  `update_columns` or `accepts_nested_attributes_for`.
- **Hot reloading for Rust code.** Templates reload in development; Rust needs
  a rebuild.
- **A migration generator that derives the schema from a model diff.**
  Migrations are written by hand or scaffolded from `field:type` arguments.
- **i18n, an asset pipeline, `respond_to` formats beyond HTML/JSON, streaming.**
- **A `rails console`.** The CLI has no REPL.
- **Benchmarks.** No performance claim is made.

---

## Roadmap

The next cards, in order, each with its own file ownership and acceptance tests
in [`PORTING.md`](PORTING.md):

1. **V5 — split the view engine and add helper blocks.** Parser, renderer and
   one owner of the capture state; then `form_with do |form|` with
   `form.text_field(...)`, and the blog form migrated as proof.
2. **Dirty tracking and nested attributes.** `changed?`, `saved_changes`,
   `update_columns`, `accepts_nested_attributes_for` for `has_many`.
3. **Association conditions and `belongs_to` preloading.** `where` on an
   association, and eager loading that removes the remaining N+1.
4. **Postgres adapter**, verified against a live server, behind the existing
   contract tests.
5. **ActiveJob and ActionMailer** as separate crates with an inline test
   adapter and a captured delivery.
6. **ActionCable and ActiveStorage**, after the core seams have settled.

Nothing on this list is promised by the current version; the version is what
the tests prove.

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
