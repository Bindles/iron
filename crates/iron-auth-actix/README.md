# iron-auth-actix

The Actix Web host for `iron-auth-core`.

It provides a native bearer-token extractor, a `FromRequest` principal, a `Next`
middleware that attaches the current user, and a challenge response. The core
does the deciding; this crate maps the result onto Actix extractors and replies.

```toml
[dependencies]
iron-auth-actix = "0.1"
```

Use it when the application already runs on Actix. The Axum host and the native
iron host cover the same rules through different seams.
