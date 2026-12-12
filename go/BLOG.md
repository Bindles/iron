# Devise without Ruby: a Go auth port

*December 10, 2026 · 6 minute read*

Every Go web application eventually grows the same five files: a user table, a
password hash, a session cookie, a reset flow and a CSRF check. They are not
hard to write. They are hard to write **again**, correctly, under deadline,
after the first version shipped with a token that never expired.

Rails solved this with Devise. You add a gem, run two generators and get
registration, confirmation, recovery, remember-me, lockout and tracking. It is
opinionated, occasionally magic, and it is one of the reasons Rails
applications get to their first user so quickly.

iron, the Rails-shaped framework in this repository, ported that surface to
Rust as `iron::auth`. The Go port is the second translation: the same
behaviour, for `net/http`, with no framework and no ORM. It is in
[`go/auth`](README.md).

## What the port is

`go/auth` is a package, not a platform. `auth.New` takes a config and returns a
service. Mount `a.Handler()` under `/auth`, or call the service methods from
your own handlers. Users come from a `Store`; mail goes through a `Mailer`;
sessions live in a `SessionStore`. The package imports `net/http`, the
standard library and `golang.org/x/crypto/argon2`. That is the whole dependency
list.

The default configuration is password auth with no provider dependency. Set
`Config.Google` and two OAuth routes appear. Leave it nil and they do not
exist. There is no admin UI, no provider table and no background mail queue.

## The parts worth keeping

A port is only useful if it keeps the decisions that made the original safe.

Passwords use Argon2id with a fresh salt. An unknown email still verifies a
dummy hash, so "no such user" and "wrong password" take roughly the same time.

Sessions are opaque and live on the server. The browser gets a random id in an
`HttpOnly`, `SameSite=Lax` cookie. Sign-in and password reset rotate the id and
the CSRF token, and the old store entry is retired. A pre-login cookie cannot
become an authenticated session.

Reset, confirmation, unlock and magic links are random, expiring and
single-use. Only their SHA-256 digests are stored. The database never holds a
usable link.

CSRF is checked on every state-changing route, from the form body or
`X-CSRF-Token`, in constant time. The JSON API reads the token from
`GET /auth/session`.

Lockout increments a session version and revokes remember tokens, so an
attacker who guesses the password after a lockout still does not inherit the
victim's sessions. Credential errors are generic. Reset requests answer the
same way for an address with an account and one without.

Google is optional, but the linking rules are not an afterthought. The provider
subject is the identity, not the email address. An anonymous Google callback
never adopts an existing password account with a matching address; it returns
409 and tells the user to sign in with the password, or reset it, and connect
Google from there. A signed-in user can connect Google only when the addresses
match. A changed Google address rehomes the account only when the new address
is unused, and old links stop working.

## The parts that had to change

Rust has traits, async and a typed ORM. Go has interfaces, `context` and
`net/http`. The port keeps the behaviour and changes the shape.

The Rust service writes through iron's database handle. The Go service writes
through a `Store` interface and ships a memory store. A production application
implements `Store` with its own SQL layer; the guides include a PostgreSQL
schema, a whitelist for field-only updates, and an atomic `ConsumeToken` that
cannot be replayed by two requests.

The Rust HTTP layer uses iron's router and templates. The Go layer is a
`*http.ServeMux` and a set of self-contained HTML strings. No JavaScript, no
asset pipeline, no template engine. The pages are plain on purpose. They are a
working surface, not a design system.

The Rust crate gates Google behind an `oauth` Cargo feature. Go has no build
tags here: a nil `Config.Google` removes the routes and the button.

The default session store is in memory. One process is fine. For several
processes, the checkout includes a PostgreSQL `SessionBackend`: `Save` retires
old ids and upserts the new record in one transaction, and `PruneExpired`
removes stale rows. The published v0.1.0 tag predates it; the guides show the
schema and the wiring before the first load balancer.

## Why not just use an existing Go auth library?

There are good ones. Most are either a framework (they own your routes,
templates and database), a hosted service (they own your users), or a small
toolkit that leaves the hard parts — token replay, session fixation, account
enumeration, lockout versus denial of service — to the application.

This port is for the application that wants the Devise shape: a complete,
boring, local surface with named seams. It is not chasing a benchmark crown,
but the session read path is measured: `BenchmarkCurrentUser` is 571–589 ns/op
on the reference host, and 438–461 ns/op under parallel load. Sign-in stays
dominated by Argon2id. The point is to make the secure path the default path, and to
write down the edges.

## What it refuses to do

No WebAuthn or passkeys. No TOTP. No administrator UI. No account editing. No
provider table beyond Google. No built-in SMTP client. No background queue. No
"remember me on ten devices" — issuing a new remember token retires the old
one, matching Devise.

Those are not omissions by accident. Each one is a product decision, an
application policy or a larger surface than an auth core should own. The
`Store`, `Mailer` and `GoogleExchanger` seams are where an application adds
them.

## Try it

```bash
go get github.com/Bindles/iron/go/auth@v0.1.0
```

The [tutorial](TUTORIAL.md) builds a working `net/http` app in 15 minutes. The
[manual](README.md) lists every route, field and rule. The
[creation record](PORTING.md) maps each Go file back to the Rust module it came
from.

Devise made Rails applications feel finished sooner. The wager here is that the
same shape, moved into a language with explicit interfaces and a real type
system, can make Go applications feel finished sooner too — without a framework
holding the keys.
