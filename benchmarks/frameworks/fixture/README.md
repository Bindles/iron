# Fixture contract: `crud-auth-upload-v1`

All three scoreboard applications implement this one contract. The harness
prepares the database, starts the server, and measures the same five requests.

## Environment

| Variable | Meaning |
|---|---|
| `FIXTURE_DB` | Absolute path to the prepared SQLite file. |
| `PORT` | TCP port. Bind `127.0.0.1` only. |
| `UPLOAD_DIR` | Absolute directory for uploaded files. Create it if absent. |

The app must not create or seed tables. The harness reads
`benchmarks/frameworks/fixture/schema.sql` and passes a copy of the prepared
database to each server.

The seeded user is `bench@example.com` with password `fixture-password`.
The database stores the SHA-256 hex digest only:

```text
66c76b446bcb3002f4bebe35b74f7f7d4a3245190777e84273f02123a310d995
```

Each app may use its own session cookie and CSRF token format. The token is
always a hidden form field named `authenticity_token`. A successful state
change answers `303 See Other`; the harness does not follow redirects.

## Routes

### `GET /health`

Returns `200` and the body `ok`. The harness waits for this before the cold
start clock stops.

### `GET /posts`

Returns HTML with:

- the 20 posts, ordered by `posts.id`, as links to `/posts/:id`;
- a form posting to `/posts` with a hidden `authenticity_token`;
- fields `title`, `body`, and `published`.

The page is readable while signed out. It creates a session if one is needed,
so the returned cookie and token are valid for a later write after sign-in.

### `GET /posts/:id`

Returns HTML for one post: title, body, and published state. The harness uses
id `7`.

### `GET /sign-in`

Returns HTML with a form posting to `/sign-in` and a hidden
`authenticity_token`. Fields: `email`, `password`.

### `POST /sign-in`

Verifies the SHA-256 password digest and the CSRF token. On success, rotates the
session, sets the signed-in user, and answers `303` to `/posts`. A bad password
answers `422`.

### `POST /posts`

Requires the signed-in user and a valid CSRF token. Reads form fields `title`,
`body`, and `published` (`1` is true). Inserts one row and answers `303` to
`/posts`. Empty title or body answers `422`.

### `POST /uploads`

Requires the signed-in user and a valid CSRF token. Accepts
`multipart/form-data` with exactly one file part named `file`, size 1 MiB.
Writes the bytes to a file under `UPLOAD_DIR` and inserts one `uploads` row.
Answers `303` to `/posts`.

## Database

`posts` has `id`, `title`, `body`, `published`, `created_at`, `updated_at`.
`users` has `id`, `email`, `password_hash`, `created_at`.
`uploads` has `id`, `filename`, `byte_size`, `created_at`.

SQLite runs in WAL mode. Every server gets its own copy of the same seed, so a
write in one app cannot change another app's page.
