package postgres

import (
	"context"
	"database/sql"
	"encoding/json"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"net/url"
	"os"
	"strings"
	"testing"
	"time"

	auth "github.com/Bindles/iron/go/auth"
	_ "github.com/jackc/pgx/v5/stdlib"
)

func openPostgres(t *testing.T, ctx context.Context, dsn string) *sql.DB {
	t.Helper()
	db, err := sql.Open("pgx", dsn)
	if err != nil {
		t.Fatal(err)
	}
	if err := db.PingContext(ctx); err != nil {
		db.Close()
		t.Fatal(err)
	}
	return db
}

func resetSessionSchema(t *testing.T, ctx context.Context, db *sql.DB) {
	t.Helper()
	if _, err := db.ExecContext(ctx, `drop table if exists auth_sessions`); err != nil {
		t.Fatal(err)
	}
	for _, statement := range strings.Split(Schema, ";") {
		statement = strings.TrimSpace(statement)
		if statement == "" {
			continue
		}
		if _, err := db.ExecContext(ctx, statement); err != nil {
			t.Fatalf("schema: %v", err)
		}
	}
}

func TestPostgresSessionSharedByTwoHTTPHandlers(t *testing.T) {
	dsn := os.Getenv("AUTH_TEST_POSTGRES_DSN")
	if dsn == "" {
		t.Skip("set AUTH_TEST_POSTGRES_DSN to a disposable PostgreSQL database")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()

	dbA, dbB := openPostgres(t, ctx, dsn), openPostgres(t, ctx, dsn)
	defer dbA.Close()
	defer dbB.Close()
	resetSessionSchema(t, ctx, dbA)

	users := auth.NewMemoryStore()
	cfg := auth.DefaultConfig()
	cfg.BaseURL = "http://example.test"
	cfg.Mailer = auth.NewMemoryMailer()
	cfg.Store = users
	cfgA := cfg
	cfgA.Sessions = auth.NewSessionStoreWithBackend("_pg_http", time.Hour, NewSessionBackend(dbA))
	cfgB := cfg
	cfgB.Sessions = auth.NewSessionStoreWithBackend("_pg_http", time.Hour, NewSessionBackend(dbB))
	a, err := auth.New(cfgA)
	if err != nil {
		t.Fatal(err)
	}
	b, err := auth.New(cfgB)
	if err != nil {
		t.Fatal(err)
	}
	srvA := httptest.NewServer(a.Handler())
	defer srvA.Close()
	srvB := httptest.NewServer(b.Handler())
	defer srvB.Close()

	jar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatal(err)
	}
	client := &http.Client{Jar: jar, CheckRedirect: func(*http.Request, []*http.Request) error {
		return http.ErrUseLastResponse
	}}

	sessionReq, err := http.NewRequest(http.MethodGet, srvA.URL+"/auth/session", nil)
	if err != nil {
		t.Fatal(err)
	}
	sessionReq.Header.Set("Accept", "application/json")
	resp, err := client.Do(sessionReq)
	if err != nil {
		t.Fatal(err)
	}
	var sessionData struct {
		CSRF string `json:"csrf_token"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&sessionData); err != nil {
		resp.Body.Close()
		t.Fatal(err)
	}
	resp.Body.Close()

	form := url.Values{
		"authenticity_token":    {sessionData.CSRF},
		"email":                 {"shared@example.com"},
		"password":              {"correct horse battery staple"},
		"password_confirmation": {"correct horse battery staple"},
	}
	req, err := http.NewRequest(http.MethodPost, srvA.URL+"/auth/register", strings.NewReader(form.Encode()))
	if err != nil {
		t.Fatal(err)
	}
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	req.Header.Set("Accept", "application/json")
	resp, err = client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode != http.StatusCreated && resp.StatusCode != http.StatusOK {
		t.Fatalf("register status = %s", resp.Status)
	}

	sessionBReq, err := http.NewRequest(http.MethodGet, srvB.URL+"/auth/session", nil)
	if err != nil {
		t.Fatal(err)
	}
	sessionBReq.Header.Set("Accept", "application/json")
	resp, err = client.Do(sessionBReq)
	if err != nil {
		t.Fatal(err)
	}
	var userData struct {
		User *struct {
			Email string `json:"email"`
		} `json:"user"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&userData); err != nil {
		resp.Body.Close()
		t.Fatal(err)
	}
	resp.Body.Close()
	if userData.User == nil || userData.User.Email != "shared@example.com" {
		t.Fatalf("second HTTP handler saw user=%+v", userData.User)
	}
}

// TestPostgresSessionBackendSharedByTwoHandles is opt-in because it needs a
// disposable PostgreSQL database. It deliberately drops auth_sessions; never
// point it at a database that contains real sessions.
//
//	AUTH_TEST_POSTGRES_DSN='postgres://user@127.0.0.1:5432/auth_test?sslmode=disable' \
//	  go test ./auth/postgres -run TestPostgresSessionBackendSharedByTwoHandles -v
func TestPostgresSessionBackendSharedByTwoHandles(t *testing.T) {
	dsn := os.Getenv("AUTH_TEST_POSTGRES_DSN")
	if dsn == "" {
		t.Skip("set AUTH_TEST_POSTGRES_DSN to a disposable PostgreSQL database")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()

	dbA, dbB := openPostgres(t, ctx, dsn), openPostgres(t, ctx, dsn)
	defer dbA.Close()
	defer dbB.Close()
	resetSessionSchema(t, ctx, dbA)

	storeA := auth.NewSessionStoreWithBackend("_pg_test", time.Hour, NewSessionBackend(dbA))
	storeB := auth.NewSessionStoreWithBackend("_pg_test", time.Hour, NewSessionBackend(dbB))
	recorder := httptest.NewRecorder()
	created := storeA.Load(httptest.NewRequest(http.MethodGet, "/", nil))
	created.Set("probe", "alpha")
	if err := storeA.Commit(created, recorder); err != nil {
		t.Fatal(err)
	}
	cookies := recorder.Result().Cookies()
	if len(cookies) == 0 {
		t.Fatal("first store did not issue a cookie")
	}

	requestB := httptest.NewRequest(http.MethodGet, "/", nil)
	requestB.AddCookie(cookies[0])
	loaded := storeB.Load(requestB)
	if err := loaded.Err(); err != nil {
		t.Fatal(err)
	}
	if got := loaded.Get("probe"); got != "alpha" {
		t.Fatalf("second handle loaded %q, want alpha", got)
	}
	loaded.Set("probe", "beta")
	if err := storeB.Commit(loaded, httptest.NewRecorder()); err != nil {
		t.Fatal(err)
	}
	if got, ok := storeA.Lookup(created.ID, "probe"); !ok || got != "beta" {
		t.Fatalf("first handle after second write = %q, %v", got, ok)
	}

	old := loaded.ID
	loaded.Regenerate()
	loaded.Set("probe", "rotated")
	if err := storeB.Commit(loaded, httptest.NewRecorder()); err != nil {
		t.Fatal(err)
	}
	if _, ok := storeA.Lookup(old, "probe"); ok {
		t.Fatal("retired session id survived rotation")
	}
	if got, ok := storeA.Lookup(loaded.ID, "probe"); !ok || got != "rotated" {
		t.Fatalf("rotated session = %q, %v", got, ok)
	}

	loaded.Destroy()
	if err := storeB.Commit(loaded, httptest.NewRecorder()); err != nil {
		t.Fatal(err)
	}
	if _, ok := storeA.Lookup(loaded.ID, "probe"); ok {
		t.Fatal("destroyed session survived")
	}

	expired := auth.SessionRecord{Data: map[string]string{"probe": "expired"}, ExpiresAt: time.Now().Add(-time.Minute)}
	if err := NewSessionBackend(dbA).Save(ctx, "expired", expired, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := NewSessionBackend(dbB).Load(ctx, "expired", time.Now()); err != auth.ErrSessionNotFound {
		t.Fatalf("expired load error = %v, want ErrSessionNotFound", err)
	}
	if err := NewSessionBackend(dbA).DeleteExpired(ctx, time.Now()); err != nil {
		t.Fatal(err)
	}
	if _, err := NewSessionBackend(dbB).Load(ctx, "expired", time.Now()); err != auth.ErrSessionNotFound {
		t.Fatalf("pruned load error = %v, want ErrSessionNotFound", err)
	}
}
