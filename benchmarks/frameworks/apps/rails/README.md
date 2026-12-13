# Rails fixture server

Minimal Rails 8.1.4.1 implementation of `crud-auth-upload-v1`. It uses
ActionController, ActionView, ActiveRecord, SQLite, cookies, CSRF protection
and Puma 8.2.0.

## Requirements

- Ruby 4.0.6.
- Rails components 8.1.4.1: `railties`, `actionpack`, `actionview`,
  `activerecord`, `activesupport`.
- `sqlite3` 2.10.2, `rackup` 2.3.1, `puma` 8.2.0, `nio4r` 2.7.5,
  `nokogiri` 1.19.7, `tzinfo-data`.
- `SECRET_KEY_BASE` of at least 30 characters.
- A database prepared from `benchmarks/frameworks/fixture/schema.sql`.
- A writable upload directory.

Puma was built on this Windows host with the WinLibs MinGW toolchain. The app
uses Puma's default single-process, five-thread configuration. It is not a
multi-worker cluster and it has no TLS, proxy or compression.

## Start

From this directory:

```sh
FIXTURE_DB=C:/path/to/fixture.sqlite3 \
UPLOAD_DIR=C:/path/to/uploads \
SECRET_KEY_BASE=change-this-to-a-long-random-secret \
RAILS_ENV=production \
ruby -S rackup -q -E production -s puma -o 127.0.0.1 -p 4407 config.ru
```

`GET /health` answers `ok` when the app is ready.

## Routes

| Method | Path | Result |
|---|---|---|
| GET | `/health` | `200 ok` |
| GET | `/posts` | 20 post links and a CSRF-protected create form |
| GET | `/posts/:id` | one post |
| GET | `/sign-in` | sign-in form with CSRF token |
| POST | `/sign-in` | checks the SHA-256 digest; rotates the session; `303` |
| POST | `/posts` | requires session and CSRF; inserts a post; `303` |
| POST | `/uploads` | requires session and CSRF; saves a 1 MiB file; `303` |

The seeded account is `bench@example.com` / `fixture-password`.

## Checks

The fixture was checked with curl and Nokogiri against a fresh seeded SQLite
file:

- `GET /posts` 200, token present, session cookie set.
- `GET /posts/7` 200 with `Fixture post 7`.
- `POST /sign-in` 303 with the seeded user.
- `POST /posts` 303; the row count changed from 20 to 21.
- `POST /uploads` 303; a 1,048,576-byte file and one `uploads` row exist.
- A missing or wrong CSRF token and a bad password answer 422.
