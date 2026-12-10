# One auth layer, five hosts

*December 10, 2026 · 6 minute read*

Auth is the part of a product that looks finished before it is. A login form
takes an afternoon. The reset link that works twice, the session that survives
a password change, the second factor that a remembered browser skips — those
are the weeks after the demo.

iron has a complete auth layer. It has registration, Argon2id passwords,
server-side sessions, recovery, confirmation, lockout, remember-me, tracking,
magic links, account editing and TOTP with recovery codes. It has 45 tests. The
router is Axum, so it mounts in an Axum service today.

But the service is still iron's. `Auth::new` takes iron's `Database` and iron's
`SessionStore`. A team on Axum, Actix-web, Poem or Rocket cannot use the layer
without adopting iron's storage and session model. That is the limit this
project removes.

The plan is in [the multi-framework spec](AUTH_MULTI_FRAMEWORK.md). This page is
the story of why it exists and how it will be built.

## The shape we want

One auth core. Five hosts. The host keeps its router, its session store and its
database. The auth layer keeps the rules.

```text
Axum   ─┐
Actix  ─┤
Poem   ─┼─ iron-auth-core ─ one set of rules
Rocket ─┤
iron   ─┘
```

The host writes one mount and one session layer. A store implements one trait.
The core calls that store and that session. Every adapter calls the same
`Auth::handle`.

That last sentence is the whole design. If each framework gets its own auth
logic, the product is five implementations with one name. If each framework
gets a translator around one state machine, the product is one implementation
with five doors.

## What stays the same

The user-visible contract does not move:

- the same route names under `/auth`;
- the same HTML pages and JSON responses;
- the same session and remember-cookie pattern;
- the same Argon2id rules;
- the same one-time token rules: random, expiring, single-use, hashed at rest;
- the same CSRF rule on every state-changing POST;
- the same account-enumeration answers;
- the same TOTP flow after a password, a magic link or Google;
- the same Google linking rules;
- the same 45 tests on the iron host.

A browser should not know which framework served the page. A JSON client should
not need a different field. An operator should read the same events in the same
order.

## What has to change

The host boundary moves. Today the auth service owns a database handle and a
session store. In the new shape it owns two traits:

```rust
pub trait AuthStore { /* users, tokens, TOTP */ }
pub trait Session { /* get, set, rotate, destroy */ }
```

The core owns the rules. The adapter owns the translation. The store owns the
SQL. The host owns the migration.

That is a smaller core, not a bigger one. The current `http.rs` is about 1,300
lines because it does both the auth state machine and the Axum glue. The split
puts the state machine in the core and leaves a few hundred lines of glue in
each adapter.

The split also makes the bugs visible. A token race is a store bug. A cookie
flag is a session bug. A wrong status is an adapter bug. The test suite can name
the layer that failed.

## Why the iron layer is a module

A separate `iron-auth-iron` crate would depend on `iron` for `Database` and
`SessionStore`. `iron` would then depend on that crate for `install_auth` and
`ctx.current_user()`. That is a dependency cycle.

The compatibility layer stays in `crates/iron/src/auth/`. It depends on the
core. The core does not depend on iron. The current paths, the current
signatures and the 45 tests stay.

This is the same reason the Go port is a separate implementation, not a wrapper.
A host boundary that is hidden becomes a tangle. A host boundary that is named
can be tested.

## The five hosts

**Axum** is first because the current router is already Axum. The adapter is
mostly the old glue moved behind the core. `tower-sessions` supplies the
session. The host merges one router.

**Actix-web** has its own request and response types and its own session
middleware. The adapter maps them. It does not force Actix to adopt `http` 1.x.

**Poem** is the smallest host. It proves the core does not need a tower stack.

**Rocket** has guards and fairings. It has no single official server-side
session crate. The adapter ships a small session bridge, or uses a maintained
crate that passes the session contract. This is the one place where the product
may add storage code, and the reason is named.

**iron** keeps the current module. `install_auth`, `ctx.current_user()` and the
45 tests stay. The iron app does not have to move to get the new core.

## More stores

The first store is memory. It is for tests and demos. The real stores are SQL.

- SQLx: SQLite, PostgreSQL and MySQL.
- SeaORM: the same three backends.
- Diesel: the same three, with a go/no-go decision in Week 20.
- Redis: sessions, not users. Users and one-time tokens stay in the database.

One canonical SQL file per backend. One store contract. The same 12 cases
against every store. A store that passes CRUD but loses a token race is not
done.

The store contract is where the product earns trust. `consume_token` must
delete and return one row in one operation. `record_sign_in` must update the
tracking columns and insert the remember token together. `set_password` must
change the hash and revoke old sessions together. These are not convenience
methods. They are the security boundary.

## The test table

Five adapters times 25 HTTP cases is 125 checks. That is not five times the
work if the cases are one table and the harnesses are thin. It is five times the
confidence.

The same idea applies to stores: one table, five stores. The SQLite case is
fast and local. PostgreSQL and MySQL run in CI services. The memory store runs
in every unit test.

The current 45 auth tests stay. They are the compatibility gate. The external
API fixture is the signature gate. The conformance suites are the new gates.

## The docs are part of the product

A multi-framework auth layer without a page for each framework is a promise
with no door. The plan includes:

- a framework page for Axum, Actix, Poem, Rocket and iron;
- a store page for SQLx, SeaORM, Diesel, Redis and memory;
- a session page with the cookie rules and the supported backends;
- a security page with the threat model and the tests;
- a migration page with the schema and the upgrade path;
- a demo page for every adapter and store;
- a build log with a green entry for each working day;
- six blog posts, from the kickoff to the honest retrospective.

The site is built from the Markdown. `bun run check:docs` fails when the HTML
drifts. `bun run check:links` fails when a link breaks. A page that is not in
the renderer is not published.

## The schedule

The committed scope is about six months for one full-time engineer. Two
engineers can take a four-month fast path; that path drops Diesel and runs the
docs and demos in parallel.

| Phase | Weeks | Result |
|---|---|---|
| 0 | Week 0 | Spec, blog, build log, core skeleton |
| 1 | 1–5 | Core, Axum, iron, SQLx, two demos |
| 2 | 6–10 | Actix, Poem, session matrix |
| 3 | 11–15 | Rocket, SeaORM, Redis, security suite |
| 4 | 16–19 | Diesel decision, upgrade path, beta |
| 5 | 20–22 | Hardening, API freeze, release candidate |
| 6 | 23–24 | Launch and support |

The dates are real: December 10, 2026 to June 10, 2027. The fast path ends in
April. The plan is a map, not a promise that no bug will appear.

## What we will not claim

No passkeys. No administrator UI. No provider table beyond optional Google. No
SMS or push factor. No hosted service. No automatic migrations. No security
audit until one happens. No performance ranking.

The product says these things on the first page. A limit that is named is not a
surprise. A limit that is hidden is a bug in the product.

## How to follow

- Read [the spec](AUTH_MULTI_FRAMEWORK.md) for the full map.
- Read [the build log](AUTH_BUILD_LOG.md) for the daily record.
- Read [the current manual](AUTH.md) for what ships today.
- Run the current demo: `cargo run -p auth-demo`.

The first code is the core skeleton: models, the store trait, the session
trait, the schema and a memory store. The service and the first adapter come
next. The build log will say what passed and what did not.

One auth layer. Five hosts. The work is to make the boundary real, not to hide
it.
