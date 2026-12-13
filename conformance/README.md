# Auth conformance vectors

`vectors.json` is the HTTP contract suite the auth ports run. This repository
holds the canonical copy; the Go repository keeps an identical copy for a
standalone checkout. Its drift test fails when the two copies differ.

## Cases

| Case | What it proves |
|---|---|
| `register-session-token-lifecycle` | Registration, the JSON session hand-off, the one-time API-token value, the owner's list, revoke and sign-out. |
| `login-csrf-and-bad-password` | The sign-in page, its cache and type headers, the one generic credential error, and the JSON error envelope. |
| `csrf-is-required-on-login` | A state-changing POST without a CSRF token is refused before the password is checked. |
| `ip-spray-is-throttled` | Eight failed sign-ins from one address pass, the ninth is refused. |

The canonical Rust core and the canonical Go module run all four cases. The
in-repo `go/` v0.1 copy is kept as the porting record and predates API tokens,
so it skips the token case and runs the other three. The in-repo Go throttle
keys by account and client IP; published `ironauth` v0.2.2 still keys by
account only. That remains a release gap.

## The fixture language

A case is a list of request steps with a small assertion language:

- `method`, `path`, `accept` (`html` or `json`), optional `form` or `json`;
- `csrf` and `client_ip`;
- `expect.status`, `expect.html_contains`, `expect.body_not_contains`,
  `expect.headers`, `expect.json_subset`, `expect.json_prefix`,
  `expect.capture_csrf`;
- `capture` maps a variable to a JSON pointer, for later `{{variable}}`
  substitution.

It asserts the raw token prefix, not the secret value, and it does not assert
timestamp formats or redirect locations. A runner mounts the service at the
contract's root path (`/login`, not `/auth/login`); the Go runners rewrite the
path to the handler's configured prefix.

## Run it

Rust, from the repository root:

```sh
cargo test -p iron-auth-core --test conformance -v
```

Go, from the repository root:

```sh
cd go
go test ./conformance -v
```

## Routes

`routes.json` is the second shared file. It lists only the public auth routes
both ports mount: the method, the path below the mount prefix, and the statuses
the route may answer. The Rust runner mounts the neutral core; the Go runner
mounts `Auth.Handler`. Each sends one unauthenticated request and asserts that
the answer is one of the declared statuses and never `404`.

```sh
cargo test -p iron-auth-core --test routes -v
cd go && go test ./auth -run TestAuthRoutes -v
```

Today: both ports check the same 17 shared routes. Routes outside the table,
such as account, TOTP and API tokens, are covered by each port's own tests.

**Known limit.** This proves that a route exists and gives a defined answer. It
does not prove that every field, header or error shape matches; that is what
`vectors.json` is for. Google routes are not in this table because they mount
only when Google is configured, so an always-mounted request would prove the
configuration, not the route.
