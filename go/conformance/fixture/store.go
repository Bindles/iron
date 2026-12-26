package fixture

import (
	"encoding/json"
	"fmt"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"sync"
	"unicode"

	"github.com/Bindles/iron/go/host"
)

// Fixture is one in-memory fixture instance with a test clock, tables and auth
// state. HTTP handlers serialize access through its mutex.
type Fixture struct {
	mu              sync.Mutex
	clock           int64
	data            map[string][]map[string]any
	files           map[string]storedFile
	audit           []auditEvent
	flags           map[string]flagDefinition
	tenants         map[string]tenantDef
	tenantItems     map[string]map[string]string
	media           mediaState
	storage         storageState
	webhooks        webhookState
	jobs            jobsState
	traces          *host.TraceRecorder
	traceSeq        int64
	usersGeneration uint64
	authConfirmable bool
	authMu          sync.RWMutex
	auth            *authState
}

// storedFile is one in-memory upload from POST /files.
type storedFile struct {
	contentType string
	bytes       []byte
}

type pendingRow struct {
	table *TableDef
	row   map[string]any
}

// apiError is an HTTP error from the fixture endpoints.
type apiError struct {
	status  int
	message string
}

func (e *apiError) Error() string { return e.message }

func bad(message string) *apiError {
	return &apiError{status: 400, message: message}
}

func internal(message string) *apiError {
	return &apiError{status: 500, message: message}
}

func apiErrorResponse(apiErr *apiError) (int, any) {
	return apiErr.status, map[string]any{"error": apiErr.message}
}

// New returns a fixture reset to the default seed and clock.
func New() (*Fixture, error) {
	f := &Fixture{
		data:   map[string][]map[string]any{},
		traces: host.NewTraceRecorder(host.DefaultTraceRingSize),
	}
	if err := f.Reset(); err != nil {
		return nil, err
	}
	return f, nil
}

// Reset restores the default seed, clock and a fresh auth service.
func (f *Fixture) Reset() error {
	f.mu.Lock()
	f.clock = mustParseUTC(DefaultClockAt)
	f.authConfirmable = AuthConfirmable
	f.data = map[string][]map[string]any{}
	f.files = map[string]storedFile{}
	f.audit = nil
	f.flags = map[string]flagDefinition{}
	f.tenants = map[string]tenantDef{}
	f.tenantItems = map[string]map[string]string{}
	f.media.reset()
	if err := f.storage.reset(); err != nil {
		f.mu.Unlock()
		return err
	}
	f.webhooks.reset()
	f.jobs.reset()
	if f.traces == nil {
		f.traces = host.NewTraceRecorder(host.DefaultTraceRingSize)
	}
	f.traces.Reset()
	f.traceSeq = 0
	seedValue, err := decodeJSON([]byte(seedRowsJSON))
	if err != nil {
		f.mu.Unlock()
		return fmt.Errorf("seed rows: %v", err)
	}
	seed, _ := seedValue.(map[string]any)
	clockString := FormatUTC(f.clock)
	for index := range tables {
		table := &tables[index]
		rowsValue, ok := seed[table.Name]
		if !ok {
			continue
		}
		rows, _ := rowsValue.([]any)
		for _, rowValue := range rows {
			raw, _ := rowValue.(map[string]any)
			row, buildErr := buildGivenRow(table, raw, clockString)
			if buildErr != nil {
				f.mu.Unlock()
				return fmt.Errorf("seed row for `%s`: %s", table.Name, buildErr.Error())
			}
			f.insertRowLocked(table, row)
		}
	}
	f.usersGeneration++
	f.mu.Unlock()

	auth, err := newAuthState(f)
	if err != nil {
		return err
	}
	f.authMu.Lock()
	if f.auth == nil || f.auth.generation < auth.generation {
		f.auth = auth
	}
	f.authMu.Unlock()
	return nil
}

func mustParseUTC(text string) int64 {
	seconds, ok := ParseUTC(text)
	if !ok {
		panic("invalid fixture clock: " + text)
	}
	return seconds
}

func (f *Fixture) currentClock() int64 {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.clock
}

// Clock returns the current test clock as an ISO UTC timestamp.
func (f *Fixture) Clock() string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return FormatUTC(f.clock)
}

// SetClock sets the test clock from an ISO UTC timestamp.
func (f *Fixture) SetClock(input any) (string, *apiError) {
	text, ok := input.(string)
	if !ok {
		return "", bad("`at` must be a timestamp string")
	}
	seconds, ok := ParseUTC(text)
	if !ok {
		return "", bad(fmt.Sprintf("`at` is not an ISO 8601 UTC timestamp: %s", text))
	}
	f.mu.Lock()
	f.clock = seconds
	now := FormatUTC(f.clock)
	f.mu.Unlock()
	return now, nil
}

// AdvanceClock advances the test clock by a non-negative number of seconds.
func (f *Fixture) AdvanceClock(input any) (string, *apiError) {
	seconds, ok := asInt64(input)
	if !ok || seconds < 0 {
		return "", bad("`advance` must be a non-negative integer")
	}
	f.mu.Lock()
	if f.clock > (1<<63-1)-seconds {
		f.mu.Unlock()
		return "", bad("clock overflow")
	}
	f.clock += seconds
	now := FormatUTC(f.clock)
	f.mu.Unlock()
	return now, nil
}

// ClockUpdate handles POST /__conformance/clock bodies with exactly one of at
// or advance.
func (f *Fixture) ClockUpdate(value any) (string, *apiError) {
	object, ok := value.(map[string]any)
	if !ok {
		return "", bad("clock body must be a JSON object")
	}
	if len(object) != 1 {
		return "", bad("clock body must contain exactly one of `at` or `advance`")
	}
	if at, ok := object["at"]; ok {
		return f.SetClock(at)
	}
	if advance, ok := object["advance"]; ok {
		return f.AdvanceClock(advance)
	}
	return "", bad("clock body must contain exactly one of `at` or `advance`")
}

func decodeNumber(value any) (int64, bool) {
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
	case float64:
		if typed == float64(int64(typed)) {
			return int64(typed), true
		}
	}
	return 0, false
}

func asInt64(value any) (int64, bool) {
	return decodeNumber(value)
}

func parseID(value any) (int64, error) {
	switch typed := value.(type) {
	case json.Number:
		if number, ok := decodeNumber(typed); ok {
			return number, nil
		}
	case string:
		text := strings.TrimSpace(typed)
		if number, err := strconv.ParseInt(text, 10, 64); err == nil {
			return number, nil
		}
	case int:
		return int64(typed), nil
	case int64:
		return typed, nil
	}
	return 0, fmt.Errorf("id must be an integer")
}

func normalizeColumnValue(column ColumnDef, value any) (any, error) {
	if value == nil {
		return nil, nil
	}
	switch column.Kind {
	case "integer":
		if number, ok := decodeNumber(value); ok {
			return number, nil
		}
		return nil, fmt.Errorf("column `%s` expects an integer", column.Name)
	case "boolean":
		if flag, ok := value.(bool); ok {
			return flag, nil
		}
		return nil, fmt.Errorf("column `%s` expects a boolean", column.Name)
	case "text":
		if text, ok := value.(string); ok {
			return text, nil
		}
		return nil, fmt.Errorf("column `%s` expects a string", column.Name)
	case "timestamp":
		text, ok := value.(string)
		if !ok {
			return nil, fmt.Errorf("column `%s` expects a timestamp string", column.Name)
		}
		seconds, ok := ParseUTC(text)
		if !ok {
			return nil, fmt.Errorf("column `%s` expects an ISO 8601 UTC timestamp", column.Name)
		}
		return FormatUTC(seconds), nil
	}
	return nil, fmt.Errorf("unsupported column type `%s`", column.Kind)
}

func buildGivenRow(table *TableDef, raw map[string]any, clock string) (map[string]any, error) {
	for key := range raw {
		if table.Column(key) == nil {
			return nil, fmt.Errorf("unknown column `%s` for table `%s`", key, table.Name)
		}
	}
	row := map[string]any{}
	for _, column := range table.Columns {
		if value, ok := raw[column.Name]; ok {
			normalized, err := normalizeColumnValue(column, value)
			if err != nil {
				return nil, fmt.Errorf("table `%s`: %v", table.Name, err)
			}
			if normalized == nil && !column.Nullable {
				return nil, fmt.Errorf("column `%s` on table `%s` cannot be null", column.Name, table.Name)
			}
			row[column.Name] = normalized
			continue
		}
		if column.Kind == "timestamp" && (column.Name == "created_at" || column.Name == "updated_at") {
			row[column.Name] = clock
			continue
		}
		if column.HasDefault {
			normalized, err := normalizeColumnValue(column, column.Default)
			if err != nil {
				return nil, fmt.Errorf("table `%s`: %v", table.Name, err)
			}
			row[column.Name] = normalized
			continue
		}
		if column.AutoIncrement {
			continue
		}
		if column.Nullable {
			row[column.Name] = nil
			continue
		}
		return nil, fmt.Errorf("missing required column `%s` for table `%s`", column.Name, table.Name)
	}
	return row, nil
}

func cloneRow(row map[string]any) map[string]any {
	if row == nil {
		return nil
	}
	out := make(map[string]any, len(row))
	for key, value := range row {
		out[key] = value
	}
	return out
}

func (f *Fixture) rowsLocked(table *TableDef) []map[string]any {
	return f.data[table.Name]
}

func (f *Fixture) nextAutoIDLocked(table *TableDef) int64 {
	pk := table.PrimaryKey[0]
	var max int64
	for _, row := range f.data[table.Name] {
		if number, ok := decodeNumber(row[pk]); ok && number > max {
			max = number
		}
	}
	return max + 1
}

func (f *Fixture) insertRowLocked(table *TableDef, row map[string]any) map[string]any {
	full := cloneRow(row)
	if auto := table.AutoIncrementColumn(); auto != nil {
		if _, exists := full[auto.Name]; !exists {
			full[auto.Name] = f.nextAutoIDLocked(table)
		}
	}
	for _, column := range table.Columns {
		if _, exists := full[column.Name]; !exists {
			full[column.Name] = nil
		}
	}
	f.data[table.Name] = append(f.data[table.Name], full)
	return full
}

func primaryKeyValues(table *TableDef, row map[string]any) []any {
	values := make([]any, 0, len(table.PrimaryKey))
	for _, column := range table.PrimaryKey {
		values = append(values, row[column])
	}
	return values
}

func valuesEqual(left, right any) bool {
	if left == nil || right == nil {
		return left == nil && right == nil
	}
	switch typed := left.(type) {
	case int64:
		other, ok := decodeNumber(right)
		return ok && typed == other
	case bool:
		other, ok := right.(bool)
		return ok && typed == other
	case string:
		other, ok := right.(string)
		return ok && typed == other
	}
	return false
}

func keyMatches(table *TableDef, row map[string]any, key []any) bool {
	if len(table.PrimaryKey) != len(key) {
		return false
	}
	for index, column := range table.PrimaryKey {
		if !valuesEqual(row[column], key[index]) {
			return false
		}
	}
	return true
}

func (f *Fixture) findRowLocked(table *TableDef, id int64) map[string]any {
	if len(table.PrimaryKey) != 1 {
		return nil
	}
	pk := table.PrimaryKey[0]
	for _, row := range f.data[table.Name] {
		if number, ok := decodeNumber(row[pk]); ok && number == id {
			return row
		}
	}
	return nil
}

func (f *Fixture) findRowByKeyLocked(table *TableDef, key []any) map[string]any {
	for _, row := range f.data[table.Name] {
		if keyMatches(table, row, key) {
			return row
		}
	}
	return nil
}

func parseWhereKey(table *TableDef, where any) (key string, operand any, err error) {
	object, ok := where.(map[string]any)
	if !ok {
		return "", nil, fmt.Errorf("where must be an object")
	}
	if len(object) != 1 {
		return "", nil, fmt.Errorf("where object must have exactly one key")
	}
	for key, operand = range object {
		return key, operand, nil
	}
	return "", nil, fmt.Errorf("where object must have exactly one key")
}

func validateWhere(table *TableDef, where any) error {
	key, operand, err := parseWhereKey(table, where)
	if err != nil {
		return err
	}
	switch key {
	case "and", "or":
		items, ok := operand.([]any)
		if !ok || len(items) == 0 {
			return fmt.Errorf("where `%s` must be a non-empty array", key)
		}
		for _, item := range items {
			if err := validateWhere(table, item); err != nil {
				return err
			}
		}
		return nil
	case "not":
		return validateWhere(table, operand)
	default:
		column := table.Column(key)
		if column == nil {
			return fmt.Errorf("unknown column `%s`", key)
		}
		if _, isObject := operand.(map[string]any); isObject {
			return fmt.Errorf("where value for `%s` must be a scalar", key)
		}
		if _, isArray := operand.([]any); isArray {
			return fmt.Errorf("where value for `%s` must be a scalar", key)
		}
		_ = column
		return nil
	}
}

func evalWhere(table *TableDef, where any, row map[string]any) (bool, error) {
	key, operand, err := parseWhereKey(table, where)
	if err != nil {
		return false, err
	}
	switch key {
	case "and", "or":
		items, ok := operand.([]any)
		if !ok || len(items) == 0 {
			return false, fmt.Errorf("where `%s` must be a non-empty array", key)
		}
		for _, item := range items {
			matches, err := evalWhere(table, item, row)
			if err != nil {
				return false, err
			}
			if key == "and" && !matches {
				return false, nil
			}
			if key == "or" && matches {
				return true, nil
			}
		}
		return key == "and", nil
	case "not":
		matches, err := evalWhere(table, operand, row)
		if err != nil {
			return false, err
		}
		return !matches, nil
	default:
		column := table.Column(key)
		if column == nil {
			return false, fmt.Errorf("unknown column `%s`", key)
		}
		if operand == nil {
			return row[key] == nil, nil
		}
		if _, isObject := operand.(map[string]any); isObject {
			return false, fmt.Errorf("where value for `%s` must be a scalar", key)
		}
		if _, isArray := operand.([]any); isArray {
			return false, fmt.Errorf("where value for `%s` must be a scalar", key)
		}
		switch column.Kind {
		case "boolean":
			flag, ok := operand.(bool)
			if !ok {
				return false, nil
			}
			got, ok := row[key].(bool)
			return ok && got == flag, nil
		case "integer":
			number, ok := decodeNumber(operand)
			if !ok {
				return false, nil
			}
			got, ok := decodeNumber(row[key])
			return ok && got == number, nil
		case "text", "timestamp":
			text, ok := operand.(string)
			if !ok {
				return false, nil
			}
			got, ok := row[key].(string)
			return ok && got == text, nil
		}
		return false, nil
	}
}

type orderField struct {
	name string
	desc bool
}

func parseOrder(table *TableDef, order any) ([]orderField, error) {
	if order == nil {
		return nil, nil
	}
	var names []string
	switch typed := order.(type) {
	case string:
		names = []string{typed}
	case []any:
		if len(typed) == 0 {
			return nil, fmt.Errorf("order must not be empty")
		}
		for _, item := range typed {
			text, ok := item.(string)
			if !ok {
				return nil, fmt.Errorf("order entries must be strings")
			}
			names = append(names, text)
		}
	default:
		return nil, fmt.Errorf("order must be a field name or a non-empty array")
	}
	fields := make([]orderField, 0, len(names))
	for _, name := range names {
		descending := false
		columnName := name
		if strings.HasPrefix(name, "-") {
			descending = true
			columnName = strings.TrimPrefix(name, "-")
		}
		if columnName == "" || table.Column(columnName) == nil {
			return nil, fmt.Errorf("unknown order column `%s`", name)
		}
		fields = append(fields, orderField{name: columnName, desc: descending})
	}
	return fields, nil
}

func compareValues(left, right any) int {
	if left == nil && right == nil {
		return 0
	}
	if left == nil {
		return -1
	}
	if right == nil {
		return 1
	}
	if leftFlag, ok := left.(bool); ok {
		rightFlag, ok := right.(bool)
		if !ok {
			return 0
		}
		if leftFlag == rightFlag {
			return 0
		}
		if !leftFlag {
			return -1
		}
		return 1
	}
	if leftNumber, ok := decodeNumber(left); ok {
		rightNumber, ok := decodeNumber(right)
		if !ok || leftNumber == rightNumber {
			return 0
		}
		if leftNumber < rightNumber {
			return -1
		}
		return 1
	}
	if leftText, ok := left.(string); ok {
		rightText, ok := right.(string)
		if !ok {
			return 0
		}
		return strings.Compare(leftText, rightText)
	}
	return 0
}

func sortRows(table *TableDef, rows []map[string]any, order []orderField) {
	fields := append([]orderField(nil), order...)
	for _, pk := range table.PrimaryKey {
		fields = append(fields, orderField{name: pk})
	}
	sort.SliceStable(rows, func(left, right int) bool {
		for _, field := range fields {
			comparison := compareValues(rows[left][field.name], rows[right][field.name])
			if comparison == 0 {
				continue
			}
			if field.desc {
				return comparison > 0
			}
			return comparison < 0
		}
		return false
	})
}

func filterRows(table *TableDef, rows []map[string]any, where any) ([]map[string]any, error) {
	if where == nil {
		out := make([]map[string]any, 0, len(rows))
		for _, row := range rows {
			out = append(out, cloneRow(row))
		}
		return out, nil
	}
	if err := validateWhere(table, where); err != nil {
		return nil, err
	}
	out := []map[string]any{}
	for _, row := range rows {
		matches, err := evalWhere(table, where, row)
		if err != nil {
			return nil, err
		}
		if matches {
			out = append(out, cloneRow(row))
		}
	}
	return out, nil
}

func isBlank(value any, present bool) bool {
	if !present || value == nil {
		return true
	}
	if text, ok := value.(string); ok {
		return strings.TrimSpace(text) == ""
	}
	return false
}

func pushError(errors map[string][]string, field, message string) {
	errors[field] = append(errors[field], message)
}

func (f *Fixture) validateModelLocked(modelName string, table *TableDef, row map[string]any, excludeID *int64, context string) (map[string][]string, error) {
	errors := map[string][]string{}
	for _, rule := range validations[modelName] {
		if len(rule.On) > 0 {
			matches := false
			for _, name := range rule.On {
				if name == context {
					matches = true
					break
				}
			}
			if !matches {
				continue
			}
		}
		value, present := row[rule.Field]
		switch rule.Rule {
		case "required":
			if isBlank(value, present) {
				pushError(errors, rule.Field, rule.Message)
			}
		case "format":
			if present && value != nil {
				text, ok := value.(string)
				matches := false
				if ok {
					if rule.Pattern == `^[^@\s]+@[^@\s]+$` {
						parts := strings.Split(text, "@")
						matches = len(parts) == 2 && parts[0] != "" && parts[1] != "" &&
							!strings.ContainsAny(parts[0], " \t\r\n\f\v@") &&
							!strings.ContainsAny(parts[1], " \t\r\n\f\v@")
					} else {
						if compiled, err := regexp.Compile(rule.Pattern); err == nil {
							matches = compiled.MatchString(text)
						}
					}
				}
				if !matches {
					pushError(errors, rule.Field, rule.Message)
				}
			}
		case "unique":
			// Null values are not compared, matching iron::orm uniqueness.
			if !present || value == nil {
				continue
			}
			count := 0
			for _, other := range f.data[table.Name] {
				if excludeID != nil && len(table.PrimaryKey) == 1 {
					if number, ok := decodeNumber(other[table.PrimaryKey[0]]); ok && number == *excludeID {
						continue
					}
				}
				if !valuesEqual(other[rule.Field], value) {
					continue
				}
				conflict := true
				for _, scope := range rule.Scope {
					if !valuesEqual(other[scope], row[scope]) {
						conflict = false
						break
					}
				}
				if conflict {
					count++
				}
			}
			if count > 0 {
				pushError(errors, rule.Field, rule.Message)
			}
		case "exists":
			if present && !isBlank(value, present) {
				exists := false
				if id, err := parseID(value); err == nil {
					target, tableErr := tableByName(rule.Table)
					if tableErr != nil {
						return nil, fmt.Errorf("exists rule has no table")
					}
					exists = f.findRowLocked(target, id) != nil
				}
				if !exists {
					pushError(errors, rule.Field, rule.Message)
				}
			}
		default:
			return nil, fmt.Errorf("unknown validation rule `%s`", rule.Rule)
		}
	}
	return errors, nil
}

func (f *Fixture) cascadeDependentsLocked(table *TableDef, row map[string]any) {
	for index := range tables {
		other := &tables[index]
		kept := make([]map[string]any, 0, len(f.data[other.Name]))
		for _, candidate := range f.data[other.Name] {
			remove := false
			for _, column := range other.Columns {
				if column.Reference == nil || column.Reference.OnDelete != "cascade" {
					continue
				}
				if column.Reference.Table != table.Name || column.Reference.Column != table.PrimaryKey[0] {
					continue
				}
				if valuesEqual(candidate[column.Name], row[column.Reference.Column]) {
					remove = true
					break
				}
			}
			if remove {
				f.cascadeDependentsLocked(other, candidate)
			} else {
				kept = append(kept, candidate)
			}
		}
		f.data[other.Name] = kept
	}
}

func (f *Fixture) deleteRowLocked(table *TableDef, row map[string]any) bool {
	if row == nil {
		return false
	}
	f.cascadeDependentsLocked(table, row)
	key := primaryKeyValues(table, row)
	rows := f.data[table.Name]
	for index, candidate := range rows {
		if keyMatches(table, candidate, key) {
			f.data[table.Name] = append(rows[:index], rows[index+1:]...)
			return true
		}
	}
	return false
}

// ApplyGiven clears replaced tables and inserts given records. It validates
// every table, column and value before changing state.
func (f *Fixture) ApplyGiven(value any) (int, *apiError) {
	object, ok := value.(map[string]any)
	if !ok {
		return 0, bad("given body must be a JSON object")
	}
	for key := range object {
		if key != "records" && key != "replace" {
			return 0, bad(fmt.Sprintf("unknown field `%s`", key))
		}
	}
	recordsOrder := []string{}
	records := map[string][]map[string]any{}
	addRows := func(table *TableDef, rowsValue any, context string) *apiError {
		items, ok := rowsValue.([]any)
		if !ok {
			return bad(fmt.Sprintf("%s must be an array of rows", context))
		}
		for index, item := range items {
			rowObject, ok := item.(map[string]any)
			if !ok {
				return bad(fmt.Sprintf("%s[%d] must be an object", context, index))
			}
			records[table.Name] = append(records[table.Name], cloneRow(rowObject))
			found := false
			for _, existing := range recordsOrder {
				if existing == table.Name {
					found = true
					break
				}
			}
			if !found {
				recordsOrder = append(recordsOrder, table.Name)
			}
		}
		return nil
	}

	f.mu.Lock()
	defer f.mu.Unlock()
	clockString := FormatUTC(f.clock)

	if recordsValue, ok := object["records"]; ok {
		tableMap, ok := recordsValue.(map[string]any)
		if !ok {
			return 0, bad("records must be an object")
		}
		tableNames := make([]string, 0, len(tableMap))
		for name := range tableMap {
			tableNames = append(tableNames, name)
		}
		sort.Strings(tableNames)
		for _, tableName := range tableNames {
			if strings.TrimSpace(tableName) == "" {
				return 0, bad("records: table name must not be empty")
			}
			table, err := tableByName(tableName)
			if err != nil {
				return 0, bad(err.Error())
			}
			if apiErr := addRows(table, tableMap[tableName], "records."+tableName); apiErr != nil {
				return 0, apiErr
			}
		}
	}
	replaceTables := []string{}
	if replaceValue, ok := object["replace"]; ok {
		switch typed := replaceValue.(type) {
		case []any:
			for index, item := range typed {
				tableName, ok := item.(string)
				if !ok || strings.TrimSpace(tableName) == "" {
					return 0, bad(fmt.Sprintf("replace[%d]: must be a non-empty table name", index))
				}
				if _, err := tableByName(tableName); err != nil {
					return 0, bad(err.Error())
				}
				replaceTables = append(replaceTables, tableName)
			}
		case map[string]any:
			tableNames := make([]string, 0, len(typed))
			for name := range typed {
				tableNames = append(tableNames, name)
			}
			sort.Strings(tableNames)
			for _, tableName := range tableNames {
				if strings.TrimSpace(tableName) == "" {
					return 0, bad("replace: table name must not be empty")
				}
				table, err := tableByName(tableName)
				if err != nil {
					return 0, bad(err.Error())
				}
				replaceTables = append(replaceTables, tableName)
				if apiErr := addRows(table, typed[tableName], "replace."+tableName); apiErr != nil {
					return 0, apiErr
				}
			}
		default:
			return 0, bad("replace must be an array of table names or an object of rows")
		}
	}
	var prepared []pendingRow
	for _, tableName := range recordsOrder {
		table, _ := tableByName(tableName)
		for _, raw := range records[tableName] {
			row, err := buildGivenRow(table, raw, clockString)
			if err != nil {
				return 0, bad(err.Error())
			}
			prepared = append(prepared, pendingRow{table: table, row: row})
		}
	}
	sort.SliceStable(prepared, func(left, right int) bool {
		return prepared[left].table.Name < prepared[right].table.Name
	})
	replacedSet := map[string]bool{}
	for _, tableName := range replaceTables {
		replacedSet[tableName] = true
	}
	if apiErr := f.validateGivenConstraintsLocked(prepared, replacedSet); apiErr != nil {
		return 0, apiErr
	}
	for _, tableName := range replaceTables {
		f.data[tableName] = []map[string]any{}
	}
	inserted := 0
	for _, item := range prepared {
		f.insertRowLocked(item.table, item.row)
		inserted++
	}
	if replacedSet["users"] || len(records["users"]) > 0 {
		f.usersGeneration++
	}
	return inserted, nil
}

// validateGivenConstraintsLocked checks primary keys and the fixture spec's
// unique indexes before ApplyGiven changes any table.
func (f *Fixture) validateGivenConstraintsLocked(prepared []pendingRow, replaced map[string]bool) *apiError {
	uniqueColumns := map[string][]string{
		"users":      {"email"},
		"tags":       {"name"},
		"api_tokens": {"digest"},
	}
	seen := map[string]map[string]bool{}
	mark := func(table *TableDef, row map[string]any) *apiError {
		keyParts := make([]string, 0, len(table.PrimaryKey))
		for _, column := range table.PrimaryKey {
			value, present := row[column]
			if !present || value == nil {
				keyParts = nil
				break
			}
			keyParts = append(keyParts, fmt.Sprint(value))
		}
		if len(keyParts) == len(table.PrimaryKey) {
			key := strings.Join(keyParts, "\x00")
			bucket := table.Name + "\x00pk"
			if seen[bucket] == nil {
				seen[bucket] = map[string]bool{}
			}
			if seen[bucket][key] {
				return bad(fmt.Sprintf("UNIQUE constraint failed: %s.%s", table.Name, strings.Join(table.PrimaryKey, ", ")))
			}
			seen[bucket][key] = true
		}
		for _, column := range uniqueColumns[table.Name] {
			value, present := row[column]
			if !present || value == nil {
				continue
			}
			key := fmt.Sprint(value)
			bucket := table.Name + "\x00" + column
			if seen[bucket] == nil {
				seen[bucket] = map[string]bool{}
			}
			if seen[bucket][key] {
				return bad(fmt.Sprintf("UNIQUE constraint failed: %s.%s", table.Name, column))
			}
			seen[bucket][key] = true
		}
		return nil
	}
	for index := range tables {
		table := &tables[index]
		if replaced[table.Name] {
			continue
		}
		for _, row := range f.data[table.Name] {
			if apiErr := mark(table, row); apiErr != nil {
				return apiErr
			}
		}
	}
	for _, item := range prepared {
		if apiErr := mark(item.table, item.row); apiErr != nil {
			return apiErr
		}
	}
	return nil
}

// ModelOp handles one model endpoint request object.
func (f *Fixture) ModelOp(value any) (any, *apiError) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.handleModelLocked(value)
}

func (f *Fixture) handleModelLocked(value any) (any, *apiError) {
	object, ok := value.(map[string]any)
	if !ok {
		return nil, bad("model request must be a JSON object")
	}
	if kindValue, ok := object["kind"]; ok {
		if kind, okString := kindValue.(string); !okString || kind != "model" {
			return nil, bad("request kind must be `model`")
		}
	}
	op, ok := object["op"].(string)
	if !ok {
		return nil, bad("missing model op")
	}
	if op == "sql" {
		return f.handleSQLLocked(object)
	}
	modelName, ok := object["model"].(string)
	if !ok {
		return nil, bad("missing model")
	}
	model, err := modelByName(modelName)
	if err != nil {
		return nil, bad(err.Error())
	}
	table, err := tableForModel(model)
	if err != nil {
		return nil, bad(err.Error())
	}
	clockString := FormatUTC(f.clock)
	switch op {
	case "find":
		idValue, ok := object["id"]
		if !ok {
			return nil, bad("find requires id")
		}
		id, err := parseID(idValue)
		if err != nil {
			return nil, bad(err.Error())
		}
		row := f.findRowLocked(table, id)
		if row == nil {
			return map[string]any{"row": nil}, nil
		}
		return map[string]any{"row": cloneRow(row)}, nil
	case "all":
		var where any
		if whereValue, ok := object["where"]; ok {
			if err := validateWhere(table, whereValue); err != nil {
				return nil, bad(err.Error())
			}
			where = whereValue
		}
		order, orderErr := parseOrder(table, object["order"])
		if orderErr != nil {
			return nil, bad(orderErr.Error())
		}
		limit, limitErr := optionalNonNegative(object, "limit")
		if limitErr != nil {
			return nil, bad(limitErr.Error())
		}
		offset, offsetErr := optionalNonNegative(object, "offset")
		if offsetErr != nil {
			return nil, bad(offsetErr.Error())
		}
		rows, err := filterRows(table, f.data[table.Name], where)
		if err != nil {
			return nil, bad(err.Error())
		}
		sortRows(table, rows, order)
		if offset != nil {
			if *offset >= int64(len(rows)) {
				rows = []map[string]any{}
			} else {
				rows = rows[*offset:]
			}
		}
		if limit != nil && *limit < int64(len(rows)) {
			rows = rows[:*limit]
		}
		return map[string]any{"rows": rows}, nil
	case "count":
		var where any
		if whereValue, ok := object["where"]; ok {
			if err := validateWhere(table, whereValue); err != nil {
				return nil, bad(err.Error())
			}
			where = whereValue
		}
		rows, err := filterRows(table, f.data[table.Name], where)
		if err != nil {
			return nil, bad(err.Error())
		}
		return map[string]any{"count": int64(len(rows))}, nil
	case "association":
		idValue, ok := object["id"]
		if !ok {
			return nil, bad("association requires id")
		}
		id, err := parseID(idValue)
		if err != nil {
			return nil, bad(err.Error())
		}
		name, ok := object["name"].(string)
		if !ok {
			return nil, bad("association requires name")
		}
		association, exists := model.Associations[name]
		if !exists {
			return nil, bad(fmt.Sprintf("unknown association `%s` for model `%s`", name, modelName))
		}
		targetTable, err := tableByName(association.Table)
		if err != nil {
			return nil, bad(err.Error())
		}
		order, orderErr := parseOrder(targetTable, object["order"])
		if orderErr != nil {
			return nil, bad(orderErr.Error())
		}
		var where any
		if whereValue, ok := object["where"]; ok {
			if err := validateWhere(targetTable, whereValue); err != nil {
				return nil, bad(err.Error())
			}
			where = whereValue
		}
		source := f.findRowLocked(table, id)
		if source == nil {
			return map[string]any{"rows": []map[string]any{}}, nil
		}
		var candidates []map[string]any
		switch association.Kind {
		case "belongs_to":
			foreignValue, ok := source[association.ForeignKey]
			if !ok || foreignValue == nil {
				return map[string]any{"rows": []map[string]any{}}, nil
			}
			foreignID, err := parseID(foreignValue)
			if err != nil {
				return nil, bad("association foreign key: " + err.Error())
			}
			if target := f.findRowLocked(targetTable, foreignID); target != nil {
				candidates = []map[string]any{target}
			}
		case "has_many":
			for _, row := range f.data[targetTable.Name] {
				if valuesEqual(row[association.ForeignKey], id) {
					candidates = append(candidates, row)
				}
			}
		case "has_many_through":
			joinTable, err := tableByName(association.JoinTable)
			if err != nil {
				return nil, bad(err.Error())
			}
			seen := map[string]bool{}
			for _, joinRow := range f.data[joinTable.Name] {
				if !valuesEqual(joinRow[association.ForeignKey], id) {
					continue
				}
				targetID, ok := decodeNumber(joinRow[association.OtherKey])
				if !ok {
					continue
				}
				key := strconv.FormatInt(targetID, 10)
				if seen[key] {
					continue
				}
				seen[key] = true
				if target := f.findRowLocked(targetTable, targetID); target != nil {
					candidates = append(candidates, target)
				}
			}
		default:
			return nil, internal(fmt.Sprintf("unknown association kind `%s`", association.Kind))
		}
		rows, err := filterRows(targetTable, candidates, where)
		if err != nil {
			return nil, bad(err.Error())
		}
		sortRows(targetTable, rows, order)
		return map[string]any{"rows": rows}, nil
	case "save":
		attrsValue, ok := object["attributes"]
		if !ok {
			return nil, bad("save requires an attributes object")
		}
		attrs, ok := attrsValue.(map[string]any)
		if !ok {
			return nil, bad("save requires an attributes object")
		}
		context, contextErr := optionalModelContext(object)
		if contextErr != nil {
			return nil, contextErr
		}
		outcome, apiErr := f.modelSaveLocked(clockString, modelName, model, table, attrs, context)
		if apiErr == nil && modelName == "User" {
			if result, ok := outcome.(map[string]any); ok && result["row"] != nil {
				f.usersGeneration++
			}
		}
		return outcome, apiErr
	case "update":
		idValue, ok := object["id"]
		if !ok {
			return nil, bad("update requires id")
		}
		id, err := parseID(idValue)
		if err != nil {
			return nil, bad(err.Error())
		}
		attrsValue, ok := object["attributes"]
		if !ok {
			return nil, bad("update requires an attributes object")
		}
		attrs, ok := attrsValue.(map[string]any)
		if !ok {
			return nil, bad("update requires an attributes object")
		}
		context, contextErr := optionalModelContext(object)
		if contextErr != nil {
			return nil, contextErr
		}
		outcome, apiErr := f.modelUpdateLocked(clockString, modelName, model, table, id, attrs, context)
		if apiErr == nil && modelName == "User" {
			if result, ok := outcome.(map[string]any); ok && result["row"] != nil {
				f.usersGeneration++
			}
		}
		return outcome, apiErr
	case "destroy":
		idValue, ok := object["id"]
		if !ok {
			return nil, bad("destroy requires id")
		}
		id, err := parseID(idValue)
		if err != nil {
			return nil, bad(err.Error())
		}
		row := f.findRowLocked(table, id)
		if row == nil {
			return map[string]any{"count": int64(0)}, nil
		}
		f.deleteRowLocked(table, row)
		if modelName == "User" {
			f.usersGeneration++
		}
		return map[string]any{"count": int64(1)}, nil
	case "transaction":
		outcome, ok := object["outcome"].(string)
		if !ok {
			return nil, bad("transaction requires outcome commit or rollback")
		}
		if outcome != "commit" && outcome != "rollback" {
			return nil, bad("transaction outcome must be commit or rollback")
		}
		attrsValue, ok := object["attributes"]
		if !ok {
			return nil, bad("transaction requires an attributes object")
		}
		attrs, ok := attrsValue.(map[string]any)
		if !ok {
			return nil, bad("transaction requires an attributes object")
		}
		result, txErr := f.modelTransactionLocked(clockString, modelName, model, table, outcome, attrs)
		if txErr == nil && modelName == "User" {
			if resultMap, ok := result.(map[string]any); ok && resultMap["row"] != nil {
				f.usersGeneration++
			}
		}
		return result, txErr
	default:
		return nil, bad(fmt.Sprintf("unknown model op `%s`", op))
	}
}

func optionalNonNegative(object map[string]any, key string) (*int64, error) {
	value, ok := object[key]
	if !ok || value == nil {
		return nil, nil
	}
	number, ok := decodeNumber(value)
	if !ok || number < 0 {
		return nil, fmt.Errorf("%s must be a non-negative integer", key)
	}
	return &number, nil
}

func errorsObject(errors map[string][]string) map[string]any {
	out := make(map[string]any, len(errors))
	for field, messages := range errors {
		out[field] = messages
	}
	return out
}

func (f *Fixture) buildModelValuesLocked(clockString, modelName string, table *TableDef, attrs map[string]any) (map[string]any, *apiError) {
	for key := range attrs {
		if table.Column(key) == nil {
			return nil, bad(fmt.Sprintf("unknown column `%s` for model `%s`", key, modelName))
		}
	}
	values := map[string]any{}
	for _, column := range table.Columns {
		if column.Kind == "timestamp" && (column.Name == "created_at" || column.Name == "updated_at") {
			values[column.Name] = clockString
			continue
		}
		if raw, ok := attrs[column.Name]; ok {
			normalized, err := normalizeColumnValue(column, raw)
			if err != nil {
				return nil, bad(fmt.Sprintf("model `%s`: %v", modelName, err))
			}
			values[column.Name] = normalized
			continue
		}
		if column.AutoIncrement {
			continue
		}
		if column.HasDefault {
			normalized, err := normalizeColumnValue(column, column.Default)
			if err != nil {
				return nil, bad(fmt.Sprintf("model `%s`: %v", modelName, err))
			}
			values[column.Name] = normalized
			continue
		}
		values[column.Name] = nil
	}
	return values, nil
}

func (f *Fixture) modelSaveLocked(clockString, modelName string, model ModelDef, table *TableDef, attrs map[string]any, context string) (any, *apiError) {
	values, valuesErr := f.buildModelValuesLocked(clockString, modelName, table, attrs)
	if valuesErr != nil {
		return nil, valuesErr
	}
	errors, err := f.validateModelLocked(modelName, table, values, nil, context)
	if err != nil {
		return nil, internal(err.Error())
	}
	if idValue, ok := attrs[model.PrimaryKey]; ok {
		id, parseErr := parseID(idValue)
		if parseErr != nil {
			return nil, bad(fmt.Sprintf("model `%s`: %v", modelName, parseErr))
		}
		if f.findRowLocked(table, id) != nil {
			pushError(errors, model.PrimaryKey, "has already been taken")
		}
	}
	if len(errors) > 0 {
		return map[string]any{"row": nil, "errors": errorsObject(errors)}, nil
	}
	for _, column := range table.Columns {
		value, present := values[column.Name]
		if !present {
			continue
		}
		if value == nil && !column.Nullable {
			return nil, bad(fmt.Sprintf("NOT NULL constraint failed: %s.%s", table.Name, column.Name))
		}
	}
	row := map[string]any{}
	for _, column := range table.Columns {
		if value, ok := values[column.Name]; ok {
			row[column.Name] = value
		}
	}
	saved := f.insertRowLocked(table, row)
	return map[string]any{"row": cloneRow(saved), "errors": map[string]any{}}, nil
}

func (f *Fixture) modelUpdateLocked(clockString, modelName string, model ModelDef, table *TableDef, id int64, attrs map[string]any, context string) (any, *apiError) {
	for key := range attrs {
		if table.Column(key) == nil {
			return nil, bad(fmt.Sprintf("unknown column `%s` for model `%s`", key, modelName))
		}
	}
	existing := f.findRowLocked(table, id)
	if existing == nil {
		return map[string]any{"row": nil, "errors": map[string]any{"id": []string{"not found"}}}, nil
	}
	values := cloneRow(existing)
	errors := map[string][]string{}
	if idValue, ok := attrs[model.PrimaryKey]; ok {
		requested, parseErr := parseID(idValue)
		if parseErr != nil {
			return nil, bad(fmt.Sprintf("model `%s`: %v", modelName, parseErr))
		}
		if requested != id {
			pushError(errors, model.PrimaryKey, "cannot be changed")
		}
	}
	for _, column := range table.Columns {
		if column.Name == model.PrimaryKey {
			continue
		}
		if column.Kind == "timestamp" && column.Name == "updated_at" {
			values[column.Name] = clockString
			continue
		}
		if column.Kind == "timestamp" && column.Name == "created_at" {
			continue
		}
		if raw, ok := attrs[column.Name]; ok {
			normalized, err := normalizeColumnValue(column, raw)
			if err != nil {
				return nil, bad(fmt.Sprintf("model `%s`: %v", modelName, err))
			}
			values[column.Name] = normalized
		}
	}
	validationErrors, err := f.validateModelLocked(modelName, table, values, &id, context)
	if err != nil {
		return nil, internal(err.Error())
	}
	for field, messages := range validationErrors {
		errors[field] = messages
	}
	if len(errors) > 0 {
		return map[string]any{"row": nil, "errors": errorsObject(errors)}, nil
	}
	for _, column := range table.Columns {
		if column.Nullable {
			continue
		}
		if values[column.Name] == nil {
			return nil, bad(fmt.Sprintf("NOT NULL constraint failed: %s.%s", table.Name, column.Name))
		}
	}
	rows := f.data[table.Name]
	for index, row := range rows {
		if number, ok := decodeNumber(row[table.PrimaryKey[0]]); ok && number == id {
			rows[index] = cloneRow(values)
			return map[string]any{"row": cloneRow(rows[index]), "errors": map[string]any{}}, nil
		}
	}
	return nil, internal("updated row was not found")
}

func optionalModelContext(object map[string]any) (string, *apiError) {
	value, ok := object["context"]
	if !ok {
		return "", nil
	}
	text, ok := value.(string)
	if !ok || strings.TrimSpace(text) == "" {
		return "", bad("context must be a non-empty string")
	}
	return strings.TrimSpace(text), nil
}

// pendingHooks holds transaction callbacks queued while the transaction is
// open. fire runs them only after the commit or rollback outcome.
type pendingHooks struct {
	queued []string
	fired  []string
}

func newPendingHooks(hook string) *pendingHooks {
	return &pendingHooks{queued: []string{hook}, fired: []string{}}
}

func (h *pendingHooks) fire() {
	h.fired = append(h.fired, h.queued...)
	h.queued = nil
}

func (f *Fixture) modelTransactionLocked(clockString, modelName string, model ModelDef, table *TableDef, outcome string, attrs map[string]any) (any, *apiError) {
	values, valuesErr := f.buildModelValuesLocked(clockString, modelName, table, attrs)
	if valuesErr != nil {
		return nil, valuesErr
	}
	errors, err := f.validateModelLocked(modelName, table, values, nil, "")
	if err != nil {
		return nil, internal(err.Error())
	}
	if idValue, ok := attrs[model.PrimaryKey]; ok {
		id, parseErr := parseID(idValue)
		if parseErr != nil {
			return nil, bad(fmt.Sprintf("model `%s`: %v", modelName, parseErr))
		}
		if f.findRowLocked(table, id) != nil {
			pushError(errors, model.PrimaryKey, "has already been taken")
		}
	}
	if len(errors) > 0 {
		return map[string]any{
			"outcome": "rollback", "committed": false, "row": nil, "errors": errorsObject(errors),
			"callbacks_before_outcome": []string{}, "callbacks": []string{},
		}, nil
	}
	for _, column := range table.Columns {
		value, present := values[column.Name]
		if !present {
			continue
		}
		if value == nil && !column.Nullable {
			return nil, bad(fmt.Sprintf("NOT NULL constraint failed: %s.%s", table.Name, column.Name))
		}
	}
	row := map[string]any{}
	for _, column := range table.Columns {
		if value, ok := values[column.Name]; ok {
			row[column.Name] = value
		}
	}

	// Stage the insert inside the transaction. The previous slice is restored
	// on rollback, just as SQLite removes the row on ROLLBACK.
	originalRows := append([]map[string]any{}, f.data[table.Name]...)
	saved := f.insertRowLocked(table, row)
	hook := "after_rollback"
	if outcome == "commit" {
		hook = "after_commit"
	}
	hooks := newPendingHooks(hook)
	callbacksBeforeOutcome := append([]string{}, hooks.fired...)
	committed := outcome == "commit"
	if !committed {
		f.data[table.Name] = originalRows
	}
	hooks.fire()
	var resultRow any
	if committed {
		resultRow = cloneRow(saved)
	}
	return map[string]any{
		"outcome": outcome, "committed": committed, "row": resultRow, "errors": map[string]any{},
		"callbacks_before_outcome": callbacksBeforeOutcome, "callbacks": hooks.fired,
	}, nil
}

// PostHTTP handles the /posts routes and returns (status, body).
func (f *Fixture) PostHTTP(method, path string, body []byte) (int, any) {
	f.mu.Lock()
	defer f.mu.Unlock()
	table, _ := tableByName("posts")
	if path == "/posts" {
		switch method {
		case "GET":
			rows := make([]map[string]any, 0, len(f.data["posts"]))
			for _, row := range f.data["posts"] {
				rows = append(rows, cloneRow(row))
			}
			sortRows(table, rows, nil)
			return 200, map[string]any{"posts": rows}
		case "POST":
			value, err := decodeJSON(body)
			if err != nil {
				return 400, map[string]any{"error": "invalid JSON"}
			}
			object, ok := value.(map[string]any)
			if !ok {
				return 400, map[string]any{"error": "invalid JSON"}
			}
			for key := range object {
				if key != "id" && key != "user_id" && key != "title" && key != "body" && key != "published" {
					return 400, map[string]any{"error": "invalid JSON"}
				}
			}
			model := models["Post"]
			outcome, apiErr := f.modelSaveLocked(FormatUTC(f.clock), "Post", model, table, object, "")
			if apiErr != nil {
				return apiErr.status, map[string]any{"error": apiErr.message}
			}
			result := outcome.(map[string]any)
			if errorsMap, _ := result["errors"].(map[string]any); len(errorsMap) > 0 {
				return 422, map[string]any{"errors": errorsMap}
			}
			return 201, map[string]any{"post": result["row"]}
		}
		return 404, map[string]any{"error": "not found"}
	}
	if strings.HasPrefix(path, "/posts/") {
		idText := strings.TrimPrefix(path, "/posts/")
		if strings.Contains(idText, "/") {
			return 404, map[string]any{"error": "not found"}
		}
		id, err := strconv.ParseInt(strings.TrimSpace(idText), 10, 64)
		if err != nil {
			return 404, map[string]any{"error": "not found"}
		}
		switch method {
		case "GET":
			row := f.findRowLocked(table, id)
			if row == nil {
				return 404, map[string]any{"error": "not found"}
			}
			return 200, map[string]any{"post": cloneRow(row)}
		case "PATCH":
			value, err := decodeJSON(body)
			if err != nil {
				return 400, map[string]any{"error": "invalid JSON"}
			}
			object, ok := value.(map[string]any)
			if !ok {
				return 400, map[string]any{"error": "invalid JSON"}
			}
			for key := range object {
				if key != "user_id" && key != "title" && key != "body" && key != "published" {
					return 400, map[string]any{"error": "unknown field"}
				}
			}
			if f.findRowLocked(table, id) == nil {
				return 404, map[string]any{"error": "not found"}
			}
			model := models["Post"]
			outcome, apiErr := f.modelUpdateLocked(FormatUTC(f.clock), "Post", model, table, id, object, "")
			if apiErr != nil {
				return apiErr.status, map[string]any{"error": apiErr.message}
			}
			result := outcome.(map[string]any)
			if errorsMap, _ := result["errors"].(map[string]any); len(errorsMap) > 0 {
				return 422, map[string]any{"errors": errorsMap}
			}
			return 200, map[string]any{"post": result["row"]}
		case "DELETE":
			row := f.findRowLocked(table, id)
			if row == nil {
				return 404, map[string]any{"error": "not found"}
			}
			f.deleteRowLocked(table, row)
			return 200, map[string]any{"deleted": 1}
		}
		return 404, map[string]any{"error": "not found"}
	}
	return 404, map[string]any{"error": "not found"}
}

// The SQL below supports the small SELECT shape used by extended ORM cases:
// SELECT columns FROM table [WHERE comparisons] [ORDER BY ...] [LIMIT/OFFSET].
// Write statements are accepted and return an empty rows array.

type sqlToken struct {
	kind string // word, number, string, op, punct, param
	text string
}

func tokenizeSQL(statement string) ([]sqlToken, error) {
	var tokens []sqlToken
	runes := []rune(statement)
	for index := 0; index < len(runes); {
		char := runes[index]
		if unicode.IsSpace(char) {
			index++
			continue
		}
		if char == '?' {
			tokens = append(tokens, sqlToken{kind: "param", text: "?"})
			index++
			continue
		}
		if char == '\'' {
			index++
			var builder strings.Builder
			closed := false
			for index < len(runes) {
				if runes[index] == '\'' {
					if index+1 < len(runes) && runes[index+1] == '\'' {
						builder.WriteRune('\'')
						index += 2
						continue
					}
					index++
					closed = true
					break
				}
				builder.WriteRune(runes[index])
				index++
			}
			if !closed {
				return nil, fmt.Errorf("unterminated string in sql")
			}
			tokens = append(tokens, sqlToken{kind: "string", text: builder.String()})
			continue
		}
		if strings.ContainsRune(",()", char) {
			tokens = append(tokens, sqlToken{kind: "punct", text: string(char)})
			index++
			continue
		}
		if strings.ContainsRune("=<>!", char) {
			start := index
			index++
			if index < len(runes) {
				next := runes[index]
				if (char == '>' || char == '<' || char == '!') && next == '=' || (char == '<' && next == '>') {
					index++
				}
			}
			tokens = append(tokens, sqlToken{kind: "op", text: string(runes[start:index])})
			continue
		}
		if unicode.IsDigit(char) || char == '-' && index+1 < len(runes) && unicode.IsDigit(runes[index+1]) {
			start := index
			index++
			for index < len(runes) && (unicode.IsDigit(runes[index]) || runes[index] == '.') {
				index++
			}
			tokens = append(tokens, sqlToken{kind: "number", text: string(runes[start:index])})
			continue
		}
		if unicode.IsLetter(char) || char == '_' {
			start := index
			index++
			for index < len(runes) && (unicode.IsLetter(runes[index]) || unicode.IsDigit(runes[index]) || runes[index] == '_' || runes[index] == '.') {
				index++
			}
			tokens = append(tokens, sqlToken{kind: "word", text: string(runes[start:index])})
			continue
		}
		return nil, fmt.Errorf("unsupported sql character `%c`", char)
	}
	return tokens, nil
}

func (f *Fixture) handleSQLLocked(object map[string]any) (any, *apiError) {
	statement, ok := object["statement"].(string)
	if !ok {
		return nil, bad("sql op requires a statement string")
	}
	var binds []any
	if bindsValue, ok := object["binds"]; ok {
		array, ok := bindsValue.([]any)
		if !ok {
			return nil, bad("sql binds must be an array")
		}
		binds = array
	}
	tokens, err := tokenizeSQL(statement)
	if err != nil {
		return nil, bad("sql prepare failed: " + err.Error())
	}
	if len(tokens) == 0 {
		return nil, bad("sql prepare failed: empty statement")
	}
	first := strings.ToUpper(tokens[0].text)
	if first != "SELECT" {
		if first == "INSERT" || first == "UPDATE" || first == "DELETE" || first == "CREATE" || first == "DROP" || first == "PRAGMA" || first == "REPLACE" {
			return map[string]any{"rows": []any{}}, nil
		}
		return nil, bad(fmt.Sprintf("sql prepare failed: unsupported statement `%s`", first))
	}
	position := 1
	var selected []string
	if position < len(tokens) && tokens[position].text == "*" {
		selected = []string{"*"}
		position++
	} else {
		for position < len(tokens) {
			if tokens[position].kind != "word" {
				return nil, bad("sql prepare failed: invalid select column")
			}
			selected = append(selected, tokens[position].text)
			position++
			if position < len(tokens) && tokens[position].text == "," {
				position++
				continue
			}
			break
		}
	}
	if position >= len(tokens) || strings.ToUpper(tokens[position].text) != "FROM" {
		return nil, bad("sql prepare failed: expected FROM")
	}
	position++
	if position >= len(tokens) || tokens[position].kind != "word" {
		return nil, bad("sql prepare failed: expected table name")
	}
	table, tableErr := tableByName(tokens[position].text)
	if tableErr != nil {
		return nil, bad("sql prepare failed: " + tableErr.Error())
	}
	position++
	var conditions []sqlCondition
	bindCount := 0
	if position < len(tokens) && strings.ToUpper(tokens[position].text) == "WHERE" {
		position++
		for {
			if position >= len(tokens) || tokens[position].kind != "word" {
				return nil, bad("sql prepare failed: expected where column")
			}
			columnName := tokens[position].text
			if table.Column(columnName) == nil {
				return nil, bad(fmt.Sprintf("sql prepare failed: no such column: %s", columnName))
			}
			position++
			if position >= len(tokens) || tokens[position].kind != "op" {
				return nil, bad("sql prepare failed: expected comparison operator")
			}
			op := tokens[position].text
			position++
			if position >= len(tokens) {
				return nil, bad("sql prepare failed: expected comparison value")
			}
			item := sqlCondition{column: columnName, op: op}
			token := tokens[position]
			switch token.kind {
			case "param":
				item.bind = true
				item.bindIndex = bindCount
				bindCount++
			case "number", "string":
				item.value = token.text
			case "word":
				switch strings.ToUpper(token.text) {
				case "NULL":
					item.value = nil
				case "TRUE":
					item.value = true
				case "FALSE":
					item.value = false
				default:
					return nil, bad("sql prepare failed: unsupported where value")
				}
			default:
				return nil, bad("sql prepare failed: unsupported where value")
			}
			conditions = append(conditions, item)
			position++
			if position < len(tokens) && tokens[position].kind == "word" {
				keyword := strings.ToUpper(tokens[position].text)
				if keyword == "AND" || keyword == "OR" {
					if keyword == "OR" {
						return nil, bad("sql prepare failed: OR is not supported")
					}
					position++
					continue
				}
			}
			break
		}
	}
	var order []orderField
	if position < len(tokens) && strings.ToUpper(tokens[position].text) == "ORDER" {
		position++
		if position >= len(tokens) || strings.ToUpper(tokens[position].text) != "BY" {
			return nil, bad("sql prepare failed: expected BY")
		}
		position++
		for position < len(tokens) {
			if tokens[position].kind != "word" {
				return nil, bad("sql prepare failed: expected order column")
			}
			name := tokens[position].text
			if table.Column(name) == nil {
				return nil, bad(fmt.Sprintf("sql prepare failed: no such column: %s", name))
			}
			field := orderField{name: name}
			position++
			if position < len(tokens) && tokens[position].kind == "word" {
				keyword := strings.ToUpper(tokens[position].text)
				if keyword == "DESC" {
					field.desc = true
					position++
				} else if keyword == "ASC" {
					position++
				}
			}
			order = append(order, field)
			if position < len(tokens) && tokens[position].text == "," {
				position++
				continue
			}
			break
		}
	}
	var limit, offset *int64
	for position < len(tokens) {
		keyword := strings.ToUpper(tokens[position].text)
		if keyword == "LIMIT" || keyword == "OFFSET" {
			position++
			if position >= len(tokens) {
				return nil, bad("sql prepare failed: expected LIMIT value")
			}
			valueToken := tokens[position]
			var number int64
			if valueToken.kind == "number" {
				parsed, err := strconv.ParseInt(valueToken.text, 10, 64)
				if err != nil {
					return nil, bad("sql prepare failed: invalid LIMIT value")
				}
				number = parsed
			} else if valueToken.kind == "param" {
				if bindCount >= len(binds) {
					return nil, bad("sql query failed: not enough bind values")
				}
				parsed, ok := decodeNumber(binds[bindCount])
				if !ok {
					return nil, bad("sql prepare failed: invalid LIMIT value")
				}
				number = parsed
				bindCount++
			} else {
				return nil, bad("sql prepare failed: invalid LIMIT value")
			}
			if keyword == "LIMIT" {
				limit = &number
			} else {
				offset = &number
			}
			position++
			continue
		}
		return nil, bad("sql prepare failed: unexpected token `" + tokens[position].text + "`")
	}
	rows := f.data[table.Name]
	matched := []map[string]any{}
	for _, row := range rows {
		okMatch := true
		for _, item := range conditions {
			var operand any
			if item.bind {
				if item.bindIndex >= len(binds) {
					return nil, bad("sql query failed: not enough bind values")
				}
				operand = binds[item.bindIndex]
			} else {
				operand = item.value
			}
			column := table.Column(item.column)
			matchedCond := compareSQL(column, row[item.column], item.op, operand)
			if !matchedCond {
				okMatch = false
				break
			}
		}
		if okMatch {
			matched = append(matched, row)
		}
	}
	sortRows(table, matched, order)
	if offset != nil {
		if *offset >= int64(len(matched)) {
			matched = []map[string]any{}
		} else {
			matched = matched[*offset:]
		}
	}
	if limit != nil && *limit < int64(len(matched)) {
		matched = matched[:*limit]
	}
	columns := selected
	if len(columns) == 1 && columns[0] == "*" {
		columns = columns[:0]
		for _, column := range table.Columns {
			columns = append(columns, column.Name)
		}
	}
	for _, name := range columns {
		if table.Column(name) == nil {
			return nil, bad(fmt.Sprintf("sql prepare failed: no such column: %s", name))
		}
	}
	output := make([]any, 0, len(matched))
	for _, row := range matched {
		out := map[string]any{}
		for _, name := range columns {
			out[name] = row[name]
		}
		output = append(output, out)
	}
	return map[string]any{"rows": output}, nil
}

type sqlCondition struct {
	column    string
	op        string
	value     any
	bindIndex int
	bind      bool
}

func compareSQL(column *ColumnDef, rowValue any, op string, operand any) bool {
	if operand == nil || rowValue == nil {
		if op == "=" || op == "IS" {
			return operand == nil && rowValue == nil
		}
		return false
	}
	var comparison int
	switch column.Kind {
	case "integer":
		left, leftOK := decodeNumber(rowValue)
		right, rightOK := operandValue(operand)
		if !leftOK || !rightOK {
			return false
		}
		if left < right {
			comparison = -1
		} else if left > right {
			comparison = 1
		}
	case "boolean":
		left, leftOK := rowValue.(bool)
		right, rightOK := operand.(bool)
		if !leftOK || !rightOK {
			return false
		}
		if !left && right {
			comparison = -1
		} else if left && !right {
			comparison = 1
		}
	case "text", "timestamp":
		left, leftOK := rowValue.(string)
		right, rightOK := operand.(string)
		if !leftOK || !rightOK {
			return false
		}
		comparison = strings.Compare(left, right)
	default:
		return false
	}
	switch op {
	case "=":
		return comparison == 0
	case "!=", "<>":
		return comparison != 0
	case ">":
		return comparison > 0
	case ">=":
		return comparison >= 0
	case "<":
		return comparison < 0
	case "<=":
		return comparison <= 0
	}
	return false
}

func operandValue(operand any) (int64, bool) {
	if text, ok := operand.(string); ok {
		number, err := strconv.ParseInt(text, 10, 64)
		return number, err == nil
	}
	return decodeNumber(operand)
}
