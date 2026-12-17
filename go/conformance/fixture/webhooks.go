package fixture

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"math"
	"net/http"
	"sort"
	"strconv"
	"strings"
	"unicode"
)

const (
	webhookDefaultReplayWindowMs   = 5 * 60 * 1000
	webhookDefaultReplayCapacity   = 10_000
	webhookDefaultDeliveryCapacity = 10_000

	webhookErrEmptyName          = "a webhook id or topic is empty"
	webhookErrEmptySecret        = "a webhook secret is empty"
	webhookErrInvalidEndpoint    = "a webhook endpoint must be an absolute http or https URL"
	webhookErrInvalidSignature   = "the webhook signature is invalid"
	webhookErrInvalidHeader      = "the webhook signature header is malformed"
	webhookErrReplay             = "the webhook key was already seen"
	webhookErrEmptyReplayKey     = "the webhook replay key is empty"
	webhookErrReplayCapacity     = "the webhook replay guard is full"
	webhookErrInvalidRetryPolicy = "the webhook retry policy is invalid"
	webhookErrDuplicateDelivery  = "the webhook delivery already exists"
	webhookErrUnknownDelivery    = "the webhook delivery does not exist"
	webhookErrOutOfOrder         = "the webhook delivery attempt is out of order"
	webhookErrNotReplayable      = "only a delivered or dead-letter webhook can be replayed"
	webhookErrDeliveryCapacity   = "the webhook delivery log is full"
	webhookClockRangeError       = "test clock is out of webhook timestamp range"
)

type webhookEndpoint struct {
	id     string
	url    string
	secret string
}

func (e webhookEndpoint) public() map[string]any {
	return map[string]any{"id": e.id, "url": e.url}
}

type webhookEvent struct {
	id          string
	topic       string
	payload     string
	createdAtMs uint64
}

func (e webhookEvent) public() map[string]any {
	return map[string]any{
		"id":            e.id,
		"topic":         e.topic,
		"payload":       e.payload,
		"created_at_ms": e.createdAtMs,
	}
}

type webhookAttempt struct {
	number uint32
	atMs   uint64
	status *uint16
	error  *string
}

func (a webhookAttempt) public() map[string]any {
	var status any
	if a.status != nil {
		status = *a.status
	}
	var message any
	if a.error != nil {
		message = *a.error
	}
	return map[string]any{
		"number": a.number,
		"at_ms":  a.atMs,
		"status": status,
		"error":  message,
	}
}

type webhookDelivery struct {
	id            string
	eventID       string
	endpointID    string
	state         string
	attempts      []webhookAttempt
	nextAttemptAt *uint64
	createdAt     uint64
	replayed      bool
}

func (d *webhookDelivery) public() map[string]any {
	attempts := make([]any, 0, len(d.attempts))
	for _, attempt := range d.attempts {
		attempts = append(attempts, attempt.public())
	}
	var next any
	if d.nextAttemptAt != nil {
		next = *d.nextAttemptAt
	}
	return map[string]any{
		"id":                 d.id,
		"event_id":           d.eventID,
		"endpoint_id":        d.endpointID,
		"state":              d.state,
		"attempts":           attempts,
		"next_attempt_at_ms": next,
		"created_at_ms":      d.createdAt,
		"replayed":           d.replayed,
	}
}

func (d *webhookDelivery) terminal() bool {
	return d.state == "delivered" || d.state == "dead_letter"
}

type webhookRetryPolicy struct {
	maxAttempts uint32
	baseDelayMs uint64
	maxDelayMs  uint64
}

func defaultWebhookRetryPolicy() webhookRetryPolicy {
	return webhookRetryPolicy{maxAttempts: 5, baseDelayMs: 1000, maxDelayMs: 5 * 60 * 1000}
}

func newWebhookRetryPolicy(maxAttempts uint32, baseDelayMs, maxDelayMs uint64) (webhookRetryPolicy, bool) {
	if maxAttempts == 0 || baseDelayMs == 0 || maxDelayMs < baseDelayMs {
		return webhookRetryPolicy{}, false
	}
	return webhookRetryPolicy{maxAttempts: maxAttempts, baseDelayMs: baseDelayMs, maxDelayMs: maxDelayMs}, true
}

func (p webhookRetryPolicy) delayAfter(failedAttempt uint32) (uint64, bool) {
	if failedAttempt == 0 || failedAttempt >= p.maxAttempts {
		return 0, false
	}
	factor := uint64(math.MaxUint64)
	if failedAttempt-1 < 64 {
		factor = uint64(1) << (failedAttempt - 1)
	}
	var delay uint64
	if factor != 0 && p.baseDelayMs > math.MaxUint64/factor {
		delay = math.MaxUint64
	} else {
		delay = p.baseDelayMs * factor
	}
	if delay > p.maxDelayMs {
		delay = p.maxDelayMs
	}
	return delay, true
}

func (p webhookRetryPolicy) nextAttemptAt(failedAttempt uint32, nowMs uint64) (uint64, bool) {
	delay, ok := p.delayAfter(failedAttempt)
	if !ok {
		return 0, false
	}
	if nowMs > math.MaxUint64-delay {
		return math.MaxUint64, true
	}
	return nowMs + delay, true
}

type webhookState struct {
	endpoints   map[string]webhookEndpoint
	events      map[string]webhookEvent
	capacity    uint64
	deliveries  map[string]*webhookDelivery
	policies    map[string]webhookRetryPolicy
	guardWindow uint64
	guardCap    uint64
	guardSeen   map[string]uint64
}

func newWebhookState() webhookState {
	state := webhookState{}
	state.reset()
	return state
}

func (s *webhookState) reset() {
	s.endpoints = map[string]webhookEndpoint{}
	s.events = map[string]webhookEvent{}
	s.capacity = webhookDefaultDeliveryCapacity
	s.deliveries = map[string]*webhookDelivery{}
	s.policies = map[string]webhookRetryPolicy{}
	s.guardWindow = webhookDefaultReplayWindowMs
	s.guardCap = webhookDefaultReplayCapacity
	s.guardSeen = map[string]uint64{}
}

func webhookClockMs(clock int64) (uint64, *apiError) {
	if clock < 0 || uint64(clock) > math.MaxUint64/1000 {
		return 0, internal(webhookClockRangeError)
	}
	return uint64(clock) * 1000, nil
}

func webhookObject(raw []byte) (map[string]any, *apiError) {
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

func webhookCheckFields(object map[string]any, allowed ...string) *apiError {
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

func webhookRequiredString(object map[string]any, name string) (string, *apiError) {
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

func webhookUintValue(value any) (uint64, bool) {
	switch typed := value.(type) {
	case json.Number:
		text := typed.String()
		if strings.ContainsAny(text, ".eE-") {
			return 0, false
		}
		number, err := strconv.ParseUint(text, 10, 64)
		return number, err == nil
	case int:
		if typed < 0 {
			return 0, false
		}
		return uint64(typed), true
	case int64:
		if typed < 0 {
			return 0, false
		}
		return uint64(typed), true
	case uint64:
		return typed, true
	case float64:
		if typed < 0 || typed != float64(uint64(typed)) {
			return 0, false
		}
		return uint64(typed), true
	}
	return 0, false
}

func webhookRequiredUint(object map[string]any, name string) (uint64, *apiError) {
	value, ok := object[name]
	if !ok {
		return 0, bad("`" + name + "` is required")
	}
	number, ok := webhookUintValue(value)
	if !ok {
		return 0, bad("`" + name + "` must be a non-negative integer")
	}
	return number, nil
}

func webhookRequiredU32(object map[string]any, name string) (uint32, *apiError) {
	number, apiErr := webhookRequiredUint(object, name)
	if apiErr != nil {
		return 0, apiErr
	}
	if number > math.MaxUint32 {
		return 0, bad("`" + name + "` is out of range")
	}
	return uint32(number), nil
}

func webhookOptionalUint(object map[string]any, name string) (*uint64, *apiError) {
	value, ok := object[name]
	if !ok {
		return nil, nil
	}
	number, ok := webhookUintValue(value)
	if !ok {
		return nil, bad("`" + name + "` must be a non-negative integer")
	}
	return &number, nil
}

func validateWebhookID(kind, id string) *apiError {
	if strings.Contains(id, "/") {
		return bad("`" + kind + "` must not contain `/`")
	}
	return nil
}

func validWebhookEndpointURL(raw string) bool {
	rest, ok := strings.CutPrefix(raw, "https://")
	if !ok {
		rest, ok = strings.CutPrefix(raw, "http://")
	}
	if !ok {
		return false
	}
	if strings.IndexFunc(raw, unicode.IsSpace) >= 0 {
		return false
	}
	authority := rest
	if index := strings.IndexByte(rest, '/'); index >= 0 {
		authority = rest[:index]
	}
	if authority == "" || strings.HasPrefix(authority, "?") || strings.HasPrefix(authority, "#") {
		return false
	}
	hostPort := authority
	if index := strings.LastIndexByte(authority, '@'); index >= 0 {
		hostPort = authority[index+1:]
	}
	if strings.HasPrefix(hostPort, "[") {
		inside := hostPort[1:]
		if index := strings.IndexByte(inside, ']'); index >= 0 {
			return index > 0
		}
		return false
	}
	host := hostPort
	if index := strings.IndexByte(hostPort, ':'); index >= 0 {
		host = hostPort[:index]
	}
	return host != ""
}

func webhookSign(secret string, body []byte) string {
	mac := hmac.New(sha256.New, []byte(secret))
	_, _ = mac.Write(body)
	return hex.EncodeToString(mac.Sum(nil))
}

func webhookSignatureHeader(secret string, timestampMs uint64, body []byte) string {
	input := []byte(fmt.Sprintf("%d.", timestampMs))
	input = append(input, body...)
	return fmt.Sprintf("t=%d,v1=%s", timestampMs, webhookSign(secret, input))
}

func parseWebhookHeader(header string) (uint64, string, bool) {
	var timestampText string
	var signature string
	hasTimestamp := false
	hasSignature := false
	for _, rawPart := range strings.Split(header, ",") {
		part := strings.TrimSpace(rawPart)
		if value, ok := strings.CutPrefix(part, "t="); ok {
			if hasTimestamp {
				return 0, "", false
			}
			timestampText = value
			hasTimestamp = true
		} else if value, ok := strings.CutPrefix(part, "v1="); ok {
			if hasSignature {
				return 0, "", false
			}
			signature = value
			hasSignature = true
		}
	}
	if !hasTimestamp || !hasSignature || signature == "" {
		return 0, "", false
	}
	timestamp, err := strconv.ParseUint(timestampText, 10, 64)
	if err != nil {
		return 0, "", false
	}
	return timestamp, signature, true
}

func verifyWebhookHeader(secret, header string, body []byte, nowMs, windowMs uint64) (uint64, string) {
	timestamp, signature, ok := parseWebhookHeader(header)
	if !ok {
		return 0, webhookErrInvalidHeader
	}
	diff := uint64(0)
	if nowMs >= timestamp {
		diff = nowMs - timestamp
	} else {
		diff = timestamp - nowMs
	}
	if diff > windowMs {
		return 0, fmt.Sprintf(
			"the webhook timestamp %d is outside the window around %d (allowed distance %d ms)",
			timestamp, nowMs, windowMs,
		)
	}
	expectedBytes, err := hex.DecodeString(signature)
	if err != nil {
		return 0, webhookErrInvalidSignature
	}
	input := []byte(fmt.Sprintf("%d.", timestamp))
	input = append(input, body...)
	mac := hmac.New(sha256.New, []byte(secret))
	_, _ = mac.Write(input)
	if !hmac.Equal(mac.Sum(nil), expectedBytes) {
		return 0, webhookErrInvalidSignature
	}
	return timestamp, ""
}

func webhookStatusError(status int, message string) (int, any) {
	return status, map[string]any{"error": message}
}

func (f *Fixture) WebhooksHTTP(r *http.Request, body []byte) (int, any) {
	path := r.URL.Path
	switch path {
	case "/webhooks/endpoints":
		switch r.Method {
		case http.MethodGet:
			return f.webhookEndpointsList()
		case http.MethodPost:
			return f.webhookEndpointCreate(body)
		}
	case "/webhooks/events":
		switch r.Method {
		case http.MethodGet:
			return f.webhookEventsList()
		case http.MethodPost:
			return f.webhookEventCreate(body)
		}
	case "/webhooks/sign":
		if r.Method == http.MethodPost {
			return f.webhookSignEvent(body)
		}
	case "/webhooks/verify":
		if r.Method == http.MethodPost {
			return f.webhookVerify(body)
		}
	case "/webhooks/guard":
		switch r.Method {
		case http.MethodGet:
			return f.webhookGuardGet()
		case http.MethodPut:
			return f.webhookGuardPut(body)
		}
	case "/webhooks/guard/check":
		if r.Method == http.MethodPost {
			return f.webhookGuardCheck(body)
		}
	case "/webhooks/log":
		switch r.Method {
		case http.MethodGet:
			return f.webhookLogGet()
		case http.MethodPut:
			return f.webhookLogPut(body)
		}
	case "/webhooks/retry":
		if r.Method == http.MethodPost {
			return f.webhookRetrySchedule(body)
		}
	case "/webhooks/deliveries":
		switch r.Method {
		case http.MethodGet:
			return f.webhookDeliveriesList()
		case http.MethodPost:
			return f.webhookDeliveryCreate(body)
		}
	}
	if id, ok := strings.CutPrefix(path, "/webhooks/endpoints/"); ok {
		if id == "" || strings.Contains(id, "/") || r.Method != http.MethodGet {
			return webhookStatusError(http.StatusNotFound, "not found")
		}
		return f.webhookEndpointGet(id)
	}
	if id, ok := strings.CutPrefix(path, "/webhooks/events/"); ok {
		if id == "" || strings.Contains(id, "/") || r.Method != http.MethodGet {
			return webhookStatusError(http.StatusNotFound, "not found")
		}
		return f.webhookEventGet(id)
	}
	if rest, ok := strings.CutPrefix(path, "/webhooks/deliveries/"); ok {
		parts := strings.Split(rest, "/")
		switch {
		case len(parts) == 1 && parts[0] != "" && r.Method == http.MethodGet:
			return f.webhookDeliveryGet(parts[0])
		case len(parts) == 2 && parts[0] != "" && r.Method == http.MethodPost:
			switch parts[1] {
			case "in-flight":
				return f.webhookDeliveryInFlight(parts[0])
			case "attempts":
				return f.webhookDeliveryAttempt(parts[0], body)
			case "replay":
				return f.webhookDeliveryReplay(parts[0])
			}
		}
	}
	return webhookStatusError(http.StatusNotFound, "not found")
}

func (f *Fixture) webhookEndpointsList() (int, any) {
	f.mu.Lock()
	ids := make([]string, 0, len(f.webhooks.endpoints))
	for id := range f.webhooks.endpoints {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	endpoints := make([]any, 0, len(ids))
	for _, id := range ids {
		endpoints = append(endpoints, f.webhooks.endpoints[id].public())
	}
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"endpoints": endpoints}
}

func (f *Fixture) webhookEndpointCreate(raw []byte) (int, any) {
	object, apiErr := webhookObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := webhookCheckFields(object, "id", "url", "secret"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	id, apiErr := webhookRequiredString(object, "id")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	url, apiErr := webhookRequiredString(object, "url")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	secret, apiErr := webhookRequiredString(object, "secret")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if secret == "" {
		return webhookStatusError(http.StatusBadRequest, webhookErrEmptySecret)
	}
	if id == "" {
		return webhookStatusError(http.StatusBadRequest, webhookErrEmptyName)
	}
	if !validWebhookEndpointURL(url) {
		return webhookStatusError(http.StatusBadRequest, webhookErrInvalidEndpoint)
	}
	if apiErr := validateWebhookID("id", id); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	endpoint := webhookEndpoint{id: id, url: url, secret: secret}
	f.mu.Lock()
	if _, exists := f.webhooks.endpoints[id]; exists {
		f.mu.Unlock()
		return webhookStatusError(http.StatusConflict, fmt.Sprintf("endpoint `%s` already exists", id))
	}
	f.webhooks.endpoints[id] = endpoint
	f.mu.Unlock()
	return http.StatusCreated, map[string]any{"endpoint": endpoint.public()}
}

func (f *Fixture) webhookEndpointGet(id string) (int, any) {
	f.mu.Lock()
	endpoint, ok := f.webhooks.endpoints[id]
	f.mu.Unlock()
	if !ok {
		return webhookStatusError(http.StatusNotFound, fmt.Sprintf("endpoint `%s` does not exist", id))
	}
	return http.StatusOK, map[string]any{"endpoint": endpoint.public()}
}

func (f *Fixture) webhookEventsList() (int, any) {
	f.mu.Lock()
	ids := make([]string, 0, len(f.webhooks.events))
	for id := range f.webhooks.events {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	events := make([]any, 0, len(ids))
	for _, id := range ids {
		events = append(events, f.webhooks.events[id].public())
	}
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"events": events}
}

func (f *Fixture) webhookEventCreate(raw []byte) (int, any) {
	object, apiErr := webhookObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := webhookCheckFields(object, "id", "topic", "payload", "created_at_ms"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	id, apiErr := webhookRequiredString(object, "id")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	topic, apiErr := webhookRequiredString(object, "topic")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	payload, apiErr := webhookRequiredString(object, "payload")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	createdAt, apiErr := webhookOptionalUint(object, "created_at_ms")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if id == "" || topic == "" {
		return webhookStatusError(http.StatusBadRequest, webhookErrEmptyName)
	}
	if apiErr := validateWebhookID("id", id); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	f.mu.Lock()
	createdAtMs := uint64(0)
	if createdAt != nil {
		createdAtMs = *createdAt
	} else {
		createdAtMs, apiErr = webhookClockMs(f.clock)
		if apiErr != nil {
			f.mu.Unlock()
			return apiErrorResponse(apiErr)
		}
	}
	if _, exists := f.webhooks.events[id]; exists {
		f.mu.Unlock()
		return webhookStatusError(http.StatusConflict, fmt.Sprintf("event `%s` already exists", id))
	}
	event := webhookEvent{id: id, topic: topic, payload: payload, createdAtMs: createdAtMs}
	f.webhooks.events[id] = event
	f.mu.Unlock()
	return http.StatusCreated, map[string]any{"event": event.public()}
}

func (f *Fixture) webhookEventGet(id string) (int, any) {
	f.mu.Lock()
	event, ok := f.webhooks.events[id]
	f.mu.Unlock()
	if !ok {
		return webhookStatusError(http.StatusNotFound, fmt.Sprintf("event `%s` does not exist", id))
	}
	return http.StatusOK, map[string]any{"event": event.public()}
}

func (f *Fixture) webhookSignEvent(raw []byte) (int, any) {
	object, apiErr := webhookObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := webhookCheckFields(object, "endpoint_id", "event_id"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	endpointID, apiErr := webhookRequiredString(object, "endpoint_id")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	eventID, apiErr := webhookRequiredString(object, "event_id")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	f.mu.Lock()
	endpoint, endpointOK := f.webhooks.endpoints[endpointID]
	event, eventOK := f.webhooks.events[eventID]
	f.mu.Unlock()
	if !endpointOK {
		return webhookStatusError(http.StatusNotFound, fmt.Sprintf("endpoint `%s` does not exist", endpointID))
	}
	if !eventOK {
		return webhookStatusError(http.StatusNotFound, fmt.Sprintf("event `%s` does not exist", eventID))
	}
	header := webhookSignatureHeader(endpoint.secret, event.createdAtMs, []byte(event.payload))
	return http.StatusOK, map[string]any{
		"header":       header,
		"timestamp_ms": event.createdAtMs,
	}
}

func (f *Fixture) webhookVerify(raw []byte) (int, any) {
	object, apiErr := webhookObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := webhookCheckFields(object, "endpoint_id", "header", "body", "window_ms"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	endpointID, apiErr := webhookRequiredString(object, "endpoint_id")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	header, apiErr := webhookRequiredString(object, "header")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	payload, apiErr := webhookRequiredString(object, "body")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	window, apiErr := webhookOptionalUint(object, "window_ms")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	windowMs := uint64(webhookDefaultReplayWindowMs)
	if window != nil {
		windowMs = *window
	}
	f.mu.Lock()
	now, clockErr := webhookClockMs(f.clock)
	endpoint, endpointOK := f.webhooks.endpoints[endpointID]
	f.mu.Unlock()
	if clockErr != nil {
		return apiErrorResponse(clockErr)
	}
	if !endpointOK {
		return webhookStatusError(http.StatusNotFound, fmt.Sprintf("endpoint `%s` does not exist", endpointID))
	}
	timestamp, message := verifyWebhookHeader(endpoint.secret, header, []byte(payload), now, windowMs)
	if message != "" {
		return webhookStatusError(http.StatusBadRequest, message)
	}
	return http.StatusOK, map[string]any{
		"verified":     true,
		"timestamp_ms": timestamp,
	}
}

func (f *Fixture) webhookGuardGet() (int, any) {
	f.mu.Lock()
	guard := map[string]any{
		"window_ms": f.webhooks.guardWindow,
		"capacity":  f.webhooks.guardCap,
		"len":       len(f.webhooks.guardSeen),
	}
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"guard": guard}
}

func (f *Fixture) webhookGuardPut(raw []byte) (int, any) {
	object, apiErr := webhookObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := webhookCheckFields(object, "window_ms", "capacity"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	windowMs, apiErr := webhookRequiredUint(object, "window_ms")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	capacity, apiErr := webhookRequiredUint(object, "capacity")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if capacity == 0 {
		return webhookStatusError(http.StatusBadRequest, webhookErrReplayCapacity)
	}
	f.mu.Lock()
	f.webhooks.guardWindow = windowMs
	f.webhooks.guardCap = capacity
	f.webhooks.guardSeen = map[string]uint64{}
	f.mu.Unlock()
	return http.StatusOK, map[string]any{
		"guard": map[string]any{
			"window_ms": windowMs,
			"capacity":  capacity,
			"len":       0,
		},
	}
}

func (f *Fixture) webhookGuardCheck(raw []byte) (int, any) {
	object, apiErr := webhookObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := webhookCheckFields(object, "key"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	key, apiErr := webhookRequiredString(object, "key")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if key == "" {
		return webhookStatusError(http.StatusBadRequest, webhookErrEmptyReplayKey)
	}
	f.mu.Lock()
	now, clockErr := webhookClockMs(f.clock)
	if clockErr != nil {
		f.mu.Unlock()
		return apiErrorResponse(clockErr)
	}
	state := &f.webhooks
	for seenKey, firstSeen := range state.guardSeen {
		if now >= firstSeen && now-firstSeen > state.guardWindow {
			delete(state.guardSeen, seenKey)
		}
	}
	if _, exists := state.guardSeen[key]; exists {
		f.mu.Unlock()
		return webhookStatusError(http.StatusConflict, webhookErrReplay)
	}
	if uint64(len(state.guardSeen)) >= state.guardCap {
		f.mu.Unlock()
		return webhookStatusError(http.StatusConflict, webhookErrReplayCapacity)
	}
	state.guardSeen[key] = now
	length := len(state.guardSeen)
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"accepted": true, "len": length}
}

func (f *Fixture) webhookLogGet() (int, any) {
	f.mu.Lock()
	logInfo := map[string]any{
		"capacity": f.webhooks.capacity,
		"len":      len(f.webhooks.deliveries),
	}
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"log": logInfo}
}

func (f *Fixture) webhookLogPut(raw []byte) (int, any) {
	object, apiErr := webhookObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := webhookCheckFields(object, "capacity"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	capacity, apiErr := webhookRequiredUint(object, "capacity")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if capacity == 0 {
		return webhookStatusError(http.StatusBadRequest, webhookErrDeliveryCapacity)
	}
	f.mu.Lock()
	f.webhooks.capacity = capacity
	f.webhooks.deliveries = map[string]*webhookDelivery{}
	f.webhooks.policies = map[string]webhookRetryPolicy{}
	f.mu.Unlock()
	return http.StatusOK, map[string]any{
		"log": map[string]any{"capacity": capacity, "len": 0},
	}
}

func parseWebhookPolicy(value any) (webhookRetryPolicy, *apiError) {
	object, ok := value.(map[string]any)
	if !ok {
		return webhookRetryPolicy{}, bad("`policy` must be an object")
	}
	if apiErr := webhookCheckFields(object, "max_attempts", "base_delay_ms", "max_delay_ms"); apiErr != nil {
		return webhookRetryPolicy{}, apiErr
	}
	maxAttempts, apiErr := webhookRequiredU32(object, "max_attempts")
	if apiErr != nil {
		return webhookRetryPolicy{}, apiErr
	}
	baseDelay, apiErr := webhookRequiredUint(object, "base_delay_ms")
	if apiErr != nil {
		return webhookRetryPolicy{}, apiErr
	}
	maxDelay, apiErr := webhookRequiredUint(object, "max_delay_ms")
	if apiErr != nil {
		return webhookRetryPolicy{}, apiErr
	}
	policy, ok := newWebhookRetryPolicy(maxAttempts, baseDelay, maxDelay)
	if !ok {
		return webhookRetryPolicy{}, bad(webhookErrInvalidRetryPolicy)
	}
	return policy, nil
}

func (f *Fixture) webhookRetrySchedule(raw []byte) (int, any) {
	object, apiErr := webhookObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := webhookCheckFields(object, "max_attempts", "base_delay_ms", "max_delay_ms", "failed_attempts"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	maxAttempts, apiErr := webhookRequiredU32(object, "max_attempts")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	baseDelay, apiErr := webhookRequiredUint(object, "base_delay_ms")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	maxDelay, apiErr := webhookRequiredUint(object, "max_delay_ms")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	rawAttempts, ok := object["failed_attempts"]
	if !ok {
		return webhookStatusError(http.StatusBadRequest, "`failed_attempts` is required")
	}
	items, ok := rawAttempts.([]any)
	if !ok {
		return webhookStatusError(http.StatusBadRequest, "`failed_attempts` must be an array of integers")
	}
	attempts := make([]uint32, 0, len(items))
	for _, item := range items {
		number, ok := webhookUintValue(item)
		if !ok {
			return webhookStatusError(http.StatusBadRequest, "`failed_attempts` must be an array of non-negative integers")
		}
		if number > math.MaxUint32 {
			return webhookStatusError(http.StatusBadRequest, "`failed_attempts` entry is out of range")
		}
		attempts = append(attempts, uint32(number))
	}
	policy, ok := newWebhookRetryPolicy(maxAttempts, baseDelay, maxDelay)
	if !ok {
		return webhookStatusError(http.StatusBadRequest, webhookErrInvalidRetryPolicy)
	}
	f.mu.Lock()
	now, clockErr := webhookClockMs(f.clock)
	f.mu.Unlock()
	if clockErr != nil {
		return apiErrorResponse(clockErr)
	}
	delays := make([]any, 0, len(attempts))
	nextAttempts := make([]any, 0, len(attempts))
	for _, attempt := range attempts {
		if delay, ok := policy.delayAfter(attempt); ok {
			delays = append(delays, delay)
		} else {
			delays = append(delays, nil)
		}
		if next, ok := policy.nextAttemptAt(attempt, now); ok {
			nextAttempts = append(nextAttempts, next)
		} else {
			nextAttempts = append(nextAttempts, nil)
		}
	}
	return http.StatusOK, map[string]any{
		"delays":             delays,
		"next_attempt_at_ms": nextAttempts,
	}
}

func (f *Fixture) webhookDeliveriesList() (int, any) {
	f.mu.Lock()
	ids := make([]string, 0, len(f.webhooks.deliveries))
	for id := range f.webhooks.deliveries {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	deliveries := make([]any, 0, len(ids))
	for _, id := range ids {
		deliveries = append(deliveries, f.webhooks.deliveries[id].public())
	}
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"deliveries": deliveries}
}

func (f *Fixture) webhookDeliveryCreate(raw []byte) (int, any) {
	object, apiErr := webhookObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := webhookCheckFields(object, "event_id", "endpoint_id", "policy"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	eventID, apiErr := webhookRequiredString(object, "event_id")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	endpointID, apiErr := webhookRequiredString(object, "endpoint_id")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	policy := defaultWebhookRetryPolicy()
	if value, ok := object["policy"]; ok {
		policy, apiErr = parseWebhookPolicy(value)
		if apiErr != nil {
			return apiErrorResponse(apiErr)
		}
	}
	f.mu.Lock()
	now, clockErr := webhookClockMs(f.clock)
	if clockErr != nil {
		f.mu.Unlock()
		return apiErrorResponse(clockErr)
	}
	event, eventOK := f.webhooks.events[eventID]
	if !eventOK {
		f.mu.Unlock()
		return webhookStatusError(http.StatusNotFound, fmt.Sprintf("event `%s` does not exist", eventID))
	}
	endpoint, endpointOK := f.webhooks.endpoints[endpointID]
	if !endpointOK {
		f.mu.Unlock()
		return webhookStatusError(http.StatusNotFound, fmt.Sprintf("endpoint `%s` does not exist", endpointID))
	}
	id := fmt.Sprintf("%d:%s:%s", len(event.id), event.id, endpoint.id)
	if _, exists := f.webhooks.deliveries[id]; exists {
		f.mu.Unlock()
		return webhookStatusError(http.StatusConflict, webhookErrDuplicateDelivery)
	}
	if uint64(len(f.webhooks.deliveries)) >= f.webhooks.capacity {
		f.mu.Unlock()
		return webhookStatusError(http.StatusConflict, webhookErrDeliveryCapacity)
	}
	next := now
	delivery := &webhookDelivery{
		id:            id,
		eventID:       event.id,
		endpointID:    endpoint.id,
		state:         "queued",
		attempts:      []webhookAttempt{},
		nextAttemptAt: &next,
		createdAt:     now,
		replayed:      false,
	}
	f.webhooks.deliveries[id] = delivery
	f.webhooks.policies[id] = policy
	f.mu.Unlock()
	return http.StatusCreated, map[string]any{"delivery": delivery.public()}
}

func (f *Fixture) webhookDeliveryGet(id string) (int, any) {
	f.mu.Lock()
	delivery, ok := f.webhooks.deliveries[id]
	var value map[string]any
	if ok {
		value = delivery.public()
	}
	f.mu.Unlock()
	if !ok {
		return webhookStatusError(http.StatusNotFound, webhookErrUnknownDelivery)
	}
	return http.StatusOK, map[string]any{"delivery": value}
}

func (f *Fixture) webhookDeliveryInFlight(id string) (int, any) {
	f.mu.Lock()
	delivery, ok := f.webhooks.deliveries[id]
	if !ok {
		f.mu.Unlock()
		return webhookStatusError(http.StatusNotFound, webhookErrUnknownDelivery)
	}
	if delivery.terminal() {
		f.mu.Unlock()
		return webhookStatusError(http.StatusConflict, webhookErrNotReplayable)
	}
	delivery.state = "in_flight"
	delivery.nextAttemptAt = nil
	value := delivery.public()
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"delivery": value}
}

func (f *Fixture) webhookDeliveryAttempt(id string, raw []byte) (int, any) {
	object, apiErr := webhookObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := webhookCheckFields(object, "number", "status", "error"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	number, apiErr := webhookRequiredU32(object, "number")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	var status *uint16
	if rawStatus, ok := object["status"]; ok && rawStatus != nil {
		number, ok := webhookUintValue(rawStatus)
		if !ok || number > math.MaxUint16 {
			return webhookStatusError(http.StatusBadRequest, "`status` must be an integer from 0 to 65535")
		}
		value := uint16(number)
		status = &value
	}
	var message *string
	if rawError, ok := object["error"]; ok && rawError != nil {
		text, ok := rawError.(string)
		if !ok {
			return webhookStatusError(http.StatusBadRequest, "`error` must be a string or null")
		}
		message = &text
	}
	f.mu.Lock()
	now, clockErr := webhookClockMs(f.clock)
	if clockErr != nil {
		f.mu.Unlock()
		return apiErrorResponse(clockErr)
	}
	delivery, ok := f.webhooks.deliveries[id]
	if !ok {
		f.mu.Unlock()
		return webhookStatusError(http.StatusNotFound, webhookErrUnknownDelivery)
	}
	if delivery.terminal() {
		f.mu.Unlock()
		return webhookStatusError(http.StatusConflict, webhookErrNotReplayable)
	}
	expected := uint32(len(delivery.attempts) + 1)
	if number != expected {
		f.mu.Unlock()
		return webhookStatusError(http.StatusConflict, webhookErrOutOfOrder)
	}
	delivery.attempts = append(delivery.attempts, webhookAttempt{
		number: number,
		atMs:   now,
		status: status,
		error:  message,
	})
	policy, hasPolicy := f.webhooks.policies[id]
	if !hasPolicy {
		policy = defaultWebhookRetryPolicy()
	}
	succeeded := status != nil && *status >= 200 && *status < 300
	if succeeded {
		delivery.state = "delivered"
		delivery.nextAttemptAt = nil
	} else if next, ok := policy.nextAttemptAt(number, now); ok {
		delivery.state = "failed"
		nextValue := next
		delivery.nextAttemptAt = &nextValue
	} else {
		delivery.state = "dead_letter"
		delivery.nextAttemptAt = nil
	}
	value := delivery.public()
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"delivery": value}
}

func (f *Fixture) webhookDeliveryReplay(id string) (int, any) {
	f.mu.Lock()
	now, clockErr := webhookClockMs(f.clock)
	if clockErr != nil {
		f.mu.Unlock()
		return apiErrorResponse(clockErr)
	}
	delivery, ok := f.webhooks.deliveries[id]
	if !ok {
		f.mu.Unlock()
		return webhookStatusError(http.StatusNotFound, webhookErrUnknownDelivery)
	}
	if !delivery.terminal() {
		f.mu.Unlock()
		return webhookStatusError(http.StatusConflict, webhookErrNotReplayable)
	}
	delivery.state = "queued"
	next := now
	delivery.nextAttemptAt = &next
	delivery.replayed = true
	value := delivery.public()
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"delivery": value}
}
