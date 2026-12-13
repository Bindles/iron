# iron fixture server

Implements `benchmarks/frameworks/fixture/README.md` with iron's controllers,
session, CSRF check, multipart parser and SQLite ORM.

```sh
cd benchmarks/frameworks/apps/iron
cargo build --release
FIXTURE_DB=/absolute/fixture.sqlite3 PORT=4101 UPLOAD_DIR=/tmp/uploads \
  ./target/release/iron-fixture-server
```

Build from the repository root:

```sh
cargo build --release --manifest-path benchmarks/frameworks/apps/iron/Cargo.toml
```

The app does not create or seed the database. It binds `127.0.0.1:$PORT` and
serves `/health`, then the fixture routes.
