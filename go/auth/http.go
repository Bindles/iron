package auth

import (
	"encoding/json"
	"fmt"
	"html"
	"io"
	"net"
	"net/http"
	"net/url"
	"sort"
	"strings"
	"time"
)

const maxBody = 64 << 10

type incoming struct {
	r               *http.Request
	sess            *Session
	user            *PublicUser
	values          url.Values
	wantsJSON       bool
	clientIP        string
	rememberRaw     string
	rememberRenewed string
	forgetRemember  bool
	serverErr       error
}

type reply struct {
	status      int
	body        string
	contentType string
	location    string
	json        any
	cookies     []*http.Cookie
}

func htmlReply(status int, body string) *reply {
	return &reply{status: status, body: body, contentType: "text/html; charset=utf-8"}
}

func jsonReply(status int, v any) *reply {
	return &reply{status: status, json: v, contentType: "application/json; charset=utf-8"}
}

func redirectReply(status int, location string) *reply {
	return &reply{status: status, location: location, contentType: "text/html; charset=utf-8",
		body: "<!doctype html><meta charset=utf-8><title>Redirecting</title><a href=\"" + html.EscapeString(location) + "\">Continue</a>"}
}

func (a *Auth) Handler() http.Handler {
	mux := http.NewServeMux()
	p := a.cfg.PathPrefix
	mux.HandleFunc("GET "+p, a.handle(false, func(in *incoming) *reply {
		if in.user != nil {
			return redirectReply(http.StatusSeeOther, a.cfg.AfterSignInPath)
		}
		return redirectReply(http.StatusSeeOther, a.cfg.PathPrefix+"/login")
	}))
	mux.HandleFunc("GET "+p+"/", a.handle(false, func(in *incoming) *reply {
		if in.r.URL.Path != p+"/" {
			return htmlReply(http.StatusNotFound, a.page("Not found", "<h1>Not found</h1>"))
		}
		if in.user != nil {
			return redirectReply(http.StatusSeeOther, a.cfg.AfterSignInPath)
		}
		return redirectReply(http.StatusSeeOther, a.cfg.PathPrefix+"/login")
	}))
	mux.HandleFunc("GET "+p+"/login", a.handle(false, a.loginPage))
	mux.HandleFunc("POST "+p+"/login", a.handle(true, a.login))
	mux.HandleFunc("GET "+p+"/register", a.handle(false, a.registerPage))
	mux.HandleFunc("POST "+p+"/register", a.handle(true, a.register))
	mux.HandleFunc("POST "+p+"/logout", a.handle(true, a.logout))
	mux.HandleFunc("GET "+p+"/password/forgot", a.handle(false, a.forgotPage))
	mux.HandleFunc("POST "+p+"/password/forgot", a.handle(true, a.forgot))
	mux.HandleFunc("GET "+p+"/password/reset", a.handle(false, a.resetPage))
	mux.HandleFunc("POST "+p+"/password/reset", a.handle(true, a.reset))
	mux.HandleFunc("GET "+p+"/confirmation", a.handle(false, a.confirmation))
	mux.HandleFunc("POST "+p+"/confirmation", a.handle(true, a.resendConfirmation))
	mux.HandleFunc("GET "+p+"/unlock", a.handle(false, a.unlock))
	mux.HandleFunc("POST "+p+"/unlock", a.handle(true, a.requestUnlock))
	mux.HandleFunc("GET "+p+"/magic", a.handle(false, a.magic))
	mux.HandleFunc("POST "+p+"/magic", a.handle(true, a.requestMagic))
	mux.HandleFunc("GET "+p+"/session", a.handle(false, a.session))
	if a.GoogleEnabled() {
		mux.HandleFunc("GET "+p+"/oauth/google/start", a.handle(false, a.googleStart))
		mux.HandleFunc("GET "+p+"/oauth/google/callback", a.handle(false, a.googleCallback))
	}
	if a.cfg.CrossOriginProtection {
		return http.NewCrossOriginProtection().Handler(mux)
	}
	return mux
}

// handle loads the session, applies CSRF to mutations and commits the session
// and remember cookie after the action.
func (a *Auth) handle(mutation bool, action func(*incoming) *reply) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		in := a.read(w, r)
		if in.sess.Err() != nil || in.serverErr != nil {
			a.finish(w, in, a.errorReply(in, &Error{Status: http.StatusServiceUnavailable, Message: "Authentication is temporarily unavailable."}))
			return
		}
		if mutation && a.cfg.ProtectFromForgery && !a.csrfValid(in) {
			a.finish(w, in, a.errorReply(in, &Error{Status: 403, Message: "Can't verify CSRF token authenticity."}))
			return
		}
		if in.user == nil && in.rememberRaw != "" {
			a.resumeRemember(in)
			if in.serverErr != nil {
				a.finish(w, in, a.errorReply(in, &Error{Status: http.StatusServiceUnavailable, Message: "Authentication is temporarily unavailable."}))
				return
			}
		}
		a.finish(w, in, action(in))
	}
}

func (a *Auth) read(w http.ResponseWriter, r *http.Request) *incoming {
	r.Body = http.MaxBytesReader(w, r.Body, maxBody)
	in := &incoming{r: r, wantsJSON: wantsJSON(r), clientIP: a.clientIP(r)}
	in.sess = a.sess.Load(r)
	if in.sess.Err() != nil {
		return in
	}
	in.values = requestValues(r)
	if c, cerr := r.Cookie(a.rememberCookieName()); cerr == nil {
		in.rememberRaw = c.Value
	}
	u, err := a.CurrentUser(r.Context(), in.sess)
	if err != nil {
		in.serverErr = err
		return in
	}
	if u == nil && a.hasScopeEntry(in.sess) {
		a.clearStaleScope(in.sess)
	}
	in.user = u
	return in
}

// resumeRemember runs after CSRF validation, so a refused mutation never
// consumes a remember token or rotates the cookie. A failed lookup leaves the
// browser cookie untouched: another concurrent request may already have
// rotated it, and clearing here could discard that winner's fresh cookie.
func (a *Auth) resumeRemember(in *incoming) {
	resumed, err := a.Resume(in.r.Context(), in.rememberRaw, in.sess)
	if err != nil {
		in.serverErr = err
		return
	}
	if resumed == nil {
		return
	}
	user := resumed.User
	in.user = &user
	in.rememberRenewed = resumed.RememberToken
}

func wantsJSON(r *http.Request) bool {
	return strings.Contains(r.Header.Get("Accept"), "application/json") || strings.HasPrefix(r.Header.Get("Content-Type"), "application/json")
}

func requestValues(r *http.Request) url.Values {
	if strings.HasPrefix(r.Header.Get("Content-Type"), "application/json") {
		body, _ := io.ReadAll(io.LimitReader(r.Body, maxBody))
		var raw map[string]any
		values := url.Values{}
		if json.Unmarshal(body, &raw) == nil {
			for k, v := range raw {
				values.Set(k, fmt.Sprint(v))
			}
		}
		return values
	}
	_ = r.ParseForm()
	return r.Form
}

// clientIP resolves the address the login throttle and the sign-in record use.
//
// The socket peer is the default because a proxy header is client-controlled
// unless a proxy overwrites it. `X-Forwarded-For` and `X-Real-IP` are read only
// when Config.TrustProxyHeaders is on, which the operator sets when every
// request arrives through a proxy they control.
func (a *Auth) clientIP(r *http.Request) string {
	if a.cfg.TrustProxyHeaders {
		if forwarded := r.Header.Get("X-Forwarded-For"); forwarded != "" {
			return strings.TrimSpace(strings.Split(forwarded, ",")[0])
		}
		if real := r.Header.Get("X-Real-IP"); real != "" {
			return strings.TrimSpace(real)
		}
	}
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err == nil {
		return host
	}
	return r.RemoteAddr
}

func (i *incoming) field(name string) string { return i.values.Get(name) }
func (i *incoming) token() string            { return i.values.Get("token") }

func (a *Auth) csrfValid(in *incoming) bool {
	submitted := in.field("authenticity_token")
	if submitted == "" {
		submitted = in.r.Header.Get("X-CSRF-Token")
	}
	return submitted != "" && constantTimeEqual(submitted, a.csrfToken(in.sess))
}

func (a *Auth) finish(w http.ResponseWriter, in *incoming, rep *reply) {
	if rep == nil {
		rep = htmlReply(http.StatusInternalServerError, a.page("Something went wrong", "<p class=error>Something went wrong.</p>"))
	}
	if in.forgetRemember {
		rep.cookies = append(rep.cookies, a.rememberCookie("", -1))
	} else if in.rememberRenewed != "" {
		rep.cookies = append(rep.cookies, a.rememberCookie(in.rememberRenewed, int(a.cfg.RememberFor/time.Second)))
	}
	if err := a.sess.CommitContext(in.r.Context(), in.sess, w); err != nil {
		rep = a.errorReply(in, &Error{Status: http.StatusServiceUnavailable, Message: "Authentication is temporarily unavailable."})
	}
	for _, c := range rep.cookies {
		http.SetCookie(w, c)
	}
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Referrer-Policy", "no-referrer")
	w.Header().Set("X-Frame-Options", "DENY")
	w.Header().Set("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'")
	if rep.location != "" {
		w.Header().Set("Location", rep.location)
	}
	if rep.json != nil {
		w.Header().Set("Content-Type", "application/json; charset=utf-8")
		w.WriteHeader(rep.status)
		_ = json.NewEncoder(w).Encode(rep.json)
		return
	}
	if rep.contentType != "" {
		w.Header().Set("Content-Type", rep.contentType)
	}
	w.WriteHeader(rep.status)
	_, _ = io.WriteString(w, rep.body)
}

func errorMessage(err error) string {
	e, ok := err.(*Error)
	if !ok {
		return "Something went wrong."
	}
	if len(e.Fields) == 0 {
		return e.Message
	}
	keys := make([]string, 0, len(e.Fields))
	for key := range e.Fields {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	parts := make([]string, 0, len(keys))
	for _, key := range keys {
		label := strings.ReplaceAll(key, "_", " ")
		if label != "" {
			label = strings.ToUpper(label[:1]) + label[1:]
		}
		parts = append(parts, label+" "+e.Fields[key])
	}
	return strings.Join(parts, " ")
}

func (a *Auth) errorReply(in *incoming, err *Error) *reply {
	if in.wantsJSON {
		fields := err.Fields
		if fields == nil {
			fields = map[string]string{}
		}
		return jsonReply(err.Status, map[string]any{"error": map[string]any{"message": err.Message, "fields": fields}})
	}
	links := `<a href="` + a.cfg.PathPrefix + `/login">Back to sign in</a>`
	if err.Status == http.StatusConflict {
		links = `<a href="` + a.cfg.PathPrefix + `/password/forgot">Reset your password</a> · ` + links
	}
	return htmlReply(err.Status, a.page("Authentication error", "<h1>Something went wrong</h1><p class=error>"+html.EscapeString(err.Message)+"</p><p class=links>"+links+"</p>"))
}

func (a *Auth) loginPage(in *incoming) *reply {
	if in.user != nil {
		return redirectReply(http.StatusSeeOther, a.cfg.AfterSignInPath)
	}
	return htmlReply(http.StatusOK, a.loginHTML(in, "", ""))
}

func (a *Auth) login(in *incoming) *reply {
	form := in.values
	signIn, err := a.SignIn(in.r.Context(), form.Get("email"), form.Get("password"), form.Get("remember_me") != "", in.clientIP, in.sess)
	if err != nil {
		return a.authError(in, err, a.loginHTML(in, form.Get("email"), errorMessage(err)))
	}
	if signIn.RememberToken != "" {
		return a.withRemember(in, signIn.RememberToken, a.signedIn(in, signIn.User, true))
	}
	return a.signedIn(in, signIn.User, false)
}

func (a *Auth) signedIn(in *incoming, user PublicUser, remember bool) *reply {
	a.settleRemember(in, remember)
	if in.wantsJSON {
		return jsonReply(http.StatusOK, map[string]any{"user": user, "remember": remember})
	}
	return redirectReply(http.StatusSeeOther, a.cfg.AfterSignInPath)
}

// settleRemember revokes the cookie the browser presented and any replacement
// token rotated while resuming, so neither can later resume an account after
// the session is replaced. A non-remember sign-in clears the cookie in finish.
func (a *Auth) settleRemember(in *incoming, remember bool) {
	if in.rememberRenewed != "" {
		_ = a.RevokeRemember(in.r.Context(), in.rememberRenewed)
		in.rememberRenewed = ""
	}
	if in.rememberRaw != "" {
		_ = a.RevokeRemember(in.r.Context(), in.rememberRaw)
	}
	if !remember {
		in.forgetRemember = true
	}
}

func (a *Auth) withRemember(in *incoming, raw string, rep *reply) *reply {
	if in.rememberRenewed != "" {
		_ = a.RevokeRemember(in.r.Context(), in.rememberRenewed)
	}
	in.rememberRenewed = ""
	in.forgetRemember = false
	rep.cookies = append(rep.cookies, a.rememberCookie(raw, int(a.cfg.RememberFor/time.Second)))
	return rep
}

func (a *Auth) registerPage(in *incoming) *reply {
	if in.user != nil {
		return redirectReply(http.StatusSeeOther, a.cfg.AfterSignInPath)
	}
	return htmlReply(http.StatusOK, a.registerHTML(in, "", ""))
}

func (a *Auth) register(in *incoming) *reply {
	user, err := a.Register(in.r.Context(), in.field("email"), in.field("password"), in.field("password_confirmation"))
	if err != nil {
		return a.authError(in, err, a.registerHTML(in, in.field("email"), errorMessage(err)))
	}
	if a.cfg.Confirmable {
		a.settleRemember(in, false)
		if in.wantsJSON {
			return jsonReply(http.StatusCreated, map[string]any{"user": user, "confirmation_required": true})
		}
		return htmlReply(http.StatusOK, a.messageHTML("Check your inbox", "We sent a confirmation link to "+user.Email+".", "/login", "Sign in"))
	}
	_, err = a.SignIn(in.r.Context(), user.Email, in.field("password"), false, in.clientIP, in.sess)
	if err != nil {
		return a.authError(in, err, a.loginHTML(in, user.Email, errorMessage(err)))
	}
	a.settleRemember(in, false)
	if in.wantsJSON {
		return jsonReply(http.StatusCreated, map[string]any{"user": user, "confirmation_required": false})
	}
	return redirectReply(http.StatusSeeOther, a.cfg.AfterSignInPath)
}

func (a *Auth) logout(in *incoming) *reply {
	if err := a.SignOut(in.r.Context(), in.user, in.sess); err != nil {
		return a.authError(in, err, "")
	}
	in.rememberRenewed = ""
	in.forgetRemember = true
	rep := redirectReply(http.StatusSeeOther, a.cfg.AfterSignOutPath)
	if in.wantsJSON {
		rep = jsonReply(http.StatusOK, map[string]bool{"signed_out": true})
	}
	return rep
}

func (a *Auth) forgotPage(in *incoming) *reply {
	return htmlReply(http.StatusOK, a.emailHTML(in, "Reset your password", "We will email a single-use link if the address has an account.", a.cfg.PathPrefix+"/password/forgot", "Send reset link"))
}

func (a *Auth) forgot(in *incoming) *reply {
	_ = a.RequestPasswordReset(in.r.Context(), in.field("email"))
	if in.wantsJSON {
		return jsonReply(http.StatusOK, map[string]string{"message": "If that address has an account, a reset link is on its way."})
	}
	return htmlReply(http.StatusOK, a.messageHTML("Check your inbox", "If that address has an account, a reset link is on its way.", "/login", "Back to sign in"))
}

func (a *Auth) resetPage(in *incoming) *reply {
	return htmlReply(http.StatusOK, a.resetHTML(in, in.token(), ""))
}

func (a *Auth) reset(in *incoming) *reply {
	user, err := a.ResetPassword(in.r.Context(), in.token(), in.field("password"), in.field("password_confirmation"), in.sess)
	if err != nil {
		return a.authError(in, err, a.resetHTML(in, in.token(), errorMessage(err)))
	}
	a.settleRemember(in, false)
	if a.cfg.SignInAfterReset {
		if in.wantsJSON {
			return jsonReply(http.StatusOK, map[string]any{"reset": true, "user": user})
		}
		return redirectReply(http.StatusSeeOther, a.cfg.AfterSignInPath)
	}
	if in.wantsJSON {
		return jsonReply(http.StatusOK, map[string]bool{"reset": true})
	}
	return redirectReply(http.StatusSeeOther, a.cfg.PathPrefix+"/login?reset=1")
}

func (a *Auth) confirmation(in *incoming) *reply {
	if in.token() != "" {
		if _, err := a.Confirm(in.r.Context(), in.token()); err != nil {
			return a.authError(in, err, "")
		}
		return htmlReply(http.StatusOK, a.messageHTML("Email confirmed", "Your address is confirmed. You can sign in now.", "/login", "Sign in"))
	}
	return htmlReply(http.StatusOK, a.emailHTML(in, "Resend confirmation", "Enter your address and we will send another confirmation link.", a.cfg.PathPrefix+"/confirmation", "Resend link"))
}

func (a *Auth) resendConfirmation(in *incoming) *reply {
	_ = a.ResendConfirmation(in.r.Context(), in.field("email"))
	if in.wantsJSON {
		return jsonReply(http.StatusOK, map[string]string{"message": "If that address needs confirming, a new link is on its way."})
	}
	return htmlReply(http.StatusOK, a.messageHTML("Check your inbox", "If that address needs confirming, a new link is on its way.", "/login", "Back to sign in"))
}

func (a *Auth) unlock(in *incoming) *reply {
	if in.token() != "" {
		if _, err := a.Unlock(in.r.Context(), in.token()); err != nil {
			return a.authError(in, err, "")
		}
		return htmlReply(http.StatusOK, a.messageHTML("Account unlocked", "You can sign in again.", "/login", "Sign in"))
	}
	return htmlReply(http.StatusOK, a.emailHTML(in, "Unlock your account", "Enter your address and we will send an unlock link if the account is locked.", a.cfg.PathPrefix+"/unlock", "Send unlock link"))
}

func (a *Auth) requestUnlock(in *incoming) *reply {
	_ = a.RequestUnlock(in.r.Context(), in.field("email"))
	if in.wantsJSON {
		return jsonReply(http.StatusOK, map[string]string{"message": "If that account is locked, an unlock link is on its way."})
	}
	return htmlReply(http.StatusOK, a.messageHTML("Check your inbox", "If that account is locked, an unlock link is on its way.", "/login", "Back to sign in"))
}

func (a *Auth) magic(in *incoming) *reply {
	if in.token() != "" {
		signIn, err := a.MagicSignIn(in.r.Context(), in.token(), in.sess)
		if err != nil {
			return a.authError(in, err, "")
		}
		return a.signedIn(in, signIn.User, false)
	}
	return htmlReply(http.StatusOK, a.emailHTML(in, "Sign in without a password", "We will email a short-lived, single-use link.", a.cfg.PathPrefix+"/magic", "Email me a link"))
}

func (a *Auth) requestMagic(in *incoming) *reply {
	_ = a.RequestMagicLink(in.r.Context(), in.field("email"))
	if in.wantsJSON {
		return jsonReply(http.StatusOK, map[string]string{"message": "If that address has an account, a sign-in link is on its way."})
	}
	return htmlReply(http.StatusOK, a.messageHTML("Check your inbox", "If that address has an account, a sign-in link is on its way.", "/login", "Back to sign in"))
}

func (a *Auth) session(in *incoming) *reply {
	if in.wantsJSON {
		var user any
		if in.user != nil {
			user = *in.user
		}
		return jsonReply(http.StatusOK, map[string]any{"user": user, "csrf_token": a.csrfToken(in.sess)})
	}
	if in.user == nil {
		return redirectReply(http.StatusSeeOther, a.cfg.PathPrefix+"/login")
	}
	google := ""
	if a.cfg.Google != nil {
		if in.user.GoogleConnected {
			google = ` · <span class=muted>Google connected</span>`
		} else {
			google = ` · <a href="` + a.cfg.PathPrefix + `/oauth/google/start">Connect Google</a>`
		}
	}
	return htmlReply(http.StatusOK, a.page("Your account", fmt.Sprintf("<h1>Your account</h1><p class=muted>Signed in as <strong>%s</strong>.</p><form method=post action=%q>%s<button class=secondary type=submit>Sign out</button></form><p class=links><a href=%q>Continue</a>%s</p>",
		html.EscapeString(in.user.Email), a.cfg.PathPrefix+"/logout", csrfField(a.csrfToken(in.sess)), a.cfg.AfterSignInPath, google)))
}

func (a *Auth) googleStart(in *incoming) *reply {
	target, err := a.GoogleStart(in.sess)
	if err != nil {
		return a.authError(in, err, "")
	}
	return redirectReply(http.StatusSeeOther, target)
}

func (a *Auth) googleCallback(in *incoming) *reply {
	signIn, err := a.GoogleCallback(in.r.Context(), in.values.Get("code"), in.values.Get("state"), in.clientIP, in.sess)
	if err != nil {
		return a.authError(in, err, "")
	}
	return a.signedIn(in, signIn.User, false)
}

func (a *Auth) authError(in *incoming, err error, htmlBody string) *reply {
	authErr, ok := err.(*Error)
	if !ok {
		authErr = internalError(err)
	}
	if in.wantsJSON || htmlBody == "" {
		if !in.wantsJSON && authErr.Status >= 500 {
			return a.errorReply(in, &Error{Status: authErr.Status, Message: "Authentication is temporarily unavailable."})
		}
		return a.errorReply(in, authErr)
	}
	rep := htmlReply(authErr.Status, htmlBody)
	return rep
}

func (a *Auth) rememberCookieName() string { return a.sess.CookieName + "_remember" }

func (a *Auth) rememberCookie(value string, maxAge int) *http.Cookie {
	return &http.Cookie{
		Name: a.rememberCookieName(), Value: value, Path: "/", MaxAge: maxAge,
		HttpOnly: true, Secure: a.cfg.SecureCookies, SameSite: http.SameSiteLaxMode,
	}
}

func csrfField(token string) string {
	return `<input type="hidden" name="authenticity_token" value="` + html.EscapeString(token) + `">`
}

func (a *Auth) page(title, content string) string {
	return `<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport content="width=device-width, initial-scale=1"><meta name=robots content=noindex><title>` +
		html.EscapeString(title) + ` · ` + html.EscapeString(a.cfg.AppName) + `</title><style>
:root{color-scheme:light dark;--bg:#f4f1ea;--card:#fffdf8;--ink:#1f2528;--muted:#667075;--line:#d9d3c7;--accent:#155e63;--danger:#a33a32}@media(prefers-color-scheme:dark){:root{--bg:#161a1b;--card:#202627;--ink:#eef0ec;--muted:#a2acab;--line:#394241;--accent:#7fc7c3;--danger:#ff8f86}}*{box-sizing:border-box}body{margin:0;min-height:100dvh;display:grid;place-items:center;padding:24px;background:var(--bg);color:var(--ink);font:16px/1.55 ui-sans-serif,system-ui,-apple-system,Segoe UI,sans-serif}main{width:min(100%,420px);background:var(--card);border:1px solid var(--line);border-radius:18px;padding:32px;box-shadow:0 14px 40px rgb(0 0 0/.08)}h1{margin:0 0 6px;font-size:1.65rem;letter-spacing:-.03em}p{margin:0 0 18px}.muted{color:var(--muted)}label{display:block;margin:14px 0;font-size:.9rem;font-weight:600}input[type=email],input[type=password]{display:block;width:100%;margin-top:6px;padding:11px 12px;border:1px solid var(--line);border-radius:10px;background:var(--bg);color:var(--ink);font:inherit}.check{display:flex;gap:8px;align-items:center;font-weight:400}button{width:100%;margin-top:8px;padding:12px 14px;border:0;border-radius:10px;background:var(--accent);color:var(--card);font:600 1rem/1 inherit;cursor:pointer}button.secondary{background:transparent;color:var(--ink);border:1px solid var(--line)}.error{color:var(--danger);border:1px solid var(--danger);border-radius:10px;padding:10px 12px;font-size:.9rem}.links{margin:16px 0 0;color:var(--muted);font-size:.9rem}a{color:var(--accent)}.google{display:block;text-align:center;padding:11px;border:1px solid var(--line);border-radius:10px;margin-top:14px;text-decoration:none}
</style></head><body><main>` + content + `</main></body></html>`
}

func (a *Auth) loginHTML(in *incoming, email, errMsg string) string {
	errorBlock := ""
	if errMsg != "" {
		errorBlock = `<p class="error" role="alert">` + html.EscapeString(errMsg) + `</p>`
	}
	google := ""
	if a.GoogleEnabled() {
		google = `<a class="google" href="` + a.cfg.PathPrefix + `/oauth/google/start">Continue with Google</a>`
	}
	return a.page("Sign in", `<h1>Welcome back</h1><p class=muted>Sign in to `+html.EscapeString(a.cfg.AppName)+`.</p>`+errorBlock+
		`<form method=post action="`+a.cfg.PathPrefix+`/login">`+csrfField(a.csrfToken(in.sess))+
		`<label>Email<input type=email name=email value="`+html.EscapeString(email)+`" autocomplete=email required autofocus></label>`+
		`<label>Password<input type=password name=password autocomplete=current-password required></label>`+
		`<label class=check><input type=checkbox name=remember_me value=1> Keep me signed in</label>`+
		`<button type=submit>Sign in</button></form>`+google+
		`<p class=links><a href="`+a.cfg.PathPrefix+`/password/forgot">Forgot your password?</a> · <a href="`+a.cfg.PathPrefix+`/register">Create an account</a> · <a href="`+a.cfg.PathPrefix+`/magic">Email me a link</a></p>`)
}

func (a *Auth) registerHTML(in *incoming, email, errMsg string) string {
	errorBlock := ""
	if errMsg != "" {
		errorBlock = `<p class="error" role="alert">` + html.EscapeString(errMsg) + `</p>`
	}
	min := a.cfg.MinPasswordLength
	return a.page("Create account", `<h1>Create your account</h1><p class=muted>One email, one password, no ceremony.</p>`+errorBlock+
		`<form method=post action="`+a.cfg.PathPrefix+`/register">`+csrfField(a.csrfToken(in.sess))+
		`<label>Email<input type=email name=email value="`+html.EscapeString(email)+`" autocomplete=email required autofocus></label>`+
		fmt.Sprintf(`<label>Password<input type=password name=password autocomplete=new-password minlength=%d required></label>`, min)+
		fmt.Sprintf(`<label>Confirm password<input type=password name=password_confirmation autocomplete=new-password minlength=%d required></label>`, min)+
		`<button type=submit>Create account</button></form><p class=links><a href="`+a.cfg.PathPrefix+`/login">Already registered? Sign in</a></p>`)
}

func (a *Auth) emailHTML(in *incoming, title, intro, action, submit string) string {
	return a.page(title, `<h1>`+html.EscapeString(title)+`</h1><p class=muted>`+html.EscapeString(intro)+`</p>`+
		`<form method=post action="`+html.EscapeString(action)+`">`+csrfField(a.csrfToken(in.sess))+
		`<label>Email<input type=email name=email autocomplete=email required autofocus></label><button type=submit>`+html.EscapeString(submit)+`</button></form>`+
		`<p class=links><a href="`+a.cfg.PathPrefix+`/login">Back to sign in</a></p>`)
}

func (a *Auth) resetHTML(in *incoming, token, errMsg string) string {
	errorBlock := ""
	if errMsg != "" {
		errorBlock = `<p class="error" role="alert">` + html.EscapeString(errMsg) + `</p>`
	}
	min := a.cfg.MinPasswordLength
	return a.page("Choose password", `<h1>Choose a new password</h1><p class=muted>The link works once. Older sessions are signed out when you save.</p>`+errorBlock+
		`<form method=post action="`+a.cfg.PathPrefix+`/password/reset">`+csrfField(a.csrfToken(in.sess))+`<input type=hidden name=token value="`+html.EscapeString(token)+`">`+
		fmt.Sprintf(`<label>New password<input type=password name=password autocomplete=new-password minlength=%d required autofocus></label>`, min)+
		fmt.Sprintf(`<label>Confirm password<input type=password name=password_confirmation autocomplete=new-password minlength=%d required></label>`, min)+
		`<button type=submit>Save password</button></form><p class=links><a href="`+a.cfg.PathPrefix+`/login">Back to sign in</a></p>`)
}

func (a *Auth) messageHTML(title, body, href, label string) string {
	return a.page(title, `<h1>`+html.EscapeString(title)+`</h1><p class=muted>`+html.EscapeString(body)+`</p><p class=links><a href="`+html.EscapeString(href)+`">`+html.EscapeString(label)+`</a></p>`)
}
