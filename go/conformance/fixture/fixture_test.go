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
	"regexp"
	"strings"
	"testing"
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
	if number, _ := ready["fixture_spec"].(json.Number).Int64(); number != 3 {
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
	if len(capabilities) != 3 || capabilities[0] != "http" || capabilities[1] != "model" || capabilities[2] != "clock" {
		t.Fatalf("capabilities = %v", capabilities)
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
