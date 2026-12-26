package fixture

import (
	"fmt"
	"net/http"
	"sort"
	"strconv"
	"strings"
	"time"
)

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

type jobRecord struct {
	ID       int64
	Queue    string
	Kind     string
	Payload  map[string]any
	Attempts int64
}

func (r jobRecord) public() map[string]any {
	return map[string]any{
		"id":       r.ID,
		"queue":    r.Queue,
		"kind":     r.Kind,
		"payload":  r.Payload,
		"attempts": r.Attempts,
	}
}

type jobTransition struct {
	Month   int
	Week    string
	Weekday int
	Hour    int
	Minute  int
}

func (t jobTransition) public() map[string]any {
	return map[string]any{
		"month":   t.Month,
		"week":    t.Week,
		"weekday": t.Weekday,
		"hour":    t.Hour,
		"minute":  t.Minute,
	}
}

func (t jobTransition) equal(other jobTransition) bool {
	return t == other
}

type jobTimezone struct {
	Name           string
	StandardOffset int64
	DaylightOffset *int64
	DstStart       *jobTransition
	DstEnd         *jobTransition
}

func (z jobTimezone) public() map[string]any {
	public := map[string]any{
		"name":                    z.Name,
		"standard_offset_seconds": z.StandardOffset,
	}
	if z.DaylightOffset != nil {
		public["daylight_offset_seconds"] = *z.DaylightOffset
		if z.DstStart != nil {
			public["dst_start"] = z.DstStart.public()
		}
		if z.DstEnd != nil {
			public["dst_end"] = z.DstEnd.public()
		}
	}
	return public
}

func (z jobTimezone) hasDST() bool {
	return z.DaylightOffset != nil && z.DstStart != nil && z.DstEnd != nil
}

type jobLeaderConfig struct {
	Owner string
	TTL   int64
}

type jobLeaseRecord struct {
	Has        bool
	Owner      string
	Token      int64
	AcquiredAt int64
	ExpiresAt  int64
	Active     bool
}

type jobDefinition struct {
	Name          string
	Cron          string
	MissedRun     string
	Timezone      jobTimezone
	Hook          string
	FailRemaining int
	Seeded        bool
	NextRun       *int64
	LastRun       *int64
	Runs          int64
	Failures      int64
	Skipped       int64
	Coalesced     int64
}

func jobOptionalInt(value *int64) any {
	if value == nil {
		return nil
	}
	return *value
}

func (d *jobDefinition) public() map[string]any {
	var state any
	if d.Seeded {
		state = map[string]any{
			"next_run":  jobOptionalInt(d.NextRun),
			"last_run":  jobOptionalInt(d.LastRun),
			"runs":      d.Runs,
			"failures":  d.Failures,
			"skipped":   d.Skipped,
			"coalesced": d.Coalesced,
		}
	}
	return map[string]any{
		"name":       d.Name,
		"cron":       d.Cron,
		"missed_run": d.MissedRun,
		"timezone":   d.Timezone.public(),
		"hook":       d.Hook,
		"state":      state,
	}
}

type jobsState struct {
	records          []jobRecord
	nextID           int64
	defs             map[string]*jobDefinition
	leader           *jobLeaderConfig
	lease            jobLeaseRecord
	schedulerHeld    bool
	schedulerOwner   string
	schedulerToken   int64
	schedulerExpires int64
	fixtureHeld      bool
	fixtureOwner     string
	fixtureToken     int64
}

func (j *jobsState) reset() {
	*j = jobsState{nextID: 1, defs: map[string]*jobDefinition{}}
}

func (j *jobsState) tryAcquire(owner string, ttl, now int64) (int64, int64, bool) {
	if j.lease.Has && j.lease.Active && j.lease.ExpiresAt > now {
		return 0, 0, false
	}
	token := int64(1)
	if j.lease.Has {
		token = j.lease.Token + 1
	}
	expires := now + ttl
	j.lease = jobLeaseRecord{
		Has:        true,
		Owner:      owner,
		Token:      token,
		AcquiredAt: now,
		ExpiresAt:  expires,
		Active:     true,
	}
	return token, expires, true
}

func (j *jobsState) leaseCurrent(now int64) (string, int64, bool) {
	if j.lease.Has && j.lease.Active && j.lease.ExpiresAt > now {
		return j.lease.Owner, j.lease.ExpiresAt, true
	}
	return "", 0, false
}

func (j *jobsState) leaseRenew(owner string, token, expectedExpires, ttl, now int64) (int64, bool) {
	if !j.lease.Has || !j.lease.Active || j.lease.Owner != owner || j.lease.Token != token || j.lease.ExpiresAt != expectedExpires {
		return 0, false
	}
	if now >= expectedExpires {
		return 0, false
	}
	j.lease.ExpiresAt = now + ttl
	return j.lease.ExpiresAt, true
}

func (j *jobsState) leaseRelease(owner string, token int64) bool {
	if !j.lease.Has || !j.lease.Active || j.lease.Owner != owner || j.lease.Token != token {
		return false
	}
	j.lease.Active = false
	return true
}

func (j *jobsState) releaseSchedulerLease() {
	if j.schedulerHeld {
		j.leaseRelease(j.schedulerOwner, j.schedulerToken)
		j.schedulerHeld = false
	}
}

// ---------------------------------------------------------------------------
// Validation helpers
// ---------------------------------------------------------------------------

func jobsObject(raw []byte) (map[string]any, *apiError) {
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

func jobsCheckFields(object map[string]any, allowed ...string) *apiError {
	keys := make([]string, 0, len(object))
	for key := range object {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	for _, key := range keys {
		found := false
		for _, name := range allowed {
			if key == name {
				found = true
				break
			}
		}
		if !found {
			return bad("unknown field `" + key + "`")
		}
	}
	return nil
}

func jobsRequiredString(object map[string]any, name string) (string, *apiError) {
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

func jobsNonNegativeInt(object map[string]any, name string) (int64, *apiError) {
	value, ok := object[name]
	if !ok {
		return 0, bad("`" + name + "` is required")
	}
	number, ok := asInt64(value)
	if !ok || number < 0 {
		return 0, bad("`" + name + "` must be a non-negative integer")
	}
	return number, nil
}

func jobsBoundedOptional(object map[string]any, name string, min, max int64) (int64, bool, *apiError) {
	value, ok := object[name]
	if !ok {
		return 0, false, nil
	}
	number, ok := asInt64(value)
	if !ok || number < min || number > max {
		return 0, false, bad(fmt.Sprintf("`%s` must be an integer from %d to %d", name, min, max))
	}
	return number, true, nil
}

func jobsValidIdentifier(text string) bool {
	if len(text) == 0 || len(text) > 64 {
		return false
	}
	for _, b := range []byte(text) {
		if (b >= 'a' && b <= 'z') || (b >= '0' && b <= '9') || b == '.' || b == '_' || b == '-' {
			continue
		}
		return false
	}
	return true
}

func jobsIdentifier(object map[string]any, field string) (string, *apiError) {
	text, apiErr := jobsRequiredString(object, field)
	if apiErr != nil {
		return "", apiErr
	}
	if !jobsValidIdentifier(text) {
		return "", bad("`" + field + "` must be 1 to 64 lowercase letters, digits, `.`, `_` or `-`")
	}
	return text, nil
}

// ---------------------------------------------------------------------------
// Queue routes
// ---------------------------------------------------------------------------

func jobsValidateWorkPayload(payload map[string]any) (map[string]any, *apiError) {
	if apiErr := jobsCheckFields(payload, "fail_times", "max_attempts", "discard", "message"); apiErr != nil {
		return nil, apiErr
	}
	failTimes, present, apiErr := jobsBoundedOptional(payload, "fail_times", 0, 1000)
	if apiErr != nil {
		return nil, apiErr
	}
	if !present {
		failTimes = 0
	}
	maxAttempts, present, apiErr := jobsBoundedOptional(payload, "max_attempts", 1, 1000)
	if apiErr != nil {
		return nil, apiErr
	}
	if !present {
		maxAttempts = 1
	}
	discard := false
	if value, ok := payload["discard"]; ok {
		typed, ok := value.(bool)
		if !ok {
			return nil, bad("`discard` must be a boolean")
		}
		discard = typed
	}
	message := "job failed"
	if value, ok := payload["message"]; ok {
		text, ok := value.(string)
		if !ok || len(text) == 0 || len(text) > 200 {
			return nil, bad("`message` must be a non-empty string of at most 200 bytes")
		}
		message = text
	}
	return map[string]any{
		"fail_times":   failTimes,
		"max_attempts": maxAttempts,
		"discard":      discard,
		"message":      message,
	}, nil
}

func (f *Fixture) jobsQueueList() (int, any) {
	jobs := make([]any, 0, len(f.jobs.records))
	for _, record := range f.jobs.records {
		jobs = append(jobs, record.public())
	}
	return http.StatusOK, map[string]any{"jobs": jobs}
}

func (f *Fixture) jobsQueueEnqueue(raw []byte) (int, any) {
	object, apiErr := jobsObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := jobsCheckFields(object, "kind", "payload"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	kind, apiErr := jobsIdentifier(object, "kind")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	var payload map[string]any
	if kind == "work" {
		var source map[string]any
		value, ok := object["payload"]
		if !ok {
			source = map[string]any{}
		} else {
			typed, ok := value.(map[string]any)
			if !ok {
				return apiErrorResponse(bad("`payload` must be a JSON object"))
			}
			source = typed
		}
		normalized, apiErr := jobsValidateWorkPayload(source)
		if apiErr != nil {
			return apiErrorResponse(apiErr)
		}
		payload = normalized
	} else {
		value, ok := object["payload"]
		if !ok {
			payload = map[string]any{}
		} else {
			typed, ok := value.(map[string]any)
			if !ok {
				return apiErrorResponse(bad("`payload` must be a JSON object"))
			}
			payload = typed
		}
	}
	record := jobRecord{
		ID:       f.jobs.nextID,
		Queue:    "default",
		Kind:     kind,
		Payload:  payload,
		Attempts: 0,
	}
	f.jobs.nextID++
	f.jobs.records = append(f.jobs.records, record)
	return http.StatusCreated, map[string]any{"job": record.public()}
}

func jobsPayloadInt(payload map[string]any, name string, fallback int64) int64 {
	value, ok := payload[name]
	if !ok {
		return fallback
	}
	number, ok := asInt64(value)
	if !ok {
		return fallback
	}
	return number
}

func jobsOutcome(status string, attempts int64, errText any) map[string]any {
	return map[string]any{
		"status":   status,
		"queue":    "default",
		"attempts": attempts,
		"error":    errText,
	}
}

func (f *Fixture) jobsPerformRecord(record jobRecord) map[string]any {
	switch record.Kind {
	case "echo", "scheduled":
		return jobsOutcome("succeeded", 1, nil)
	case "work":
		failTimes := jobsPayloadInt(record.Payload, "fail_times", 0)
		maxAttempts := jobsPayloadInt(record.Payload, "max_attempts", 1)
		if maxAttempts < 1 {
			maxAttempts = 1
		}
		discard := false
		if value, ok := record.Payload["discard"].(bool); ok {
			discard = value
		}
		message := "job failed"
		if value, ok := record.Payload["message"].(string); ok {
			message = value
		}
		attempts := int64(0)
		calls := int64(0)
		for {
			attempts++
			calls++
			if calls > failTimes {
				return jobsOutcome("succeeded", attempts, nil)
			}
			if discard {
				return jobsOutcome("discarded", attempts, message)
			}
			if attempts >= maxAttempts {
				return jobsOutcome("failed", attempts, message)
			}
		}
	default:
		return jobsOutcome("failed", 0, fmt.Sprintf("no decoder is registered for job kind `%s`; register it before the worker starts", record.Kind))
	}
}

func (f *Fixture) jobsQueueRun(raw []byte) (int, any) {
	object, apiErr := jobsObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := jobsCheckFields(object, "limit"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	limit, hasLimit, apiErr := jobsBoundedOptional(object, "limit", 1, 1000)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	outcomes := make([]any, 0)
	for len(f.jobs.records) > 0 {
		if hasLimit && int64(len(outcomes)) >= limit {
			break
		}
		record := f.jobs.records[0]
		f.jobs.records = f.jobs.records[1:]
		outcomes = append(outcomes, f.jobsPerformRecord(record))
	}
	return http.StatusOK, map[string]any{
		"outcomes":  outcomes,
		"remaining": len(f.jobs.records),
	}
}

func (f *Fixture) jobsQueueReopen() (int, any) {
	f.jobs.releaseSchedulerLease()
	return http.StatusOK, map[string]any{"reopened": true}
}

// ---------------------------------------------------------------------------
// Timezone parsing and civil/DST helpers
// ---------------------------------------------------------------------------

func jobsParseTransition(value any) (jobTransition, *apiError) {
	invalid := bad("the time zone is invalid")
	object, ok := value.(map[string]any)
	if !ok || len(object) != 5 {
		return jobTransition{}, invalid
	}
	for _, key := range []string{"month", "week", "weekday", "hour", "minute"} {
		if _, ok := object[key]; !ok {
			return jobTransition{}, invalid
		}
	}
	if jobsCheckFields(object, "month", "week", "weekday", "hour", "minute") != nil {
		return jobTransition{}, invalid
	}
	bounded := func(name string, min, max int64) (int, bool) {
		number, ok := asInt64(object[name])
		if !ok || number < min || number > max {
			return 0, false
		}
		return int(number), true
	}
	month, ok := bounded("month", 1, 12)
	if !ok {
		return jobTransition{}, invalid
	}
	weekday, ok := bounded("weekday", 0, 6)
	if !ok {
		return jobTransition{}, invalid
	}
	hour, ok := bounded("hour", 0, 23)
	if !ok {
		return jobTransition{}, invalid
	}
	minute, ok := bounded("minute", 0, 59)
	if !ok {
		return jobTransition{}, invalid
	}
	week, ok := object["week"].(string)
	if !ok {
		return jobTransition{}, invalid
	}
	switch week {
	case "first", "second", "third", "fourth", "last":
	default:
		return jobTransition{}, invalid
	}
	return jobTransition{Month: month, Week: week, Weekday: weekday, Hour: hour, Minute: minute}, nil
}

func jobsParseTimezone(object map[string]any) (jobTimezone, *apiError) {
	invalid := bad("the time zone is invalid")
	value, present := object["timezone"]
	if !present {
		return jobTimezone{Name: "UTC", StandardOffset: 0}, nil
	}
	zoneObject, ok := value.(map[string]any)
	if !ok {
		return jobTimezone{}, invalid
	}
	if jobsCheckFields(zoneObject, "name", "standard_offset_seconds", "daylight_offset_seconds", "dst_start", "dst_end") != nil {
		return jobTimezone{}, invalid
	}
	name := "UTC"
	if value, ok := zoneObject["name"]; ok {
		text, ok := value.(string)
		if !ok || strings.TrimSpace(text) == "" || len(text) > 100 {
			return jobTimezone{}, invalid
		}
		name = text
	}
	standard := int64(0)
	if value, ok := zoneObject["standard_offset_seconds"]; ok {
		number, ok := asInt64(value)
		if !ok || number < -64800 || number > 64800 {
			return jobTimezone{}, invalid
		}
		standard = number
	}
	var daylight *int64
	if value, ok := zoneObject["daylight_offset_seconds"]; ok {
		number, ok := asInt64(value)
		if !ok || number < -64800 || number > 64800 {
			return jobTimezone{}, invalid
		}
		daylight = &number
	}
	_, hasStart := zoneObject["dst_start"]
	_, hasEnd := zoneObject["dst_end"]
	hasRules := hasStart || hasEnd
	if daylight == nil && !hasRules {
		return jobTimezone{Name: name, StandardOffset: standard}, nil
	}
	if daylight == nil || !(hasStart && hasEnd) {
		return jobTimezone{}, invalid
	}
	start, apiErr := jobsParseTransition(zoneObject["dst_start"])
	if apiErr != nil {
		return jobTimezone{}, invalid
	}
	end, apiErr := jobsParseTransition(zoneObject["dst_end"])
	if apiErr != nil {
		return jobTimezone{}, invalid
	}
	if *daylight <= standard || *daylight-standard > 3*3600 || start.equal(end) {
		return jobTimezone{}, invalid
	}
	return jobTimezone{
		Name:           name,
		StandardOffset: standard,
		DaylightOffset: daylight,
		DstStart:       &start,
		DstEnd:         &end,
	}, nil
}

func jobsWeekday(year, month, day int) int {
	return int(time.Date(year, time.Month(month), day, 0, 0, 0, 0, time.UTC).Weekday())
}

func jobsDaysInMonth(year, month int) int {
	return time.Date(year, time.Month(month)+1, 0, 0, 0, 0, 0, time.UTC).Day()
}

func jobsCivilEpoch(year, month, day, hour, minute int) int64 {
	return time.Date(year, time.Month(month), day, hour, minute, 0, 0, time.UTC).Unix()
}

func jobsOccurrenceDay(year int, rule jobTransition) int {
	firstWeekday := jobsWeekday(year, rule.Month, 1)
	offset := (rule.Weekday - firstWeekday) % 7
	if offset < 0 {
		offset += 7
	}
	switch rule.Week {
	case "first":
		return 1 + offset
	case "second":
		return 1 + offset + 7
	case "third":
		return 1 + offset + 14
	case "fourth":
		return 1 + offset + 21
	default:
		lastDay := jobsDaysInMonth(year, rule.Month)
		lastWeekday := jobsWeekday(year, rule.Month, lastDay)
		delta := (lastWeekday - rule.Weekday) % 7
		if delta < 0 {
			delta += 7
		}
		return lastDay - delta
	}
}

func jobsTransitionLocalScalar(year int, rule jobTransition) int64 {
	day := jobsOccurrenceDay(year, rule)
	return jobsCivilEpoch(year, rule.Month, day, rule.Hour, rule.Minute)
}

func jobsDSTActiveAt(epoch int64, zone jobTimezone) bool {
	year := time.Unix(epoch, 0).UTC().Year()
	type event struct {
		at       int64
		daylight bool
	}
	events := make([]event, 0, 6)
	for probe := year - 1; probe <= year+1; probe++ {
		start := jobsTransitionLocalScalar(probe, *zone.DstStart) - zone.StandardOffset
		end := jobsTransitionLocalScalar(probe, *zone.DstEnd) - *zone.DaylightOffset
		events = append(events, event{at: start, daylight: true}, event{at: end, daylight: false})
	}
	sort.Slice(events, func(i, j int) bool {
		if events[i].at != events[j].at {
			return events[i].at < events[j].at
		}
		return !events[i].daylight && events[j].daylight
	})
	active := false
	for _, item := range events {
		if item.at <= epoch {
			active = item.daylight
		} else {
			break
		}
	}
	return active
}

func jobsOffsetAt(epoch int64, zone jobTimezone) int64 {
	if !zone.hasDST() {
		return zone.StandardOffset
	}
	year := time.Unix(epoch, 0).UTC().Year()
	if year < -9999 || year > 10000 {
		return zone.StandardOffset
	}
	if jobsDSTActiveAt(epoch, zone) {
		return *zone.DaylightOffset
	}
	return zone.StandardOffset
}

func jobsResolveLocal(localScalar int64, zone jobTimezone) []int64 {
	if !zone.hasDST() {
		return []int64{localScalar - zone.StandardOffset}
	}
	candidates := make([]int64, 0, 2)
	for _, offset := range []int64{zone.StandardOffset, *zone.DaylightOffset} {
		candidate := localScalar - offset
		if jobsOffsetAt(candidate, zone) == offset {
			candidates = append(candidates, candidate)
		}
	}
	switch len(candidates) {
	case 0:
		return []int64{localScalar - zone.StandardOffset}
	case 1:
		return candidates
	default:
		if candidates[0] > candidates[1] {
			candidates[0], candidates[1] = candidates[1], candidates[0]
		}
		return candidates
	}
}

// ---------------------------------------------------------------------------
// Cron parser and next-occurrence search
// ---------------------------------------------------------------------------

type cronSchedule struct {
	minutes         uint64
	hours           uint64
	daysOfMonth     uint64
	months          uint64
	daysOfWeek      uint64
	domUnrestricted bool
	dowUnrestricted bool
	source          string
}

var jobsMonthNames = map[string]int{
	"JAN": 1, "FEB": 2, "MAR": 3, "APR": 4, "MAY": 5, "JUN": 6,
	"JUL": 7, "AUG": 8, "SEP": 9, "OCT": 10, "NOV": 11, "DEC": 12,
}

var jobsWeekdayNames = map[string]int{
	"SUN": 0, "MON": 1, "TUE": 2, "WED": 3, "THU": 4, "FRI": 5, "SAT": 6,
}

func jobsParseCronValue(text string, min, max int, names map[string]int, isDOW bool) (int, bool) {
	if text == "" {
		return 0, false
	}
	if names != nil {
		if value, ok := names[strings.ToUpper(text)]; ok {
			return value, true
		}
	}
	for _, b := range []byte(text) {
		if b < '0' || b > '9' {
			return 0, false
		}
	}
	value, err := strconv.Atoi(text)
	if err != nil || value < min || value > max {
		return 0, false
	}
	return value, true
}

func jobsParseCronField(field string, min, max int, names map[string]int, isDOW bool) (uint64, bool) {
	if field == "" {
		return 0, false
	}
	if field == "*" {
		var bits uint64
		for value := min; value <= max; value++ {
			bits |= 1 << uint(value)
		}
		return bits, true
	}
	var bits uint64
	for _, part := range strings.Split(field, ",") {
		if part == "" {
			return 0, false
		}
		pieces := strings.Split(part, "/")
		if len(pieces) > 2 {
			return 0, false
		}
		base := pieces[0]
		if base == "" {
			return 0, false
		}
		step := 1
		hasStep := len(pieces) == 2
		if hasStep {
			stepText := pieces[1]
			if stepText == "" {
				return 0, false
			}
			for _, b := range []byte(stepText) {
				if b < '0' || b > '9' {
					return 0, false
				}
			}
			parsed, err := strconv.Atoi(stepText)
			if err != nil || parsed <= 0 {
				return 0, false
			}
			step = parsed
		}
		start, end := 0, 0
		if base == "*" {
			start, end = min, max
		} else if rangeParts := strings.Split(base, "-"); len(rangeParts) == 2 && rangeParts[0] != "" && rangeParts[1] != "" {
			left, okLeft := jobsParseCronValue(rangeParts[0], min, max, names, isDOW)
			right, okRight := jobsParseCronValue(rangeParts[1], min, max, names, isDOW)
			if !okLeft || !okRight || left > right {
				return 0, false
			}
			start, end = left, right
		} else {
			value, ok := jobsParseCronValue(base, min, max, names, isDOW)
			if !ok {
				return 0, false
			}
			start = value
			if hasStep {
				end = max
			} else {
				end = value
			}
		}
		for value := start; value <= end; value += step {
			bit := value
			if isDOW && value == 7 {
				bit = 0
			}
			bits |= 1 << uint(bit)
			if value+step <= value {
				break
			}
		}
	}
	return bits, true
}

func jobsParseCron(expression string) (*cronSchedule, bool) {
	source := strings.TrimSpace(expression)
	if source == "" {
		return nil, false
	}
	expanded := source
	if strings.HasPrefix(source, "@") {
		fields := strings.Fields(source)
		if len(fields) != 1 {
			return nil, false
		}
		switch strings.ToLower(fields[0]) {
		case "@yearly", "@annually":
			expanded = "0 0 1 1 *"
		case "@monthly":
			expanded = "0 0 1 * *"
		case "@weekly":
			expanded = "0 0 * * 0"
		case "@daily", "@midnight":
			expanded = "0 0 * * *"
		case "@hourly":
			expanded = "0 * * * *"
		default:
			return nil, false
		}
	}
	fields := strings.Fields(expanded)
	if len(fields) != 5 {
		return nil, false
	}
	minutes, ok := jobsParseCronField(fields[0], 0, 59, nil, false)
	if !ok {
		return nil, false
	}
	hours, ok := jobsParseCronField(fields[1], 0, 23, nil, false)
	if !ok {
		return nil, false
	}
	daysOfMonth, ok := jobsParseCronField(fields[2], 1, 31, nil, false)
	if !ok {
		return nil, false
	}
	months, ok := jobsParseCronField(fields[3], 1, 12, jobsMonthNames, false)
	if !ok {
		return nil, false
	}
	rawDaysOfWeek, ok := jobsParseCronField(fields[4], 0, 7, jobsWeekdayNames, true)
	if !ok {
		return nil, false
	}
	daysOfWeek := rawDaysOfWeek & 0x7f
	if rawDaysOfWeek&(1<<7) != 0 {
		daysOfWeek |= 1
	}
	return &cronSchedule{
		minutes:         minutes,
		hours:           hours,
		daysOfMonth:     daysOfMonth,
		months:          months,
		daysOfWeek:      daysOfWeek,
		domUnrestricted: fields[2] == "*",
		dowUnrestricted: fields[4] == "*",
		source:          source,
	}, true
}

func (c *cronSchedule) dayMatches(year, month, day int) bool {
	if (c.months>>uint(month))&1 == 0 {
		return false
	}
	domMatch := day >= 1 && day <= 31 && (c.daysOfMonth>>uint(day))&1 == 1
	weekday := jobsWeekday(year, month, day)
	dowMatch := (c.daysOfWeek>>uint(weekday))&1 == 1
	switch {
	case !c.domUnrestricted && !c.dowUnrestricted:
		return domMatch || dowMatch
	case !c.domUnrestricted:
		return domMatch
	case !c.dowUnrestricted:
		return dowMatch
	default:
		return true
	}
}

func (c *cronSchedule) nextN(after int64, count int, zone jobTimezone) []int64 {
	if count <= 0 {
		return []int64{}
	}
	offset := jobsOffsetAt(after, zone)
	localOfAfter := after + offset
	lookback := int64(0)
	if zone.hasDST() {
		delta := *zone.DaylightOffset - zone.StandardOffset
		if delta > 0 {
			lookback = delta + 60
		}
	}
	scanLocal := localOfAfter - lookback
	scanTime := time.Unix(scanLocal, 0).UTC()
	year, month, day := scanTime.Date()
	scanDay := time.Date(year, month, day, 0, 0, 0, 0, time.UTC)
	found := make([]int64, 0, count)
	maxSearchDays := 146097 + 2
	for dayOffset := 0; dayOffset <= maxSearchDays; dayOffset++ {
		y, mo, d := scanDay.Date()
		if c.dayMatches(y, int(mo), d) {
			dayCandidates := make([]int64, 0)
			dayBase := scanDay.Unix()
			for hour := 0; hour < 24; hour++ {
				if (c.hours>>uint(hour))&1 == 0 {
					continue
				}
				for minute := 0; minute < 60; minute++ {
					if (c.minutes>>uint(minute))&1 == 0 {
						continue
					}
					localScalar := dayBase + int64(hour)*3600 + int64(minute)*60
					for _, candidate := range jobsResolveLocal(localScalar, zone) {
						if candidate > after {
							dayCandidates = append(dayCandidates, candidate)
						}
					}
				}
			}
			if len(dayCandidates) > 0 {
				sort.Slice(dayCandidates, func(i, j int) bool { return dayCandidates[i] < dayCandidates[j] })
				for _, candidate := range dayCandidates {
					if len(found) > 0 && candidate <= found[len(found)-1] {
						continue
					}
					found = append(found, candidate)
					if len(found) == count {
						break
					}
				}
			}
		}
		if len(found) == count {
			break
		}
		scanDay = scanDay.AddDate(0, 0, 1)
	}
	return found
}

func (c *cronSchedule) nextAfter(after int64, zone jobTimezone) *int64 {
	next := c.nextN(after, 1, zone)
	if len(next) == 0 {
		return nil
	}
	value := next[0]
	return &value
}

// ---------------------------------------------------------------------------
// Scheduler routes
// ---------------------------------------------------------------------------

func (f *Fixture) schedulerNext(raw []byte) (int, any) {
	object, apiErr := jobsObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := jobsCheckFields(object, "cron", "after", "count", "timezone"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	cronRaw, apiErr := jobsRequiredString(object, "cron")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	after, apiErr := jobsNonNegativeInt(object, "after")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	count, present, apiErr := jobsBoundedOptional(object, "count", 1, 20)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if !present {
		return apiErrorResponse(bad("`count` is required"))
	}
	zone, apiErr := jobsParseTimezone(object)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	schedule, ok := jobsParseCron(cronRaw)
	if !ok {
		return apiErrorResponse(bad("the cron expression is invalid"))
	}
	occurrences := schedule.nextN(after, int(count), zone)
	return http.StatusOK, map[string]any{"occurrences": occurrences}
}

func (f *Fixture) schedulerJobsList() (int, any) {
	names := make([]string, 0, len(f.jobs.defs))
	for name := range f.jobs.defs {
		names = append(names, name)
	}
	sort.Strings(names)
	jobs := make([]any, 0, len(names))
	for _, name := range names {
		jobs = append(jobs, f.jobs.defs[name].public())
	}
	return http.StatusOK, map[string]any{"jobs": jobs}
}

func (f *Fixture) schedulerJobAdd(raw []byte) (int, any) {
	object, apiErr := jobsObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := jobsCheckFields(object, "name", "cron", "missed_run", "timezone", "hook"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	name, apiErr := jobsIdentifier(object, "name")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	cronRaw, apiErr := jobsRequiredString(object, "cron")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	missed := "run_once"
	if value, ok := object["missed_run"]; ok {
		text, ok := value.(string)
		if !ok || (text != "skip" && text != "run_once" && text != "run_all") {
			return apiErrorResponse(bad("`missed_run` must be skip, run_once or run_all"))
		}
		missed = text
	}
	zone, apiErr := jobsParseTimezone(object)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	hook := "queue"
	if value, ok := object["hook"]; ok {
		text, ok := value.(string)
		if !ok || (text != "queue" && text != "fail_once") {
			return apiErrorResponse(bad("`hook` must be queue or fail_once"))
		}
		hook = text
	}
	if _, ok := jobsParseCron(cronRaw); !ok {
		return apiErrorResponse(bad("the cron expression is invalid"))
	}
	if _, exists := f.jobs.defs[name]; exists {
		return apiErrorResponse(&apiError{status: http.StatusConflict, message: "job `" + name + "` is already registered"})
	}
	def := &jobDefinition{
		Name:      name,
		Cron:      strings.TrimSpace(cronRaw),
		MissedRun: missed,
		Timezone:  zone,
		Hook:      hook,
	}
	if hook == "fail_once" {
		def.FailRemaining = 1
	}
	f.jobs.defs[name] = def
	return http.StatusCreated, map[string]any{"job": def.public()}
}

func jobsSchedulerNextAfter(def *jobDefinition, after int64) (*int64, error) {
	schedule, ok := jobsParseCron(def.Cron)
	if !ok {
		return nil, fmt.Errorf("the cron expression is invalid")
	}
	return schedule.nextAfter(after, def.Timezone), nil
}

func (f *Fixture) jobsRunHook(def *jobDefinition, scheduledFor, ranAt int64, coalesced []int64) (bool, string) {
	if def.Hook == "fail_once" && def.FailRemaining > 0 {
		def.FailRemaining--
		return false, "scheduler hook failed"
	}
	if coalesced == nil {
		coalesced = []int64{}
	}
	payload := map[string]any{
		"job":           def.Name,
		"schedule":      def.Cron,
		"timezone":      def.Timezone.Name,
		"scheduled_for": scheduledFor,
		"ran_at":        ranAt,
		"coalesced":     coalesced,
	}
	record := jobRecord{
		ID:       f.jobs.nextID,
		Queue:    "default",
		Kind:     "scheduled",
		Payload:  payload,
		Attempts: 0,
	}
	f.jobs.nextID++
	f.jobs.records = append(f.jobs.records, record)
	return true, ""
}

type schedulerPlan struct {
	def     *jobDefinition
	due     []int64
	nextRun *int64
	seeded  bool
}

func (f *Fixture) jobsPlanSchedulerTick(now int64) ([]schedulerPlan, error) {
	names := make([]string, 0, len(f.jobs.defs))
	for name := range f.jobs.defs {
		names = append(names, name)
	}
	sort.Strings(names)
	plans := make([]schedulerPlan, 0, len(names))
	for _, name := range names {
		def := f.jobs.defs[name]
		schedule, ok := jobsParseCron(def.Cron)
		if !ok {
			return nil, fmt.Errorf("the cron expression is invalid")
		}
		var due []int64
		due = make([]int64, 0)
		var nextRun *int64
		seeded := false
		if !def.Seeded {
			seedAfter := now - 1
			first := schedule.nextAfter(seedAfter, def.Timezone)
			seeded = true
			if first != nil && *first == now {
				due = append(due, now)
				nextRun = schedule.nextAfter(now, def.Timezone)
			} else {
				nextRun = first
			}
		} else if def.NextRun != nil {
			at := *def.NextRun
			for {
				if at > now {
					value := at
					nextRun = &value
					break
				}
				due = append(due, at)
				if len(due) > 100000 {
					return nil, fmt.Errorf("job `%s` has more than 100000 due occurrences at %d; advance its state or use a coarser schedule", name, now)
				}
				next := schedule.nextAfter(at, def.Timezone)
				if next == nil {
					nextRun = nil
					break
				}
				if *next <= at {
					return nil, fmt.Errorf("schedule for job `%s` did not advance: %d followed %d", name, *next, at)
				}
				at = *next
			}
		}
		plans = append(plans, schedulerPlan{def: def, due: due, nextRun: nextRun, seeded: seeded})
	}
	return plans, nil
}

func (f *Fixture) schedulerTick(raw []byte) (int, any) {
	object, apiErr := jobsObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := jobsCheckFields(object, "now"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	now, apiErr := jobsNonNegativeInt(object, "now")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}

	var leadership any
	state := &f.jobs
	if state.leader != nil {
		config := state.leader
		if state.schedulerHeld && now < state.schedulerExpires {
			expires, ok := state.leaseRenew(config.Owner, state.schedulerToken, state.schedulerExpires, config.TTL, now)
			if !ok {
				return apiErrorResponse(bad("leader lease error: leadership was lost"))
			}
			state.schedulerExpires = expires
			leadership = map[string]any{"leader": map[string]any{
				"owner":         config.Owner,
				"fencing_token": state.schedulerToken,
				"expires_at":    expires,
			}}
		} else {
			state.schedulerHeld = false
			token, expires, ok := state.tryAcquire(config.Owner, config.TTL, now)
			if ok {
				state.schedulerHeld = true
				state.schedulerOwner = config.Owner
				state.schedulerToken = token
				state.schedulerExpires = expires
				leadership = map[string]any{"leader": map[string]any{
					"owner":         config.Owner,
					"fencing_token": token,
					"expires_at":    expires,
				}}
			} else {
				var holder any
				var expiresAt any
				if owner, tokenExpires, ok := state.leaseCurrent(now); ok {
					holder = owner
					expiresAt = tokenExpires
				}
				leadership = map[string]any{"not_leader": map[string]any{
					"holder":     holder,
					"expires_at": expiresAt,
				}}
				return http.StatusOK, map[string]any{
					"now":        now,
					"leadership": leadership,
					"jobs":       []any{},
				}
			}
		}
	}

	plans, err := f.jobsPlanSchedulerTick(now)
	if err != nil {
		return apiErrorResponse(bad(err.Error()))
	}
	reports := make([]any, 0)
	for _, plan := range plans {
		def := plan.def
		policy := def.MissedRun
		due := plan.due
		effectiveNext := plan.nextRun
		runs := make([]any, 0)
		skipped := make([]int64, 0)
		coalesced := make([]int64, 0)
		runCount := int64(0)
		failureCount := int64(0)
		lastRun := (*int64)(nil)
		callHook := func(scheduledFor int64, coalescedForCall []int64) {
			ok, message := f.jobsRunHook(def, scheduledFor, now, coalescedForCall)
			runCount++
			value := scheduledFor
			lastRun = &value
			entry := map[string]any{
				"scheduled_for": scheduledFor,
				"ran_at":        now,
				"outcome":       "succeeded",
				"error":         nil,
			}
			if !ok {
				failureCount++
				entry["outcome"] = "failed"
				entry["error"] = message
			}
			runs = append(runs, entry)
			if !ok {
				switch policy {
				case "skip":
					target := scheduledFor
					effectiveNext = &target
				case "run_once":
					if len(due) > 0 {
						target := due[0]
						effectiveNext = &target
					}
				case "run_all":
					target := scheduledFor
					effectiveNext = &target
				}
			}
		}
		if len(due) > 0 {
			switch policy {
			case "skip":
				onTime := due[len(due)-1] == now
				skipUntil := len(due)
				if onTime {
					skipUntil = len(due) - 1
				}
				skipped = append(skipped, due[:skipUntil]...)
				if onTime {
					callHook(due[len(due)-1], []int64{})
				}
			case "run_once":
				last := due[len(due)-1]
				older := due[:len(due)-1]
				coalesced = append(coalesced, older...)
				olderCopy := make([]int64, len(older))
				copy(olderCopy, older)
				callHook(last, olderCopy)
			case "run_all":
				processed := make([]int64, 0, len(due))
				for _, scheduledFor := range due {
					callHook(scheduledFor, []int64{})
					processed = append(processed, scheduledFor)
					if failureCount > 0 {
						break
					}
				}
				due = processed
			}
		}
		if plan.seeded || len(due) > 0 {
			def.NextRun = effectiveNext
		}
		if runCount > 0 {
			def.Runs += runCount
			def.Failures += failureCount
			def.LastRun = lastRun
		}
		if len(skipped) > 0 {
			def.Skipped += int64(len(skipped))
		}
		if len(coalesced) > 0 {
			def.Coalesced += int64(len(coalesced))
		}
		if plan.seeded {
			def.Seeded = true
		}
		if len(due) > 0 {
			reports = append(reports, map[string]any{
				"job":       def.Name,
				"policy":    policy,
				"due":       due,
				"runs":      runs,
				"skipped":   skipped,
				"coalesced": coalesced,
				"next_run":  jobOptionalInt(effectiveNext),
			})
		}
	}
	return http.StatusOK, map[string]any{
		"now":        now,
		"leadership": leadership,
		"jobs":       reports,
	}
}

func jobsParseOwnerAndTTL(object map[string]any) (string, int64, *apiError) {
	owner, apiErr := jobsRequiredString(object, "owner")
	if apiErr != nil {
		return "", 0, apiErr
	}
	if strings.TrimSpace(owner) == "" || len(owner) > 64 {
		return "", 0, bad("`owner` must be a non-empty string of at most 64 bytes")
	}
	value, ok := object["ttl_seconds"]
	if !ok {
		return "", 0, bad("`ttl_seconds` is required")
	}
	ttl, ok := asInt64(value)
	if !ok || ttl < 1 || ttl > 86400 {
		return "", 0, bad("`ttl_seconds` must be an integer from 1 to 86400")
	}
	return owner, ttl, nil
}

func (f *Fixture) schedulerLeaderPut(raw []byte) (int, any) {
	object, apiErr := jobsObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := jobsCheckFields(object, "owner", "ttl_seconds"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	owner, ttl, apiErr := jobsParseOwnerAndTTL(object)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	f.jobs.releaseSchedulerLease()
	f.jobs.leader = &jobLeaderConfig{Owner: owner, TTL: ttl}
	return http.StatusOK, map[string]any{"leader": map[string]any{"owner": owner, "ttl_seconds": ttl}}
}

func (f *Fixture) schedulerLeaderDelete() (int, any) {
	f.jobs.releaseSchedulerLease()
	f.jobs.leader = nil
	return http.StatusOK, map[string]any{"leader": nil}
}

func (f *Fixture) schedulerLeaseAcquire(raw []byte) (int, any) {
	object, apiErr := jobsObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := jobsCheckFields(object, "owner", "ttl_seconds"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	owner, ttl, apiErr := jobsParseOwnerAndTTL(object)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if f.clock < 0 {
		return apiErrorResponse(internal("test clock is out of job timestamp range"))
	}
	if f.jobs.fixtureHeld {
		return apiErrorResponse(&apiError{status: http.StatusConflict, message: "the lease is already held"})
	}
	token, expires, ok := f.jobs.tryAcquire(owner, ttl, f.clock)
	if !ok {
		return apiErrorResponse(&apiError{status: http.StatusConflict, message: "the lease is already held"})
	}
	f.jobs.fixtureHeld = true
	f.jobs.fixtureOwner = owner
	f.jobs.fixtureToken = token
	return http.StatusOK, map[string]any{
		"acquired":      true,
		"owner":         owner,
		"fencing_token": token,
		"expires_at":    expires,
	}
}

func (f *Fixture) schedulerLeaseRelease() (int, any) {
	if !f.jobs.fixtureHeld {
		return apiErrorResponse(&apiError{status: http.StatusConflict, message: "no fixture lease is held"})
	}
	owner := f.jobs.fixtureOwner
	token := f.jobs.fixtureToken
	f.jobs.fixtureHeld = false
	if !f.jobs.leaseRelease(owner, token) {
		return apiErrorResponse(&apiError{status: http.StatusConflict, message: "leader lease error: cannot release"})
	}
	return http.StatusOK, map[string]any{"released": true}
}

// JobsHTTP handles the /jobs/queue/* and /scheduler/* adapter routes.
func (f *Fixture) JobsHTTP(r *http.Request, body []byte) (int, any) {
	f.mu.Lock()
	defer f.mu.Unlock()
	path := r.URL.Path
	switch path {
	case "/jobs/queue":
		if r.Method == http.MethodGet {
			return f.jobsQueueList()
		}
	case "/jobs/queue/enqueue":
		if r.Method == http.MethodPost {
			return f.jobsQueueEnqueue(body)
		}
	case "/jobs/queue/run":
		if r.Method == http.MethodPost {
			return f.jobsQueueRun(body)
		}
	case "/jobs/queue/reopen":
		if r.Method == http.MethodPost {
			return f.jobsQueueReopen()
		}
	case "/scheduler/next":
		if r.Method == http.MethodPost {
			return f.schedulerNext(body)
		}
	case "/scheduler/jobs":
		switch r.Method {
		case http.MethodGet:
			return f.schedulerJobsList()
		case http.MethodPost:
			return f.schedulerJobAdd(body)
		}
	case "/scheduler/tick":
		if r.Method == http.MethodPost {
			return f.schedulerTick(body)
		}
	case "/scheduler/leader":
		switch r.Method {
		case http.MethodPut:
			return f.schedulerLeaderPut(body)
		case http.MethodDelete:
			return f.schedulerLeaderDelete()
		}
	case "/scheduler/lease/acquire":
		if r.Method == http.MethodPost {
			return f.schedulerLeaseAcquire(body)
		}
	case "/scheduler/lease":
		if r.Method == http.MethodDelete {
			return f.schedulerLeaseRelease()
		}
	}
	return http.StatusNotFound, map[string]any{"error": "not found"}
}

// jobsTableRowsLocked returns the table jobs rows with status in id order.
func (f *Fixture) jobsTableRowsLocked(status string) ([]map[string]any, *apiError) {
	table, err := tableByName("jobs")
	if err != nil {
		return nil, internal(err.Error())
	}
	rows := make([]map[string]any, 0)
	for _, row := range f.rowsLocked(table) {
		if row["status"] == status {
			rows = append(rows, cloneRow(row))
		}
	}
	sort.Slice(rows, func(left, right int) bool {
		leftID, _ := decodeNumber(rows[left]["id"])
		rightID, _ := decodeNumber(rows[right]["id"])
		return leftID < rightID
	})
	return rows, nil
}

// ConformanceJobs handles GET /__conformance/jobs for the table jobs routes.
func (f *Fixture) ConformanceJobs() (int, any) {
	f.mu.Lock()
	defer f.mu.Unlock()
	enqueued, apiErr := f.jobsTableRowsLocked("queued")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	performed, apiErr := f.jobsTableRowsLocked("performed")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	return http.StatusOK, map[string]any{"enqueued": enqueued, "performed": performed}
}

// JobsRun handles POST /jobs/run for the table jobs routes by marking every
// queued row performed and incrementing its attempts count.
func (f *Fixture) JobsRun() (int, any) {
	f.mu.Lock()
	defer f.mu.Unlock()
	table, err := tableByName("jobs")
	if err != nil {
		return apiErrorResponse(internal(err.Error()))
	}
	now := FormatUTC(f.clock)
	performed := 0
	for _, row := range f.rowsLocked(table) {
		if row["status"] != "queued" {
			continue
		}
		attempts, _ := decodeNumber(row["attempts"])
		row["status"] = "performed"
		row["attempts"] = attempts + 1
		row["updated_at"] = now
		performed++
	}
	return http.StatusOK, map[string]any{"performed": performed}
}
