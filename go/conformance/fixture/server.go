package fixture

import (
	"crypto/sha256"
	"encoding/hex"
	"io"
	"net/http"
	"strings"

	"github.com/Bindles/iron/go/host"
)

const maxRequestBody = 2 << 20

type server struct {
	fixture *Fixture
	router  *host.Router
}

// Handler returns the fixture HTTP handler with conformance routes enabled.
func (f *Fixture) Handler() http.Handler {
	return Handler(f, true)
}

// Handler returns the fixture HTTP handler. When enabled is false, the
// test-only routes return 404.
func Handler(f *Fixture, enabled bool) http.Handler {
	s := &server{fixture: f, router: featureRouter(f)}
	traced := host.TraceMiddleware(host.TraceConfig{
		Recorder:      f.traces,
		NextRequestID: f.nextRequestID,
		Clock: func() string {
			clock := FormatUTC(f.currentClock())
			return strings.TrimSuffix(clock, "Z") + ".000Z"
		},
		Describe: func(method, _ string, meta host.RequestMeta) host.TraceDescription {
			observedMethod := method
			if observedMethod == http.MethodHead {
				observedMethod = http.MethodGet
			}
			return traceDescription(observedMethod, meta)
		},
		Skip: func(r *http.Request) bool {
			return strings.HasPrefix(r.URL.Path, "/__conformance")
		},
	}, s.router)
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasPrefix(r.URL.Path, "/__conformance") {
			if !enabled {
				host.WriteError(w, http.StatusNotFound, "not found")
				return
			}
			s.handleConformance(w, r)
			return
		}
		traced.ServeHTTP(w, r)
	})
}

func writeJSON(w http.ResponseWriter, status int, value any) {
	host.WriteJSON(w, status, value)
}

func writeError(w http.ResponseWriter, status int, message string) {
	host.WriteError(w, status, message)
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

func serveAuthFeature(s *server, w http.ResponseWriter, r *http.Request) {
	auth, err := s.fixture.authState()
	if err != nil {
		writeError(w, http.StatusInternalServerError, err.Error())
		return
	}
	auth.ServeHTTP(s.fixture, w, r)
}

func serveJSONFeature(w http.ResponseWriter, r *http.Request, call func(*http.Request, []byte) (int, any)) {
	body, err := readRequestBody(r)
	if err != nil {
		writeError(w, http.StatusBadRequest, "invalid JSON")
		return
	}
	status, payload := call(r, body)
	writeJSON(w, status, payload)
}

func serveAuditFeature(s *server, w http.ResponseWriter, r *http.Request) {
	serveJSONFeature(w, r, s.fixture.AuditHTTP)
}

func serveFlagsFeature(s *server, w http.ResponseWriter, r *http.Request) {
	serveJSONFeature(w, r, s.fixture.FlagsHTTP)
}

func serveTenancyFeature(s *server, w http.ResponseWriter, r *http.Request) {
	serveJSONFeature(w, r, s.fixture.TenancyHTTP)
}

func servePostsFeature(s *server, w http.ResponseWriter, r *http.Request) {
	serveJSONFeature(w, r, func(r *http.Request, body []byte) (int, any) {
		return s.fixture.PostHTTP(r.Method, r.URL.Path, body)
	})
}

func serveWebhooksFeature(s *server, w http.ResponseWriter, r *http.Request) {
	serveJSONFeature(w, r, s.fixture.WebhooksHTTP)
}

func serveJobsFeature(s *server, w http.ResponseWriter, r *http.Request) {
	serveJSONFeature(w, r, s.fixture.JobsHTTP)
}

func serveMediaFeature(s *server, w http.ResponseWriter, r *http.Request) {
	serveJSONFeature(w, r, s.fixture.MediaHTTP)
}

func serveStorageFeature(s *server, w http.ResponseWriter, r *http.Request) {
	body, err := readRequestBody(r)
	if err != nil {
		writeError(w, http.StatusBadRequest, "invalid JSON")
		return
	}
	s.fixture.StorageHTTP(w, r, body)
}

func serveWebhooksTestFeature(_ *server, w http.ResponseWriter, _ *http.Request) {
	writeJSON(w, http.StatusOK, map[string]any{"received": true})
}

func serveJobsRunFeature(s *server, w http.ResponseWriter, _ *http.Request) {
	status, payload := s.fixture.JobsRun()
	writeJSON(w, status, payload)
}

func serveFilesUploadFeature(s *server, w http.ResponseWriter, r *http.Request) {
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
}

func serveFilesDownloadFeature(s *server, w http.ResponseWriter, r *http.Request) {
	id := host.Param(r, "id")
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
	case "/__conformance/jobs":
		if r.Method != http.MethodGet {
			writeError(w, http.StatusNotFound, "not found")
			return
		}
		status, payload := s.fixture.ConformanceJobs()
		writeJSON(w, status, payload)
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
	case "/__conformance/auth/confirmable":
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
		confirmable, apiErr := s.fixture.SetAuthConfirmable(value)
		if apiErr != nil {
			writeError(w, apiErr.status, apiErr.message)
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true, "confirmable": confirmable})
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
	case "/__conformance/route-check":
		s.handleRouteCheck(w, r)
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
