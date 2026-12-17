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
	"strconv"
	"strings"
	"testing"
)

func newTestServer(t *testing.T) (*Fixture, *httptest.Server, *http.Client) {
	t.Helper()
	server := httptest.NewUnstartedServer(http.NotFoundHandler())
	baseURL := "http://" + server.Listener.Addr().String()
	instance, err := NewWithBaseURL(baseURL)
	if err != nil {
		server.Close()
		t.Fatalf("NewWithBaseURL: %v", err)
	}
	server.Config.Handler = instance.Handler()
	server.Start()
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
	if number, _ := ready["fixture_spec"].(json.Number).Int64(); number != 4 {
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
	wantCapabilities := []any{"http", "model", "clock", "mail", "jobs", "trace", "audit", "flags", "tenancy"}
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
	registered, _ := decodeObject(t, raw)["user"].(map[string]any)
	if registered["email"] != "registered@example.com" || registered["id"].(json.Number).String() != "5" {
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
		"kind": "model", "op": "find", "model": "User", "id": 5,
	}, nil)
	if status != 200 {
		t.Fatalf("find registered user = %d %s", status, raw)
	}
	row, _ = decodeObject(t, raw)["row"].(map[string]any)
	if row == nil || row["email"] != "registered@example.com" || row["name"] != "registered@example.com" ||
		row["admin"] != false || row["encrypted_password"] == "" || row["encrypted_password"] == "correct horse battery staple" ||
		row["created_at"] != "2026-01-01T00:00:00Z" || row["updated_at"] != "2026-01-01T00:00:00Z" {
		t.Fatalf("registered users row = %s", raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "count", "model": "User",
	}, nil)
	if status != 200 || decodeObject(t, raw)["count"].(json.Number).String() != "5" {
		t.Fatalf("user count after register = %d %s", status, raw)
	}
}

func registerWithClient(t *testing.T, server *httptest.Server, client *http.Client, email, password string) (string, string) {
	t.Helper()
	csrf := loginCSRF(t, client, server)
	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/auth/register", map[string]any{
		"email": email, "password": password, "password_confirmation": password,
	}, map[string]string{"X-CSRF-Token": csrf})
	if status != 201 {
		t.Fatalf("register %s = %d %s", email, status, raw)
	}
	user, _ := decodeObject(t, raw)["user"].(map[string]any)
	id, _ := user["id"].(json.Number)
	if id == "" || user["email"] != email {
		t.Fatalf("registered user = %s", raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/auth/session", nil, nil)
	if status != 200 {
		t.Fatalf("registered session = %d %s", status, raw)
	}
	sessionCSRF, _ := decodeObject(t, raw)["csrf_token"].(string)
	if sessionCSRF == "" {
		t.Fatalf("registered session has no csrf token: %s", raw)
	}
	return id.String(), sessionCSRF
}

func TestRegisteredUserVisibleToORMAndBearerSession(t *testing.T) {
	fixture, server, client := newTestServer(t)
	clock := fixture.Clock()
	const email = "orm-register@example.com"
	const password = "correct horse battery staple"
	id, sessionCSRF := registerWithClient(t, server, client, email, password)

	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "find", "model": "User", "id": 4,
	}, nil)
	if status != 200 {
		t.Fatalf("find registered user = %d %s", status, raw)
	}
	row, _ := decodeObject(t, raw)["row"].(map[string]any)
	hash, _ := row["encrypted_password"].(string)
	if row == nil || row["id"].(json.Number).String() != id || row["email"] != email ||
		row["name"] != email || row["admin"] != false || !strings.HasPrefix(hash, "$argon2id$") ||
		row["created_at"] != clock || row["updated_at"] != clock {
		t.Fatalf("registered users row = %s", raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "all", "model": "User",
	}, nil)
	if status != 200 || !strings.Contains(string(raw), `"email":"`+email+`"`) {
		t.Fatalf("all users = %d %s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/posts", map[string]any{
		"user_id": 4, "title": "Registered post",
	}, nil)
	if status != 201 {
		t.Fatalf("post for registered user = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/api-tokens", map[string]any{"name": "registered"},
		map[string]string{"X-CSRF-Token": sessionCSRF})
	if status != 201 {
		t.Fatalf("token for registered user = %d %s", status, raw)
	}
	rawToken, _ := decodeObject(t, raw)["raw"].(string)
	bearerClient := &http.Client{}
	status, raw, _ = sendRequest(t, bearerClient, http.MethodGet, server.URL+"/auth/session", nil, map[string]string{
		"Authorization": "Bearer " + rawToken,
	})
	if status != 200 {
		t.Fatalf("registered bearer session = %d %s", status, raw)
	}
	user, _ := decodeObject(t, raw)["user"].(map[string]any)
	if user == nil || user["id"].(json.Number).String() != id || user["email"] != email {
		t.Fatalf("registered bearer session user = %s", raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/register", map[string]any{
		"email": email, "password": password, "password_confirmation": password,
	}, map[string]string{"X-CSRF-Token": sessionCSRF})
	if status != 422 {
		t.Fatalf("duplicate register = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "count", "model": "User",
	}, nil)
	if status != 200 || decodeObject(t, raw)["count"].(json.Number).String() != "4" {
		t.Fatalf("user count after duplicate register = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "find", "model": "User", "id": 4,
	}, nil)
	if status != 200 {
		t.Fatalf("find user after duplicate register = %d %s", status, raw)
	}
	if afterDuplicate, _ := decodeObject(t, raw)["row"].(map[string]any); afterDuplicate["encrypted_password"] != hash {
		t.Fatalf("duplicate register changed user row = %s", raw)
	}
}

func TestAuthPasswordResetMirrorsFixtureUsersRow(t *testing.T) {
	_, server, client := newTestServer(t)
	const email = "reset-sync@example.com"
	const oldPassword = "correct horse battery staple"
	id, sessionCSRF := registerWithClient(t, server, client, email, oldPassword)
	status, raw, _ := sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "find", "model": "User", "id": 4,
	}, nil)
	if status != 200 {
		t.Fatalf("find registered user = %d %s", status, raw)
	}
	before := decodeObject(t, raw)["row"].(map[string]any)
	oldHash, _ := before["encrypted_password"].(string)

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/clock", map[string]any{"at": "2026-01-01T00:10:00Z"}, nil)
	if status != 200 {
		t.Fatalf("clock advance = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/password/forgot",
		map[string]any{"email": email}, map[string]string{"X-CSRF-Token": sessionCSRF})
	if status != 200 {
		t.Fatalf("forgot password = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	if status != 200 {
		t.Fatalf("reset mail = %d %s", status, raw)
	}
	rowsValue, err := decodeJSON(raw)
	if err != nil {
		t.Fatalf("decode mail: %v", err)
	}
	rows, _ := rowsValue.([]any)
	if len(rows) != 1 {
		t.Fatalf("reset mail rows = %s", raw)
	}
	body, _ := rows[0].(map[string]any)["body"].(string)
	match := regexp.MustCompile(`token=([A-Za-z0-9_-]+)`).FindStringSubmatch(body)
	if len(match) != 2 {
		t.Fatalf("reset mail has no token: %q", body)
	}
	const newPassword = "a brand new password 123"
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/password/reset", map[string]any{
		"token": match[1], "password": newPassword, "password_confirmation": newPassword,
	}, map[string]string{"X-CSRF-Token": sessionCSRF})
	if status != 200 {
		t.Fatalf("reset password = %d %s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "find", "model": "User", "id": 4,
	}, nil)
	if status != 200 {
		t.Fatalf("find reset user = %d %s", status, raw)
	}
	after := decodeObject(t, raw)["row"].(map[string]any)
	newHash, _ := after["encrypted_password"].(string)
	if after["id"].(json.Number).String() != id || newHash == "" || newHash == oldHash ||
		after["created_at"] != "2026-01-01T00:00:00Z" || after["updated_at"] != "2026-01-01T00:10:00Z" {
		t.Fatalf("reset users row = %s", raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "update", "model": "User", "id": 4,
		"attributes": map[string]any{"name": "Renamed"},
	}, nil)
	if status != 200 {
		t.Fatalf("rename reset user = %d %s", status, raw)
	}
	if status, _ := loginWithCredentials(t, server, email, oldPassword); status != 401 {
		t.Fatalf("old password login = %d, want 401", status)
	}
	if status, body := loginWithCredentials(t, server, email, newPassword); status != 200 {
		t.Fatalf("new password login = %d %v", status, body)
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

func TestAuthSessionCookieMatchesFixtureContract(t *testing.T) {
	_, server, _ := newTestServer(t)
	request, err := http.NewRequest(http.MethodGet, server.URL+"/auth/login", nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Accept", "text/html")
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatalf("GET /auth/login: %v", err)
	}
	defer response.Body.Close()
	if response.StatusCode != 200 {
		t.Fatalf("GET /auth/login = %d", response.StatusCode)
	}
	var session *http.Cookie
	for _, cookie := range response.Cookies() {
		if cookie.Name == "conformance_session" {
			session = cookie
			break
		}
	}
	if session == nil {
		t.Fatalf("missing conformance_session cookie: %v", response.Header.Values("Set-Cookie"))
	}
	if session.Value == "" || session.MaxAge != 3600 || !session.HttpOnly || session.SameSite != http.SameSiteLaxMode {
		t.Fatalf("session cookie = %+v", session)
	}
}

func TestMailAdapterAndAuthDelivery(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != "[]" {
		t.Fatalf("initial mail = %d %s", status, raw)
	}

	csrf := loginCSRF(t, client, server)
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/password/forgot",
		map[string]any{"email": "ada@example.com"}, map[string]string{"X-CSRF-Token": csrf})
	if status != 200 {
		t.Fatalf("forgot password = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	if status != 200 {
		t.Fatalf("mail after forgot = %d %s", status, raw)
	}
	rowsValue, err := decodeJSON(raw)
	if err != nil {
		t.Fatalf("decode mail: %v", err)
	}
	rows, ok := rowsValue.([]any)
	if !ok || len(rows) != 1 {
		t.Fatalf("mail after forgot = %s", raw)
	}
	row, ok := rows[0].(map[string]any)
	if !ok {
		t.Fatalf("mail row = %v", rows[0])
	}
	if row["id"].(json.Number).String() != "1" || row["from_address"] != "noreply@example.com" ||
		row["to_address"] != "ada@example.com" || row["subject"] != "Reset your password" ||
		row["created_at"] != "2026-01-01T00:00:00Z" {
		t.Fatalf("reset mail row = %s", raw)
	}
	body, _ := row["body"].(string)
	if expected := "Use this link to choose a new password for conformance-fixture: " + server.URL + "/auth/password/reset?token="; !strings.Contains(body, expected) {
		t.Fatalf("reset mail body = %q, want prefix %q", body, expected)
	}
	match := regexp.MustCompile(`token=([A-Za-z0-9_-]+)`).FindStringSubmatch(body)
	if len(match) != 2 {
		t.Fatalf("reset mail body has no token: %q", body)
	}
	newPassword := "a brand new password 123"
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/auth/password/reset", map[string]any{
		"token": match[1], "password": newPassword, "password_confirmation": newPassword,
	}, map[string]string{"X-CSRF-Token": csrf})
	if status != 200 || decodeObject(t, raw)["reset"] != true {
		t.Fatalf("reset password = %d %s", status, raw)
	}
	if status, _ := loginWithCredentials(t, server, "ada@example.com", "correct horse battery staple"); status != 401 {
		t.Fatalf("old password login = %d, want 401", status)
	}
	if status, body := loginWithCredentials(t, server, "ada@example.com", newPassword); status != 200 {
		t.Fatalf("new password login = %d %v", status, body)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	if status != 200 {
		t.Fatalf("mail after reset = %d %s", status, raw)
	}
	rowsValue, err = decodeJSON(raw)
	if err != nil {
		t.Fatalf("decode mail: %v", err)
	}
	rows, _ = rowsValue.([]any)
	if len(rows) != 2 {
		t.Fatalf("mail after reset = %s", raw)
	}
	security, _ := rows[1].(map[string]any)
	if security["id"].(json.Number).String() != "2" || security["from_address"] != "noreply@example.com" ||
		security["to_address"] != "ada@example.com" || security["subject"] != "Your password was reset" ||
		security["body"] != "The password for your conformance-fixture account was reset. Every other session, API token and one-time link was revoked. If you did not do this, contact the application owner." ||
		security["created_at"] != "2026-01-01T00:00:00Z" {
		t.Fatalf("security mail row = %s", raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/clock",
		map[string]any{"at": "2026-02-01T09:30:00Z"}, nil)
	if status != 200 {
		t.Fatalf("clock = %d %s", status, raw)
	}
	magicJar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatal(err)
	}
	magicClient := &http.Client{Jar: magicJar, CheckRedirect: func(*http.Request, []*http.Request) error {
		return http.ErrUseLastResponse
	}}
	csrf = loginCSRF(t, magicClient, server)
	status, raw, _ = sendRequest(t, magicClient, http.MethodPost, server.URL+"/auth/magic",
		map[string]any{"email": "ada@example.com"}, map[string]string{"X-CSRF-Token": csrf})
	if status != 200 {
		t.Fatalf("magic request = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	if status != 200 {
		t.Fatalf("mail after magic = %d %s", status, raw)
	}
	rowsValue, err = decodeJSON(raw)
	if err != nil {
		t.Fatalf("decode mail: %v", err)
	}
	rows, _ = rowsValue.([]any)
	if len(rows) != 3 {
		t.Fatalf("mail after magic = %s", raw)
	}
	third, _ := rows[2].(map[string]any)
	if third["id"].(json.Number).String() != "3" || third["subject"] != "Sign in to your account" ||
		third["created_at"] != "2026-02-01T09:30:00Z" {
		t.Fatalf("magic mail row = %s", raw)
	}
	magicBody, _ := third["body"].(string)
	if expected := "conformance-fixture: " + server.URL + "/auth/magic?token="; !strings.Contains(magicBody, expected) {
		t.Fatalf("magic mail body = %q, want prefix %q", magicBody, expected)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/mail/clear", nil, nil)
	if status != 200 || decodeObject(t, raw)["cleared"].(json.Number).String() != "3" {
		t.Fatalf("clear mail = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != "[]" {
		t.Fatalf("mail after clear = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, magicClient, http.MethodPost, server.URL+"/auth/magic",
		map[string]any{"email": "ada@example.com"}, map[string]string{"X-CSRF-Token": csrf})
	if status != 200 {
		t.Fatalf("magic request after clear = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	rowsValue, _ = decodeJSON(raw)
	rows, _ = rowsValue.([]any)
	if len(rows) != 1 || rows[0].(map[string]any)["id"].(json.Number).String() != "4" {
		t.Fatalf("mail id after clear = %s", raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/mail/clear", nil, nil)
	if status != 200 || decodeObject(t, raw)["cleared"].(json.Number).String() != "1" {
		t.Fatalf("second clear mail = %d %s", status, raw)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/given", map[string]any{
		"records": map[string]any{"mails": []any{map[string]any{
			"id": 5, "from_address": "seed@example.com", "to_address": "user@example.com",
			"subject": "Given", "body": "Given body",
		}}},
	}, nil)
	if status != 200 {
		t.Fatalf("given mail = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "save", "model": "Mail",
		"attributes": map[string]any{
			"from_address": "model@example.com", "to_address": "user@example.com",
			"subject": "Model", "body": "Model body",
		},
	}, nil)
	if status != 200 {
		t.Fatalf("save mail = %d %s", status, raw)
	}
	modelRow, _ := decodeObject(t, raw)["row"].(map[string]any)
	if modelRow == nil || modelRow["id"].(json.Number).String() != "6" || modelRow["created_at"] != "2026-02-01T09:30:00Z" {
		t.Fatalf("saved mail row = %s", raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	rowsValue, _ = decodeJSON(raw)
	rows, _ = rowsValue.([]any)
	if len(rows) != 2 || rows[0].(map[string]any)["id"].(json.Number).String() != "5" || rows[1].(map[string]any)["id"].(json.Number).String() != "6" {
		t.Fatalf("mail ordered rows = %s", raw)
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d", status)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/mail", nil, nil)
	if status != 200 || strings.TrimSpace(string(raw)) != "[]" {
		t.Fatalf("mail after reset = %d %s", status, raw)
	}
}

func TestJobsAdapter(t *testing.T) {
	_, server, client := newTestServer(t)
	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/jobs", nil, nil)
	if status != 200 {
		t.Fatalf("initial jobs = %d %s", status, raw)
	}
	assertJSONEqual(t, decodeObject(t, raw), `{"enqueued":[],"performed":[]}`)
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/jobs/run", nil, nil)
	if status != 200 || decodeObject(t, raw)["performed"].(json.Number).String() != "0" {
		t.Fatalf("empty jobs run = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/clock",
		map[string]any{"at": "2026-02-01T09:30:00Z"}, nil)
	if status != 200 {
		t.Fatalf("clock = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/given", map[string]any{
		"records": map[string]any{"jobs": []any{
			map[string]any{"id": 1, "kind": "SendDigest"},
			map[string]any{"id": 2, "queue": "mail", "kind": "SendMail", "payload": `{"n":2}`, "status": "performed", "attempts": 2},
			map[string]any{"id": 3, "kind": "Failed", "status": "failed", "attempts": 1},
		}},
	}, nil)
	if status != 200 {
		t.Fatalf("given jobs = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/jobs", nil, nil)
	if status != 200 {
		t.Fatalf("jobs after given = %d %s", status, raw)
	}
	assertJSONEqual(t, decodeObject(t, raw), `{
		"enqueued": [
			{"id":1,"queue":"default","kind":"SendDigest","payload":"{}","status":"queued","attempts":0,
			 "created_at":"2026-02-01T09:30:00Z","updated_at":"2026-02-01T09:30:00Z"}
		],
		"performed": [
			{"id":2,"queue":"mail","kind":"SendMail","payload":"{\"n\":2}","status":"performed","attempts":2,
			 "created_at":"2026-02-01T09:30:00Z","updated_at":"2026-02-01T09:30:00Z"}
		]
	}`)

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/clock",
		map[string]any{"at": "2026-02-02T00:00:00Z"}, nil)
	if status != 200 {
		t.Fatalf("clock = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/jobs/run", nil, nil)
	if status != 200 || decodeObject(t, raw)["performed"].(json.Number).String() != "1" {
		t.Fatalf("jobs run = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/jobs", nil, nil)
	if status != 200 {
		t.Fatalf("jobs after run = %d %s", status, raw)
	}
	assertJSONEqual(t, decodeObject(t, raw), `{
		"enqueued": [],
		"performed": [
			{"id":1,"queue":"default","kind":"SendDigest","payload":"{}","status":"performed","attempts":1,
			 "created_at":"2026-02-01T09:30:00Z","updated_at":"2026-02-02T00:00:00Z"},
			{"id":2,"queue":"mail","kind":"SendMail","payload":"{\"n\":2}","status":"performed","attempts":2,
			 "created_at":"2026-02-01T09:30:00Z","updated_at":"2026-02-01T09:30:00Z"}
		]
	}`)
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/jobs/run", nil, nil)
	if status != 200 || decodeObject(t, raw)["performed"].(json.Number).String() != "0" {
		t.Fatalf("second jobs run = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/model", map[string]any{
		"kind": "model", "op": "find", "model": "Job", "id": 1,
	}, nil)
	if status != 200 {
		t.Fatalf("find job = %d %s", status, raw)
	}
	jobRow, _ := decodeObject(t, raw)["row"].(map[string]any)
	if jobRow["status"] != "performed" || jobRow["attempts"].(json.Number).String() != "1" || jobRow["updated_at"] != "2026-02-02T00:00:00Z" {
		t.Fatalf("job row = %s", raw)
	}
	status, _, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d", status)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/jobs", nil, nil)
	if status != 200 {
		t.Fatalf("jobs after reset = %d %s", status, raw)
	}
	assertJSONEqual(t, decodeObject(t, raw), `{"enqueued":[],"performed":[]}`)
}

func numberOf(t *testing.T, value any) float64 {
	t.Helper()
	number, ok := value.(json.Number)
	if !ok {
		t.Fatalf("expected JSON number, got %T (%v)", value, value)
	}
	parsed, err := number.Float64()
	if err != nil {
		t.Fatalf("number %q: %v", number, err)
	}
	return parsed
}

func traceEntries(t *testing.T, client *http.Client, server *httptest.Server) []any {
	t.Helper()
	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/__conformance/trace", nil, nil)
	if status != 200 {
		t.Fatalf("GET trace = %d %s", status, raw)
	}
	decoded, err := decodeJSON(raw)
	if err != nil {
		t.Fatalf("decode trace: %v", err)
	}
	entries, ok := decoded.([]any)
	if !ok {
		t.Fatalf("trace response is not an array: %s", raw)
	}
	return entries
}

func assertTraceEvent(t *testing.T, value any, id int, parent *int, phase, name string, expectedData map[string]any) {
	t.Helper()
	event, ok := value.(map[string]any)
	if !ok || len(event) != 7 {
		t.Fatalf("trace event %d = %v", id, value)
	}
	for _, key := range []string{"id", "parent", "phase", "name", "start_ms", "duration_ms", "data"} {
		if _, present := event[key]; !present {
			t.Fatalf("trace event %d is missing %s: %v", id, key, event)
		}
	}
	if got, ok := event["id"].(json.Number); !ok || got.String() != strconv.Itoa(id) {
		t.Fatalf("trace event id = %v, want %d", event["id"], id)
	}
	if parent == nil {
		if event["parent"] != nil {
			t.Fatalf("trace event %d parent = %v, want null", id, event["parent"])
		}
	} else if numberOf(t, event["parent"]) != float64(*parent) {
		t.Fatalf("trace event %d parent = %v, want %d", id, event["parent"], *parent)
	}
	if event["phase"] != phase || event["name"] != name {
		t.Fatalf("trace event %d = %v %v, want %s %s", id, event["phase"], event["name"], phase, name)
	}
	if numberOf(t, event["start_ms"]) != 0 || numberOf(t, event["duration_ms"]) != 0 {
		t.Fatalf("trace event %d timing = %v / %v", id, event["start_ms"], event["duration_ms"])
	}
	if expectedData != nil && !reflect.DeepEqual(event["data"], expectedData) {
		t.Fatalf("trace event %d data = %v, want %v", id, event["data"], expectedData)
	}
}

func assertTraceDocument(t *testing.T, value any, requestID, method, path string, route any, status int, controller, query string) {
	t.Helper()
	document, ok := value.(map[string]any)
	if !ok || len(document) != 9 {
		t.Fatalf("trace document = %v", value)
	}
	for _, key := range []string{"schema", "request_id", "method", "path", "route", "status", "started_at", "total_ms", "events"} {
		if _, present := document[key]; !present {
			t.Fatalf("trace document is missing %s: %v", key, document)
		}
	}
	if numberOf(t, document["schema"]) != 1 || document["request_id"] != requestID || document["method"] != method || document["path"] != path {
		t.Fatalf("trace document fields = %v", document)
	}
	if route == nil {
		if document["route"] != nil {
			t.Fatalf("trace route = %v, want null", document["route"])
		}
	} else if document["route"] != route {
		t.Fatalf("trace route = %v, want %v", document["route"], route)
	}
	if numberOf(t, document["status"]) != float64(status) || document["started_at"] != "2026-01-01T00:00:00.000Z" {
		t.Fatalf("trace status/started_at = %v / %v", document["status"], document["started_at"])
	}
	if numberOf(t, document["total_ms"]) <= 0 {
		t.Fatalf("trace total_ms = %v, want positive", document["total_ms"])
	}
	events, ok := document["events"].([]any)
	if !ok || len(events) != 5 {
		t.Fatalf("trace events = %v, want 5", document["events"])
	}
	pattern := path
	if route != nil {
		pattern = route.(string)
	}
	assertTraceEvent(t, events[0], 1, nil, "route", "match", map[string]any{"route": pattern})
	assertTraceEvent(t, events[1], 2, nil, "controller", controller, map[string]any{})
	parentTwo := 2
	assertTraceEvent(t, events[2], 3, &parentTwo, "query", query, map[string]any{})
	assertTraceEvent(t, events[3], 4, &parentTwo, "render", "json", map[string]any{"format": "json"})
	assertTraceEvent(t, events[4], 5, nil, "response", "send", nil)
	responseEvent, _ := events[4].(map[string]any)
	data, ok := responseEvent["data"].(map[string]any)
	if !ok || len(data) != 1 || numberOf(t, data["bytes"]) <= 0 {
		t.Fatalf("trace response data = %v", responseEvent["data"])
	}
}

func TestTraceBufferAndMiddleware(t *testing.T) {
	_, server, client := newTestServer(t)
	if entries := traceEntries(t, client, server); len(entries) != 0 {
		t.Fatalf("initial trace = %v", entries)
	}

	status, raw, _ := sendRequest(t, client, http.MethodGet, server.URL+"/posts", nil, map[string]string{"X-Request-Id": "trace-req-1"})
	if status != 200 {
		t.Fatalf("GET /posts = %d %s", status, raw)
	}
	entries := traceEntries(t, client, server)
	if len(entries) != 1 {
		t.Fatalf("trace after GET /posts = %v", entries)
	}
	assertTraceDocument(t, entries[0], "trace-req-1", "GET", "/posts", "/posts", 200, "PostsController#index", "select posts")

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/trace/clear", nil, nil)
	if status != 200 || decodeObject(t, raw)["cleared"].(json.Number).String() != "1" {
		t.Fatalf("clear trace = %d %s", status, raw)
	}
	if entries := traceEntries(t, client, server); len(entries) != 0 {
		t.Fatalf("trace after clear = %v", entries)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/posts", map[string]any{"title": "", "user_id": 999},
		map[string]string{"X-Request-Id": "trace-fail-1"})
	if status != 422 {
		t.Fatalf("invalid POST /posts = %d %s", status, raw)
	}
	entries = traceEntries(t, client, server)
	if len(entries) != 1 {
		t.Fatalf("trace after failed request = %v", entries)
	}
	assertTraceDocument(t, entries[0], "trace-fail-1", "POST", "/posts", "/posts", 422, "PostsController#create", "insert posts")

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/trace/clear", nil, nil)
	if status != 200 || decodeObject(t, raw)["cleared"].(json.Number).String() != "1" {
		t.Fatalf("clear failed trace = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/missing", nil, map[string]string{"X-Request-Id": "trace-missing-1"})
	if status != 404 {
		t.Fatalf("GET /missing = %d %s", status, raw)
	}
	entries = traceEntries(t, client, server)
	if len(entries) != 1 {
		t.Fatalf("trace after missing route = %v", entries)
	}
	assertTraceDocument(t, entries[0], "trace-missing-1", "GET", "/missing", nil, 404, "Router#dispatch", "select")

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/trace/clear", nil, nil)
	if status != 200 || decodeObject(t, raw)["cleared"].(json.Number).String() != "1" {
		t.Fatalf("clear missing trace = %d %s", status, raw)
	}
	for _, target := range []string{"/__conformance/ready", "/__conformance/mail", "/__conformance/jobs"} {
		status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+target, nil, nil)
		if status != 200 {
			t.Fatalf("GET %s = %d %s", target, status, raw)
		}
	}
	if entries := traceEntries(t, client, server); len(entries) != 0 {
		t.Fatalf("conformance routes were traced: %v", entries)
	}

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("reset = %d %s", status, raw)
	}
	for index := 1; index <= 51; index++ {
		status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/posts", nil,
			map[string]string{"X-Request-Id": "ring-" + strconv.Itoa(index)})
		if status != 200 {
			t.Fatalf("ring GET /posts %d = %d %s", index, status, raw)
		}
	}
	entries = traceEntries(t, client, server)
	if len(entries) != 50 {
		t.Fatalf("trace ring length = %d, want 50", len(entries))
	}
	if entries[0].(map[string]any)["request_id"] != "ring-2" || entries[49].(map[string]any)["request_id"] != "ring-51" {
		t.Fatalf("trace ring bounds = %v .. %v", entries[0], entries[49])
	}
	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/trace/clear", nil, nil)
	if status != 200 || decodeObject(t, raw)["cleared"].(json.Number).String() != "50" {
		t.Fatalf("clear ring = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/posts", nil, nil)
	if status != 200 {
		t.Fatalf("GET /posts after clear = %d %s", status, raw)
	}
	entries = traceEntries(t, client, server)
	if len(entries) != 1 {
		t.Fatalf("trace after clear sequence = %v", entries)
	}
	assertTraceDocument(t, entries[0], "req-52", "GET", "/posts", "/posts", 200, "PostsController#index", "select posts")

	status, raw, _ = sendRequest(t, client, http.MethodPost, server.URL+"/__conformance/reset", map[string]any{}, nil)
	if status != 200 {
		t.Fatalf("second reset = %d %s", status, raw)
	}
	status, raw, _ = sendRequest(t, client, http.MethodGet, server.URL+"/posts", nil, nil)
	if status != 200 {
		t.Fatalf("GET /posts after reset = %d %s", status, raw)
	}
	entries = traceEntries(t, client, server)
	if len(entries) != 1 {
		t.Fatalf("trace after reset sequence = %v", entries)
	}
	assertTraceDocument(t, entries[0], "req-1", "GET", "/posts", "/posts", 200, "PostsController#index", "select posts")
}

func TestTraceMappingsMatchFixtureContract(t *testing.T) {
	mappings := []struct {
		method, path string
		route        string
		controller   string
		query        string
	}{
		{"POST", "/posts", "/posts", "PostsController#create", "insert posts"},
		{"GET", "/posts/10", "/posts/:id", "PostsController#show", "select posts"},
		{"PATCH", "/posts/10", "/posts/:id", "PostsController#update", "update posts"},
		{"DELETE", "/posts/10", "/posts/:id", "PostsController#destroy", "delete posts"},
		{"POST", "/files", "/files", "FilesController#create", "insert files"},
		{"GET", "/files/abc", "/files/:id", "FilesController#show", "select files"},
		{"POST", "/webhooks/test", "/webhooks/test", "WebhooksController#create", "select"},
		{"POST", "/jobs/run", "/jobs/run", "JobsController#run", "update jobs"},
		{"GET", "/audit", "/audit", "AuditController#index", "select audit_events"},
		{"POST", "/audit", "/audit", "AuditController#record", "insert audit_events"},
		{"POST", "/audit/5/restore", "/audit/:id/restore", "AuditController#restore", "select audit_events"},
		{"POST", "/audit/5/replay", "/audit/:id/replay", "AuditController#replay", "select audit_events"},
		{"GET", "/flags", "/flags", "FlagsController#index", "select flags"},
		{"PUT", "/flags/checkout", "/flags/:name", "FlagsController#upsert", "upsert flags"},
		{"GET", "/flags/checkout/evaluate", "/flags/:name/evaluate", "FlagsController#evaluate", "select flags"},
		{"GET", "/tenants", "/tenants", "TenancyController#index", "select tenants"},
		{"POST", "/tenants", "/tenants", "TenancyController#create", "insert tenants"},
		{"GET", "/tenants/acme", "/tenants/:id", "TenancyController#show", "select tenants"},
		{"DELETE", "/tenants/acme", "/tenants/:id", "TenancyController#destroy", "delete tenants"},
		{"GET", "/tenancy/items", "/tenancy/items", "TenancyItemsController#index", "select tenant_items"},
		{"GET", "/tenancy/items/greeting", "/tenancy/items/:key", "TenancyItemsController#show", "select tenant_items"},
		{"PUT", "/tenancy/items/greeting", "/tenancy/items/:key", "TenancyItemsController#upsert", "upsert tenant_items"},
		{"GET", "/t/acme/tenancy/items", "/t/:tenant/tenancy/items", "TenancyItemsController#index", "select tenant_items"},
		{"GET", "/t/acme/tenancy/items/greeting", "/t/:tenant/tenancy/items/:key", "TenancyItemsController#show", "select tenant_items"},
		{"PUT", "/t/acme/tenancy/items/greeting", "/t/:tenant/tenancy/items/:key", "TenancyItemsController#upsert", "upsert tenant_items"},
		{"GET", "/auth", "/auth/*", "AuthController#dispatch", "select"},
		{"GET", "/auth/login", "/auth/*", "AuthController#dispatch", "select"},
		{"GET", "/missing", "", "Router#dispatch", "select"},
	}
	for _, item := range mappings {
		gotRoute := traceRoute(item.path)
		if item.route == "" {
			if gotRoute != nil {
				t.Fatalf("traceRoute(%s) = %q, want nil", item.path, *gotRoute)
			}
		} else if gotRoute == nil || *gotRoute != item.route {
			t.Fatalf("traceRoute(%s) = %v, want %q", item.path, gotRoute, item.route)
		}
		if got := traceController(item.method, item.path); got != item.controller {
			t.Fatalf("traceController(%s %s) = %q, want %q", item.method, item.path, got, item.controller)
		}
		if got := traceQuery(item.method, item.path); got != item.query {
			t.Fatalf("traceQuery(%s %s) = %q, want %q", item.method, item.path, got, item.query)
		}
	}
}

func TestTraceDocumentValidation(t *testing.T) {
	valid := &traceDocument{Schema: 1, TotalMS: 1, Events: []traceEvent{
		{ID: 1, Phase: "route", Name: "match", Data: map[string]any{}},
		{ID: 2, Phase: "controller", Name: "PostsController#index", Data: map[string]any{}},
	}}
	if err := valid.validate(); err != nil {
		t.Fatalf("valid trace rejected: %v", err)
	}
	badSchema := *valid
	badSchema.Schema = 2
	if badSchema.validate() == nil {
		t.Fatal("trace with unknown schema accepted")
	}
	parent := 3
	badParent := *valid
	badParent.Events = []traceEvent{{ID: 1, Parent: &parent, Phase: "query", Name: "select", Data: map[string]any{}}}
	if badParent.validate() == nil {
		t.Fatal("trace with forward parent accepted")
	}
	duplicate := *valid
	duplicate.Events = []traceEvent{
		{ID: 1, Phase: "route", Name: "match", Data: map[string]any{}},
		{ID: 1, Phase: "controller", Name: "PostsController#index", Data: map[string]any{}},
	}
	if duplicate.validate() == nil {
		t.Fatal("trace with duplicate event ids accepted")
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
	entries := traceEntries(t, client, server)
	if len(entries) != 2 {
		t.Fatalf("tenancy traces = %v", entries)
	}
	assertTraceDocument(t, entries[0], "req-1", "GET", "/tenants", "/tenants", 200, "TenancyController#index", "select tenants")
	assertTraceDocument(t, entries[1], "req-2", "GET", "/tenancy/items", "/tenancy/items", 404, "TenancyItemsController#index", "select tenant_items")
}

type traceTestWriter struct {
	header http.Header
	status int
	body   bytes.Buffer
}

func (w *traceTestWriter) Header() http.Header            { return w.header }
func (w *traceTestWriter) WriteHeader(status int)         { w.status = status }
func (w *traceTestWriter) Write(data []byte) (int, error) { return w.body.Write(data) }

func TestTraceResponseWriterCountsBytesAndUnwraps(t *testing.T) {
	base := &traceTestWriter{header: http.Header{}}
	writer := &traceResponseWriter{writer: base}
	if writer.Unwrap() != base {
		t.Fatal("Unwrap did not return the underlying writer")
	}
	if count, err := writer.Write([]byte("hello")); err != nil || count != 5 {
		t.Fatalf("Write = %d, %v", count, err)
	}
	if writer.bytes != 5 || writer.status != http.StatusOK {
		t.Fatalf("implicit status/bytes = %d/%d, want 200/5", writer.status, writer.bytes)
	}
	writer.WriteHeader(http.StatusNoContent)
	if writer.status != http.StatusOK {
		t.Fatalf("late WriteHeader changed status to %d", writer.status)
	}
	explicit := &traceResponseWriter{writer: &traceTestWriter{header: http.Header{}}}
	explicit.WriteHeader(http.StatusCreated)
	explicit.WriteHeader(http.StatusInternalServerError)
	_, _ = explicit.Write([]byte("x"))
	if explicit.status != http.StatusCreated || explicit.bytes != 1 {
		t.Fatalf("explicit status/bytes = %d/%d, want 201/1", explicit.status, explicit.bytes)
	}
}
