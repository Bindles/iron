# sqlx-sqlite 0.9.1 (patched dependency range)

This is an unmodified copy of the upstream `sqlx-sqlite` 0.9.1 crate, except
for one line in `Cargo.toml`: the `libsqlite3-sys` requirement is widened from
`>=0.30.1, <0.41.0` to `>=0.30.1, <0.42.0`.

The workspace uses `rusqlite` 0.44, which requires `libsqlite3-sys` 0.41.0 (a
RustSec fix). Cargo allows only one package with `links = "sqlite3"`, so SQLx
and rusqlite must share a `libsqlite3-sys` version. The 0.41 API is compatible
with `sqlx-sqlite` 0.9.1; the root `Cargo.toml` patches it in with
`[patch.crates-io]`. Drop this copy when a released `sqlx-sqlite` accepts
`libsqlite3-sys` 0.41.
