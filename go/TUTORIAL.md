# Add authentication to a Go app in 15 minutes

This tutorial builds a small `net/http` application called **notes** and puts
the iron auth handler in front of it. You will register, sign in, protect a
page, sign out and request a password reset. The whole program is one file.

## What you need

- Go 1.23 or newer.
- A terminal.
- A browser.

The example stores users and sessions in memory. That is fine for learning and
for tests; the [guides](GUIDES.md) show the production seams.

## 1. Create the module

```bash
mkdir notes
cd notes
go mod init notes
go get github.com/Bindles/iron/go/auth@v0.1.0
```

The last command adds the module to `go.mod` and `go.sum`. The package is
`github.com/Bindles/iron/go/auth`.

## 2. Write the program

Create `main.go`:

```go
package main

import (
	"context"
	"fmt"
	"html"
	"log"
	"net/http"
	"os"

	"github.com/Bindles/iron/go/auth"
)

type server struct {
	auth *auth.Auth
}

func main() {
	cfg := auth.DefaultConfig()
	cfg.AppName = "notes"
	cfg.BaseURL = env("BASE_URL", "http://localhost:3000")
	cfg.Mailer = devMailer{}

	a, err := auth.New(cfg)
	if err != nil {
		log.Fatal(err)
	}

	s := &server{auth: a}
	mux := http.NewServeMux()
	mux.Handle("/auth", a.Handler())
	mux.Handle("/auth/", a.Handler())
	mux.Handle("/", s.requireUser(http.HandlerFunc(s.home)))

	addr := env("ADDR", ":3000")
	log.Printf("notes on http://localhost%s", addr)
	log.Fatal(http.ListenAndServe(addr, mux))
}

func env(key, fallback string) string {
	if value := os.Getenv(key); value != "" {
		return value
	}
	return fallback
}

// requireUser loads the shared session and sends an anonymous visitor to the
// sign-in page. Commit happens before the handler writes a response.
func (s *server) requireUser(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		sess := s.auth.Sessions().Load(r)
		user, err := s.auth.CurrentUser(r.Context(), sess)
		if err != nil {
			log.Printf("auth: %v", err)
			http.Error(w, "authentication is unavailable", http.StatusServiceUnavailable)
			return
		}
		if err := s.auth.Sessions().CommitContext(r.Context(), sess, w); err != nil {
			log.Printf("auth: %v", err)
			http.Error(w, "authentication is unavailable", http.StatusServiceUnavailable)
			return
		}
		if user == nil {
			http.Redirect(w, r, "/auth/login", http.StatusSeeOther)
			return
		}
		next.ServeHTTP(w, r)
	})
}

func (s *server) home(w http.ResponseWriter, r *http.Request) {
	sess := s.auth.Sessions().Load(r)
	user, err := s.auth.CurrentUser(r.Context(), sess)
	if err != nil || user == nil {
		http.Redirect(w, r, "/auth/login", http.StatusSeeOther)
		return
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	_, _ = fmt.Fprintf(w, `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>notes</title>
<h1>Hello, %s</h1>
<p>This page is behind the shared session.</p>
<form method="post" action="/auth/logout">
  <input type="hidden" name="authenticity_token" value="%s">
  <button type="submit">Sign out</button>
</form>`, html.EscapeString(user.Email), html.EscapeString(sess.CSRF()))
}

// devMailer prints auth mail to the terminal. Never use it with real users:
// every reset and magic link is a credential.
type devMailer struct{}

func (devMailer) Deliver(_ context.Context, mail auth.Email) error {
	log.Printf("mail to %s: %s\n%s", mail.To, mail.Subject, mail.Body)
	return nil
}
```

Three details matter:

- `a.Handler()` already owns every route under `/auth`. Register both `/auth`
  and `/auth/` so the exact path and the subtree both reach it.
- `requireUser` calls `CommitContext` before writing a response.
  `http.SetCookie` cannot add a header after `WriteHeader` has run.
- `Commit` can fail when the session backend is unavailable. Check the error
  and answer 503 instead of continuing without a session.

## 3. Run it

```bash
go run .
```

Open <http://localhost:3000/>. The root page redirects to
<http://localhost:3000/auth/login>.

1. Choose **Create an account**.
2. Enter `ada@example.com` and a password of 12 characters or more.
3. Submit. The handler creates the account, signs it in and redirects to `/`.
4. The page greets you and shows a **Sign out** button.
5. Sign out, then sign in again with the same address and password.

The session cookie is `HttpOnly` and `SameSite=Lax`. The server keeps the
session values; the browser only carries the opaque id.

## 4. Reset a password

1. Open <http://localhost:3000/auth/password/forgot>.
2. Submit the address.
3. Read the terminal. `devMailer` prints a message with a reset link.
4. Open the link, choose a new password and submit.
5. Sign in with the new password.

The reset link works once and expires after `ResetWithin` (15 minutes by
default). The old password stops working and every older session is signed out.

If the address has no account, the page answers the same way and no mail is
sent. That is deliberate: the response must not reveal which addresses exist.

## 5. Call the JSON API

The same routes answer JSON. A mutation needs a session cookie and its CSRF
token:

```bash
# 1. Get a session cookie and a CSRF token.
curl -s -c /tmp/notes.cookies -H 'Accept: application/json' \
  http://localhost:3000/auth/session
# {"csrf_token":"…","user":null}

# 2. Register. Put the token from step 1 in X-CSRF-Token.
curl -s -b /tmp/notes.cookies -c /tmp/notes.cookies \
  -H 'Accept: application/json' -H 'Content-Type: application/json' \
  -H 'X-CSRF-Token: <token>' \
  -d '{"email":"grace@example.com","password":"correct horse battery staple","password_confirmation":"correct horse battery staple"}' \
  http://localhost:3000/auth/register

# 3. Read the signed-in session.
curl -s -b /tmp/notes.cookies -H 'Accept: application/json' \
  http://localhost:3000/auth/session
```

A successful registration returns `201` with the user. A sign-in returns
`200` with the user and `remember`. Errors return
`{"error":{"message":"…","fields":{…}}}`.

To make an API route return JSON on an anonymous request, do not reuse the
redirecting middleware. Check `CurrentUser` and answer `401` yourself; the
session is already available from `Sessions().Load(r)`.

## 6. Test the handler

Go's `httptest` package runs the real handler without a socket:

```go
func TestLoginPage(t *testing.T) {
	cfg := auth.DefaultConfig()
	cfg.Mailer = auth.NewMemoryMailer()
	a, err := auth.New(cfg)
	if err != nil {
		t.Fatal(err)
	}
	srv := httptest.NewServer(a.Handler())
	defer srv.Close()

	resp, err := http.Get(srv.URL + "/auth/login")
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		t.Fatalf("login page: %s", resp.Status)
	}
}
```

`MemoryMailer` records every message, so a test can read the reset link with
`mailer.Last(auth.PurposeReset)` and post it back. Set `Config.Now` to a fixed
clock to test expiry without sleeping.

## 7. Choose production settings

Before real users:

- Set `BaseURL` to the public `https://` origin.
- Set `SecureCookies: true`, or set `Sessions.Secure` yourself.
- Plug in a durable `Store`; `MemoryStore` loses every account on restart.
- For more than one process, pass a shared `SessionBackend` to
  `NewSessionStoreWithBackend`; the
  [PostgreSQL example](auth/postgres/README.md) is a reference. The default
  session backend is in memory.
- Plug in a real `Mailer`; the no-op mailer drops reset and confirmation mail.
- Read the [production guides](GUIDES.md) and the [security model](README.md#security-model).

## Where next

- [The complete Go port manual](README.md) — every route, field and seam.
- [Guides](GUIDES.md) — a SQL store, mail delivery, proxies, testing and a
  security checklist.
- [How the port was made](PORTING.md) — the Rust source it came from and the
  decisions behind it.
