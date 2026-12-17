package auth

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"net/url"
	"regexp"
	"strings"
	"testing"
	"time"
)

const password = "correct horse battery staple"

type testEnv struct {
	auth   *Auth
	mailer *MemoryMailer
	server *httptest.Server
	client *http.Client
	jar    http.CookieJar
}

func newEnv(t *testing.T, mutate func(*Config)) *testEnv {
	t.Helper()
	cfg := DefaultConfig()
	cfg.BaseURL = "http://example.test"
	mailer := NewMemoryMailer()
	cfg.Mailer = mailer
	if mutate != nil {
		mutate(&cfg)
	}
	a, err := New(cfg)
	if err != nil {
		t.Fatal(err)
	}
	jar, _ := cookiejar.New(nil)
	client := &http.Client{Jar: jar, CheckRedirect: func(*http.Request, []*http.Request) error {
		return http.ErrUseLastResponse
	}}
	return &testEnv{auth: a, mailer: mailer, server: httptest.NewServer(a.Handler()), client: client, jar: jar}
}

func (e *testEnv) close() { e.server.Close() }

func (e *testEnv) get(t *testing.T, path string) *http.Response {
	t.Helper()
	resp, err := e.client.Get(e.server.URL + path)
	if err != nil {
		t.Fatal(err)
	}
	return resp
}

func (e *testEnv) post(t *testing.T, path string, form url.Values, csrf string) *http.Response {
	t.Helper()
	req, _ := http.NewRequest(http.MethodPost, e.server.URL+path, strings.NewReader(form.Encode()))
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	if csrf != "" {
		req.Header.Set("X-CSRF-Token", csrf)
	}
	resp, err := e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	return resp
}

func body(t *testing.T, resp *http.Response) string {
	t.Helper()
	defer resp.Body.Close()
	b, _ := io.ReadAll(resp.Body)
	return string(b)
}

var csrfRE = regexp.MustCompile(`name="authenticity_token" value="([^"]+)"`)

func csrfFrom(t *testing.T, html string) string {
	t.Helper()
	m := csrfRE.FindStringSubmatch(html)
	if len(m) != 2 {
		t.Fatalf("no CSRF field in %q", html)
	}
	return m[1]
}

func (e *testEnv) csrf(t *testing.T) string {
	t.Helper()
	resp := e.get(t, "/auth/login")
	if resp.StatusCode == 200 {
		return csrfFrom(t, body(t, resp))
	}
	resp.Body.Close()
	req, _ := http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	req.Header.Set("Accept", "application/json")
	resp, err := e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	var payload struct {
		CSRF string `json:"csrf_token"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&payload); err != nil {
		t.Fatal(err)
	}
	return payload.CSRF
}

func (e *testEnv) register(t *testing.T, email string) {
	t.Helper()
	token := e.csrf(t)
	resp := e.post(t, "/auth/register", url.Values{
		"authenticity_token": {token}, "email": {email},
		"password": {password}, "password_confirmation": {password},
	}, "")
	if resp.StatusCode != http.StatusSeeOther && resp.StatusCode != http.StatusOK {
		t.Fatalf("register: %s: %s", resp.Status, body(t, resp))
	}
	resp.Body.Close()
}

func (e *testEnv) login(t *testing.T, email, pass string, remember bool) *http.Response {
	t.Helper()
	token := e.csrf(t)
	v := url.Values{"authenticity_token": {token}, "email": {email}, "password": {pass}}
	if remember {
		v.Set("remember_me", "1")
	}
	return e.post(t, "/auth/login", v, "")
}

func (e *testEnv) logout(t *testing.T) {
	t.Helper()
	resp := e.post(t, "/auth/logout", url.Values{"authenticity_token": {e.csrf(t)}}, "")
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("logout: %s", resp.Status)
	}
	resp.Body.Close()
}

func serviceSession(a *Auth) *Session {
	return a.Sessions().Load(httptest.NewRequest(http.MethodGet, "/", nil))
}

func lastToken(t *testing.T, mailer *MemoryMailer, purpose string) string {
	t.Helper()
	mail, ok := mailer.Last(purpose)
	if !ok {
		t.Fatalf("no %s mail", purpose)
	}
	i := strings.LastIndex(mail.Body, "token=")
	if i < 0 {
		t.Fatalf("no token in %q", mail.Body)
	}
	return strings.Fields(mail.Body[i+len("token="):])[0]
}

func TestHTTPRegisterLoginSessionLogoutAndCSRF(t *testing.T) {
	e := newEnv(t, nil)
	defer e.close()

	// A POST without CSRF is refused.
	resp := e.post(t, "/auth/register", url.Values{
		"email": {"ada@example.com"}, "password": {password}, "password_confirmation": {password},
	}, "")
	if resp.StatusCode != http.StatusForbidden {
		t.Fatalf("missing CSRF: %s", resp.Status)
	}

	e.register(t, "ada@example.com")
	resp = e.get(t, "/auth/session")
	// HTML session redirects, JSON returns the user.
	req, _ := http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	req.Header.Set("Accept", "application/json")
	resp, err := e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if resp.StatusCode != 200 || !strings.Contains(body(t, resp), "ada@example.com") {
		t.Fatalf("session: %s", resp.Status)
	}

	// JSON clients get the CSRF token from /session and send it in a header.
	req, _ = http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	req.Header.Set("Accept", "application/json")
	resp, err = e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	var sessionBody struct {
		CSRF string `json:"csrf_token"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&sessionBody); err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	req, _ = http.NewRequest(http.MethodPost, e.server.URL+"/auth/logout", nil)
	req.Header.Set("X-CSRF-Token", sessionBody.CSRF)
	resp, err = e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("logout: %s", resp.Status)
	}
	resp.Body.Close()

	resp = e.login(t, "ada@example.com", password, false)
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("login after logout: %s", resp.Status)
	}
	resp.Body.Close()
}

func TestJSONBodyLoginAndGoogleButton(t *testing.T) {
	e := newEnv(t, func(c *Config) {
		c.Google = &GoogleConfig{ClientID: "id", ClientSecret: "secret"}
	})
	defer e.close()
	e.register(t, "ada@example.com")
	logout := e.post(t, "/auth/logout", url.Values{"authenticity_token": {e.csrf(t)}}, "")
	logout.Body.Close()
	loginPage := body(t, e.get(t, "/auth/login"))
	if !strings.Contains(loginPage, "Continue with Google") {
		t.Fatal("Google button missing from login page")
	}
	csrf := e.csrf(t)
	payload := `{"email":"ada@example.com","password":"` + password + `"}`
	req, _ := http.NewRequest(http.MethodPost, e.server.URL+"/auth/login", strings.NewReader(payload))
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Accept", "application/json")
	req.Header.Set("X-CSRF-Token", csrf)
	resp, err := e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if resp.StatusCode != 200 || !strings.Contains(body(t, resp), "ada@example.com") {
		t.Fatalf("JSON login: %s", resp.Status)
	}
}

func TestResetRevokesEveryOlderSession(t *testing.T) {
	e := newEnv(t, nil)
	defer e.close()
	e.register(t, "ada@example.com")

	first := serviceSession(e.auth)
	if _, err := e.auth.SignIn(context.Background(), "ada@example.com", password, false, "", first); err != nil {
		t.Fatal(err)
	}
	second := serviceSession(e.auth)
	if _, err := e.auth.SignIn(context.Background(), "ada@example.com", password, false, "", second); err != nil {
		t.Fatal(err)
	}
	if err := e.auth.RequestPasswordReset(context.Background(), "ada@example.com"); err != nil {
		t.Fatal(err)
	}
	raw := lastToken(t, e.mailer, PurposeReset)
	newPassword := "a brand new password"
	if _, err := e.auth.ResetPassword(context.Background(), raw, newPassword, newPassword, second); err != nil {
		t.Fatal(err)
	}
	for name, sess := range map[string]*Session{"first": first, "second": second} {
		user, err := e.auth.CurrentUser(context.Background(), sess)
		if err != nil {
			t.Fatalf("%s session after reset: %v", name, err)
		}
		if user != nil {
			t.Fatalf("%s session survived a password reset", name)
		}
	}
}

func TestResetSendsSecurityNotice(t *testing.T) {
	e := newEnv(t, nil)
	defer e.close()
	e.register(t, "ada@example.com")
	if err := e.auth.RequestPasswordReset(context.Background(), "ada@example.com"); err != nil {
		t.Fatal(err)
	}
	raw := lastToken(t, e.mailer, PurposeReset)
	newPassword := "a brand new password"
	if _, err := e.auth.ResetPassword(context.Background(), raw, newPassword, newPassword, serviceSession(e.auth)); err != nil {
		t.Fatal(err)
	}
	notice, ok := e.mailer.Last(PurposeSecurity)
	if !ok {
		t.Fatal("reset sent no security notice")
	}
	if notice.To != "ada@example.com" || notice.Subject != "Your password was reset" {
		t.Fatalf("security notice = %+v", notice)
	}
	wantBody := "The password for your iron account was reset. Every other session, API token and one-time link was revoked. If you did not do this, contact the application owner."
	if notice.Body != wantBody {
		t.Fatalf("security notice body = %q, want %q", notice.Body, wantBody)
	}
}

type failingRememberDeleteStore struct {
	Store
}

func (s failingRememberDeleteStore) DeleteTokens(ctx context.Context, userID int64, purpose string) error {
	if purpose == PurposeRemember {
		return errors.New("remember-token store unavailable")
	}
	return s.Store.DeleteTokens(ctx, userID, purpose)
}

func TestResetFailsClosedWhenRememberTokensCannotBeDeleted(t *testing.T) {
	base := NewMemoryStore()
	e := newEnv(t, func(c *Config) { c.Store = failingRememberDeleteStore{Store: base} })
	defer e.close()
	e.register(t, "ada@example.com")

	if err := e.auth.RequestPasswordReset(context.Background(), "ada@example.com"); err != nil {
		t.Fatal(err)
	}
	raw := lastToken(t, e.mailer, PurposeReset)
	newPassword := "a completely new password"
	if _, err := e.auth.ResetPassword(context.Background(), raw, newPassword, newPassword, nil); err == nil {
		t.Fatal("reset succeeded while remember tokens could not be revoked")
	}

	// The password update must not have happened.
	if _, err := e.auth.SignIn(context.Background(), "ada@example.com", password, false, "", serviceSession(e.auth)); err != nil {
		t.Fatalf("old password stopped working after a failed reset: %v", err)
	}
	if _, err := e.auth.SignIn(context.Background(), "ada@example.com", newPassword, false, "", serviceSession(e.auth)); err == nil {
		t.Fatal("new password was accepted after a failed reset")
	}
}

func TestOneTimeTokensAreStoredAsDigests(t *testing.T) {
	store := NewMemoryStore()
	e := newEnv(t, func(c *Config) { c.Store = store })
	defer e.close()
	e.register(t, "ada@example.com")
	if err := e.auth.RequestPasswordReset(context.Background(), "ada@example.com"); err != nil {
		t.Fatal(err)
	}
	raw := lastToken(t, e.mailer, PurposeReset)
	if _, ok := store.tokens[raw]; ok {
		t.Fatal("the raw reset token reached the store")
	}
	if _, ok := store.tokens[digestToken(raw)]; !ok {
		t.Fatal("the reset token digest is missing from the store")
	}
}

func TestCrossOriginProtectionBlocksAForeignStateChange(t *testing.T) {
	e := newEnv(t, func(c *Config) { c.CrossOriginProtection = true })
	defer e.close()
	e.register(t, "ada@example.com")
	token := e.csrf(t)
	form := url.Values{"authenticity_token": {token}, "email": {"ada@example.com"}}.Encode()

	foreign, _ := http.NewRequest(http.MethodPost, e.server.URL+"/auth/password/forgot", strings.NewReader(form))
	foreign.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	foreign.Header.Set("Origin", "https://evil.example")
	resp, err := e.client.Do(foreign)
	if err != nil {
		t.Fatal(err)
	}
	if resp.StatusCode != http.StatusForbidden {
		t.Fatalf("foreign origin status = %s, want 403", resp.Status)
	}
	resp.Body.Close()

	same, _ := http.NewRequest(http.MethodPost, e.server.URL+"/auth/password/forgot", strings.NewReader(form))
	same.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	same.Header.Set("Origin", e.server.URL)
	resp, err = e.client.Do(same)
	if err != nil {
		t.Fatal(err)
	}
	if resp.StatusCode != http.StatusOK {
		t.Fatalf("same-origin status = %s, want 200", resp.Status)
	}
	resp.Body.Close()
}

func TestTrailingSlashDoesNotRedirectALoginPost(t *testing.T) {
	e := newEnv(t, nil)
	defer e.close()
	req := httptest.NewRequest(http.MethodPost, "/auth/login/", strings.NewReader("email=ada%40example.com&password=wrong"))
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	recorder := httptest.NewRecorder()
	e.auth.Handler().ServeHTTP(recorder, req)
	if recorder.Code >= 300 && recorder.Code < 400 {
		t.Fatalf("POST /auth/login/ redirected with %d to %q", recorder.Code, recorder.Header().Get("Location"))
	}
	if recorder.Code != http.StatusNotFound && recorder.Code != http.StatusMethodNotAllowed {
		t.Fatalf("POST /auth/login/ status = %d, want 404 or 405", recorder.Code)
	}
}

func TestRememberMeResumesInNewClient(t *testing.T) {
	e := newEnv(t, nil)
	defer e.close()
	e.register(t, "ada@example.com")
	resp := e.login(t, "ada@example.com", password, true)
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("remember login: %s %s", resp.Status, body(t, resp))
	}
	resp.Body.Close()

	base, _ := url.Parse(e.server.URL)
	cookies := e.jar.Cookies(base)
	var remember string
	for _, c := range cookies {
		if strings.HasSuffix(c.Name, "_remember") {
			remember = c.Value
		}
	}
	if remember == "" {
		t.Fatal("remember cookie missing")
	}
	jar, _ := cookiejar.New(nil)
	jar.SetCookies(base, []*http.Cookie{{Name: e.auth.Sessions().CookieName + "_remember", Value: remember, Path: "/"}})
	client := &http.Client{Jar: jar}
	req, _ := http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	req.Header.Set("Accept", "application/json")
	resp, err := client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if resp.StatusCode != 200 || !strings.Contains(body(t, resp), "ada@example.com") {
		t.Fatalf("remember resume: %s", resp.Status)
	}
}

func TestResetIsSingleUseAndExpires(t *testing.T) {
	now := time.Now()
	e := newEnv(t, func(c *Config) {
		c.Now = func() time.Time { return now }
		c.ResetWithin = time.Minute
	})
	defer e.close()
	e.register(t, "ada@example.com")
	resp := e.post(t, "/auth/password/forgot", url.Values{
		"authenticity_token": {e.csrf(t)}, "email": {"ada@example.com"},
	}, "")
	if resp.StatusCode != 200 {
		t.Fatalf("forgot: %s", resp.Status)
	}
	resp.Body.Close()
	raw := lastToken(t, e.mailer, PurposeReset)
	if _, err := e.auth.ResetPassword(context.Background(), raw, "a brand new password", "a brand new password", serviceSession(e.auth)); err != nil {
		t.Fatal(err)
	}
	if _, err := e.auth.ResetPassword(context.Background(), raw, "another new password", "another new password", serviceSession(e.auth)); err == nil {
		t.Fatal("reset token was replayable")
	}

	// Expiry is checked against the configured clock.
	e.auth.RequestPasswordReset(context.Background(), "ada@example.com")
	raw = lastToken(t, e.mailer, PurposeReset)
	now = now.Add(2 * time.Minute)
	if _, err := e.auth.ResetPassword(context.Background(), raw, "a third new password", "a third new password", serviceSession(e.auth)); err == nil {
		t.Fatal("expired reset token was accepted")
	}
}

func TestHTTPResetCanSignInAfterReset(t *testing.T) {
	e := newEnv(t, func(c *Config) { c.SignInAfterReset = true })
	defer e.close()
	e.register(t, "ada@example.com")
	csrf := e.csrf(t)
	resp := e.post(t, "/auth/password/forgot", url.Values{"authenticity_token": {csrf}, "email": {"ada@example.com"}}, "")
	if resp.StatusCode != 200 {
		t.Fatalf("forgot: %s", resp.Status)
	}
	resp.Body.Close()
	raw := lastToken(t, e.mailer, PurposeReset)
	resp = e.post(t, "/auth/password/reset", url.Values{
		"authenticity_token": {csrf}, "token": {raw},
		"password": {"a brand new password"}, "password_confirmation": {"a brand new password"},
	}, "")
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("reset: %s %s", resp.Status, body(t, resp))
	}
	resp.Body.Close()
	req, _ := http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	req.Header.Set("Accept", "application/json")
	resp, err := e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if resp.StatusCode != 200 || !strings.Contains(body(t, resp), "ada@example.com") {
		t.Fatalf("reset session: %s", resp.Status)
	}
}

func TestConfirmationBlocksUntilUsed(t *testing.T) {
	e := newEnv(t, func(c *Config) { c.Confirmable = true })
	defer e.close()
	e.register(t, "ada@example.com")
	resp := e.login(t, "ada@example.com", password, false)
	if resp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("unconfirmed login: %s", resp.Status)
	}
	resp.Body.Close()
	raw := lastToken(t, e.mailer, PurposeConfirmation)
	user, err := e.auth.Confirm(context.Background(), raw)
	if err != nil || !user.Confirmed {
		t.Fatalf("confirm: %v %+v", err, user)
	}
	resp = e.login(t, "ada@example.com", password, false)
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("confirmed login: %s", resp.Status)
	}
	resp.Body.Close()
}

func TestLockoutUnlockAndThrottle(t *testing.T) {
	e := newEnv(t, func(c *Config) {
		c.MaxAttempts = 2
		c.ThrottleAttempts = 20
	})
	defer e.close()
	e.register(t, "ada@example.com")
	for i := 0; i < 2; i++ {
		resp := e.login(t, "ada@example.com", "wrong", false)
		if resp.StatusCode != http.StatusUnauthorized {
			t.Fatalf("wrong password %d: %s", i, resp.Status)
		}
		resp.Body.Close()
	}
	resp := e.login(t, "ada@example.com", password, false)
	if resp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("locked login should be indistinguishable from a bad password: %s", resp.Status)
	}
	resp.Body.Close()
	req, _ := http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	req.Header.Set("Accept", "application/json")
	resp, err := e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(body(t, resp), "ada@example.com") {
		t.Fatal("locked account's old session stayed authenticated")
	}
	raw := lastToken(t, e.mailer, PurposeUnlock)
	user, err := e.auth.Unlock(context.Background(), raw)
	if err != nil || user.Locked {
		t.Fatalf("unlock: %v %+v", err, user)
	}
	resp = e.login(t, "ada@example.com", password, false)
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("after unlock: %s", resp.Status)
	}
	resp.Body.Close()

	throttleEnv := newEnv(t, func(c *Config) {
		c.MaxAttempts = 10
		c.ThrottleAttempts = 2
	})
	defer throttleEnv.close()
	throttleEnv.register(t, "grace@example.com")
	for i := 0; i < 2; i++ {
		resp = throttleEnv.login(t, "grace@example.com", "wrong", false)
		resp.Body.Close()
	}
	resp = throttleEnv.login(t, "grace@example.com", password, false)
	if resp.StatusCode != http.StatusTooManyRequests {
		t.Fatalf("throttled login: %s", resp.Status)
	}
	resp.Body.Close()
}

// authStatus returns the HTTP status an auth error carries.
func authStatus(t *testing.T, err error) int {
	t.Helper()
	if err == nil {
		t.Fatal("want an auth error, got nil")
	}
	var failure *Error
	if !errors.As(err, &failure) {
		t.Fatalf("want an auth error, got %v", err)
	}
	return failure.Status
}

func TestSignInBudgetsTheClientIP(t *testing.T) {
	cfg := DefaultConfig()
	cfg.MaxAttempts = 100
	cfg.ThrottleAttempts = 2
	a, err := New(cfg)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	// Eight distinct addresses from one host are one bucket, four times the
	// account budget.
	for i := 0; i < 8; i++ {
		_, err := a.SignIn(ctx, fmt.Sprintf("ipspray%d@example.com", i), "wrong-password", false, "198.51.100.7", nil)
		if got := authStatus(t, err); got != http.StatusUnauthorized {
			t.Fatalf("spray attempt %d: %d, want 401", i+1, got)
		}
	}
	_, err = a.SignIn(ctx, "ipspray8@example.com", "wrong-password", false, "198.51.100.7", nil)
	if got := authStatus(t, err); got != http.StatusTooManyRequests {
		t.Fatalf("ninth address from one host: %d, want 429", got)
	}
	// A different address starts with its own budget.
	_, err = a.SignIn(ctx, "ipspray9@example.com", "wrong-password", false, "198.51.100.8", nil)
	if got := authStatus(t, err); got != http.StatusUnauthorized {
		t.Fatalf("a new address: %d, want 401", got)
	}
}

func TestSharedIPKeepsThePerAccountBudget(t *testing.T) {
	cfg := DefaultConfig()
	cfg.MaxAttempts = 100
	cfg.ThrottleAttempts = 2
	a, err := New(cfg)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	for _, email := range []string{"ada@example.com", "grace@example.com"} {
		if _, err := a.Register(ctx, email, password, password); err != nil {
			t.Fatalf("register %s: %v", email, err)
		}
	}

	for i := 0; i < 2; i++ {
		_, err := a.SignIn(ctx, "ada@example.com", "wrong-password", false, "203.0.113.7", nil)
		if got := authStatus(t, err); got != http.StatusUnauthorized {
			t.Fatalf("ada attempt %d: %d, want 401", i+1, got)
		}
	}
	_, err = a.SignIn(ctx, "ada@example.com", password, false, "203.0.113.7", nil)
	if got := authStatus(t, err); got != http.StatusTooManyRequests {
		t.Fatalf("ada over the account budget: %d, want 429", got)
	}

	// The second account shares the address but not the account window.
	_, err = a.SignIn(ctx, "grace@example.com", "wrong-password", false, "203.0.113.7", nil)
	if got := authStatus(t, err); got != http.StatusUnauthorized {
		t.Fatalf("grace on the shared address: %d, want 401", got)
	}

	// A successful sign-in clears the account window, not the address one.
	if _, err := a.SignIn(ctx, "grace@example.com", password, false, "203.0.113.7", serviceSession(a)); err != nil {
		t.Fatalf("grace signs in: %v", err)
	}
	for i := 0; i < 2; i++ {
		_, err := a.SignIn(ctx, "grace@example.com", "wrong-password", false, "203.0.113.7", nil)
		if got := authStatus(t, err); got != http.StatusUnauthorized {
			t.Fatalf("grace after the clear, attempt %d: %d, want 401", i+1, got)
		}
	}
}

func TestForwardedClientIPIsOnlyTrustedWhenConfigured(t *testing.T) {
	build := func(trust bool) *Auth {
		cfg := DefaultConfig()
		cfg.TrustProxyHeaders = trust
		a, err := New(cfg)
		if err != nil {
			t.Fatal(err)
		}
		return a
	}
	request := httptest.NewRequest(http.MethodPost, "/auth/login", nil)
	request.RemoteAddr = "192.0.2.5:4321"
	request.Header.Set("X-Forwarded-For", "203.0.113.9, 10.0.0.1")
	request.Header.Set("X-Real-IP", "203.0.113.10")

	if got := build(false).clientIP(request); got != "192.0.2.5" {
		t.Fatalf("untrusted headers: %q, want the socket peer", got)
	}
	trusted := build(true)
	if got := trusted.clientIP(request); got != "203.0.113.9" {
		t.Fatalf("trusted X-Forwarded-For: %q, want the first hop", got)
	}
	request.Header.Del("X-Forwarded-For")
	if got := trusted.clientIP(request); got != "203.0.113.10" {
		t.Fatalf("trusted X-Real-IP: %q", got)
	}
	request.Header.Del("X-Real-IP")
	if got := trusted.clientIP(request); got != "192.0.2.5" {
		t.Fatalf("trusted proxy without a header: %q, want the socket peer", got)
	}
}

type fakeGoogle struct {
	profile GoogleProfile
	err     error
}

func (f fakeGoogle) Exchange(context.Context, string, string) (GoogleProfile, error) {
	return f.profile, f.err
}

func TestSignInRefusesAStaleCredentialSnapshot(t *testing.T) {
	e := newEnv(t, nil)
	defer e.close()
	e.register(t, "ada@example.com")
	ctx := context.Background()
	stale, err := e.auth.store.UserByEmail(ctx, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	fresh := *stale
	fresh.PasswordHash = "changed"
	fresh.SessionVersion++
	if err := e.auth.store.UpdateUser(ctx, &fresh); err != nil {
		t.Fatal(err)
	}
	if _, err := e.auth.completeSignIn(ctx, stale, false, "", serviceSession(e.auth)); err == nil {
		t.Fatal("stale credential snapshot was allowed to sign in")
	} else if authErr, ok := err.(*Error); !ok || authErr.Status != http.StatusConflict {
		t.Fatalf("stale credential error: %v", err)
	}
}

func TestGoogleOneClickAndRejections(t *testing.T) {
	cfg := func(c *Config) {
		c.Google = &GoogleConfig{ClientID: "id", ClientSecret: "secret"}
	}
	e := newEnv(t, cfg)
	defer e.close()
	e.auth.google = fakeGoogle{profile: GoogleProfile{Subject: "google-1", Email: "Ada@Example.com", EmailVerified: true}}
	resp := e.get(t, "/auth/oauth/google/start")
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("google start: %s", resp.Status)
	}
	location, _ := url.Parse(resp.Header.Get("Location"))
	state := location.Query().Get("state")
	if state == "" || !strings.HasPrefix(location.String(), googleAuthURL) {
		t.Fatalf("bad Google URL: %s", location)
	}
	resp.Body.Close()
	resp = e.get(t, "/auth/oauth/google/callback?code=abc&state="+url.QueryEscape(state))
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("google callback: %s %s", resp.Status, body(t, resp))
	}
	resp.Body.Close()
	req, _ := http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	req.Header.Set("Accept", "application/json")
	resp, err := e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if resp.StatusCode != 200 || !strings.Contains(body(t, resp), "ada@example.com") {
		t.Fatalf("google session: %s", resp.Status)
	}

	e.auth.google = fakeGoogle{profile: GoogleProfile{Subject: "google-2", Email: "bad@example.com", EmailVerified: false}}
	resp = e.get(t, "/auth/oauth/google/start")
	location, _ = url.Parse(resp.Header.Get("Location"))
	resp.Body.Close()
	resp = e.get(t, "/auth/oauth/google/callback?code=abc&state="+url.QueryEscape(location.Query().Get("state")))
	if resp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("unverified email: %s", resp.Status)
	}
	resp.Body.Close()

	// A locked local account stays locked when Google returns its address.
	locked := newEnv(t, func(c *Config) {
		c.Google = &GoogleConfig{ClientID: "id", ClientSecret: "secret"}
		c.MaxAttempts = 1
	})
	defer locked.close()
	locked.register(t, "locked@example.com")
	r := locked.login(t, "locked@example.com", "wrong", false)
	r.Body.Close()
	locked.auth.google = fakeGoogle{profile: GoogleProfile{Subject: "google-3", Email: "locked@example.com", EmailVerified: true}}
	r = locked.get(t, "/auth/oauth/google/start")
	location, _ = url.Parse(r.Header.Get("Location"))
	r.Body.Close()
	r = locked.get(t, "/auth/oauth/google/callback?code=abc&state="+url.QueryEscape(location.Query().Get("state")))
	if r.StatusCode != http.StatusConflict {
		t.Fatalf("locked Google must not adopt the password account: %s", r.Status)
	}
	r.Body.Close()
}

func TestSigningInWithoutRememberRetiresThePreviousRememberCookie(t *testing.T) {
	e := newEnv(t, nil)
	defer e.close()
	ctx := context.Background()
	if _, err := e.auth.Register(ctx, "ada@example.com", password, password); err != nil {
		t.Fatal(err)
	}
	if _, err := e.auth.Register(ctx, "grace@example.com", password, password); err != nil {
		t.Fatal(err)
	}
	resp := e.login(t, "ada@example.com", password, true)
	resp.Body.Close()
	var stale string
	serverURL, _ := url.Parse(e.server.URL)
	for _, cookie := range e.jar.Cookies(serverURL) {
		if cookie.Name == e.auth.rememberCookieName() {
			stale = cookie.Value
		}
	}
	if stale == "" {
		t.Fatal("remember cookie was not issued")
	}
	resp = e.login(t, "grace@example.com", password, false)
	resp.Body.Close()
	req, _ := http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	req.Header.Set("Accept", "application/json")
	req.AddCookie(&http.Cookie{Name: e.auth.rememberCookieName(), Value: stale})
	fresh := &http.Client{}
	resp, err := fresh.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	text := body(t, resp)
	if strings.Contains(text, "ada@example.com") {
		t.Fatal("stale remember cookie resumed the previous account")
	}
}

func TestGoogleSubjectWinsWhenGoogleChangesTheEmail(t *testing.T) {
	e := newEnv(t, func(c *Config) {
		c.Google = &GoogleConfig{ClientID: "id", ClientSecret: "secret"}
	})
	defer e.close()
	e.register(t, "ada@example.com")
	e.logout(t)
	ctx := context.Background()
	u, err := e.auth.store.UserByEmail(ctx, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	u.OAuthProvider = "google"
	u.OAuthSubject = "google-stable"
	if err := e.auth.store.UpdateUser(ctx, u); err != nil {
		t.Fatal(err)
	}
	token := e.csrf(t)
	resp := e.post(t, "/auth/password/forgot", url.Values{"authenticity_token": {token}, "email": {"ada@example.com"}}, "")
	resp.Body.Close()
	reset := lastToken(t, e.mailer, PurposeReset)
	e.auth.google = fakeGoogle{profile: GoogleProfile{Subject: "google-stable", Email: "ada.new@example.com", EmailVerified: true}}
	resp = e.get(t, "/auth/oauth/google/start")
	location, _ := url.Parse(resp.Header.Get("Location"))
	resp.Body.Close()
	resp = e.get(t, "/auth/oauth/google/callback?code=abc&state="+url.QueryEscape(location.Query().Get("state")))
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("google callback: %s %s", resp.Status, body(t, resp))
	}
	resp.Body.Close()
	req, _ := http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	req.Header.Set("Accept", "application/json")
	resp, err = e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(body(t, resp), "ada.new@example.com") {
		t.Fatal("changed Google address did not rehome the linked local account")
	}
	if _, err := e.auth.store.UserByEmail(ctx, "ada@example.com"); !errors.Is(err, ErrNotFound) {
		t.Fatal("the old address still maps to the account")
	}
	if _, err := e.auth.store.UserByEmail(ctx, "ada.new@example.com"); err != nil {
		t.Fatal("the new address does not map to the account")
	}
	if _, err := e.auth.store.ConsumeToken(ctx, reset, PurposeReset); !errors.Is(err, ErrNotFound) {
		t.Fatal("reset link for the old address survived the rehome")
	}
}

func TestGoogleDoesNotAdoptAnExistingPasswordAccount(t *testing.T) {
	e := newEnv(t, func(c *Config) {
		c.Google = &GoogleConfig{ClientID: "id", ClientSecret: "secret"}
	})
	defer e.close()
	e.register(t, "victim@example.com")
	e.logout(t)
	e.auth.google = fakeGoogle{profile: GoogleProfile{Subject: "attacker-google", Email: "victim@example.com", EmailVerified: true}}
	resp := e.get(t, "/auth/oauth/google/start")
	location, _ := url.Parse(resp.Header.Get("Location"))
	resp.Body.Close()
	resp = e.get(t, "/auth/oauth/google/callback?code=abc&state="+url.QueryEscape(location.Query().Get("state")))
	text := body(t, resp)
	if resp.StatusCode != http.StatusConflict {
		t.Fatalf("Google adopted a password account: %s %s", resp.Status, text)
	}
	if !strings.Contains(text, "reset it if you do not know it") || !strings.Contains(text, "Reset your password") {
		t.Fatalf("refusal does not offer password recovery: %s", text)
	}
	ctx := context.Background()
	u, err := e.auth.store.UserByEmail(ctx, "victim@example.com")
	if err != nil {
		t.Fatal(err)
	}
	if u.OAuthSubject != "" {
		t.Fatal("refused Google login still linked the attacker subject")
	}
	r := e.login(t, "victim@example.com", password, false)
	if r.StatusCode != http.StatusSeeOther {
		t.Fatalf("password owner lost access: %s", r.Status)
	}
	r.Body.Close()
}

func TestSignedInUserCanConnectGoogleToTheirAccount(t *testing.T) {
	e := newEnv(t, func(c *Config) {
		c.Google = &GoogleConfig{ClientID: "id", ClientSecret: "secret"}
	})
	defer e.close()
	e.register(t, "ada@example.com")
	resp := e.login(t, "ada@example.com", password, false)
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("login: %s", resp.Status)
	}
	resp.Body.Close()
	resp = e.get(t, "/auth/session")
	if !strings.Contains(body(t, resp), "Connect Google") {
		t.Fatal("account page does not offer Google connection")
	}
	e.auth.google = fakeGoogle{profile: GoogleProfile{Subject: "google-ada", Email: "ada@example.com", EmailVerified: true}}
	resp = e.get(t, "/auth/oauth/google/start")
	location, _ := url.Parse(resp.Header.Get("Location"))
	resp.Body.Close()
	resp = e.get(t, "/auth/oauth/google/callback?code=abc&state="+url.QueryEscape(location.Query().Get("state")))
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("connect Google: %s %s", resp.Status, body(t, resp))
	}
	resp.Body.Close()
	ctx := context.Background()
	u, err := e.auth.store.UserByEmail(ctx, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	if u.OAuthSubject != "google-ada" {
		t.Fatal("signed-in Google connection was not stored")
	}
	resp = e.get(t, "/auth/session")
	if !strings.Contains(body(t, resp), "Google connected") {
		t.Fatal("account page does not show the linked Google account")
	}
}

func TestSignedInGoogleLinkRejectsAMismatchedAccount(t *testing.T) {
	e := newEnv(t, func(c *Config) {
		c.Google = &GoogleConfig{ClientID: "id", ClientSecret: "secret"}
	})
	defer e.close()
	e.register(t, "ada@example.com")
	e.auth.google = fakeGoogle{profile: GoogleProfile{Subject: "google-other", Email: "grace@example.com", EmailVerified: true}}
	resp := e.get(t, "/auth/oauth/google/start")
	location, _ := url.Parse(resp.Header.Get("Location"))
	resp.Body.Close()
	resp = e.get(t, "/auth/oauth/google/callback?code=abc&state="+url.QueryEscape(location.Query().Get("state")))
	if resp.StatusCode != http.StatusConflict {
		t.Fatalf("mismatched signed-in Google link: %s %s", resp.Status, body(t, resp))
	}
	resp.Body.Close()
	req, _ := http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	req.Header.Set("Accept", "application/json")
	resp, err := e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(body(t, resp), "ada@example.com") {
		t.Fatal("failed link changed the signed-in account")
	}
}

func TestSignedInGoogleLinkRejectsAnotherAccountsSubject(t *testing.T) {
	e := newEnv(t, func(c *Config) {
		c.Google = &GoogleConfig{ClientID: "id", ClientSecret: "secret"}
	})
	defer e.close()
	e.register(t, "grace@example.com")
	ctx := context.Background()
	grace, err := e.auth.store.UserByEmail(ctx, "grace@example.com")
	if err != nil {
		t.Fatal(err)
	}
	grace.OAuthProvider = "google"
	grace.OAuthSubject = "google-grace"
	if err := e.auth.store.UpdateUser(ctx, grace); err != nil {
		t.Fatal(err)
	}
	e.logout(t)
	e.register(t, "ada@example.com")
	e.auth.google = fakeGoogle{profile: GoogleProfile{Subject: "google-grace", Email: "grace@example.com", EmailVerified: true}}
	resp := e.get(t, "/auth/oauth/google/start")
	location, _ := url.Parse(resp.Header.Get("Location"))
	resp.Body.Close()
	resp = e.get(t, "/auth/oauth/google/callback?code=abc&state="+url.QueryEscape(location.Query().Get("state")))
	if resp.StatusCode != http.StatusConflict {
		t.Fatalf("another account's Google subject: %s %s", resp.Status, body(t, resp))
	}
	resp.Body.Close()
	if grace, err = e.auth.store.UserByEmail(ctx, "grace@example.com"); err != nil || grace.OAuthSubject != "google-grace" {
		t.Fatal("failed link changed the subject owner")
	}
}

func TestGoogleEmailChangeCannotStealAnotherAddress(t *testing.T) {
	e := newEnv(t, func(c *Config) {
		c.Google = &GoogleConfig{ClientID: "id", ClientSecret: "secret"}
	})
	defer e.close()
	e.register(t, "ada@example.com")
	e.logout(t)
	e.register(t, "grace@example.com")
	e.logout(t)
	ctx := context.Background()
	u, err := e.auth.store.UserByEmail(ctx, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	u.OAuthProvider = "google"
	u.OAuthSubject = "google-ada"
	if err := e.auth.store.UpdateUser(ctx, u); err != nil {
		t.Fatal(err)
	}
	e.auth.google = fakeGoogle{profile: GoogleProfile{Subject: "google-ada", Email: "grace@example.com", EmailVerified: true}}
	resp := e.get(t, "/auth/oauth/google/start")
	location, _ := url.Parse(resp.Header.Get("Location"))
	resp.Body.Close()
	resp = e.get(t, "/auth/oauth/google/callback?code=abc&state="+url.QueryEscape(location.Query().Get("state")))
	if resp.StatusCode != http.StatusConflict {
		t.Fatalf("Google email collision: %s %s", resp.Status, body(t, resp))
	}
	resp.Body.Close()
	if got, err := e.auth.store.UserByEmail(ctx, "ada@example.com"); err != nil || got.OAuthSubject != "google-ada" {
		t.Fatal("failed collision changed the linked account")
	}
}

func TestMemoryStoreUpdateUserRejectsADuplicateEmail(t *testing.T) {
	ctx := context.Background()
	store := NewMemoryStore()
	ada := &User{Email: "ada@example.com"}
	grace := &User{Email: "grace@example.com"}
	if err := store.CreateUser(ctx, ada); err != nil {
		t.Fatal(err)
	}
	if err := store.CreateUser(ctx, grace); err != nil {
		t.Fatal(err)
	}
	grace.Email = "ada@example.com"
	if err := store.UpdateUser(ctx, grace); !errors.Is(err, ErrConflict) {
		t.Fatalf("duplicate email update: %v", err)
	}
	if got, err := store.UserByEmail(ctx, "grace@example.com"); err != nil || got.ID != grace.ID {
		t.Fatal("failed update removed the old email index")
	}
}

func TestMemoryStoreUpdateUserFieldsLeavesOtherColumnsAlone(t *testing.T) {
	ctx := context.Background()
	store := NewMemoryStore()
	ada := &User{Email: "ada@example.com", PasswordHash: "old-hash", SessionVersion: 3}
	if err := store.CreateUser(ctx, ada); err != nil {
		t.Fatal(err)
	}
	if err := store.UpdateUserFields(ctx, ada.ID, map[string]any{"email": "ada.new@example.com"}); err != nil {
		t.Fatal(err)
	}
	if err := store.UpdateUserFields(ctx, ada.ID, map[string]any{"password_hash": "new-hash", "session_version": 4}); err != nil {
		t.Fatal(err)
	}
	fresh, err := store.UserByID(ctx, ada.ID)
	if err != nil {
		t.Fatal(err)
	}
	if fresh.Email != "ada.new@example.com" || fresh.PasswordHash != "new-hash" || fresh.SessionVersion != 4 {
		t.Fatalf("field update lost another write: %+v", fresh)
	}
	if _, err := store.UserByEmail(ctx, "ada@example.com"); !errors.Is(err, ErrNotFound) {
		t.Fatal("old email index survived the field update")
	}
}

func TestMemoryStoreUpdateUserMovesTheEmailIndex(t *testing.T) {
	ctx := context.Background()
	store := NewMemoryStore()
	ada := &User{Email: "ada@example.com"}
	if err := store.CreateUser(ctx, ada); err != nil {
		t.Fatal(err)
	}
	ada.Email = "ada.new@example.com"
	if err := store.UpdateUser(ctx, ada); err != nil {
		t.Fatal(err)
	}
	if _, err := store.UserByEmail(ctx, "ada@example.com"); !errors.Is(err, ErrNotFound) {
		t.Fatal("old email index survived the address change")
	}
	if got, err := store.UserByEmail(ctx, "ada.new@example.com"); err != nil || got.ID != ada.ID {
		t.Fatal("new email index is missing")
	}
}

// conflictOnceStore simulates the loser of two concurrent first-time Google
// callbacks: another request commits the same subject just before CreateUser.
type conflictOnceStore struct {
	Store
	subject string
	email   string
	fired   bool
}

func (s *conflictOnceStore) CreateUser(ctx context.Context, u *User) error {
	if !s.fired {
		s.fired = true
		winner := &User{Email: s.email, ConfirmedAt: u.ConfirmedAt, OAuthProvider: "google", OAuthSubject: s.subject}
		if err := s.Store.CreateUser(ctx, winner); err != nil {
			return err
		}
		return ErrConflict
	}
	return s.Store.CreateUser(ctx, u)
}

func TestGoogleFirstLoginRaceSignsIntoTheWinner(t *testing.T) {
	e := newEnv(t, func(c *Config) {
		c.Google = &GoogleConfig{ClientID: "id", ClientSecret: "secret"}
	})
	defer e.close()
	e.auth.google = fakeGoogle{profile: GoogleProfile{Subject: "google-race", Email: "winner@example.com", EmailVerified: true}}
	e.auth.store = &conflictOnceStore{Store: e.auth.store, subject: "google-race", email: "winner@example.com"}
	resp := e.get(t, "/auth/oauth/google/start")
	location, _ := url.Parse(resp.Header.Get("Location"))
	resp.Body.Close()
	resp = e.get(t, "/auth/oauth/google/callback?code=abc&state="+url.QueryEscape(location.Query().Get("state")))
	if resp.StatusCode != http.StatusSeeOther {
		t.Fatalf("race winner callback: %s %s", resp.Status, body(t, resp))
	}
	resp.Body.Close()
	req, _ := http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	req.Header.Set("Accept", "application/json")
	resp, err := e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(body(t, resp), "winner@example.com") {
		t.Fatal("race loser did not sign into the committed account")
	}
}

func TestGoogleRoutesAreAbsentByDefault(t *testing.T) {
	e := newEnv(t, nil)
	defer e.close()
	resp := e.get(t, "/auth/oauth/google/start")
	if resp.StatusCode != http.StatusNotFound {
		t.Fatalf("default Google route: %s", resp.Status)
	}
}

func TestSessionRegenerationRetiresTheOldEntry(t *testing.T) {
	store := NewSessionStore("_test", time.Hour)
	req := httptest.NewRequest(http.MethodGet, "/", nil)
	sess := store.Load(req)
	sess.Set("probe", "1")
	old := sess.ID
	store.Commit(sess, httptest.NewRecorder())
	sess.Regenerate()
	sess.Set("probe", "1")
	store.Commit(sess, httptest.NewRecorder())
	if _, ok := store.Lookup(old, "probe"); ok {
		t.Fatal("old session entry survived regeneration")
	}
	if _, ok := store.Lookup(sess.ID, "probe"); !ok {
		t.Fatal("new session entry missing")
	}
}

func TestThrottleMapFailsClosedAtCapacity(t *testing.T) {
	a, err := New(DefaultConfig())
	if err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 4096; i++ {
		if !a.allowAttempt(fmt.Sprintf("filler:%d", i)) {
			t.Fatalf("attempt %d was refused before the map was full", i)
		}
	}
	if a.allowAttempt("new-key") {
		t.Fatal("a full throttle map must fail closed, not clear every cool-down")
	}
}

func TestPasswordWorkIsBounded(t *testing.T) {
	a, err := New(DefaultConfig())
	if err != nil {
		t.Fatal(err)
	}
	slots := cap(a.passwordSlots)
	if slots < 1 || slots > 8 {
		t.Fatalf("password slots = %d, want 1..8", slots)
	}
}

func TestValidationAndPasswordConfirmation(t *testing.T) {
	e := newEnv(t, nil)
	defer e.close()
	if _, err := e.auth.Register(context.Background(), "not-an-email", password, password); err == nil {
		t.Fatal("invalid email accepted")
	}
	if _, err := e.auth.Register(context.Background(), "a@example.com", "short", "short"); err == nil {
		t.Fatal("short password accepted")
	}
	if _, err := e.auth.Register(context.Background(), "a@example.com", password, ""); err == nil {
		t.Fatal("empty confirmation accepted")
	}
	e.register(t, "ada@example.com")
	token := e.csrf(t)
	resp := e.post(t, "/auth/register", url.Values{
		"authenticity_token": {token}, "email": {"ada@example.com"},
		"password": {password}, "password_confirmation": {password},
	}, "")
	defer resp.Body.Close()
	text := body(t, resp)
	if resp.StatusCode != http.StatusUnprocessableEntity || !strings.Contains(text, "Email has already been taken") {
		t.Fatalf("duplicate registration page hid its field error: %s %s", resp.Status, text)
	}
}

func TestValidEmailRejectsMultipleAtSigns(t *testing.T) {
	for _, email := range []string{"ada@example.com", "ada.lovelace+iron@sub.example.co.uk"} {
		if !ValidEmail(email) {
			t.Errorf("ValidEmail(%q) = false, want true", email)
		}
	}
	for _, email := range []string{
		"ada@@example.com", "ada@one@example.com", "ada", "@example.com",
		"ada@example", "ada@.example.com", "ada@example.com.", "ada @example.com",
	} {
		if ValidEmail(email) {
			t.Errorf("ValidEmail(%q) = true, want false", email)
		}
	}
}

func TestCurrentUserRejectsTrailingJunkInSessionValues(t *testing.T) {
	ctx := context.Background()
	a, err := New(DefaultConfig())
	if err != nil {
		t.Fatal(err)
	}
	user, err := a.Register(ctx, "ada@example.com", password, password)
	if err != nil {
		t.Fatal(err)
	}
	sess := serviceSession(a)
	sess.Set(sessionUserID, fmt.Sprintf("%d", user.ID))
	sess.Set(sessionVersion, "0")
	sess.Set(sessionSignedIn, fmt.Sprintf("%d", time.Now().Unix()))
	got, err := a.CurrentUser(ctx, sess)
	if err != nil || got == nil || got.ID != user.ID {
		t.Fatalf("valid session: user=%+v err=%v", got, err)
	}

	sess.Set(sessionUserID, fmt.Sprintf("%djunk", user.ID))
	got, err = a.CurrentUser(ctx, sess)
	if err != nil || got != nil {
		t.Fatalf("trailing junk in the user id was accepted: user=%+v err=%v", got, err)
	}

	sess.Set(sessionUserID, fmt.Sprintf("%d", user.ID))
	sess.Set(sessionSignedIn, "123junk")
	got, err = a.CurrentUser(ctx, sess)
	if err != nil || got != nil {
		t.Fatalf("trailing junk in the sign-in time was accepted: user=%+v err=%v", got, err)
	}

	sess.Set(sessionSignedIn, fmt.Sprintf("%d", time.Now().Unix()))
	sess.Set(sessionVersion, "0junk")
	got, err = a.CurrentUser(ctx, sess)
	if err != nil || got != nil {
		t.Fatalf("trailing junk in the session version was accepted: user=%+v err=%v", got, err)
	}
}

func TestNewKeepsTheCallersSessionPolicy(t *testing.T) {
	store := NewSessionStore("_app_session", 2*time.Hour)
	cfg := DefaultConfig()
	cfg.Timeout = 30 * time.Minute
	cfg.Sessions = store
	a, err := New(cfg)
	if err != nil {
		t.Fatal(err)
	}
	if a.Sessions() != store {
		t.Fatal("New replaced the caller's session store")
	}
	if a.Sessions().MaxAge != 2*time.Hour || a.Sessions().CookieName != "_app_session" {
		t.Fatalf("New changed the caller's session policy: %+v", a.Sessions())
	}

	secure := DefaultConfig()
	secure.SecureCookies = true
	secure.Sessions = NewSessionStore("_secure", time.Hour)
	s, err := New(secure)
	if err != nil {
		t.Fatal(err)
	}
	if !s.Sessions().Secure {
		t.Fatal("SecureCookies did not mark the shared session cookie Secure")
	}
}

func TestSessionTimeoutIsAbsolute(t *testing.T) {
	now := time.Now()
	e := newEnv(t, func(c *Config) {
		c.Now = func() time.Time { return now }
		c.Timeout = time.Minute
	})
	defer e.close()
	e.register(t, "ada@example.com")
	if got := jsonSessionUser(t, e); got == nil || got.Email != "ada@example.com" {
		t.Fatalf("fresh session: %+v", got)
	}
	now = now.Add(2 * time.Minute)
	if got := jsonSessionUser(t, e); got != nil {
		t.Fatalf("expired session still returned %+v", got)
	}
}

func jsonSessionUser(t *testing.T, e *testEnv) *PublicUser {
	t.Helper()
	req, err := http.NewRequest(http.MethodGet, e.server.URL+"/auth/session", nil)
	if err != nil {
		t.Fatal(err)
	}
	req.Header.Set("Accept", "application/json")
	resp, err := e.client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	var payload struct {
		User *PublicUser `json:"user"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&payload); err != nil {
		t.Fatal(err)
	}
	return payload.User
}

type failingTokenStore struct {
	*MemoryStore
}

func (failingTokenStore) CreateToken(context.Context, *Token) error {
	return errors.New("token store unavailable")
}

func TestRememberTokenFailureLeavesAnAnonymousSession(t *testing.T) {
	cfg := DefaultConfig()
	cfg.Store = failingTokenStore{MemoryStore: NewMemoryStore()}
	a, err := New(cfg)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	if _, err := a.Register(ctx, "ada@example.com", password, password); err != nil {
		t.Fatal(err)
	}
	sess := serviceSession(a)
	if _, err := a.SignIn(ctx, "ada@example.com", password, true, "", sess); err == nil {
		t.Fatal("sign-in with a failing token store succeeded")
	}
	if sess.Get(sessionUserID) != "" {
		t.Fatal("a failed sign-in left an authenticated session behind")
	}
}

func TestDefaultSignOutPathFollowsAPathPrefix(t *testing.T) {
	cfg := DefaultConfig()
	cfg.PathPrefix = "/account"
	a, err := New(cfg)
	if err != nil {
		t.Fatal(err)
	}
	if a.Config().AfterSignOutPath != "/account/login" {
		t.Fatalf("AfterSignOutPath = %q, want /account/login", a.Config().AfterSignOutPath)
	}
}
