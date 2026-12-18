// Package conformance runs the shared auth vectors in conformance/vectors.json
// against the in-repo Go port.
//
// The vectors are the contract the canonical Rust and Go ports agree on, not a
// copy of one port's tests. This in-repo v0.1 copy predates API tokens, so it
// skips the token-lifecycle case that the canonical ports run.
package conformance

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"strings"
	"testing"

	"github.com/Bindles/iron/go/auth"
)

type suite struct {
	Config struct {
		ThrottleAttempts int `json:"throttle_attempts"`
	} `json:"config"`
	Cases []testCase `json:"cases"`
}

type testCase struct {
	Name   string   `json:"name"`
	Scopes []string `json:"scopes"`
	Steps  []step   `json:"steps"`
}

type step struct {
	Method   string            `json:"method"`
	Path     string            `json:"path"`
	Accept   string            `json:"accept"`
	Form     map[string]string `json:"form"`
	JSON     map[string]any    `json:"json"`
	CSRF     string            `json:"csrf"`
	ClientIP string            `json:"client_ip"`
	Expect   expectation       `json:"expect"`
	Capture  map[string]string `json:"capture"`
}

type expectation struct {
	Status       int               `json:"status"`
	HTMLContains []string          `json:"html_contains"`
	Headers      map[string]string `json:"headers"`
	JSONSubset   any               `json:"json_subset"`
	CaptureCSRF  string            `json:"capture_csrf"`
}

// vectorsPath finds conformance/vectors.json from the package directory, so the
// test does not depend on the shell's working directory.
func vectorsPath(t *testing.T) string {
	t.Helper()
	_, file, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("cannot locate the test source to find the vectors")
	}
	path := filepath.Join(filepath.Dir(file), "..", "..", "conformance", "vectors.json")
	if _, err := os.Stat(path); err != nil {
		t.Fatalf("shared vectors are missing at %s: %v", path, err)
	}
	return path
}

func loadSuite(t *testing.T) suite {
	t.Helper()
	data, err := os.ReadFile(vectorsPath(t))
	if err != nil {
		t.Fatalf("read vectors: %v", err)
	}
	var loaded suite
	if err := json.Unmarshal(data, &loaded); err != nil {
		t.Fatalf("parse vectors: %v", err)
	}
	if len(loaded.Cases) == 0 {
		t.Fatal("the shared suite has no cases")
	}
	return loaded
}

const tokenLifecycleCase = "register-session-token-lifecycle"

func TestSharedVectors(t *testing.T) {
	loaded := loadSuite(t)
	for _, c := range loaded.Cases {
		c := c
		t.Run(c.Name, func(t *testing.T) {
			if c.Name == tokenLifecycleCase {
				t.Skip("in-repo v0.1 predates API tokens; the canonical Rust and Go ports run this case")
			}
			runCase(t, c, loaded.Config.ThrottleAttempts)
		})
	}
}

func runCase(t *testing.T, c testCase, throttleAttempts int) {
	t.Helper()
	var handler http.Handler
	if len(c.Scopes) > 0 {
		configs := make([]auth.Config, 0, len(c.Scopes))
		for _, scope := range c.Scopes {
			scopeCfg := auth.DefaultConfigForScope(scope)
			scopeCfg.AppName = "conformance"
			scopeCfg.BaseURL = "http://example.test"
			if throttleAttempts > 0 {
				scopeCfg.ThrottleAttempts = throttleAttempts
			}
			configs = append(configs, scopeCfg)
		}
		registry, err := auth.NewRegistry(configs...)
		if err != nil {
			t.Fatalf("auth.NewRegistry: %v", err)
		}
		handler = registry.Handler()
	} else {
		cfg := auth.DefaultConfig()
		cfg.AppName = "conformance"
		cfg.BaseURL = "http://example.test"
		if throttleAttempts > 0 {
			cfg.ThrottleAttempts = throttleAttempts
		}
		service, err := auth.New(cfg)
		if err != nil {
			t.Fatalf("auth.New: %v", err)
		}
		handler = mount(service.Handler())
	}
	server := httptest.NewServer(handler)
	defer server.Close()

	jar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatalf("cookie jar: %v", err)
	}
	client := &http.Client{
		Jar: jar,
		CheckRedirect: func(*http.Request, []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}
	vars := map[string]string{}
	for index, s := range c.Steps {
		runStep(t, client, server, c.Name, index, s, vars)
	}
}

// mount serves the auth handler at "/" by prefixing PathPrefix. The vectors
// describe paths from the contract's root, not the host's mount point.
func mount(handler http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !strings.HasPrefix(r.URL.Path, "/auth") {
			copied := r.Clone(r.Context())
			u := *r.URL
			u.Path = "/auth" + r.URL.Path
			copied.URL = &u
			handler.ServeHTTP(w, copied)
			return
		}
		handler.ServeHTTP(w, r)
	})
}

func runStep(t *testing.T, client *http.Client, server *httptest.Server, name string, index int, s step, vars map[string]string) {
	t.Helper()
	where := fmt.Sprintf("%s step %d", name, index+1)

	path, err := render(s.Path, vars)
	if err != nil {
		t.Fatalf("%s: path: %v", where, err)
	}
	var body io.Reader
	contentType := ""
	switch {
	case s.JSON != nil:
		payload, err := json.Marshal(renderJSON(s.JSON, vars))
		if err != nil {
			t.Fatalf("%s: encode JSON body: %v", where, err)
		}
		body = bytes.NewReader(payload)
		contentType = "application/json"
	case s.Form != nil:
		values := url.Values{}
		for key, value := range s.Form {
			rendered, err := render(value, vars)
			if err != nil {
				t.Fatalf("%s: form %s: %v", where, key, err)
			}
			values.Set(key, rendered)
		}
		body = strings.NewReader(values.Encode())
		contentType = "application/x-www-form-urlencoded"
	}

	request, err := http.NewRequest(strings.ToUpper(s.Method), server.URL+path, body)
	if err != nil {
		t.Fatalf("%s: build request: %v", where, err)
	}
	if contentType != "" {
		request.Header.Set("Content-Type", contentType)
	}
	if s.Accept == "json" {
		request.Header.Set("Accept", "application/json")
	}
	if s.CSRF != "" {
		token, err := render(s.CSRF, vars)
		if err != nil {
			t.Fatalf("%s: csrf: %v", where, err)
		}
		request.Header.Set("X-CSRF-Token", token)
	}
	if s.ClientIP != "" {
		ip, err := render(s.ClientIP, vars)
		if err != nil {
			t.Fatalf("%s: client_ip: %v", where, err)
		}
		request.Header.Set("X-Forwarded-For", ip)
	}

	response, err := client.Do(request)
	if err != nil {
		t.Fatalf("%s: request: %v", where, err)
	}
	defer response.Body.Close()
	raw, err := io.ReadAll(response.Body)
	if err != nil {
		t.Fatalf("%s: read body: %v", where, err)
	}
	text := string(raw)

	if response.StatusCode != s.Expect.Status {
		t.Fatalf("%s: status = %d, want %d\nbody: %s", where, response.StatusCode, s.Expect.Status, text)
	}
	for _, needle := range s.Expect.HTMLContains {
		if !strings.Contains(text, needle) {
			t.Fatalf("%s: body does not contain %q\nbody: %s", where, needle, text)
		}
	}
	for header, want := range s.Expect.Headers {
		if got := response.Header.Get(header); got != want {
			t.Fatalf("%s: header %s = %q, want %q", where, header, got, want)
		}
	}

	var document any
	if len(raw) > 0 {
		_ = json.Unmarshal(raw, &document)
	}
	if s.Expect.JSONSubset != nil {
		if document == nil {
			t.Fatalf("%s: expected JSON, got %q", where, text)
		}
		if !jsonSubset(s.Expect.JSONSubset, document) {
			t.Fatalf("%s: JSON subset mismatch\nwant: %v\nbody: %s", where, s.Expect.JSONSubset, text)
		}
	}
	if s.Expect.CaptureCSRF != "" {
		token, ok := csrfFromHTML(text)
		if !ok {
			t.Fatalf("%s: no authenticity_token in body\nbody: %s", where, text)
		}
		vars[s.Expect.CaptureCSRF] = token
	}
	for name, pointer := range s.Capture {
		value, ok := jsonPointerString(document, pointer)
		if !ok {
			t.Fatalf("%s: capture %s: %q is not a string in the JSON body\nbody: %s", where, name, pointer, text)
		}
		vars[name] = value
	}
}

// jsonPointerString resolves a JSON pointer to a string value. The legacy
// vectors only use object members, for example "/csrf_token".
func jsonPointerString(document any, pointer string) (string, bool) {
	if document == nil || !strings.HasPrefix(pointer, "/") {
		return "", false
	}
	current := document
	for _, token := range strings.Split(pointer[1:], "/") {
		token = strings.ReplaceAll(strings.ReplaceAll(token, "~1", "/"), "~0", "~")
		object, ok := current.(map[string]any)
		if !ok {
			return "", false
		}
		next, ok := object[token]
		if !ok {
			return "", false
		}
		current = next
	}
	text, ok := current.(string)
	return text, ok
}

func render(input string, vars map[string]string) (string, error) {
	output := input
	for name, value := range vars {
		output = strings.ReplaceAll(output, "{{"+name+"}}", value)
	}
	if strings.Contains(output, "{{") {
		return "", fmt.Errorf("unresolved template in %q", output)
	}
	return output, nil
}

func renderJSON(value any, vars map[string]string) any {
	switch typed := value.(type) {
	case string:
		rendered, err := render(typed, vars)
		if err != nil {
			return typed
		}
		return rendered
	case map[string]any:
		out := make(map[string]any, len(typed))
		for key, inner := range typed {
			out[key] = renderJSON(inner, vars)
		}
		return out
	case []any:
		out := make([]any, len(typed))
		for index, inner := range typed {
			out[index] = renderJSON(inner, vars)
		}
		return out
	default:
		return value
	}
}

func csrfFromHTML(body string) (string, bool) {
	const marker = `name="authenticity_token" value="`
	_, rest, ok := strings.Cut(body, marker)
	if !ok {
		return "", false
	}
	token, _, ok := strings.Cut(rest, `"`)
	if !ok || token == "" {
		return "", false
	}
	return token, true
}

func jsonSubset(expected, actual any) bool {
	switch wanted := expected.(type) {
	case map[string]any:
		got, ok := actual.(map[string]any)
		if !ok {
			return false
		}
		for key, value := range wanted {
			if !jsonSubset(value, got[key]) {
				return false
			}
		}
		return true
	case []any:
		got, ok := actual.([]any)
		if !ok || len(got) != len(wanted) {
			return false
		}
		for index := range wanted {
			if !jsonSubset(wanted[index], got[index]) {
				return false
			}
		}
		return true
	default:
		return reflect.DeepEqual(expected, actual)
	}
}
