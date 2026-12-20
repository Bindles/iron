package host

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/Bindles/iron/go/trace"
)

func serve(handler http.Handler, method, target string, headers map[string]string) *httptest.ResponseRecorder {
	request := httptest.NewRequest(method, target, nil)
	for name, value := range headers {
		request.Header.Set(name, value)
	}
	recorder := httptest.NewRecorder()
	handler.ServeHTTP(recorder, request)
	return recorder
}

func TestRouterMethodsParamsWildcardAndErrors(t *testing.T) {
	router := NewRouter()
	router.HandleFunc(http.MethodGet, "/posts", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("X-Observed-Method", r.Method)
		w.Header().Set("X-Observed-Route", RoutePattern(r))
		w.Header().Set("X-Observed-Request-ID", RequestID(r))
		WriteJSON(w, http.StatusOK, map[string]any{"ok": true})
	})
	router.HandleFunc(http.MethodPost, "/posts", func(w http.ResponseWriter, r *http.Request) {
		WriteJSON(w, http.StatusCreated, map[string]any{"created": true})
	})
	router.HandleFunc(http.MethodGet, "/items/:id", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("X-Param-ID", Param(r, "id"))
		WriteJSON(w, http.StatusOK, map[string]any{"id": Param(r, "id")})
	})
	router.HandleFunc(http.MethodPut, "/ordered/:id", func(w http.ResponseWriter, r *http.Request) {
		WriteJSON(w, http.StatusOK, map[string]any{"ok": true})
	})
	router.HandleFunc(http.MethodGet, "/ordered/:id", func(w http.ResponseWriter, r *http.Request) {
		WriteJSON(w, http.StatusOK, map[string]any{"ok": true})
	})
	router.HandleFunc(http.MethodDelete, "/ordered/:id", func(w http.ResponseWriter, r *http.Request) {
		WriteJSON(w, http.StatusOK, map[string]any{"ok": true})
	})
	router.HandleFunc(http.MethodGet, "/files/*", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("X-Wildcard", Param(r, "wildcard"))
		WriteJSON(w, http.StatusOK, map[string]any{"wildcard": Param(r, "wildcard")})
	})
	router.HandleFunc(AnyMethod, "/any/*", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("X-Observed-Method", r.Method)
		w.Header().Set("X-Observed-Route", RoutePattern(r))
		WriteJSON(w, http.StatusOK, map[string]any{"wildcard": Param(r, "wildcard")})
	})

	get := serve(router, http.MethodGet, "/posts?draft=1", nil)
	if get.Code != http.StatusOK {
		t.Fatalf("GET /posts status = %d, want 200", get.Code)
	}
	if got := get.Header().Get("Content-Type"); got != JSONContentType {
		t.Fatalf("GET /posts content-type = %q", got)
	}
	if got := get.Header().Get("X-Observed-Route"); got != "/posts" {
		t.Fatalf("GET /posts route = %q", got)
	}
	if got := get.Header().Get("X-Observed-Method"); got != http.MethodGet {
		t.Fatalf("GET /posts method = %q", got)
	}
	if got := get.Header().Get("X-Observed-Request-ID"); got != "" {
		t.Fatalf("GET /posts request id without middleware = %q", got)
	}
	getLength := get.Body.Len()

	post := serve(router, http.MethodPost, "/posts", nil)
	if post.Code != http.StatusCreated {
		t.Fatalf("POST /posts status = %d, want 201", post.Code)
	}

	head := serve(router, http.MethodHead, "/posts", nil)
	if head.Code != http.StatusOK || head.Body.Len() != 0 {
		t.Fatalf("HEAD /posts = %d body %d, want 200 and empty", head.Code, head.Body.Len())
	}
	if got := head.Header().Get("Content-Length"); got != fmt.Sprintf("%d", getLength) {
		t.Fatalf("HEAD /posts content-length = %q, want %d", got, getLength)
	}
	if got := head.Header().Get("X-Observed-Method"); got != http.MethodGet {
		t.Fatalf("HEAD /posts reached handler as %q, want GET", got)
	}
	if got := head.Header().Get("Content-Type"); got != JSONContentType {
		t.Fatalf("HEAD /posts content-type = %q", got)
	}

	put := serve(router, http.MethodPut, "/posts", nil)
	if put.Code != http.StatusMethodNotAllowed {
		t.Fatalf("PUT /posts status = %d, want 405", put.Code)
	}
	if got := put.Header().Get("Allow"); got != "GET,HEAD,POST" {
		t.Fatalf("PUT /posts Allow = %q, want GET,HEAD,POST", got)
	}
	if got := put.Header().Get("Content-Type"); got != JSONContentType {
		t.Fatalf("PUT /posts content-type = %q", got)
	}
	var errorBody map[string]any
	if err := json.Unmarshal(put.Body.Bytes(), &errorBody); err != nil || errorBody["error"] != "method not allowed" {
		t.Fatalf("PUT /posts body = %q, %v", put.Body.String(), err)
	}

	item := serve(router, http.MethodGet, "/items/42", nil)
	if item.Code != http.StatusOK || item.Header().Get("X-Param-ID") != "42" {
		t.Fatalf("GET /items/42 = %d param %q", item.Code, item.Header().Get("X-Param-ID"))
	}
	encoded := serve(router, http.MethodGet, "/items/a%2Fb", nil)
	if encoded.Code != http.StatusOK || encoded.Header().Get("X-Param-ID") != "a%2Fb" {
		t.Fatalf("GET /items/a%%2Fb = %d param %q", encoded.Code, encoded.Header().Get("X-Param-ID"))
	}

	orderedPatch := serve(router, http.MethodPatch, "/ordered/7", nil)
	if orderedPatch.Code != http.StatusMethodNotAllowed {
		t.Fatalf("PATCH /ordered/7 status = %d, want 405", orderedPatch.Code)
	}
	if got := orderedPatch.Header().Get("Allow"); got != "PUT,GET,HEAD,DELETE" {
		t.Fatalf("PATCH /ordered/7 Allow = %q, want PUT,GET,HEAD,DELETE", got)
	}

	wildcard := serve(router, http.MethodGet, "/files/a/b.txt", nil)
	if wildcard.Code != http.StatusOK || wildcard.Header().Get("X-Wildcard") != "a/b.txt" {
		t.Fatalf("GET /files/a/b.txt = %d wildcard %q", wildcard.Code, wildcard.Header().Get("X-Wildcard"))
	}
	for _, target := range []string{"/files", "/files/"} {
		missingWildcard := serve(router, http.MethodGet, target, nil)
		if missingWildcard.Code != http.StatusNotFound {
			t.Fatalf("GET %s status = %d, want 404 (wildcard needs one non-empty segment)", target, missingWildcard.Code)
		}
	}

	anyRequest := serve(router, http.MethodDelete, "/any/x/y", nil)
	if anyRequest.Code != http.StatusOK {
		t.Fatalf("DELETE /any/x/y status = %d", anyRequest.Code)
	}
	if got := anyRequest.Header().Get("X-Observed-Method"); got != http.MethodDelete {
		t.Fatalf("ANY method observed = %q", got)
	}
	if got := anyRequest.Header().Get("X-Observed-Route"); got != "/any/*" {
		t.Fatalf("ANY route = %q", got)
	}

	for _, target := range []string{"/ghost", "/posts/", "/items/"} {
		missing := serve(router, http.MethodGet, target, nil)
		if missing.Code != http.StatusNotFound {
			t.Fatalf("GET %s status = %d, want 404", target, missing.Code)
		}
		if got := missing.Header().Get("Content-Type"); got != JSONContentType {
			t.Fatalf("GET %s content-type = %q", target, got)
		}
		var body map[string]any
		if err := json.Unmarshal(missing.Body.Bytes(), &body); err != nil || body["error"] != "not found" {
			t.Fatalf("GET %s body = %q, %v", target, missing.Body.String(), err)
		}
	}
}

func TestRouterMethodNotAllowedStoresMeta(t *testing.T) {
	router := NewRouter()
	router.HandleFunc(http.MethodGet, "/items/:id", func(w http.ResponseWriter, r *http.Request) {
		WriteJSON(w, http.StatusOK, map[string]any{"id": Param(r, "id")})
	})
	var observed RequestMeta
	handler := TraceMiddleware(TraceConfig{
		Recorder:      NewTraceRecorder(4),
		NextRequestID: func() string { return "req-meta" },
		Clock:         func() string { return "2026-01-01T00:00:00.000Z" },
		Describe: func(method, path string, meta RequestMeta) TraceDescription {
			observed = meta
			return TraceDescription{Controller: "Router#dispatch", Query: "select", Render: "json", RenderFormat: "json"}
		},
	}, router)

	notAllowed := serve(handler, http.MethodPut, "/items/42", nil)
	if notAllowed.Code != http.StatusMethodNotAllowed {
		t.Fatalf("PUT /items/42 status = %d, want 405", notAllowed.Code)
	}
	if observed.Route != "/items/:id" || observed.Params["id"] != "42" {
		t.Fatalf("405 request meta = route %q params %v, want /items/:id id=42", observed.Route, observed.Params)
	}

	missing := serve(handler, http.MethodGet, "/missing", nil)
	if missing.Code != http.StatusNotFound {
		t.Fatalf("GET /missing status = %d, want 404", missing.Code)
	}
	if observed.Route != "" || len(observed.Params) != 0 {
		t.Fatalf("404 request meta = route %q params %v, want empty", observed.Route, observed.Params)
	}
}

func TestRouterAuthRootsAndWildcard(t *testing.T) {
	router := NewRouter()
	handler := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("X-Observed-Route", RoutePattern(r))
		w.Header().Set("X-Observed-Wildcard", Param(r, "wildcard"))
		WriteJSON(w, http.StatusOK, map[string]any{"ok": true})
	})
	router.Handle(AnyMethod, "/auth", handler)
	router.Handle(AnyMethod, "/auth/", handler)
	router.Handle(AnyMethod, "/auth/*", handler)

	for _, test := range []struct {
		target   string
		route    string
		wildcard string
	}{
		{"/auth", "/auth", ""},
		{"/auth/", "/auth/", ""},
		{"/auth/login", "/auth/*", "login"},
	} {
		response := serve(router, http.MethodGet, test.target, nil)
		if response.Code != http.StatusOK {
			t.Fatalf("GET %s status = %d, want 200", test.target, response.Code)
		}
		if got := response.Header().Get("X-Observed-Route"); got != test.route {
			t.Fatalf("GET %s route = %q, want %q", test.target, got, test.route)
		}
		if got := response.Header().Get("X-Observed-Wildcard"); got != test.wildcard {
			t.Fatalf("GET %s wildcard = %q, want %q", test.target, got, test.wildcard)
		}
	}

	missing := serve(router, http.MethodGet, "/auth/login/", nil)
	if missing.Code != http.StatusNotFound {
		t.Fatalf("GET /auth/login/ status = %d, want 404 (wildcard needs non-empty segments)", missing.Code)
	}
}

func TestRecorderStatusBytes(t *testing.T) {
	recorder := NewRecorder(httptest.NewRecorder())
	if recorder.Status() != 0 || recorder.Bytes() != 0 {
		t.Fatalf("new recorder status=%d bytes=%d, want 0/0", recorder.Status(), recorder.Bytes())
	}
	recorder.WriteHeader(http.StatusCreated)
	recorder.WriteHeader(http.StatusInternalServerError)
	if recorder.Status() != http.StatusCreated {
		t.Fatalf("status after double WriteHeader = %d, want 201", recorder.Status())
	}
	if _, err := recorder.Write([]byte("hello")); err != nil {
		t.Fatalf("write: %v", err)
	}
	if recorder.Bytes() != 5 {
		t.Fatalf("bytes = %d, want 5", recorder.Bytes())
	}
	recorder.AddBytes(7)
	if recorder.Bytes() != 12 {
		t.Fatalf("bytes after AddBytes(7) = %d, want 12", recorder.Bytes())
	}
	recorder.AddBytes(0)
	recorder.AddBytes(-3)
	if recorder.Bytes() != 12 {
		t.Fatalf("bytes after non-positive AddBytes = %d, want 12", recorder.Bytes())
	}
	if _, err := recorder.Write([]byte("!")); err != nil {
		t.Fatalf("write after AddBytes: %v", err)
	}
	if recorder.Bytes() != 13 || recorder.Status() != http.StatusCreated {
		t.Fatalf("recorder after AddBytes and Write status=%d bytes=%d, want 201/13", recorder.Status(), recorder.Bytes())
	}
	implicit := NewRecorder(httptest.NewRecorder())
	if _, err := implicit.Write([]byte("x")); err != nil {
		t.Fatalf("implicit write: %v", err)
	}
	if implicit.Status() != http.StatusOK || implicit.Bytes() != 1 {
		t.Fatalf("implicit recorder status=%d bytes=%d, want 200/1", implicit.Status(), implicit.Bytes())
	}
}

func eventPhases(traceDocument trace.Trace) []string {
	phases := make([]string, 0, len(traceDocument.Events))
	for _, event := range traceDocument.Events {
		phases = append(phases, string(event.Phase)+":"+event.Name)
	}
	return phases
}

func traceFor(t *testing.T, recorder *TraceRecorder, requestID string) trace.Trace {
	t.Helper()
	for _, document := range recorder.List() {
		if document.RequestID == requestID {
			return document
		}
	}
	t.Fatalf("trace %q missing from ring %+v", requestID, recorder.List())
	return trace.Trace{}
}

func TestTraceMiddlewareContextEchoFailureSkipAndStatusZero(t *testing.T) {
	recorder := NewTraceRecorder(2)
	var sequence atomic.Uint64
	router := NewRouter()
	router.HandleFunc(http.MethodGet, "/ok", func(w http.ResponseWriter, r *http.Request) {
		if RoutePattern(r) != "/ok" || RequestID(r) == "" {
			t.Errorf("handler context route=%q request-id=%q", RoutePattern(r), RequestID(r))
		}
		WriteJSON(w, http.StatusOK, map[string]any{"ok": true})
	})
	router.HandleFunc(http.MethodGet, "/fail", func(w http.ResponseWriter, r *http.Request) {
		WriteError(w, http.StatusNotFound, "not found")
	})
	router.HandleFunc(http.MethodGet, "/zero", func(w http.ResponseWriter, r *http.Request) {})
	router.HandleFunc(http.MethodGet, "/__conformance/ready", func(w http.ResponseWriter, r *http.Request) {
		WriteJSON(w, http.StatusOK, map[string]any{"fixture_spec": 11})
	})
	middleware := TraceMiddleware(TraceConfig{
		Recorder: recorder,
		NextRequestID: func() string {
			return fmt.Sprintf("req-%d", sequence.Add(1))
		},
		Clock: func() string { return "2026-01-01T00:00:00.000Z" },
		Describe: func(method, path string, meta RequestMeta) TraceDescription {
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
			switch path {
			case "/ok":
				description.Controller = "OkController#show"
				description.Query = "select ok"
			case "/fail":
				description.Controller = "FailController#show"
				description.Query = "select fail"
			case "/zero":
				description.Controller = "ZeroController#run"
				description.Query = "select zero"
			}
			return description
		},
		Skip: func(r *http.Request) bool {
			return strings.HasPrefix(r.URL.Path, "/__conformance")
		},
	}, router)

	ok := serve(middleware, http.MethodGet, "/ok", nil)
	if ok.Code != http.StatusOK || ok.Header().Get("X-Request-Id") != "req-1" {
		t.Fatalf("GET /ok = %d request-id %q", ok.Code, ok.Header().Get("X-Request-Id"))
	}
	if recorder.Len() != 1 {
		t.Fatalf("ring length = %d, want 1", recorder.Len())
	}
	okTrace := traceFor(t, recorder, "req-1")
	if err := okTrace.Validate(); err != nil {
		t.Fatalf("ok trace invalid: %v", err)
	}
	if okTrace.Status != 200 || okTrace.Route == nil || *okTrace.Route != "/ok" || okTrace.Method != "GET" || okTrace.Path != "/ok" {
		t.Fatalf("ok trace header = %+v", okTrace)
	}
	if okTrace.StartedAt != "2026-01-01T00:00:00.000Z" {
		t.Fatalf("started_at = %q", okTrace.StartedAt)
	}
	wantOKPhases := []string{"route:match", "controller:OkController#show", "query:select ok", "render:json", "response:send"}
	if got := eventPhases(okTrace); strings.Join(got, ",") != strings.Join(wantOKPhases, ",") {
		t.Fatalf("ok trace phases = %v, want %v", got, wantOKPhases)
	}
	if okTrace.Events[4].Data["bytes"].(int) != ok.Body.Len() {
		t.Fatalf("ok response bytes = %v, body len %d", okTrace.Events[4].Data["bytes"], ok.Body.Len())
	}

	fail := serve(middleware, http.MethodGet, "/fail", map[string]string{"X-Request-Id": "client-2"})
	if fail.Code != http.StatusNotFound || fail.Header().Get("X-Request-Id") != "client-2" {
		t.Fatalf("GET /fail = %d request-id %q", fail.Code, fail.Header().Get("X-Request-Id"))
	}
	failTrace := traceFor(t, recorder, "client-2")
	if err := failTrace.Validate(); err != nil {
		t.Fatalf("fail trace invalid: %v", err)
	}
	wantFailPhases := []string{"route:match", "controller:FailController#show", "query:select fail", "render:json", "controller:error", "response:send"}
	if got := eventPhases(failTrace); strings.Join(got, ",") != strings.Join(wantFailPhases, ",") {
		t.Fatalf("fail trace phases = %v, want %v", got, wantFailPhases)
	}
	if failTrace.Status != 404 || failTrace.Route == nil || *failTrace.Route != "/fail" {
		t.Fatalf("fail trace header = %+v", failTrace)
	}
	if failTrace.Events[4].Parent != nil || failTrace.Events[5].Parent != nil {
		t.Fatalf("fail root parents = %+v", failTrace.Events)
	}
	if failTrace.Events[5].Data["bytes"].(int) <= 0 {
		t.Fatalf("fail response bytes = %v", failTrace.Events[5].Data)
	}

	zero := serve(middleware, http.MethodGet, "/zero", map[string]string{"X-Request-Id": "client-3"})
	if zero.Code != http.StatusOK || zero.Body.Len() != 0 || zero.Header().Get("X-Request-Id") != "client-3" {
		t.Fatalf("GET /zero = %d body %d request-id %q", zero.Code, zero.Body.Len(), zero.Header().Get("X-Request-Id"))
	}
	if recorder.Len() != 2 {
		t.Fatalf("ring length after zero = %d, want 2", recorder.Len())
	}
	zeroTrace := traceFor(t, recorder, "client-3")
	if zeroTrace.Status != 200 || zeroTrace.Events[4].Data["bytes"].(int) != 0 {
		t.Fatalf("zero-write trace = %+v", zeroTrace)
	}
	if sequence.Load() != 3 {
		t.Fatalf("sequence after three traced requests = %d, want 3", sequence.Load())
	}

	skipped := serve(middleware, http.MethodGet, "/__conformance/ready", map[string]string{"X-Request-Id": "conformance-ignored"})
	if skipped.Code != http.StatusOK {
		t.Fatalf("GET /__conformance/ready = %d", skipped.Code)
	}
	if skipped.Header().Get("X-Request-Id") != "" {
		t.Fatalf("skipped response echoed X-Request-Id %q", skipped.Header().Get("X-Request-Id"))
	}
	if recorder.Len() != 2 || sequence.Load() != 3 {
		t.Fatalf("skip changed ring=%d sequence=%d", recorder.Len(), sequence.Load())
	}

	missing := serve(middleware, http.MethodGet, "/missing", map[string]string{"X-Request-Id": "missing-4"})
	if missing.Code != http.StatusNotFound || missing.Header().Get("X-Request-Id") != "missing-4" {
		t.Fatalf("GET /missing = %d request-id %q", missing.Code, missing.Header().Get("X-Request-Id"))
	}
	missingTrace := traceFor(t, recorder, "missing-4")
	if err := missingTrace.Validate(); err != nil {
		t.Fatalf("missing trace invalid: %v", err)
	}
	if missingTrace.Status != 404 || missingTrace.Route != nil {
		t.Fatalf("missing trace header = %+v, want route nil status 404", missingTrace)
	}
	wantMissingPhases := []string{"route:match", "controller:Router#dispatch", "query:select", "render:json", "controller:error", "response:send"}
	if got := eventPhases(missingTrace); strings.Join(got, ",") != strings.Join(wantMissingPhases, ",") {
		t.Fatalf("missing trace phases = %v, want %v", got, wantMissingPhases)
	}
	if missingTrace.Events[0].Data["route"] != "/missing" {
		t.Fatalf("missing route event data = %v", missingTrace.Events[0].Data)
	}
	if sequence.Load() != 4 {
		t.Fatalf("sequence after supplied request id = %d, want 4", sequence.Load())
	}

	again := serve(middleware, http.MethodGet, "/ok", nil)
	if again.Header().Get("X-Request-Id") != "req-5" {
		t.Fatalf("next generated request id = %q, want req-5", again.Header().Get("X-Request-Id"))
	}
	if recorder.Len() != 2 {
		t.Fatalf("bounded ring length = %d, want 2", recorder.Len())
	}
	ring := recorder.List()
	if ring[0].RequestID != "missing-4" || ring[1].RequestID != "req-5" {
		t.Fatalf("bounded ring ids = %q, %q", ring[0].RequestID, ring[1].RequestID)
	}
	for _, document := range ring {
		if err := document.Validate(); err != nil {
			t.Fatalf("ring trace invalid: %v", err)
		}
	}
}

func TestHEADTraceRecordsMeasuredBytes(t *testing.T) {
	recorder := NewTraceRecorder(4)
	router := NewRouter()
	router.HandleFunc(http.MethodGet, "/posts", func(w http.ResponseWriter, r *http.Request) {
		WriteJSON(w, http.StatusOK, map[string]any{"posts": []int{1, 2, 3}})
	})
	middleware := TraceMiddleware(TraceConfig{
		Recorder:      recorder,
		NextRequestID: func() string { return "generated" },
		Clock:         func() string { return "2026-01-01T00:00:00.000Z" },
	}, router)
	get := serve(middleware, http.MethodGet, "/posts", map[string]string{"X-Request-Id": "head-get"})
	head := serve(middleware, http.MethodHead, "/posts", map[string]string{"X-Request-Id": "head-head"})
	if head.Code != http.StatusOK || head.Body.Len() != 0 || head.Header().Get("Content-Length") != fmt.Sprintf("%d", get.Body.Len()) {
		t.Fatalf("HEAD /posts = %d body=%d length=%q", head.Code, head.Body.Len(), head.Header().Get("Content-Length"))
	}
	headTrace := traceFor(t, recorder, "head-head")
	if err := headTrace.Validate(); err != nil {
		t.Fatalf("HEAD trace invalid: %v", err)
	}
	response := headTrace.Events[len(headTrace.Events)-1]
	if response.Phase != trace.PhaseResponse || response.Data["bytes"] != get.Body.Len() {
		t.Fatalf("HEAD response bytes = %v, want %d", response.Data["bytes"], get.Body.Len())
	}
}

func TestTraceRecorderConcurrentRingBoundAndReset(t *testing.T) {
	var zero TraceRecorder
	for index := 0; index <= 50; index++ {
		document := trace.New(fmt.Sprintf("zero-%d", index), "GET", "/x", "2026-01-01T00:00:00.000Z")
		document = document.WithRoute("/x")
		document.Push(trace.NewEvent(trace.PhaseResponse, "send", 0, 0).WithData("bytes", index))
		document.Finish(200, 1)
		zero.Add(document)
	}
	if zero.Len() != DefaultTraceRingSize {
		t.Fatalf("zero-value recorder len = %d, want %d", zero.Len(), DefaultTraceRingSize)
	}
	zeroRing := zero.List()
	if len(zeroRing) != DefaultTraceRingSize {
		t.Fatalf("zero-value recorder list len = %d, want %d", len(zeroRing), DefaultTraceRingSize)
	}
	if zeroRing[0].RequestID != "zero-1" || zeroRing[len(zeroRing)-1].RequestID != "zero-50" {
		t.Fatalf("zero-value ring ids = %q .. %q, want zero-1 .. zero-50", zeroRing[0].RequestID, zeroRing[len(zeroRing)-1].RequestID)
	}
	for _, document := range zeroRing {
		if err := document.Validate(); err != nil {
			t.Fatalf("zero-value ring trace invalid: %v", err)
		}
	}
	if NewTraceRecorder(0).capacity != DefaultTraceRingSize {
		t.Fatalf("zero capacity did not use default %d", DefaultTraceRingSize)
	}
	recorder := NewTraceRecorder(5)
	var wait sync.WaitGroup
	done := make(chan struct{})
	for reader := 0; reader < 4; reader++ {
		wait.Add(1)
		go func() {
			defer wait.Done()
			for {
				select {
				case <-done:
					return
				default:
					for _, document := range recorder.List() {
						if err := document.Validate(); err != nil {
							t.Errorf("concurrent trace invalid: %v", err)
						}
					}
					_ = recorder.Len()
				}
			}
		}()
	}
	start := make(chan struct{})
	var writers sync.WaitGroup
	for index := 0; index < 80; index++ {
		writers.Add(1)
		go func(index int) {
			defer writers.Done()
			<-start
			document := trace.New(fmt.Sprintf("id-%d", index), "GET", "/x", "2026-01-01T00:00:00.000Z")
			document = document.WithRoute("/x")
			document.Push(trace.NewEvent(trace.PhaseResponse, "send", 0, 0).WithData("bytes", index))
			document.Finish(200, 1)
			recorder.Add(document)
		}(index)
	}
	close(start)
	writers.Wait()
	close(done)
	wait.Wait()

	if recorder.Len() != 5 {
		t.Fatalf("ring length after 80 concurrent adds = %d, want 5", recorder.Len())
	}
	seen := map[string]bool{}
	for _, document := range recorder.List() {
		if err := document.Validate(); err != nil {
			t.Fatalf("ring trace invalid: %v", err)
		}
		if seen[document.RequestID] {
			t.Fatalf("duplicate id %q in ring", document.RequestID)
		}
		seen[document.RequestID] = true
	}
	if cleared := recorder.Clear(); cleared != 5 || recorder.Len() != 0 {
		t.Fatalf("clear = %d len = %d, want 5 and 0", cleared, recorder.Len())
	}
	recorder.Add(trace.New("after-reset", "GET", "/x", "2026-01-01T00:00:00.000Z"))
	recorder.Reset()
	if recorder.Len() != 0 || len(recorder.List()) != 0 {
		t.Fatalf("reset left %d traces", recorder.Len())
	}
}
