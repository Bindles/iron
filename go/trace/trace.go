// Package trace implements the schema-1 request trace document from TRACE.md.
package trace

import (
	"encoding/json"
	"fmt"
	"math"
)

// SchemaVersion is the only trace schema this package writes and reads.
const SchemaVersion uint32 = 1

// ClockSlackMS is the allowed clock slack between an event and its parent or
// the trace total, in milliseconds.
const ClockSlackMS = 1.0

// Phase names one allowed trace event phase.
type Phase string

// The phase names from TRACE.md section 1.3.
const (
	PhaseRoute      Phase = "route"
	PhaseMiddleware Phase = "middleware"
	PhaseController Phase = "controller"
	PhaseQuery      Phase = "query"
	PhaseRender     Phase = "render"
	PhaseResponse   Phase = "response"
	PhaseJob        Phase = "job"
	PhaseMail       Phase = "mail"
	PhaseCache      Phase = "cache"
)

// Known reports whether the phase is part of the schema-1 contract.
func (p Phase) Known() bool {
	switch p {
	case PhaseRoute, PhaseMiddleware, PhaseController, PhaseQuery, PhaseRender,
		PhaseResponse, PhaseJob, PhaseMail, PhaseCache:
		return true
	}
	return false
}

// Event is one event in a trace.
type Event struct {
	ID         uint32         `json:"id"`
	Parent     *uint32        `json:"parent"`
	Phase      Phase          `json:"phase"`
	Name       string         `json:"name"`
	StartMS    float64        `json:"start_ms"`
	DurationMS float64        `json:"duration_ms"`
	Data       map[string]any `json:"data"`
}

// NewEvent creates an event with an empty data object. Trace.Push assigns the
// id when it is zero.
func NewEvent(phase Phase, name string, startMS, durationMS float64) Event {
	return Event{
		Phase:      phase,
		Name:       name,
		StartMS:    startMS,
		DurationMS: durationMS,
		Data:       map[string]any{},
	}
}

// WithID sets an explicit event id.
func (e Event) WithID(id uint32) Event {
	e.ID = id
	return e
}

// WithParent sets the containing event.
func (e Event) WithParent(parent uint32) Event {
	e.Parent = &parent
	return e
}

// WithData adds one phase-specific value.
func (e Event) WithData(key string, value any) Event {
	if e.Data == nil {
		e.Data = map[string]any{}
	}
	e.Data[key] = value
	return e
}

// Trace is one request, job or delivery with its events in start order.
type Trace struct {
	Schema    uint32  `json:"schema"`
	RequestID string  `json:"request_id"`
	Method    string  `json:"method"`
	Path      string  `json:"path"`
	Route     *string `json:"route"`
	Status    uint16  `json:"status"`
	StartedAt string  `json:"started_at"`
	TotalMS   float64 `json:"total_ms"`
	Events    []Event `json:"events"`
}

// New starts a trace with no events and no status.
func New(requestID, method, path, startedAt string) Trace {
	return Trace{
		Schema:    SchemaVersion,
		RequestID: requestID,
		Method:    method,
		Path:      path,
		StartedAt: startedAt,
		Events:    make([]Event, 0),
	}
}

// WithRoute sets the matched route pattern.
func (t Trace) WithRoute(route string) Trace {
	t.Route = &route
	return t
}

// Push appends an event and returns its id. An event with id zero gets the
// next free id; a non-zero id keeps it. Validation checks uniqueness and order.
func (t *Trace) Push(event Event) uint32 {
	if event.Data == nil {
		event.Data = map[string]any{}
	}
	if event.ID == 0 {
		var maxID uint32
		for _, existing := range t.Events {
			if existing.ID > maxID {
				maxID = existing.ID
			}
		}
		event.ID = maxID + 1
	}
	id := event.ID
	t.Events = append(t.Events, event)
	return id
}

// Finish sets the response status and total wall time.
func (t *Trace) Finish(status uint16, totalMS float64) {
	t.Status = status
	t.TotalMS = totalMS
}

// Validate checks the document against the schema-1 rules.
func (t Trace) Validate() error {
	if t.Schema != SchemaVersion {
		return fmt.Errorf("unsupported trace schema %d (want %d)", t.Schema, SchemaVersion)
	}
	if math.IsNaN(t.TotalMS) || math.IsInf(t.TotalMS, 0) {
		return fmt.Errorf("trace total_ms must be finite")
	}
	if t.TotalMS < 0 {
		return fmt.Errorf("trace total_ms must not be negative")
	}
	seen := make(map[uint32][2]float64, len(t.Events))
	var previousStart float64
	var previousID uint32
	hasPrevious := false
	for index, event := range t.Events {
		if math.IsNaN(event.StartMS) || math.IsInf(event.StartMS, 0) ||
			math.IsNaN(event.DurationMS) || math.IsInf(event.DurationMS, 0) {
			return fmt.Errorf("event %d has non-finite time", event.ID)
		}
		if event.StartMS < 0 || event.DurationMS < 0 {
			return fmt.Errorf("event %d has negative time", event.ID)
		}
		if !event.Phase.Known() {
			return fmt.Errorf("event %d has unknown phase %q", event.ID, event.Phase)
		}
		if _, duplicate := seen[event.ID]; duplicate {
			return fmt.Errorf("duplicate event id %d", event.ID)
		}
		if event.Parent != nil {
			if _, ok := seen[*event.Parent]; !ok {
				return fmt.Errorf("event %d parent %d does not appear earlier", event.ID, *event.Parent)
			}
		}
		if hasPrevious && (event.StartMS < previousStart ||
			(event.StartMS == previousStart && event.ID <= previousID)) {
			return fmt.Errorf("event %d at index %d is out of order (previous event %d)", event.ID, index, previousID)
		}
		if event.Parent != nil {
			parent := seen[*event.Parent]
			eventEnd := event.StartMS + event.DurationMS
			if event.StartMS+ClockSlackMS < parent[0] || eventEnd > parent[1]+ClockSlackMS {
				return fmt.Errorf("event %d is outside parent %d", event.ID, *event.Parent)
			}
		}
		if event.StartMS+event.DurationMS > t.TotalMS+ClockSlackMS {
			return fmt.Errorf("event %d ends after total_ms", event.ID)
		}
		seen[event.ID] = [2]float64{event.StartMS, event.StartMS + event.DurationMS}
		previousStart = event.StartMS
		previousID = event.ID
		hasPrevious = true
	}
	return nil
}

// Marshal returns compact JSON for the trace.
func (t Trace) Marshal() ([]byte, error) {
	return json.Marshal(t)
}

// Parse decodes and validates a schema-1 trace document.
func Parse(data []byte) (Trace, error) {
	var parsed Trace
	if err := json.Unmarshal(data, &parsed); err != nil {
		return Trace{}, fmt.Errorf("invalid trace JSON: %w", err)
	}
	if parsed.Events == nil {
		parsed.Events = make([]Event, 0)
	}
	if err := parsed.Validate(); err != nil {
		return Trace{}, err
	}
	return parsed, nil
}
