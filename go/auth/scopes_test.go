package auth

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func envelopeWith(scopes string) string {
	return `{"v":2,"scopes":{` + scopes + `}}`
}

func validScopeEntry(userID string, version int, csrf string, startedAt int64) string {
	return fmt.Sprintf(`{"user_id":%q,"session_version":%d,"csrf":%q,"started_at":%d}`, userID, version, csrf, startedAt)
}

// TestScopeEnvelopeParseMatchesTheContract covers U1 and U3-U9.
func TestScopeEnvelopeParseMatchesTheContract(t *testing.T) {
	raw := envelopeWith(`"user":` + validScopeEntry("42", 3, "csrf-user", 1765800000))
	envelope, err := ParseScopeEnvelope(raw)
	if err != nil {
		t.Fatalf("valid envelope: %v", err)
	}
	user, ok := envelope.Scopes["user"]
	if !ok || user.UserID != "42" || user.SessionVersion != 3 || user.CSRF != "csrf-user" || user.StartedAt != 1765800000 {
		t.Fatalf("user entry = %+v, ok=%v", user, ok)
	}
	encoded, err := envelope.Encode()
	if err != nil || encoded != raw {
		t.Fatalf("round trip = %q, %v; want %q", encoded, err, raw)
	}

	invalid := []string{
		"{",
		"",
		"[]",
		`null`,
		`"text"`,
		`{}`,
		`{"scopes":{}}`,
		`{"v":"2","scopes":{}}`,
		`{"v":3,"scopes":{}}`,
		`{"v":2.0,"scopes":{}}`,
		`{"v":null,"scopes":{}}`,
		`{"v":2}`,
		`{"v":2,"scopes":[]}`,
		`{"v":2,"scopes":"x"}`,
		envelopeWith(`"user":` + validScopeEntry("42", 3, "csrf", 1) + `} trailing`),
		envelopeWith(`"User":` + validScopeEntry("1", 1, "csrf", 1)),
		envelopeWith(`"auth":` + validScopeEntry("1", 1, "csrf", 1)),
		envelopeWith(`"__conformance":` + validScopeEntry("1", 1, "csrf", 1)),
		envelopeWith(`"` + strings.Repeat("a", 33) + `":` + validScopeEntry("1", 1, "csrf", 1)),
		envelopeWith(`"user":"x"`),
		envelopeWith(`"user":{"session_version":1,"csrf":"c","started_at":1}`),
		envelopeWith(`"user":` + validScopeEntry("042", 1, "csrf", 1)),
		envelopeWith(`"user":` + validScopeEntry("-1", 1, "csrf", 1)),
		envelopeWith(`"user":` + validScopeEntry("", 1, "csrf", 1)),
		envelopeWith(`"user":` + validScopeEntry("1", 1, "", 1)),
		envelopeWith(`"user":{"user_id":"1","session_version":-1,"csrf":"c","started_at":1}`),
		envelopeWith(`"user":{"user_id":"1","session_version":1.0,"csrf":"c","started_at":1}`),
		envelopeWith(`"user":{"user_id":"1","session_version":1,"csrf":"c","started_at":1.5}`),
		envelopeWith(`"user":{"user_id":1,"session_version":1,"csrf":"c","started_at":1}`),
		// One bad entry fails the whole envelope.
		envelopeWith(`"user":` + validScopeEntry("1", 1, "csrf", 1) + `,"admin":` + validScopeEntry("bad", 1, "csrf", 1)),
	}
	for _, input := range invalid {
		if _, err := ParseScopeEnvelope(input); err == nil {
			t.Errorf("ParseScopeEnvelope(%q) succeeded, want an error", input)
		}
	}
	if _, err := ParseScopeEnvelope(strings.Repeat(" ", MaxEnvelopeBytes+1)); err == nil {
		t.Error("an oversized envelope was accepted")
	}
}

func TestScopeEnvelopeEncodeRejectsInvalidEntries(t *testing.T) {
	cases := []ScopeEnvelope{
		{Scopes: map[string]ScopeSession{"Bad": {UserID: "1", CSRF: "c"}}},
		{Scopes: map[string]ScopeSession{"user": {UserID: "01", CSRF: "c"}}},
		{Scopes: map[string]ScopeSession{"user": {UserID: "1", CSRF: ""}}},
		{Scopes: map[string]ScopeSession{"user": {UserID: "1", CSRF: strings.Repeat("x", MaxEnvelopeBytes)}}},
	}
	for _, envelope := range cases {
		if encoded, err := envelope.Encode(); err == nil {
			t.Errorf("Encode(%+v) = %q, want an error", envelope, encoded)
		}
	}
	empty, err := newScopeEnvelope().Encode()
	if err != nil || empty != `{"v":2,"scopes":{}}` {
		t.Fatalf("empty envelope = %q, %v", empty, err)
	}
}

type scopedFixture struct {
	shared *SessionStore
	user   *Auth
	admin  *Auth
}

func newScopedFixture(t *testing.T, shared bool) scopedFixture {
	t.Helper()
	store := NewSessionStore("_shared", time.Hour)
	userCfg := DefaultConfigForScope("user")
	userCfg.Store = NewMemoryStore()
	adminCfg := DefaultConfigForScope("admin")
	adminCfg.Store = NewMemoryStore()
	if shared {
		userCfg.Sessions = store
		adminCfg.Sessions = store
	}
	user, err := New(userCfg)
	if err != nil {
		t.Fatal(err)
	}
	admin, err := New(adminCfg)
	if err != nil {
		t.Fatal(err)
	}
	return scopedFixture{shared: store, user: user, admin: admin}
}

func loadSession(t *testing.T, store *SessionStore, cookie *http.Cookie) *Session {
	t.Helper()
	req := httptest.NewRequest(http.MethodGet, "/", nil)
	if cookie != nil {
		req.AddCookie(cookie)
	}
	return store.Load(req)
}

func commitSession(t *testing.T, store *SessionStore, sess *Session) *http.Cookie {
	t.Helper()
	rec := httptest.NewRecorder()
	store.Commit(sess, rec)
	for _, cookie := range rec.Result().Cookies() {
		if cookie.Name == store.CookieName {
			return cookie
		}
	}
	t.Fatalf("commit did not set cookie %q", store.CookieName)
	return nil
}

func signIn(t *testing.T, a *Auth, store *SessionStore, email, password string, cookie *http.Cookie) (*Session, *http.Cookie) {
	t.Helper()
	sess := loadSession(t, store, cookie)
	if _, err := a.SignIn(context.Background(), email, password, false, "", sess); err != nil {
		t.Fatalf("sign in %s in scope %s: %v", email, a.cfg.Scope, err)
	}
	return sess, commitSession(t, store, sess)
}

// TestScopedSessionIsolationAndRotation proves that sign-in, rotation and
// sign-out of one scope keep every other scope in a shared session intact
// (T1, T3, T7).
func TestScopedSessionIsolationAndRotation(t *testing.T) {
	f := newScopedFixture(t, true)
	ctx := context.Background()
	const password = "correct horse battery staple"
	if _, err := f.user.Register(ctx, "ada@example.com", password, password); err != nil {
		t.Fatal(err)
	}
	if _, err := f.admin.Register(ctx, "ada@example.com", password, password); err != nil {
		t.Fatal(err)
	}

	userSess, cookie := signIn(t, f.user, f.shared, "ada@example.com", password, nil)
	userEntry, ok := readScopeEnvelope(userSess).Scopes["user"]
	if !ok || userEntry.CSRF == "" {
		t.Fatalf("user entry after sign-in = %+v, ok=%v", userEntry, ok)
	}
	if raw := userSess.Get(EnvelopeKey); raw == "" {
		t.Fatal("sign-in did not write auth.v2")
	}
	for _, key := range legacySignedInKeys {
		if _, present := userSess.lookup(key); present {
			t.Fatalf("sign-in left legacy key %q in the session", key)
		}
	}

	adminSess, _ := signIn(t, f.admin, f.shared, "ada@example.com", password, cookie)
	envelope := readScopeEnvelope(adminSess)
	if len(envelope.Scopes) != 2 {
		t.Fatalf("envelope scopes = %v, want user and admin", envelope.Scopes)
	}
	userAfter, _ := envelope.Scopes["user"]
	adminEntry, _ := envelope.Scopes["admin"]
	if userAfter.CSRF != userEntry.CSRF {
		t.Fatal("admin sign-in rotated the user scope CSRF token")
	}
	if adminEntry.CSRF == "" || adminEntry.CSRF == userAfter.CSRF {
		t.Fatalf("admin CSRF %q is not a distinct per-scope token", adminEntry.CSRF)
	}
	if got := f.user.csrfToken(adminSess); got != userAfter.CSRF {
		t.Fatalf("user csrf token = %q, want %q", got, userAfter.CSRF)
	}
	if got := f.admin.csrfToken(adminSess); got != adminEntry.CSRF {
		t.Fatalf("admin csrf token = %q, want %q", got, adminEntry.CSRF)
	}

	gotUser, err := f.user.CurrentUser(ctx, adminSess)
	if err != nil || gotUser == nil || gotUser.Email != "ada@example.com" {
		t.Fatalf("user CurrentUser = %+v, %v", gotUser, err)
	}
	gotAdmin, err := f.admin.CurrentUser(ctx, adminSess)
	if err != nil || gotAdmin == nil || gotAdmin.Email != "ada@example.com" {
		t.Fatalf("admin CurrentUser = %+v, %v", gotAdmin, err)
	}
	if gotUser.ID != gotAdmin.ID {
		t.Fatalf("separate scope stores returned different ids: %d and %d", gotUser.ID, gotAdmin.ID)
	}

	// Signing out of user keeps admin signed in.
	if err := f.user.SignOut(ctx, gotUser, adminSess); err != nil {
		t.Fatal(err)
	}
	if u, err := f.user.CurrentUser(ctx, adminSess); err != nil || u != nil {
		t.Fatalf("user still signed in after sign-out: %+v, %v", u, err)
	}
	if a, err := f.admin.CurrentUser(ctx, adminSess); err != nil || a == nil {
		t.Fatalf("admin signed out with user: %+v, %v", a, err)
	}
	afterUserOut := readScopeEnvelope(adminSess)
	if _, present := afterUserOut.Scopes["user"]; present {
		t.Fatal("user entry survived user sign-out")
	}
	if kept, present := afterUserOut.Scopes["admin"]; !present || kept.CSRF != adminEntry.CSRF {
		t.Fatalf("admin entry changed by user sign-out: %+v", afterUserOut.Scopes)
	}

	// Signing out of admin leaves an empty auth.v2 envelope and no legacy keys.
	if err := f.admin.SignOut(ctx, gotAdmin, adminSess); err != nil {
		t.Fatal(err)
	}
	empty := readScopeEnvelope(adminSess)
	if len(empty.Scopes) != 0 {
		t.Fatalf("scopes after both sign-outs = %v", empty.Scopes)
	}
	if raw, present := adminSess.lookup(EnvelopeKey); !present || raw != `{"v":2,"scopes":{}}` {
		t.Fatalf("auth.v2 after both sign-outs = %q, present=%v", raw, present)
	}
	for _, key := range legacySignedInKeys {
		if _, present := adminSess.lookup(key); present {
			t.Fatalf("sign-out left legacy key %q in the session", key)
		}
	}
}

// TestScopedLegacyReadAndMigration covers U2 and the legacy migration rules.
func TestScopedLegacyReadAndMigration(t *testing.T) {
	f := newScopedFixture(t, true)
	ctx := context.Background()
	const password = "correct horse battery staple"
	user, err := f.user.Register(ctx, "ada@example.com", password, password)
	if err != nil {
		t.Fatal(err)
	}
	sess := loadSession(t, f.shared, nil)
	sess.Set(sessionUserID, fmt.Sprintf("%d", user.ID))
	sess.Set(sessionVersion, "0")
	sess.Set(sessionSignedIn, fmt.Sprintf("%d", time.Now().Unix()))

	got, err := f.user.CurrentUser(ctx, sess)
	if err != nil || got == nil || got.ID != user.ID {
		t.Fatalf("legacy user session: %+v, %v", got, err)
	}
	if got, err := f.admin.CurrentUser(ctx, sess); err != nil || got != nil {
		t.Fatalf("legacy session leaked into admin scope: %+v, %v", got, err)
	}
	if token := f.admin.csrfToken(sess); token == "" {
		t.Fatal("admin scope did not fall back to the session CSRF token")
	}

	// A write migrates the legacy session to auth.v2 only.
	if _, err := f.admin.Register(ctx, "root@example.com", password, password); err != nil {
		t.Fatal(err)
	}
	if _, err := f.admin.SignIn(ctx, "root@example.com", password, false, "", sess); err != nil {
		t.Fatal(err)
	}
	envelope := readScopeEnvelope(sess)
	userEntry, userPresent := envelope.Scopes["user"]
	adminEntry, adminPresent := envelope.Scopes["admin"]
	if !userPresent || !adminPresent {
		t.Fatalf("migrated envelope = %v, want user and admin", envelope.Scopes)
	}
	if userEntry.UserID != fmt.Sprintf("%d", user.ID) || userEntry.CSRF == "" {
		t.Fatalf("migrated user entry = %+v", userEntry)
	}
	if adminEntry.CSRF == userEntry.CSRF {
		t.Fatal("migrated user entry and admin entry share a CSRF token")
	}
	for _, key := range legacySignedInKeys {
		if _, present := sess.lookup(key); present {
			t.Fatalf("migration left legacy key %q in the session", key)
		}
	}
	if got, err := f.user.CurrentUser(ctx, sess); err != nil || got == nil || got.ID != user.ID {
		t.Fatalf("migrated user entry does not authenticate: %+v, %v", got, err)
	}
}

// TestScopedSessionFailsClosed covers U3-U9 at the session level: a malformed
// envelope or one bad entry signs out every scope and never falls back to
// legacy flat keys.
func TestScopedSessionFailsClosed(t *testing.T) {
	f := newScopedFixture(t, true)
	ctx := context.Background()
	const password = "correct horse battery staple"
	user, err := f.user.Register(ctx, "ada@example.com", password, password)
	if err != nil {
		t.Fatal(err)
	}
	sess := loadSession(t, f.shared, nil)
	sess.Set(EnvelopeKey, "{")
	sess.Set(sessionUserID, fmt.Sprintf("%d", user.ID))
	sess.Set(sessionVersion, "0")
	sess.Set(sessionSignedIn, fmt.Sprintf("%d", time.Now().Unix()))
	for _, service := range []*Auth{f.user, f.admin} {
		if got, err := service.CurrentUser(ctx, sess); err != nil || got != nil {
			t.Fatalf("%s scope accepted a malformed envelope: %+v, %v", service.cfg.Scope, got, err)
		}
	}
	if token := f.user.csrfToken(sess); token != sess.CSRF() {
		t.Fatal("malformed envelope broke the anonymous CSRF fallback")
	}

	// One bad admin entry fails the valid user entry too.
	bad := `{"v":2,"scopes":{"user":` + validScopeEntry(fmt.Sprintf("%d", user.ID), 0, "csrf-user", time.Now().Unix()) + `,"admin":` + validScopeEntry("bad", 1, "csrf-admin", 1) + `}}`
	sess.Set(EnvelopeKey, bad)
	sess.Remove(sessionUserID)
	if got, err := f.user.CurrentUser(ctx, sess); err != nil || got != nil {
		t.Fatalf("valid user entry survived a bad admin entry: %+v, %v", got, err)
	}
}

// TestScopedStaleClearKeepsOtherScopes proves a stale user session or version
// bump clears only the user scope, and the admin scope and its CSRF token
// survive.
func TestScopedStaleClearKeepsOtherScopes(t *testing.T) {
	f := newScopedFixture(t, true)
	ctx := context.Background()
	const password = "correct horse battery staple"
	if _, err := f.user.Register(ctx, "ada@example.com", password, password); err != nil {
		t.Fatal(err)
	}
	if _, err := f.admin.Register(ctx, "ada@example.com", password, password); err != nil {
		t.Fatal(err)
	}
	sess, _ := signIn(t, f.user, f.shared, "ada@example.com", password, nil)
	if _, err := f.admin.SignIn(ctx, "ada@example.com", password, false, "", sess); err != nil {
		t.Fatal(err)
	}
	commitSession(t, f.shared, sess)
	adminBefore, _ := readScopeEnvelope(sess).Scopes["admin"]

	// Bump the user's session version, as a password reset does.
	userBefore, err := f.user.store.UserByEmail(ctx, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	if err := f.user.store.UpdateUserFields(ctx, userBefore.ID, map[string]any{"session_version": userBefore.SessionVersion + 1}); err != nil {
		t.Fatal(err)
	}
	if got, err := f.user.CurrentUser(ctx, sess); err != nil || got != nil {
		t.Fatalf("stale user session still authenticated: %+v, %v", got, err)
	}
	if got, err := f.admin.CurrentUser(ctx, sess); err != nil || got == nil {
		t.Fatalf("admin became stale with user: %+v, %v", got, err)
	}
	if _, ok := f.user.scopeEntry(sess); !ok {
		t.Fatal("stale check helper did not see the user entry before the clear")
	}
	f.user.clearStaleScope(sess)
	if _, ok := f.user.scopeEntry(sess); ok {
		t.Fatal("stale user entry survived clearStaleScope")
	}
	adminAfter, ok := readScopeEnvelope(sess).Scopes["admin"]
	if !ok || adminAfter.CSRF != adminBefore.CSRF {
		t.Fatalf("admin entry changed by clearing the stale user scope: %+v", adminAfter)
	}
	for _, key := range legacySignedInKeys {
		if _, present := sess.lookup(key); present {
			t.Fatalf("legacy key %q resurrected", key)
		}
	}
}

func TestScopedTimeoutUsesTheEntryStartTime(t *testing.T) {
	now := time.Unix(1_800_000_000, 0)
	ctx := context.Background()
	const password = "correct horse battery staple"
	store := NewSessionStore("_clock", time.Hour)
	cfg := DefaultConfigForScope("user")
	cfg.Store = NewMemoryStore()
	cfg.Sessions = store
	cfg.Now = func() time.Time { return now }
	cfg.Timeout = time.Minute
	user, err := New(cfg)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := user.Register(ctx, "ada@example.com", password, password); err != nil {
		t.Fatal(err)
	}
	sess, _ := signIn(t, user, store, "ada@example.com", password, nil)
	if got, err := user.CurrentUser(ctx, sess); err != nil || got == nil {
		t.Fatalf("fresh scoped session: %+v, %v", got, err)
	}
	now = now.Add(2 * time.Minute)
	if got, err := user.CurrentUser(ctx, sess); err != nil || got != nil {
		t.Fatalf("expired scoped session still authenticated: %+v, %v", got, err)
	}
}

func TestRegistryRejectsCollisions(t *testing.T) {
	if ValidScopeName("") {
		t.Error("ValidScopeName(\"\") = true, want false")
	}
	badNames := []string{"Admin", "admin-x", "admin.x", "auth", "__conformance", strings.Repeat("a", 33)}
	for _, scope := range badNames {
		if ValidScopeName(scope) {
			t.Errorf("ValidScopeName(%q) = true, want false", scope)
		}
		if _, err := NewRegistry(DefaultConfigForScope(scope)); err == nil {
			t.Errorf("NewRegistry accepted scope %q", scope)
		}
	}
	for _, scope := range []string{"user", "admin", "staff_2", "a"} {
		if !ValidScopeName(scope) {
			t.Errorf("ValidScopeName(%q) = false, want true", scope)
		}
	}

	// Duplicate scope name.
	if _, err := NewRegistry(DefaultConfigForScope("admin"), DefaultConfigForScope("admin")); err == nil {
		t.Error("duplicate scope name was accepted")
	}
	// Duplicate path prefix.
	first := DefaultConfigForScope("admin")
	second := DefaultConfigForScope("staff")
	second.PathPrefix = first.PathPrefix
	if _, err := NewRegistry(first, second); err == nil {
		t.Error("duplicate path prefix was accepted")
	}
	// A named scope from DefaultConfig derives /<scope>/auth, like Rust
	// resolve_scope_fields, instead of keeping the user /auth prefix.
	derived := DefaultConfig()
	derived.Scope = "admin"
	if _, err := NewRegistry(DefaultConfigForScope("user"), derived); err != nil {
		t.Errorf("named scope derived from DefaultConfig was rejected: %v", err)
	}
	// Session cookie collides with the other scope's remember cookie.
	a := DefaultConfigForScope("admin")
	a.Sessions = NewSessionStore("alpha", time.Hour)
	b := DefaultConfigForScope("staff")
	b.Sessions = NewSessionStore("alpha_remember", time.Hour)
	if _, err := NewRegistry(a, b); err == nil {
		t.Error("cookie colliding with another scope's remember cookie was accepted")
	}
	if _, err := NewRegistry(DefaultConfigForScope("user"), DefaultConfigForScope("admin"), DefaultConfigForScope("staff")); err != nil {
		t.Errorf("valid registry: %v", err)
	}
}

func TestRegistryDefaultsAndMounts(t *testing.T) {
	userCfg := DefaultConfigForScope("user")
	if userCfg.PathPrefix != "/auth" || userCfg.Scope != "user" {
		t.Fatalf("user defaults = %+v", userCfg)
	}
	adminCfg := DefaultConfigForScope("admin")
	if adminCfg.PathPrefix != "/admin/auth" || adminCfg.Scope != "admin" {
		t.Fatalf("admin defaults = %+v", adminCfg)
	}
	admin, err := New(adminCfg)
	if err != nil {
		t.Fatal(err)
	}
	if admin.Sessions().CookieName != "_iron_auth_admin_session" {
		t.Fatalf("admin cookie = %q", admin.Sessions().CookieName)
	}
	user, err := New(userCfg)
	if err != nil {
		t.Fatal(err)
	}
	if user.Sessions().CookieName != "_iron_session" {
		t.Fatalf("user cookie = %q", user.Sessions().CookieName)
	}

	userCfg2 := DefaultConfigForScope("user")
	adminCfg2 := DefaultConfigForScope("admin")
	registry, err := NewRegistry(adminCfg2, userCfg2)
	if err != nil {
		t.Fatal(err)
	}
	if got := registry.Scopes(); len(got) != 2 || got[0] != "admin" || got[1] != "user" {
		t.Fatalf("scopes = %v, want [admin user]", got)
	}
	if registry.Len() != 2 {
		t.Fatalf("Len = %d", registry.Len())
	}
	if _, err := registry.Require("missing"); err == nil {
		t.Fatal("Require(missing) succeeded")
	}
	if _, ok := registry.Auth("missing"); ok {
		t.Fatal("Auth(missing) found a service")
	}
	handler := registry.Handler()
	for _, path := range []string{"/auth/login", "/admin/auth/login"} {
		rec := httptest.NewRecorder()
		handler.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, path, nil))
		if rec.Code != http.StatusOK {
			t.Fatalf("GET %s = %d, want 200", path, rec.Code)
		}
	}
	rec := httptest.NewRecorder()
	handler.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/missing", nil))
	if rec.Code != http.StatusNotFound {
		t.Fatalf("GET /missing = %d, want 404", rec.Code)
	}
}

// TestDefaultConfigWithNamedScopeDerivesPrefixAndCookie proves that a named
// scope set on DefaultConfig derives its prefix and cookie like Rust
// resolve_scope_fields, in both New and NewRegistry, and that an explicit
// non-default prefix is kept.
func TestDefaultConfigWithNamedScopeDerivesPrefixAndCookie(t *testing.T) {
	cfg := DefaultConfig()
	cfg.Scope = "admin"
	a, err := New(cfg)
	if err != nil {
		t.Fatal(err)
	}
	if got := a.Config().PathPrefix; got != "/admin/auth" {
		t.Fatalf("PathPrefix = %q, want /admin/auth", got)
	}
	if got := a.Sessions().CookieName; got != "_iron_auth_admin_session" {
		t.Fatalf("CookieName = %q, want _iron_auth_admin_session", got)
	}
	// An explicit non-default prefix is kept.
	custom := DefaultConfig()
	custom.Scope = "admin"
	custom.PathPrefix = "/backoffice"
	b, err := New(custom)
	if err != nil {
		t.Fatal(err)
	}
	if got := b.Config().PathPrefix; got != "/backoffice" {
		t.Fatalf("custom PathPrefix = %q, want /backoffice", got)
	}
	// A registry built from DefaultConfig with a named scope mounts it away
	// from the user scope with its own cookie.
	adminCfg := DefaultConfig()
	adminCfg.Scope = "admin"
	registry, err := NewRegistry(DefaultConfig(), adminCfg)
	if err != nil {
		t.Fatal(err)
	}
	admin, ok := registry.Auth("admin")
	if !ok || admin.Config().PathPrefix != "/admin/auth" {
		t.Fatalf("registry admin scope = %+v, ok=%v", admin, ok)
	}
	if got := admin.Sessions().CookieName; got != "_iron_auth_admin_session" {
		t.Fatalf("registry admin cookie = %q, want _iron_auth_admin_session", got)
	}
}

// TestScopedSessionCookieNamesAreScoped proves the default cookie names and
// that each scope's JSON session reports its own CSRF token.
func TestScopedSessionCookieNamesAreScoped(t *testing.T) {
	f := newScopedFixture(t, false)
	ctx := context.Background()
	const password = "correct horse battery staple"
	if _, err := f.user.Register(ctx, "ada@example.com", password, password); err != nil {
		t.Fatal(err)
	}
	if _, err := f.admin.Register(ctx, "root@example.com", password, password); err != nil {
		t.Fatal(err)
	}
	sess, cookie := signIn(t, f.user, f.user.Sessions(), "ada@example.com", password, nil)
	if cookie.Name != "_iron_session" {
		t.Fatalf("user cookie name = %q, want _iron_session", cookie.Name)
	}
	userEntry, _ := f.user.scopeEntry(sess)
	adminSess, adminCookie := signIn(t, f.admin, f.admin.Sessions(), "root@example.com", password, nil)
	adminEntry, _ := f.admin.scopeEntry(adminSess)
	if cookie.Name == adminCookie.Name {
		t.Fatalf("user and admin scopes share cookie name %q", cookie.Name)
	}
	if userEntry.CSRF == adminEntry.CSRF {
		t.Fatal("user and admin scopes share a CSRF token")
	}
	raw, err := json.Marshal(adminSess.data)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(raw), EnvelopeKey) {
		t.Fatalf("admin session data lacks auth.v2: %s", raw)
	}
}
