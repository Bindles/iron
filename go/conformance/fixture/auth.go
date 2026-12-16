package fixture

import (
	"bytes"
	"context"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/Bindles/iron/go/auth"
)

type authState struct {
	service *auth.Auth
	handler http.Handler
}

func newAuthState(f *Fixture) (*authState, error) {
	store := auth.NewMemoryStore()
	seedTime := time.Unix(mustParseUTC(DefaultClockAt), 0).UTC()
	seedUsers := []struct {
		email string
		name  string
	}{
		{"ada@example.com", "Ada Lovelace"},
		{"grace@example.com", "Grace Hopper"},
		{"alan@example.com", "Alan Turing"},
	}
	for _, seed := range seedUsers {
		user := &auth.User{
			Email:        seed.email,
			PasswordHash: seedPasswordPHC,
			ConfirmedAt:  seedTime,
			CreatedAt:    seedTime,
		}
		if err := store.CreateUser(context.Background(), user); err != nil {
			return nil, fmt.Errorf("seed auth user %s: %v", seed.email, err)
		}
	}
	cfg := auth.DefaultConfig()
	cfg.AppName = "conformance"
	cfg.BaseURL = "http://example.test"
	cfg.ThrottleAttempts = 2
	cfg.TrustProxyHeaders = true
	cfg.Store = store
	cfg.Mailer = auth.NewMemoryMailer()
	cfg.Sessions = auth.NewSessionStore("_iron_session", 30*time.Minute)
	cfg.Now = func() time.Time {
		return time.Unix(f.currentClock(), 0).UTC()
	}
	service, err := auth.New(cfg)
	if err != nil {
		return nil, fmt.Errorf("auth.New: %v", err)
	}
	return &authState{
		service: service,
		handler: service.Handler(),
	}, nil
}

func writeAuthJSON(w http.ResponseWriter, status int, value any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.WriteHeader(status)
	encoder := json.NewEncoder(w)
	encoder.SetEscapeHTML(false)
	_ = encoder.Encode(value)
}

func writeAuthError(w http.ResponseWriter, status int, message string) {
	writeAuthJSON(w, status, map[string]any{
		"error": map[string]any{"message": message, "fields": map[string]any{}},
	})
}

func (a *authState) currentUser(r *http.Request) (*auth.PublicUser, *auth.Session, error) {
	sess := a.service.Sessions().Load(r)
	user, err := a.service.CurrentUser(r.Context(), sess)
	if err != nil {
		return nil, sess, err
	}
	return user, sess, nil
}

func validCSRF(r *http.Request, sess *auth.Session) bool {
	if sess == nil {
		return false
	}
	submitted := r.Header.Get("X-CSRF-Token")
	if submitted == "" {
		if strings.HasPrefix(r.Header.Get("Content-Type"), "application/json") {
			body, err := readRequestBody(r)
			if err == nil {
				r.Body = io.NopCloser(bytes.NewReader(body))
				if value, err := decodeJSON(body); err == nil {
					if object, ok := value.(map[string]any); ok {
						if text, ok := object["authenticity_token"].(string); ok {
							submitted = text
						}
					}
				}
			}
		} else {
			_ = r.ParseForm()
			submitted = r.Form.Get("authenticity_token")
		}
	}
	if submitted == "" {
		return false
	}
	return subtle.ConstantTimeCompare([]byte(submitted), []byte(sess.CSRF())) == 1
}

// serveBearerSession authenticates GET /auth/session from an api_tokens row.
// It returns false when there is no usable bearer token so the cookie session
// handler runs instead.
func (a *authState) serveBearerSession(f *Fixture, w http.ResponseWriter, r *http.Request) bool {
	header := r.Header.Get("Authorization")
	if header == "" {
		return false
	}
	scheme, token, ok := strings.Cut(header, " ")
	if !ok || !strings.EqualFold(scheme, "bearer") {
		return false
	}
	token = strings.TrimSpace(token)
	if token == "" {
		return false
	}
	digestBytes := sha256.Sum256([]byte(token))
	digest := hex.EncodeToString(digestBytes[:])

	f.mu.Lock()
	defer f.mu.Unlock()
	tokenTable, err := tableByName("api_tokens")
	if err != nil {
		return false
	}
	var tokenRow map[string]any
	for _, row := range f.data[tokenTable.Name] {
		if text, ok := row["digest"].(string); ok && text == digest {
			tokenRow = row
			break
		}
	}
	if tokenRow == nil {
		return false
	}
	if expiresRaw, exists := tokenRow["expires_at"]; exists && expiresRaw != nil {
		expiresText, ok := expiresRaw.(string)
		if !ok {
			return false
		}
		expires, ok := ParseUTC(expiresText)
		if !ok || expires <= f.clock {
			return false
		}
	}
	userID, ok := decodeNumber(tokenRow["user_id"])
	if !ok {
		return false
	}
	userTable, err := tableByName("users")
	if err != nil {
		return false
	}
	userRow := f.findRowLocked(userTable, userID)
	if userRow == nil {
		return false
	}
	createdAt := ""
	if text, ok := userRow["created_at"].(string); ok {
		if seconds, ok := ParseUTC(text); ok {
			createdAt = strings.TrimSuffix(strings.Replace(FormatUTC(seconds), "T", " ", 1), "Z")
		}
	}
	writeAuthJSON(w, http.StatusOK, map[string]any{
		"user": map[string]any{
			"id":                  userRow["id"],
			"email":               userRow["email"],
			"confirmed":           false,
			"google_connected":    false,
			"password_set":        true,
			"totp_enabled":        false,
			"totp_recovery_codes": 0,
			"locked":              false,
			"created_at":          createdAt,
			"sign_in_count":       0,
			"current_sign_in_at":  "",
			"current_sign_in_ip":  "",
			"last_sign_in_at":     "",
			"last_sign_in_ip":     "",
		},
		"csrf_token": "",
	})
	return true
}

func (a *authState) ServeHTTP(f *Fixture, w http.ResponseWriter, r *http.Request) {
	path := r.URL.Path
	if r.Method == http.MethodGet && path == "/auth/session" {
		if a.serveBearerSession(f, w, r) {
			return
		}
	}
	if path == "/auth/api-tokens" {
		a.handleTokens(f, w, r)
		return
	}
	const prefix = "/auth/api-tokens/"
	const suffix = "/revoke"
	if strings.HasPrefix(path, prefix) && strings.HasSuffix(path, suffix) && r.Method == http.MethodPost {
		idText := strings.TrimSuffix(strings.TrimPrefix(path, prefix), suffix)
		a.handleRevoke(f, w, r, idText)
		return
	}
	a.handler.ServeHTTP(w, r)
}

func tokenPublic(row map[string]any) map[string]any {
	scopes := []any{}
	if text, ok := row["scopes"].(string); ok && strings.TrimSpace(text) != "" {
		if parsed, err := decodeJSON([]byte(text)); err == nil {
			if list, ok := parsed.([]any); ok {
				scopes = list
			}
		}
	}
	return map[string]any{
		"id":           row["id"],
		"name":         row["name"],
		"scopes":       scopes,
		"expires_at":   row["expires_at"],
		"last_used_at": row["last_used_at"],
		"created_at":   row["created_at"],
		"updated_at":   row["updated_at"],
	}
}

func (f *Fixture) tokenRowsLocked(userID int64) []map[string]any {
	table, err := tableByName("api_tokens")
	if err != nil {
		return nil
	}
	rows := make([]map[string]any, 0)
	for _, row := range f.data[table.Name] {
		rowUser, ok := decodeNumber(row["user_id"])
		if !ok || rowUser != userID {
			continue
		}
		rows = append(rows, row)
	}
	sort.SliceStable(rows, func(left, right int) bool {
		leftID, _ := decodeNumber(rows[left]["id"])
		rightID, _ := decodeNumber(rows[right]["id"])
		return leftID < rightID
	})
	return rows
}

func (a *authState) handleTokens(f *Fixture, w http.ResponseWriter, r *http.Request) {
	user, sess, err := a.currentUser(r)
	if err != nil {
		writeAuthError(w, http.StatusServiceUnavailable, "Authentication is temporarily unavailable.")
		return
	}
	if user == nil {
		writeAuthError(w, http.StatusUnauthorized, "Not signed in.")
		return
	}
	switch r.Method {
	case http.MethodGet:
		f.mu.Lock()
		rows := f.tokenRowsLocked(user.ID)
		out := make([]any, 0, len(rows))
		for _, row := range rows {
			out = append(out, tokenPublic(row))
		}
		f.mu.Unlock()
		writeAuthJSON(w, http.StatusOK, map[string]any{"tokens": out})
	case http.MethodPost:
		if !validCSRF(r, sess) {
			writeAuthError(w, http.StatusForbidden, "Can't verify CSRF token authenticity.")
			return
		}
		body, err := readRequestBody(r)
		if err != nil {
			writeAuthError(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		value, err := decodeJSON(body)
		if err != nil {
			writeAuthError(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		object, ok := value.(map[string]any)
		if !ok {
			writeAuthError(w, http.StatusBadRequest, "invalid JSON")
			return
		}
		name, _ := object["name"].(string)
		if strings.TrimSpace(name) == "" {
			writeAuthJSON(w, http.StatusUnprocessableEntity, map[string]any{
				"error": map[string]any{"message": "Name can't be blank.", "fields": map[string]any{"name": "can't be blank"}},
			})
			return
		}
		var expiresAt any = nil
		if rawDays, ok := object["expires_in_days"]; ok && rawDays != nil {
			var days int64
			switch typed := rawDays.(type) {
			case string:
				parsed, parseErr := strconv.ParseInt(strings.TrimSpace(typed), 10, 64)
				if parseErr != nil {
					writeAuthError(w, http.StatusUnprocessableEntity, "Expires in days is not a number.")
					return
				}
				days = parsed
			default:
				parsed, parseErr := parseID(typed)
				if parseErr != nil {
					writeAuthError(w, http.StatusUnprocessableEntity, "Expires in days is not a number.")
					return
				}
				days = parsed
			}
			if days <= 0 {
				writeAuthError(w, http.StatusUnprocessableEntity, "Expires in days must be greater than zero.")
				return
			}
			formatted := FormatUTC(f.currentClock() + days*86400)
			expiresAt = formatted
		}
		rawBytes := make([]byte, 24)
		if _, err := rand.Read(rawBytes); err != nil {
			writeAuthError(w, http.StatusInternalServerError, "Could not create token.")
			return
		}
		raw := "iron_api_" + hex.EncodeToString(rawBytes)
		digestBytes := sha256.Sum256([]byte(raw))
		digest := hex.EncodeToString(digestBytes[:])
		now := f.Clock()
		f.mu.Lock()
		table, tableErr := tableByName("api_tokens")
		if tableErr != nil {
			f.mu.Unlock()
			writeAuthError(w, http.StatusInternalServerError, "Could not create token.")
			return
		}
		row := map[string]any{
			"id":           f.nextAutoIDLocked(table),
			"user_id":      user.ID,
			"name":         name,
			"digest":       digest,
			"scopes":       `["read"]`,
			"expires_at":   expiresAt,
			"last_used_at": nil,
			"created_at":   now,
			"updated_at":   now,
		}
		saved := f.insertRowLocked(table, row)
		public := tokenPublic(saved)
		f.mu.Unlock()
		writeAuthJSON(w, http.StatusCreated, map[string]any{"token": public, "raw": raw})
	default:
		writeAuthError(w, http.StatusMethodNotAllowed, "Method not allowed.")
	}
}

func (a *authState) handleRevoke(f *Fixture, w http.ResponseWriter, r *http.Request, idText string) {
	user, sess, err := a.currentUser(r)
	if err != nil {
		writeAuthError(w, http.StatusServiceUnavailable, "Authentication is temporarily unavailable.")
		return
	}
	if user == nil {
		writeAuthError(w, http.StatusUnauthorized, "Not signed in.")
		return
	}
	if !validCSRF(r, sess) {
		writeAuthError(w, http.StatusForbidden, "Can't verify CSRF token authenticity.")
		return
	}
	id, parseErr := strconv.ParseInt(strings.TrimSpace(idText), 10, 64)
	if parseErr != nil {
		writeAuthError(w, http.StatusNotFound, "Token not found.")
		return
	}
	f.mu.Lock()
	table, tableErr := tableByName("api_tokens")
	if tableErr != nil {
		f.mu.Unlock()
		writeAuthError(w, http.StatusNotFound, "Token not found.")
		return
	}
	rows := f.data[table.Name]
	found := false
	kept := make([]map[string]any, 0, len(rows))
	for _, row := range rows {
		rowID, idOK := decodeNumber(row["id"])
		rowUser, userOK := decodeNumber(row["user_id"])
		if idOK && userOK && rowID == id && rowUser == user.ID {
			found = true
			continue
		}
		kept = append(kept, row)
	}
	if found {
		f.data[table.Name] = kept
	}
	f.mu.Unlock()
	if !found {
		writeAuthError(w, http.StatusNotFound, "Token not found.")
		return
	}
	writeAuthJSON(w, http.StatusOK, map[string]any{"revoked": true})
}
