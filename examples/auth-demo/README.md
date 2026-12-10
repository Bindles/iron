# iron auth demo

The smallest useful application built on `iron::auth`: one install call, two
migrations and the signing-in, recovery, account and second-factor pages.

```bash
cargo run -p auth-demo
```

Open <http://127.0.0.1:3000/>. It redirects to the auth surface. A signed-in
browser goes to `/dashboard` instead.

## A five-minute demo

1. Open `/auth/register`. Create an account. The demo signs it in and opens
   `/dashboard`, an ordinary controller that reads `ctx.current_user()`.
2. Open `/auth/account`: email, password, Google link and the TOTP section.
3. Start TOTP enrollment, scan the secret with an authenticator app and confirm
   a code. The recovery codes are shown once.
4. Sign out. Sign in again. The password is accepted, then `/auth/totp` asks
   for the second factor before a session is created.
5. Use one recovery code. It works once.
6. Open `/auth/password/forgot`, submit the address, then open `/demo/mail`.
   Follow the reset link and choose a new password. The link works once.

The HTML forms and the JSON actions share one service and one session. Page
GETs render HTML; state-changing actions and `/auth/session` answer JSON when
asked. Send `Accept: application/json` from a client.

## What the demo does not show

- **Mail delivery.** The demo uses `MemoryMailer` and shows messages at
  `/demo/mail`; nothing is sent. Use `iron_mail::AuthMailer` for SMTP.
- **Google.** It needs a Google OAuth client. The `oauth` Cargo feature and
  `AUTH_GOOGLE_SETUP.md` cover the setup.
- **Durability.** The database is in memory, so accounts disappear on restart.
  `Application::with_config` selects a JSON file or SQLite.
- **A production deployment.** The session and remember cookies are not marked
  `Secure` on plain HTTP. Use HTTPS and configure `SessionStore::secure(true)`.

For the full surface, read [`AUTH.md`](../../AUTH.md). For the Rust vs Go
comparison, read [`AUTH_PORTS.md`](../../AUTH_PORTS.md).
