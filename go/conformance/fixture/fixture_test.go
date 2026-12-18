package fixture

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"reflect"
	"regexp"
	"strings"
	"testing"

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
	if number, _ := ready["fixture_spec"].(json.Number).Int64(); number != 7 {
		t.Fatalf("fixture_spec = %v", ready["fixture_spec"])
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
	wantCapabilities := []any{"http", "model", "clock", "mail", "jobs", "trace", "audit", "flags", "tenancy", "webhooks", "media"}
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
	request, err := http.NewRequest(http.MethodGet, server.URL+"/auth/login", nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Accept", "text/html")
	response, err := client.Do(request)
	if err != nil {
		t.Fatalf("GET /auth/login: %v", err)
	}
	page, _ := io.ReadAll(response.Body)
	response.Body.Close()
	if response.StatusCode != 200 {
		t.Fatalf("GET /auth/login = %d %s", response.StatusCode, page)
	}
	match := regexp.MustCompile(`name="authenticity_token" value="([^"]+)"`).FindSubmatch(page)
	if len(match) != 2 {
		t.Fatalf("login HTML has no authenticity_token: %s", page)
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
	wantPhases := []trace.Phase{trace.PhaseRoute, trace.PhaseController, trace.PhaseQuery, trace.PhaseRender, trace.PhaseResponse}
	wantNames := []string{"match", controller, query, "json", "send"}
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
	}
	if document.Events[0].Parent != nil || document.Events[1].Parent != nil || document.Events[4].Parent != nil {
		t.Fatalf("root parents = %+v", document.Events)
	}
	if document.Events[2].Parent == nil || *document.Events[2].Parent != 2 || document.Events[3].Parent == nil || *document.Events[3].Parent != 2 {
		t.Fatalf("child parents = %+v", document.Events)
	}
	if document.Events[0].Data["route"] != route {
		t.Fatalf("route data = %v", document.Events[0].Data)
	}
	if document.Events[3].Data["format"] != "json" {
		t.Fatalf("render data = %v", document.Events[3].Data)
	}
	bytes, ok := document.Events[4].Data["bytes"].(float64)
	if !ok || bytes <= 0 {
		t.Fatalf("response bytes = %v", document.Events[4].Data)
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
