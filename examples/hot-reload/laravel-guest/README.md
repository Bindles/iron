# Laravel for Rust hot-reload fixture

This worker is a real [Laravel for Rust](https://laravel.com/rust) application:
`Application::configure()` builds it, `boot()` runs its providers, and
`into_router()` returns the Axum router that Laravel itself serves. The router
is exported through `hotreload-axum`, so the host owns the listener and a
rebuild swaps the whole framework application without a process restart.

The fixture is outside the main Cargo workspace on purpose: Laravel for Rust
has a higher MSRV and a much larger dependency tree than the framework crates.
It is built by `crates/hotreload/tests/laravel_guest.rs`, which is ignored by
default because the first build downloads that tree.

```console
cargo test -p hotreload-cabi --features builder,loader --test laravel_guest -- --ignored
```

`for_testing(env!("CARGO_MANIFEST_DIR"))` supplies the base path and an
in-memory configuration, so there is no `.env` file and no database. Debug mode
is on, so the test can edit `resources/views/welcome.html` and see the new
text on the next request, before any rebuild.

The `next` feature changes the rendered generation. The test builds it first,
then rebuilds without it and swaps the running host to the second generation.
