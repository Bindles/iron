package conformance

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func TestStepStateNeedsFollowsThenAndCaptures(t *testing.T) {
	value, err := DecodeJSON([]byte(`{
		"schema": 1,
		"id": "test.state_needs",
		"feature": "runner",
		"level": "core",
		"steps": [
			{
				"when": {"kind": "http", "method": "GET", "path": "/x"},
				"then": {"status": 200, "mail": []}
			},
			{
				"when": {"kind": "http", "method": "GET", "path": "/x"},
				"then": {"status": 200, "jobs": {}, "trace": [], "audit": [], "flags": []}
			},
			{
				"when": {"kind": "http", "method": "GET", "path": "/x"},
				"then": {"status": 200},
				"capture": {
					"a": {"from": "mail.0.subject", "match": "(.+)"},
					"b": {"from": "jobs.performed.0.id", "match": "(.+)"},
					"c": {"from": "trace.0.id", "match": "(.+)"},
					"d": {"from": "audit.0.id", "match": "(.+)"},
					"e": {"from": "flags.0.key", "match": "(.+)"}
				}
			},
			{
				"when": {"kind": "http", "method": "GET", "path": "/x"},
				"then": {"status": 200},
				"capture": {"body": {"from": "body.text", "match": "(.+)"}}
			}
		]
	}`))
	if err != nil {
		t.Fatalf("decode case: %v", err)
	}
	item, err := ParseCase(value)
	if err != nil {
		t.Fatalf("parse case: %v", err)
	}
	wants := []stateMask{
		stateMail,
		stateJobs | stateTrace | stateAudit | stateFlags,
		stateAll,
		0,
	}
	for index, want := range wants {
		if got := stepStateNeeds(item.Steps[index]); got != want {
			t.Errorf("step %d: got %b, want %b", index, got, want)
		}
	}
}

func TestExecuteFetchesOnlyRequestedStateAndExecuteKeepsAll(t *testing.T) {
	paths := []string{}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		paths = append(paths, r.URL.Path)
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/posts":
			_, _ = w.Write([]byte(`{"id":1}`))
		case "/__conformance/jobs":
			_, _ = w.Write([]byte(`{"enqueued":[],"performed":[]}`))
		default:
			_, _ = w.Write([]byte(`[]`))
		}
	}))
	defer server.Close()
	host := newFixtureHost(server.URL, nil, time.Second)
	host.capabilities = map[string]bool{
		"mail": true, "jobs": true, "trace": true, "audit": true, "flags": true,
	}
	when := When{Kind: "http", HTTP: &HTTPWhen{Method: "GET", Path: "/posts"}}

	actual, err := host.execute(when, stateMail|stateAudit)
	if err != nil {
		t.Fatalf("execute: %v", err)
	}
	object, ok := actual.(map[string]any)
	if !ok {
		t.Fatalf("result is %T, want object", actual)
	}
	if got := strings.Join(paths, ","); got != "/posts,/__conformance/mail,/__conformance/audit" {
		t.Fatalf("paths = %q", got)
	}
	for _, key := range []string{"jobs", "trace", "flags"} {
		if _, present := object[key]; present {
			t.Errorf("unneeded state key %q was attached", key)
		}
	}
	for _, key := range []string{"mail", "audit", "cookies"} {
		if _, present := object[key]; !present {
			t.Errorf("needed key %q is missing", key)
		}
	}

	paths = nil
	actual, err = host.Execute(when)
	if err != nil {
		t.Fatalf("Execute: %v", err)
	}
	object, ok = actual.(map[string]any)
	if !ok {
		t.Fatalf("result is %T, want object", actual)
	}
	for _, key := range []string{"mail", "jobs", "trace", "audit", "flags", "cookies"} {
		if _, present := object[key]; !present {
			t.Errorf("full-state key %q is missing", key)
		}
	}
	if len(paths) != 6 || paths[0] != "/posts" {
		t.Fatalf("paths = %v, want /posts plus five state reads", paths)
	}
	for _, want := range []string{
		"/__conformance/mail", "/__conformance/jobs", "/__conformance/trace",
		"/__conformance/audit", "/__conformance/flags",
	} {
		found := false
		for _, path := range paths {
			if path == want {
				found = true
				break
			}
		}
		if !found {
			t.Errorf("missing state path %q in %v", want, paths)
		}
	}
}
