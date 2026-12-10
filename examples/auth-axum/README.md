# auth-axum

A five-minute Axum demo for `iron-auth-core` and `iron-auth-axum`.

```bash
cargo run -p auth-axum
```

Open <http://127.0.0.1:3000>. The app listens on `127.0.0.1:3000` only.

## Try it

1. Open the home page and choose **Create an account**.
2. Use an email such as `ada@example.com` and a password with at least 12
   characters, for example `correct horse battery staple`.
3. Sign in. The dashboard shows the account email and sign-in count.
4. Open `/auth/account` and use the sign-out form.
5. Open `/auth/session` with `Accept: application/json` to see the session
   shape.

The auth routes are:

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

- One core service, one Axum adapter.
- Argon2id password hashing.
- A server-side `tower-sessions` session with CSRF validation.
- Session rotation on sign-in.
- An optional remember cookie.
- A dashboard that reads the current user through the adapter.

## Limits

- Users and sessions are in memory. Restarting the process loses both.
- No SQL store is connected. SQLx and SeaORM are later Phase 1 work.
- Password reset, confirmation mail, magic links and TOTP are not in this
  preview. The core config reserves their fields, but the flows are not wired.
- The demo uses `Secure=false` because it runs on localhost. Set
  `secure_cookies = true` and use HTTPS outside localhost.
- This is a demo, not a production deployment.
