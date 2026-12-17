package fixture

import (
	"fmt"
	"math"
	"net/http"
	"strings"
	"time"
)

const (
	traceSchemaVersion = 1
	traceRingLimit     = 50
	traceClockSlackMS  = 1.0
)

var tracePhases = map[string]bool{
	"route":      true,
	"middleware": true,
	"controller": true,
	"query":      true,
	"render":     true,
	"response":   true,
	"job":        true,
	"mail":       true,
	"cache":      true,
}

// traceDocument is one schema-1 TRACE.md document.
type traceDocument struct {
	Schema    int          `json:"schema"`
	RequestID string       `json:"request_id"`
	Method    string       `json:"method"`
	Path      string       `json:"path"`
	Route     *string      `json:"route"`
	Status    int          `json:"status"`
	StartedAt string       `json:"started_at"`
	TotalMS   float64      `json:"total_ms"`
	Events    []traceEvent `json:"events"`
}

// traceEvent is one event in a schema-1 trace document.
type traceEvent struct {
	ID         int            `json:"id"`
	Parent     *int           `json:"parent"`
	Phase      string         `json:"phase"`
	Name       string         `json:"name"`
	StartMS    float64        `json:"start_ms"`
	DurationMS float64        `json:"duration_ms"`
	Data       map[string]any `json:"data"`
}

func (t *traceDocument) validate() error {
	if t.Schema != traceSchemaVersion {
		return fmt.Errorf("unsupported trace schema %d", t.Schema)
	}
	if math.IsNaN(t.TotalMS) || math.IsInf(t.TotalMS, 0) || t.TotalMS < 0 {
		return fmt.Errorf("invalid trace total_ms")
	}
	seen := make(map[int][2]float64, len(t.Events))
	previousStart := 0.0
	previousID := 0
	hasPrevious := false
	for _, event := range t.Events {
		if !tracePhases[event.Phase] {
			return fmt.Errorf("unknown trace phase `%s`", event.Phase)
		}
		if math.IsNaN(event.StartMS) || math.IsInf(event.StartMS, 0) ||
			math.IsNaN(event.DurationMS) || math.IsInf(event.DurationMS, 0) ||
			event.StartMS < 0 || event.DurationMS < 0 {
			return fmt.Errorf("invalid trace event time for event %d", event.ID)
		}
		if _, duplicate := seen[event.ID]; duplicate {
			return fmt.Errorf("duplicate trace event id %d", event.ID)
		}
		if event.Parent != nil {
			if _, present := seen[*event.Parent]; !present {
				return fmt.Errorf("trace event %d parent %d is not earlier", event.ID, *event.Parent)
			}
		}
		if hasPrevious && (event.StartMS < previousStart || (event.StartMS == previousStart && event.ID <= previousID)) {
			return fmt.Errorf("trace event %d is out of order", event.ID)
		}
		end := event.StartMS + event.DurationMS
		if event.Parent != nil {
			bounds := seen[*event.Parent]
			if event.StartMS+traceClockSlackMS < bounds[0] || end > bounds[1]+traceClockSlackMS {
				return fmt.Errorf("trace event %d exceeds parent %d", event.ID, *event.Parent)
			}
		}
		if end > t.TotalMS+traceClockSlackMS {
			return fmt.Errorf("trace event %d exceeds total_ms", event.ID)
		}
		seen[event.ID] = [2]float64{event.StartMS, end}
		previousStart, previousID, hasPrevious = event.StartMS, event.ID, true
	}
	return nil
}

type traceResponseWriter struct {
	writer http.ResponseWriter
	status int
	bytes  int
}

func (w *traceResponseWriter) Header() http.Header {
	return w.writer.Header()
}

func (w *traceResponseWriter) WriteHeader(status int) {
	if w.status == 0 {
		w.status = status
		w.writer.WriteHeader(status)
	}
}

func (w *traceResponseWriter) Write(data []byte) (int, error) {
	if w.status == 0 {
		w.status = http.StatusOK
	}
	written, err := w.writer.Write(data)
	w.bytes += written
	return written, err
}

func (w *traceResponseWriter) Unwrap() http.ResponseWriter {
	return w.writer
}

func traceMiddleware(next http.Handler, fixture *Fixture) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		path := r.URL.EscapedPath()
		if strings.HasPrefix(path, "/__conformance") {
			next.ServeHTTP(w, r)
			return
		}
		method := r.Method
		var requestID *string
		if values := r.Header.Values("X-Request-Id"); len(values) > 0 {
			id := values[0]
			requestID = &id
		}
		started := time.Now()
		response := &traceResponseWriter{writer: w}
		next.ServeHTTP(response, r)
		status := response.status
		if status == 0 {
			status = http.StatusOK
		}
		fixture.recordTrace(method, path, requestID, status, time.Since(started), response.bytes)
	})
}

func traceRoute(path string) *string {
	set := func(route string) *string { return &route }
	switch {
	case path == "/posts":
		return set("/posts")
	case strings.HasPrefix(path, "/posts/"):
		return set("/posts/:id")
	case path == "/files":
		return set("/files")
	case strings.HasPrefix(path, "/files/"):
		return set("/files/:id")
	case path == "/webhooks/test":
		return set("/webhooks/test")
	case path == "/jobs/run":
		return set("/jobs/run")
	case path == "/audit":
		return set("/audit")
	case strings.HasPrefix(path, "/audit/") && strings.HasSuffix(path, "/restore"):
		return set("/audit/:id/restore")
	case strings.HasPrefix(path, "/audit/") && strings.HasSuffix(path, "/replay"):
		return set("/audit/:id/replay")
	case path == "/flags":
		return set("/flags")
	case strings.HasPrefix(path, "/flags/") && strings.HasSuffix(path, "/evaluate"):
		return set("/flags/:name/evaluate")
	case strings.HasPrefix(path, "/flags/"):
		return set("/flags/:name")
	case path == "/tenants":
		return set("/tenants")
	case strings.HasPrefix(path, "/tenants/"):
		return set("/tenants/:id")
	case path == "/tenancy/items":
		return set("/tenancy/items")
	case strings.HasPrefix(path, "/tenancy/items/"):
		return set("/tenancy/items/:key")
	case strings.HasPrefix(path, "/t/") && strings.Contains(path, "/tenancy/items"):
		if strings.HasSuffix(path, "/tenancy/items") {
			return set("/t/:tenant/tenancy/items")
		}
		return set("/t/:tenant/tenancy/items/:key")
	case path == "/auth" || strings.HasPrefix(path, "/auth/"):
		return set("/auth/*")
	}
	return nil
}

func traceController(method, path string) string {
	switch {
	case method == "GET" && path == "/posts":
		return "PostsController#index"
	case method == "POST" && path == "/posts":
		return "PostsController#create"
	case method == "GET" && strings.HasPrefix(path, "/posts/"):
		return "PostsController#show"
	case method == "PATCH" && strings.HasPrefix(path, "/posts/"):
		return "PostsController#update"
	case method == "DELETE" && strings.HasPrefix(path, "/posts/"):
		return "PostsController#destroy"
	case method == "POST" && path == "/files":
		return "FilesController#create"
	case method == "GET" && strings.HasPrefix(path, "/files/"):
		return "FilesController#show"
	case method == "POST" && path == "/webhooks/test":
		return "WebhooksController#create"
	case method == "POST" && path == "/jobs/run":
		return "JobsController#run"
	case method == "GET" && path == "/audit":
		return "AuditController#index"
	case method == "POST" && path == "/audit":
		return "AuditController#record"
	case method == "POST" && strings.HasPrefix(path, "/audit/") && strings.HasSuffix(path, "/restore"):
		return "AuditController#restore"
	case method == "POST" && strings.HasPrefix(path, "/audit/") && strings.HasSuffix(path, "/replay"):
		return "AuditController#replay"
	case method == "GET" && path == "/flags":
		return "FlagsController#index"
	case method == "PUT" && strings.HasPrefix(path, "/flags/") && !strings.HasSuffix(path, "/evaluate"):
		return "FlagsController#upsert"
	case method == "GET" && strings.HasPrefix(path, "/flags/") && strings.HasSuffix(path, "/evaluate"):
		return "FlagsController#evaluate"
	case method == "GET" && path == "/tenants":
		return "TenancyController#index"
	case method == "POST" && path == "/tenants":
		return "TenancyController#create"
	case method == "GET" && strings.HasPrefix(path, "/tenants/"):
		return "TenancyController#show"
	case method == "DELETE" && strings.HasPrefix(path, "/tenants/"):
		return "TenancyController#destroy"
	case method == "GET" && (path == "/tenancy/items" || strings.HasPrefix(path, "/tenancy/items/") || (strings.HasPrefix(path, "/t/") && strings.Contains(path, "/tenancy/items"))):
		if strings.HasSuffix(path, "/tenancy/items") {
			return "TenancyItemsController#index"
		}
		return "TenancyItemsController#show"
	case method == "PUT" && (strings.HasPrefix(path, "/tenancy/items/") || (strings.HasPrefix(path, "/t/") && strings.Contains(path, "/tenancy/items"))):
		return "TenancyItemsController#upsert"
	case path == "/auth" || strings.HasPrefix(path, "/auth/"):
		return "AuthController#dispatch"
	}
	return "Router#dispatch"
}

func traceQuery(method, path string) string {
	switch {
	case method == "GET" && path == "/posts":
		return "select posts"
	case method == "POST" && path == "/posts":
		return "insert posts"
	case method == "GET" && strings.HasPrefix(path, "/posts/"):
		return "select posts"
	case method == "PATCH" && strings.HasPrefix(path, "/posts/"):
		return "update posts"
	case method == "DELETE" && strings.HasPrefix(path, "/posts/"):
		return "delete posts"
	case method == "POST" && path == "/files":
		return "insert files"
	case method == "GET" && strings.HasPrefix(path, "/files/"):
		return "select files"
	case method == "POST" && path == "/jobs/run":
		return "update jobs"
	case method == "GET" && path == "/audit":
		return "select audit_events"
	case method == "POST" && path == "/audit":
		return "insert audit_events"
	case method == "POST" && strings.HasPrefix(path, "/audit/"):
		return "select audit_events"
	case method == "GET" && path == "/flags":
		return "select flags"
	case method == "PUT" && strings.HasPrefix(path, "/flags/"):
		return "upsert flags"
	case method == "GET" && strings.HasPrefix(path, "/flags/"):
		return "select flags"
	case method == "GET" && path == "/tenants":
		return "select tenants"
	case method == "POST" && path == "/tenants":
		return "insert tenants"
	case method == "GET" && strings.HasPrefix(path, "/tenants/"):
		return "select tenants"
	case method == "DELETE" && strings.HasPrefix(path, "/tenants/"):
		return "delete tenants"
	case method == "GET" && strings.Contains(path, "/tenancy/items"):
		return "select tenant_items"
	case method == "PUT" && strings.Contains(path, "/tenancy/items"):
		return "upsert tenant_items"
	}
	return "select"
}

func (f *Fixture) recordTrace(method, path string, requestIDValue *string, status int, elapsed time.Duration, bytes int) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.traceSeq++
	requestID := fmt.Sprintf("req-%d", f.traceSeq)
	if requestIDValue != nil {
		requestID = *requestIDValue
	}
	startedAt := strings.TrimSuffix(FormatUTC(f.clock), "Z") + ".000Z"
	route := traceRoute(path)
	routePattern := path
	if route != nil {
		routePattern = *route
	}
	totalMS := elapsed.Seconds() * 1000.0
	if totalMS <= 0 {
		totalMS = 0.001
	}
	controllerID := 2
	events := []traceEvent{
		{ID: 1, Parent: nil, Phase: "route", Name: "match", Data: map[string]any{"route": routePattern}},
		{ID: 2, Parent: nil, Phase: "controller", Name: traceController(method, path), Data: map[string]any{}},
		{ID: 3, Parent: &controllerID, Phase: "query", Name: traceQuery(method, path), Data: map[string]any{}},
		{ID: 4, Parent: &controllerID, Phase: "render", Name: "json", Data: map[string]any{"format": "json"}},
		{ID: 5, Parent: nil, Phase: "response", Name: "send", Data: map[string]any{"bytes": int64(bytes)}},
	}
	document := &traceDocument{
		Schema:    traceSchemaVersion,
		RequestID: requestID,
		Method:    strings.ToUpper(method),
		Path:      path,
		Route:     route,
		Status:    status,
		StartedAt: startedAt,
		TotalMS:   totalMS,
		Events:    events,
	}
	if document.validate() != nil {
		return
	}
	if len(f.traces) >= traceRingLimit {
		copy(f.traces, f.traces[1:])
		f.traces[len(f.traces)-1] = document
	} else {
		f.traces = append(f.traces, document)
	}
}

// TraceDocuments returns the trace ring in completion order.
func (f *Fixture) TraceDocuments() []any {
	f.mu.Lock()
	defer f.mu.Unlock()
	out := make([]any, 0, len(f.traces))
	for _, document := range f.traces {
		out = append(out, document)
	}
	return out
}

// ClearTrace empties the trace ring and returns how many documents it held.
func (f *Fixture) ClearTrace() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	cleared := len(f.traces)
	f.traces = nil
	return cleared
}
