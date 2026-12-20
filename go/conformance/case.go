// Package conformance contains the shared conformance runner for the Go host.
//
// The case format, runner lifecycle, report shape and exit codes are defined by
// CONFORMANCE.md and the shared conformance directory. The Go runner loads the
// same case files as the iron runner and uses the same canonical case hash.
package conformance

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
)

const (
	// CaseSchemaVersion is the supported shared case schema version.
	CaseSchemaVersion = 1
	// FixtureSpecVersion is the fixture spec version this runner expects.
	FixtureSpecVersion = 10
	// DefaultClock is the clock start for cases without clock.at.
	DefaultClock = "2026-01-01T00:00:00Z"
)

// Level values from CONFORMANCE.md section 4.9.
const (
	LevelCore       = "core"
	LevelExtended   = "extended"
	LevelQuarantine = "quarantine"
)

// Case is one parsed shared case file.
type Case struct {
	Schema  int
	ID      string
	Feature string
	Level   string
	Source  string
	HasSrc  bool
	Notes   string
	HasNote bool
	Tags    []string
	Fixture string
	Clock   *Clock
	Given   *Given
	Steps   []Step
	Raw     map[string]any
}

// Clock is an optional case clock object.
type Clock struct {
	At    string
	HasAt bool
}

// ClockAt returns the case clock start or the default clock.
func (c *Case) ClockAt() string {
	if c.Clock != nil && c.Clock.HasAt {
		return c.Clock.At
	}
	return DefaultClock
}

// Given holds rows added after the default fixture seed.
type Given struct {
	Replace []string
	Records map[string][]any
}

// Step is one case step.
type Step struct {
	When    When
	Then    Then
	Capture []Capture
	Advance *uint64
}

// When is either an HTTP or model step.
type When struct {
	Kind  string
	HTTP  *HTTPWhen
	Model *ModelWhen
}

// RowsAreOrdered reports whether rows assertions compare in order.
func (w When) RowsAreOrdered() bool {
	if w.Kind != "model" || w.Model == nil {
		return false
	}
	op := w.Model.Op
	return w.Model.HasOrder && (op == "all" || op == "association")
}

// HTTPWhen is an HTTP request step.
type HTTPWhen struct {
	Method  string
	Path    string
	Headers map[string]string
	Form    map[string]string
	JSON    any
	HasJSON bool
	Body    string
	HasBody bool
	Cookies string
	HasCook bool
}

// ModelWhen is a model endpoint step.
type ModelWhen struct {
	Op         string
	Model      string
	ID         any
	HasID      bool
	Name       string
	Attributes map[string]any
	HasAttrs   bool
	Where      *Where
	Order      any
	HasOrder   bool
	Limit      *uint64
	Offset     *uint64
	Statement  string
	HasStmt    bool
	Binds      []any
	HasBinds   bool
}

// Where is a parsed where tree.
type Where struct {
	Kind  string // field, and, or, not
	Field string
	Value any
	Items []*Where
	Not   *Where
}

// Then contains the expected results of a step.
type Then struct {
	Status     *int
	Headers    map[string]string
	Body       *ThenBody
	Rows       []any
	HasRows    bool
	Row        any
	HasRow     bool
	Count      *int64
	Errors     any
	HasErrors  bool
	Mail       any
	HasMail    bool
	Jobs       any
	HasJobs    bool
	Trace      any
	HasTrace   bool
	Audit      any
	HasAudit   bool
	Flags      any
	HasFlags   bool
	Cookies    any
	HasCookies bool
	Raw        map[string]any
}

// ThenBody contains body assertions.
type ThenBody struct {
	JSON        any
	HasJSON     bool
	Text        string
	HasText     bool
	Contains    string
	HasContains bool
	HTML        string
	HasHTML     bool
	NotContains []string
	HasNot      bool
}

// Capture is one capture rule.
type Capture struct {
	Name   string
	From   string
	Match  string
	Regexp *regexp.Regexp
}

type caseError struct {
	message string
}

func (e *caseError) Error() string { return e.message }

func errCase(format string, args ...any) error {
	return &caseError{message: fmt.Sprintf(format, args...)}
}

// DecodeJSON decodes one JSON value with json.Number numbers and rejects
// trailing content.
func DecodeJSON(data []byte) (any, error) {
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.UseNumber()
	var value any
	if err := decoder.Decode(&value); err != nil {
		return nil, err
	}
	var extra any
	if err := decoder.Decode(&extra); err != io.EOF {
		if err == nil {
			return nil, errors.New("trailing content after JSON value")
		}
		return nil, err
	}
	return value, nil
}

// ParseCase parses and validates one case document.
func ParseCase(value any) (*Case, error) {
	object, err := expectObject(value, "case")
	if err != nil {
		return nil, err
	}
	if err := checkUnknown(object, []string{
		"schema", "id", "feature", "level", "source", "notes", "tags", "fixture", "clock", "given", "steps",
	}, "case"); err != nil {
		return nil, err
	}
	schemaValue, err := requireField(object, "schema", "case")
	if err != nil {
		return nil, err
	}
	schemaNumber, ok := asUint64(schemaValue)
	if !ok {
		return nil, errCase("case.schema: must be the integer 1")
	}
	if schemaNumber != CaseSchemaVersion {
		return nil, errCase("case.schema: unsupported schema %d (expected %d)", schemaNumber, CaseSchemaVersion)
	}
	id, err := requireString(object, "id", "case")
	if err != nil {
		return nil, err
	}
	if !validCaseID(id) {
		return nil, errCase("case.id: `%s` must be a dotted feature.case_name using letters, digits, `_`, `-` or `.`", id)
	}
	feature, err := requireString(object, "feature", "case")
	if err != nil {
		return nil, err
	}
	if strings.TrimSpace(feature) == "" {
		return nil, errCase("case.feature: must not be empty")
	}
	level, err := requireString(object, "level", "case")
	if err != nil {
		return nil, err
	}
	if level != LevelCore && level != LevelExtended && level != LevelQuarantine {
		return nil, errCase("case.level: unknown level `%s` (expected core, extended or quarantine)", level)
	}
	source, hasSource, err := optionalString(object, "source", "case")
	if err != nil {
		return nil, err
	}
	notes, hasNotes, err := optionalString(object, "notes", "case")
	if err != nil {
		return nil, err
	}
	tags, err := parseTags(object["tags"])
	if err != nil {
		return nil, err
	}
	fixture, hasFixture, err := optionalString(object, "fixture", "case")
	if err != nil {
		return nil, err
	}
	if !hasFixture {
		fixture = "default"
	}
	if strings.TrimSpace(fixture) == "" {
		return nil, errCase("case.fixture: must not be empty")
	}
	var clock *Clock
	if rawClock, ok := object["clock"]; ok {
		clock, err = parseClock(rawClock, "case.clock")
		if err != nil {
			return nil, err
		}
	}
	var given *Given
	if rawGiven, ok := object["given"]; ok {
		given, err = parseGiven(rawGiven, "case.given")
		if err != nil {
			return nil, err
		}
	}
	stepsValue, err := requireField(object, "steps", "case")
	if err != nil {
		return nil, err
	}
	stepsArray, ok := stepsValue.([]any)
	if !ok {
		return nil, errCase("case.steps: must be an array")
	}
	if len(stepsArray) == 0 {
		return nil, errCase("case.steps: must have at least one step")
	}
	steps := make([]Step, 0, len(stepsArray))
	for index, stepValue := range stepsArray {
		step, err := parseStep(stepValue, fmt.Sprintf("case.steps[%d]", index), level, notes, hasNotes)
		if err != nil {
			return nil, err
		}
		steps = append(steps, step)
	}
	return &Case{
		Schema: CaseSchemaVersion, ID: id, Feature: feature, Level: level,
		Source: source, HasSrc: hasSource, Notes: notes, HasNote: hasNotes,
		Tags: tags, Fixture: fixture, Clock: clock, Given: given, Steps: steps, Raw: object,
	}, nil
}

func parseTags(value any) ([]string, error) {
	if value == nil {
		return []string{}, nil
	}
	items, ok := value.([]any)
	if !ok {
		return nil, errCase("case.tags: must be an array of strings")
	}
	tags := make([]string, 0, len(items))
	for index, item := range items {
		text, ok := item.(string)
		if !ok {
			return nil, errCase("case.tags[%d]: must be a string", index)
		}
		tags = append(tags, text)
	}
	return tags, nil
}

func parseClock(value any, context string) (*Clock, error) {
	object, err := expectObject(value, context)
	if err != nil {
		return nil, err
	}
	if err := checkUnknown(object, []string{"at"}, context); err != nil {
		return nil, err
	}
	clock := &Clock{}
	if atValue, ok := object["at"]; ok {
		text, ok := atValue.(string)
		if !ok {
			return nil, errCase("%s.at: must be an ISO 8601 UTC string", context)
		}
		if !isoUTCRegexp.MatchString(text) {
			return nil, errCase("%s.at: `%s` is not an ISO 8601 UTC timestamp", context, text)
		}
		clock.At = text
		clock.HasAt = true
	}
	return clock, nil
}

var isoUTCRegexp = regexp.MustCompile(`^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,9})?Z$`)

func parseGiven(value any, context string) (*Given, error) {
	object, err := expectObject(value, context)
	if err != nil {
		return nil, err
	}
	if err := checkUnknown(object, []string{"records", "replace"}, context); err != nil {
		return nil, err
	}
	given := &Given{Records: map[string][]any{}}
	if recordsValue, ok := object["records"]; ok {
		tableMap, err := expectObject(recordsValue, context+".records")
		if err != nil {
			return nil, err
		}
		for table, rows := range tableMap {
			if strings.TrimSpace(table) == "" {
				return nil, errCase("%s.records: table name must not be empty", context)
			}
			if err := mergeRows(given.Records, table, rows, context+".records."+table); err != nil {
				return nil, err
			}
		}
	}
	if replaceValue, ok := object["replace"]; ok {
		switch typed := replaceValue.(type) {
		case []any:
			for index, item := range typed {
				table, ok := item.(string)
				if !ok || strings.TrimSpace(table) == "" {
					return nil, errCase("%s.replace[%d]: must be a non-empty table name", context, index)
				}
				given.Replace = append(given.Replace, table)
			}
		case map[string]any:
			for table, rows := range typed {
				if strings.TrimSpace(table) == "" {
					return nil, errCase("%s.replace: table name must not be empty", context)
				}
				given.Replace = append(given.Replace, table)
				if err := mergeRows(given.Records, table, rows, context+".replace."+table); err != nil {
					return nil, err
				}
			}
		default:
			return nil, errCase("%s.replace: must be an array of table names or an object of rows", context)
		}
	}
	return given, nil
}

func mergeRows(records map[string][]any, table string, rowsValue any, context string) error {
	items, ok := rowsValue.([]any)
	if !ok {
		return errCase("%s: must be an array of rows", context)
	}
	parsed := make([]any, 0, len(items))
	for index, row := range items {
		if _, ok := row.(map[string]any); !ok {
			return errCase("%s[%d]: row must be an object", context, index)
		}
		parsed = append(parsed, row)
	}
	records[table] = append(records[table], parsed...)
	return nil
}

func parseStep(value any, context, level, notes string, hasNotes bool) (Step, error) {
	object, err := expectObject(value, context)
	if err != nil {
		return Step{}, err
	}
	if err := checkUnknown(object, []string{"when", "then", "capture", "advance"}, context); err != nil {
		return Step{}, err
	}
	whenValue, err := requireField(object, "when", context)
	if err != nil {
		return Step{}, err
	}
	thenValue, err := requireField(object, "then", context)
	if err != nil {
		return Step{}, err
	}
	when, err := parseWhen(whenValue, context+".when", level, notes, hasNotes)
	if err != nil {
		return Step{}, err
	}
	then, err := parseThen(thenValue, context+".then")
	if err != nil {
		return Step{}, err
	}
	var captures []Capture
	if captureValue, ok := object["capture"]; ok {
		captures, err = parseCapture(captureValue, context+".capture")
		if err != nil {
			return Step{}, err
		}
	}
	var advance *uint64
	if advanceValue, ok := object["advance"]; ok {
		number, ok := asUint64(advanceValue)
		if !ok {
			return Step{}, errCase("%s.advance: must be a non-negative integer number of seconds", context)
		}
		advance = &number
	}
	return Step{When: when, Then: then, Capture: captures, Advance: advance}, nil
}

func parseWhen(value any, context, level, notes string, hasNotes bool) (When, error) {
	object, err := expectObject(value, context)
	if err != nil {
		return When{}, err
	}
	kind, err := requireString(object, "kind", context)
	if err != nil {
		return When{}, err
	}
	switch kind {
	case "http":
		httpWhen, err := parseHTTPWhen(object, context)
		if err != nil {
			return When{}, err
		}
		return When{Kind: "http", HTTP: httpWhen}, nil
	case "model":
		modelWhen, err := parseModelWhen(object, context, level, notes, hasNotes)
		if err != nil {
			return When{}, err
		}
		return When{Kind: "model", Model: modelWhen}, nil
	default:
		return When{}, errCase("%s.kind: unknown kind `%s` (expected `http` or `model`)", context, kind)
	}
}

func parseHTTPWhen(object map[string]any, context string) (*HTTPWhen, error) {
	if err := checkUnknown(object, []string{"kind", "method", "path", "headers", "form", "json", "body", "cookies"}, context); err != nil {
		return nil, err
	}
	method, err := requireString(object, "method", context)
	if err != nil {
		return nil, err
	}
	if method == "" || strings.ContainsAny(method, " \t\r\n") {
		return nil, errCase("%s.method: must be a non-empty HTTP method", context)
	}
	path, err := requireString(object, "path", context)
	if err != nil {
		return nil, err
	}
	if !strings.HasPrefix(path, "/") {
		return nil, errCase("%s.path: must start with `/`", context)
	}
	httpWhen := &HTTPWhen{Method: method, Path: path, Headers: map[string]string{}, Form: map[string]string{}}
	if value, ok := object["headers"]; ok {
		httpWhen.Headers, err = parseStringMap(value, context+".headers", false)
		if err != nil {
			return nil, err
		}
	}
	if value, ok := object["form"]; ok {
		httpWhen.Form, err = parseStringMap(value, context+".form", true)
		if err != nil {
			return nil, err
		}
	}
	if value, ok := object["json"]; ok {
		httpWhen.JSON = value
		httpWhen.HasJSON = true
	}
	if httpWhen.Body, httpWhen.HasBody, err = optionalString(object, "body", context); err != nil {
		return nil, err
	}
	if httpWhen.Cookies, httpWhen.HasCook, err = optionalString(object, "cookies", context); err != nil {
		return nil, err
	}
	return httpWhen, nil
}

func parseModelWhen(object map[string]any, context, level, notes string, hasNotes bool) (*ModelWhen, error) {
	op, err := requireString(object, "op", context)
	if err != nil {
		return nil, err
	}
	var allowed []string
	switch op {
	case "find":
		allowed = []string{"kind", "op", "model", "id"}
	case "all":
		allowed = []string{"kind", "op", "model", "where", "order", "limit", "offset"}
	case "count":
		allowed = []string{"kind", "op", "model", "where"}
	case "association":
		allowed = []string{"kind", "op", "model", "id", "name", "where", "order"}
	case "save":
		allowed = []string{"kind", "op", "model", "attributes"}
	case "update":
		allowed = []string{"kind", "op", "model", "id", "attributes"}
	case "destroy":
		allowed = []string{"kind", "op", "model", "id"}
	case "sql":
		allowed = []string{"kind", "op", "statement", "binds"}
	default:
		return nil, errCase("%s.op: unknown model op `%s`", context, op)
	}
	if err := checkUnknown(object, allowed, context); err != nil {
		return nil, err
	}
	if op == "sql" {
		if level != LevelExtended {
			return nil, errCase("%s: `sql` steps are allowed only at extended level", context)
		}
		if !hasNotes || strings.TrimSpace(notes) == "" {
			return nil, errCase("%s: a `sql` step needs a case `notes` entry explaining why the contract cannot express the operation", context)
		}
	}
	model := &ModelWhen{Op: op}
	if op != "sql" {
		model.Model, err = requireString(object, "model", context)
		if err != nil {
			return nil, err
		}
		if strings.TrimSpace(model.Model) == "" {
			return nil, errCase("%s.model: must not be empty", context)
		}
	}
	switch op {
	case "find", "destroy":
		idValue, err := requireField(object, "id", context)
		if err != nil {
			return nil, err
		}
		if err := parseModelID(idValue, context+".id"); err != nil {
			return nil, err
		}
		model.ID = idValue
		model.HasID = true
	case "all":
		if model.Where, err = parseOptionalWhere(object, context); err != nil {
			return nil, err
		}
		if model.Order, model.HasOrder, err = parseOptionalOrder(object, context); err != nil {
			return nil, err
		}
		if model.Limit, err = parseOptionalUint(object, "limit", context); err != nil {
			return nil, err
		}
		if model.Offset, err = parseOptionalUint(object, "offset", context); err != nil {
			return nil, err
		}
	case "count":
		if model.Where, err = parseOptionalWhere(object, context); err != nil {
			return nil, err
		}
	case "association":
		idValue, err := requireField(object, "id", context)
		if err != nil {
			return nil, err
		}
		if err := parseModelID(idValue, context+".id"); err != nil {
			return nil, err
		}
		model.ID = idValue
		model.HasID = true
		model.Name, err = requireString(object, "name", context)
		if err != nil {
			return nil, err
		}
		if strings.TrimSpace(model.Name) == "" {
			return nil, errCase("%s.name: must not be empty", context)
		}
		if model.Where, err = parseOptionalWhere(object, context); err != nil {
			return nil, err
		}
		if model.Order, model.HasOrder, err = parseOptionalOrder(object, context); err != nil {
			return nil, err
		}
	case "save":
		attrsValue, err := requireField(object, "attributes", context)
		if err != nil {
			return nil, err
		}
		attrs, ok := attrsValue.(map[string]any)
		if !ok {
			return nil, errCase("%s.attributes: must be an object", context)
		}
		model.Attributes = attrs
		model.HasAttrs = true
	case "update":
		idValue, err := requireField(object, "id", context)
		if err != nil {
			return nil, err
		}
		if err := parseModelID(idValue, context+".id"); err != nil {
			return nil, err
		}
		model.ID = idValue
		model.HasID = true
		attrsValue, err := requireField(object, "attributes", context)
		if err != nil {
			return nil, err
		}
		attrs, ok := attrsValue.(map[string]any)
		if !ok {
			return nil, errCase("%s.attributes: must be an object", context)
		}
		model.Attributes = attrs
		model.HasAttrs = true
	case "sql":
		model.Statement, err = requireString(object, "statement", context)
		if err != nil {
			return nil, err
		}
		if strings.TrimSpace(model.Statement) == "" {
			return nil, errCase("%s.statement: must not be empty", context)
		}
		model.HasStmt = true
		if bindsValue, ok := object["binds"]; ok {
			binds, ok := bindsValue.([]any)
			if !ok {
				return nil, errCase("%s.binds: must be an array", context)
			}
			model.Binds = binds
			model.HasBinds = true
		}
	}
	return model, nil
}

func parseModelID(value any, context string) error {
	switch typed := value.(type) {
	case string:
		if typed != "" {
			return nil
		}
	case json.Number:
		if _, ok := asInt64(typed); ok {
			return nil
		}
	case int, int64, uint64:
		return nil
	}
	return errCase("%s: must be a non-empty string or an integer", context)
}

func parseOptionalWhere(object map[string]any, context string) (*Where, error) {
	value, ok := object["where"]
	if !ok {
		return nil, nil
	}
	return parseWhere(value, context+".where")
}

func parseWhere(value any, context string) (*Where, error) {
	object, err := expectObject(value, context)
	if err != nil {
		return nil, err
	}
	if len(object) == 0 {
		return nil, errCase("%s: where object must have one key", context)
	}
	if len(object) != 1 {
		return nil, errCase("%s: where object must have exactly one key (use `and` or `or` for more)", context)
	}
	for key, operand := range object {
		switch key {
		case "and", "or":
			items, ok := operand.([]any)
			if !ok || len(items) == 0 {
				return nil, errCase("%s.%s: must be a non-empty array of where objects", context, key)
			}
			parsed := make([]*Where, 0, len(items))
			for index, item := range items {
				child, err := parseWhere(item, fmt.Sprintf("%s.%s[%d]", context, key, index))
				if err != nil {
					return nil, err
				}
				parsed = append(parsed, child)
			}
			return &Where{Kind: key, Items: parsed}, nil
		case "not":
			child, err := parseWhere(operand, context+".not")
			if err != nil {
				return nil, err
			}
			return &Where{Kind: "not", Not: child}, nil
		default:
			if key == "" {
				return nil, errCase("%s: where field name must not be empty", context)
			}
			if _, isObject := operand.(map[string]any); isObject {
				return nil, errCase("%s.%s: equality value must not be an object", context, key)
			}
			return &Where{Kind: "field", Field: key, Value: operand}, nil
		}
	}
	return nil, errCase("%s: where object must have one key", context)
}

func parseOptionalOrder(object map[string]any, context string) (any, bool, error) {
	value, ok := object["order"]
	if !ok {
		return nil, false, nil
	}
	switch typed := value.(type) {
	case string:
		if strings.TrimSpace(typed) != "" {
			return value, true, nil
		}
	case []any:
		if len(typed) > 0 {
			valid := true
			for _, item := range typed {
				text, ok := item.(string)
				if !ok || strings.TrimSpace(text) == "" {
					valid = false
					break
				}
			}
			if valid {
				return value, true, nil
			}
		}
	}
	return nil, false, errCase("%s.order: must be a non-empty field name or an array of field names", context)
}

func parseOptionalUint(object map[string]any, key, context string) (*uint64, error) {
	value, ok := object[key]
	if !ok {
		return nil, nil
	}
	number, ok := asUint64(value)
	if !ok {
		return nil, errCase("%s.%s: must be a non-negative integer", context, key)
	}
	return &number, nil
}

func parseThen(value any, context string) (Then, error) {
	object, err := expectObject(value, context)
	if err != nil {
		return Then{}, err
	}
	if err := checkUnknown(object, []string{
		"status", "headers", "body", "rows", "row", "count", "errors", "mail", "jobs", "trace", "audit", "flags", "cookies",
	}, context); err != nil {
		return Then{}, err
	}
	then := Then{Raw: object}
	assertions := 0
	if value, ok := object["status"]; ok {
		status, ok := asInt64(value)
		if !ok {
			return Then{}, errCase("%s.status: must be an integer HTTP status", context)
		}
		if status < 100 || status > 599 {
			return Then{}, errCase("%s.status: %d is not an HTTP status", context, status)
		}
		statusInt := int(status)
		then.Status = &statusInt
		assertions++
	}
	if value, ok := object["headers"]; ok {
		then.Headers, err = parseStringMap(value, context+".headers", false)
		if err != nil {
			return Then{}, err
		}
		assertions++
	}
	if value, ok := object["body"]; ok {
		then.Body, err = parseThenBody(value, context+".body")
		if err != nil {
			return Then{}, err
		}
		assertions++
	}
	if value, ok := object["rows"]; ok {
		rows, ok := value.([]any)
		if !ok {
			return Then{}, errCase("%s.rows: must be an array", context)
		}
		then.Rows = rows
		then.HasRows = true
		assertions++
	}
	if value, ok := object["row"]; ok {
		then.Row = value
		then.HasRow = true
		assertions++
	}
	if value, ok := object["count"]; ok {
		count, ok := asInt64(value)
		if !ok || count < 0 {
			return Then{}, errCase("%s.count: must be a non-negative integer", context)
		}
		then.Count = &count
		assertions++
	}
	for _, key := range []string{"errors", "mail", "jobs", "trace", "audit", "flags", "cookies"} {
		value, ok := object[key]
		if !ok {
			continue
		}
		expectArray := key == "mail" || key == "trace" || key == "audit" || key == "flags"
		if expectArray {
			if _, ok := value.([]any); !ok {
				return Then{}, errCase("%s.%s: must be an array", context, key)
			}
		} else {
			if _, ok := value.(map[string]any); !ok {
				return Then{}, errCase("%s.%s: must be an object", context, key)
			}
		}
		switch key {
		case "errors":
			then.Errors, then.HasErrors = value, true
		case "mail":
			then.Mail, then.HasMail = value, true
		case "jobs":
			then.Jobs, then.HasJobs = value, true
		case "trace":
			then.Trace, then.HasTrace = value, true
		case "audit":
			then.Audit, then.HasAudit = value, true
		case "flags":
			then.Flags, then.HasFlags = value, true
		case "cookies":
			then.Cookies, then.HasCookies = value, true
		}
		assertions++
	}
	if assertions == 0 {
		return Then{}, errCase("%s: at least one expected result is required", context)
	}
	return then, nil
}

func parseThenBody(value any, context string) (*ThenBody, error) {
	object, err := expectObject(value, context)
	if err != nil {
		return nil, err
	}
	if err := checkUnknown(object, []string{"json", "text", "contains", "html", "not_contains"}, context); err != nil {
		return nil, err
	}
	body := &ThenBody{}
	if jsonValue, ok := object["json"]; ok {
		body.JSON = jsonValue
		body.HasJSON = true
	}
	if body.Text, body.HasText, err = optionalString(object, "text", context); err != nil {
		return nil, err
	}
	if body.Contains, body.HasContains, err = optionalString(object, "contains", context); err != nil {
		return nil, err
	}
	if body.HTML, body.HasHTML, err = optionalString(object, "html", context); err != nil {
		return nil, err
	}
	if notValue, ok := object["not_contains"]; ok {
		items, ok := notValue.([]any)
		if !ok || len(items) == 0 {
			return nil, errCase("%s.not_contains: must be a non-empty array of strings", context)
		}
		needles := make([]string, 0, len(items))
		for index, item := range items {
			needle, ok := item.(string)
			if !ok || needle == "" {
				return nil, errCase("%s.not_contains[%d]: must be a non-empty string", context, index)
			}
			needles = append(needles, needle)
		}
		body.NotContains = needles
		body.HasNot = true
	}
	if !body.HasJSON && !body.HasText && !body.HasContains && !body.HasHTML && !body.HasNot {
		return nil, errCase("%s: at least one of json, text, contains, html or not_contains is required", context)
	}
	return body, nil
}

func parseCapture(value any, context string) ([]Capture, error) {
	object, err := expectObject(value, context)
	if err != nil {
		return nil, err
	}
	if len(object) == 0 {
		return nil, errCase("%s: must have at least one capture", context)
	}
	names := make([]string, 0, len(object))
	for name := range object {
		names = append(names, name)
	}
	sort.Strings(names)
	captures := make([]Capture, 0, len(names))
	for _, name := range names {
		if !ValidCaptureName(name) {
			return nil, errCase("%s: invalid capture name `%s`", context, name)
		}
		specContext := context + "." + name
		spec, err := expectObject(object[name], specContext)
		if err != nil {
			return nil, err
		}
		if err := checkUnknown(spec, []string{"from", "match"}, specContext); err != nil {
			return nil, err
		}
		from, err := requireString(spec, "from", specContext)
		if err != nil {
			return nil, err
		}
		if from == "" || strings.Contains(from, "..") || strings.HasPrefix(from, ".") || strings.HasSuffix(from, ".") {
			return nil, errCase("%s.from: must be a non-empty dotted path", specContext)
		}
		pattern, err := requireString(spec, "match", specContext)
		if err != nil {
			return nil, err
		}
		compiled, err := regexp.Compile(pattern)
		if err != nil {
			return nil, errCase("%s.match: invalid regex: %v", specContext, err)
		}
		groups := compiled.NumSubexp()
		if groups != 1 {
			return nil, errCase("%s.match: must have exactly one capture group (found %d)", specContext, groups)
		}
		captures = append(captures, Capture{Name: name, From: from, Match: pattern, Regexp: compiled})
	}
	return captures, nil
}

func parseStringMap(value any, context string, allowScalars bool) (map[string]string, error) {
	object, err := expectObject(value, context)
	if err != nil {
		return nil, err
	}
	result := make(map[string]string, len(object))
	for key, item := range object {
		switch typed := item.(type) {
		case string:
			result[key] = typed
		case json.Number:
			if !allowScalars {
				return nil, errCase("%s.%s: must be a string", context, key)
			}
			result[key] = typed.String()
		case bool:
			if !allowScalars {
				return nil, errCase("%s.%s: must be a string", context, key)
			}
			result[key] = strconv.FormatBool(typed)
		default:
			if allowScalars {
				return nil, errCase("%s.%s: must be a string, number or boolean", context, key)
			}
			return nil, errCase("%s.%s: must be a string", context, key)
		}
	}
	return result, nil
}

func expectObject(value any, context string) (map[string]any, error) {
	object, ok := value.(map[string]any)
	if !ok {
		return nil, errCase("%s: must be an object", context)
	}
	return object, nil
}

func checkUnknown(object map[string]any, allowed []string, context string) error {
	allowedSet := make(map[string]bool, len(allowed))
	for _, key := range allowed {
		allowedSet[key] = true
	}
	keys := make([]string, 0, len(object))
	for key := range object {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	for _, key := range keys {
		if strings.HasPrefix(key, "x-") {
			continue
		}
		if !allowedSet[key] {
			return errCase("%s: unknown field `%s`", context, key)
		}
	}
	return nil
}

func requireField(object map[string]any, key, context string) (any, error) {
	value, ok := object[key]
	if !ok {
		return nil, errCase("%s.%s: missing required field", context, key)
	}
	return value, nil
}

func requireString(object map[string]any, key, context string) (string, error) {
	value, err := requireField(object, key, context)
	if err != nil {
		return "", err
	}
	text, ok := value.(string)
	if !ok {
		return "", errCase("%s.%s: must be a string", context, key)
	}
	return text, nil
}

func optionalString(object map[string]any, key, context string) (string, bool, error) {
	value, ok := object[key]
	if !ok {
		return "", false, nil
	}
	text, ok := value.(string)
	if !ok {
		return "", false, errCase("%s.%s: must be a string", context, key)
	}
	return text, true, nil
}

func validCaseID(id string) bool {
	if id == "" || !strings.Contains(id, ".") {
		return false
	}
	for _, segment := range strings.Split(id, ".") {
		if segment == "" {
			return false
		}
	}
	for _, char := range id {
		ok := (char >= 'a' && char <= 'z') || (char >= 'A' && char <= 'Z') ||
			(char >= '0' && char <= '9') || char == '_' || char == '-' || char == '.'
		if !ok {
			return false
		}
	}
	return true
}

// ValidCaptureName reports whether name is a valid capture name.
func ValidCaptureName(name string) bool {
	if name == "" {
		return false
	}
	for index, char := range name {
		if index == 0 {
			if !((char >= 'a' && char <= 'z') || (char >= 'A' && char <= 'Z') || char == '_') {
				return false
			}
			continue
		}
		ok := (char >= 'a' && char <= 'z') || (char >= 'A' && char <= 'Z') ||
			(char >= '0' && char <= '9') || char == '_' || char == '-' || char == '.'
		if !ok {
			return false
		}
	}
	return true
}

func asUint64(value any) (uint64, bool) {
	switch typed := value.(type) {
	case json.Number:
		if number, err := strconv.ParseUint(typed.String(), 10, 64); err == nil {
			return number, true
		}
	case int:
		if typed >= 0 {
			return uint64(typed), true
		}
	case int64:
		if typed >= 0 {
			return uint64(typed), true
		}
	case uint64:
		return typed, true
	case float64:
		if typed >= 0 && typed == float64(uint64(typed)) {
			return uint64(typed), true
		}
	}
	return 0, false
}

func asInt64(value any) (int64, bool) {
	switch typed := value.(type) {
	case json.Number:
		text := typed.String()
		if strings.ContainsAny(text, ".eE") {
			return 0, false
		}
		number, err := strconv.ParseInt(text, 10, 64)
		return number, err == nil
	case int:
		return int64(typed), true
	case int64:
		return typed, true
	case uint64:
		if typed <= uint64(^uint64(0)>>1) {
			return int64(typed), true
		}
	case float64:
		if typed == float64(int64(typed)) {
			return int64(typed), true
		}
	}
	return 0, false
}

// CanonicalJSON returns compact JSON with sorted object keys.
func CanonicalJSON(value any) string {
	var buffer bytes.Buffer
	if err := writeCanonical(&buffer, value); err != nil {
		return "null"
	}
	return buffer.String()
}

func writeCanonical(buffer *bytes.Buffer, value any) error {
	switch typed := value.(type) {
	case nil:
		buffer.WriteString("null")
	case bool:
		if typed {
			buffer.WriteString("true")
		} else {
			buffer.WriteString("false")
		}
	case string:
		var stringBuffer bytes.Buffer
		encoder := json.NewEncoder(&stringBuffer)
		encoder.SetEscapeHTML(false)
		if err := encoder.Encode(typed); err != nil {
			return err
		}
		buffer.WriteString(strings.TrimSuffix(stringBuffer.String(), "\n"))
	case json.Number:
		buffer.WriteString(typed.String())
	case float64:
		buffer.WriteString(strconv.FormatFloat(typed, 'f', -1, 64))
	case int:
		buffer.WriteString(strconv.Itoa(typed))
	case int64:
		buffer.WriteString(strconv.FormatInt(typed, 10))
	case uint64:
		buffer.WriteString(strconv.FormatUint(typed, 10))
	case []any:
		buffer.WriteByte('[')
		for index, item := range typed {
			if index > 0 {
				buffer.WriteByte(',')
			}
			if err := writeCanonical(buffer, item); err != nil {
				return err
			}
		}
		buffer.WriteByte(']')
	case map[string]any:
		keys := make([]string, 0, len(typed))
		for key := range typed {
			keys = append(keys, key)
		}
		sort.Strings(keys)
		buffer.WriteByte('{')
		for index, key := range keys {
			if index > 0 {
				buffer.WriteByte(',')
			}
			if err := writeCanonical(buffer, key); err != nil {
				return err
			}
			buffer.WriteByte(':')
			if err := writeCanonical(buffer, typed[key]); err != nil {
				return err
			}
		}
		buffer.WriteByte('}')
	default:
		encoded, err := json.Marshal(typed)
		if err != nil {
			return err
		}
		decoded, err := DecodeJSON(encoded)
		if err != nil {
			return err
		}
		return writeCanonical(buffer, decoded)
	}
	return nil
}

// HashCase returns the SHA-256 of one case's canonical JSON.
func HashCase(c *Case) string {
	digest := sha256.Sum256([]byte(CanonicalJSON(c.Raw)))
	return hex.EncodeToString(digest[:])
}

// HashCases returns the SHA-256 of all cases sorted by case id.
func HashCases(cases []*Case) string {
	sorted := append([]*Case(nil), cases...)
	sort.Slice(sorted, func(left, right int) bool { return sorted[left].ID < sorted[right].ID })
	documents := make([]any, 0, len(sorted))
	for _, item := range sorted {
		documents = append(documents, item.Raw)
	}
	digest := sha256.Sum256([]byte(CanonicalJSON(documents)))
	return hex.EncodeToString(digest[:])
}

// LoadCasesDir loads every .json case below directory in sorted path order.
func LoadCasesDir(directory string) ([]*Case, error) {
	info, err := os.Stat(directory)
	if err != nil {
		return nil, fmt.Errorf("cannot read cases directory `%s`: %v", directory, err)
	}
	if !info.IsDir() {
		return nil, fmt.Errorf("cases path `%s` is not a directory", directory)
	}
	var files []string
	err = filepath.WalkDir(directory, func(path string, entry os.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if entry.IsDir() {
			return nil
		}
		if strings.EqualFold(filepath.Ext(path), ".json") {
			files = append(files, path)
		}
		return nil
	})
	if err != nil {
		return nil, fmt.Errorf("read directory failed: %v", err)
	}
	sort.Strings(files)
	cases := make([]*Case, 0, len(files))
	seen := map[string]bool{}
	for _, path := range files {
		data, err := os.ReadFile(path)
		if err != nil {
			return nil, fmt.Errorf("%s: read failed: %v", path, err)
		}
		value, err := DecodeJSON(data)
		if err != nil {
			return nil, fmt.Errorf("%s: invalid JSON: %v", path, err)
		}
		parsed, err := ParseCase(value)
		if err != nil {
			return nil, fmt.Errorf("%s: %v", path, err)
		}
		if seen[parsed.ID] {
			return nil, fmt.Errorf("%s: duplicate case id `%s`", path, parsed.ID)
		}
		seen[parsed.ID] = true
		cases = append(cases, parsed)
	}
	return cases, nil
}
