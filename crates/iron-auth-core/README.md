# iron-auth-core

The rules of Iron's authentication, with no HTTP framework attached.

This crate owns the parts every host shares: registration and sign-in, Argon2id
password hashing, server-side sessions and remember cookies, confirmation,
reset, unlock, magic links, TOTP and recovery codes, API tokens, CSRF, throttling,
the pages, and the typed `Principal`/`Decision` vocabulary. It talks to storage
through the `Store` and `Session` traits.

`MemoryStore` and `MemorySession` are included for tests and demos. A production
host implements the traits over its own database.

```toml
[dependencies]
iron-auth-core = "0.1"
```

Read [`AUTH_CRATES.md`](../../AUTH_CRATES.md) for where this crate sits, and
[`AUTH.md`](../../AUTH.md) for the behaviour.
