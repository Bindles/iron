# Google one-click setup (free)

You can hand this file to any free coding agent. It contains a small brief,
the exact console steps and the verification checklist. No paid Google API is
required: OAuth consent, a Web application client and the OpenID userinfo
endpoint are free. The agent cannot create a Google account or click through a
human's consent screen for them; it can drive the console if the human is
signed in, or tell the human exactly what to click.

## Brief for the agent

> You are helping a developer enable optional Google sign-in for the Go
> `github.com/Bindles/iron/go/auth` package. Do not ask for or print the client secret.
> Work with the human in a browser on `console.cloud.google.com`. Create or
> reuse a project, configure an External OAuth consent screen in Testing mode,
> add the developer as a test user, create a **Web application** OAuth client,
> add the localhost and production callback URIs, and copy the client ID and
> secret into the application's untracked `.env`. The callback path is
> `{BaseURL}{PathPrefix}/oauth/google/callback`, normally
> `http://localhost:3000/auth/oauth/google/callback`. Then run the app and
> verify the login page shows **Continue with Google** and that a test sign-in
> returns to the app with a session. Never commit the secret, paste it into a
> chat, or put it in client-side code. If `gcloud` is available, use it only
> where the human's account and consent allow; otherwise guide the clicks.

## Console steps

1. Go to <https://console.cloud.google.com/> and select or create a project.
2. **APIs & Services → OAuth consent screen**:
   - User type: **External** (fine for development).
   - App name, support email and developer email.
   - Add your Google account under **Test users** while the app is in Testing.
   - You do not need to request sensitive scopes for `openid email profile`.
   - **Before real users sign in**, open the consent screen and click
     **Publish app** (Testing → In production). Testing admits only the test
     users you listed. Publishing is free for these scopes; Google may show
     its unverified-app notice until brand verification is complete.
3. **APIs & Services → Credentials → Create credentials → OAuth client ID**:
   - Application type: **Web application**.
   - Authorized redirect URI:
     - `http://localhost:3000/auth/oauth/google/callback`
     - `https://your-app.example/auth/oauth/google/callback` (production)
4. Copy the **Client ID** and **Client secret** into an untracked `.env`:

```dotenv
GOOGLE_CLIENT_ID=...
GOOGLE_CLIENT_SECRET=...
```

5. In the app:

```go
cfg := auth.DefaultConfig()
cfg.BaseURL = "http://localhost:3000"
cfg.Google = &auth.GoogleConfig{
	ClientID:     os.Getenv("GOOGLE_CLIENT_ID"),
	ClientSecret: os.Getenv("GOOGLE_CLIENT_SECRET"),
}
a, err := auth.New(cfg)
```

6. Run the app and verify:
   - `GET /auth/login` contains **Continue with Google**.
   - The start route redirects to `accounts.google.com` with `code_challenge`
     and `state`.
   - After consent, the callback redirects home and
     `GET /auth/session` returns the user.
   - A second sign-in with the same Google account reuses that local account.
   - An account with a mismatched linked subject is refused.
   - Pre-register a password account, sign out, then try Google with the same
     address: the callback must return 409 and must not attach Google. The
     password sign-in must still work; the error page links to password reset
     for a victim who does not know the attacker's password. Sign in first,
     then open `{PathPrefix}/oauth/google/start` (the account page shows
     **Connect Google**) to connect it explicitly when the addresses match.
   - If Google changes the address of a linked account, the local email moves
     to the new address and links mailed to the old address stop working.

## Common failures

- `redirect_uri_mismatch`: the URI must match exactly, including scheme, port,
  path and trailing slash.
- `access_denied`: the account is not a test user while the consent screen is
  in Testing.
- `Google sign-in is temporarily unavailable`: check the token/userinfo
  exchange and server egress; never log the client secret or authorization
  code.
- `Google did not verify that email address`: the provider returned
  `email_verified: false`; the package refuses to link it.
