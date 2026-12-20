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

const ironCasesHash = "6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb"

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

func TestSharedCaseHashMatchesIron(t *testing.T) {
	cases := loadShared(t)
	if len(cases) != 100 {
		t.Fatalf("loaded %d cases, want 100", len(cases))
	}
	if got := conformance.HashCases(cases); got != ironCasesHash {
		t.Fatalf("cases_hash = %s, want iron hash %s", got, ironCasesHash)
	}
}

func startFixture(t *testing.T) (*conformance.FixtureHost, func()) {
	t.Helper()
	instance, err := fixture.New()
	if err != nil {
		t.Fatalf("fixture.New: %v", err)
	}
	server := httptest.NewServer(instance.Handler())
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
	if authResult.ExitCode != conformance.ExitPass || authResult.Report.Summary.Total != 22 || authResult.Report.Summary.Pass != 22 {
		t.Fatalf("auth result = exit %d, summary %+v", authResult.ExitCode, authResult.Report.Summary)
	}
	if authResult.Report.Host != "go" || authResult.Report.FixtureSpec != 11 || authResult.Report.CasesHash != ironCasesHash {
		t.Fatalf("auth report header = %+v", authResult.Report)
	}

	ormResult, err := conformance.RunCases(host, cases, conformance.RunOptions{
		Filter: "orm.", HasFilter: true, Level: "all",
	})
	if err != nil {
		t.Fatalf("orm run: %v", err)
	}
	if ormResult.ExitCode != conformance.ExitPass || ormResult.Report.Summary.Total != 37 || ormResult.Report.Summary.Pass != 37 {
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
	if coreResult.Report.Summary.Total != 36 || coreResult.Report.Summary.Pass != 36 {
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
	if summary.Total != 100 || summary.Pass != 100 || summary.Fail != 0 || summary.Skip != 0 {
		t.Fatalf("summary = %+v, want 100 pass, 0 fail, 0 skip", summary)
	}
	if result.Report.Host != "go" || result.Report.FixtureSpec != 11 || result.Report.CasesHash != ironCasesHash {
		t.Fatalf("report header = %+v", result.Report)
	}
	for _, item := range result.Report.Cases {
		if strings.HasPrefix(item.ID, "audit.") || strings.HasPrefix(item.ID, "flags.") || strings.HasPrefix(item.ID, "tenancy.") || strings.HasPrefix(item.ID, "webhooks.") || strings.HasPrefix(item.ID, "media.") || strings.HasPrefix(item.ID, "storage.") || strings.HasPrefix(item.ID, "jobs.") || strings.HasPrefix(item.ID, "trace.") {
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
			_, _ = w.Write([]byte(`{"fixture_spec":11,"host":"go","host_version":"0.1.0","protocol_version":1,"capabilities":["http","model","clock"],"seed":1}`))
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
	if summary.Total != 100 || summary.Pass != 55 || summary.Fail != 0 || summary.Skip != 45 {
		t.Fatalf("summary = %+v, want 55 pass, 0 fail, 45 skip", summary)
	}
	for _, item := range result.Report.Cases {
		if item.Status == "skip" {
			allowed := strings.HasPrefix(item.ID, "audit.") || strings.HasPrefix(item.ID, "flags.") ||
				strings.HasPrefix(item.ID, "tenancy.") || strings.HasPrefix(item.ID, "webhooks.") ||
				strings.HasPrefix(item.ID, "media.") || strings.HasPrefix(item.ID, "storage.") ||
				strings.HasPrefix(item.ID, "jobs.") || strings.HasPrefix(item.ID, "trace.")
			if strings.HasPrefix(item.ID, "auth.") {
				allowed = strings.Contains(item.Message, "`mail`")
			}
			if !allowed || item.Message == "" {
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
			_, _ = w.Write([]byte(`{"fixture_spec":11,"host":"stub","host_version":"0.1.0","protocol_version":1,"capabilities":["http","model","clock","mail"],"seed":1}`))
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
	server := fakeFixture(t, 11, `{"count":1}`)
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
		FixtureSpec: 8, Runner: "go-conformance 0.1.0", Started: "2026-01-01T00:00:00Z",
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
