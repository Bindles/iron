package trace

import (
	"encoding/json"
	"strings"
	"testing"
)

func sampleTrace() Trace {
	document := New("req-1", "POST", "/posts", "2026-01-01T00:00:00.000Z").WithRoute("/posts")
	document.Push(NewEvent(PhaseRoute, "match", 0, 0).WithData("route", "/posts"))
	controller := document.Push(NewEvent(PhaseController, "PostsController#create", 0, 0))
	document.Push(NewEvent(PhaseQuery, "insert posts", 0, 0).WithParent(controller))
	document.Push(NewEvent(PhaseRender, "json", 0, 0).WithParent(controller).WithData("format", "json"))
	document.Push(NewEvent(PhaseResponse, "send", 0, 0).WithData("bytes", 12))
	document.Finish(201, 0.5)
	return document
}

func TestTraceRoundTripAndOrder(t *testing.T) {
	document := sampleTrace()
	if err := document.Validate(); err != nil {
		t.Fatalf("valid trace rejected: %v", err)
	}
	encoded, err := document.Marshal()
	if err != nil {
		t.Fatal(err)
	}
	decoded, err := Parse(encoded)
	if err != nil {
		t.Fatalf("parse round trip: %v", err)
	}
	if decoded.Schema != SchemaVersion || decoded.RequestID != "req-1" || decoded.Route == nil || *decoded.Route != "/posts" {
		t.Fatalf("header = %+v", decoded)
	}
	if len(decoded.Events) != 5 {
		t.Fatalf("events = %d, want 5", len(decoded.Events))
	}
	wantNames := []string{"match", "PostsController#create", "insert posts", "json", "send"}
	for index, want := range wantNames {
		if decoded.Events[index].Name != want {
			t.Fatalf("event %d name = %q, want %q", index, decoded.Events[index].Name, want)
		}
	}
	if decoded.Events[1].Parent != nil || decoded.Events[2].Parent == nil || *decoded.Events[2].Parent != 2 {
		t.Fatalf("parents = %+v", decoded.Events)
	}
}

func TestTraceJSONKeepsNullRouteParentAndEmptyData(t *testing.T) {
	document := New("req-2", "GET", "/nope", "2026-01-01T00:00:00.000Z")
	document.Push(NewEvent(PhaseRoute, "match", 0, 0))
	document.Finish(404, 0.001)
	encoded, err := document.Marshal()
	if err != nil {
		t.Fatal(err)
	}
	text := string(encoded)
	if !strings.Contains(text, `"route":null`) || !strings.Contains(text, `"parent":null`) || !strings.Contains(text, `"data":{}`) {
		t.Fatalf("encoded trace = %s", text)
	}
	var object map[string]any
	if err := json.Unmarshal(encoded, &object); err != nil {
		t.Fatal(err)
	}
	if _, ok := object["route"]; !ok {
		t.Fatalf("route key missing: %v", object)
	}
}

func TestTraceValidationRejectsBadDocuments(t *testing.T) {
	cases := []struct {
		name  string
		build func() Trace
	}{
		{
			name: "unsupported schema",
			build: func() Trace {
				document := sampleTrace()
				document.Schema = 2
				return document
			},
		},
		{
			name: "duplicate id",
			build: func() Trace {
				document := sampleTrace()
				document.Events[1].ID = 1
				return document
			},
		},
		{
			name: "parent later",
			build: func() Trace {
				document := sampleTrace()
				parent := uint32(5)
				document.Events[0].Parent = &parent
				return document
			},
		},
		{
			name: "out of order",
			build: func() Trace {
				document := sampleTrace()
				document.Events[2].StartMS = 0.1
				document.Events[3].StartMS = 0.05
				return document
			},
		},
		{
			name: "negative duration",
			build: func() Trace {
				document := sampleTrace()
				document.Events[0].DurationMS = -1
				return document
			},
		},
		{
			name: "exceeds total",
			build: func() Trace {
				document := sampleTrace()
				document.Events[4].DurationMS = 2
				return document
			},
		},
		{
			name: "unknown phase",
			build: func() Trace {
				document := sampleTrace()
				document.Events[0].Phase = "bogus"
				return document
			},
		},
	}
	for _, test := range cases {
		t.Run(test.name, func(t *testing.T) {
			if err := test.build().Validate(); err == nil {
				t.Fatal("invalid trace passed validation")
			}
		})
	}
}
