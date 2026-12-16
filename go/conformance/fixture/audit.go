package fixture

import (
	"math"
	"net/http"
	"net/url"
	"reflect"
	"sort"
	"strconv"
	"strings"
)

type auditChange struct {
	field         string
	before        any
	beforePresent bool
	after         any
	afterPresent  bool
}

type auditEvent struct {
	id          int64
	actor       string
	action      string
	subject     string
	requestID   any
	timestampMS int64
	changes     []auditChange
}

func (e auditEvent) public() map[string]any {
	changes := make([]any, 0, len(e.changes))
	for _, change := range e.changes {
		var before any
		if change.beforePresent {
			before = change.before
		}
		var after any
		if change.afterPresent {
			after = change.after
		}
		changes = append(changes, map[string]any{
			"field":  change.field,
			"before": before,
			"after":  after,
		})
	}
	return map[string]any{
		"id":           e.id,
		"actor":        e.actor,
		"action":       e.action,
		"subject":      e.subject,
		"request_id":   e.requestID,
		"timestamp_ms": e.timestampMS,
		"changes":      changes,
	}
}

func auditDiff(before, after map[string]any) []auditChange {
	fieldSet := map[string]bool{}
	for field := range before {
		fieldSet[field] = true
	}
	for field := range after {
		fieldSet[field] = true
	}
	fields := make([]string, 0, len(fieldSet))
	for field := range fieldSet {
		fields = append(fields, field)
	}
	sort.Strings(fields)
	changes := make([]auditChange, 0)
	for _, field := range fields {
		oldValue, hadOld := before[field]
		newValue, hasNew := after[field]
		if hadOld == hasNew && (!hadOld || reflect.DeepEqual(oldValue, newValue)) {
			continue
		}
		changes = append(changes, auditChange{
			field:         field,
			before:        oldValue,
			beforePresent: hadOld,
			after:         newValue,
			afterPresent:  hasNew,
		})
	}
	return changes
}

func auditObject(raw []byte) (map[string]any, *apiError) {
	value, err := decodeJSON(raw)
	if err != nil {
		return nil, bad("invalid JSON")
	}
	object, ok := value.(map[string]any)
	if !ok {
		return nil, bad("body must be a JSON object")
	}
	return object, nil
}

// AuditHTTP handles the /audit feature routes.
func (f *Fixture) AuditHTTP(r *http.Request, body []byte) (int, any) {
	path := r.URL.Path
	if path == "/audit" {
		switch r.Method {
		case http.MethodGet:
			return f.auditList(r.URL.Query())
		case http.MethodPost:
			return f.auditRecord(r, body)
		default:
			return http.StatusNotFound, map[string]any{"error": "not found"}
		}
	}
	const prefix = "/audit/"
	if strings.HasPrefix(path, prefix) && r.Method == http.MethodPost {
		parts := strings.Split(strings.TrimPrefix(path, prefix), "/")
		if len(parts) == 2 && (parts[1] == "restore" || parts[1] == "replay") {
			return f.auditTransform(parts[0], parts[1], body)
		}
	}
	return http.StatusNotFound, map[string]any{"error": "not found"}
}

func (f *Fixture) auditList(query url.Values) (int, any) {
	for key := range query {
		if key != "subject" {
			return http.StatusBadRequest, map[string]any{"error": "unknown query parameter `" + key + "`"}
		}
	}
	subjects, filtered := query["subject"]
	f.mu.Lock()
	defer f.mu.Unlock()
	events := make([]any, 0, len(f.audit))
	for _, event := range f.audit {
		if filtered && (len(subjects) == 0 || event.subject != subjects[0]) {
			continue
		}
		events = append(events, event.public())
	}
	return http.StatusOK, map[string]any{"events": events}
}

func (f *Fixture) auditRecord(r *http.Request, body []byte) (int, any) {
	object, apiErr := auditObject(body)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	for key := range object {
		switch key {
		case "actor", "action", "subject", "before", "after":
		default:
			return apiErrorResponse(bad("unknown field `" + key + "`"))
		}
	}
	label := func(name string) (string, *apiError) {
		value, ok := object[name]
		if !ok {
			return "", bad("`" + name + "` is required")
		}
		text, ok := value.(string)
		if !ok {
			return "", bad("`" + name + "` must be a string")
		}
		return text, nil
	}
	actor, apiErr := label("actor")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	action, apiErr := label("action")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	subject, apiErr := label("subject")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if actor == "" {
		return apiErrorResponse(bad("an audit actor must not be empty"))
	}
	if action == "" {
		return apiErrorResponse(bad("an audit action must not be empty"))
	}
	if subject == "" {
		return apiErrorResponse(bad("an audit subject must not be empty"))
	}
	beforeValue, hasBefore := object["before"]
	afterValue, hasAfter := object["after"]
	if hasBefore != hasAfter {
		return apiErrorResponse(bad("`before` and `after` must be provided together"))
	}
	var changes []auditChange
	if hasBefore {
		before, ok := beforeValue.(map[string]any)
		if !ok {
			return apiErrorResponse(bad("`before` must be an object"))
		}
		after, ok := afterValue.(map[string]any)
		if !ok {
			return apiErrorResponse(bad("`after` must be an object"))
		}
		changes = auditDiff(before, after)
		for _, change := range changes {
			if change.field == "" {
				return apiErrorResponse(bad("an audit change field must not be empty"))
			}
		}
	}
	var requestID any
	if header := r.Header.Get("X-Request-Id"); header != "" {
		requestID = header
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.clock < 0 || f.clock > math.MaxInt64/1000 {
		return http.StatusInternalServerError, map[string]any{"error": "test clock is out of audit timestamp range"}
	}
	event := auditEvent{
		id:          int64(len(f.audit) + 1),
		actor:       actor,
		action:      action,
		subject:     subject,
		requestID:   requestID,
		timestampMS: f.clock * 1000,
		changes:     changes,
	}
	f.audit = append(f.audit, event)
	return http.StatusCreated, map[string]any{"event": event.public()}
}

func (f *Fixture) auditTransform(idText, transform string, body []byte) (int, any) {
	id, err := strconv.ParseInt(idText, 10, 64)
	if err != nil || id < 0 {
		return http.StatusNotFound, map[string]any{"error": "not found"}
	}
	f.mu.Lock()
	var found *auditEvent
	for index := range f.audit {
		if f.audit[index].id == id {
			copied := f.audit[index]
			found = &copied
			break
		}
	}
	f.mu.Unlock()
	if found == nil {
		return http.StatusNotFound, map[string]any{"error": "not found"}
	}
	object, apiErr := auditObject(body)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	for key := range object {
		if key != "target" {
			return apiErrorResponse(bad("unknown field `" + key + "`"))
		}
	}
	targetValue, ok := object["target"]
	if !ok {
		return apiErrorResponse(bad("`target` is required"))
	}
	targetObject, ok := targetValue.(map[string]any)
	if !ok {
		return apiErrorResponse(bad("`target` must be an object"))
	}
	target := make(map[string]any, len(targetObject))
	for key, value := range targetObject {
		target[key] = value
	}
	if transform == "restore" {
		for index := len(found.changes) - 1; index >= 0; index-- {
			change := found.changes[index]
			if change.beforePresent {
				target[change.field] = change.before
			} else {
				delete(target, change.field)
			}
		}
	} else {
		for _, change := range found.changes {
			if change.afterPresent {
				target[change.field] = change.after
			} else {
				delete(target, change.field)
			}
		}
	}
	return http.StatusOK, map[string]any{"target": target}
}

func (f *Fixture) auditEventsList() []any {
	f.mu.Lock()
	defer f.mu.Unlock()
	events := make([]any, 0, len(f.audit))
	for _, event := range f.audit {
		events = append(events, event.public())
	}
	return events
}

func (f *Fixture) clearAudit() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	cleared := len(f.audit)
	f.audit = nil
	return cleared
}
