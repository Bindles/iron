# auth-poem

A five-minute Poem demo for `iron-auth-core` and `iron-auth-poem`.

```bash
cargo run -p auth-poem
```

Open <http://127.0.0.1:3000>. The app listens on `127.0.0.1:3000` only.

## Try it

1. Open the home page and choose **Create an account**.
2. Use an email such as `ada@example.com` and a password with at least 15
   characters, for example `correct horse battery staple`.
3. Sign in. The dashboard shows the account email and sign-in count.
4. Open `/auth/account` and use the sign-out form.
5. Open `/auth/session` with `Accept: application/json` to see the session
   shape.

The auth routes are the same as the Axum and Actix demos:

| Route | Purpose |
|---|---|
| `GET /auth/login` | HTML sign-in page |
| `POST /auth/login` | Form or JSON sign-in |
| `GET /auth/register` | HTML registration page |
| `POST /auth/register` | Form or JSON registration |
| `POST /auth/logout` | Sign out |
| `GET /auth/session` | JSON user and CSRF token |
| `GET /auth/account` | Signed-in account page |

## What this demo shows

- One core service, one Poem adapter.
- Argon2id password hashing.
- A server-side Poem `ServerSession` session with CSRF validation.
- Session rotation on sign-in.
- An optional remember cookie.
- A dashboard that reads the current user through `CurrentUser`.

## Limits

- Users and sessions are in memory. Restarting the process loses both.
- No SQL store is connected; the separate `iron-auth-sqlx` crate provides one. SeaORM is Phase 4.
- The demo injects no mailer and no Google provider. Reset, confirmation and
  magic-link routes exist, but their mail is discarded. TOTP works without a
  mailer. Google is unconfigured. Use `Auth::new_with_mailer` for mail or
  `Auth::new_with_google` for Google.
- The demo uses `secure(false)` and `secure_cookies = false` because it runs
  on localhost. Set `secure_cookies = true`, `CookieConfig::secure(true)` and
  use HTTPS outside localhost.
- The `ServerSession` cookie name must match `CookieConfig::session_name`. The
  demo uses `_auth_session` in both places.
- Poem's `MemoryStorage` is for one process. Use a shared session store for
  more than one server.
- This is a demo, not a production deployment.
