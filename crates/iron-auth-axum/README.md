# iron-auth-axum

The Axum host for `iron-auth-core`.

It mounts the auth routes on an `axum::Router`, bridges `tower-sessions` to the
core's `Session` trait, and exposes the current-user helper for handlers. The
HTTP rules come from `iron-auth-http`, so this crate adds glue, not a second
copy of the protocol.

```toml
[dependencies]
iron-auth-axum = "0.1"
```

The `examples/auth-axum` crate in the workspace is a runnable demo, and the
adapter passes the same HTTP parity suite as the iron host.
