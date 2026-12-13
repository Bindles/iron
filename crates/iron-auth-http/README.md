# iron-auth-http

The HTTP rules that every auth adapter shares, without choosing a framework.

It turns the core's replies into neutral bytes: status codes, `Set-Cookie`
rendering, the four auth security headers, `HEAD` body suppression, content-type
selection, and the challenge rendering used by the passkey flows. Framework
adapters wrap this output in their own body type, so the rules live in one place
and cannot drift.

```toml
[dependencies]
iron-auth-http = "0.1"
```

The Axum adapter is a thin layer over this crate. An adapter for another
framework should use it the same way.
