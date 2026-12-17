package conformance_test

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/Bindles/iron/go/conformance"
	"github.com/Bindles/iron/go/conformance/fixture"
)

const ironCasesHash = "6967f6ab3893eb72dc211b1c8bb9bfb073c1e977592db63aefc959ff6c29acae"

func sharedCasesDir(t *testing.T) string {
	t.Helper()
	_, file, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("cannot locate test source")
	}
	return filepath.Join(filepath.Dir(file), "..", "..", "conformance", "cases")
}

func loadShared(t *testing.T) []*conformance.Case {
	t.Helper()
	cases, err := conformance.LoadCasesDir(sharedCasesDir(t))
	if err != nil {
		t.Fatalf("load shared cases: %v", err)
	}
	return cases
}

func isAdapterCase(id string) bool {
	for _, prefix := range []string{"audit.", "flags.", "tenancy.", "mail.", "jobs.", "trace."} {
		if strings.HasPrefix(id, prefix) {
			return true
		}
	}
	return false
}

func TestSharedCaseHashMatchesIron(t *testing.T) {
	cases := loadShared(t)
	if len(cases) != 47 {
		t.Fatalf("loaded %d cases, want 47", len(cases))
	}
	if got := conformance.HashCases(cases); got != ironCasesHash {
		t.Fatalf("cases_hash = %s, want iron hash %s", got, ironCasesHash)
	}
}

func startFixture(t *testing.T) (*conformance.FixtureHost, func()) {
	t.Helper()
	server := httptest.NewUnstartedServer(http.NotFoundHandler())
	baseURL := "http://" + server.Listener.Addr().String()
	instance, err := fixture.NewWithBaseURL(baseURL)
	if err != nil {
		server.Close()
		t.Fatalf("fixture.NewWithBaseURL: %v", err)
	}
	server.Config.Handler = instance.Handler()
	server.Start()
	host, err := conformance.ConnectFixture(server.URL, 10*time.Second)
	if err != nil {
		server.Close()
		t.Fatalf("ConnectFixture: %v", err)
	}
	return host, func() {
		host.Close()
		server.Close()
	}
}

func TestGoFixturePassesSharedAuthAndORMCases(t *testing.T) {
	cases := loadShared(t)
	host, closeFixture := startFixture(t)
	defer closeFixture()

	authResult, err := conformance.RunCases(host, cases, conformance.RunOptions{
		Filter: "auth.", HasFilter: true, Level: "all",
	})
	if err != nil {
		t.Fatalf("auth run: %v", err)
	}
	if authResult.ExitCode != conformance.ExitPass || authResult.Report.Summary.Total != 4 || authResult.Report.Summary.Pass != 4 {
		t.Fatalf("auth result = exit %d, summary %+v", authResult.ExitCode, authResult.Report.Summary)
	}
	if authResult.Report.Host != "go" || authResult.Report.FixtureSpec != 4 || authResult.Report.CasesHash != ironCasesHash {
		t.Fatalf("auth report header = %+v", authResult.Report)
	}

	ormResult, err := conformance.RunCases(host, cases, conformance.RunOptions{
		Filter: "orm.", HasFilter: true, Level: "all",
	})
	if err != nil {
		t.Fatalf("orm run: %v", err)
	}
	if ormResult.ExitCode != conformance.ExitPass || ormResult.Report.Summary.Total != 21 || ormResult.Report.Summary.Pass != 21 {
		for _, item := range ormResult.Report.Cases {
			if item.Status != "pass" {
				t.Logf("failed case %s: %s", item.ID, item.Message)
			}
		}
		t.Fatalf("orm result = exit %d, summary %+v", ormResult.ExitCode, ormResult.Report.Summary)
	}

	coreResult, err := conformance.RunCases(host, cases, conformance.RunOptions{
		Filter: "orm.", HasFilter: true, Level: "core",
	})
	if err != nil {
		t.Fatalf("orm core run: %v", err)
	}
	if coreResult.Report.Summary.Total != 20 || coreResult.Report.Summary.Pass != 20 {
		t.Fatalf("orm core summary = %+v", coreResult.Report.Summary)
	}
	if _, err := conformance.RunCases(host, cases, conformance.RunOptions{
		Filter: "missing.", HasFilter: true, Level: "core",
	}); err == nil || !strings.Contains(err.Error(), "no cases matched") {
		t.Fatalf("empty filter error = %v", err)
	}
}

func TestGoFixturePassesAllSharedCases(t *testing.T) {
	cases := loadShared(t)
	host, closeFixture := startFixture(t)
	defer closeFixture()
	result, err := conformance.RunCases(host, cases, conformance.RunOptions{Level: "all"})
	if err != nil {
		t.Fatalf("full run: %v", err)
	}
	if result.ExitCode != conformance.ExitPass {
		for _, item := range result.Report.Cases {
			if item.Status != "pass" {
				t.Logf("failed case %s: %s", item.ID, item.Message)
			}
		}
		t.Fatalf("exit = %d, want %d", result.ExitCode, conformance.ExitPass)
	}
	summary := result.Report.Summary
	if summary.Total != 47 || summary.Pass != 47 || summary.Fail != 0 || summary.Skip != 0 {
		t.Fatalf("summary = %+v, want 47 pass, 0 fail, 0 skip", summary)
	}
	if result.Report.Host != "go" || result.Report.FixtureSpec != 4 || result.Report.CasesHash != ironCasesHash {
		t.Fatalf("report header = %+v", result.Report)
	}
	for _, item := range result.Report.Cases {
		if isAdapterCase(item.ID) {
			if item.Status != "pass" {
				t.Fatalf("adapter case %s status = %s: %s", item.ID, item.Status, item.Message)
			}
		}
	}
}

func TestGoFixtureSkipsCasesForMissingCapabilities(t *testing.T) {
	cases := loadShared(t)
	instance, err := fixture.New()
	if err != nil {
		t.Fatalf("fixture.New: %v", err)
	}
	realHandler := instance.Handler()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/__conformance/ready" {
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(`{"fixture_spec":4,"host":"go","host_version":"0.1.0","protocol_version":1,"capabilities":["http","model","clock"],"seed":1}`))
			return
		}
		realHandler.ServeHTTP(w, r)
	}))
	defer server.Close()
	host, err := conformance.ConnectFixture(server.URL, 10*time.Second)
	if err != nil {
		t.Fatalf("ConnectFixture: %v", err)
	}
	defer host.Close()
	result, err := conformance.RunCases(host, cases, conformance.RunOptions{Level: "all"})
	if err != nil {
		t.Fatalf("full run: %v", err)
	}
	if result.ExitCode != conformance.ExitSkip {
		t.Fatalf("exit = %d, want %d", result.ExitCode, conformance.ExitSkip)
	}
	summary := result.Report.Summary
	if summary.Total != 47 || summary.Pass != 25 || summary.Fail != 0 || summary.Skip != 22 {
		t.Fatalf("summary = %+v, want 25 pass, 0 fail, 22 skip", summary)
	}
	for _, item := range result.Report.Cases {
		if item.Status == "skip" {
			if !isAdapterCase(item.ID) || item.Message == "" {
				t.Fatalf("unexpected skip entry = %+v", item)
			}
		}
	}
}

func TestCookieJarsAndStateAttachment(t *testing.T) {
	handler := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/__conformance/ready":
			_, _ = w.Write([]byte(`{"fixture_spec":4,"host":"stub","host_version":"0.1.0","protocol_version":1,"capabilities":["http","model","clock","mail"],"seed":1}`))
		case "/__conformance/reset", "/__conformance/clock", "/__conformance/given":
			_, _ = w.Write([]byte(`{"ok":true}`))
		case "/__conformance/mail":
			_, _ = w.Write([]byte(`[{"id":1,"body":"token=abc"}]`))
		case "/setcookie":
			w.Header().Add("Set-Cookie", "sid=abc; Path=/; HttpOnly; Secure")
			w.Header().Add("Set-Cookie", "gone=1; Max-Age=0")
			_, _ = w.Write([]byte(`{"ok":true}`))
		case "/echo":
			cookieHeader, _ := json.Marshal(r.Header.Get("Cookie"))
			_, _ = w.Write([]byte(`{"cookie":` + string(cookieHeader) + `}`))
		case "/__conformance/model":
			_, _ = w.Write([]byte(`{"count":1}`))
		default:
			http.NotFound(w, r)
		}
	})
	server := httptest.NewServer(handler)
	defer server.Close()
	host, err := conformance.ConnectFixture(server.URL, 5*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	value, err := conformance.DecodeJSON([]byte(`{
		"schema":1,"id":"http.cookie.example","feature":"http.cookie","level":"core",
		"steps":[
			{"when":{"kind":"http","method":"GET","path":"/setcookie","cookies":"first"},
			 "then":{"status":200,"cookies":{"sid":{"value":"abc","http_only":true,"secure":true}}}},
			{"when":{"kind":"http","method":"GET","path":"/echo","cookies":"first"},
			 "then":{"status":200,"body":{"json":{"cookie":"sid=abc"}},"cookies":{"sid":{"value":"abc","http_only":true,"secure":true}},
			         "mail":[{"id":1,"body":"token=abc"}]},
			 "capture":{"token":{"from":"mail.0.body","match":"token=([a-z]+)"}}},
			{"when":{"kind":"http","method":"GET","path":"/echo","cookies":"second"},
			 "then":{"status":200,"body":{"json":{"cookie":""}},"cookies":{}}},
			{"when":{"kind":"http","method":"GET","path":"/echo","cookies":"first","headers":{"Cookie":"extra=${token}"}},
			 "then":{"status":200,"body":{"json":{"cookie":"sid=abc; extra=abc"}},"cookies":{"sid":{"value":"abc","http_only":true,"secure":true}}}},
			{"when":{"kind":"model","op":"count","model":"Post"},
			 "then":{"count":1,"cookies":{}}}
		]
	}`))
	if err != nil {
		t.Fatal(err)
	}
	item, err := conformance.ParseCase(value)
	if err != nil {
		t.Fatal(err)
	}
	result, err := conformance.RunCases(host, []*conformance.Case{item}, conformance.RunOptions{})
	if err != nil {
		t.Fatalf("run: %v", err)
	}
	if result.ExitCode != conformance.ExitPass {
		entry := result.Report.Cases[0]
		t.Fatalf("exit = %d, message = %s", result.ExitCode, entry.Message)
	}
}

func parseInlineCase(t *testing.T, document string) *conformance.Case {
	t.Helper()
	value, err := conformance.DecodeJSON([]byte(document))
	if err != nil {
		t.Fatalf("decode case: %v", err)
	}
	item, err := conformance.ParseCase(value)
	if err != nil {
		t.Fatalf("parse case: %v", err)
	}
	return item
}

func TestGoFixturePassesSyntheticMailJobsTraceCases(t *testing.T) {
	mailCase := parseInlineCase(t, `{
		"schema": 1, "id": "mail.go.synthetic_delivery", "feature": "mail.go", "level": "core",
		"steps": [
			{"when": {"kind": "http", "method": "GET", "path": "/auth/login", "headers": {"Accept": "text/html"}},
			 "then": {"status": 200},
			 "capture": {"csrf": {"from": "body.text", "match": "name=\"authenticity_token\" value=\"([^\"]+)\""}}},
			{"when": {"kind": "http", "method": "POST", "path": "/auth/password/forgot",
			          "headers": {"Accept": "application/json", "X-CSRF-Token": "${csrf}"},
			          "json": {"email": "ada@example.com"}},
			 "then": {"status": 200, "mail": [{"id": 1, "from_address": "noreply@example.com", "to_address": "ada@example.com",
			          "subject": "Reset your password", "body": "$contains:conformance-fixture: http://127.0.0.1:",
			          "created_at": "2026-01-01T00:00:00Z"}]},
			 "capture": {"token": {"from": "mail.0.body", "match": "token=([A-Za-z0-9_-]+)"}}},
			{"when": {"kind": "http", "method": "POST", "path": "/auth/password/reset",
			          "headers": {"Accept": "application/json", "X-CSRF-Token": "${csrf}"},
			          "json": {"token": "${token}", "password": "a brand new password 123", "password_confirmation": "a brand new password 123"}},
			 "then": {"status": 200, "body": {"json": {"reset": true}}, "mail": [
			   {"id": 1, "from_address": "noreply@example.com", "to_address": "ada@example.com",
			    "subject": "Reset your password", "body": "$contains:conformance-fixture: http://127.0.0.1:",
			    "created_at": "2026-01-01T00:00:00Z"},
			   {"id": 2, "from_address": "noreply@example.com", "to_address": "ada@example.com",
			    "subject": "Your password was reset", "created_at": "2026-01-01T00:00:00Z",
			    "body": "The password for your conformance-fixture account was reset. Every other session, API token and one-time link was revoked. If you did not do this, contact the application owner."}]}},
			{"when": {"kind": "http", "method": "POST", "path": "/__conformance/mail/clear"},
			 "then": {"status": 200, "body": {"json": {"cleared": 2}}, "mail": []}}
		]
	}`)
	jobsCase := parseInlineCase(t, `{
		"schema": 1, "id": "jobs.go.synthetic_run", "feature": "jobs.go", "level": "core",
		"clock": {"at": "2026-02-01T09:30:00Z"},
		"given": {"records": {"jobs": [{"id": 1, "kind": "SendDigest"}]}},
		"steps": [
			{"when": {"kind": "http", "method": "POST", "path": "/jobs/run"},
			 "then": {"status": 200, "body": {"json": {"performed": 1}},
			          "jobs": {"enqueued": [], "performed": [{"id": 1, "queue": "default", "kind": "SendDigest", "payload": "{}",
			                   "status": "performed", "attempts": 1, "created_at": "2026-02-01T09:30:00Z", "updated_at": "2026-02-01T09:30:00Z"}]}},
			 "capture": {"job_id": {"from": "jobs.performed.0.id", "match": "([0-9]+)"}}},
			{"when": {"kind": "model", "op": "find", "model": "Job", "id": 1},
			 "then": {"row": {"id": 1, "queue": "default", "kind": "SendDigest", "payload": "{}",
			          "status": "performed", "attempts": 1, "created_at": "2026-02-01T09:30:00Z", "updated_at": "2026-02-01T09:30:00Z"}}},
			{"when": {"kind": "http", "method": "POST", "path": "/jobs/run"},
			 "then": {"status": 200, "body": {"json": {"performed": 0}}}}
		]
	}`)
	traceCase := parseInlineCase(t, `{
		"schema": 1, "id": "trace.go.synthetic_buffer", "feature": "trace.go", "level": "core",
		"steps": [
			{"when": {"kind": "http", "method": "GET", "path": "/posts", "headers": {"Accept": "application/json", "X-Request-Id": "trace-case-1"}},
			 "then": {"status": 200, "trace": [{
			   "schema": 1, "request_id": "trace-case-1", "method": "GET", "path": "/posts", "route": "/posts", "status": 200,
			   "started_at": "2026-01-01T00:00:00.000Z", "total_ms": "$not_null",
			   "events": [
			     {"id": 1, "parent": null, "phase": "route", "name": "match", "start_ms": 0, "duration_ms": 0, "data": {"route": "/posts"}},
			     {"id": 2, "parent": null, "phase": "controller", "name": "PostsController#index", "start_ms": 0, "duration_ms": 0, "data": {}},
			     {"id": 3, "parent": 2, "phase": "query", "name": "select posts", "start_ms": 0, "duration_ms": 0, "data": {}},
			     {"id": 4, "parent": 2, "phase": "render", "name": "json", "start_ms": 0, "duration_ms": 0, "data": {"format": "json"}},
			     {"id": 5, "parent": null, "phase": "response", "name": "send", "start_ms": 0, "duration_ms": 0, "data": {"bytes": "$not_null"}}
			   ]}]}},
			{"when": {"kind": "http", "method": "POST", "path": "/posts",
			          "headers": {"Accept": "application/json", "X-Request-Id": "trace-case-fail"},
			          "json": {"title": "", "user_id": 999}},
			 "then": {"status": 422, "trace": [{
			   "schema": 1, "request_id": "trace-case-1", "method": "GET", "path": "/posts", "route": "/posts", "status": 200,
			   "started_at": "2026-01-01T00:00:00.000Z", "total_ms": "$not_null",
			   "events": [
			     {"id": 1, "parent": null, "phase": "route", "name": "match", "start_ms": 0, "duration_ms": 0, "data": {"route": "/posts"}},
			     {"id": 2, "parent": null, "phase": "controller", "name": "PostsController#index", "start_ms": 0, "duration_ms": 0, "data": {}},
			     {"id": 3, "parent": 2, "phase": "query", "name": "select posts", "start_ms": 0, "duration_ms": 0, "data": {}},
			     {"id": 4, "parent": 2, "phase": "render", "name": "json", "start_ms": 0, "duration_ms": 0, "data": {"format": "json"}},
			     {"id": 5, "parent": null, "phase": "response", "name": "send", "start_ms": 0, "duration_ms": 0, "data": {"bytes": "$not_null"}}
			   ]}, {
			   "schema": 1, "request_id": "trace-case-fail", "method": "POST", "path": "/posts", "route": "/posts", "status": 422,
			   "started_at": "2026-01-01T00:00:00.000Z", "total_ms": "$not_null",
			   "events": [
			     {"id": 1, "parent": null, "phase": "route", "name": "match", "start_ms": 0, "duration_ms": 0, "data": {"route": "/posts"}},
			     {"id": 2, "parent": null, "phase": "controller", "name": "PostsController#create", "start_ms": 0, "duration_ms": 0, "data": {}},
			     {"id": 3, "parent": 2, "phase": "query", "name": "insert posts", "start_ms": 0, "duration_ms": 0, "data": {}},
			     {"id": 4, "parent": 2, "phase": "render", "name": "json", "start_ms": 0, "duration_ms": 0, "data": {"format": "json"}},
			     {"id": 5, "parent": null, "phase": "response", "name": "send", "start_ms": 0, "duration_ms": 0, "data": {"bytes": "$not_null"}}
			   ]}]}},
			{"when": {"kind": "http", "method": "POST", "path": "/__conformance/trace/clear"},
			 "then": {"status": 200, "body": {"json": {"cleared": 2}}, "trace": []}}
		]
	}`)
	cases := []*conformance.Case{mailCase, jobsCase, traceCase}
	host, closeFixture := startFixture(t)
	defer closeFixture()
	result, err := conformance.RunCases(host, cases, conformance.RunOptions{Level: "all"})
	if err != nil {
		t.Fatalf("run synthetic cases: %v", err)
	}
	if result.ExitCode != conformance.ExitPass {
		for _, item := range result.Report.Cases {
			t.Logf("case %s status %s: %s", item.ID, item.Status, item.Message)
		}
		t.Fatalf("exit = %d, want %d", result.ExitCode, conformance.ExitPass)
	}
	if result.Report.Summary.Total != 3 || result.Report.Summary.Pass != 3 {
		t.Fatalf("summary = %+v", result.Report.Summary)
	}
}

func TestRunnerSkipsCasesForMissingStateCapabilities(t *testing.T) {
	instance, err := fixture.New()
	if err != nil {
		t.Fatalf("fixture.New: %v", err)
	}
	realHandler := instance.Handler()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/__conformance/ready" {
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(`{"fixture_spec":4,"host":"go","host_version":"0.1.0","protocol_version":1,"capabilities":["http","model","clock"],"seed":1}`))
			return
		}
		realHandler.ServeHTTP(w, r)
	}))
	defer server.Close()
	host, err := conformance.ConnectFixture(server.URL, 10*time.Second)
	if err != nil {
		t.Fatalf("ConnectFixture: %v", err)
	}
	defer host.Close()
	skipCases := []struct {
		id       string
		caseJSON string
		message  string
	}{
		{"mail.go.then", `{"schema":1,"id":"mail.go.then","feature":"mail.go","level":"core","steps":[{"when":{"kind":"http","method":"GET","path":"/__conformance/ready"},"then":{"status":200,"mail":[]}}]}`, "fixture capability `mail` is missing"},
		{"mail.go.capture", `{"schema":1,"id":"mail.go.capture","feature":"mail.go","level":"core","steps":[{"when":{"kind":"http","method":"GET","path":"/__conformance/ready"},"then":{"status":200},"capture":{"body":{"from":"mail.0.body","match":"(.+)"}}}]}`, "fixture capability `mail` is missing"},
		{"jobs.go.path", `{"schema":1,"id":"jobs.go.path","feature":"jobs.go","level":"core","steps":[{"when":{"kind":"http","method":"POST","path":"/jobs/run"},"then":{"status":200}}]}`, "fixture capability `jobs` is missing"},
		{"jobs.go.then", `{"schema":1,"id":"jobs.go.then","feature":"jobs.go","level":"core","steps":[{"when":{"kind":"http","method":"GET","path":"/__conformance/ready"},"then":{"status":200,"jobs":{"enqueued":[],"performed":[]}}}]}`, "fixture capability `jobs` is missing"},
		{"jobs.go.capture", `{"schema":1,"id":"jobs.go.capture","feature":"jobs.go","level":"core","steps":[{"when":{"kind":"http","method":"GET","path":"/__conformance/ready"},"then":{"status":200},"capture":{"body":{"from":"jobs.enqueued.0.id","match":"([0-9]+)"}}}]}`, "fixture capability `jobs` is missing"},
		{"trace.go.path", `{"schema":1,"id":"trace.go.path","feature":"trace.go","level":"core","steps":[{"when":{"kind":"http","method":"GET","path":"/__conformance/trace"},"then":{"status":200}}]}`, "fixture capability `trace` is missing"},
		{"trace.go.then", `{"schema":1,"id":"trace.go.then","feature":"trace.go","level":"core","steps":[{"when":{"kind":"http","method":"GET","path":"/posts"},"then":{"status":200,"trace":[]}}]}`, "fixture capability `trace` is missing"},
		{"trace.go.capture", `{"schema":1,"id":"trace.go.capture","feature":"trace.go","level":"core","steps":[{"when":{"kind":"http","method":"GET","path":"/posts"},"then":{"status":200},"capture":{"body":{"from":"trace.0.request_id","match":"(.+)"}}}]}`, "fixture capability `trace` is missing"},
		{"audit.go.capture", `{"schema":1,"id":"audit.go.capture","feature":"audit.go","level":"core","steps":[{"when":{"kind":"http","method":"GET","path":"/posts"},"then":{"status":200},"capture":{"body":{"from":"audit.0.id","match":"(.+)"}}}]}`, "fixture capability `audit` is missing"},
		{"flags.go.capture", `{"schema":1,"id":"flags.go.capture","feature":"flags.go","level":"core","steps":[{"when":{"kind":"http","method":"GET","path":"/posts"},"then":{"status":200},"capture":{"body":{"from":"flags.0.key","match":"(.+)"}}}]}`, "fixture capability `flags` is missing"},
	}
	cases := make([]*conformance.Case, 0, len(skipCases))
	expected := map[string]string{}
	for _, entry := range skipCases {
		cases = append(cases, parseInlineCase(t, entry.caseJSON))
		expected[entry.id] = entry.message
	}
	result, err := conformance.RunCases(host, cases, conformance.RunOptions{Level: "all"})
	if err != nil {
		t.Fatalf("skip run: %v", err)
	}
	if result.ExitCode != conformance.ExitSkip {
		t.Fatalf("exit = %d, want %d", result.ExitCode, conformance.ExitSkip)
	}
	summary := result.Report.Summary
	if summary.Total != len(cases) || summary.Pass != 0 || summary.Fail != 0 || summary.Skip != len(cases) {
		t.Fatalf("summary = %+v", summary)
	}
	for _, item := range result.Report.Cases {
		if item.Status != "skip" || item.Message != expected[item.ID] {
			t.Fatalf("skip entry = %+v, want message %q", item, expected[item.ID])
		}
	}
}

func fakeFixture(t *testing.T, spec int, modelBody string) *httptest.Server {
	t.Helper()
	handler := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/__conformance/ready":
			fmt.Fprintf(w, `{"fixture_spec":%d,"host":"stub","host_version":"0.1.0","protocol_version":1,"capabilities":["http","model","clock"],"seed":1}`, spec)
		case "/__conformance/reset", "/__conformance/clock", "/__conformance/given":
			_, _ = w.Write([]byte(`{"ok":true}`))
		case "/__conformance/model":
			_, _ = w.Write([]byte(modelBody))
		default:
			http.NotFound(w, r)
		}
	})
	server := httptest.NewServer(handler)
	t.Cleanup(server.Close)
	return server
}

func TestRunnerReportsFailureAndSpecMismatch(t *testing.T) {
	value, err := conformance.DecodeJSON([]byte(`{
		"schema": 1,
		"id": "orm.stub.example",
		"feature": "orm.stub",
		"level": "core",
		"steps": [{"when": {"kind": "model", "op": "count", "model": "Post"}, "then": {"count": 2}}]
	}`))
	if err != nil {
		t.Fatal(err)
	}
	item, err := conformance.ParseCase(value)
	if err != nil {
		t.Fatal(err)
	}
	server := fakeFixture(t, 4, `{"count":1}`)
	host, err := conformance.ConnectFixture(server.URL, 5*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	result, err := conformance.RunCases(host, []*conformance.Case{item}, conformance.RunOptions{})
	if err != nil {
		t.Fatalf("run: %v", err)
	}
	if result.ExitCode != conformance.ExitFailure {
		t.Fatalf("exit = %d, want %d", result.ExitCode, conformance.ExitFailure)
	}
	entry := result.Report.Cases[0]
	if entry.Status != "fail" || entry.Step == nil || *entry.Step != 1 || !strings.Contains(entry.Message, "count: expected 2, got 1") {
		t.Fatalf("failure entry = %+v (message %q)", entry, entry.Message)
	}
	if string(entry.Expected) != "2" || string(entry.Actual) != "1" {
		t.Fatalf("expected/actual = %s / %s", entry.Expected, entry.Actual)
	}

	mismatch := fakeFixture(t, 2, `{}`)
	otherHost, err := conformance.ConnectFixture(mismatch.URL, 5*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := conformance.RunCases(otherHost, []*conformance.Case{item}, conformance.RunOptions{}); err == nil || !strings.Contains(err.Error(), "fixture spec mismatch") {
		t.Fatalf("spec mismatch error = %v", err)
	}
}

func TestWriteReportHasStableHead(t *testing.T) {
	report := conformance.Report{
		Schema: conformance.ReportSchemaVersion, Host: "go", HostVersion: "0.1.0",
		FixtureSpec: 4, Runner: "go-conformance 0.1.0", Started: "2026-01-01T00:00:00Z",
		CasesHash: ironCasesHash, Summary: conformance.Summary{Total: 1, Pass: 1},
		Cases: []conformance.ReportCase{{ID: "x.y", Status: "pass", DurationMS: 1}},
	}
	path := filepath.Join(t.TempDir(), "nested", "report.json")
	if err := conformance.WriteReport(&report, path); err != nil {
		t.Fatalf("write report: %v", err)
	}
	var decoded map[string]any
	if err := json.Unmarshal(mustReadFile(t, path), &decoded); err != nil {
		t.Fatalf("decode report: %v", err)
	}
	for _, key := range []string{"schema", "host", "host_version", "fixture_spec", "runner", "started", "cases_hash", "summary", "cases"} {
		if _, ok := decoded[key]; !ok {
			t.Fatalf("report missing %q", key)
		}
	}
}

func mustReadFile(t *testing.T, path string) []byte {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read %s: %v", path, err)
	}
	return data
}
