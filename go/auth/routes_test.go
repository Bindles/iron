package auth

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"testing"
)

// routeContract is the shared list in conformance/routes.json. Rust reads the
// same file, so a route cannot drift between the two ports without one runner
// failing.
type routeContract struct {
	Config struct {
		Prefix string `json:"prefix"`
	} `json:"config"`
	Routes []struct {
		Method string `json:"method"`
		Path   string `json:"path"`
		Expect []int  `json:"expect"`
		Note   string `json:"note"`
	} `json:"routes"`
}

func routesPath(t *testing.T) string {
	t.Helper()
	_, file, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("cannot locate the test source to find conformance/routes.json")
	}
	path := filepath.Join(filepath.Dir(file), "..", "..", "conformance", "routes.json")
	if _, err := os.Stat(path); err != nil {
		t.Fatalf("shared route contract is missing at %s: %v", path, err)
	}
	return path
}

// TestAuthRoutes proves that every shared route is mounted and answers a
// defined status. It does not assert field-level behavior; the conformance
// vectors do that.
func TestAuthRoutes(t *testing.T) {
	data, err := os.ReadFile(routesPath(t))
	if err != nil {
		t.Fatalf("read route contract: %v", err)
	}
	var contract routeContract
	if err := json.Unmarshal(data, &contract); err != nil {
		t.Fatalf("parse route contract: %v", err)
	}
	if len(contract.Routes) == 0 {
		t.Fatal("the route contract is empty")
	}
	prefix := contract.Config.Prefix
	if prefix == "" {
		prefix = "/auth"
	}

	a, err := New(DefaultConfig())
	if err != nil {
		t.Fatalf("build auth: %v", err)
	}
	handler := a.Handler()

	checked := 0
	for _, route := range contract.Routes {
		// A route path is relative to the mount prefix. "/" is the bare prefix.
		path := prefix + route.Path
		if route.Path == "/" {
			path = prefix
		}
		request := httptest.NewRequest(route.Method, path, nil)
		recorder := httptest.NewRecorder()
		handler.ServeHTTP(recorder, request)

		status := recorder.Code
		if status == http.StatusNotFound {
			t.Fatalf("%s %s is in the contract but the Go handler does not mount it", route.Method, path)
		}
		if status >= 500 {
			t.Fatalf("%s %s answered %d; a mounted route must not fail the server: %s", route.Method, path, status, route.Note)
		}
		if len(route.Expect) > 0 {
			allowed := false
			for _, want := range route.Expect {
				if status == want {
					allowed = true
					break
				}
			}
			if !allowed {
				t.Fatalf("%s %s answered %d; the contract allows %v", route.Method, path, status, route.Expect)
			}
		}
		checked++
	}

	if checked != 17 {
		t.Fatalf("the shared route contract must have 17 routes, got %d", checked)
	}
	t.Logf("go route contract: %d shared routes checked", checked)
}
