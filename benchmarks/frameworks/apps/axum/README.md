# axum fixture server

Standalone axum implementation of `crud-auth-upload-v1`.

Build:

```text
cargo build --release
```

Run (the database must already contain the fixture schema and seed):

```text
FIXTURE_DB=/path/to/fixture.sqlite3 \
PORT=4102 \
UPLOAD_DIR=/path/to/uploads \
./target/release/axum-fixture-server.exe
```

The server binds `127.0.0.1:$PORT`. It uses one rusqlite connection behind a
mutex, an in-process session map, and a random per-session CSRF token in each
form. On non-Windows platforms the binary has no `.exe` suffix.
