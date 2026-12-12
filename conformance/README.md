# Auth conformance vectors

`vectors.json` is the local HTTP contract suite for the Rust core. The Go port
has no conformance directory or harness in v0.2.2, so these vectors are not run
by Go today. The file stays here so a future Go harness can adopt it.

The suite covers:

- registration and the session/CSRF hand-off;
- invalid credentials and the JSON error envelope;
- the per-account and four-times-wider per-IP login budgets;
- API-token issue, list, revoke and the one-time raw value. **Rust only:** no Go
  release has API tokens, so the Go harness cannot run this case yet.

The API-token case is Rust-only and is marked as such. A future Go case must be
added only when the Go port implements it.

The fixture uses request steps with a small assertion language:

- `method`, `path`, `accept` (`html` or `json`), optional `form` or `json`;
- `csrf` and `client_ip`;
- `expect.status`, `expect.html_contains`, `expect.json_subset`,
  `expect.json_prefix`, `expect.body_not_contains`, `expect.capture_csrf`;
- `capture` maps a variable to a JSON pointer, for later `{{variable}}`
  substitution.

It deliberately does not assert timestamp formats or redirect locations.

## Run it

```sh
cd iron
cargo test -p iron-auth-core --test conformance -v
```

No Go harness exists in v0.2.2. When one is added, it should read this file
rather than keep a second copy.
