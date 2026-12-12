package auth

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func TestMemorySessionBackendExpiryAndPrune(t *testing.T) {
	ctx := context.Background()
	now := time.Now()
	backend := NewMemorySessionBackend()
	record := SessionRecord{
		Data:      map[string]string{"probe": "1"},
		CSRF:      "csrf",
		LastSeen:  now,
		ExpiresAt: now.Add(time.Minute),
	}
	if err := backend.Save(ctx, "a", record, nil); err != nil {
		t.Fatal(err)
	}
	loaded, err := backend.Load(ctx, "a", now)
	if err != nil {
		t.Fatal(err)
	}
	if loaded.CSRF != "csrf" || loaded.Data["probe"] != "1" {
		t.Fatalf("loaded record = %+v", loaded)
	}
	// Mutating the returned copy must not change the stored record.
	loaded.Data["probe"] = "changed"
	again, err := backend.Load(ctx, "a", now)
	if err != nil || again.Data["probe"] != "1" {
		t.Fatalf("record copy leaked: %+v %v", again, err)
	}
	if _, err := backend.Load(ctx, "a", now.Add(2*time.Minute)); !errors.Is(err, ErrSessionNotFound) {
		t.Fatalf("expired load error = %v", err)
	}

	if err := backend.Save(ctx, "b", SessionRecord{ExpiresAt: now.Add(-time.Minute)}, nil); err != nil {
		t.Fatal(err)
	}
	if err := backend.DeleteExpired(ctx, now); err != nil {
		t.Fatal(err)
	}
	if _, err := backend.Load(ctx, "b", now); !errors.Is(err, ErrSessionNotFound) {
		t.Fatalf("pruned record load error = %v", err)
	}
}

func TestSessionStoreRotatesThroughTheBackend(t *testing.T) {
	backend := &recordingSessionBackend{MemorySessionBackend: NewMemorySessionBackend()}
	store := NewSessionStoreWithBackend("_test", time.Hour, backend)
	req := httptest.NewRequest(http.MethodGet, "/", nil)
	sess := store.Load(req)
	sess.Set("probe", "1")
	if err := store.Commit(sess, httptest.NewRecorder()); err != nil {
		t.Fatal(err)
	}
	old := sess.ID
	sess.Regenerate()
	sess.Set("probe", "2")
	if err := store.Commit(sess, httptest.NewRecorder()); err != nil {
		t.Fatal(err)
	}
	if len(backend.lastRetire) != 1 || backend.lastRetire[0] != sessionKey(old) {
		t.Fatalf("backend retire list = %v, want [%s]", backend.lastRetire, sessionKey(old))
	}
	if _, ok := store.Lookup(old, "probe"); ok {
		t.Fatal("old session survived rotation")
	}
	if got, ok := store.Lookup(sess.ID, "probe"); !ok || got != "2" {
		t.Fatalf("new session = %q, %v", got, ok)
	}
}

func TestSessionStoreStoresOnlyAHashOfTheSessionID(t *testing.T) {
	backend := NewMemorySessionBackend()
	store := NewSessionStoreWithBackend("_test", time.Hour, backend)
	sess := store.Load(httptest.NewRequest(http.MethodGet, "/", nil))
	sess.Set("probe", "1")
	if err := store.Commit(sess, httptest.NewRecorder()); err != nil {
		t.Fatal(err)
	}
	if len(sess.ID) != 64 {
		t.Fatalf("session id length = %d, want 64 hex characters", len(sess.ID))
	}
	if _, ok := backend.entries[sess.ID]; ok {
		t.Fatal("the raw session id reached the backend")
	}
	if _, ok := backend.entries[sessionKey(sess.ID)]; !ok {
		t.Fatal("the backend does not hold the session digest")
	}
	if _, err := backend.Load(context.Background(), sess.ID, time.Now()); !errors.Is(err, ErrSessionNotFound) {
		t.Fatalf("raw session id loaded from the backend: %v", err)
	}
	if got, ok := store.Lookup(sess.ID, "probe"); !ok || got != "1" {
		t.Fatalf("cookie id did not resolve through its digest: %q, %v", got, ok)
	}
}

func TestTwoAuthInstancesShareASessionThroughTheBackend(t *testing.T) {
	ctx := context.Background()
	users := NewMemoryStore()
	backend := NewMemorySessionBackend()
	storeA := NewSessionStoreWithBackend("_shared", time.Hour, backend)
	storeB := NewSessionStoreWithBackend("_shared", time.Hour, backend)

	cfgA := DefaultConfig()
	cfgA.Store = users
	cfgA.Sessions = storeA
	cfgA.Mailer = NewMemoryMailer()
	a, err := New(cfgA)
	if err != nil {
		t.Fatal(err)
	}
	cfgB := cfgA
	cfgB.Sessions = storeB
	b, err := New(cfgB)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := a.Register(ctx, "shared@example.com", password, password); err != nil {
		t.Fatal(err)
	}

	sess := storeA.Load(httptest.NewRequest(http.MethodGet, "/", nil))
	if _, err := a.SignIn(ctx, "shared@example.com", password, false, "", sess); err != nil {
		t.Fatal(err)
	}
	recorder := httptest.NewRecorder()
	if err := storeA.Commit(sess, recorder); err != nil {
		t.Fatal(err)
	}
	cookies := recorder.Result().Cookies()
	if len(cookies) == 0 {
		t.Fatal("first store did not issue a session cookie")
	}

	req := httptest.NewRequest(http.MethodGet, "/", nil)
	req.AddCookie(cookies[0])
	sessB := storeB.Load(req)
	if err := sessB.Err(); err != nil {
		t.Fatal(err)
	}
	user, err := b.CurrentUser(ctx, sessB)
	if err != nil || user == nil || user.Email != "shared@example.com" {
		t.Fatalf("second store saw user=%+v err=%v", user, err)
	}
}

func TestSessionStorePruneExpired(t *testing.T) {
	ctx := context.Background()
	backend := NewMemorySessionBackend()
	store := NewSessionStoreWithBackend("_test", time.Minute, backend)
	if err := backend.Save(ctx, "expired", SessionRecord{ExpiresAt: time.Now().Add(-time.Minute)}, nil); err != nil {
		t.Fatal(err)
	}
	if err := store.PruneExpired(ctx); err != nil {
		t.Fatal(err)
	}
	if _, ok := store.Lookup("expired", "probe"); ok {
		t.Fatal("expired record survived PruneExpired")
	}
}

func TestSessionStoreCommitFailureDoesNotSetACookie(t *testing.T) {
	backend := &failingSaveBackend{MemorySessionBackend: NewMemorySessionBackend(), err: errors.New("database down")}
	store := NewSessionStoreWithBackend("_test", time.Hour, backend)
	sess := store.Load(httptest.NewRequest(http.MethodGet, "/", nil))
	sess.Set("probe", "1")
	recorder := httptest.NewRecorder()
	if err := store.Commit(sess, recorder); err == nil {
		t.Fatal("commit with a failing backend succeeded")
	}
	if sess.Err() == nil {
		t.Fatal("session did not retain the backend error")
	}
	if cookies := recorder.Result().Cookies(); len(cookies) != 0 {
		t.Fatalf("failed commit wrote cookies: %+v", cookies)
	}
}

func TestSessionStoreLoadFailureReturns503(t *testing.T) {
	e := newEnv(t, func(c *Config) {
		c.Sessions = NewSessionStoreWithBackend("_test", time.Hour, failingLoadBackend{err: errors.New("database down")})
	})
	defer e.close()
	for _, method := range []string{http.MethodGet, http.MethodPost} {
		req := httptest.NewRequest(method, "/auth/login", strings.NewReader("email=ada@example.com&password=wrong"))
		req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
		req.AddCookie(&http.Cookie{Name: "_test", Value: strings.Repeat("a", 64), Path: "/"})
		recorder := httptest.NewRecorder()
		e.auth.Handler().ServeHTTP(recorder, req)
		resp := recorder.Result()
		text := body(t, resp)
		if resp.StatusCode != http.StatusServiceUnavailable {
			t.Fatalf("%s load failure status = %s, body = %s", method, resp.Status, text)
		}
		if !strings.Contains(text, "temporarily unavailable") {
			t.Fatalf("%s load failure page = %s", method, text)
		}
	}
}

func TestSessionStoreSaveFailureReturns503(t *testing.T) {
	e := newEnv(t, func(c *Config) {
		c.Sessions = NewSessionStoreWithBackend("_test", time.Hour, &failingSaveBackend{
			MemorySessionBackend: NewMemorySessionBackend(), err: errors.New("database down"),
		})
	})
	defer e.close()
	resp := e.get(t, "/auth/login")
	text := body(t, resp)
	if resp.StatusCode != http.StatusServiceUnavailable {
		t.Fatalf("save failure status = %s, body = %s", resp.Status, text)
	}
	if !strings.Contains(text, "temporarily unavailable") {
		t.Fatalf("save failure page = %s", text)
	}
}

func TestUserStoreFailureReturns503(t *testing.T) {
	e := newEnv(t, nil)
	defer e.close()

	sess := e.auth.Sessions().Load(httptest.NewRequest(http.MethodGet, "/", nil))
	sess.Set(sessionUserID, "1")
	sess.Set(sessionVersion, "0")
	sess.Set(sessionSignedIn, fmt.Sprintf("%d", time.Now().Unix()))
	recorder := httptest.NewRecorder()
	if err := e.auth.Sessions().Commit(sess, recorder); err != nil {
		t.Fatal(err)
	}
	cookies := recorder.Result().Cookies()
	if len(cookies) == 0 {
		t.Fatal("test session has no cookie")
	}

	e.auth.store = failingUserStore{Store: e.auth.store, err: errors.New("user database down")}
	req := httptest.NewRequest(http.MethodGet, "/auth/login", nil)
	req.AddCookie(cookies[0])
	respRecorder := httptest.NewRecorder()
	e.auth.Handler().ServeHTTP(respRecorder, req)
	resp := respRecorder.Result()
	text := body(t, resp)
	if resp.StatusCode != http.StatusServiceUnavailable {
		t.Fatalf("user store failure status = %s, body = %s", resp.Status, text)
	}
	if !strings.Contains(text, "temporarily unavailable") {
		t.Fatalf("user store failure page = %s", text)
	}
}

type failingUserStore struct {
	Store
	err error
}

func (s failingUserStore) UserByID(context.Context, int64) (*User, error) {
	return nil, s.err
}

type recordingSessionBackend struct {
	*MemorySessionBackend
	lastRetire []string
}

func (b *recordingSessionBackend) Save(ctx context.Context, id string, record SessionRecord, retire []string) error {
	b.lastRetire = append([]string(nil), retire...)
	return b.MemorySessionBackend.Save(ctx, id, record, retire)
}

type failingSaveBackend struct {
	*MemorySessionBackend
	err error
}

func (b *failingSaveBackend) Save(context.Context, string, SessionRecord, []string) error {
	return b.err
}

type failingLoadBackend struct {
	err error
}

func (b failingLoadBackend) Load(context.Context, string, time.Time) (*SessionRecord, error) {
	return nil, b.err
}

func (b failingLoadBackend) Save(context.Context, string, SessionRecord, []string) error {
	return nil
}

func (b failingLoadBackend) Delete(context.Context, string) error {
	return nil
}
