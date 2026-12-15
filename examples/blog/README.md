# The demo blog

`examples/blog` is both the framework's demonstration application and its
end-to-end integration suite. It is a small blog — posts, nested comments,
flash messages, CSRF-protected forms, a cover upload and migrations — driven
through the same pipeline a real application uses: routing → parameters →
CSRF → filters → controller → ORM → template → session. Nothing is mocked.

## Run it

From the workspace root:

```bash
cargo run -p blog
```

Open <http://127.0.0.1:3000>. Startup runs the migrations and seeds two
published posts and a comment; the seed is idempotent.

The demo also has an admin at <http://127.0.0.1:3000/admin/posts>. It is behind
a shared password (`IRON_ADMIN_PASSWORD`, default `demo`) entered at
`/admin/sign_in`. That is a demo gate, not authentication: replace it with the
application's own sign-in before deploying, because the `iron-admin` crate has
exactly none.

The default database is the checked-in JSON file,
`examples/blog/db/development.json`. Migrate it explicitly, as a deployment
task would, with:

```bash
cargo run -p blog migrate
```

### Databases

`IRON_DATABASE` selects the store without a code change:

```bash
# the default: one JSON document, written through an atomic rename
cargo run -p blog

# SQLite: real SQL, WAL when the platform supports it
IRON_DATABASE=sqlite:examples/blog/db/development.sqlite3 cargo run -p blog migrate
IRON_DATABASE=sqlite:examples/blog/db/development.sqlite3 cargo run -p blog
```

The integration tests also build the same application on the in-memory
adapter (`build_in_memory`) and on SQLite (`build_sqlite_in_memory`), and the
admin suite builds the JSON-file variant in a temporary directory. Those three
adapters therefore run the whole demo, not only the ORM's own contract tests.
PostgreSQL and MySQL are framework adapters with their own contract tests; this
demo's `Config` does not select them, and its README does not pretend otherwise.

## What it exercises

- `home#index` with counts and recent posts.
- Post CRUD behind sign-in with a `before_action`-style filter, strong
  parameters, validation errors re-rendered with a 422, flash messages and
  redirects. Only the post's author or an administrator may edit or delete it.
- A draft, scheduled, published `select`. A future date schedules a post;
  drafts and scheduled posts are private until their date. A per-post preview
  token opens one draft for sharing.
- A category `select` and a `?category=` filter; pagination keeps the filter.
- Nested comments under posts, rendered through a partial, with
  `simple_format` paragraphs and `dom_id` anchors.
- CSRF-protected forms, including a raw `button_to` delete.
- A `form_with ... do |form|` builder, so a block helper is covered by the
  end-to-end suite rather than only by a unit test.
- A cover image uploaded as `multipart/form-data`, stored through
  `iron-storage`'s `DiskService` and served back by the `cover` member route.
  PNG, JPEG, GIF and WebP are accepted; the stored type is served with
  `nosniff`, and a refused upload re-renders the form without losing the typed
  post.
- A layout with `content_for`, flash and path helpers.
- The post form's `date_field` writes a publish date, checked as a real
  calendar date on the server, and the show page formats the body with
  `simple_format`; one end-to-end test drives create, a bad date, prefill and
  clearing through the real pipeline.
- Accessible errors: `error_summary` and `field_error` helpers, and widget
  options that write `aria-invalid`, `aria-describedby`, `required` and
  `maxlength`.
- A layout that uses `stylesheet_link_tag` and `image_tag`; the cover carries
  alt text, width and height. `/feed.xml` serves the public posts as Atom.
- Migrations for posts, comments, the publish date, author, owner, category
  and preview token, iron-storage's `attachments` table and `iron::auth`'s
  user/token tables.
- Registration, sign-in, sign-out and the account pages from `iron::auth`.
- A guarded `/admin/posts` CRUD screen from `iron-admin`: an anonymous request
  and a signed-in reader both get a 403; `IRON_ADMIN_EMAIL` decides who is an
  administrator. `prepare` seeds that account with `IRON_ADMIN_PASSWORD`, so a
  visitor cannot register the address first.
- A layout with `content_for`, flash, path helpers and a locale switch.
- Two locale files loaded at boot: English is the default, and the header
  switch or `?locale=pl` puts the visit in Polish for the rest of the
  session. Numbers use Polish's one/few/many forms.
- Flash messages translated outside a render, through the engine's
  translations.
- Migrations for posts, comments and iron-storage's `attachments` table.
- A CRUD admin from `iron-admin` at `/admin/posts`: search, sort, pagination,
  show, forms, validation and delete, all server-rendered. A demo session
  filter guards it; the same create request is exercised on memory, JSON and
  SQLite in `tests/admin.rs`.

## Locales

`config/locales/en.json` and `config/locales/pl.json` are read at boot into
the view engine. English is the default. The header's **English / Polski**
switch stores the choice in the session, and `?locale=pl` does the same from
a link. The switch lists the files that loaded, so the catalog is the one
owner of the supported set. An unknown locale is ignored, so a stale link
cannot blank a page. A key that Polish does not have falls back to English.

The translation covers what a visitor reads: navigation, headings, posts
counts with Polish plural forms, relative timestamps, forms, buttons and
flash messages. Model validation messages, the cover-type refusal and the
framework's error pages stay English; they are not view strings.

## Tests

```bash
cargo test -p blog
```

The 38 blog integration tests and 8 admin end-to-end tests drive
`Application::call`; the SQLite variant runs the whole application on a real
SQL engine. To run only one end-to-end file:

```bash
cargo test -p blog --test blog
The integration tests drive `Application::call`; the SQLite variant runs the whole
application on a real SQL engine. To run only the end-to-end file:

```bash
cargo test -p blog --test blog
# the admin's own end-to-end suite:
cargo test -p blog --test admin
```

## Layout

```text
examples/blog/
  src/            models, controllers, admin, routes, migrations, seed
  src/            models, controllers, routes, admin, migrations, seed
  views/          layouts, posts, comments, home
  config/locales/ English and Polish messages, loaded at boot
  db/             the checked-in JSON database
  public/         the stylesheet and static assets
  tests/blog.rs   the end-to-end suite
  tests/admin.rs  the guarded admin on memory, JSON and SQLite
  tests/admin.rs  the admin's pipeline and three-adapter suite
```

## Configuration

| Variable | Effect |
|---|---|
| `IRON_DATABASE` | `sqlite:path` or a JSON path; unset uses the app's checked-in `examples/blog/db/development.json` |
| `PORT` / `HOST` | the listen address, `3000` on `127.0.0.1` by default |
| `IRON_ENV` | `development`, `test` or `production` |
| `IRON_ADMIN_PASSWORD` | the demo admin's shared password; `demo` when unset |
| `IRON_MAX_BODY_BYTES` | the request-body cap (8 MiB by default) |
| `IRON_ADMIN_EMAIL` | the account allowed into `/admin/posts` (default `admin@example.com`) |
| `IRON_ADMIN_PASSWORD` | the password `prepare` gives the seeded admin (default `admin-password-15`; change it outside the demo) |

The framework-level variables and their defaults are in
[`Config::from_env`](../../crates/iron/src/config.rs).

See the root [`README.md`](../../README.md) for the framework, and
[`PORTING.md`](../../PORTING.md) for the backlog.
