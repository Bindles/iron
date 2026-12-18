package auth

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"sort"
	"strconv"
	"strings"
)

const (
	// EnvelopeKey is the single session key that holds the versioned auth
	// envelope. One JSON string maps each signed-in scope to its entry.
	EnvelopeKey = "auth.v2"
	// EnvelopeVersion is the only supported auth.v2 version.
	EnvelopeVersion = 2
	// MaxEnvelopeBytes is the maximum encoded size of auth.v2.
	MaxEnvelopeBytes = 16 * 1024
	// DefaultScope keeps the legacy tables, routes and cookie.
	DefaultScope = "user"
	// MaxScopeNameLen is the maximum scope name length in bytes.
	MaxScopeNameLen = 32

	legacyCSRFKey = "auth.csrf"
)

var legacySignedInKeys = [...]string{sessionUserID, sessionVersion, sessionSignedIn, legacyCSRFKey}

// ValidScopeName reports whether scope is a valid scope slug: lowercase ASCII
// letters, digits or "_", 1 to 32 bytes. "auth" and "__conformance" are
// reserved.
func ValidScopeName(scope string) bool {
	if scope == "" || len(scope) > MaxScopeNameLen || scope == "auth" || scope == "__conformance" {
		return false
	}
	for i := 0; i < len(scope); i++ {
		c := scope[i]
		if (c < 'a' || c > 'z') && (c < '0' || c > '9') && c != '_' {
			return false
		}
	}
	return true
}

// ScopeSession is one authenticated scope entry inside auth.v2.
type ScopeSession struct {
	UserID         string `json:"user_id"`
	SessionVersion uint64 `json:"session_version"`
	CSRF           string `json:"csrf"`
	StartedAt      int64  `json:"started_at"`
}

// ScopeEnvelope is the parsed auth.v2 envelope: one entry per signed-in scope.
type ScopeEnvelope struct {
	Scopes map[string]ScopeSession
}

func newScopeEnvelope() ScopeEnvelope {
	return ScopeEnvelope{Scopes: map[string]ScopeSession{}}
}

func isCanonicalUserID(value string) bool {
	if value == "" || (len(value) > 1 && value[0] == '0') {
		return false
	}
	for i := 0; i < len(value); i++ {
		if value[i] < '0' || value[i] > '9' {
			return false
		}
	}
	return true
}

func parseNonNegativeInteger(value string) (uint64, bool) {
	if value == "" {
		return 0, false
	}
	for i := 0; i < len(value); i++ {
		if value[i] < '0' || value[i] > '9' {
			return 0, false
		}
	}
	n, err := strconv.ParseUint(value, 10, 64)
	return n, err == nil
}

func parseSignedInteger(value string) (int64, bool) {
	digits := strings.TrimPrefix(value, "-")
	if digits == "" {
		return 0, false
	}
	for i := 0; i < len(digits); i++ {
		if digits[i] < '0' || digits[i] > '9' {
			return 0, false
		}
	}
	n, err := strconv.ParseInt(value, 10, 64)
	return n, err == nil
}

// ParseScopeEnvelope parses and validates one serialized auth.v2 value. One
// bad entry fails the whole envelope.
func ParseScopeEnvelope(input string) (ScopeEnvelope, error) {
	if len(input) > MaxEnvelopeBytes {
		return ScopeEnvelope{}, fmt.Errorf("auth envelope is %d bytes; the limit is %d", len(input), MaxEnvelopeBytes)
	}
	decoder := json.NewDecoder(strings.NewReader(input))
	decoder.UseNumber()
	var root any
	if err := decoder.Decode(&root); err != nil {
		return ScopeEnvelope{}, fmt.Errorf("auth envelope is not valid JSON: %v", err)
	}
	if err := decoder.Decode(new(any)); err != io.EOF {
		return ScopeEnvelope{}, errors.New("auth envelope is not valid JSON: trailing data")
	}
	object, ok := root.(map[string]any)
	if !ok {
		return ScopeEnvelope{}, errors.New("auth envelope root must be a JSON object")
	}
	versionRaw, ok := object["v"].(json.Number)
	if !ok {
		return ScopeEnvelope{}, errors.New("auth envelope version must be exactly 2")
	}
	version, err := strconv.ParseInt(string(versionRaw), 10, 64)
	if err != nil || version != EnvelopeVersion {
		return ScopeEnvelope{}, errors.New("auth envelope version must be exactly 2")
	}
	rawScopes, ok := object["scopes"].(map[string]any)
	if !ok {
		return ScopeEnvelope{}, errors.New("auth envelope scopes must be a JSON object")
	}
	envelope := newScopeEnvelope()
	for scope, rawEntry := range rawScopes {
		if !ValidScopeName(scope) {
			return ScopeEnvelope{}, fmt.Errorf("auth envelope scope %q is invalid", scope)
		}
		entryObject, ok := rawEntry.(map[string]any)
		if !ok {
			return ScopeEnvelope{}, fmt.Errorf("auth envelope entry for scope %q is invalid", scope)
		}
		userID, ok := entryObject["user_id"].(string)
		if !ok || !isCanonicalUserID(userID) {
			return ScopeEnvelope{}, fmt.Errorf("auth envelope entry for scope %q has an invalid user_id", scope)
		}
		sessionVersionRaw, ok := entryObject["session_version"].(json.Number)
		if !ok {
			return ScopeEnvelope{}, fmt.Errorf("auth envelope entry for scope %q has an invalid session_version", scope)
		}
		sessionVersion, err := strconv.ParseUint(string(sessionVersionRaw), 10, 64)
		if err != nil {
			return ScopeEnvelope{}, fmt.Errorf("auth envelope entry for scope %q has an invalid session_version", scope)
		}
		csrf, ok := entryObject["csrf"].(string)
		if !ok || csrf == "" {
			return ScopeEnvelope{}, fmt.Errorf("auth envelope entry for scope %q has an invalid csrf", scope)
		}
		startedAtRaw, ok := entryObject["started_at"].(json.Number)
		if !ok {
			return ScopeEnvelope{}, fmt.Errorf("auth envelope entry for scope %q has an invalid started_at", scope)
		}
		startedAt, err := strconv.ParseInt(string(startedAtRaw), 10, 64)
		if err != nil {
			return ScopeEnvelope{}, fmt.Errorf("auth envelope entry for scope %q has an invalid started_at", scope)
		}
		envelope.Scopes[scope] = ScopeSession{
			UserID:         userID,
			SessionVersion: sessionVersion,
			CSRF:           csrf,
			StartedAt:      startedAt,
		}
	}
	return envelope, nil
}

// Encode validates the envelope and returns its compact JSON representation.
func (e ScopeEnvelope) Encode() (string, error) {
	scopes := make(map[string]ScopeSession, len(e.Scopes))
	for scope, entry := range e.Scopes {
		if !ValidScopeName(scope) {
			return "", fmt.Errorf("auth envelope scope %q is invalid", scope)
		}
		if !isCanonicalUserID(entry.UserID) {
			return "", fmt.Errorf("auth envelope entry for scope %q has an invalid user_id", scope)
		}
		if entry.CSRF == "" {
			return "", fmt.Errorf("auth envelope entry for scope %q has an invalid csrf", scope)
		}
		scopes[scope] = entry
	}
	wire := struct {
		V      int                     `json:"v"`
		Scopes map[string]ScopeSession `json:"scopes"`
	}{V: EnvelopeVersion, Scopes: scopes}
	encoded, err := json.Marshal(wire)
	if err != nil {
		return "", err
	}
	if len(encoded) > MaxEnvelopeBytes {
		return "", fmt.Errorf("auth envelope is %d bytes; the limit is %d", len(encoded), MaxEnvelopeBytes)
	}
	return string(encoded), nil
}

// readScopeEnvelope returns the effective envelope. A present auth.v2 that
// fails to parse fails closed to an empty envelope and never falls back to
// legacy keys. Only an absent auth.v2 reads the legacy flat keys as the user
// scope.
func readScopeEnvelope(sess *Session) ScopeEnvelope {
	if sess == nil {
		return newScopeEnvelope()
	}
	if raw, ok := sess.lookup(EnvelopeKey); ok {
		envelope, err := ParseScopeEnvelope(raw)
		if err != nil {
			return newScopeEnvelope()
		}
		return envelope
	}
	return readLegacyEnvelope(sess)
}

func readLegacyEnvelope(sess *Session) ScopeEnvelope {
	envelope := newScopeEnvelope()
	userID, ok := sess.lookup(sessionUserID)
	if !ok || !isCanonicalUserID(userID) {
		return envelope
	}
	versionRaw, ok := sess.lookup(sessionVersion)
	if !ok {
		return envelope
	}
	sessionVersion, ok := parseNonNegativeInteger(versionRaw)
	if !ok {
		return envelope
	}
	signedRaw, ok := sess.lookup(sessionSignedIn)
	if !ok {
		return envelope
	}
	startedAt, ok := parseSignedInteger(signedRaw)
	if !ok {
		return envelope
	}
	csrf, _ := sess.lookup(legacyCSRFKey)
	envelope.Scopes[DefaultScope] = ScopeSession{
		UserID:         userID,
		SessionVersion: sessionVersion,
		CSRF:           csrf,
		StartedAt:      startedAt,
	}
	return envelope
}

// writeScopeEnvelope writes auth.v2 only and removes the legacy signed-in
// keys. An entry without a CSRF token gets a fresh one. Other session keys
// stay untouched.
func writeScopeEnvelope(sess *Session, envelope ScopeEnvelope) error {
	if sess == nil {
		return errors.New("auth: nil session")
	}
	normalized := ScopeEnvelope{Scopes: make(map[string]ScopeSession, len(envelope.Scopes))}
	for scope, entry := range envelope.Scopes {
		if entry.CSRF == "" {
			entry.CSRF = newID()
		}
		normalized.Scopes[scope] = entry
	}
	encoded, err := normalized.Encode()
	if err != nil {
		return err
	}
	sess.Set(EnvelopeKey, encoded)
	for _, key := range legacySignedInKeys {
		sess.Remove(key)
	}
	return nil
}

func (a *Auth) scopeEntry(sess *Session) (ScopeSession, bool) {
	if sess == nil {
		return ScopeSession{}, false
	}
	entry, ok := readScopeEnvelope(sess).Scopes[a.cfg.Scope]
	return entry, ok
}

func (a *Auth) hasScopeEntry(sess *Session) bool {
	_, ok := a.scopeEntry(sess)
	return ok
}

// csrfToken returns the acting scope's CSRF token. A signed-in scope uses its
// envelope entry's token; an anonymous scope (or one whose entry has no token
// yet) uses the session-level token. A token from another scope never matches.
func (a *Auth) csrfToken(sess *Session) string {
	if sess == nil {
		return ""
	}
	if entry, ok := readScopeEnvelope(sess).Scopes[a.cfg.Scope]; ok && entry.CSRF != "" {
		return entry.CSRF
	}
	return sess.CSRF()
}

// clearStaleScope removes only the acting scope's signed-in entry and rotates
// the session. Other scopes in the envelope survive; a legacy session is
// cleared the legacy way.
func (a *Auth) clearStaleScope(sess *Session) {
	if sess == nil {
		return
	}
	if raw, ok := sess.lookup(EnvelopeKey); ok {
		envelope, err := ParseScopeEnvelope(raw)
		if err != nil {
			return
		}
		if _, present := envelope.Scopes[a.cfg.Scope]; !present {
			return
		}
		delete(envelope.Scopes, a.cfg.Scope)
		if err := writeScopeEnvelope(sess, envelope); err != nil {
			return
		}
		sess.Regenerate()
		return
	}
	if a.cfg.Scope == DefaultScope && sess.Get(sessionUserID) != "" {
		ClearStale(sess)
	}
}

// clearScope removes only the acting scope's signed-in entry. A legacy session
// migrates to auth.v2 on this write and every other scope stays intact.
func (a *Auth) clearScope(sess *Session) error {
	if sess == nil {
		return nil
	}
	envelope := readScopeEnvelope(sess)
	delete(envelope.Scopes, a.cfg.Scope)
	return writeScopeEnvelope(sess, envelope)
}

// Registry holds one Auth service per named scope. The registry rejects
// duplicate scope names, route prefixes and cookie names when it is built, so
// a collision fails at startup instead of at request time.
type Registry struct {
	order   []string
	auths   map[string]*Auth
	handler http.Handler
}

// DefaultConfigForScope returns the password-only defaults for one scope. The
// default user scope keeps PathPrefix /auth and the _iron_session cookie; a
// named scope mounts at /<scope>/auth and uses the
// _iron_auth_<scope>_session cookie.
func DefaultConfigForScope(scope string) Config {
	cfg := DefaultConfig()
	if scope == "" {
		scope = DefaultScope
	}
	cfg.Scope = scope
	if scope == DefaultScope {
		cfg.PathPrefix = "/auth"
	} else {
		cfg.PathPrefix = "/" + scope + "/auth"
	}
	return cfg
}

// resolveScopeFields normalizes Scope and derives PathPrefix the same way the
// Rust resolve_scope_fields does: the user scope defaults to /auth, a named
// scope defaults to /<scope>/auth, and a named scope that still carries the
// default /auth prefix moves to /<scope>/auth. Any other prefix is kept.
func resolveScopeFields(cfg Config) (Config, error) {
	if cfg.Scope == "" {
		cfg.Scope = DefaultScope
	}
	if !ValidScopeName(cfg.Scope) {
		return cfg, fmt.Errorf("auth: scope %q is invalid: use lowercase letters, digits or _ (1-%d bytes; auth and __conformance are reserved)", cfg.Scope, MaxScopeNameLen)
	}
	if cfg.PathPrefix == "" || (cfg.Scope != DefaultScope && cfg.PathPrefix == "/auth") {
		if cfg.Scope == DefaultScope {
			cfg.PathPrefix = "/auth"
		} else {
			cfg.PathPrefix = "/" + cfg.Scope + "/auth"
		}
	}
	return cfg, nil
}

func defaultSessionCookieName(scope string) string {
	if scope == DefaultScope {
		return "_iron_session"
	}
	return "_iron_auth_" + scope + "_session"
}

// NewRegistry builds one Auth service per config and mounts each at its
// PathPrefix. Scope names, route prefixes and cookie names (including the
// derived _remember cookie) must be unique.
func NewRegistry(configs ...Config) (*Registry, error) {
	type planned struct {
		cfg          Config
		scope        string
		prefix       string
		sessionName  string
		rememberName string
	}
	plans := make([]planned, 0, len(configs))
	for _, cfg := range configs {
		var err error
		cfg, err = resolveScopeFields(cfg)
		if err != nil {
			return nil, err
		}
		scope := cfg.Scope
		prefix := cfg.PathPrefix
		sessionName := defaultSessionCookieName(scope)
		if cfg.Sessions != nil {
			sessionName = cfg.Sessions.CookieName
		}
		rememberName := sessionName + "_remember"
		for _, other := range plans {
			switch {
			case other.scope == scope:
				return nil, fmt.Errorf("auth scope %q is already registered", scope)
			case other.prefix == prefix:
				return nil, fmt.Errorf("auth path_prefix %q is already used by scope %q", prefix, other.scope)
			case other.sessionName == sessionName || other.sessionName == rememberName || other.rememberName == sessionName || other.rememberName == rememberName:
				return nil, fmt.Errorf("auth cookie %q or %q is already used by scope %q", sessionName, rememberName, other.scope)
			}
		}
		plans = append(plans, planned{cfg: cfg, scope: scope, prefix: prefix, sessionName: sessionName, rememberName: rememberName})
	}

	registry := &Registry{auths: make(map[string]*Auth, len(plans))}
	for _, plan := range plans {
		cfg := plan.cfg
		cfg.Scope = plan.scope
		cfg.PathPrefix = plan.prefix
		service, err := New(cfg)
		if err != nil {
			return nil, err
		}
		registry.auths[plan.scope] = service
		registry.order = append(registry.order, plan.scope)
	}
	sort.Strings(registry.order)

	mux := http.NewServeMux()
	for _, scope := range registry.order {
		service := registry.auths[scope]
		handler := service.Handler()
		mux.Handle(service.cfg.PathPrefix, handler)
		mux.Handle(service.cfg.PathPrefix+"/", handler)
	}
	registry.handler = mux
	return registry, nil
}

// Auth returns the service for one scope.
func (r *Registry) Auth(scope string) (*Auth, bool) {
	service, ok := r.auths[scope]
	return service, ok
}

// Require returns the service for one scope, or an error for an unknown name.
// Startup and routing code should use this so an unknown scope is an explicit
// error, not a silent fallback.
func (r *Registry) Require(scope string) (*Auth, error) {
	if service, ok := r.auths[scope]; ok {
		return service, nil
	}
	return nil, fmt.Errorf("auth: unknown scope %q", scope)
}

// Scopes returns the registered scope names in stable sorted order.
func (r *Registry) Scopes() []string {
	return append([]string(nil), r.order...)
}

// Len returns how many scopes are registered.
func (r *Registry) Len() int { return len(r.order) }

// Handler mounts every scope at its PathPrefix.
func (r *Registry) Handler() http.Handler { return r.handler }
