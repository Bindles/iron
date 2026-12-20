package host

import (
	"fmt"
	"net/http"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/Bindles/iron/go/trace"
)

// DefaultTraceRingSize is the default number of traces kept in the ring.
const DefaultTraceRingSize = 50

// TraceRecorder keeps a bounded ring of schema-1 trace documents. It is safe
// for concurrent use.
type TraceRecorder struct {
	mu       sync.Mutex
	capacity int
	ring     []trace.Trace
}

// NewTraceRecorder returns a recorder with the requested capacity. A
// non-positive capacity uses DefaultTraceRingSize.
func NewTraceRecorder(capacity int) *TraceRecorder {
	if capacity <= 0 {
		capacity = DefaultTraceRingSize
	}
	return &TraceRecorder{capacity: capacity}
}

// Reset clears the ring.
func (r *TraceRecorder) Reset() {
	r.mu.Lock()
	r.ring = nil
	r.mu.Unlock()
}

// Clear clears the ring and returns how many traces it held.
func (r *TraceRecorder) Clear() int {
	r.mu.Lock()
	cleared := len(r.ring)
	r.ring = nil
	r.mu.Unlock()
	return cleared
}

// Add appends one trace and drops the oldest entries past capacity. The zero
// value is usable and uses DefaultTraceRingSize. Callers validate traces;
// TraceMiddleware does this before Add.
func (r *TraceRecorder) Add(document trace.Trace) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.capacity <= 0 {
		r.capacity = DefaultTraceRingSize
	}
	if len(r.ring) >= r.capacity {
		excess := len(r.ring) - r.capacity + 1
		copy(r.ring, r.ring[excess:])
		r.ring = r.ring[:len(r.ring)-excess]
	}
	r.ring = append(r.ring, document)
}

// List returns a copy of the ring in completion order.
func (r *TraceRecorder) List() []trace.Trace {
	r.mu.Lock()
	defer r.mu.Unlock()
	out := make([]trace.Trace, len(r.ring))
	copy(out, r.ring)
	return out
}

// Len returns the number of traces in the ring.
func (r *TraceRecorder) Len() int {
	r.mu.Lock()
	defer r.mu.Unlock()
	return len(r.ring)
}

// TraceDescription is the host-specific route metadata for one trace.
type TraceDescription struct {
	Route        *string
	Controller   string
	Query        string
	Render       string
	RenderFormat string
}

// TraceConfig configures TraceMiddleware.
type TraceConfig struct {
	// Recorder receives validated traces. A private recorder is created when
	// this is nil.
	Recorder *TraceRecorder
	// NextRequestID is called once for every traced request, including
	// requests that carry X-Request-Id, so hosts can keep one sequence.
	NextRequestID func() string
	// Clock returns the RFC 3339 UTC start timestamp with millisecond
	// precision and a trailing Z.
	Clock func() string
	// Describe returns the route and event names for one request.
	Describe func(method, path string, meta RequestMeta) TraceDescription
	// Skip requests bypass the middleware completely: no request id, header,
	// sequence use or trace.
	Skip func(*http.Request) bool
}

// TraceMiddleware records one schema-1 trace for every non-skipped request.
// It resolves X-Request-Id (or generates one), echoes it on the response,
// attaches request metadata to the request context and records route,
// controller, query, render and response events. A failed response (status
// 400 or higher) adds a root controller event named "error" before the
// response event.
func TraceMiddleware(cfg TraceConfig, next http.Handler) http.Handler {
	recorder := cfg.Recorder
	if recorder == nil {
		recorder = NewTraceRecorder(DefaultTraceRingSize)
	}
	nextID := cfg.NextRequestID
	if nextID == nil {
		var sequence atomic.Uint64
		nextID = func() string { return fmt.Sprintf("req-%d", sequence.Add(1)) }
	}
	clock := cfg.Clock
	if clock == nil {
		clock = func() string { return time.Now().UTC().Format("2006-01-02T15:04:05.000Z") }
	}
	describe := cfg.Describe
	if describe == nil {
		describe = func(_ string, path string, meta RequestMeta) TraceDescription {
			description := TraceDescription{
				Controller:   "Router#dispatch",
				Query:        "select",
				Render:       "json",
				RenderFormat: "json",
			}
			if meta.Route != "" {
				route := meta.Route
				description.Route = &route
			}
			return description
		}
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if cfg.Skip != nil && cfg.Skip(r) {
			next.ServeHTTP(w, r)
			return
		}
		generated := nextID()
		supplied := r.Header.Get("X-Request-Id")
		requestID := supplied
		if requestID == "" {
			requestID = generated
		}
		meta := &RequestMeta{
			RequestID:         requestID,
			SuppliedRequestID: supplied != "",
		}
		request := withMeta(r, meta)
		w.Header().Set("X-Request-Id", requestID)
		response := NewRecorder(w)
		started := time.Now()
		next.ServeHTTP(response, request)
		status := response.Status()
		if status == 0 {
			status = http.StatusOK
		}
		description := describe(request.Method, request.URL.Path, *meta)
		if description.Render == "" {
			description.Render = "json"
		}
		if description.RenderFormat == "" {
			description.RenderFormat = "json"
		}
		document := trace.New(
			requestID,
			strings.ToUpper(request.Method),
			request.URL.Path,
			clock(),
		)
		routePattern := request.URL.Path
		if description.Route != nil {
			routePattern = *description.Route
			document = document.WithRoute(routePattern)
		}
		document.Push(trace.NewEvent(trace.PhaseRoute, "match", 0, 0).WithData("route", routePattern))
		controllerID := document.Push(trace.NewEvent(trace.PhaseController, description.Controller, 0, 0))
		document.Push(trace.NewEvent(trace.PhaseQuery, description.Query, 0, 0).WithParent(controllerID))
		document.Push(
			trace.NewEvent(trace.PhaseRender, description.Render, 0, 0).
				WithParent(controllerID).
				WithData("format", description.RenderFormat),
		)
		if status >= http.StatusBadRequest {
			document.Push(trace.NewEvent(trace.PhaseController, "error", 0, 0))
		}
		document.Push(trace.NewEvent(trace.PhaseResponse, "send", 0, 0).WithData("bytes", response.Bytes()))
		totalMS := float64(time.Since(started)) / float64(time.Millisecond)
		if totalMS <= 0 {
			totalMS = 0.001
		}
		document.Finish(uint16(status), totalMS)
		if document.Validate() == nil {
			recorder.Add(document)
		}
	})
}
