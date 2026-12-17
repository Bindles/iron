# Auth conformance vectors

`vectors.json` is the HTTP contract suite the auth ports run. The Go repository
holds the canonical copy; this repository keeps an identical vendored copy so a
standalone Rust checkout runs. The Go drift test fails when the copies differ.

## Shared conformance kit

The shared case files live in `conformance/cases/` and follow fixture spec v4 in
`conformance/fixture/spec.json`. Read [`../CONFORMANCE.md`](../CONFORMANCE.md)
for the case format, runner contract and Go gate.

- Rust runner and fixture: `crates/iron-conformance` and `examples/conformance`
  (iron host: 46/46 core, 47/47 with `--level all`; the fixture integration test
  `iron_fixture_passes_all_shared_cases` runs the full shared suite through the
  iron host adapter).
- Go runner and fixture:
  [`../go/conformance/README.md`](../go/conformance/README.md) (Go host: 46/46
  core, 47/47 with `--level all`; same `cases_hash`; includes the audit, flags,
  tenancy, mail, jobs and trace adapters).
- The shared kit now covers all four auth cases plus shared mail, jobs and trace
  cases (two mail, two jobs and three trace cases, all core) under fixture spec
  v4. The legacy `vectors.json` and `routes.json` stay for the drift test and
  route table until a cleanup card removes them with the legacy runners; see
  the migration rule in [`../CONFORMANCE.md`](../CONFORMANCE.md).

## Cases

| Case | What it proves |
|---|---|
| `register-session-token-lifecycle` | Registration, the JSON session hand-off, the one-time API-token value, the owner's list, revoke and sign-out. |
| `login-csrf-and-bad-password` | The sign-in page, its cache and type headers, the one generic credential error, and the JSON error envelope. |
| `csrf-is-required-on-login` | A state-changing POST without a CSRF token is refused before the password is checked. |
| `ip-spray-is-throttled` | Eight failed sign-ins from one address pass, the ninth is refused. |

Rust and the `ironauth` main branch run all four cases. All four are also
ported to the shared kit under `conformance/cases/auth`. Published `ironauth`
v0.2.2 and the in-repo `go/` v0.1 copy predate API tokens; v0.1 runs the other
three. The in-repo Go throttle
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
