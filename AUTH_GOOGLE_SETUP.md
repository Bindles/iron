# Google one-click auth setup (free)

This is the human-and-agent setup card for iron's **optional** Google sign-in.
Google OAuth consent screens, Web application clients and the OpenID userinfo
endpoint used by iron are free. You need a Google account, not a paid API key.
The integration is off by default: email/password auth needs no Google project.

## Point a free agent at this file

Copy the brief below into any free coding agent (Freebuff, a local model, or a
pair of hands). It can drive the browser if the human is signed in; it cannot
create a Google account or consent on the human's behalf. It must never print,
commit or paste the client secret.

> You are enabling optional Google sign-in for iron. Work in
> `console.cloud.google.com` with the human signed in. Create or reuse a
> project, configure an **External** OAuth consent screen in Testing mode, add
> the human as a test user, create a **Web application** OAuth client, and add
> these exact authorized redirect URIs:
>
> - `http://localhost:3000/auth/oauth/google/callback`
> - `https://your-app.example/auth/oauth/google/callback` (the production one)
>
> Put the client ID and secret in the application's untracked `.env` as
> `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET`. Never commit the secret, print
> it, put it in client-side code, or send it in chat. Verify `GET /auth/login`
> shows **Continue with Google**, the start route includes `code_challenge` and
> `state`, and a test sign-in reaches `GET /auth/session` with a user. Report
> the exact redirect URI used. If `gcloud` is available, use it only for
> project selection and API enablement that the human has consented to;
> otherwise guide the console clicks.

## Console steps

1. Open <https://console.cloud.google.com/> and select or create a project.
2. **APIs & Services → OAuth consent screen**:
   - User type **External** (free; Testing is fine for development).
   - App name, support email and developer email.
   - Add your Google account under **Test users**.
   - `openid`, `email` and `profile` are non-sensitive; no verification review
     is needed for development.
   - **For anyone other than your test users:** open the consent screen and
     click **Publish app** (Testing → In production). Testing only admits the
     Google accounts listed as test users, so a real deployment needs this
     before ordinary users can sign in. Publishing is free for these scopes;
     Google may still show its unverified-app notice until you complete brand
     verification.
3. **APIs & Services → Credentials → Create credentials → OAuth client ID**:
   - Application type **Web application**.
   - Authorized redirect URI:
     `http://localhost:3000/auth/oauth/google/callback`
   - Add the production callback when you have a domain.
4. Put the credentials in an **untracked** `.env` (never `.env.example`):

```dotenv
GOOGLE_CLIENT_ID=...
GOOGLE_CLIENT_SECRET=...
```

## Rust / iron

Enable the optional feature; the default `auth` feature stays simple:

```toml
[dependencies]
iron = { package = "iron-framework", path = "crates/iron", features = ["oauth"] }
```

```rust
use iron::auth::{AuthConfig, GoogleOAuth};

let config = AuthConfig {
    base_url: "http://localhost:3000".to_string(),
    google: Some(GoogleOAuth::new(
        std::env::var("GOOGLE_CLIENT_ID")?,
        std::env::var("GOOGLE_CLIENT_SECRET")?,
    )),
    ..AuthConfig::default()
};
app.install_auth(config)?;
app.migrate().await?;
```

The redirect URL defaults to
`<base_url><path_prefix>/oauth/google/callback`. Override it with
`.redirect("https://app.example/auth/oauth/google/callback")` when the public
origin differs. `AUTH.md` has the routes and security model.

## Go / net/http

```go
cfg := auth.DefaultConfig()
cfg.BaseURL = "http://localhost:3000"
cfg.Google = &auth.GoogleConfig{
    ClientID:     os.Getenv("GOOGLE_CLIENT_ID"),
    ClientSecret: os.Getenv("GOOGLE_CLIENT_SECRET"),
}
a, err := auth.New(cfg)
```

The Go port derives the same callback path and turns on the two OAuth routes
only when `Config.Google` is non-nil. See `go/README.md` and
`go/GOOGLE_SETUP.md`.

## Verify without leaking secrets

```bash
# The login page links to the provider only when it is configured.
curl -fsS http://localhost:3000/auth/login | grep -F 'Continue with Google'

# The start route must redirect to Google and include PKCE + state.
curl -sS -D - -o /dev/null http://localhost:3000/auth/oauth/google/start | grep -i '^location:'
```

Then complete one consent in a browser, check `/auth/session` returns the user,
sign out, and repeat with the same account. A second sign-in must reuse the
same local account; a different local account trying to use that Google
subject must be refused.

Also check the safe-linking rule: pre-register a password account for an
address, sign out, and sign in with Google using that same address. The callback
must refuse (409) and must not attach the Google subject; the password sign-in
must still work. The error page links to password reset for a victim who does
not know the attacker's password. Sign in with the password first, then open
`<path_prefix>/oauth/google/start` (the account page shows **Connect Google**)
to attach Google when the addresses match. If Google changes the address on a
linked account, the local email moves to the new address and links mailed to
the old address stop working.

## Common failures

- **`redirect_uri_mismatch`**: scheme, host, port, path and trailing slash must
  match exactly.
- **`access_denied`**: the account is not a test user while the consent screen
  is in Testing.
- **`Google did not verify that email address`**: Google returned
  `email_verified: false`; iron refuses to link it.
- **No button / 404 on the OAuth routes**: the `oauth` feature is not enabled
  (Rust) or `Config.Google` is nil (Go).
- **Temporarily unavailable**: check server egress and the token/userinfo
  exchange. Never log the client secret or the authorization code.
