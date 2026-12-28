//! Every file the CLI writes.
//!
//! Templates are plain strings with `%%PLACEHOLDER%%` markers so that generated
//! Rust can contain braces freely. Keeping the text here (rather than inline in
//! the generators) makes it reviewable and unit-testable.

use crate::cli::{Field, FieldKind};

/// The naming conventions for a resource, derived once and reused everywhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    /// `post`
    pub singular: String,
    /// `posts`
    pub plural: String,
    /// `Post`
    pub model: String,
    /// `PostsController`
    pub controller: String,
    /// `Post` (human heading)
    pub title: String,
}

impl Names {
    pub fn new(input: &str) -> Result<Names, String> {
        let base = iron::inflect::underscore(input.trim());
        if base.is_empty() || !crate::cli::is_identifier(&base) {
            return Err(format!("`{input}` is not a valid resource name"));
        }
        let singular = iron::inflect::singularize_last(&base);
        let plural = iron::inflect::pluralize_last(&singular);
        let model = iron::inflect::camelize(&singular);
        let controller = iron::inflect::controller_struct_name(&plural);
        let title = iron::inflect::titleize(&singular);
        Ok(Names {
            singular,
            plural,
            model,
            controller,
            title,
        })
    }

    /// The table name the model derive will resolve to.
    pub fn table(&self) -> String {
        iron::inflect::table_name_for_type(&self.model)
    }

    pub fn model_path(&self) -> String {
        format!("src/models/{}.rs", self.singular)
    }

    pub fn controller_path(&self) -> String {
        format!("src/controllers/{}_controller.rs", self.plural)
    }

    pub fn view_dir(&self) -> String {
        format!("views/{}", self.plural)
    }

    /// The admin resource struct's name: `PostsAdmin`.
    pub fn admin(&self) -> String {
        format!("{}Admin", iron::inflect::camelize(&self.plural))
    }
}

/// One `references` field, resolved for code generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// `post` — the name the options variable is built from.
    pub name: String,
    /// `post_id` — the column and the form field.
    pub field: String,
    /// `Post` or the path the user wrote; the generated code names this type.
    pub type_path: String,
    /// The `use` path when the generated file needs an import.
    pub import: Option<String>,
    /// The target field the select shows: `name`, `title` or `id`.
    pub label: String,
}

/// The model a reference names: `post` → `Post`.
pub fn reference_model(name: &str) -> String {
    Names::new(name)
        .map(|names| names.model)
        .unwrap_or_else(|_| iron::inflect::camelize(name))
}

/// The module a reference names: `post` → `post`.
pub fn reference_module(name: &str) -> String {
    Names::new(name)
        .map(|names| names.singular)
        .unwrap_or_else(|_| name.to_string())
}

/// The plural the options query names its records: `post` → `posts`.
pub fn reference_plural(name: &str) -> String {
    Names::new(name)
        .map(|names| names.plural)
        .unwrap_or_else(|_| iron::inflect::pluralize(name))
}

fn fill(template: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (key, value) in pairs {
        out = out.replace(key, value);
    }
    out
}

// ---------------------------------------------------------------------------
// Project scaffolding
// ---------------------------------------------------------------------------

pub fn cargo_toml(package: &str, iron_path: &str) -> String {
    // TOML basic strings treat `\` as an escape, so a Windows path has to be
    // written with forward slashes (which Windows accepts everywhere).
    let iron_path = iron_path.replace('\\', "/");
    let pairs = [("%%PACKAGE%%", package), ("%%IRON%%", iron_path.as_str())];
    fill(
        r#"[package]
name = "%%PACKAGE%%"
version = "0.1.0"
edition = "2021"

# Standalone project: never join the framework's workspace by accident.
[workspace]

[dependencies]
iron = { package = "iron-framework", path = "%%IRON%%" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
# socket2 0.6.6 does not build on Windows; pin the last good release until
# the upstream fix reaches a transitive dependency.
socket2 = "=0.6.5"
tokio = { version = "1", features = ["full"] }
"#,
        &pairs,
    )
}

pub fn main_rs(app_name: &str) -> String {
    fill(
        r#"//! The %%APP%% application.
//!
//! Run with `cargo run`; `cargo run -- console` opens the application
//! console, and `cargo run -- migrate`, `cargo run -- rollback [N]`,
//! `cargo run -- status` (every migration, `up` or `down`) and
//! `cargo run -- seed` are the database commands.

mod console;
mod controllers;
mod db;
mod migrations;
mod models;
mod routes;

use iron::prelude::*;

/// Used for log lines and the session cookie name.
const APP_NAME: &str = "%%APP%%";

#[tokio::main]
async fn main() -> Result<()> {
    // A file database keeps data across restarts. Set IRON_DATABASE to
    // use a different path; `iron smoke` uses a temporary database.
    let mut config = Config::from_env(APP_NAME);
    if config.database_path.is_none() && config.sqlite_path.is_none() {
        config = config.with_database("db/development.json");
    }
    let mut app = Application::with_config(config)?;

    routes::draw(&mut app);
    app.mount_health();
    app.add_migrations(migrations::all());

    // `cargo run -- console` is what `iron console` runs; `migrate` is what
    // `iron db:migrate` calls, `rollback [N]` and `status` are `db:rollback`
    // and `db:status`, and `seed` is what `iron db:seed` calls.
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.first().map(String::as_str) {
        Some("console") => {
            console::start(app).await?;
            return Ok(());
        }
        Some("migrate") => {
            let applied = app.migrate().await?;
            if applied.is_empty() {
                println!("Already up to date.");
            } else {
                for version in applied {
                    println!("applied {version}");
                }
            }
            return Ok(());
        }
        Some("seed") => {
            // `iron db:seed` works on a fresh app: apply pending migrations,
            // then load the idempotent seeds from src/db/seeds.rs.
            let applied = app.migrate().await?;
            for version in applied {
                println!("applied {version}");
            }
            let created = db::seeds::run(app.database()).await?;
            println!("Seed complete: {created} new reminder(s).");
            return Ok(());
        }
        Some("rollback") => {
            let steps = match arguments.get(1) {
                Some(count) => count.parse::<usize>().map_err(|_| {
                    Error::internal(format!(
                        "`{count}` is not a number of migrations; try `cargo run -- rollback 2`"
                    ))
                })?,
                None => 1,
            };
            let undone = Migrator::new(migrations::all())
                .rollback(app.database(), steps)
                .await?;
            if undone.is_empty() {
                println!("Nothing to roll back.");
            } else {
                for version in undone {
                    println!("undone {version}");
                }
            }
            return Ok(());
        }
        Some("status") => {
            let history = app.migration_status().await?;
            let all = migrations::all();
            // Rails' `db:status`: every migration, `up` or `down`, so a
            // pending one is visible before `db:migrate` runs.
            for migration in &all {
                let applied = history.iter().any(|(version, _)| version == &migration.version);
                let state = if applied { "up  " } else { "down" };
                println!("{state} {} {}", migration.version, migration.name);
            }
            // A version that ran but is no longer in the list still shows.
            for (version, name) in &history {
                if !all.iter().any(|migration| &migration.version == version) {
                    println!("up   {version} {name}");
                }
            }
            let pending = all
                .iter()
                .filter(|migration| {
                    !history
                        .iter()
                        .any(|(version, _)| version == &migration.version)
                })
                .count();
            if pending == 0 {
                println!("No pending migrations.");
            }
            return Ok(());
        }
        _ => {}
    }

    println!("{}", app.routes_listing());
    app.migrate().await?;
    app.run_default().await
}
"#,
        &[("%%APP%%", app_name)],
    )
}

/// The application console, written to `src/console.rs`.
///
/// `iron console` runs `cargo run -- console`, so this is the app side of
/// that command: it has the compiled routes, models and migrations, which
/// the CLI cannot load from outside the application. Rails' console
/// evaluates arbitrary Ruby against the app; Rust has no such interpreter,
/// so the REPL takes explicit commands instead. That is the deliberate
/// divergence, and `help` states it.
pub fn console_rs() -> String {
    r#"//! The application console: a REPL with the application loaded.
//!
//! `iron console` runs `cargo run -- console`, so this file is the app side
//! of that command: it has the compiled routes, models and migrations, which
//! the CLI cannot load from outside the application.
//!
//! Rails' console evaluates arbitrary Ruby against the app. Rust has no such
//! interpreter, so the REPL takes the explicit commands below instead: a
//! typed command is checked at compile time, and an unknown one is reported
//! rather than evaluated.

use std::io::{self, Write};

use iron::prelude::*;

/// What `help` prints.
const HELP: &str = "\
iron console — commands:
  db, database   show the adapter and its tables
  help           show this help
  migrate        run pending migrations
  quit, exit     leave the console
  routes         print the compiled route table

Rails' console evaluates Ruby expressions against the application. Rust has
no such interpreter here, so this console takes the commands above: a typed
command is checked at compile time, and an unknown one is reported instead
of being evaluated.
";

/// Read commands until `quit` or end of input.
///
/// This is a terminal command, not the server: the read blocks the async
/// main on purpose, because nothing else should run while the user is at the
/// prompt. `cargo run -- console` can therefore share the terminal with the
/// process that started it.
pub async fn start(app: Application) -> Result<()> {
    println!("iron console — type `help` for commands");
    let mut line = String::new();
    loop {
        print!("iron> ");
        io::stdout()
            .flush()
            .map_err(|error| Error::internal(format!("could not write the prompt: {error}")))?;
        line.clear();
        let read = io::stdin()
            .read_line(&mut line)
            .map_err(|error| Error::internal(format!("could not read a command: {error}")))?;
        if read == 0 {
            // End of input: leave the prompt on its own line.
            println!();
            return Ok(());
        }

        match line.trim() {
            "" => {}
            "help" => print!("{}", HELP),
            "routes" => print!("{}", app.routes_listing()),
            "migrate" => match app.migrate().await {
                Ok(applied) if applied.is_empty() => println!("Already up to date."),
                Ok(applied) => {
                    for version in applied {
                        println!("applied {version}");
                    }
                }
                Err(error) => eprintln!("migrate: {error}"),
            },
            "db" | "database" => {
                println!("{:?}", app.database());
                match app.database().tables().await {
                    Ok(tables) if tables.is_empty() => println!("  (no tables)"),
                    Ok(tables) => {
                        for table in tables {
                            println!("  {table}");
                        }
                    }
                    Err(error) => eprintln!("db: {error}"),
                }
            }
            "quit" | "exit" => return Ok(()),
            other => {
                eprintln!("unknown console command `{other}`; type `help` for commands");
            }
        }
    }
}
"#
    .to_string()
}

pub fn routes_rs() -> String {
    r#"//! Application routes.
//!
//! The equivalent of `config/routes.rb`: register controllers with
//! `resources`, or single actions with `get`/`post`/`patch`/`delete`.

use iron::prelude::*;

use crate::controllers::HomeController;

pub fn draw(app: &mut Application) {
    // iron:routes
    app.root::<HomeController>("index");
}
"#
    .to_string()
}

pub fn models_mod_rs() -> String {
    "//! Models.\n//!\n//! `iron generate model` appends to this file.\n".to_string()
}

/// `src/models/reminder.rs`, the starter model a new application ships with.
pub fn reminder_model_rs() -> String {
    r#"//! Reminder model — the starter row `iron db:seed` loads.
//!
//! Rows live in the `reminders` table. Replace this model with your own, or
//! keep it as a small example of `#[derive(iron::Model)]`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
pub struct Reminder {
    pub id: Option<i64>,
    pub title: String,
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
}
"#
    .to_string()
}

/// `src/db/mod.rs`, the database module parent of `seeds.rs`.
pub fn db_mod_rs() -> String {
    r#"//! Database helpers for this application.

pub mod seeds;
"#
    .to_string()
}

/// `src/db/seeds.rs`, the idempotent starter seed data.
pub fn seeds_rs() -> String {
    r#"//! Seed data for the application.
//!
//! `iron db:seed` runs this file through `cargo run -- seed`. Every seed is
//! idempotent: it looks up a stable key before it inserts, so a second run
//! changes nothing.

use iron::prelude::*;

use crate::models::Reminder;

/// The fixed starter rows a new application begins with.
pub const SAMPLE_REMINDERS: [(&str, &str); 2] = [
    (
        "Welcome to your new app",
        "This row was loaded by `iron db:seed`. Edit src/db/seeds.rs to add your own data.",
    ),
    (
        "Seeds are idempotent",
        "Run `iron db:seed` again: existing rows are kept and no duplicates are added.",
    ),
];

/// Apply the starter seeds. Returns the number of rows created by this run.
///
/// Add your own seeds here. Look up a stable key first, then save only the
/// missing rows, so running the command again leaves the data unchanged.
pub async fn run(db: &Database) -> Result<usize> {
    let mut created = 0;
    for (title, body) in SAMPLE_REMINDERS {
        let (mut reminder, new) = Reminder::query(db)
            .find_or_initialize_by("title", title, || Reminder {
                title: String::new(),
                body: body.to_string(),
                ..Default::default()
            })
            .await?;
        if new {
            reminder.save(db).await?;
            created += 1;
        }
    }
    Ok(created)
}
"#
    .to_string()
}

pub fn controllers_mod_rs() -> String {
    r#"//! Controllers.
//!
//! `iron generate controller` appends to this file.

pub mod home_controller;

pub use home_controller::HomeController;
"#
    .to_string()
}

pub fn migrations_mod_rs() -> String {
    r#"//! Migration registry.
//!
//! Each migration module exposes `up(&mut Schema)`. `iron generate`
//! appends new modules and entries below the markers, so keep the markers.

use iron::prelude::*;

// iron:migrations-modules

/// Every migration, in the order they should run.
pub fn all() -> Vec<Migration> {
    vec![
        // iron:migrations-list
    ]
}
"#
    .to_string()
}

pub fn home_controller_rs() -> String {
    r#"//! HomeController — the landing page.

use iron::prelude::*;

pub struct HomeController {
    pub ctx: Context,
}

#[iron::controller]
impl HomeController {
    async fn index(&mut self) -> Result<Response> {
        self.ctx.assign("title", json!(format!("Welcome to {}", APP_NAME)));
        self.ctx.render()
    }
}
"#
    .replace("APP_NAME", "crate::APP_NAME")
}

pub fn layout_erb(app_name: &str) -> String {
    fill(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title><%= controller | capitalize %> · %%APP%%</title>
  <link rel="stylesheet" href="/app.css">
</head>
<body>
  <header class="topbar">
    <a class="brand" href="/">%%APP%%</a>
    <nav>
      <a href="/">Home</a>
      <!-- iron:nav -->
    </nav>
  </header>

  <main>
    <% if flash.notice %><p class="flash notice"><%= flash.notice %></p><% end %>
    <% if flash.alert %><p class="flash alert"><%= flash.alert %></p><% end %>
    <%= yield %>
  </main>

  <footer class="footer">
    <p>Built with <a href="https://github.com/bindles/iron">iron</a>.</p>
  </footer>
</body>
</html>
"#,
        &[("%%APP%%", app_name)],
    )
}

pub fn home_index_erb(app_name: &str) -> String {
    fill(
        r#"<section class="hero">
  <p class="eyebrow">iron</p>
  <h1><%= @title %></h1>
  <p class="lede">
    This application is running on tokio and axum, with Rails' conventions
    on top: resources routing, controllers, an ActiveRecord-style ORM,
    migrations, ERB views, sessions and flash.
  </p>
  <div class="actions">
    <a class="button" href="/">Reload</a>
    <a class="button secondary" href="/app.css">View stylesheet</a>
  </div>
</section>

<section class="grid">
  <article class="card">
    <h2>Add a resource</h2>
    <p>Generate a model, controller, views and route in one command:</p>
    <pre><code>iron generate scaffold post title:string body:text</code></pre>
    <p>The route and nav link are added for you. Run <code>iron dev</code> and open <code>/posts</code>.</p>
  </article>
  <article class="card">
    <h2>Apply migrations</h2>
    <p>Migrations run on boot, or on demand:</p>
    <pre><code>cargo run -- migrate</code></pre>
  </article>
  <article class="card">
    <h2>Inspect routes</h2>
    <p>See what the router will serve:</p>
    <pre><code>iron routes</code></pre>
  </article>
</section>

<p class="muted">Application: %%APP%%</p>
"#,
        &[("%%APP%%", app_name)],
    )
}

pub fn app_css() -> String {
    r#":root {
  --ink: #1f1a16;
  --muted: #6b6157;
  --paper: #faf7f2;
  --card: #ffffff;
  --line: #e6ded2;
  --accent: #c2410c;
  --accent-ink: #ffffff;
  --notice: #e7f3e9;
  --alert: #fbe9e7;
  color-scheme: light;
}

* { box-sizing: border-box; }

body {
  margin: 0;
  min-height: 100vh;
  display: flex;
  flex-direction: column;
  background: var(--paper);
  color: var(--ink);
  font: 16px/1.6 ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif;
}

main { width: min(64rem, 100%); margin: 0 auto; padding: 2.5rem 1.5rem 4rem; flex: 1; }

a { color: var(--accent); }

.topbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 1rem;
  padding: 0.9rem 1.5rem;
  border-bottom: 1px solid var(--line);
  background: var(--card);
}

.brand { font-weight: 700; letter-spacing: -0.01em; text-decoration: none; color: var(--ink); }
.topbar nav a { margin-left: 1rem; text-decoration: none; color: var(--muted); }
.topbar nav a:hover { color: var(--ink); }

h1 { font-size: 2rem; line-height: 1.2; margin: 0 0 0.75rem; letter-spacing: -0.02em; }
h2 { font-size: 1.1rem; margin: 0 0 0.5rem; }
p { margin: 0 0 1rem; }

.hero { max-width: 44rem; margin-bottom: 3rem; }
.eyebrow { text-transform: uppercase; letter-spacing: 0.08em; font-size: 0.75rem; color: var(--accent); margin-bottom: 0.5rem; }
.lede { color: var(--muted); font-size: 1.0625rem; }

.actions { display: flex; gap: 0.75rem; flex-wrap: wrap; margin-top: 1.5rem; }

.button {
  display: inline-block;
  padding: 0.55rem 1rem;
  border-radius: 0.5rem;
  background: var(--accent);
  color: var(--accent-ink);
  text-decoration: none;
  font-weight: 600;
  border: 1px solid transparent;
}
.button.secondary { background: transparent; color: var(--ink); border-color: var(--line); }
.button:hover { filter: brightness(1.05); }

.grid { display: grid; gap: 1rem; grid-template-columns: repeat(auto-fit, minmax(16rem, 1fr)); }

.card {
  background: var(--card);
  border: 1px solid var(--line);
  border-radius: 0.75rem;
  padding: 1.25rem;
}

.card p { color: var(--muted); }

pre {
  margin: 0;
  padding: 0.75rem;
  background: #f4efe7;
  border-radius: 0.5rem;
  overflow-x: auto;
  font: 13px/1.5 ui-monospace, SFMono-Regular, Menlo, monospace;
}

code { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }

.card pre {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.page-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 1rem;
  margin-bottom: 1.5rem;
}
.page-header h1 { margin: 0; }

.table { width: 100%; border-collapse: collapse; background: var(--card); border: 1px solid var(--line); border-radius: 0.75rem; overflow: hidden; }
.table-wrap { max-width: 100%; overflow-x: auto; -webkit-overflow-scrolling: touch; }
.table th, .table td { text-align: left; padding: 0.7rem 0.9rem; border-bottom: 1px solid var(--line); vertical-align: top; }
.table th { font-size: 0.8rem; text-transform: uppercase; letter-spacing: 0.04em; color: var(--muted); background: #f6f1e9; }
.table tr:last-child td { border-bottom: 0; }
.table .actions a { margin-right: 0.75rem; text-decoration: none; }
.table .actions a:last-child { margin-right: 0; }
.inline-form { display: inline; margin: 0; }
.link-button { background: none; border: 0; padding: 0; margin-left: 0.75rem; color: var(--accent); font: inherit; cursor: pointer; text-decoration: underline; }

.empty { color: var(--muted); }

dl.record { display: grid; grid-template-columns: 12rem 1fr; gap: 0.5rem 1rem; background: var(--card); border: 1px solid var(--line); border-radius: 0.75rem; padding: 1.25rem; }
dl.record dt { color: var(--muted); font-weight: 600; }
dl.record dd { margin: 0; }

.form { display: grid; gap: 1rem; max-width: 34rem; background: var(--card); border: 1px solid var(--line); border-radius: 0.75rem; padding: 1.5rem; }
.form label { display: grid; gap: 0.35rem; font-weight: 600; font-size: 0.925rem; }
.form input[type="text"], .form input[type="number"], .form input[type="datetime-local"], .form textarea {
  font: inherit;
  padding: 0.5rem 0.6rem;
  border: 1px solid var(--line);
  border-radius: 0.45rem;
  background: #fff;
  color: var(--ink);
  width: 100%;
}
.form textarea { min-height: 7rem; resize: vertical; }
.form .check { display: flex; align-items: center; gap: 0.5rem; font-weight: 500; }

.flash { padding: 0.75rem 1rem; border-radius: 0.5rem; margin-bottom: 1.25rem; border: 1px solid var(--line); }
.flash.notice { background: var(--notice); }
.flash.alert { background: var(--alert); }

.errors { background: var(--alert); border: 1px solid #f0c6c0; border-radius: 0.5rem; padding: 0.9rem 1.1rem; margin-bottom: 1.25rem; }
.errors p { margin: 0 0 0.5rem; font-weight: 600; }
.errors ul { margin: 0; padding-left: 1.1rem; }

.footer { border-top: 1px solid var(--line); padding: 1.25rem 1.5rem; color: var(--muted); font-size: 0.875rem; }
.footer p { margin: 0; }
.muted { color: var(--muted); }

@media (max-width: 40rem) {
  main { padding: 1.5rem 1rem 2.5rem; }
  .topbar { flex-wrap: wrap; gap: 0.5rem 0.75rem; padding: 0.65rem 1rem; }
  .brand { display: inline-flex; align-items: center; min-height: 44px; min-width: 44px; }
  .topbar nav { display: flex; flex-wrap: wrap; gap: 0 0.25rem; margin-left: auto; }
  .topbar nav a { display: inline-flex; align-items: center; justify-content: center; min-height: 44px; min-width: 44px; margin-left: 0; padding: 0 0.5rem; }
  .page-header { flex-wrap: wrap; }
  .button, button { display: inline-flex; align-items: center; justify-content: center; min-height: 44px; padding: 0.6rem 1rem; }
  .link-button { display: inline-flex; align-items: center; justify-content: center; min-height: 44px; min-width: 44px; margin-left: 0; padding: 0 0.35rem; }
  .table .actions a { display: inline-flex; align-items: center; justify-content: center; min-height: 44px; min-width: 44px; padding: 0 0.35rem; margin-right: 0.25rem; }
  .table .actions a:last-child { margin-right: 0; }
  .table th, .table td { padding: 0.6rem 0.7rem; }
  dl.record { grid-template-columns: 1fr; gap: 0.15rem; padding: 1rem; }
  dl.record dt { margin-top: 0.75rem; }
  dl.record dt:first-child { margin-top: 0; }
  dl.record dd { margin-bottom: 0.5rem; overflow-wrap: anywhere; }
  .form { padding: 1rem; }
  main > p > a, .footer a { display: inline-flex; align-items: center; min-height: 40px; }
  .footer a { justify-content: center; min-width: 40px; margin: 0 -8px; }
  .footer { padding: 1rem; }
}

@media (max-width: 20rem) {
  main { padding: 1rem 0.75rem 2rem; }
  h1 { font-size: 1.6rem; }
  .topbar { padding: 0.5rem 0.75rem; }
  .topbar nav a { padding: 0 0.25rem; font-size: 0.9rem; }
  .form { padding: 0.75rem; }
  .table th, .table td { padding: 0.45rem 0.5rem; }
  dl.record { padding: 0.75rem; }
}
"#
    .to_string()
}

pub fn readme(app_name: &str) -> String {
    fill(
        r#"# %%APP%%

An application built with [iron](https://github.com/bindles/iron) — a
Rails-shaped web framework for Rust on tokio and axum.

## Run

```sh
cargo run
```

The server listens on <http://127.0.0.1:3000>. Data is stored in
`db/development.json`. For rebuild and reload on save, run `iron dev` instead.

## Console

The application has a console with its routes, database and migrations
loaded:

```sh
iron console
```

It runs `cargo run -- console` in the application, because only the
application can load its own types. Rust has no Rails-style expression
evaluator, so the console takes the commands `routes`, `db` (`database`),
`migrate`, `help` and `quit` (`exit`); type `help` inside it for the list.

## Migrations

Migrations live in `src/migrations/` and are registered in
`src/migrations/mod.rs`. They run automatically on boot, or on demand:

```sh
cargo run -- migrate
# or with the iron CLI:
iron db:migrate
```

## Seeds

`src/db/seeds.rs` loads two sample reminders. Each seed is looked up by title
before insert, so running the seed command again adds no duplicates:

```sh
cargo run -- seed
# or with the iron CLI:
iron db:seed
```

`iron db:seed` also applies pending migrations, so it works on a fresh app.
Edit `src/db/seeds.rs` to add your own seed data. Keep each seed idempotent by
checking a stable key before you insert.

## Generating code

```sh
iron generate model post title:string body:text published:boolean
iron generate controller posts index show
iron generate scaffold post title:string body:text published:boolean
```

A model creates the model and its migration. A controller creates the
controller and its views, then prints the `app.resources` route line to add to
`src/routes.rs`. A scaffold creates the model, a full CRUD controller, the
views, a migration and its `app.resources` route in `src/routes.rs`
automatically, plus a nav link in the layout; if `src/routes.rs` is missing,
it prints the line to add.

## Deploy

`src/main.rs` mounts `GET /health` and `GET /ready` with `app.mount_health()`.
Generate a container definition and deploy manifest with a health check:

```sh
iron deploy:init
```

Build, boot the application on a loopback port and check `/`, `/health`,
`/ready` and one route:

```sh
iron smoke
```

`iron smoke` uses a temporary database through `IRON_DATABASE` and needs no
cloud credentials.

## Layout

```
src/main.rs            application boot
src/console.rs         application console (iron console)
src/routes.rs          route table
src/models/            #[derive(iron::Model)] structs
src/controllers/       Controller implementations
src/migrations/        timestamped schema changes
src/db/seeds.rs        idempotent seed data (iron db:seed)
src/models/reminder.rs starter Reminder model
views/                 ERB templates
views/layouts/         application layout
public/                static files
db/                    JSON database (git-ignored)
```
"#,
        &[("%%APP%%", app_name)],
    )
}

pub fn gitignore() -> String {
    "/target\n/db/*.json\n/db/*.json.tmp\n.iron/\n".to_string()
}

/// Start marker of the managed block in a generated application's `AGENTS.md`.
pub const AGENTS_START_MARKER: &str = "<!-- iron:managed:start -->";
/// End marker of the managed block in a generated application's `AGENTS.md`.
pub const AGENTS_END_MARKER: &str = "<!-- iron:managed:end -->";

/// The managed `AGENTS.md` block written by `iron new` and refreshed by
/// `iron agents sync`.
///
/// Everything between the markers is owned by the CLI. Text outside the
/// markers belongs to the application and is never changed by sync.
pub fn agents_md(app_name: &str) -> String {
    fill(
        r#"<!-- iron:managed:start -->
# AGENTS.md — %%APP%%

This block is managed by `iron agents sync`. Sync refreshes it from the iron
CLI. Edit text outside the start and end markers freely; edits inside the
markers are replaced on the next sync.

## Commands

```sh
cargo run                                  # start the app at http://127.0.0.1:3000
cargo run -- migrate                       # apply pending migrations
cargo run -- rollback [N]                  # undo the last N migrations
cargo run -- status                        # list every migration as up or down
cargo run -- seed                          # apply migrations and load idempotent seeds
cargo run -- console                       # routes, database and migrations
iron dev [--refresh]                       # build, run and reload; --refresh reloads the browser
iron routes                                # static route report from src/routes.rs
iron describe --json                       # app version, routes, models, tables, auth scopes and capabilities
iron doctor                                # project, port, database, migrations, reload and battery checks
iron trace [--json]                        # latest development request trace
iron deploy:init                           # write Dockerfile, .dockerignore and deploy.json
iron smoke                                 # build, boot and check /, /health, /ready and a route
iron generate scaffold NAME field:type ... # model, controller, views, migration, route and nav link
iron generate model|controller|admin|auth|auth:views|migration ...
iron destroy model|controller|scaffold|admin|migration ...
iron db:migrate | iron db:rollback [N] | iron db:status | iron db:seed
iron agents sync                           # refresh only this managed block
cargo test                                 # run the application tests
```

Migrations run on boot. `src/db/seeds.rs` is idempotent: look up a stable
key before insert so a second run adds no rows.

## Architecture

- `src/main.rs` — entry point; handles the database commands, boots the app
  and starts the server.
- `src/routes.rs` — route table (`app.root`, `app.resources`, ...). Add
  generated routes here.
- `src/controllers/` — controller structs with `#[iron::controller]`; actions
  return `Result<Response>`.
- `src/models/` — `#[derive(iron::Model)]` structs and their validations;
  `id`, `created_at` and `updated_at` are maintained by the ORM.
- `src/migrations/` — timestamped schema changes registered in
  `src/migrations/mod.rs`.
- `src/db/seeds.rs` — idempotent starter data used by `iron db:seed`.
- `src/console.rs` — the application side of `iron console`; it takes
  explicit commands, not arbitrary expressions.
- `views/` — ERB templates; `views/layouts/application.html.erb` is the layout.
- `public/` — static files served directly; `public/app.css` is the starter
  stylesheet.
- `db/` — the local database directory.
- `Cargo.toml` — application manifest; generated features add dependencies
  only when needed.

Rails conventions shape the code: plural tables, singular models, plural
controllers, resource routes and explicit validations. Strong parameters are
explicit in generated `from_params` and `apply_params` code. Validations run
in controllers because Rust has no open classes.

## Conformance rule

The shared conformance kit is the product contract. A feature table entry may
say `pass` only when both the Rust host and the Go host pass the same shared
case files with the same `cases_hash`. A pass on one runtime is not a pass.
Before you claim a feature is supported, run the shared cases on both hosts
and record the command and result. New shared behavior starts as a case file
before either host adapter changes. Do not use prose, screenshots or a
single-host test as conformance evidence.
<!-- iron:managed:end -->"#,
        &[("%%APP%%", app_name)],
    )
}

// ---------------------------------------------------------------------------
// Migrations
// ---------------------------------------------------------------------------

pub fn migration_module(version: &str, names: &Names, fields: &[Field]) -> String {
    fill(
        r#"//! Migration %%VERSION%%: create the `%%TABLE%%` table.

use iron::prelude::*;

/// Create `%%TABLE%%`.
pub fn up(schema: &mut Schema) {
    schema.create_table("%%TABLE%%", |t| {
        t.timestamps();
%%COLUMNS%%    });
%%INDEXES%%}

/// Drop `%%TABLE%%`, so `db:rollback` can undo this migration.
pub fn down(schema: &mut Schema) {
    schema.drop_table("%%TABLE%%");
}
"#,
        &[
            ("%%VERSION%%", version),
            ("%%TABLE%%", &names.table()),
            ("%%COLUMNS%%", &migration_columns(fields)),
            ("%%INDEXES%%", &migration_indexes(names, fields)),
        ],
    )
}

/// Indexes for the foreign keys a table declares.
///
/// A `references` column is read on every `belongs_to`, so it gets an index
/// in the same migration that creates the table. `drop_table` removes it.
fn migration_indexes(names: &Names, fields: &[Field]) -> String {
    let mut out = String::new();
    for field in fields {
        if field.kind == FieldKind::References {
            out.push_str(&format!(
                "    schema.add_index(\"{}\", &[\"{}\"]);\n",
                names.table(),
                field.name
            ));
        }
    }
    out
}

fn migration_columns(fields: &[Field]) -> String {
    let mut out = String::new();
    for field in fields {
        let call = match field.kind {
            FieldKind::String => format!("t.string(\"{}\", 255)", field.name),
            FieldKind::Text => format!("t.text(\"{}\")", field.name),
            FieldKind::Integer => format!("t.integer(\"{}\")", field.name),
            FieldKind::Bigint => format!("t.bigint(\"{}\")", field.name),
            FieldKind::Boolean => format!("t.boolean(\"{}\")", field.name),
            FieldKind::Float => format!("t.float(\"{}\")", field.name),
            FieldKind::Timestamp => format!("t.timestamp(\"{}\")", field.name),
            FieldKind::References => format!(
                "t.references(\"{}\")",
                field.reference.as_deref().unwrap_or(&field.name)
            ),
        };
        out.push_str(&format!("        {call};\n"));
    }
    out
}

// ---------------------------------------------------------------------------
// Models
// ---------------------------------------------------------------------------

pub fn model_rs(names: &Names, fields: &[Field], references: &[Reference]) -> String {
    fill(
        r#"//! %%TITLE%% model — generated by `iron generate`.
//!
//! Rows live in the `%%TABLE%%` table. `id` is assigned on insert and the
//! timestamps are maintained by `save`.
%%REFERENCE_NOTE%%
use serde::{Deserialize, Serialize};

%%IMPORTS%%#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
%%ATTRIBUTES%%pub struct %%MODEL%% {
    pub id: Option<i64>,
%%FIELDS%%    pub created_at: String,
    pub updated_at: String,
}

impl %%MODEL%% {
    /// Validations for this record.
    ///
    /// `save` does not validate on its own in Rust (there are no open classes to
    /// extend), so controllers call this and re-render the form when it fails.
    pub fn validate(&self) -> iron::Validation {
        iron::Validation::new()%%VALIDATIONS%%
    }

    /// Build a record from permitted request parameters.
    pub fn from_params(params: &iron::Params) -> Self {
        let mut record = Self::default();
        record.apply_params(params);
        record
    }

    /// Copy permitted parameters onto an existing record.
    ///
    /// Only the fields written here can be set from a form, which is the
    /// generated stand-in for Rails' strong parameters.
    pub fn apply_params(&mut self, params: &iron::Params) {
%%ASSIGNMENTS%%    }
}

impl iron::orm::Validate for %%MODEL%% {
    fn validate(&self) -> iron::Validation {
        %%MODEL%%::validate(self)
    }
}
"#,
        &[
            ("%%TITLE%%", &names.title),
            ("%%TABLE%%", &names.table()),
            ("%%MODEL%%", &names.model),
            ("%%FIELDS%%", &struct_fields(fields)),
            ("%%ASSIGNMENTS%%", &assignments(fields)),
            ("%%VALIDATIONS%%", &validations(fields)),
            ("%%IMPORTS%%", &model_imports(references)),
            ("%%ATTRIBUTES%%", &belongs_to_attributes(references)),
            ("%%REFERENCE_NOTE%%", &reference_note(references)),
        ],
    )
}

/// The `use` lines a generated model needs for its reference types.
fn model_imports(references: &[Reference]) -> String {
    let lines = import_lines(references);
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n\n", lines.join("\n"))
    }
}

/// The deduplicated `use` lines a generated file needs for its references.
fn import_lines(references: &[Reference]) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for reference in references {
        if let Some(import) = &reference.import {
            let line = format!("use {import};");
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
    }
    lines
}

/// The note a model with references carries; a plain model says nothing.
fn reference_note(references: &[Reference]) -> String {
    if references.is_empty() {
        String::new()
    } else {
        "//!\n//! Reference columns are nullable; a missing value becomes 0. Add a\n//! presence rule when the reference is required.\n".to_string()
    }
}

/// One `#[model(belongs_to = ...)]` per reference field.
fn belongs_to_attributes(references: &[Reference]) -> String {
    references
        .iter()
        .map(|reference| {
            format!(
                "#[model(belongs_to = \"{}:{}:{}\")]\n",
                reference.name, reference.type_path, reference.field
            )
        })
        .collect()
}

/// Presence validations for the fields a form cannot leave blank.
fn validations(fields: &[Field]) -> String {
    let mut out = String::new();
    for field in fields {
        if matches!(field.kind, FieldKind::String | FieldKind::Text) {
            out.push_str(&format!(
                "\n            .presence(\"{}\", &self.{})",
                field.name, field.name
            ));
        }
    }
    out
}

fn struct_fields(fields: &[Field]) -> String {
    let mut out = String::new();
    for field in fields {
        out.push_str(&format!(
            "    pub {}: {},\n",
            field.name,
            field.kind.rust_type()
        ));
    }
    out
}

fn assignments(fields: &[Field]) -> String {
    let mut out = String::new();
    for field in fields {
        let name = &field.name;
        let line = match field.kind {
            FieldKind::String | FieldKind::Text | FieldKind::Timestamp => {
                format!("        self.{name} = params.string(\"{name}\");\n")
            }
            FieldKind::Integer | FieldKind::Bigint | FieldKind::References => {
                format!("        self.{name} = params.i64_or(\"{name}\", 0);\n")
            }
            FieldKind::Boolean => {
                format!("        self.{name} = params.bool_field(\"{name}\");\n")
            }
            FieldKind::Float => format!(
                "        self.{name} = params.string(\"{name}\").trim().parse().unwrap_or(0.0);\n"
            ),
        };
        out.push_str(&line);
    }
    out
}

/// The same field names as bare identifiers, for `strong_params!`.
fn permitted_names(fields: &[Field]) -> String {
    fields
        .iter()
        .map(|field| field.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

// ---------------------------------------------------------------------------
// Admin
// ---------------------------------------------------------------------------

const ADMIN_HEADER: &str = r#"//! Admin resources — generated by `iron generate admin`.
//!
//! The generated route wraps each resource in `iron::auth::RequireSignIn`.
//! When the default auth scope is installed, signed-out visitors sign in first
//! and return to the admin page they asked for. Without auth, the admin stays
//! open. See the iron-admin README for custom guards and policies.

use iron_admin::AdminResource;
"#;

/// `src/admin.rs`, with its first resource.
pub fn admin_rs(names: &Names) -> String {
    format!("{}\n{}", ADMIN_HEADER, admin_impl(names))
}

/// One resource's implementation, for appending to `src/admin.rs`.
pub fn admin_impl(names: &Names) -> String {
    fill(
        r#"pub struct %%ADMIN%%;

impl AdminResource for %%ADMIN%% {
    type Model = crate::models::%%MODEL%%;

    fn resource_name() -> &'static str {
        "%%PLURAL%%"
    }

    fn label() -> String {
        "%%TITLE%%".to_string()
    }
}
"#,
        &[
            ("%%ADMIN%%", &names.admin()),
            ("%%MODEL%%", &names.model),
            ("%%PLURAL%%", &names.plural),
            ("%%TITLE%%", &names.title),
        ],
    )
}

/// The admin namespace, guarded when the default auth scope is installed.
pub fn admin_route(names: &Names) -> String {
    fill(
        r#"    // With auth installed, RequireSignIn sends signed-out visitors to sign in.
    app.routes().namespace("admin", |routes| {
        routes.resources::<iron::auth::RequireSignIn<iron_admin::AdminController<crate::models::%%MODEL%%, crate::admin::%%ADMIN%%>>>("%%PLURAL%%");
    });"#,
        &[
            ("%%MODEL%%", &names.model),
            ("%%ADMIN%%", &names.admin()),
            ("%%PLURAL%%", &names.plural),
        ],
    )
}

// ---------------------------------------------------------------------------
// Controllers
// ---------------------------------------------------------------------------

pub fn scaffold_controller_rs(names: &Names, fields: &[Field], references: &[Reference]) -> String {
    fill(
        r#"//! %%CONTROLLER%% — generated by `iron generate scaffold`.
//!
//! Full CRUD. `create` and `update` re-render the form with validation errors
//! instead of redirecting, which is what Rails' scaffold does.

use iron::prelude::*;

use crate::models::%%MODULE%%::%%MODEL%%;
%%REFERENCE_IMPORTS%%
%%OPTIONS%%pub struct %%CONTROLLER%% {
    pub ctx: Context,
}

#[iron::controller]
impl %%CONTROLLER%% {
    async fn index(&mut self) -> Result<Response> {
        let records = %%MODEL%%::query(self.ctx.db())
            .order_desc("created_at")
            .all()
            .await?;
        self.ctx.assign_json("%%PLURAL%%", &records)?;
        self.ctx.render()
    }

    async fn show(&mut self) -> Result<Response> {
        let record = %%MODEL%%::find(self.ctx.db(), self.ctx.id()?).await?;
        self.ctx.assign_json("%%SINGULAR%%", &record)?;
        self.ctx.render()
    }

    async fn new_form(&mut self) -> Result<Response> {
        self.ctx.assign_json("%%SINGULAR%%", &%%MODEL%%::default())?;
        self.ctx.assign("errors", json!([]));
%%NEW_OPTIONS%%        self.ctx.render()
    }

    async fn create(&mut self) -> Result<Response> {
        let params = strong_params!(self.ctx, %%SINGULAR%%: %%PERMITTED%%);
        let mut record = %%MODEL%%::from_params(&params);
        let validation = record.validate();
        if !validation.is_empty() {
            self.ctx.assign("errors", json!(validation.full_messages()));
            self.ctx.assign_json("%%SINGULAR%%", &record)?;
%%CREATE_OPTIONS%%            self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
            return self.ctx.render_template("%%PLURAL%%/new");
        }
        record.save(self.ctx.db()).await?;
        self.ctx.flash_mut().notice("%%TITLE%% was created.");
        let path = self
            .ctx
            .routes()
            .path_for("%%SINGULAR%%", record.id.unwrap_or_default())?;
        Ok(self.ctx.redirect_to(path))
    }

    async fn edit(&mut self) -> Result<Response> {
        let record = %%MODEL%%::find(self.ctx.db(), self.ctx.id()?).await?;
        self.ctx.assign_json("%%SINGULAR%%", &record)?;
        self.ctx.assign("errors", json!([]));
%%EDIT_OPTIONS%%        self.ctx.render()
    }

    async fn update(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let mut record = %%MODEL%%::find(self.ctx.db(), id).await?;
        let params = strong_params!(self.ctx, %%SINGULAR%%: %%PERMITTED%%);
        record.apply_params(&params);
        let validation = record.validate();
        if !validation.is_empty() {
            self.ctx.assign("errors", json!(validation.full_messages()));
            self.ctx.assign_json("%%SINGULAR%%", &record)?;
%%UPDATE_OPTIONS%%            self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
            return self.ctx.render_template("%%PLURAL%%/edit");
        }
        record.save(self.ctx.db()).await?;
        self.ctx.flash_mut().notice("%%TITLE%% was updated.");
        let path = self.ctx.routes().path_for("%%SINGULAR%%", id)?;
        Ok(self.ctx.redirect_to(path))
    }

    async fn destroy(&mut self) -> Result<Response> {
        let mut record = %%MODEL%%::find(self.ctx.db(), self.ctx.id()?).await?;
        record.destroy(self.ctx.db()).await?;
        self.ctx.flash_mut().notice("%%TITLE%% was deleted.");
        let path = self.ctx.routes().path("%%PLURAL%%")?;
        Ok(self.ctx.redirect_to(path))
    }
}
"#,
        &[
            ("%%CONTROLLER%%", &names.controller),
            ("%%MODULE%%", &names.singular),
            ("%%MODEL%%", &names.model),
            ("%%PLURAL%%", &names.plural),
            ("%%SINGULAR%%", &names.singular),
            ("%%TITLE%%", &names.title),
            ("%%PERMITTED%%", &permitted_names(fields)),
            ("%%REFERENCE_IMPORTS%%", &reference_imports(references)),
            ("%%OPTIONS%%", &option_helpers(references)),
            (
                "%%NEW_OPTIONS%%",
                &options_assignments(references, "        "),
            ),
            (
                "%%CREATE_OPTIONS%%",
                &options_assignments(references, "            "),
            ),
            (
                "%%EDIT_OPTIONS%%",
                &options_assignments(references, "        "),
            ),
            (
                "%%UPDATE_OPTIONS%%",
                &options_assignments(references, "            "),
            ),
        ],
    )
}

/// The `use` lines a generated controller needs for its reference types.
fn reference_imports(references: &[Reference]) -> String {
    import_lines(references)
        .into_iter()
        .map(|line| format!("{line}\n"))
        .collect()
}

/// One query per reference, so the form's select has its options.
fn option_helpers(references: &[Reference]) -> String {
    let mut out = String::new();
    for reference in references {
        let plural = reference_plural(&reference.name);
        let variable = &reference.name;
        let label_value = match reference.label.as_str() {
            "name" => format!("{variable}.name.as_str()"),
            "title" => format!("{variable}.title.as_str()"),
            _ => format!("{variable}.id"),
        };
        let label_note = if reference.label == "id" {
            format!(
                "/// No `name` or `title` field was found on `{}`, so the label is the id.\n",
                reference.type_path
            )
        } else {
            format!(
                "/// The label is `{}`; edit it when `{}` shows another field.\n",
                reference.label, reference.type_path
            )
        };
        out.push_str(&format!(
            "/// Options for the `{}` select.\n///\n{label_note}async fn {}_options(ctx: &Context) -> Result<Value> {{\n    let {plural} = {}::query(ctx.db()).order_asc(\"id\").all().await?;\n    Ok(json!({plural}\n        .iter()\n        .map(|{variable}| json!([{variable}.id, {label_value}]))\n        .collect::<Vec<_>>()))\n}}\n\n",
            reference.field, reference.name, reference.type_path,
        ));
    }
    out
}

/// Assign the options every form render needs, at the caller's indentation.
fn options_assignments(references: &[Reference], indent: &str) -> String {
    references
        .iter()
        .map(|reference| {
            format!(
                "{indent}self.ctx.assign_json(\"{}_options\", &{}_options(&self.ctx).await?)?;\n",
                reference.name, reference.name
            )
        })
        .collect()
}

pub fn controller_rs(names: &Names, actions: &[String]) -> String {
    let mut methods = String::new();
    let mut custom_arms = String::new();

    for action in actions {
        match action.as_str() {
            "index" | "show" | "new" | "edit" => {
                let method = if action == "new" {
                    "new_form"
                } else {
                    action.as_str()
                };
                let hint = if action == "index" {
                    "\n        // TODO: load records, for example:\n        // let records = %%MODEL%%::query(self.ctx.db()).all().await?;\n        // self.ctx.assign_json(\"%%PLURAL%%\", &records)?;\n"
                        .replace("%%MODEL%%", &names.model)
                        .replace("%%PLURAL%%", &names.plural)
                } else {
                    String::new()
                };
                let comment = if action == "show" || action == "edit" {
                    format!(
                        "\n        // TODO: let record = {}::find(self.ctx.db(), self.ctx.id()?).await?;\n        // self.ctx.assign_json(\"{}\", &record)?;\n",
                        names.model, names.singular
                    )
                } else {
                    String::new()
                };
                methods.push_str(&format!(
                    "\n    async fn {method}(&mut self) -> Result<Response> {{{hint}{comment}        self.ctx.render()\n    }}\n"
                ));
            }
            "create" | "update" | "destroy" => {
                methods.push_str(&format!(
                    "\n    async fn {action}(&mut self) -> Result<Response> {{\n        // TODO: persist the change, then redirect.\n        // self.ctx.flash_mut().notice(\"...\");\n        Ok(self.ctx.redirect_to(\"/\"))\n    }}\n"
                ));
            }
            other => {
                custom_arms.push_str(&format!("            \"{other}\" => self.ctx.render(),\n"));
            }
        }
    }

    if !custom_arms.is_empty() {
        methods.push_str(&format!(
            "\n    async fn action(&mut self, name: &str) -> Result<Response> {{\n        match name {{\n{custom_arms}            other => Err(self.unimplemented(other)),\n        }}\n    }}\n"
        ));
    }

    fill(
        r#"//! %%CONTROLLER%% — generated by `iron generate controller`.
//!
//! Actions render `%%PLURAL%%/<action>` by convention. Replace the TODOs with
//! real queries; `self.ctx.db()` is the database handle.

use iron::prelude::*;

pub struct %%CONTROLLER%% {
    pub ctx: Context,
}

#[iron::controller]
impl %%CONTROLLER%% {
%%METHODS%%}
"#,
        &[
            ("%%CONTROLLER%%", &names.controller),
            ("%%PLURAL%%", &names.plural),
            ("%%METHODS%%", &methods),
        ],
    )
}

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

pub fn index_erb(names: &Names, fields: &[Field]) -> String {
    let mut head = String::new();
    let mut cells = String::new();
    for field in fields {
        head.push_str(&format!("        <th>{}</th>\n", field.label()));
        cells.push_str(&format!(
            "          {}\n",
            index_cell(field, &names.singular)
        ));
    }

    fill(
        r#"<div class="page-header">
  <h1>%%PLURAL_TITLE%%</h1>
  <a class="button" href="<%= urls.new_%%SINGULAR%% %>">New %%SINGULAR_TITLE%%</a>
</div>

<% if @%%PLURAL%%.len > 0 %>
  <div class="table-wrap">
  <table class="table">
    <thead>
      <tr>
%%HEAD%%        <th class="actions"></th>
      </tr>
    </thead>
    <tbody>
      <% each %%SINGULAR%% in @%%PLURAL%% do %>
        <tr>
%%CELLS%%          <td class="actions">
            <a href="<%= urls.%%PLURAL%% %>/<%= %%SINGULAR%%.id %>">Show</a>
            <a href="<%= urls.%%PLURAL%% %>/<%= %%SINGULAR%%.id %>/edit">Edit</a>
            <form class="inline-form" method="post" action="<%= urls.%%PLURAL%% %>/<%= %%SINGULAR%%.id %>">
              <input type="hidden" name="_method" value="delete">
              <input type="hidden" name="authenticity_token" value="<%= csrf_token %>">
              <button class="link-button" type="submit">Delete</button>
            </form>
          </td>
        </tr>
      <% end %>
    </tbody>
  </table>
  </div>
<% else %>
  <p class="empty">No %%PLURAL%% yet. <a href="<%= urls.new_%%SINGULAR%% %>">Create the first one.</a></p>
<% end %>
"#,
        &[
            ("%%PLURAL%%", &names.plural),
            ("%%SINGULAR%%", &names.singular),
            ("%%PLURAL_TITLE%%", &iron::inflect::titleize(&names.plural)),
            ("%%SINGULAR_TITLE%%", &names.title.to_lowercase()),
            ("%%HEAD%%", &head),
            ("%%CELLS%%", &cells),
        ],
    )
}

fn index_cell(field: &Field, var: &str) -> String {
    let name = &field.name;
    match field.kind {
        FieldKind::String => format!("<td><%= {var}.{name} %></td>"),
        FieldKind::Text => format!("<td><%= truncate({var}.{name}, 60) %></td>"),
        FieldKind::Integer | FieldKind::Bigint | FieldKind::Float | FieldKind::References => {
            format!("<td><%= {var}.{name} %></td>")
        }
        FieldKind::Boolean => {
            format!("<td><% if {var}.{name} %>Yes<% else %>No<% end %></td>")
        }
        FieldKind::Timestamp => format!("<td><%= date({var}.{name}) %></td>"),
    }
}

pub fn show_erb(names: &Names, fields: &[Field]) -> String {
    let mut rows = String::new();
    for field in fields {
        rows.push_str(&format!(
            "    <dt>{}</dt>\n    <dd>{}</dd>\n",
            field.label(),
            show_value(field, &names.singular)
        ));
    }

    fill(
        r#"<div class="page-header">
  <h1>%%SINGULAR_TITLE%% #<%= @%%SINGULAR%%.id %></h1>
  <a class="button secondary" href="<%= urls.%%PLURAL%% %>">Back to %%PLURAL_TITLE%%</a>
</div>

<dl class="record">
    <dt>Id</dt>
    <dd><%= @%%SINGULAR%%.id %></dd>
%%ROWS%%    <dt>Created</dt>
    <dd><%= date(@%%SINGULAR%%.created_at) %></dd>
    <dt>Updated</dt>
    <dd><%= time_ago(@%%SINGULAR%%.updated_at) %></dd>
</dl>

<div class="actions">
  <a class="button" href="<%= urls.edit_%%SINGULAR%% %>">Edit</a>
  <form class="inline-form" method="post" action="<%= urls.%%PLURAL%% %>/<%= @%%SINGULAR%%.id %>">
    <input type="hidden" name="_method" value="delete">
    <input type="hidden" name="authenticity_token" value="<%= csrf_token %>">
    <button class="button secondary" type="submit">Delete</button>
  </form>
</div>
"#,
        &[
            ("%%PLURAL%%", &names.plural),
            ("%%SINGULAR%%", &names.singular),
            ("%%SINGULAR_TITLE%%", &names.title),
            ("%%PLURAL_TITLE%%", &iron::inflect::titleize(&names.plural)),
            ("%%ROWS%%", &rows),
        ],
    )
}

fn show_value(field: &Field, var: &str) -> String {
    let name = &field.name;
    match field.kind {
        FieldKind::Timestamp => format!("<%= date({var}.{name}) %>"),
        _ => format!("<%= {var}.{name} %>"),
    }
}

pub fn new_erb(names: &Names, references: &[Reference]) -> String {
    fill(
        r#"<div class="page-header">
  <h1>New %%SINGULAR_TITLE%%</h1>
</div>

<%= render "form", %%SINGULAR%%: @%%SINGULAR%%, form_action: urls.%%PLURAL%%, errors: errors%%OPTIONS%% %>

<p><a href="<%= urls.%%PLURAL%% %>">Back to %%PLURAL_TITLE%%</a></p>
"#,
        &[
            ("%%PLURAL%%", &names.plural),
            ("%%SINGULAR%%", &names.singular),
            ("%%SINGULAR_TITLE%%", &names.title.to_lowercase()),
            ("%%PLURAL_TITLE%%", &names.plural),
            ("%%OPTIONS%%", &render_options_args(references)),
        ],
    )
}

pub fn edit_erb(names: &Names, references: &[Reference]) -> String {
    fill(
        r#"<div class="page-header">
  <h1>Edit %%SINGULAR_TITLE%%</h1>
</div>

<%= render "form", %%SINGULAR%%: @%%SINGULAR%%, form_action: urls.%%SINGULAR%%, errors: errors%%OPTIONS%% %>

<p><a href="<%= urls.%%SINGULAR%% %>">Back to this %%SINGULAR_TITLE%%</a></p>
"#,
        &[
            ("%%SINGULAR%%", &names.singular),
            ("%%SINGULAR_TITLE%%", &names.title.to_lowercase()),
            ("%%OPTIONS%%", &render_options_args(references)),
        ],
    )
}

/// The locals the form partial needs, for the references a resource has.
fn render_options_args(references: &[Reference]) -> String {
    references
        .iter()
        .map(|reference| format!(", {}_options: {}_options", reference.name, reference.name))
        .collect()
}

pub fn form_erb(names: &Names, fields: &[Field], references: &[Reference]) -> String {
    let mut inputs = String::new();
    for field in fields {
        inputs.push_str(&form_input(names, field, references));
    }

    fill(
        r#"<% if errors.len > 0 %>
  <div class="errors">
    <p>Please fix the following:</p>
    <ul>
      <% each error in errors do %>
        <li><%= error %></li>
      <% end %>
    </ul>
  </div>
<% end %>

<form class="form" method="post" action="<%= form_action %>">
  <input type="hidden" name="authenticity_token" value="<%= csrf_token %>">
%%INPUTS%%
  <div class="actions">
    <button class="button" type="submit">Save</button>
  </div>
</form>
"#,
        &[("%%INPUTS%%", &inputs)],
    )
}

fn form_input(names: &Names, field: &Field, references: &[Reference]) -> String {
    let name = &field.name;
    let param = format!("{}[{}]", names.singular, name);
    let label = field.label();
    let value = format!("<%= {}.{} %>", names.singular, name);

    match field.kind {
        FieldKind::String => format!(
            "  <label>\n    {label}\n    <input type=\"text\" name=\"{param}\" value=\"{value}\">\n  </label>\n"
        ),
        FieldKind::Text => format!(
            "  <label>\n    {label}\n    <textarea name=\"{param}\">{value}</textarea>\n  </label>\n"
        ),
        FieldKind::References => {
            let reference = references
                .iter()
                .find(|reference| reference.field == *name)
                .expect("a references field is resolved before the form is written");
            format!(
                "  <div>\n    <%- label(\"{}\", \"{}\", \"{}\") %>\n    <%- select(\"{}\", \"{}\", {}_options, {}.{}) %>\n  </div>\n",
                names.singular,
                name,
                iron::inflect::titleize(&reference.name),
                names.singular,
                name,
                reference.name,
                names.singular,
                name,
            )
        }
        FieldKind::Integer | FieldKind::Bigint => format!(
            "  <label>\n    {label}\n    <input type=\"number\" name=\"{param}\" value=\"{value}\">\n  </label>\n"
        ),
        FieldKind::Float => format!(
            "  <label>\n    {label}\n    <input type=\"number\" step=\"any\" name=\"{param}\" value=\"{value}\">\n  </label>\n"
        ),
        FieldKind::Boolean => format!(
            "  <label class=\"check\">\n    <input type=\"checkbox\" name=\"{param}\" value=\"1\" <% if {var}.{name} %>checked<% end %>>\n    {label}\n  </label>\n",
            var = names.singular
        ),
        FieldKind::Timestamp => format!(
            "  <label>\n    {label}\n    <input type=\"datetime-local\" name=\"{param}\" value=\"{value}\">\n  </label>\n"
        ),
    }
}

/// A placeholder view for `generate controller`.
pub fn action_erb(names: &Names, action: &str) -> String {
    let heading = iron::inflect::titleize(&action.replace('_', " "));
    fill(
        r#"<div class="page-header">
  <h1>%%TITLE%% · %%HEADING%%</h1>
</div>

<p class="muted">
  Replace <code>views/%%PLURAL%%/%%ACTION%%.html.erb</code> and the matching
  action in <code>src/controllers/%%PLURAL%%_controller.rs</code>.
</p>

<p><a href="/">Back home</a></p>
"#,
        &[
            ("%%TITLE%%", &names.title),
            ("%%HEADING%%", &heading),
            ("%%PLURAL%%", &names.plural),
            ("%%ACTION%%", action),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(raw: &str) -> Field {
        Field::parse(raw).unwrap()
    }

    fn names(input: &str) -> Names {
        Names::new(input).unwrap()
    }

    #[test]
    fn names_follow_rails_conventions() {
        let post = names("post");
        assert_eq!(post.singular, "post");
        assert_eq!(post.plural, "posts");
        assert_eq!(post.model, "Post");
        assert_eq!(post.controller, "PostsController");
        assert_eq!(post.table(), "posts");

        let plural = names("categories");
        assert_eq!(plural.singular, "category");
        assert_eq!(plural.model, "Category");
        assert_eq!(plural.controller, "CategoriesController");

        let compound = names("post_comment");
        assert_eq!(compound.plural, "post_comments");
        assert_eq!(compound.model, "PostComment");
        assert_eq!(compound.controller, "PostCommentsController");
    }

    #[test]
    fn model_has_the_expected_shape() {
        let fields = vec![
            field("title:string"),
            field("body:text"),
            field("views:integer"),
            field("published:boolean"),
            field("rating:float"),
            field("author:references"),
        ];
        let references = vec![Reference {
            name: "author".to_string(),
            field: "author_id".to_string(),
            type_path: "Author".to_string(),
            import: Some("crate::models::author::Author".to_string()),
            label: "name".to_string(),
        }];
        let source = model_rs(&names("post"), &fields, &references);
        assert!(source.contains("pub struct Post {"));
        assert!(source.contains("use crate::models::author::Author;"));
        // A derive helper must follow the derive that introduces it.
        assert!(
            source.contains("iron::Model)]\n#[model(belongs_to = \"author:Author:author_id\")]")
        );
        assert!(source.contains("Reference columns are nullable"));
        assert!(source.contains("pub id: Option<i64>,"));
        assert!(source.contains("pub title: String,"));
        assert!(source.contains("pub views: i64,"));
        assert!(source.contains("pub published: bool,"));
        assert!(source.contains("pub rating: f64,"));
        assert!(source.contains("pub author_id: i64,"));
        assert!(source.contains("pub created_at: String,"));
        assert!(source.contains("self.title = params.string(\"title\");"));
        assert!(source.contains("self.published = params.bool_field(\"published\");"));
        assert!(source.contains("self.author_id = params.i64_or(\"author_id\", 0);"));
        assert!(source.contains("iron::Model"));
    }

    #[test]
    fn migration_matches_the_model() {
        let fields = vec![field("title:string"), field("author:references")];
        let source = migration_module("20261203000001", &names("post"), &fields);
        assert!(source.contains("pub fn up(schema: &mut Schema)"));
        assert!(source.contains("schema.create_table(\"posts\""));
        assert!(source.contains("t.timestamps();"));
        assert!(source.contains("t.string(\"title\", 255);"));
        assert!(source.contains("t.references(\"author\");"));
        // A foreign key is read on every `belongs_to`, so it is indexed.
        assert!(source.contains("schema.add_index(\"posts\", &[\"author_id\"]);"));
        // The scaffolded migration is reversible, like Rails' `create_table`.
        assert!(source.contains("pub fn down(schema: &mut Schema)"));
        assert!(source.contains("schema.drop_table(\"posts\");"));
    }

    #[test]
    fn scaffold_controller_implements_every_action() {
        let source = scaffold_controller_rs(&names("post"), &[field("title:string")], &[]);
        for method in [
            "async fn index",
            "async fn show",
            "async fn new_form",
            "async fn create",
            "async fn edit",
            "async fn update",
            "async fn destroy",
        ] {
            assert!(source.contains(method), "missing {method}");
        }
        assert!(source.contains("strong_params!(self.ctx, post: title)"));
        assert!(source.contains("Post::find(self.ctx.db(), self.ctx.id()?)"));
        assert!(source.contains("#[iron::controller]"));
    }

    fn post_reference() -> Reference {
        Reference {
            name: "post".to_string(),
            field: "post_id".to_string(),
            type_path: "Post".to_string(),
            import: Some("crate::models::post::Post".to_string()),
            label: "title".to_string(),
        }
    }

    #[test]
    fn a_reference_gets_its_options_query_and_every_form_render() {
        let fields = vec![field("post:references"), field("body:text")];
        let references = vec![post_reference()];
        let source = scaffold_controller_rs(&names("comment"), &fields, &references);
        assert!(source.contains("use crate::models::post::Post;"));
        assert!(source.contains("async fn post_options(ctx: &Context) -> Result<Value>"));
        assert!(
            source.contains("let posts = Post::query(ctx.db()).order_asc(\"id\").all().await?;")
        );
        assert!(source.contains("json!([post.id, post.title.as_str()])"));
        assert!(source.contains("assign_json(\"post_options\", &post_options(&self.ctx).await?)?;"));
        // new, edit, and both validation-failure branches render the form.
        assert_eq!(source.matches("assign_json(\"post_options\"").count(), 4);
    }

    #[test]
    fn a_reference_renders_a_select_and_passes_the_options_local() {
        let fields = vec![field("post:references"), field("body:text")];
        let names = names("comment");
        let references = vec![post_reference()];

        let form = form_erb(&names, &fields, &references);
        assert!(form.contains("<%- label(\"comment\", \"post_id\", \"Post\") %>"));
        assert!(
            form.contains("<%- select(\"comment\", \"post_id\", post_options, comment.post_id) %>")
        );
        assert!(!form.contains("name=\"comment[post_id]\" value="));

        let new = new_erb(&names, &references);
        assert!(new.contains("errors: errors, post_options: post_options"));
        let edit = edit_erb(&names, &references);
        assert!(edit.contains("errors: errors, post_options: post_options"));
    }

    #[test]
    fn controller_generator_handles_custom_actions() {
        let source = controller_rs(
            &names("posts"),
            &["index".to_string(), "preview".to_string()],
        );
        assert!(source.contains("async fn index"));
        assert!(source.contains("async fn action(&mut self, name: &str)"));
        assert!(source.contains("\"preview\" => self.ctx.render(),"));
        assert!(source.contains("Err(self.unimplemented(other))"));
    }

    #[test]
    fn views_reference_the_route_helpers() {
        let fields = vec![field("title:string"), field("published:boolean")];
        let names = names("post");
        let index = index_erb(&names, &fields);
        assert!(index.contains("urls.new_post"));
        assert!(index.contains("<% each post in @posts do %>"));
        assert!(index.contains("@posts.len"));

        let form = form_erb(&names, &fields, &[]);
        assert!(form.contains("name=\"post[title]\""));
        assert!(form.contains("name=\"post[published]\""));
        assert!(form.contains("name=\"authenticity_token\""));

        let show = show_erb(&names, &fields);
        assert!(show.contains("@post.id"));
    }

    #[test]
    fn scaffold_views_post_delete_forms() {
        let fields = vec![field("title:string")];
        let names = names("post");
        let index = index_erb(&names, &fields);
        let show = show_erb(&names, &fields);
        for view in [&index, &show] {
            assert!(view.contains("method=\"post\""));
            assert!(view.contains("name=\"_method\" value=\"delete\""));
            assert!(view.contains("name=\"authenticity_token\" value=\"<%= csrf_token %>\""));
            assert!(view.contains("action=\"<%= urls.posts %>/"));
        }
        assert!(index.contains("<%= post.id %>"));
        assert!(index.contains("<div class=\"table-wrap\">"));
        assert!(show.contains("<%= @post.id %>"));
        let css = app_css();
        assert!(css.contains(".inline-form"));
        assert!(css.contains(".link-button"));
        assert!(css.contains(".table-wrap { max-width: 100%; overflow-x: auto;"));
        assert!(css.contains("@media (max-width: 40rem)"));
        assert!(css.contains("@media (max-width: 20rem)"));
        assert!(css.contains("min-height: 44px"));
        assert!(
            css.contains(".card pre {\n  white-space: pre-wrap;\n  overflow-wrap: anywhere;\n}")
        );
        let layout = layout_erb("blog");
        assert!(layout.contains("<a href=\"/\">Home</a>"));
        assert!(layout.contains("<!-- iron:nav -->"));
    }

    #[test]
    fn project_templates_are_consistent() {
        let main = main_rs("blog");
        assert!(main.contains("const APP_NAME: &str = \"blog\";"));
        assert!(main.contains("Application::with_config(config)?"));
        assert!(main.contains("app.add_migrations(migrations::all());"));
        assert!(main.contains("app.mount_health();"));
        assert!(main.contains("config.database_path.is_none()"));
        assert!(main.contains("IRON_DATABASE"));
        assert!(main.contains("Some(\"migrate\")"));
        assert!(main.contains("Some(\"rollback\")"));
        assert!(main.contains("Some(\"status\")"));
        assert!(main.contains(".rollback(app.database(), steps)"));
        assert!(main.contains("mod console;"));
        assert!(main.contains("Some(\"console\")"));
        assert!(main.contains("console::start(app)"));
        assert!(main.contains("mod db;"));
        assert!(main.contains("Some(\"seed\")"));
        assert!(main.contains("db::seeds::run(app.database())"));
        assert!(main.contains("Seed complete:"));

        let seeds = seeds_rs();
        assert!(seeds.contains("pub async fn run(db: &Database) -> Result<usize>"));
        assert!(seeds.contains("find_or_initialize_by"));
        assert!(seeds.contains("reminder.save(db)"));
        assert!(seeds.contains("SAMPLE_REMINDERS"));

        let reminder = reminder_model_rs();
        assert!(reminder.contains("pub struct Reminder"));
        assert!(reminder.contains("iron::Model"));

        let generated_readme = readme("blog");
        assert!(generated_readme.contains("iron db:seed"));
        assert!(generated_readme.contains("cargo run -- seed"));
        assert!(generated_readme.contains("iron deploy:init"));
        assert!(generated_readme.contains("iron smoke"));
        assert!(generated_readme.contains("its `app.resources` route in `src/routes.rs`"));
        assert!(!generated_readme.contains("Add its route to `src/routes.rs`"));
        assert!(generated_readme.contains("run `iron dev` instead"));
        assert!(generated_readme.contains("with the iron CLI"));
        assert!(!generated_readme.contains("from the framework checkout"));
        assert!(generated_readme.contains("`db` (`database`)"));
        assert!(generated_readme.contains("A controller creates the"));
        assert!(generated_readme.contains("plus a nav link in the layout"));

        let home = home_index_erb("blog");
        assert!(home.contains("views and route in one command"));
        assert!(home.contains("Run <code>iron dev</code> and open <code>/posts</code>"));

        let agents = agents_md("blog");
        assert!(agents.contains("migration, route and nav link"));
        assert!(agents.contains("auth:views"));

        let routes = routes_rs();
        assert!(routes.contains("// iron:routes"));
        assert!(routes.contains("root::<HomeController>(\"index\")"));

        let migrations = migrations_mod_rs();
        assert!(migrations.contains("// iron:migrations-modules"));
        assert!(migrations.contains("// iron:migrations-list"));

        let console = console_rs();
        assert!(console.contains("pub async fn start(app: Application)"));
        assert!(console.contains("\"routes\" =>"));
        assert!(console.contains("\"migrate\" =>"));
        assert!(console.contains("\"db\" | \"database\" =>"));
        assert!(console.contains("\"quit\" | \"exit\" =>"));
        assert!(console.contains("unknown console command"));

        let controller = home_controller_rs();
        assert!(controller.contains("crate::APP_NAME"));
    }

    #[test]
    fn cargo_toml_writes_windows_paths_as_valid_toml() {
        let source = cargo_toml("blog", "C:\\Users\\me\\crates\\iron");
        assert!(source.contains("path = \"C:/Users/me/crates/iron\""));
        assert!(!source.contains("\\\\"));
    }

    #[test]
    fn generated_model_validates_required_text() {
        let names = Names::new("post").unwrap();
        let fields = vec![
            Field::parse("title:string").unwrap(),
            Field::parse("views:integer").unwrap(),
        ];
        let source = model_rs(&names, &fields, &[]);
        // A model with no references says nothing about reference columns.
        assert!(!source.contains("Reference columns are nullable"));
        assert!(source.contains("pub fn validate(&self) -> iron::Validation"));
        assert!(source.contains(".presence(\"title\", &self.title)"));
        assert!(!source.contains(".presence(\"views\""));
    }

    #[test]
    fn cargo_toml_points_at_the_framework() {
        let source = cargo_toml("blog", "../iron");
        assert!(source.contains("name = \"blog\""));
        assert!(source.contains("iron = { package = \"iron-framework\", path = \"../iron\" }"));
        assert!(source.contains("[workspace]"));
    }
}
