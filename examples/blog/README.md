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
adapter (`build_in_memory`) and on SQLite (`build_sqlite_in_memory`), so the
demo is exercised on two of the framework's adapters. The checked-in JSON file
is what `cargo run -p blog` uses, but the suite does not build a separate JSON
variant. PostgreSQL and MySQL are framework adapters with their own contract
tests; this demo's `Config` does not select them, and its README does not
pretend otherwise.

## What it exercises

- `home#index` with counts and recent posts.
- Post CRUD with a `before_action`-style filter, strong parameters, validation
  errors re-rendered with a 422, flash messages and redirects.
- Nested comments under posts, rendered through a partial.
- CSRF-protected forms, including a raw `button_to` delete.
- A `form_with ... do |form|` builder, so a block helper is covered by the
  end-to-end suite rather than only by a unit test.
- A cover image uploaded as `multipart/form-data`, stored through
  `iron-storage`'s `DiskService` and served back by the `cover` member route.
  PNG, JPEG, GIF and WebP are accepted; the stored type is served with
  `nosniff`, and a refused upload re-renders the form without losing the typed
  post.
- A layout with `content_for`, flash, path helpers and a locale switch.
- Two locale files loaded at boot: English is the default, and the header
  switch or `?locale=pl` puts the visit in Polish for the rest of the
  session. Numbers use Polish's one/few/many forms.
- Flash messages translated outside a render, through the engine's
  translations.
- Migrations for posts, comments and iron-storage's `attachments` table.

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

The integration tests drive `Application::call`; the SQLite variant runs the whole
application on a real SQL engine. To run only the end-to-end file:

```bash
cargo test -p blog --test blog
```

## Layout

```text
examples/blog/
  src/            models, controllers, routes, migrations, seed
  views/          layouts, posts, comments, home
  config/locales/ English and Polish messages, loaded at boot
  db/             the checked-in JSON database
  public/         the stylesheet and static assets
  tests/blog.rs   the end-to-end suite
```

## Configuration

| Variable | Effect |
|---|---|
| `IRON_DATABASE` | `sqlite:path` or a JSON path; unset uses the app's checked-in `examples/blog/db/development.json` |
| `PORT` / `HOST` | the listen address, `3000` on `127.0.0.1` by default |
| `IRON_ENV` | `development`, `test` or `production` |
| `IRON_MAX_BODY_BYTES` | the request-body cap (8 MiB by default) |

The framework-level variables and their defaults are in
[`Config::from_env`](../../crates/iron/src/config.rs).

See the root [`README.md`](../../README.md) for the framework, and
[`PORTING.md`](../../PORTING.md) for the backlog.
