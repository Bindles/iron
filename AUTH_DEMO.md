# Try the auth layer

This is the short path for a product demo. It runs a real iron application with
the auth router, its five migrations and the account page. There is no mock
login screen and no separate auth server. Phase 1 now runs the same core in the
iron app and the Axum app.

## Run the Rust demo

From the repository root:

```bash
cargo run -p auth-demo
```

Open <http://127.0.0.1:3000/>. It redirects to `/auth`; a signed-in browser goes
to `/dashboard`.

The demo has:

- an in-memory database, so a restart clears the accounts;
- `MemoryMailer` plus a development mailbox at `/demo/mail`;
- a protected `/dashboard` that uses `ctx.current_user()`;
- the default email/password and TOTP surface;
- no Google client, so the Google routes are absent.

The process prints the URL and those limits before it starts.

## The five-minute script

Use a fresh browser profile so the cookie jar starts empty.

1. **Create an account.** Open `/auth/register`, enter an email and a password
   of at least 15 characters. The demo signs in and opens `/dashboard`.
2. **Show the application page.** `/dashboard` is an ordinary controller that
   calls `ctx.current_user()`. Open `/auth/account` from its link to show the
   email, password, Google and TOTP sections. This build has no Google client,
   so that section is empty.
3. **Turn on TOTP.** Choose **Set up two-factor authentication**, scan the
   secret with an authenticator app, and enter the current six-digit code. The
   recovery codes appear once. Keep the tab open or copy one code for the next
   step.
4. **Sign out, then sign in.** The password succeeds, but no authenticated
   session is created yet. The browser goes to `/auth/totp`. Enter the
   authenticator code.
5. **Show recovery.** Sign out, sign in with the password again, and use one
   recovery code at the challenge. It succeeds once. A second use fails.
6. **Show the shared session.** Open `/dashboard` after signing in. The
   application controller reads the same server-side session the auth router
   uses.
7. **Show JSON.** `GET /auth/session` with `Accept: application/json` returns
   the user and the CSRF token. The browser page and a JSON client use one
   implementation.
8. **Show recovery mail.** Open `/auth/password/forgot`, submit the account
   address, then open `/demo/mail`. The development mailbox shows the reset
   link. Follow it, choose a new password, and sign in with it. The link works
   once. This is the only mail the demo captures; it never sends a message.

If the demo is on a projector, pause on the recovery codes. They are the part
that makes the second factor real: one code, one use, no silent replay.

## What the demo proves

- `install_auth` mounts a complete auth surface in one call.
- The auth migrations run through the application's ordinary migrator.
- Registration, sign-in, account editing and TOTP use the application's session
  store and database.
- The HTML forms and the JSON actions share one service, one session and one
  CSRF token. Page GETs render HTML; the actions and session endpoints return
  JSON when asked.
- The application controller at `/dashboard` reads the same current user as the
  auth pages.
- A remember cookie cannot skip TOTP.

## What it does not prove

- **Mail delivery.** The demo captures messages and shows them at `/demo/mail`.
  Use a real `Mailer`, such as `iron_mail::AuthMailer`, to send recovery links.
  The auth core does not ship an SMTP client.
- **OAuth.** Google, GitHub or Microsoft needs its client ID and secret plus
  the `oauth` feature. See [Optional OAuth sign-in](AUTH.md#optional-oauth-sign-in).
- **Durability or scale.** The demo uses memory. A real deployment chooses the
  JSON, SQLite, PostgreSQL or MySQL adapter and a shared plan for sessions.
- **Production security.** The demo runs over HTTP and does not set `Secure` on
  the session cookie. Use HTTPS and `SessionStore::secure(true)`.
- **A security audit.** None of this replaces one.

## Embed the same layer in your app

An iron application needs three lines:

```rust
let mut app = Application::new("notes");
app.install_auth(AuthConfig::default())?;
app.migrate().await?;
```

Use a real mailer when recovery must work:

```rust
use std::sync::Arc;
use iron::auth::AuthConfig;
use iron_mail::{AuthMailer, SmtpTransport};

let transport = SmtpTransport::new("smtp.example.com:587")
    .starttls()
    .with_credentials("user", "secret");
let mailer = Arc::new(AuthMailer::new(transport, "Notes <notes@example.com>"));
app.install_auth_with_mailer(AuthConfig::default(), mailer)?;
```

A controller reads the current user with `self.ctx.current_user().await?`. The
same auth service is available from `self.ctx.auth()`.

To mount the router in an Axum service, build `Auth` directly and mount
`auth.router()`. The [Axum adapter](AUTH_AXUM.md) has the runnable
`auth-axum` demo and the `tower-sessions` setup. The
[manual](AUTH.md#standalone-axum) lists the current limits.

## Run the Axum demo instead

```bash
cargo run -p auth-axum
```

It uses `tower-sessions` and the same core route table. The
[Axum adapter](AUTH_AXUM.md) page has the five-minute script.

## Run the Go demo instead

The Go package has its own 15-minute tutorial:

```bash
go get github.com/Bindles/ironauth/auth@v0.2.2
```

Follow the [Go tutorial](https://ironauth.freebuff.site/docs/tutorial).
It mounts the handler in a standard `http.ServeMux` and shows the same sign-in,
reset and JSON operations.

The Rust and Go versions are separate implementations. Do not point them at the
same database. Read [Rust and Go: one auth contract](AUTH_PORTS.md) before you
choose.

## Demo checklist

- [ ] `cargo run -p auth-demo` starts on port 3000.
- [ ] `/auth/register` creates an account.
- [ ] `/dashboard` shows the signed-in email and `/auth/account` opens.
- [ ] TOTP enrollment shows the secret and codes once.
- [ ] A new sign-in asks for the code before creating an authenticated session.
- [ ] One recovery code works once.
- [ ] A reset link appears at `/demo/mail` and works once.
- [ ] `GET /auth/session` with `Accept: application/json` returns JSON.
- [ ] The process starts again with no accounts, as the in-memory warning says.
