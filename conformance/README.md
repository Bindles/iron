# Auth conformance vectors

`vectors.json` is the HTTP contract suite the auth ports run. The Go repository
holds the canonical copy; this repository keeps an identical vendored copy so a
standalone Rust checkout runs. The Go drift test fails when the copies differ.

## Shared conformance kit

The shared case files live in `conformance/cases/` and follow fixture spec v7 in
`conformance/fixture/spec.json`. Read [`../CONFORMANCE.md`](../CONFORMANCE.md)
for the case format, runner contract and Go gate.

- Rust runner and fixture: `crates/iron-conformance` and `examples/conformance`
  (iron host: 82/82 core, 83/83 with `--level all`).
- Go runner and fixture:
  [`../go/conformance/README.md`](../go/conformance/README.md) (Go host: 82/82
  core, 83/83 with `--level all`; same `cases_hash`; includes the audit, flags,
  tenancy, webhooks, media and jobs adapters plus the `mail` capability).
- The shared kit covers 18 auth cases: the four core vector cases, the scoped
  auth case (`auth.scopes`) and 13 Devise-sourced cases. The legacy `vectors.json`
  has five cases, including `auth.scopes`: it passes in Rust and in the in-repo
  `go/` port; canonical `ironauth` lacks `auth.scopes` support until GSC-20.
  The legacy `vectors.json` and
  `routes.json` stay for the drift test and route table until a cleanup card
  removes them with the legacy runners; see the migration rule in
  [`../CONFORMANCE.md`](../CONFORMANCE.md).

## Cases

| Case | What it proves |
|---|---|
| `register-session-token-lifecycle` | Registration, the JSON session hand-off, the one-time API-token value, the owner's list, revoke and sign-out. |
| `login-csrf-and-bad-password` | The sign-in page, its cache and type headers, the one generic credential error, and the JSON error envelope. |
| `csrf-is-required-on-login` | A state-changing POST without a CSRF token is refused before the password is checked. |
| `ip-spray-is-throttled` | Eight failed sign-ins from one address pass, the ninth is refused. |

The 13 Devise-sourced cases under `conformance/cases/auth/` cover register
validation and duplicate email, JSON signup, reset flow and invalid or unknown
tokens, confirmation and unlock no-mail and invalid-token behavior, remember
flag on and off, the remember cookie and resume with only that cookie, and
trackable sign-in counters including a second sign-in and `last_sign_in_ip`.
They come from the Devise integration tests for registerable, recoverable,
confirmable, lockable, rememberable and trackable. AUTH-14 stays partial:
`devise_for :admins` cases are not yet ported (Go scopes now exist in the
in-repo `go/` port and the shared fixture mounts an `admin` scope at
`/admin/auth`), timeoutable is not ported because the
Rust auth core uses the system clock while the Go fixture auth uses the test
clock, positive confirm/unlock token flows are not reachable in the shared
fixture, and Go remember resume does not rotate the token like Rust.

The 14 Rails ORM-sourced cases under `conformance/cases/orm/rails_*.json` port
or adapt Rails ActiveRecord 8.1.4.1 tests for persistence, timestamps, queries,
associations and validations to the shared kit (11 direct ports and 3 documented
adaptations); the source list and gaps are in [`orm/README.md`](orm/README.md).
The O-02 second wave adds 31 direct `iron::orm` Rails tests in
`crates/iron/tests/rails_orm_port.rs` on memory and SQLite. O-02 stays partial.

Rust runs all five legacy cases; the in-repo Go port runs four (the token
lifecycle case stays skipped because the in-repo copy predates API tokens) and
now passes `auth.scopes`; the canonical `ironauth` main branch runs the four
core cases and lacks `auth.scopes` support until GSC-20. All four core cases,
the scoped auth case and the 13
Devise-sourced cases are also ported to the shared kit under
`conformance/cases/auth`. Published `ironauth`
v0.2.2 predates API tokens. The in-repo Go throttle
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
