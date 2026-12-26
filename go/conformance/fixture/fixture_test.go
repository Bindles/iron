package fixture

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"runtime"
	"sort"
	"strings"
	"sync"
	"testing"

	"github.com/Bindles/iron/go/host"
	"github.com/Bindles/iron/go/trace"
)

func newTestServer(t *testing.T) (*Fixture, *httptest.Server, *http.Client) {
	t.Helper()
	instance, err := New()
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	server := httptest.NewServer(instance.Handler())
	t.Cleanup(server.Close)
	jar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatal(err)
	}
	client := &http.Client{
		Jar: jar,
		CheckRedirect: func(*http.Request, []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}
	return instance, server, client
}

func sendRequest(t *testing.T, client *http.Client, method, target string, body any, headers map[string]string) (int, []byte, http.Header) {
	t.Helper()
	var reader io.Reader
	if body != nil {
		encoded, err := json.Marshal(body)
		if err != nil {
			t.Fatalf("encode request: %v", err)
		}
		reader = bytes.NewReader(encoded)
	}
	request, err := http.NewRequest(method, target, reader)
	if err != nil {
		t.Fatalf("new request: %v", err)
	}
	if body != nil {
		request.Header.Set("Content-Type", "application/json")
	}
	request.Header.Set("Accept", "application/json")
	for name, value := range headers {
		if strings.EqualFold(name, "Host") {
			request.Host = value
			continue
		}
		request.Header.Set(name, value)
	}
	response, err := client.Do(request)
	if err != nil {
		t.Fatalf("%s %s: %v", method, target, err)
	}
	defer response.Body.Close()
	raw, err := io.ReadAll(response.Body)
	if err != nil {
		t.Fatalf("read response: %v", err)
	}
	return response.StatusCode, raw, response.Header
}

func decodeObject(t *testing.T, raw []byte) map[string]any {
	t.Helper()
	decoded, err := decodeJSON(raw)
	if err != nil {
		t.Fatalf("decode %q: %v", string(raw), err)
	}
	object, ok := decoded.(map[string]any)
	if !ok {
		t.Fatalf("expected object, got %s", string(raw))
	}
	return object
}

func TestHandshakeDefaultSeedAndDisabledRoutes(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/ready", nil, nil)
	if status != 200 {
		t.Fatalf("ready status = %d: %s", status, raw)
	}
	ready := decodeObject(t, raw)
	if number, _ := ready["fixture_spec"].(json.Number).Int64(); number != SpecVersion {
		t.Fatalf("fixture_spec = %v, want %d", ready["fixture_spec"], SpecVersion)
	}
	if ready["host"] != "go" || ready["host_version"] != "0.1.0" {
		t.Fatalf("handshake host = %v %v", ready["host"], ready["host_version"])
	}
	if number, _ := ready["protocol_version"].(json.Number).Int64(); number != 1 {
		t.Fatalf("protocol_version = %v", ready["protocol_version"])
	}
	if number, _ := ready["seed"].(json.Number).Int64(); number != 1 {
		t.Fatalf("seed = %v", ready["seed"])
	}
	capabilities, _ := ready["capabilities"].([]any)
	wantCapabilities := []any{"http", "model", "clock", "mail", "jobs", "trace", "audit", "flags", "tenancy", "webhooks", "media", "storage"}
	if !reflect.DeepEqual(capabilities, wantCapabilities) {
		t.Fatalf("capabilities = %v, want %v", capabilities, wantCapabilities)
	}

	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/posts", nil, nil)
	if status != 200 {
		t.Fatalf("GET /posts status = %d", status)
	}
	posts, _ := decodeObject(t, raw)["posts"].([]any)
	if len(posts) != 3 {
		t.Fatalf("seed posts = %d, want 3", len(posts))
	}
	first := posts[0].(map[string]any)
	if id, _ := first["id"].(json.Number).Int64(); id != 10 || first["title"] != "First post" {
		t.Fatalf("first seed post = %v", first)
	}

	disabled, err := New()
	if err != nil {
		t.Fatal(err)
	}
	disabledServer := httptest.NewServer(Handler(disabled, false))
	defer disabledServer.Close()
	response, err := http.Get(disabledServer.URL + "/__conformance/ready")
	if err != nil {
		t.Fatal(err)
	}
	response.Body.Close()
	if response.StatusCode != 404 {
		t.Fatalf("disabled ready status = %d, want 404", response.StatusCode)
	}
}

func TestClockGivenAndModelValidation(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/clock", map[string]any{"at": "2026-02-01T09:30:00Z"}, nil)
	if status != 200 || decodeObject(t, raw)["now"] != "2026-02-01T09:30:00Z" {
		t.Fatalf("clock response = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/given", map[string]any{
		"records": map[string]any{"posts": []any{map[string]any{"id": 20, "user_id": 3, "title": "Given post"}}},
	}, nil)
	if status != 200 {
		t.Fatalf("given status = %d: %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "find", "model": "Post", "id": 20,
	}, nil)
	if status != 200 {
		t.Fatalf("find status = %d: %s", status, raw)
	}
	row := decodeObject(t, raw)["row"].(map[string]any)
	if row["body"] != "" || row["published"] != false || row["created_at"] != "2026-02-01T09:30:00Z" {
		t.Fatalf("given defaults row = %v", row)
	}

	badGiven := map[string]any{
		"replace": map[string]any{"posts": []any{map[string]any{"id": 30, "user_id": 1, "title": "Bad", "bogus": 1}}},
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/given", badGiven, nil)
	if status != 400 {
		t.Fatalf("bad given status = %d, want 400", status)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "count", "model": "Post",
	}, nil)
	if status != 200 || decodeObject(t, raw)["count"].(json.Number).String() != "4" {
		t.Fatalf("count after rejected given = %d %s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "save", "model": "Post",
		"attributes": map[string]any{"title": "", "user_id": 999},
	}, nil)
	if status != 200 {
		t.Fatalf("validation save status = %d: %s", status, raw)
	}
	outcome := decodeObject(t, raw)
	if outcome["row"] != nil {
		t.Fatalf("validation row = %v, want null", outcome["row"])
	}
	errorsObject, _ := outcome["errors"].(map[string]any)
	titleErrors, _ := errorsObject["title"].([]any)
	userErrors, _ := errorsObject["user_id"].([]any)
	if len(titleErrors) != 1 || titleErrors[0] != "can't be blank" || len(userErrors) != 1 || userErrors[0] != "must exist" {
		t.Fatalf("validation errors = %v", errorsObject)
	}
}

func TestSeedLoginAndAPITokenLifecycle(t *testing.T) {
	_, server, client := newTestServer(t)
	request, err := http.NewRequest(http.MethodGet, server.URL+"/auth/login", nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Accept", "text/html")
	response, err := client.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	raw, _ := io.ReadAll(response.Body)
	response.Body.Close()
	if response.StatusCode != 200 || !strings.Contains(string(raw), "Welcome back") {
		t.Fatalf("GET /auth/login = %d %s", response.StatusCode, raw)
	}
	match := regexp.MustCompile(`name="authenticity_token" value="([^"]+)"`).FindSubmatch(raw)
	if len(match) != 2 {
		t.Fatalf("login HTML has no authenticity_token: %s", raw)
	}
	csrf := string(match[1])
	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/auth/login", map[string]any{
		"email": "ada@example.com", "password": "correct horse battery staple",
	}, map[string]string{"X-CSRF-Token": csrf})
	if status != 200 {
		t.Fatalf("seed user login = %d %s", status, raw)
	}
	if user, _ := decodeObject(t, raw)["user"].(map[string]any); user["email"] != "ada@example.com" {
		t.Fatalf("seed login user = %s", raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/auth/session", nil, nil)
	if status != 200 {
		t.Fatalf("session = %d %s", status, raw)
	}
	session := decodeObject(t, raw)
	sessionCSRF, _ := session["csrf_token"].(string)
	if sessionCSRF == "" {
		t.Fatalf("session has no csrf token: %s", raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/auth/api-tokens", nil, nil)
	if status != 200 || !strings.Contains(string(raw), `"name":"seed token"`) || strings.Contains(string(raw), "digest") {
		t.Fatalf("seed token list = %d %s", status, raw)
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/api-tokens", map[string]any{"name": "cli"}, nil)
	if status != 403 {
		t.Fatalf("token create without CSRF = %d, want 403", status)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/api-tokens", map[string]any{"name": "cli"}, map[string]string{"X-CSRF-Token": sessionCSRF})
	if status != 201 {
		t.Fatalf("token create = %d %s", status, raw)
	}
	created := decodeObject(t, raw)
	token, _ := created["token"].(map[string]any)
	if token["name"] != "cli" || strings.Contains(string(raw), "digest") {
		t.Fatalf("token create body = %s", raw)
	}
	rawToken, _ := created["raw"].(string)
	if !strings.HasPrefix(rawToken, "iron_api_") {
		t.Fatalf("raw token = %q", rawToken)
	}
	id := token["id"].(json.Number).String()
	if id != "301" {
		t.Fatalf("issued token id = %s, want 301", id)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "find", "model": "ApiToken", "id": 301,
	}, nil)
	if status != 200 {
		t.Fatalf("model find issued token = %d %s", status, raw)
	}
	found := decodeObject(t, raw)["row"].(map[string]any)
	if found["name"] != "cli" || found["user_id"].(json.Number).String() != "1" || found["digest"] == rawToken || found["digest"] == "" {
		t.Fatalf("model issued token row = %v", found)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/auth/api-tokens", nil, nil)
	if status != 200 || strings.Contains(string(raw), rawToken) || strings.Contains(string(raw), "digest") {
		t.Fatalf("token list = %d %s", status, raw)
	}
	if tokens, _ := decodeObject(t, raw)["tokens"].([]any); len(tokens) != 2 {
		t.Fatalf("token list length = %d, want 2", len(tokens))
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/api-tokens/"+id+"/revoke", nil, map[string]string{"X-CSRF-Token": sessionCSRF})
	if status != 200 || !strings.Contains(string(raw), `"revoked":true`) {
		t.Fatalf("token revoke = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/auth/api-tokens", nil, nil)
	if status != 200 || strings.Contains(string(raw), `"id":301`) {
		t.Fatalf("token list after revoke = %d %s", status, raw)
	}
	if tokens, _ := decodeObject(t, raw)["tokens"].([]any); len(tokens) != 1 {
		t.Fatalf("token list after revoke length = %d, want 1", len(tokens))
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "count", "model": "ApiToken",
	}, nil)
	if status != 200 || decodeObject(t, raw)["count"].(json.Number).String() != "1" {
		t.Fatalf("token count after revoke = %d %s", status, raw)
	}
}

func TestSeedBearerSessionAndExpiry(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/auth/session", nil, map[string]string{
		"Authorization": "Bearer iron_api_conformance_seed",
	})
	if status != 200 {
		t.Fatalf("bearer session = %d %s", status, raw)
	}
	body := decodeObject(t, raw)
	user, _ := body["user"].(map[string]any)
	if user["email"] != "ada@example.com" || user["id"].(json.Number).String() != "1" || body["csrf_token"] != "" {
		t.Fatalf("bearer session body = %s", raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/clock", map[string]any{"at": "2027-01-02T00:00:00Z"}, nil)
	if status != 200 {
		t.Fatalf("clock advance = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/auth/session", nil, map[string]string{
		"Authorization": "Bearer iron_api_conformance_seed",
	})
	if status != 200 || decodeObject(t, raw)["user"] != nil {
		t.Fatalf("expired bearer session = %d %s", status, raw)
	}
}

func TestAuthMailRecordedInFixtureMailbox(t *testing.T) {
	_, server, client := newTestServer(t)
	csrf := loginCSRF(t, client, server)
	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/auth/password/forgot", map[string]any{"email": "ada@example.com"}, map[string]string{"X-CSRF-Token": csrf})
	if status != 200 {
		t.Fatalf("POST /auth/password/forgot = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	if status != 200 {
		t.Fatalf("GET /__conformance/mail = %d %s", status, raw)
	}
	decoded, err := decodeJSON(raw)
	if err != nil {
		t.Fatalf("decode mail: %v", err)
	}
	mails, ok := decoded.([]any)
	if !ok || len(mails) != 1 {
		t.Fatalf("mail rows = %s, want one reset mail", raw)
	}
	mail, _ := mails[0].(map[string]any)
	if mail["from_address"] != "noreply@example.com" || mail["to_address"] != "ada@example.com" || mail["subject"] != "Reset your password" {
		t.Fatalf("mail headers = %v", mail)
	}
	body, _ := mail["body"].(string)
	if !strings.Contains(body, "/auth/password/reset?token=") || mail["created_at"] == nil {
		t.Fatalf("mail body/time = %v", mail)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/mail/clear", map[string]any{}, nil)
	if status != 200 || decodeObject(t, raw)["cleared"].(json.Number).String() != "1" {
		t.Fatalf("POST /__conformance/mail/clear = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	if status != 200 {
		t.Fatalf("GET /__conformance/mail after clear = %d %s", status, raw)
	}
	decoded, err = decodeJSON(raw)
	if err != nil {
		t.Fatalf("decode cleared mail: %v", err)
	}
	if cleared, ok := decoded.([]any); !ok || len(cleared) != 0 {
		t.Fatalf("mail rows after clear = %s", raw)
	}
}

func TestAuthConfirmableToggleValidationAndReset(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/auth/confirmable", map[string]any{"confirmable": true}, nil)
	if status != 200 || decodeObject(t, raw)["confirmable"] != true {
		t.Fatalf("enable confirmable = %d %s", status, raw)
	}
	for _, body := range []map[string]any{
		{},
		{"confirmable": "yes"},
		{"confirmable": true, "extra": 1},
	} {
		status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/auth/confirmable", body, nil)
		if status != 400 || !strings.Contains(string(raw), "error") {
			t.Fatalf("invalid confirmable body %v = %d %s", body, status, raw)
		}
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/auth/confirmable", map[string]any{"confirmable": false}, nil)
	if status != 200 || decodeObject(t, raw)["confirmable"] != false {
		t.Fatalf("disable confirmable = %d %s", status, raw)
	}

	// Enable confirmation, then reset: the spec default is off, so a new
	// registration is immediately confirmed.
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/auth/confirmable", map[string]any{"confirmable": true}, nil)
	if status != 200 {
		t.Fatalf("enable confirmable before reset = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	if status != 200 {
		t.Fatalf("mail after enabling confirmable = %d %s", status, raw)
	}
	if decoded, err := decodeJSON(raw); err != nil {
		t.Fatalf("decode mail after enabling confirmable: %v", err)
	} else if mails, ok := decoded.([]any); !ok || len(mails) != 0 {
		t.Fatalf("mail after enabling confirmable = %s, want none", raw)
	}
	csrf := loginCSRF(t, client, server)
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/login", map[string]any{
		"email": "ada@example.com", "password": "correct horse battery staple",
	}, map[string]string{"X-CSRF-Token": csrf})
	if status != 200 {
		t.Fatalf("seeded login with confirmable on = %d %s", status, raw)
	}

	// The admin scope follows the same confirmation mode and keeps seeded
	// accounts confirmed.
	adminCSRF := loginPathCSRF(t, client, server, "/admin/auth/login")
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/admin/auth/login", map[string]any{
		"email": "ada@example.com", "password": "correct horse battery staple",
	}, map[string]string{"X-CSRF-Token": adminCSRF})
	if status != 200 {
		t.Fatalf("seeded admin login with confirmable on = %d %s", status, raw)
	}
	adminJar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatal(err)
	}
	adminClient := &http.Client{Jar: adminJar}
	adminCSRF = loginPathCSRF(t, adminClient, server, "/admin/auth/login")
	status, raw, _ = sendRequest(t, adminClient, http.MethodPost, server.URL+"/admin/auth/register", map[string]any{
		"email": "admin-confirm-me@example.com", "password": "correct horse battery staple", "password_confirmation": "correct horse battery staple",
	}, map[string]string{"X-CSRF-Token": adminCSRF})
	if status != 201 {
		t.Fatalf("admin register with confirmable on = %d %s", status, raw)
	}
	adminRegistered := decodeObject(t, raw)
	adminUser, _ := adminRegistered["user"].(map[string]any)
	if adminUser["confirmed"] != false || adminRegistered["confirmation_required"] != true {
		t.Fatalf("admin register with confirmable on body = %s", raw)
	}
	status, raw, _ = sendRequest(t, adminClient, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	if status != 200 {
		t.Fatalf("mail after admin registration = %d %s", status, raw)
	}
	decoded, err := decodeJSON(raw)
	if err != nil {
		t.Fatalf("decode mail after admin registration: %v", err)
	}
	mails, ok := decoded.([]any)
	if !ok || len(mails) != 1 {
		t.Fatalf("mail after admin registration = %s, want one", raw)
	}
	adminMail, _ := mails[0].(map[string]any)
	if adminMail["to_address"] != "admin-confirm-me@example.com" || adminMail["subject"] != "Confirm your email" {
		t.Fatalf("admin confirmation mail = %v", adminMail)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", nil, nil)
	if status != 200 {
		t.Fatalf("reset = %d %s", status, raw)
	}
	csrf = loginCSRF(t, client, server)
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/register", map[string]any{
		"email": "reset-check@example.com", "password": "correct horse battery staple", "password_confirmation": "correct horse battery staple",
	}, map[string]string{"X-CSRF-Token": csrf})
	if status != 201 {
		t.Fatalf("register after reset = %d %s", status, raw)
	}
	registered := decodeObject(t, raw)
	user, _ := registered["user"].(map[string]any)
	if user["confirmed"] != true || registered["confirmation_required"] != false {
		t.Fatalf("register after reset body = %s", raw)
	}
}

func TestGivenUniqueConstraintsAndFilesRoutes(t *testing.T) {
	_, server, client := newTestServer(t)
	duplicateUser := map[string]any{"records": map[string]any{"users": []any{map[string]any{
		"id": 9, "email": "ada@example.com", "name": "Dup", "encrypted_password": "x",
	}}}}
	status, _, _ := sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/given", duplicateUser, nil)
	if status != 400 {
		t.Fatalf("duplicate given email status = %d, want 400", status)
	}
	duplicateTag := map[string]any{"records": map[string]any{"tags": []any{map[string]any{"id": 202, "name": "tech"}}}}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/given", duplicateTag, nil)
	if status != 400 {
		t.Fatalf("duplicate given tag status = %d, want 400", status)
	}
	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "count", "model": "User",
	}, nil)
	if status != 200 || decodeObject(t, raw)["count"].(json.Number).String() != "3" {
		t.Fatalf("user count after rejected given = %d %s", status, raw)
	}

	payload := []byte("hello file")
	request, err := http.NewRequest(http.MethodPost, server.URL+"/files", bytes.NewReader(payload))
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Content-Type", "text/plain")
	response, err := client.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	raw, _ = io.ReadAll(response.Body)
	response.Body.Close()
	if response.StatusCode != 201 {
		t.Fatalf("POST /files = %d %s", response.StatusCode, raw)
	}
	digest := sha256.Sum256(payload)
	id := hex.EncodeToString(digest[:])
	file := decodeObject(t, raw)["file"].(map[string]any)
	if file["id"] != id || file["size"].(json.Number).String() != "10" || file["content_type"] != "text/plain" {
		t.Fatalf("file upload body = %s", raw)
	}
	status, raw, headers := sendRequest(t, client, http.MethodGet, server.URL+"/files/"+id, nil, nil)
	if status != 200 || string(raw) != "hello file" || headers.Get("Content-Type") != "text/plain" {
		t.Fatalf("GET /files/%s = %d %q %v", id, status, raw, headers.Get("Content-Type"))
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/test", map[string]any{"ping": true}, nil)
	if status != 200 {
		t.Fatalf("POST /webhooks/test = %d", status)
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d", status)
	}
	status, _, _ = sendRequest(t, client, http.MethodGet, server.URL+"/files/"+id, nil, nil)
	if status != 404 {
		t.Fatalf("GET file after reset = %d, want 404", status)
	}
}

func TestPostsHTTPAndSQLRange(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodPatch, server.URL+"/posts/10", map[string]any{
		"title": "Updated", "published": false,
	}, nil)
	if status != 200 || !strings.Contains(string(raw), `"title":"Updated"`) {
		t.Fatalf("PATCH /posts/10 = %d %s", status, raw)
	}
	status, _, _ = sendRequest(t, client, http.MethodDelete, server.URL+"/posts/10", nil, nil)
	if status != 200 {
		t.Fatalf("DELETE /posts/10 = %d", status)
	}
	status, _, _ = sendRequest(t, client, http.MethodGet, server.URL+"/posts/10", nil, nil)
	if status != 404 {
		t.Fatalf("GET deleted post = %d, want 404", status)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "sql", "statement": "SELECT id, title FROM posts WHERE id >= ? ORDER BY id", "binds": []any{11},
	}, nil)
	if status != 200 {
		t.Fatalf("sql op = %d %s", status, raw)
	}
	rows, _ := decodeObject(t, raw)["rows"].([]any)
	if len(rows) != 2 {
		t.Fatalf("sql rows = %s", raw)
	}
}

func assertJSONEqual(t *testing.T, got any, expectedJSON string) {
	t.Helper()
	expected, err := decodeJSON([]byte(expectedJSON))
	if err != nil {
		t.Fatalf("decode expected JSON: %v", err)
	}
	if !reflect.DeepEqual(got, expected) {
		t.Fatalf("value = %#v, want %#v", got, expected)
	}
}

func loginCSRF(t *testing.T, client *http.Client, server *httptest.Server) string {
	t.Helper()
	return loginPathCSRF(t, client, server, "/auth/login")
}

func loginPathCSRF(t *testing.T, client *http.Client, server *httptest.Server, path string) string {
	t.Helper()
	request, err := http.NewRequest(http.MethodGet, server.URL+path, nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Accept", "text/html")
	response, err := client.Do(request)
	if err != nil {
		t.Fatalf("GET %s: %v", path, err)
	}
	page, _ := io.ReadAll(response.Body)
	response.Body.Close()
	if response.StatusCode != 200 {
		t.Fatalf("GET %s = %d %s", path, response.StatusCode, page)
	}
	match := regexp.MustCompile(`name="authenticity_token" value="([^"]+)"`).FindSubmatch(page)
	if len(match) != 2 {
		t.Fatalf("%s HTML has no authenticity_token: %s", path, page)
	}
	return string(match[1])
}

func loginWithCredentials(t *testing.T, server *httptest.Server, email, password string) (int, map[string]any) {
	t.Helper()
	jar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatal(err)
	}
	client := &http.Client{Jar: jar, CheckRedirect: func(*http.Request, []*http.Request) error {
		return http.ErrUseLastResponse
	}}
	csrf := loginCSRF(t, client, server)
	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/auth/login", map[string]any{
		"email": email, "password": password,
	}, map[string]string{"X-CSRF-Token": csrf})
	return status, decodeObject(t, raw)
}

func TestAuthSyncsWithFixtureUsersTable(t *testing.T) {
	_, server, client := newTestServer(t)

	status, body := loginWithCredentials(t, server, "ada@example.com", "correct horse battery staple")
	if status != 200 {
		t.Fatalf("seed login = %d %v", status, body)
	}
	seedUser, _ := body["user"].(map[string]any)
	if seedUser["email"] != "ada@example.com" || seedUser["id"].(json.Number).String() != "1" {
		t.Fatalf("seed login user = %v", seedUser)
	}

	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/given", map[string]any{
		"records": map[string]any{
			"users": []any{map[string]any{
				"id": 20, "email": "new@example.com", "name": "New User",
				"encrypted_password": seedPasswordPHC,
				"created_at":         "2026-01-05T00:00:00Z",
				"updated_at":         "2026-01-05T00:00:00Z",
			}},
			"posts": []any{map[string]any{"id": 30, "user_id": 20, "title": "Given with user"}},
		},
	}, nil)
	if status != 200 {
		t.Fatalf("given user status = %d %s", status, raw)
	}
	status, body = loginWithCredentials(t, server, "new@example.com", "correct horse battery staple")
	if status != 200 {
		t.Fatalf("given user login = %d %v", status, body)
	}
	givenUser, _ := body["user"].(map[string]any)
	if givenUser["id"].(json.Number).String() != "20" || givenUser["email"] != "new@example.com" {
		t.Fatalf("given login user = %v", givenUser)
	}
	if createdAt, _ := givenUser["created_at"].(string); !strings.HasPrefix(createdAt, "2026-01-05T00:00:00") {
		t.Fatalf("given login created_at = %v", givenUser["created_at"])
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "update", "model": "User", "id": 20,
		"attributes": map[string]any{"email": "moved@example.com"},
	}, nil)
	if status != 200 {
		t.Fatalf("update user status = %d %s", status, raw)
	}
	updated := decodeObject(t, raw)
	if row, _ := updated["row"].(map[string]any); row["email"] != "moved@example.com" {
		t.Fatalf("updated user row = %s", raw)
	}
	if status, _ := loginWithCredentials(t, server, "new@example.com", "correct horse battery staple"); status != 401 {
		t.Fatalf("old email login = %d, want 401", status)
	}
	status, body = loginWithCredentials(t, server, "moved@example.com", "correct horse battery staple")
	if status != 200 {
		t.Fatalf("updated email login = %d %v", status, body)
	}
	if movedUser, _ := body["user"].(map[string]any); movedUser["id"].(json.Number).String() != "20" {
		t.Fatalf("updated email login user = %v", movedUser)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "destroy", "model": "User", "id": 20,
	}, nil)
	if status != 200 || decodeObject(t, raw)["count"].(json.Number).String() != "1" {
		t.Fatalf("destroy user = %d %s", status, raw)
	}
	if status, _ := loginWithCredentials(t, server, "moved@example.com", "correct horse battery staple"); status != 401 {
		t.Fatalf("destroyed user login = %d, want 401", status)
	}

	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d", status)
	}
	if status, _ := loginWithCredentials(t, server, "moved@example.com", "correct horse battery staple"); status != 401 {
		t.Fatalf("login after reset = %d, want 401", status)
	}
	if status, _ := loginWithCredentials(t, server, "ada@example.com", "correct horse battery staple"); status != 200 {
		t.Fatalf("seed login after reset = %d, want 200", status)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/given", map[string]any{
		"replace": []any{"users"},
	}, nil)
	if status != 200 {
		t.Fatalf("given replace users = %d %s", status, raw)
	}
	if status, _ := loginWithCredentials(t, server, "ada@example.com", "correct horse battery staple"); status != 401 {
		t.Fatalf("login after users replaced = %d, want 401", status)
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("second reset = %d", status)
	}

	// A user row with an invalid email is skipped when auth seeds its store.
	// Auth registration must not overwrite that fixture row.
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/given", map[string]any{
		"records": map[string]any{
			"users": []any{map[string]any{
				"id": 4, "email": "not-an-email", "name": "Placeholder",
				"encrypted_password": "keep",
				"created_at":         "2026-01-02T00:00:00Z",
				"updated_at":         "2026-01-02T00:00:00Z",
			}},
		},
	}, nil)
	if status != 200 {
		t.Fatalf("given placeholder user = %d %s", status, raw)
	}
	csrf := loginCSRF(t, client, server)
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/register", map[string]any{
		"email": "registered@example.com", "password": "correct horse battery staple",
		"password_confirmation": "correct horse battery staple",
	}, map[string]string{"X-CSRF-Token": csrf})
	if status != 201 {
		t.Fatalf("register = %d %s", status, raw)
	}
	if registered, _ := decodeObject(t, raw)["user"].(map[string]any); registered["email"] != "registered@example.com" {
		t.Fatalf("registered auth user = %s", raw)
	}
	if status, body := loginWithCredentials(t, server, "registered@example.com", "correct horse battery staple"); status != 200 {
		t.Fatalf("registered login = %d %v", status, body)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "find", "model": "User", "id": 4,
	}, nil)
	if status != 200 {
		t.Fatalf("find placeholder user = %d %s", status, raw)
	}
	row, _ := decodeObject(t, raw)["row"].(map[string]any)
	if row == nil || row["email"] != "not-an-email" || row["name"] != "Placeholder" ||
		row["encrypted_password"] != "keep" || row["created_at"] != "2026-01-02T00:00:00Z" ||
		row["updated_at"] != "2026-01-02T00:00:00Z" {
		t.Fatalf("placeholder users row changed = %s", raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "count", "model": "User",
	}, nil)
	if status != 200 || decodeObject(t, raw)["count"].(json.Number).String() != "4" {
		t.Fatalf("user count after register = %d %s", status, raw)
	}
}

func TestAuditAdapter(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/audit", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != "[]" {
		t.Fatalf("initial audit = %d %s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/audit", map[string]any{
		"actor": "user:7", "action": "update", "subject": "post:3",
		"before": map[string]any{"title": "Old", "drop": 1, "gap": nil},
		"after":  map[string]any{"title": "New", "add": true},
	}, map[string]string{"X-Request-Id": "req-42"})
	if status != 201 {
		t.Fatalf("record audit = %d %s", status, raw)
	}
	event, _ := decodeObject(t, raw)["event"].(map[string]any)
	if event["id"].(json.Number).String() != "1" || event["actor"] != "user:7" || event["action"] != "update" ||
		event["subject"] != "post:3" || event["request_id"] != "req-42" || event["timestamp_ms"].(json.Number).String() != "1767225600000" {
		t.Fatalf("recorded event = %v", event)
	}
	assertJSONEqual(t, event["changes"], `[
		{"field":"add","before":null,"after":true},
		{"field":"drop","before":1,"after":null},
		{"field":"gap","before":null,"after":null},
		{"field":"title","before":"Old","after":"New"}
	]`)

	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/audit", map[string]any{
		"actor": "", "action": "update", "subject": "post:3",
	}, nil)
	if status != 400 {
		t.Fatalf("empty actor status = %d, want 400", status)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/audit", nil, nil)
	if events, _ := decodeJSON(raw); events == nil || len(events.([]any)) != 1 {
		t.Fatalf("stored audit after invalid = %s", raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/audit", map[string]any{
		"actor": "system", "action": "touch", "subject": "post:4",
	}, nil)
	if status != 201 || decodeObject(t, raw)["event"].(map[string]any)["id"].(json.Number).String() != "2" {
		t.Fatalf("second audit = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/audit", nil, nil)
	if status != 200 || len(decodeObject(t, raw)["events"].([]any)) != 2 {
		t.Fatalf("list audit = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/audit?subject=post:3", nil, nil)
	if status != 200 {
		t.Fatalf("filter audit = %d %s", status, raw)
	}
	if filtered, _ := decodeObject(t, raw)["events"].([]any); len(filtered) != 1 || filtered[0].(map[string]any)["id"].(json.Number).String() != "1" {
		t.Fatalf("filtered audit events = %s", raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/audit?subject=nobody", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != `{"events":[]}` {
		t.Fatalf("unknown subject audit = %d %s", status, raw)
	}
	status, _, _ = sendRequest(t, client, http.MethodGet, server.URL+"/audit?bogus=1", nil, nil)
	if status != 400 {
		t.Fatalf("unknown audit query status = %d, want 400", status)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/audit/1/restore", map[string]any{
		"target": map[string]any{"title": "New", "add": true},
	}, nil)
	if status != 200 {
		t.Fatalf("restore audit = %d %s", status, raw)
	}
	assertJSONEqual(t, decodeObject(t, raw)["target"], `{"title":"Old","drop":1,"gap":null}`)
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/audit/1/replay", map[string]any{
		"target": map[string]any{"title": "Old", "drop": 1, "gap": nil},
	}, nil)
	if status != 200 {
		t.Fatalf("replay audit = %d %s", status, raw)
	}
	assertJSONEqual(t, decodeObject(t, raw)["target"], `{"title":"New","add":true}`)
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/audit/99/restore", map[string]any{"target": map[string]any{}}, nil)
	if status != 404 || decodeObject(t, raw)["error"] != "not found" {
		t.Fatalf("missing audit = %d %s", status, raw)
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/audit/1/restore", map[string]any{"target": []any{}}, nil)
	if status != 400 {
		t.Fatalf("bad restore target status = %d, want 400", status)
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/audit", map[string]any{
		"actor": "system", "action": "touch", "subject": "post:4", "before": map[string]any{},
	}, nil)
	if status != 400 {
		t.Fatalf("unpaired before status = %d, want 400", status)
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/audit", map[string]any{
		"actor": "system", "action": "touch", "subject": "post:4",
		"before": map[string]any{"": 1}, "after": map[string]any{},
	}, nil)
	if status != 400 {
		t.Fatalf("empty change field status = %d, want 400", status)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/audit/clear", nil, nil)
	if status != 200 || decodeObject(t, raw)["cleared"].(json.Number).String() != "2" {
		t.Fatalf("clear audit = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/audit", map[string]any{
		"actor": "system", "action": "touch", "subject": "post:4",
	}, nil)
	if status != 201 || decodeObject(t, raw)["event"].(map[string]any)["id"].(json.Number).String() != "1" {
		t.Fatalf("audit after clear = %d %s", status, raw)
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d", status)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/audit", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != "[]" {
		t.Fatalf("audit after reset = %d %s", status, raw)
	}
}

func TestFlagsAdapter(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/flags", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != "[]" {
		t.Fatalf("initial flags = %d %s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPut, server.URL+"/flags/checkout", map[string]any{
		"enabled": true, "percentage": 40, "allow": []any{"user-1", "beta-user"}, "deny": []any{"user-2", "blocked"},
	}, nil)
	if status != 200 {
		t.Fatalf("upsert flag = %d %s", status, raw)
	}
	assertJSONEqual(t, decodeObject(t, raw)["flag"], `{
		"name":"checkout","enabled":true,"percentage":40,
		"allow":["beta-user","user-1"],"deny":["blocked","user-2"],"kill_switch":false
	}`)
	status, raw, _ = sendRequest(t, client, http.MethodPut, server.URL+"/flags/alpha", map[string]any{"enabled": true}, nil)
	if status != 200 {
		t.Fatalf("upsert alpha = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/flags", nil, nil)
	if status != 200 {
		t.Fatalf("list flags = %d %s", status, raw)
	}
	listed, _ := decodeObject(t, raw)["flags"].([]any)
	if len(listed) != 2 || listed[0].(map[string]any)["name"] != "alpha" || listed[1].(map[string]any)["name"] != "checkout" {
		t.Fatalf("listed flags = %s", raw)
	}

	evaluate := func(query string) any {
		t.Helper()
		status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+query, nil, nil)
		if status != 200 {
			t.Fatalf("GET %s = %d %s", query, status, raw)
		}
		return decodeObject(t, raw)["evaluation"]
	}
	assertJSONEqual(t, evaluate("/flags/checkout/evaluate?subject=user-1"), `{"enabled":true,"reason":"allow_list","bucket":null}`)
	assertJSONEqual(t, evaluate("/flags/checkout/evaluate?subject=user-2"), `{"enabled":false,"reason":"deny_list","bucket":null}`)
	assertJSONEqual(t, evaluate("/flags/checkout/evaluate?subject=blocked"), `{"enabled":false,"reason":"deny_list","bucket":null}`)
	assertJSONEqual(t, evaluate("/flags/checkout/evaluate?subject=user-3"), `{"enabled":true,"reason":"percentage","bucket":25}`)
	assertJSONEqual(t, evaluate("/flags/nope/evaluate?subject=user-3"), `{"enabled":false,"reason":"not_found","bucket":null}`)
	assertJSONEqual(t, evaluate("/flags/alpha/evaluate?subject="), `{"enabled":false,"reason":"percentage","bucket":0}`)

	status, raw, _ = sendRequest(t, client, http.MethodPut, server.URL+"/flags/checkout", map[string]any{
		"enabled": true, "percentage": 40, "allow": []any{"user-1"}, "deny": []any{"user-2"}, "kill_switch": true,
	}, nil)
	if status != 200 || !strings.Contains(string(raw), `"kill_switch":true`) {
		t.Fatalf("kill flag = %d %s", status, raw)
	}
	assertJSONEqual(t, evaluate("/flags/checkout/evaluate?subject=user-1"), `{"enabled":false,"reason":"kill_switch","bucket":null}`)

	status, _, _ = sendRequest(t, client, http.MethodPut, server.URL+"/flags/checkout", map[string]any{"percentage": 101}, nil)
	if status != 400 {
		t.Fatalf("bad percentage status = %d, want 400", status)
	}
	status, _, _ = sendRequest(t, client, http.MethodPut, server.URL+"/flags/checkout", map[string]any{"percentage": "50"}, nil)
	if status != 400 {
		t.Fatalf("string percentage status = %d, want 400", status)
	}
	status, _, _ = sendRequest(t, client, http.MethodPut, server.URL+"/flags/checkout", map[string]any{"unknown": true}, nil)
	if status != 400 {
		t.Fatalf("unknown field status = %d, want 400", status)
	}
	status, _, _ = sendRequest(t, client, http.MethodPut, server.URL+"/flags/has%20space", map[string]any{}, nil)
	if status != 400 {
		t.Fatalf("bad flag name status = %d, want 400", status)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPut, server.URL+"/flags/%C3%A9", map[string]any{}, nil)
	if status != 400 || !strings.Contains(string(raw), "cannot contain `é`") {
		t.Fatalf("non-ASCII flag name = %d %s", status, raw)
	}
	status, _, _ = sendRequest(t, client, http.MethodGet, server.URL+"/flags/checkout/evaluate?subject=user-1&bogus=1", nil, nil)
	if status != 400 {
		t.Fatalf("bad query status = %d, want 400", status)
	}
	status, _, _ = sendRequest(t, client, http.MethodGet, server.URL+"/flags/checkout/evaluate", nil, nil)
	if status != 400 {
		t.Fatalf("missing subject status = %d, want 400", status)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/flags/clear", nil, nil)
	if status != 200 || decodeObject(t, raw)["cleared"].(json.Number).String() != "2" {
		t.Fatalf("clear flags = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/flags", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != `{"flags":[]}` {
		t.Fatalf("flags after clear = %d %s", status, raw)
	}
	status, _, _ = sendRequest(t, client, http.MethodPut, server.URL+"/flags/again", map[string]any{"enabled": true}, nil)
	if status != 200 {
		t.Fatalf("upsert after clear = %d", status)
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d", status)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/flags", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != "[]" {
		t.Fatalf("flags after reset = %d %s", status, raw)
	}
}

func TestTenancyAdapter(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/tenants", map[string]any{"id": " Acme ", "name": " Acme Inc "}, nil)
	if status != 201 {
		t.Fatalf("create tenant = %d %s", status, raw)
	}
	created := decodeObject(t, raw)["tenant"].(map[string]any)
	if created["id"] != "acme" || created["name"] != "Acme Inc" || created["active"] != true {
		t.Fatalf("created tenant = %v", created)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/tenants", map[string]any{"id": "acme", "name": "Duplicate"}, nil)
	if status != 409 || !strings.Contains(string(raw), "tenant `acme` already exists") {
		t.Fatalf("duplicate tenant = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/tenants", map[string]any{"id": "globex", "name": "Globex"}, nil)
	if status != 201 {
		t.Fatalf("create globex = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/tenants", map[string]any{"id": "beta", "name": "Beta", "active": false}, nil)
	if status != 201 {
		t.Fatalf("create beta = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPut, server.URL+"/tenancy/items/greeting", map[string]any{"value": "hello acme"}, map[string]string{"Host": "acme.example.test:8080"})
	if status != 200 {
		t.Fatalf("put acme item = %d %s", status, raw)
	}
	item := decodeObject(t, raw)["item"].(map[string]any)
	if item["tenant"] != "acme" || item["key"] != "greeting" || item["value"] != "hello acme" {
		t.Fatalf("acme item = %v", item)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPut, server.URL+"/tenancy/items/greeting", map[string]any{"value": "hello globex"}, map[string]string{"Host": "globex.example.test"})
	if status != 200 {
		t.Fatalf("put globex item = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPut, server.URL+"/t/acme/tenancy/items/from-path", map[string]any{"value": "via path"}, nil)
	if status != 200 || decodeObject(t, raw)["item"].(map[string]any)["tenant"] != "acme" {
		t.Fatalf("put path item = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/t/acme/tenancy/items/greeting", nil, map[string]string{"Host": "globex.example.test"})
	if status != 200 || decodeObject(t, raw)["item"].(map[string]any)["value"] != "hello globex" {
		t.Fatalf("host precedence item = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/tenancy/items", nil, map[string]string{"Host": "acme.example.test"})
	if status != 200 {
		t.Fatalf("list acme items = %d %s", status, raw)
	}
	items := decodeObject(t, raw)["items"].([]any)
	if len(items) != 2 || items[0].(map[string]any)["key"] != "from-path" || items[1].(map[string]any)["key"] != "greeting" {
		t.Fatalf("acme items = %v", items)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/tenancy/items/from-path", nil, map[string]string{"Host": "globex.example.test"})
	if status != 404 || !strings.Contains(string(raw), "item `from-path` not found") {
		t.Fatalf("cross-tenant item = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/tenancy/items/greeting", nil, map[string]string{"Host": "beta.example.test"})
	if status != 403 || !strings.Contains(string(raw), "tenant `beta` is disabled") {
		t.Fatalf("disabled tenant = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/tenancy/items/greeting", nil, map[string]string{"Host": "example.test"})
	if status != 400 || !strings.Contains(string(raw), "a tenant is required") {
		t.Fatalf("missing tenant = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/tenancy/items/greeting", nil, map[string]string{"Host": "bad_label.example.test"})
	if status != 400 || !strings.Contains(string(raw), "a tenant id cannot contain '_'") {
		t.Fatalf("invalid label = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPut, server.URL+"/tenancy/items/a%20b", map[string]any{"value": "encoded key"}, map[string]string{"Host": "acme.example.test"})
	if status != 200 || decodeObject(t, raw)["item"].(map[string]any)["key"] != "a%20b" {
		t.Fatalf("encoded item key put = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/tenancy/items/a%20b", nil, map[string]string{"Host": "acme.example.test"})
	if status != 200 || decodeObject(t, raw)["item"].(map[string]any)["value"] != "encoded key" {
		t.Fatalf("encoded item key get = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/t/acme%2Dco/tenancy/items/greeting", nil, map[string]string{"Host": "example.test"})
	if status != 400 {
		t.Fatalf("encoded tenant path = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodDelete, server.URL+"/tenants/globex", nil, nil)
	if status != 200 || decodeObject(t, raw)["removed"] != true {
		t.Fatalf("delete globex = %d %s", status, raw)
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d", status)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/tenants", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != `{"tenants":[]}` {
		t.Fatalf("tenants after reset = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/tenancy/items", nil, map[string]string{"Host": "acme.example.test"})
	if status != 404 || !strings.Contains(string(raw), "tenant `acme` does not exist") {
		t.Fatalf("items after reset = %d %s", status, raw)
	}
}

func TestWebhooksAdapter(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/endpoints", map[string]any{"id": "ep_1", "url": "https://example.test/hook", "secret": "s3cret"}, nil)
	if status != 201 || strings.TrimSpace(string(raw)) != `{"endpoint":{"id":"ep_1","url":"https://example.test/hook"}}` {
		t.Fatalf("create endpoint = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/events", map[string]any{"id": "evt_1", "topic": "post.created", "payload": "{\"id\":1}"}, nil)
	if status != 201 {
		t.Fatalf("create event = %d %s", status, raw)
	}
	header := "t=1767225600000,v1=aa89362190bb46ef87a57e73ff8428c73cef02f959215712333099fc1159a163"
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/sign", map[string]any{"endpoint_id": "ep_1", "event_id": "evt_1"}, nil)
	if status != 200 || decodeObject(t, raw)["header"] != header {
		t.Fatalf("sign = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/verify", map[string]any{"endpoint_id": "ep_1", "header": header, "body": "{\"id\":1}"}, nil)
	if status != 200 || decodeObject(t, raw)["verified"] != true {
		t.Fatalf("verify = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/verify", map[string]any{"endpoint_id": "ep_1", "header": header, "body": "{\"id\":2}"}, nil)
	if status != 400 || decodeObject(t, raw)["error"] != "the webhook signature is invalid" {
		t.Fatalf("wrong verify = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPut, server.URL+"/webhooks/guard", map[string]any{"window_ms": 1000, "capacity": 1}, nil)
	if status != 200 || decodeObject(t, raw)["guard"].(map[string]any)["len"].(json.Number).String() != "0" {
		t.Fatalf("guard put = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/guard/check", map[string]any{"key": "evt_1"}, nil)
	if status != 200 || decodeObject(t, raw)["accepted"] != true {
		t.Fatalf("guard check = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/guard/check", map[string]any{"key": "evt_2"}, nil)
	if status != 409 || decodeObject(t, raw)["error"] != "the webhook replay guard is full" {
		t.Fatalf("full guard = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/deliveries", map[string]any{
		"event_id": "evt_1", "endpoint_id": "ep_1",
		"policy": map[string]any{"max_attempts": 2, "base_delay_ms": 1000, "max_delay_ms": 4000},
	}, nil)
	if status != 201 {
		t.Fatalf("create delivery = %d %s", status, raw)
	}
	delivery := decodeObject(t, raw)["delivery"].(map[string]any)
	id := delivery["id"].(string)
	if id != "5:evt_1:ep_1" || delivery["state"] != "queued" {
		t.Fatalf("delivery = %v", delivery)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/deliveries/"+id+"/in-flight", nil, nil)
	if status != 200 || decodeObject(t, raw)["delivery"].(map[string]any)["state"] != "in_flight" {
		t.Fatalf("in-flight = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/deliveries/"+id+"/attempts", map[string]any{"number": 1, "status": 500}, nil)
	if status != 200 || decodeObject(t, raw)["delivery"].(map[string]any)["state"] != "failed" {
		t.Fatalf("attempt 1 = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/deliveries/"+id+"/attempts", map[string]any{"number": 2, "status": 503}, nil)
	if status != 200 || decodeObject(t, raw)["delivery"].(map[string]any)["state"] != "dead_letter" {
		t.Fatalf("attempt 2 = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/deliveries/"+id+"/replay", nil, nil)
	if status != 200 || decodeObject(t, raw)["delivery"].(map[string]any)["state"] != "queued" || decodeObject(t, raw)["delivery"].(map[string]any)["replayed"] != true {
		t.Fatalf("replay = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/webhooks/endpoints", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != `{"endpoints":[]}` {
		t.Fatalf("endpoints after reset = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/webhooks/deliveries", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != `{"deliveries":[]}` {
		t.Fatalf("deliveries after reset = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/webhooks/log", nil, nil)
	if status != 200 || decodeObject(t, raw)["log"].(map[string]any)["capacity"].(json.Number).String() != "10000" {
		t.Fatalf("log after reset = %d %s", status, raw)
	}
}

func TestMediaAdapter(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/media/policy", nil, nil)
	if status != 200 {
		t.Fatalf("policy = %d %s", status, raw)
	}
	policy := decodeObject(t, raw)["policy"].(map[string]any)
	if policy["max_bytes"].(json.Number).String() != "20971520" {
		t.Fatalf("default policy = %v", policy)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPut, server.URL+"/media/policy", map[string]any{
		"max_bytes": 8, "allowed": []string{"Image/PNG; q=1", " image/png", "text/plain"},
	}, nil)
	if status != 200 {
		t.Fatalf("policy put = %d %s", status, raw)
	}
	allowed := decodeObject(t, raw)["policy"].(map[string]any)["allowed"].([]any)
	if len(allowed) != 2 || allowed[0] != "image/png" || allowed[1] != "text/plain" {
		t.Fatalf("normalized policy = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/media/assets", map[string]any{
		"file_name": "Cat Photo.PNG", "content_type": "image/png", "size": 5, "data": "hello",
	}, nil)
	if status != 201 {
		t.Fatalf("upload = %d %s", status, raw)
	}
	key := "media/image/caad98d6482634ec-cat-photo.png"
	if decodeObject(t, raw)["asset"].(map[string]any)["key"] != key {
		t.Fatalf("upload key = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/media/variants", map[string]any{
		"key": key, "name": "thumb", "width": 160, "height": 120, "mode": "fit",
	}, nil)
	if status != 201 {
		t.Fatalf("variant = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/media/signed-urls", map[string]any{
		"key": key, "expires_at": 1767225700, "variant": "thumb",
	}, nil)
	payload := "v1.7b226b6579223a226d656469612f696d6167652f636161643938643634383236333465632d6361742d70686f746f2e706e67222c22657870697265735f6174223a313736373232353730302c2276617269616e74223a227468756d62227d"
	signature := "2f30197141bf30abda15ce559e2c3d44ead3c4fe6b51c66d0e3f6879c31d6190"
	if status != 200 {
		t.Fatalf("signed url = %d %s", status, raw)
	}
	signed := decodeObject(t, raw)["signed_url"].(map[string]any)
	if signed["payload"] != payload || signed["signature"] != signature {
		t.Fatalf("signed_url = %v", signed)
	}
	verify := map[string]any{"payload": payload, "signature": signature}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/media/signed-urls/verify", verify, nil)
	if status != 200 || decodeObject(t, raw)["verified"] != true {
		t.Fatalf("verify = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/media/signed-urls/verify", map[string]any{"payload": payload, "signature": "00"}, nil)
	if status != 400 || decodeObject(t, raw)["error"] != "the media signature is invalid" {
		t.Fatalf("wrong signature = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/clock", map[string]any{"advance": 100}, nil)
	if status != 200 {
		t.Fatalf("clock advance = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/media/signed-urls/verify", verify, nil)
	if status != 400 || !strings.Contains(string(raw), "the payload expired at 1767225700; now is 1767225700") {
		t.Fatalf("expired verify = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodDelete, server.URL+"/media/assets/"+key, nil, nil)
	if status != 200 || decodeObject(t, raw)["removed"] != true {
		t.Fatalf("delete = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/media/assets", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != `{"assets":[]}` {
		t.Fatalf("assets after delete = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/media/policy", nil, nil)
	if status != 200 || decodeObject(t, raw)["policy"].(map[string]any)["max_bytes"].(json.Number).String() != "20971520" {
		t.Fatalf("policy after reset = %d %s", status, raw)
	}
}

func TestJobsAdapter(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/jobs/queue", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != `{"jobs":[]}` {
		t.Fatalf("empty queue = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/jobs/queue/enqueue", map[string]any{"kind": "work"}, nil)
	if status != 201 {
		t.Fatalf("enqueue work = %d %s", status, raw)
	}
	job := decodeObject(t, raw)["job"].(map[string]any)
	if job["id"].(json.Number).String() != "1" || job["queue"] != "default" || job["kind"] != "work" {
		t.Fatalf("work job = %v", job)
	}
	payload := job["payload"].(map[string]any)
	if payload["fail_times"].(json.Number).String() != "0" || payload["max_attempts"].(json.Number).String() != "1" || payload["discard"] != false || payload["message"] != "job failed" {
		t.Fatalf("work payload = %v", payload)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/jobs/queue/enqueue", map[string]any{"kind": "echo", "payload": map[string]any{"hello": "world"}}, nil)
	if status != 201 || decodeObject(t, raw)["job"].(map[string]any)["id"].(json.Number).String() != "2" {
		t.Fatalf("enqueue echo = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/jobs/queue/enqueue", map[string]any{"kind": "work", "payload": map[string]any{"discard": "yes"}}, nil)
	if status != 400 || decodeObject(t, raw)["error"] != "`discard` must be a boolean" {
		t.Fatalf("invalid work = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/jobs/queue/run", map[string]any{"limit": 1}, nil)
	if status != 200 {
		t.Fatalf("run limit = %d %s", status, raw)
	}
	run := decodeObject(t, raw)
	if run["remaining"].(json.Number).String() != "1" {
		t.Fatalf("run remaining = %v", run)
	}
	outcomes := run["outcomes"].([]any)
	if len(outcomes) != 1 {
		t.Fatalf("run outcomes = %v", outcomes)
	}
	first := outcomes[0].(map[string]any)
	if first["status"] != "succeeded" || first["queue"] != "default" || first["attempts"].(json.Number).String() != "1" || first["error"] != nil {
		t.Fatalf("first outcome = %v", first)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/jobs/queue/reopen", map[string]any{}, nil)
	if status != 200 || decodeObject(t, raw)["reopened"] != true {
		t.Fatalf("reopen = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/jobs/queue", nil, nil)
	if status != 200 {
		t.Fatalf("pending queue = %d %s", status, raw)
	}
	pending := decodeObject(t, raw)["jobs"].([]any)
	if len(pending) != 1 || pending[0].(map[string]any)["id"].(json.Number).String() != "2" || pending[0].(map[string]any)["kind"] != "echo" {
		t.Fatalf("pending jobs = %v", pending)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/jobs/queue/run", map[string]any{}, nil)
	if status != 200 || decodeObject(t, raw)["remaining"].(json.Number).String() != "0" {
		t.Fatalf("run rest = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/scheduler/next", map[string]any{"cron": "0 * * * *", "after": 1767225600, "count": 3}, nil)
	if status != 200 {
		t.Fatalf("next = %d %s", status, raw)
	}
	next := decodeObject(t, raw)["occurrences"].([]any)
	if len(next) != 3 || next[0].(json.Number).String() != "1767229200" || next[1].(json.Number).String() != "1767232800" || next[2].(json.Number).String() != "1767236400" {
		t.Fatalf("occurrences = %v", next)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/scheduler/jobs", map[string]any{"name": "hourly", "cron": "0 * * * *", "missed_run": "skip", "hook": "queue"}, nil)
	if status != 201 {
		t.Fatalf("add job = %d %s", status, raw)
	}
	added := decodeObject(t, raw)["job"].(map[string]any)
	if added["name"] != "hourly" || added["state"] != nil {
		t.Fatalf("added job = %v", added)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPut, server.URL+"/scheduler/leader", map[string]any{"owner": "scheduler", "ttl_seconds": 3600}, nil)
	if status != 200 {
		t.Fatalf("leader put = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/scheduler/tick", map[string]any{"now": 1767229200}, nil)
	if status != 200 {
		t.Fatalf("tick = %d %s", status, raw)
	}
	tick := decodeObject(t, raw)
	leader := tick["leadership"].(map[string]any)["leader"].(map[string]any)
	if leader["owner"] != "scheduler" || leader["fencing_token"].(json.Number).String() != "1" || leader["expires_at"].(json.Number).String() != "1767232800" {
		t.Fatalf("leadership = %v", leader)
	}
	tickJobs := tick["jobs"].([]any)
	if len(tickJobs) != 1 {
		t.Fatalf("tick jobs = %v", tickJobs)
	}
	report := tickJobs[0].(map[string]any)
	if report["job"] != "hourly" || report["policy"] != "skip" || report["next_run"].(json.Number).String() != "1767232800" {
		t.Fatalf("tick report = %v", report)
	}
	due := report["due"].([]any)
	runs := report["runs"].([]any)
	if len(due) != 1 || due[0].(json.Number).String() != "1767229200" || len(runs) != 1 {
		t.Fatalf("tick due/runs = %v", report)
	}
	runEntry := runs[0].(map[string]any)
	if runEntry["outcome"] != "succeeded" || runEntry["error"] != nil || runEntry["scheduled_for"].(json.Number).String() != "1767229200" {
		t.Fatalf("tick run = %v", runEntry)
	}
	if len(report["skipped"].([]any)) != 0 || len(report["coalesced"].([]any)) != 0 {
		t.Fatalf("tick skipped/coalesced = %v", report)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/jobs/queue", nil, nil)
	if status != 200 {
		t.Fatalf("queued scheduled = %d %s", status, raw)
	}
	queued := decodeObject(t, raw)["jobs"].([]any)
	if len(queued) != 1 {
		t.Fatalf("queued jobs = %v", queued)
	}
	scheduled := queued[0].(map[string]any)
	scheduledPayload := scheduled["payload"].(map[string]any)
	if scheduled["kind"] != "scheduled" || scheduledPayload["job"] != "hourly" || scheduledPayload["timezone"] != "UTC" || scheduledPayload["scheduled_for"].(json.Number).String() != "1767229200" {
		t.Fatalf("scheduled job = %v", scheduled)
	}
	if len(scheduledPayload["coalesced"].([]any)) != 0 {
		t.Fatalf("scheduled coalesced = %v", scheduledPayload)
	}
	status, raw, _ = sendRequest(t, client, http.MethodDelete, server.URL+"/scheduler/leader", nil, nil)
	if status != 200 || decodeObject(t, raw)["leader"] != nil {
		t.Fatalf("leader delete = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/jobs/queue", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != `{"jobs":[]}` {
		t.Fatalf("queue after reset = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/scheduler/jobs", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != `{"jobs":[]}` {
		t.Fatalf("scheduler jobs after reset = %d %s", status, raw)
	}
}

func decodeTraces(t *testing.T, raw []byte) []trace.Trace {
	t.Helper()
	decoded, err := decodeJSON(raw)
	if err != nil {
		t.Fatalf("decode traces: %v", err)
	}
	items, ok := decoded.([]any)
	if !ok {
		t.Fatalf("expected trace array, got %s", raw)
	}
	traces := make([]trace.Trace, 0, len(items))
	for _, item := range items {
		encoded, err := json.Marshal(item)
		if err != nil {
			t.Fatalf("marshal trace: %v", err)
		}
		parsed, err := trace.Parse(encoded)
		if err != nil {
			t.Fatalf("invalid trace %s: %v", encoded, err)
		}
		traces = append(traces, parsed)
	}
	return traces
}

func checkTraceEventOrder(t *testing.T, document trace.Trace, method, path, route, controller, query string, status uint16) {
	t.Helper()
	if document.Schema != 1 || document.Method != method || document.Path != path || document.Status != status {
		t.Fatalf("trace header = %+v", document)
	}
	if document.Route == nil || *document.Route != route {
		t.Fatalf("trace route = %v, want %q", document.Route, route)
	}
	if document.StartedAt != "2026-01-01T00:00:00.000Z" {
		t.Fatalf("started_at = %q", document.StartedAt)
	}
	if document.TotalMS <= 0 {
		t.Fatalf("total_ms = %v, want positive", document.TotalMS)
	}
	wantPhases := []trace.Phase{trace.PhaseRoute, trace.PhaseController, trace.PhaseQuery, trace.PhaseRender}
	wantNames := []string{"match", controller, query, "json"}
	if status >= 400 {
		wantPhases = append(wantPhases, trace.PhaseController)
		wantNames = append(wantNames, "error")
	}
	wantPhases = append(wantPhases, trace.PhaseResponse)
	wantNames = append(wantNames, "send")
	responseIndex := len(wantPhases) - 1
	if len(document.Events) != len(wantPhases) {
		t.Fatalf("events = %+v, want %d", document.Events, len(wantPhases))
	}
	for index, event := range document.Events {
		if event.ID != uint32(index+1) || event.Phase != wantPhases[index] || event.Name != wantNames[index] {
			t.Fatalf("event %d = %+v, want phase %s name %q", index, event, wantPhases[index], wantNames[index])
		}
		if event.StartMS != 0 || event.DurationMS != 0 {
			t.Fatalf("event %d timing = %v/%v", index, event.StartMS, event.DurationMS)
		}
		if index == 2 || index == 3 {
			if event.Parent == nil || *event.Parent != 2 {
				t.Fatalf("child %d parent = %v, want 2", index, event.Parent)
			}
		} else if event.Parent != nil {
			t.Fatalf("root %d parent = %v, want nil", index, event.Parent)
		}
	}
	if document.Events[0].Data["route"] != route {
		t.Fatalf("route data = %v", document.Events[0].Data)
	}
	if document.Events[3].Data["format"] != "json" {
		t.Fatalf("render data = %v", document.Events[3].Data)
	}
	bytes, ok := document.Events[responseIndex].Data["bytes"].(float64)
	if !ok || bytes <= 0 {
		t.Fatalf("response bytes = %v", document.Events[responseIndex].Data)
	}
}

func TestTraceAdapter(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/trace", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != "[]" {
		t.Fatalf("empty trace buffer = %d %s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/posts", map[string]any{
		"user_id": 3, "title": "Traced", "body": "Trace me", "published": true,
	}, map[string]string{"X-Request-Id": "trace-req-1"})
	if status != 201 {
		t.Fatalf("create post = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/posts/13", nil, nil)
	if status != 200 {
		t.Fatalf("read post = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/posts/999", nil, nil)
	if status != 404 {
		t.Fatalf("missing post = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/webhooks/test", nil, nil)
	if status != 200 {
		t.Fatalf("webhook test = %d %s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/trace", nil, nil)
	if status != 200 {
		t.Fatalf("trace list = %d %s", status, raw)
	}
	traces := decodeTraces(t, raw)
	if len(traces) != 4 {
		t.Fatalf("trace count = %d, want 4 (conformance calls excluded)", len(traces))
	}
	if traces[0].RequestID != "trace-req-1" {
		t.Fatalf("request_id = %q", traces[0].RequestID)
	}
	checkTraceEventOrder(t, traces[0], "POST", "/posts", "/posts", "PostsController#create", "insert posts", 201)
	if traces[1].RequestID != "req-2" {
		t.Fatalf("second request_id = %q", traces[1].RequestID)
	}
	checkTraceEventOrder(t, traces[1], "GET", "/posts/13", "/posts/:id", "PostsController#show", "select posts", 200)
	checkTraceEventOrder(t, traces[2], "GET", "/posts/999", "/posts/:id", "PostsController#show", "select posts", 404)
	checkTraceEventOrder(t, traces[3], "POST", "/webhooks/test", "/webhooks/test", "WebhooksController#create", "select", 200)

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/trace/clear", nil, nil)
	if status != 200 || decodeObject(t, raw)["cleared"].(json.Number).String() != "4" {
		t.Fatalf("trace clear = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/trace", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != "[]" {
		t.Fatalf("trace buffer after clear = %d %s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/clock", map[string]any{"at": "2026-02-01T09:30:00Z"}, nil)
	if status != 200 {
		t.Fatalf("clock = %d %s", status, raw)
	}
	status, _, _ = sendRequest(t, client, http.MethodGet, server.URL+"/posts", nil, nil)
	if status != 200 {
		t.Fatalf("posts = %d", status)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/trace", nil, nil)
	if status != 200 {
		t.Fatalf("trace after clock = %d %s", status, raw)
	}
	afterClock := decodeTraces(t, raw)
	if len(afterClock) != 1 || afterClock[0].StartedAt != "2026-02-01T09:30:00.000Z" || afterClock[0].RequestID != "req-5" {
		t.Fatalf("trace after clock = %+v", afterClock)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d %s", status, raw)
	}
	for index := 0; index < 51; index++ {
		status, _, _ = sendRequest(t, client, http.MethodGet, server.URL+"/posts", nil, nil)
		if status != 200 {
			t.Fatalf("posts loop %d = %d", index, status)
		}
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/trace", nil, nil)
	if status != 200 {
		t.Fatalf("trace ring = %d %s", status, raw)
	}
	ring := decodeTraces(t, raw)
	if len(ring) != 50 || ring[0].RequestID != "req-2" || ring[49].RequestID != "req-51" {
		t.Fatalf("trace ring = %d first=%q last=%q", len(ring), ring[0].RequestID, ring[len(ring)-1].RequestID)
	}
}

func TestHostHTTPNegativeSemantics(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, headers := sendRequest(t, client, http.MethodGet, server.URL+"/posts", nil, map[string]string{"X-Request-Id": "host-req-1"})
	if status != 200 || headers.Get("Content-Type") != "application/json; charset=utf-8" || headers.Get("X-Request-Id") != "host-req-1" {
		t.Fatalf("GET /posts = %d type=%q id=%q body=%s", status, headers.Get("Content-Type"), headers.Get("X-Request-Id"), raw)
	}
	getLength := len(raw)
	if decodeObject(t, raw)["posts"] == nil {
		t.Fatalf("GET /posts body = %s", raw)
	}

	request, err := http.NewRequest(http.MethodHead, server.URL+"/posts", nil)
	if err != nil {
		t.Fatalf("new HEAD request: %v", err)
	}
	request.Header.Set("Accept", "application/json")
	request.Header.Set("X-Request-Id", "host-req-2")
	response, err := client.Do(request)
	if err != nil {
		t.Fatalf("HEAD /posts: %v", err)
	}
	headRaw, readErr := io.ReadAll(response.Body)
	response.Body.Close()
	if readErr != nil {
		t.Fatalf("read HEAD response: %v", readErr)
	}
	if response.StatusCode != 200 || len(headRaw) != 0 || response.ContentLength != int64(getLength) {
		t.Fatalf("HEAD /posts = %d body=%d length=%d, want 200 empty %d", response.StatusCode, len(headRaw), response.ContentLength, getLength)
	}
	if response.Header.Get("Content-Type") != "application/json; charset=utf-8" || response.Header.Get("X-Request-Id") != "host-req-2" {
		t.Fatalf("HEAD /posts headers = %v", response.Header)
	}

	status, raw, headers = sendRequest(t, client, http.MethodPut, server.URL+"/posts", nil, map[string]string{"X-Request-Id": "host-req-3"})
	if status != 405 || headers.Get("Allow") != "GET,HEAD,POST" || headers.Get("Content-Type") != "application/json; charset=utf-8" || headers.Get("X-Request-Id") != "host-req-3" {
		t.Fatalf("PUT /posts = %d allow=%q type=%q id=%q body=%s", status, headers.Get("Allow"), headers.Get("Content-Type"), headers.Get("X-Request-Id"), raw)
	}
	if decodeObject(t, raw)["error"] != "method not allowed" {
		t.Fatalf("PUT /posts body = %s", raw)
	}

	status, raw, headers = sendRequest(t, client, http.MethodGet, server.URL+"/missing", nil, map[string]string{"X-Request-Id": "host-req-4"})
	if status != 404 || headers.Get("Content-Type") != "application/json; charset=utf-8" || headers.Get("X-Request-Id") != "host-req-4" {
		t.Fatalf("GET /missing = %d type=%q id=%q body=%s", status, headers.Get("Content-Type"), headers.Get("X-Request-Id"), raw)
	}
	if decodeObject(t, raw)["error"] != "not found" {
		t.Fatalf("GET /missing body = %s", raw)
	}

	status, _, headers = sendRequest(t, client, http.MethodGet, server.URL+"/posts", nil, nil)
	if status != 200 || headers.Get("X-Request-Id") != "req-5" {
		t.Fatalf("generated request id = %d %q, want req-5", status, headers.Get("X-Request-Id"))
	}

	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/trace", nil, nil)
	if status != 200 {
		t.Fatalf("trace list = %d %s", status, raw)
	}
	sawHead := false
	for _, document := range decodeTraces(t, raw) {
		if document.RequestID != "host-req-2" {
			continue
		}
		sawHead = true
		response := document.Events[len(document.Events)-1]
		if response.Phase != trace.PhaseResponse || response.Data["bytes"] != float64(getLength) {
			t.Fatalf("HEAD trace response bytes = %v, want %d", response.Data["bytes"], getLength)
		}
	}
	if !sawHead {
		t.Fatalf("HEAD trace host-req-2 is missing")
	}
}

func TestFixtureSpecAuthMatchesJSON(t *testing.T) {
	_, sourceFile, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("cannot locate fixture test source")
	}
	specPath := filepath.Join(filepath.Dir(sourceFile), "..", "..", "..", "conformance", "fixture", "spec.json")
	raw, err := os.ReadFile(specPath)
	if err != nil {
		t.Fatalf("read fixture spec: %v", err)
	}
	var spec struct {
		FixtureSpec int `json:"fixture_spec"`
		Auth        struct {
			MaximumAttempts  int  `json:"maximum_attempts"`
			ThrottleAttempts int  `json:"throttle_attempts"`
			TrustProxy       bool `json:"trust_proxy_headers"`
			Confirmable      bool `json:"confirmable"`
		} `json:"auth"`
	}
	if err := json.Unmarshal(raw, &spec); err != nil {
		t.Fatalf("parse fixture spec: %v", err)
	}
	if spec.FixtureSpec != SpecVersion {
		t.Fatalf("spec fixture_spec = %d, Go fixture reports %d", spec.FixtureSpec, SpecVersion)
	}
	if spec.Auth.MaximumAttempts != AuthMaximumAttempts || spec.Auth.ThrottleAttempts != AuthThrottleAttempts || spec.Auth.TrustProxy != AuthTrustProxyHeaders || spec.Auth.Confirmable != AuthConfirmable {
		t.Fatalf("spec auth = max %d throttle %d trust %v confirmable %v; Go fixture uses max %d throttle %d trust %v confirmable %v", spec.Auth.MaximumAttempts, spec.Auth.ThrottleAttempts, spec.Auth.TrustProxy, spec.Auth.Confirmable, AuthMaximumAttempts, AuthThrottleAttempts, AuthTrustProxyHeaders, AuthConfirmable)
	}
}

func TestFixtureRouteSpecsCoverEverySpecRoute(t *testing.T) {
	_, sourceFile, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("cannot locate fixture test source")
	}
	specPath := filepath.Join(filepath.Dir(sourceFile), "..", "..", "..", "conformance", "fixture", "spec.json")
	raw, err := os.ReadFile(specPath)
	if err != nil {
		t.Fatalf("read fixture spec: %v", err)
	}
	var spec struct {
		Routes []struct {
			Method string `json:"method"`
			Path   string `json:"path"`
		} `json:"routes"`
	}
	if err := json.Unmarshal(raw, &spec); err != nil {
		t.Fatalf("parse fixture spec: %v", err)
	}
	if len(spec.Routes) == 0 {
		t.Fatal("fixture spec has no top-level routes")
	}
	registered := map[string]bool{}
	for _, route := range featureRouteSpecs() {
		method := route.method
		if method == host.AnyMethod {
			method = "*"
		}
		registered[method+" "+route.pattern] = true
	}
	specKeys := map[string]bool{}
	missing := make([]string, 0)
	for _, route := range spec.Routes {
		method := strings.ToUpper(strings.TrimSpace(route.Method))
		key := method + " " + route.Path
		specKeys[key] = true
		if registered[key] {
			continue
		}
		if method == http.MethodHead && registered[http.MethodGet+" "+route.Path] {
			continue
		}
		missing = append(missing, key)
	}
	if len(missing) > 0 {
		sort.Strings(missing)
		t.Fatalf("fixture spec routes missing from featureRouteSpecs: %s", strings.Join(missing, ", "))
	}
	allowedAliases := map[string]bool{"* /auth": true, "* /admin/auth": true}
	extra := make([]string, 0)
	for key := range registered {
		if specKeys[key] || allowedAliases[key] {
			continue
		}
		extra = append(extra, key)
	}
	if len(extra) > 0 {
		sort.Strings(extra)
		t.Fatalf("featureRouteSpecs routes not in spec or alias allowlist: %s", strings.Join(extra, ", "))
	}
}

func TestFeatureRouteSpecsOwnHandlersAndTraceMetadata(t *testing.T) {
	specs := featureRouteSpecs()
	if len(specs) == 0 {
		t.Fatal("featureRouteSpecs is empty")
	}
	seen := map[string]bool{}
	patternRoutes := map[string]string{}
	for _, spec := range specs {
		if spec.serve == nil || spec.controller == "" || spec.query == "" {
			t.Fatalf("route %s %s has incomplete metadata: %+v", spec.method, spec.pattern, spec)
		}
		key := spec.method + " " + spec.pattern
		if seen[key] {
			t.Fatalf("duplicate route registration: %s", key)
		}
		seen[key] = true
		if previous, ok := patternRoutes[spec.pattern]; ok && previous != spec.traceRoute {
			t.Fatalf("route %s has mixed trace routes %q and %q", spec.pattern, previous, spec.traceRoute)
		}
		patternRoutes[spec.pattern] = spec.traceRoute
		method := spec.method
		if method == host.AnyMethod {
			method = http.MethodPost
		}
		description := traceDescription(method, host.RequestMeta{Route: spec.pattern})
		if description.Controller != spec.controller || description.Query != spec.query {
			t.Fatalf("trace metadata for %s %s = %q/%q, want %q/%q", spec.method, spec.pattern, description.Controller, description.Query, spec.controller, spec.query)
		}
		if spec.traceRoute == "" {
			if description.Route != nil {
				t.Fatalf("trace route for %s %s = %q, want nil", spec.method, spec.pattern, *description.Route)
			}
		} else if description.Route == nil || *description.Route != spec.traceRoute {
			t.Fatalf("trace route for %s %s = %v, want %q", spec.method, spec.pattern, description.Route, spec.traceRoute)
		}
	}

	notAllowed := traceDescription(http.MethodPut, host.RequestMeta{Route: "/posts"})
	if notAllowed.Route == nil || *notAllowed.Route != "/posts" || notAllowed.Controller != "Router#dispatch" || notAllowed.Query != "select" {
		t.Fatalf("405 trace description = %+v", notAllowed)
	}
	expectedCounts := map[string]int{}
	for _, spec := range specs {
		expectedCounts[spec.pattern]++
	}
	if len(fixtureRoutes.byPattern) != len(expectedCounts) {
		t.Fatalf("byPattern has %d keys, want %d", len(fixtureRoutes.byPattern), len(expectedCounts))
	}
	for pattern, count := range expectedCounts {
		indices, ok := fixtureRoutes.byPattern[pattern]
		if !ok || len(indices) != count {
			t.Fatalf("byPattern[%q] = %v, want %d indices", pattern, indices, count)
		}
		for _, index := range indices {
			if index < 0 || index >= len(fixtureRoutes.specs) || fixtureRoutes.specs[index].pattern != pattern {
				t.Fatalf("byPattern[%q] has invalid index %d", pattern, index)
			}
		}
	}
	anyMethod := traceDescription(http.MethodDelete, host.RequestMeta{Route: "/auth"})
	if anyMethod.Route == nil || *anyMethod.Route != "/auth/*" || anyMethod.Controller != "AuthController#dispatch" {
		t.Fatalf("AnyMethod trace description = %+v", anyMethod)
	}
	notAllowedWithoutTraceRoute := traceDescription(http.MethodPatch, host.RequestMeta{Route: "/webhooks/events"})
	if notAllowedWithoutTraceRoute.Route != nil || notAllowedWithoutTraceRoute.Controller != "Router#dispatch" || notAllowedWithoutTraceRoute.Query != "select" {
		t.Fatalf("405 trace description without trace route = %+v", notAllowedWithoutTraceRoute)
	}
	unknownPattern := traceDescription(http.MethodGet, host.RequestMeta{Route: "/unknown/:id"})
	if unknownPattern.Route == nil || *unknownPattern.Route != "/unknown/:id" || unknownPattern.Controller != "Router#dispatch" || unknownPattern.Query != "select" {
		t.Fatalf("unknown pattern trace description = %+v", unknownPattern)
	}
	unmatched := traceDescription(http.MethodGet, host.RequestMeta{})
	if unmatched.Route != nil || unmatched.Controller != "Router#dispatch" || unmatched.Query != "select" {
		t.Fatalf("unmatched trace description = %+v", unmatched)
	}
}

func TestFixtureRouteParityAndTableJobs(t *testing.T) {
	_, server, client := newTestServer(t)

	status, raw, headers := sendRequest(t, client, http.MethodPut, server.URL+"/posts/13", nil, nil)
	if status != 405 || headers.Get("Allow") != "GET,HEAD,PATCH,DELETE" || decodeObject(t, raw)["error"] != "method not allowed" {
		t.Fatalf("PUT /posts/13 = %d allow=%q body=%s", status, headers.Get("Allow"), raw)
	}
	status, raw, headers = sendRequest(t, client, http.MethodPatch, server.URL+"/storage/blobs/k", nil, nil)
	if status != 405 || headers.Get("Allow") != "PUT,GET,HEAD,DELETE" || decodeObject(t, raw)["error"] != "method not allowed" {
		t.Fatalf("PATCH /storage/blobs/k = %d allow=%q body=%s", status, headers.Get("Allow"), raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/storage/blobs", nil, nil)
	if status != 404 || decodeObject(t, raw)["error"] != "not found" {
		t.Fatalf("POST /storage/blobs = %d body=%s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/jobs", nil, nil)
	if status != 200 {
		t.Fatalf("initial jobs = %d %s", status, raw)
	}
	empty := decodeObject(t, raw)
	if enqueued, ok := empty["enqueued"].([]any); !ok || len(enqueued) != 0 {
		t.Fatalf("initial enqueued = %v", empty["enqueued"])
	}
	if performed, ok := empty["performed"].([]any); !ok || len(performed) != 0 {
		t.Fatalf("initial performed = %v", empty["performed"])
	}

	given := map[string]any{"records": map[string]any{"jobs": []any{map[string]any{"id": 1, "kind": "ResetCache"}}}}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/given", given, nil)
	if status != 200 || decodeObject(t, raw)["inserted"].(json.Number).String() != "1" {
		t.Fatalf("given job = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/jobs", nil, nil)
	jobs := decodeObject(t, raw)
	enqueued, _ := jobs["enqueued"].([]any)
	if status != 200 || len(enqueued) != 1 {
		t.Fatalf("enqueued jobs = %d %s", status, raw)
	}
	first, _ := enqueued[0].(map[string]any)
	if first["queue"] != "default" || first["payload"] != "{}" || first["status"] != "queued" || first["kind"] != "ResetCache" {
		t.Fatalf("enqueued job = %v", first)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/jobs/run", nil, nil)
	if status != 200 || decodeObject(t, raw)["performed"].(json.Number).String() != "1" {
		t.Fatalf("POST /jobs/run = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/jobs", nil, nil)
	jobs = decodeObject(t, raw)
	enqueued, _ = jobs["enqueued"].([]any)
	performed, _ := jobs["performed"].([]any)
	if status != 200 || len(enqueued) != 0 || len(performed) != 1 {
		t.Fatalf("jobs after run = %d %s", status, raw)
	}
	done, _ := performed[0].(map[string]any)
	if done["status"] != "performed" || done["attempts"].(json.Number).String() != "1" || done["updated_at"] != "2026-01-01T00:00:00Z" {
		t.Fatalf("performed job = %v", done)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/jobs/run", nil, nil)
	if status != 200 || decodeObject(t, raw)["performed"].(json.Number).String() != "0" {
		t.Fatalf("second POST /jobs/run = %d %s", status, raw)
	}

	for _, test := range []struct {
		path     string
		location string
	}{
		{"/auth", "/auth/login"},
		{"/admin/auth", "/admin/auth/login"},
	} {
		status, raw, headers = sendRequest(t, client, http.MethodGet, server.URL+test.path, nil, nil)
		if status != 303 || headers.Get("Location") != test.location {
			t.Fatalf("GET %s = %d location=%q body=%s, want 303 %q", test.path, status, headers.Get("Location"), raw, test.location)
		}
	}
	for _, path := range []string{"/auth/", "/admin/auth/"} {
		status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+path, nil, nil)
		if status != 404 || decodeObject(t, raw)["error"] != "not found" {
			t.Fatalf("GET %s = %d body=%s, want 404 not found", path, status, raw)
		}
	}
}

func TestHostTraceFailuresSkipAndConcurrentRing(t *testing.T) {
	instance, server, client := newTestServer(t)
	status, _, headers := sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/ready", nil, map[string]string{"X-Request-Id": "conformance-ignored"})
	if status != 200 || headers.Get("X-Request-Id") != "" {
		t.Fatalf("ready = %d id=%q", status, headers.Get("X-Request-Id"))
	}
	if len(instance.tracesList()) != 0 {
		t.Fatalf("conformance path was traced: %d", len(instance.tracesList()))
	}

	status, _, headers = sendRequest(t, client, http.MethodGet, server.URL+"/flags", nil, nil)
	if status != 200 || headers.Get("X-Request-Id") != "req-1" {
		t.Fatalf("first feature request id = %q, want req-1", headers.Get("X-Request-Id"))
	}
	status, raw, headers := sendRequest(t, client, http.MethodGet, server.URL+"/posts/999999", nil, map[string]string{"X-Request-Id": "fail-2"})
	if status != 404 || headers.Get("X-Request-Id") != "fail-2" || decodeObject(t, raw)["error"] != "not found" {
		t.Fatalf("missing post = %d id=%q body=%s", status, headers.Get("X-Request-Id"), raw)
	}
	status, raw, headers = sendRequest(t, client, http.MethodGet, server.URL+"/missing", nil, map[string]string{"X-Request-Id": "miss-3"})
	if status != 404 || headers.Get("X-Request-Id") != "miss-3" || decodeObject(t, raw)["error"] != "not found" {
		t.Fatalf("missing route = %d id=%q body=%s", status, headers.Get("X-Request-Id"), raw)
	}

	traces := instance.tracesList()
	if len(traces) != 3 {
		t.Fatalf("trace count = %d, want 3", len(traces))
	}
	for _, document := range traces {
		if err := document.Validate(); err != nil {
			t.Fatalf("invalid trace %+v: %v", document, err)
		}
	}
	if traces[0].RequestID != "req-1" || traces[1].RequestID != "fail-2" || traces[2].RequestID != "miss-3" {
		t.Fatalf("trace ids = %q, %q, %q", traces[0].RequestID, traces[1].RequestID, traces[2].RequestID)
	}
	if traces[1].Status != 404 || traces[1].Route == nil || *traces[1].Route != "/posts/:id" {
		t.Fatalf("failed routed trace = %+v", traces[1])
	}
	if len(traces[1].Events) != 6 || traces[1].Events[4].Phase != trace.PhaseController || traces[1].Events[4].Name != "error" {
		t.Fatalf("failed routed events = %+v", traces[1].Events)
	}
	if traces[2].Status != 404 || traces[2].Route != nil {
		t.Fatalf("unmatched trace = %+v", traces[2])
	}
	if len(traces[2].Events) != 6 || traces[2].Events[4].Phase != trace.PhaseController || traces[2].Events[4].Name != "error" {
		t.Fatalf("unmatched events = %+v", traces[2].Events)
	}

	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d", status)
	}
	var wait sync.WaitGroup
	errors := make(chan error, 60)
	for index := 0; index < 60; index++ {
		wait.Add(1)
		go func(index int) {
			defer wait.Done()
			request, err := http.NewRequest(http.MethodGet, server.URL+"/flags", nil)
			if err != nil {
				errors <- err
				return
			}
			request.Header.Set("Accept", "application/json")
			request.Header.Set("X-Request-Id", fmt.Sprintf("concurrent-%d", index))
			response, err := client.Do(request)
			if err != nil {
				errors <- err
				return
			}
			_, _ = io.Copy(io.Discard, response.Body)
			response.Body.Close()
			if response.StatusCode != 200 {
				errors <- fmt.Errorf("concurrent GET /flags returned %d", response.StatusCode)
			}
		}(index)
	}
	wait.Wait()
	close(errors)
	for err := range errors {
		t.Fatal(err)
	}
	ring := instance.tracesList()
	if len(ring) != 50 {
		t.Fatalf("concurrent ring length = %d, want 50", len(ring))
	}
	for _, document := range ring {
		if err := document.Validate(); err != nil {
			t.Fatalf("concurrent ring trace invalid: %v", err)
		}
	}

	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 || len(instance.tracesList()) != 0 {
		t.Fatalf("reset did not clear concurrent ring: %d traces", len(instance.tracesList()))
	}
	status, _, headers = sendRequest(t, client, http.MethodGet, server.URL+"/flags", nil, nil)
	if status != 200 || headers.Get("X-Request-Id") != "req-1" {
		t.Fatalf("post-reset request id = %q, want req-1", headers.Get("X-Request-Id"))
	}
	if len(instance.tracesList()) != 1 || instance.tracesList()[0].RequestID != "req-1" {
		t.Fatalf("post-reset trace ring = %+v", instance.tracesList())
	}
}

func TestStorageAdapter(t *testing.T) {
	instance, server, client := newTestServer(t)
	rawRequest := func(method, path, contentType, body string) (int, []byte, http.Header) {
		t.Helper()
		request, err := http.NewRequest(method, server.URL+path, strings.NewReader(body))
		if err != nil {
			t.Fatalf("new request: %v", err)
		}
		if contentType != "" {
			request.Header.Set("Content-Type", contentType)
		}
		response, err := client.Do(request)
		if err != nil {
			t.Fatalf("%s %s: %v", method, path, err)
		}
		defer response.Body.Close()
		raw, err := io.ReadAll(response.Body)
		if err != nil {
			t.Fatalf("read response: %v", err)
		}
		return response.StatusCode, raw, response.Header
	}

	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/storage/info", nil, nil)
	if status != 200 || decodeObject(t, raw)["adapter"] != "disk" {
		t.Fatalf("storage info = %d %s", status, raw)
	}
	status, raw, headers := rawRequest(http.MethodPut, "/storage/blobs/reports/2026/hello.txt", "text/plain", "hello storage")
	if status != 200 {
		t.Fatalf("storage put = %d %s", status, raw)
	}
	putBody := decodeObject(t, raw)
	blob := putBody["blob"].(map[string]any)
	if putBody["adapter"] != "disk" {
		t.Fatalf("storage adapter = %v", putBody["adapter"])
	}
	if blob["key"] != "reports/2026/hello.txt" || blob["filename"] != "hello.txt" ||
		blob["content_type"] != "text/plain" || blob["byte_size"].(json.Number).String() != "13" ||
		blob["checksum"] != "2af83e1b2bc5ec9a" {
		t.Fatalf("storage blob = %v", blob)
	}
	storedPath := filepath.Join(instance.storage.root, "reports", "2026", "hello.txt")
	if data, err := os.ReadFile(storedPath); err != nil || string(data) != "hello storage" {
		t.Fatalf("local disk blob = %q, %v", data, err)
	}
	status, raw, headers = rawRequest(http.MethodGet, "/storage/blobs/reports/2026/hello.txt", "", "")
	if status != 200 || string(raw) != "hello storage" || headers.Get("Content-Type") != "text/plain" {
		t.Fatalf("storage get = %d %q %q", status, raw, headers.Get("Content-Type"))
	}

	signature := "1bb164b03786cacb86b49efbacf20ecdf56a5cf648de58001ba384db54c1d11d"
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/storage/signed-urls", map[string]any{
		"key": "reports/2026/hello.txt", "expires_at": 1767225660,
	}, nil)
	if status != 200 {
		t.Fatalf("signed url create = %d %s", status, raw)
	}
	signed := decodeObject(t, raw)["signed_url"].(map[string]any)
	if signed["signature"] != signature || signed["method"] != "GET" ||
		signed["url"] != "/storage/blobs/reports/2026/hello.txt?expires=1767225660&signature="+signature {
		t.Fatalf("signed url = %v", signed)
	}
	verify := map[string]any{"key": "reports/2026/hello.txt", "expires_at": 1767225660, "signature": signature}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/storage/signed-urls/verify", verify, nil)
	if status != 200 || decodeObject(t, raw)["verified"] != true {
		t.Fatalf("signed url verify = %d %s", status, raw)
	}
	wrongMethod := map[string]any{"key": "reports/2026/hello.txt", "expires_at": 1767225660, "signature": signature, "method": "PUT"}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/storage/signed-urls/verify", wrongMethod, nil)
	if status != 403 || !strings.Contains(string(raw), "the signed request is for GET, not PUT") {
		t.Fatalf("wrong method = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/storage/signed-urls", map[string]any{
		"key": "../escape", "expires_at": 1767225660,
	}, nil)
	if status != 400 || !strings.Contains(string(raw), "invalid ActiveStorage key `../escape`") {
		t.Fatalf("invalid key = %d %s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/clock", map[string]any{"advance": 60}, nil)
	if status != 200 {
		t.Fatalf("advance = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/storage/signed-urls/verify", verify, nil)
	if status != 200 || decodeObject(t, raw)["verified"] != true {
		t.Fatalf("inclusive expiry = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/clock", map[string]any{"advance": 1}, nil)
	if status != 200 {
		t.Fatalf("advance = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/storage/signed-urls/verify", verify, nil)
	if status != 403 || !strings.Contains(string(raw), "the signed request expired at 1767225660 (now 1767225661)") {
		t.Fatalf("expired = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/clock", map[string]any{"at": "1969-12-31T23:59:59Z"}, nil)
	if status != 200 {
		t.Fatalf("back clock = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/storage/signed-urls/verify", verify, nil)
	if status != 500 || !strings.Contains(string(raw), "test clock is out of storage time range") {
		t.Fatalf("pre-epoch verify = %d %s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d %s", status, raw)
	}
	if _, err := os.Stat(storedPath); !os.IsNotExist(err) {
		t.Fatalf("stored blob survived reset: %v", err)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/storage/blobs/reports/2026/hello.txt", nil, nil)
	if status != 404 || !strings.Contains(string(raw), "ActiveStorage::FileNotFoundError: no blob is stored under `reports/2026/hello.txt`") {
		t.Fatalf("missing after reset = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/storage/info", nil, nil)
	if status != 200 || decodeObject(t, raw)["adapter"] != "disk" {
		t.Fatalf("info after reset = %d %s", status, raw)
	}
	status, raw, _ = rawRequest(http.MethodPut, "/storage/blobs/uploads/raw.bin", "", "raw default")
	if status != 200 || decodeObject(t, raw)["blob"].(map[string]any)["content_type"] != "application/octet-stream" {
		t.Fatalf("default content type put = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodDelete, server.URL+"/storage/blobs/uploads/raw.bin", nil, nil)
	if status != 200 || decodeObject(t, raw)["removed"] != true {
		t.Fatalf("delete = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodDelete, server.URL+"/storage/blobs/uploads/raw.bin", nil, nil)
	if status != 404 {
		t.Fatalf("second delete = %d %s", status, raw)
	}
}
