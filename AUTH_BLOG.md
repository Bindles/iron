# One auth contract, two runtimes

*December 10, 2026 · 8 minute read · updated December 13, 2026*

Authentication is the part of a product that looks finished before it is. A
login form takes an afternoon. The reset link that expires once, the session
that cannot be fixed, the second factor that a remembered browser must not
skip — those are the weeks after the demo.

Rails answered this with Devise: one shape for registration, recovery,
confirmation, lockout, remember-me, tracking and, later, a second factor. iron
started as an attempt to keep that shape in Rust. Its `auth` module became the
largest single piece of the framework.

Then the Go package asked a different question. Could the same shape live in
`net/http`, with no framework, no ORM and no Rust toolchain? The answer is
[`github.com/Bindles/ironauth`](https://github.com/Bindles/ironauth). It is not
a wrapper around the Rust code. It is a second implementation of the same
contract.

Two implementations cost more than one. They also make the contract honest.
When the same rule has to survive two languages, a hidden dependency on a Rust
trait or a Go map cannot hide for long.

## What stays the same

The user-visible surface is the contract:

- the same route names under `/auth`;
- the same HTML operations and the same JSON responses;
- the same session and remember-cookie pattern;
- the same Argon2id password rules;
- the same one-time token rules: random, expiring, single-use and hashed at
  rest;
- the same CSRF rule on every state-changing POST;
- the same account-enumeration answers;
- the same TOTP flow after a password, a magic link or Google;
- the same Google linking rules, including the refusal to adopt an existing
  password account from a matching address.

A JSON client can move between the two with little more than a base URL change.
A browser sees the same operations. An operator reads the same events in the
same order.

That is useful for a product demo because the story does not depend on which
language is on screen. The story is the flow: create an account, receive a
hashed session, recover access, add a second factor, and prove that every
one-time credential is spent once.

## What has to change

The host is different, so the seams are different.

Rust has traits, `async`, a typed ORM and axum. The auth module can use the
application's `Database` and `SessionStore` directly. `install_auth` adds the
three migrations and mounts the router in one call. A controller asks its context
for the current user. The module is part of the framework because it depends on
the framework in a way that would be artificial to hide.

Go has interfaces, `context` and `net/http`. The port cannot assume a database
or a router. It takes a `Store`, a `Mailer` and a `SessionStore`, ships a memory
store for tests and examples, and returns a `*http.ServeMux`. A production SQL
store is application code, with a schema and four concurrency rules in the
guides.

This is not a failure of portability. It is the point. The auth behavior is
portable; the host integration is not. Pretending otherwise would produce a
large compatibility layer that fits neither language.

## The bug that made the difference clear

During the final review of the Go port, one race remained: two concurrent
requests could both spend the same TOTP recovery code. The service read the
list of hashes, checked for a match, then wrote the shorter list back. Two
requests could read the same list before either wrote.

The first fix was an optional Go interface, `TOTPRecoveryConsumer`. A store
that implements it removes one digest atomically. `MemoryStore` does. A store
that does not implement it falls back to the old read-then-write, and the
documentation says so next to the interface.

The Rust version took the stronger route. Every recovery code became its own
row in `auth_tokens` with the `totp_recovery` purpose. Spending a code is one
delete of one row. There is no list to read and write. The database's atomic
delete is the whole algorithm.

The two designs are now different on purpose:

- Rust makes atomicity the only path;
- Go makes atomicity a store requirement for concurrent deployments and keeps
  the smaller user-row schema.

Both are defensible. The important part is that neither hides the cost. The Go
manual says a custom store must implement the optional interface. The Rust
manual says recovery codes are token rows. A product demo can show the
behavior; an operator can read the requirement before production.

## Why not one shared core?

Rust and Go cannot share implementation code without one of three things: a C
ABI, a network service, or code generation. Each has a cost.

A C ABI would put a foreign function boundary under every password check and
session read. A network auth service would move users and sessions out of the
application, add a hop to every request and weaken the local transaction story.
Code generation would still leave two data models and two security reviews.

Two local libraries with one behavior contract are smaller and easier to audit
than any of those. The contract is the product. The implementation belongs to
the host.

## The demo path

For a Rust demo, run:

```bash
cargo run -p auth-demo
```

Open `/auth/register`, create an account, open `/auth/account`, turn on TOTP,
sign out and sign in again. The password is accepted, then the challenge asks
for the code. Use one recovery code and watch it fail the second time. That is
the whole product in about five minutes.

For a Go demo, the [tutorial](https://ironauth-oa2pif.freebuff.site/docs/tutorial)
mounts the handler in a normal `http.ServeMux`. The same operations appear. The
difference is the code around them: a `Store` instead of an ORM, and
`context.Context` instead of `.await`.

## What the two ports do not promise

No WebAuthn or passkeys. No administrator UI. No provider table beyond Google.
No SMS or push factor. No durable session store. No security audit.

Both packages say these things in their own manuals. That is not a disclaimer
added at the end. It is the scope of the product, and knowing the scope is part
of a good demo.

## The point

A product demo should show a working auth surface, not a language argument.
The two ports make the surface easy to show in either host, and they make the
differences legible:

- Rust is the framework-native implementation: one database, one session
  store, one install call.
- Go is the standalone implementation: one handler, explicit seams, no
  framework.
- The behavior is shared. The deployment shape is not.

Choose the host you already have. Read the seam it exposes. Then demo the flow,
not the framework.

Read the [Rust vs Go comparison](AUTH_PORTS.md) for the table, the code and the
data-model differences. Read the [Rust manual](AUTH.md) or the
[Go manual](https://ironauth-oa2pif.freebuff.site/docs/readme) for the full
surface.

## Two allocations off the request path

A small entry, because small is the point. An authenticated request should not
allocate memory to decide that it is allowed.

`current_user` built a `String` from the user's session version on every call,
just to compare it with the session's copy. It now parses the session value once
and compares two integers. The scoped API-token check trimmed and lowercased the
requested scope into a fresh `String`; stored scopes are already lowercase, so it
trims a borrowed slice and compares with `eq_ignore_ascii_case`.

Measured on Linux x86_64 with the in-memory store, 2,000 samples per path:

```text
session_current_user  p50 0.56 us  p95 0.58 us
api_token_auth        p50 1.25 us  p95 1.26 us
password_sign_in      p50 17.0 ms  p95 20.6 ms
```

`current_user` moved from 0.59 µs to 0.56 µs. The token row did not move outside
noise. The honest reading: these paths were already close to the floor of what
an in-memory store can do, and the sign-in number is Argon2id doing its job. In a
database deployment the round trips dominate, and that is the next front — one
user read that also carries the TOTP state, instead of two.

No parameter was weakened to make a number smaller.

## The cheapest check is the one you do not make

Devise has a quiet trick that matters more than it looks: `current_user` is
memoized for the request. The layout, the policy and the action share one
answer. Iron now does the same, and it also stopped doing the check when no
answer is needed.

The dispatcher used to load the current user before it routed the request. The
only reason was remember-me: if the session had no user, it tried the remember
cookie. That meant two store reads, the user and the TOTP row, for a public page
that never asked who was signed in.

Now the dispatcher looks for the remember cookie first. Without one there is
nothing to resume, so it does not load the user. A public request that never
calls `current_user` performs no auth read at all. When a controller does ask,
`Context::current_user` caches the answer, and `session_mut()` clears that cache
because the session may have changed.

The check that does run also got smaller. The user and the TOTP row used to be
two store calls. `AuthStore::find_user_with_totp` now returns both; the memory
store takes one lock, and a SQL store can use one join. A store that does not
override the method keeps the old behavior.

Seven interleaved rounds in this workspace, 2,000 samples per path, median p50:

```text
                 before   after
current_user     0.73 us  0.61 us
api_token_auth   1.53 us  1.35 us
password_sign_in 16.9 ms  17.4 ms
```

That is about 16% off `current_user` and 12% off API-token auth from the
combined read alone. The sign-in difference is noise. The rest of the gain is
that many requests no longer make the load, and a request that asks twice makes
it once. Against a database store, each skipped request saves up to two round
trips.

There is no honest order-of-magnitude claim for sign-in. Argon2id is the floor,
and lowering it would make the product worse, not faster. The speed that can be
won is in the work around the hash: do less of it, and do it at most once.
