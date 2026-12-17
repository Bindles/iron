package fixture

import (
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/Bindles/iron/go/trace"
)

const traceRingLimit = 50

// traceResponseWriter records the status and body size of a fixture response.
type traceResponseWriter struct {
	http.ResponseWriter
	status int
	bytes  int
}

func (w *traceResponseWriter) WriteHeader(status int) {
	if w.status != 0 {
		return
	}
	w.status = status
	w.ResponseWriter.WriteHeader(status)
}

func (w *traceResponseWriter) Write(data []byte) (int, error) {
	if w.status == 0 {
		w.WriteHeader(http.StatusOK)
	}
	written, err := w.ResponseWriter.Write(data)
	w.bytes += written
	return written, err
}

func traceRoute(path string) *string {
	route := ""
	switch {
	case path == "/posts":
		route = "/posts"
	case strings.HasPrefix(path, "/posts/"):
		route = "/posts/:id"
	case path == "/files":
		route = "/files"
	case strings.HasPrefix(path, "/files/"):
		route = "/files/:id"
	case path == "/webhooks/test":
		route = "/webhooks/test"
	case path == "/jobs/run":
		route = "/jobs/run"
	case path == "/audit":
		route = "/audit"
	case strings.HasPrefix(path, "/audit/") && strings.HasSuffix(path, "/restore"):
		route = "/audit/:id/restore"
	case strings.HasPrefix(path, "/audit/") && strings.HasSuffix(path, "/replay"):
		route = "/audit/:id/replay"
	case path == "/flags":
		route = "/flags"
	case strings.HasPrefix(path, "/flags/") && strings.HasSuffix(path, "/evaluate"):
		route = "/flags/:name/evaluate"
	case strings.HasPrefix(path, "/flags/"):
		route = "/flags/:name"
	case path == "/auth" || strings.HasPrefix(path, "/auth/"):
		route = "/auth/*"
	case path == "/admin/auth" || strings.HasPrefix(path, "/admin/auth/"):
		route = "/admin/auth/*"
	default:
		return nil
	}
	return &route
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
	case method == "GET" && (path == "/tenancy/items" || strings.HasPrefix(path, "/tenancy/items/") ||
		(strings.HasPrefix(path, "/t/") && strings.Contains(path, "/tenancy/items"))):
		if strings.HasSuffix(path, "/tenancy/items") {
			return "TenancyItemsController#index"
		}
		return "TenancyItemsController#show"
	case method == "PUT" && (strings.HasPrefix(path, "/tenancy/items/") ||
		(strings.HasPrefix(path, "/t/") && strings.Contains(path, "/tenancy/items"))):
		return "TenancyItemsController#upsert"
	case path == "/auth" || strings.HasPrefix(path, "/auth/"):
		return "AuthController#dispatch"
	case path == "/admin/auth" || strings.HasPrefix(path, "/admin/auth/"):
		return "AdminAuthController#dispatch"
	default:
		return "Router#dispatch"
	}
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
	default:
		return "select"
	}
}

func (f *Fixture) recordTrace(method, path, requestID string, hasRequestID bool, status int, elapsed time.Duration, bytes int) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.traceSeq++
	sequence := f.traceSeq
	clock := FormatUTC(f.clock)
	startedAt := strings.TrimSuffix(clock, "Z") + ".000Z"
	if !hasRequestID {
		requestID = fmt.Sprintf("req-%d", sequence)
	}
	route := traceRoute(path)
	routePattern := path
	document := trace.New(requestID, strings.ToUpper(method), path, startedAt)
	if route != nil {
		routePattern = *route
		document = document.WithRoute(*route)
	}
	document.Push(trace.NewEvent(trace.PhaseRoute, "match", 0, 0).WithData("route", routePattern))
	controllerID := document.Push(trace.NewEvent(trace.PhaseController, traceController(method, path), 0, 0))
	document.Push(trace.NewEvent(trace.PhaseQuery, traceQuery(method, path), 0, 0).WithParent(controllerID))
	document.Push(trace.NewEvent(trace.PhaseRender, "json", 0, 0).WithParent(controllerID).WithData("format", "json"))
	document.Push(trace.NewEvent(trace.PhaseResponse, "send", 0, 0).WithData("bytes", bytes))
	totalMS := float64(elapsed) / float64(time.Millisecond)
	if totalMS <= 0 {
		totalMS = 0.001
	}
	document.Finish(uint16(status), totalMS)
	if document.Validate() != nil {
		return
	}
	if len(f.traces) >= traceRingLimit {
		f.traces = f.traces[1:]
	}
	f.traces = append(f.traces, document)
}

func (f *Fixture) tracesList() []trace.Trace {
	f.mu.Lock()
	defer f.mu.Unlock()
	traces := make([]trace.Trace, len(f.traces))
	copy(traces, f.traces)
	return traces
}

func (f *Fixture) clearTraces() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	cleared := len(f.traces)
	f.traces = nil
	return cleared
}
