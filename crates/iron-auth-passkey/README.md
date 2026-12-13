# iron-auth-passkey

WebAuthn passkey ceremonies for Iron's auth.

It handles registration and authentication options, verifies the ceremony
response, stores credentials through its own store trait, and enforces the
last-factor and step-up guards, so a passkey can be a second factor or the only
one. The UI is not wired into the main router yet; the ceremonies are usable
from a host that supplies the pages.

```toml
[dependencies]
iron-auth-passkey = "0.1"
```

See [`AUTH_CRATES.md`](../../AUTH_CRATES.md) for the adapter map and
[`AUTH.md`](../../AUTH.md) for the rules a host must keep.
