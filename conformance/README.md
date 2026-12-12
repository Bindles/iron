# Auth conformance vectors

`vectors.json` is the HTTP contract suite both auth ports run. It is one file,
not one copy per port: the Rust runner and the Go runner read this path
directly, so a case cannot drift between them.

## Cases

| Case | What it proves |
|---|---|
| `login-csrf-and-bad-password` | The sign-in page, its cache and type headers, the one generic credential error, and the JSON error envelope. |
| `csrf-is-required-on-login` | A state-changing POST without a CSRF token is refused before the password is checked. |
| `ip-spray-is-throttled` | Eight failed sign-ins from one address pass, the ninth is refused. |

Every case runs on both ports. API tokens are Rust-only, so their lifecycle is
covered by the normal Rust test suite instead of a case that Go must skip. The
in-repo Go throttle keys by account and client IP; published `ironauth` v0.2.2
still keys by account only. That remains a release gap in the other repository.

## The fixture language

A case is a list of request steps with a small assertion language:

- `method`, `path`, `accept` (`html` or `json`), optional `form` or `json`;
- `csrf` and `client_ip`;
- `expect.status`, `expect.html_contains`, `expect.headers`,
  `expect.json_subset`, `expect.capture_csrf`.

It deliberately does not assert timestamp formats, raw token values or redirect
locations. A runner mounts the service at the contract's root path (`/login`,
not `/auth/login`); the Go runner rewrites the path to the handler's configured
prefix.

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

Today: both ports check the same 17 shared routes. Rust-only routes such as
account, TOTP and API tokens are covered by the Rust tests, not this file.

**Known limit.** This proves that a route exists and gives a defined answer. It
does not prove that every field, header or error shape matches; that is what
`vectors.json` is for. Google routes are not in this table because they mount
only when Google is configured, so an always-mounted request would prove the
configuration, not the route.
