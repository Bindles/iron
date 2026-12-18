package fixture

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"net/http"
	"strings"
	"time"
)

const maxRequestBody = 2 << 20

type server struct {
	fixture *Fixture
	enabled bool
}

// Handler returns the fixture HTTP handler with conformance routes enabled.
func (f *Fixture) Handler() http.Handler {
	return Handler(f, true)
}

// Handler returns the fixture HTTP handler. When enabled is false, the
// test-only routes return 404.
func Handler(f *Fixture, enabled bool) http.Handler {
	return &server{fixture: f, enabled: enabled}
}

func writeJSON(w http.ResponseWriter, status int, value any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	encoder := json.NewEncoder(w)
	encoder.SetEscapeHTML(false)
	_ = encoder.Encode(value)
}

func writeError(w http.ResponseWriter, status int, message string) {
	writeJSON(w, status, map[string]any{"error": message})
}

func readRequestBody(r *http.Request) ([]byte, error) {
	limited := io.LimitReader(r.Body, maxRequestBody+1)
	raw, err := io.ReadAll(limited)
	if err != nil {
		return nil, err
	}
	if len(raw) > maxRequestBody {
		return nil, io.ErrShortBuffer
	}
	return raw, nil
}

func (s *server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	path := r.URL.Path
	if strings.HasPrefix(path, "/__conformance") {
		if !s.enabled {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		s.handleConformance(w, r)
		return
	}
	start := time.Now()
	recorder := &traceResponseWriter{ResponseWriter: w}
	s.serveFeature(recorder, r)
	status := recorder.status
	if status == 0 {
		status = http.StatusOK
	}
	reqIDs := r.Header.Values("X-Request-Id")
	hasRequestID := len(reqIDs) > 0
	requestID := ""
	if hasRequestID {
		requestID = reqIDs[0]
	}
	s.fixture.recordTrace(r.Method, path, requestID, hasRequestID, status, time.Since(start), recorder.bytes)
}

func (s *server) serveFeature(w http.ResponseWriter, r *http.Request) {
	path := r.URL.Path
	if path == "/auth" || strings.HasPrefix(path, "/auth/") || path == "/admin/auth" || strings.HasPrefix(path, "/admin/auth/") {
		auth, err := s.fixture.authState()
		if err != nil {
			writeError(w, http.StatusInternalServerError, err.Error())
			return
		}
		auth.ServeHTTP(s.fixture, w, r)
		return
	}
	if path == "/audit" || strings.HasPrefix(path, "/audit/") {
		body, err := readRequestBody(r)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		status, payload := s.fixture.AuditHTTP(r, body)
		writeJSON(w, status, payload)
		return
	}
	if path == "/flags" || strings.HasPrefix(path, "/flags/") {
		body, err := readRequestBody(r)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		status, payload := s.fixture.FlagsHTTP(r, body)
		writeJSON(w, status, payload)
		return
	}
	if path == "/tenants" || strings.HasPrefix(path, "/tenants/") || path == "/tenancy/items" || strings.HasPrefix(path, "/tenancy/items/") || (strings.HasPrefix(path, "/t/") && strings.Contains(path, "/tenancy/items")) {
		body, err := readRequestBody(r)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		status, payload := s.fixture.TenancyHTTP(r, body)
		writeJSON(w, status, payload)
		return
	}
	if path == "/posts" || strings.HasPrefix(path, "/posts/") {
		body, err := readRequestBody(r)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		status, payload := s.fixture.PostHTTP(r.Method, path, body)
		writeJSON(w, status, payload)
		return
	}
	if path == "/webhooks/test" {
		if r.Method != http.MethodPost {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"received": true})
		return
	}
	if path == "/webhooks" || strings.HasPrefix(path, "/webhooks/") {
		body, err := readRequestBody(r)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		status, payload := s.fixture.WebhooksHTTP(r, body)
		writeJSON(w, status, payload)
		return
	}
	if path == "/jobs/queue" || strings.HasPrefix(path, "/jobs/queue/") || path == "/scheduler" || strings.HasPrefix(path, "/scheduler/") {
		body, err := readRequestBody(r)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		status, payload := s.fixture.JobsHTTP(r, body)
		writeJSON(w, status, payload)
		return
	}
	if path == "/media" || strings.HasPrefix(path, "/media/") {
		body, err := readRequestBody(r)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		status, payload := s.fixture.MediaHTTP(r, body)
		writeJSON(w, status, payload)
		return
	}
	if path == "/files" || strings.HasPrefix(path, "/files/") {
		s.handleFiles(w, r)
		return
	}
	writeError(w, http.StatusNotFound, "not found")
}

func (s *server) handleFiles(w http.ResponseWriter, r *http.Request) {
	path := r.URL.Path
	if path == "/files" {
		if r.Method != http.MethodPost {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		body, err := readRequestBody(r)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid body")
			return
		}
		contentType := r.Header.Get("Content-Type")
		if contentType == "" {
			contentType = "application/octet-stream"
		}
		digest := sha256.Sum256(body)
		id := hex.EncodeToString(digest[:])
		s.fixture.mu.Lock()
		s.fixture.files[id] = storedFile{contentType: contentType, bytes: append([]byte(nil), body...)}
		s.fixture.mu.Unlock()
		writeJSON(w, http.StatusCreated, map[string]any{
			"file": map[string]any{"id": id, "size": len(body), "content_type": contentType},
		})
		return
	}
	if r.Method != http.MethodGet {
		writeError(w, http.StatusNotFound, "not found")
		return
	}
	id := strings.TrimPrefix(path, "/files/")
	if id == "" || strings.Contains(id, "/") {
		writeError(w, http.StatusNotFound, "not found")
		return
	}
	s.fixture.mu.Lock()
	file, ok := s.fixture.files[id]
	s.fixture.mu.Unlock()
	if !ok {
		writeError(w, http.StatusNotFound, "not found")
		return
	}
	w.Header().Set("Content-Type", file.contentType)
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(file.bytes)
}

func (s *server) handleConformance(w http.ResponseWriter, r *http.Request) {
	switch r.URL.Path {
	case "/__conformance/ready":
		if r.Method != http.MethodGet {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{
			"fixture_spec":     SpecVersion,
			"host":             HostName,
			"host_version":     HostVersion,
			"protocol_version": ProtocolVersion,
			"capabilities":     defaultCapabilities(),
			"seed":             Seed,
		})
	case "/__conformance/reset":
		if r.Method != http.MethodPost {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		if err := s.fixture.Reset(); err != nil {
			writeError(w, http.StatusInternalServerError, err.Error())
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{
			"ok": true, "seed": Seed, "clock": DefaultClockAt,
		})
	case "/__conformance/mail":
		if r.Method != http.MethodGet {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		writeJSON(w, http.StatusOK, s.fixture.mailRows())
	case "/__conformance/mail/clear":
		if r.Method != http.MethodPost {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"cleared": s.fixture.clearMail()})
	case "/__conformance/clock":
		if r.Method != http.MethodPost {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		raw, err := readRequestBody(r)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON: "+err.Error())
			return
		}
		value, err := decodeJSON(raw)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON: "+err.Error())
			return
		}
		now, apiErr := s.fixture.ClockUpdate(value)
		if apiErr != nil {
			writeError(w, apiErr.status, apiErr.message)
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"now": now})
	case "/__conformance/given":
		if r.Method != http.MethodPost {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		raw, err := readRequestBody(r)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON: "+err.Error())
			return
		}
		value, err := decodeJSON(raw)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON: "+err.Error())
			return
		}
		inserted, apiErr := s.fixture.ApplyGiven(value)
		if apiErr != nil {
			writeError(w, apiErr.status, apiErr.message)
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true, "inserted": inserted})
	case "/__conformance/model":
		if r.Method != http.MethodPost {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		raw, err := readRequestBody(r)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON: "+err.Error())
			return
		}
		value, err := decodeJSON(raw)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid JSON: "+err.Error())
			return
		}
		result, apiErr := s.fixture.ModelOp(value)
		if apiErr != nil {
			writeError(w, apiErr.status, apiErr.message)
			return
		}
		writeJSON(w, http.StatusOK, result)
	case "/__conformance/audit":
		if r.Method != http.MethodGet {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		writeJSON(w, http.StatusOK, s.fixture.auditEventsList())
	case "/__conformance/audit/clear":
		if r.Method != http.MethodPost {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"cleared": s.fixture.clearAudit()})
	case "/__conformance/flags":
		if r.Method != http.MethodGet {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		writeJSON(w, http.StatusOK, s.fixture.flagDefinitions())
	case "/__conformance/flags/clear":
		if r.Method != http.MethodPost {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"cleared": s.fixture.clearFlags()})
	case "/__conformance/trace":
		if r.Method != http.MethodGet {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		writeJSON(w, http.StatusOK, s.fixture.tracesList())
	case "/__conformance/trace/clear":
		if r.Method != http.MethodPost {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"cleared": s.fixture.clearTraces()})
	default:
		writeError(w, http.StatusNotFound, "not found")
	}
}
