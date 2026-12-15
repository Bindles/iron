# Spec 04 — Views: a standalone `iron-view`, plus helper and form parity

Status: approved. V1–V5 are in scope.
Layer: 3 (presentation)
Depends on: 01-orm (`iron-foundation` only)
Blocks: nothing; 05-admin uses the core HTML builder, not the view engine

## Why this spec

The view layer is already an ERB subset with layouts, partials, `content_for`,
filters, form builders, assets and nine locales. It is not missing a foundation.

Two things stop it from being a view engine the ecosystem can use:

1. **It lives inside `iron`.** Rendering a template requires the Axum-based
   framework crate. An Axum, Actix or Poem app cannot use it alone.
2. **The helper and form surface is narrower than Rails.** The admin needs
   number, date, password, email and radio inputs, and the HTML helpers that
   make a page.

## Goals

- **V1** — A `iron-view` crate with no `tokio`, no `axum`, no `tower`. It depends
  on `iron-foundation` and `serde_json`.
- **V2** — `iron` re-exports it as `view`; `iron::view::ViewEngine` is the same
  type.
- **V3** — An embedded-template loader chain: disk first, then templates
  compiled into the binary. This is the seam a reusable UI (the admin, a gem-like
  crate) needs, and it costs no dependency.
- **V4** — Six helpers: `content_tag`, `image_tag`, `simple_format`, `dom_id`,
  `number_to_percentage`, `number_with_precision`.
- **V5** — Five form widgets: `number_field`, `email_field`, `password_field`,
  `date_field`, `radio_button`.
- **V6** — One example, `examples/axum-view`, that renders a page from a plain
  Axum handler.
- **V7** — The view engine stays one obvious way. New helpers extend the
  existing `call` dispatch; they do not add a second registry.

## Non-goals

- Full ERB or Ruby. The expression language stays small.
- A JavaScript client, Hotwire, Turbo or Stimulus.
- An HTML sanitizer. `simple_format` escapes its input; it does not allow HTML.
- YAML locales. JSON stays.
- Template caching invalidation beyond the current eager/lazy split.
- View components, slots, or a second block API.

## Public API

The moved engine:

```rust
use iron_view::{assigns, ViewEngine};

let engine = ViewEngine::new("views", true);
let mut data = assigns();
data.insert("title".to_string(), json!("Posts"));
let html = engine.render_layout("posts/index", Some("application"), &data)?;
```

The embedded fallback:

```rust
const ADMIN: &[(&str, &str)] = &[
    ("admin/index", include_str!("../templates/admin/index.html.erb")),
    ("layouts/admin", include_str!("../templates/layouts/admin.html.erb")),
];

let engine = ViewEngine::new("views", true).with_embedded(ADMIN);
// views/admin/index.html.erb on disk wins; otherwise the embedded one is used.
```

The helpers:

```erb
<%= content_tag("section", @body, "card") %>
<%= image_tag("/cover.png", "Cover", "cover") %>
<%= simple_format(@post.body) %>
<%= dom_id("post", @post.id) %>
<%= number_to_percentage(0.875, 1) %>
<%= number_with_precision(3.14159, 2) %>
```

The widgets:

```erb
<%= form.number_field("views", 1) %>
<%= form.email_field("author_email") %>
<%= form.password_field("password") %>
<%= form.date_field("published_on") %>
<%= form.radio_button("status", "draft") %>
```

## Cards

### V1 — Extract `iron-view`

**Files:** new `crates/iron-view/`; move `crates/iron/src/view/`;
`crates/iron/src/lib.rs`, `prelude.rs`; `crates/iron/Cargo.toml`.

**API:** `iron_view::{ViewEngine, Assigns, assigns}`, plus the `engine`,
`helpers`, `form`, `i18n` and `assets` modules. `iron` re-exports the module as
`view`.

**Tests:** the view tests move with mechanical path edits. Doctests that name
`iron` stay in `iron`; the `iron-view` doctests name `iron_view`. No assertion
changes. New: `cargo test -p iron-view`, and `cargo tree -p iron-view` has no
`tokio`, `axum` or `tower`.

**Done:** `cargo test -p iron-framework` passes with no assertion edits; `iron-view`
builds alone.

### V2 — The embedded loader chain

**Files:** `crates/iron-view/src/mod.rs`, `engine.rs`;
`crates/iron-view/src/tests/embedded.rs`.

**API:** `ViewEngine::with_embedded(&'static [(&'static str, &'static str)])`.
Resolution order: a disk file, then an embedded name. `exists`, `preload`,
`template_path` and `cached_count` account for both. `template_path` returns
`None` for an embedded template, which is honest: there is no path.

**Tests:** a disk template wins over an embedded one; an embedded template
renders when the disk is absent; a missing name still errors and names both
roots; `preload` parses embedded templates and reports the count; a partial and
a layout can be embedded.

**Done:** a crate can ship a UI as `include_str!` and an app can override any
file on disk without forking.

### V3 — Six helpers

**Files:** `crates/iron-view/src/helpers.rs`;
`crates/iron-view/src/tests/helpers.rs`.

**API and rules:**

| Helper | Output | Rule |
|---|---|---|
| `content_tag(name, content, class?)` | `<name class="...">content</name>` | name is a fixed allow-list (`div`, `section`, `article`, `header`, `footer`, `nav`, `aside`, `main`, `p`, `span`, `ul`, `ol`, `li`, `table`, `thead`, `tbody`, `tr`, `td`, `th`, `h1`–`h6`); an unknown tag is refused |
| `image_tag(src, alt?, class?)` | `<img src="..." alt="..." class="...">` | all attributes escaped; empty attributes omitted |
| `simple_format(text)` | paragraphs split on blank lines, `<br>` for a single newline | input is escaped first; no HTML passes |
| `dom_id("post", 7)` | `post_7` | the model name is slugified; a missing id is an error |
| `number_to_percentage(0.875, 1)` | `87.5%` | precision defaults to 0; the value is a ratio, not 0–100 |
| `number_with_precision(3.14159, 2)` | `3.14` | precision defaults to 2; grouping is not added |

**Tests:** each helper's exact escaped output; a script tag in the input is
escaped; `simple_format` turns `a\n\nb` into two paragraphs; an unknown tag is
refused; the helpers are reachable from a template and from `helpers::call`.

**Done:** a view can build a card, an image, formatted text, a stable DOM id and
two numbers without a new dependency.

### V4 — Five form widgets

**Files:** `crates/iron-view/src/form.rs`;
`crates/iron-view/src/tests/form.rs`.

**API and rules:**

| Method | Output | Rule |
|---|---|---|
| `number_field(field, step?)` | `<input type="number" ...>` | step defaults to `1`; a model value is used when no explicit value is given |
| `email_field(field)` | `<input type="email" ...>` | value from the model |
| `password_field(field)` | `<input type="password" ...>` | the model value is never rendered |
| `date_field(field)` | `<input type="date" ...>` | an RFC 3339 timestamp is cut to `YYYY-MM-DD` |
| `radio_button(field, value)` | `<input type="radio" name="..." value="...">` | checked when the model value equals the argument |

**Tests:** each input's name follows `object[field]`; a password never echoes a
value; a timestamp cuts to a date; a radio is checked for the matching value and
not for another; the form's multipart flag is unchanged; the names parse back
through `Params`.

**Done:** the admin can render every column type it supports, and the form
builder still has one dispatch.

### V5 — The Axum example and the docs

**Files:** new `examples/axum-view/`; `README.md`, workspace members.

**Example:** a plain Axum handler renders `views/home/index.html.erb` inside
`layouts/application.html.erb` and returns `Html<String>`. No `iron` dependency.
A test calls the handler with `oneshot` and asserts the HTML.

**Docs:** the `iron-view` README states the template subset, the escaping rule
and the embedded fallback. It links to the new example.

**Done:** `cargo test -p axum-view` passes; `cargo tree -p axum-view` has no
`iron` package.

## Exit test

```bash
cargo test -p iron-view
cargo test -p iron-framework
cargo test -p axum-view
cargo run -p rust-anything -- prove .
```

Plus the gate in `specs/README.md`. The 1,884 count moves up; no existing
assertion is edited except where V1 moves a file.

## Risks and open edges

- **`content_tag` with attributes.** The ERB expression language has no object
  literal. The third positional class argument is the honest limit; a general
  attribute map would be a second API. If you need `data-*` attributes, say so
  and we design one map syntax, not two.
- **`simple_format` is not `sanitize`.** It escapes everything. A user who wants
  raw HTML uses `<%- %>` and owns the risk, as the engine already documents.
- **`number_to_percentage` takes a ratio.** Rails takes a number and appends
  `%`; the helper here multiplies by 100 so `0.875` is `87.5%`. Name the
  divergence in the docs, or take 0–100 instead. This is a decision.
- **`date_field` cuts a timestamp.** Iron stores timestamps as RFC 3339 strings,
  so the helper takes the first 10 characters and refuses a value that is not a
  date. A real date type is a different ORM card.
- **Embedded templates are trusted.** They are compiled into the binary. Disk
  templates override them, which is the escape hatch.
