package host

import (
	"encoding/json"
	"net/http"
)

// JSONContentType is the response content type used by every JSON host
// response. Both runtimes return this exact value.
const JSONContentType = "application/json; charset=utf-8"

// WriteJSON writes one JSON response with the shared content type.
func WriteJSON(w http.ResponseWriter, status int, value any) {
	w.Header().Set("Content-Type", JSONContentType)
	w.WriteHeader(status)
	encoder := json.NewEncoder(w)
	encoder.SetEscapeHTML(false)
	_ = encoder.Encode(value)
}

// WriteError writes the shared JSON error shape {"error": message}.
func WriteError(w http.ResponseWriter, status int, message string) {
	WriteJSON(w, status, map[string]any{"error": message})
}

// Recorder records the status and body size written by a handler. Status is
// zero until the handler calls WriteHeader or Write.
type Recorder struct {
	http.ResponseWriter
	status int
	bytes  int
}

// NewRecorder wraps w and records its status and body size.
func NewRecorder(w http.ResponseWriter) *Recorder {
	return &Recorder{ResponseWriter: w}
}

// WriteHeader records the first response status.
func (r *Recorder) WriteHeader(status int) {
	if r.status != 0 {
		return
	}
	r.status = status
	r.ResponseWriter.WriteHeader(status)
}

// Write records an implicit 200 status when needed and counts body bytes.
func (r *Recorder) Write(data []byte) (int, error) {
	if r.status == 0 {
		r.WriteHeader(http.StatusOK)
	}
	written, err := r.ResponseWriter.Write(data)
	r.bytes += written
	return written, err
}

// Status returns the recorded status, or 0 before a handler writes.
func (r *Recorder) Status() int { return r.status }

// AddBytes records body bytes produced without writing them, such as the body
// of a HEAD fallback that was measured and discarded.
func (r *Recorder) AddBytes(count int) {
	if count > 0 {
		r.bytes += count
	}
}

// Bytes returns the number of body bytes written.
func (r *Recorder) Bytes() int { return r.bytes }
