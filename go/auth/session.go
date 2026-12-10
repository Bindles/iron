package auth

import (
	"crypto/rand"
	"encoding/hex"
	"net/http"
	"sync"
	"time"
)

type sessionEntry struct {
	data     map[string]string
	csrf     string
	lastSeen time.Time
}

// Session is one request's view of server-side state. A browser only carries
// the opaque id; values and the CSRF token stay in SessionStore.
type Session struct {
	store       *SessionStore
	ID          string
	created     bool
	destroyed   bool
	previousIDs []string
	data        map[string]string
	csrf        string
}

// Get returns a session value, or "" when the key is absent.
func (s *Session) Get(key string) string { return s.data[key] }

// Set stores a session value. The value is committed at the end of the
// request.
func (s *Session) Set(key, value string) { s.data[key] = value }

// Remove deletes a session value.
func (s *Session) Remove(key string) { delete(s.data, key) }

// CSRF returns the authenticity token bound to this session.
func (s *Session) CSRF() string { return s.csrf }

// Created reports whether this request created a session, which is when the
// browser receives the cookie.
func (s *Session) Created() bool { return s.created }

// Destroyed reports whether the session is scheduled for deletion.
func (s *Session) Destroyed() bool { return s.destroyed }

// Regenerate rotates both the session id and the CSRF token. The old ids are
// retired on Commit, so a pre-login cookie cannot become authenticated.
func (s *Session) Regenerate() {
	if s.ID != "" {
		s.previousIDs = append(s.previousIDs, s.ID)
	}
	s.ID = newID()
	s.csrf = newID()
	s.created = true
	s.destroyed = false
}

// Destroy clears the session on the next Commit.
func (s *Session) Destroy() {
	s.destroyed = true
	s.data = map[string]string{}
}

func newID() string {
	b := make([]byte, 16)
	if _, err := rand.Read(b); err != nil {
		panic("auth: crypto/rand unavailable: " + err.Error())
	}
	return hex.EncodeToString(b)
}

// SessionStore keeps sessions in memory. The same store is shared by auth and
// application handlers; a SQL/Redis adapter can implement the same small
// surface if an application needs multi-process sessions.
type SessionStore struct {
	CookieName string
	MaxAge     time.Duration
	Secure     bool
	SameSite   http.SameSite

	mu      sync.Mutex
	entries map[string]*sessionEntry
}

// NewSessionStore returns an empty in-memory session store. A zero maxAge
// makes the browser cookie a session cookie and disables expiry of the
// server-side entry. Auth state still times out after Config.Timeout; values
// an application stores in a zero-age session live until the process exits.
func NewSessionStore(cookieName string, maxAge time.Duration) *SessionStore {
	return &SessionStore{
		CookieName: cookieName,
		MaxAge:     maxAge,
		SameSite:   http.SameSiteLaxMode,
		entries:    map[string]*sessionEntry{},
	}
}

func validID(id string) bool {
	if len(id) != 32 {
		return false
	}
	for _, c := range id {
		if (c < '0' || c > '9') && (c < 'a' || c > 'f') {
			return false
		}
	}
	return true
}

// Load returns the cookie session, or a fresh empty one.
func (s *SessionStore) Load(r *http.Request) *Session {
	now := time.Now()
	var id string
	if c, err := r.Cookie(s.CookieName); err == nil && validID(c.Value) {
		id = c.Value
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if id != "" {
		if entry, ok := s.entries[id]; ok {
			if s.MaxAge <= 0 || now.Sub(entry.lastSeen) <= s.MaxAge {
				entry.lastSeen = now
				return &Session{
					store: s, ID: id, data: cloneData(entry.data), csrf: entry.csrf,
				}
			}
			delete(s.entries, id)
		}
	}
	if len(s.entries) > 10_000 {
		for key, entry := range s.entries {
			if s.MaxAge > 0 && now.Sub(entry.lastSeen) > s.MaxAge {
				delete(s.entries, key)
			}
		}
	}
	id = newID()
	csrf := newID()
	s.entries[id] = &sessionEntry{data: map[string]string{}, csrf: csrf, lastSeen: now}
	return &Session{
		store: s, ID: id, created: true, data: map[string]string{}, csrf: csrf,
	}
}

func cloneData(in map[string]string) map[string]string {
	out := make(map[string]string, len(in))
	for k, v := range in {
		out[k] = v
	}
	return out
}

// Lookup returns a session value without creating a cookie.
func (s *SessionStore) Lookup(id, key string) (string, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	entry, ok := s.entries[id]
	if !ok {
		return "", false
	}
	v, ok := entry.data[key]
	return v, ok
}

// Commit persists the session and writes or clears its cookie.
func (s *SessionStore) Commit(sess *Session, w http.ResponseWriter) {
	if sess == nil || sess.store != s {
		return
	}
	s.mu.Lock()
	for _, old := range sess.previousIDs {
		delete(s.entries, old)
	}
	sess.previousIDs = nil
	if sess.destroyed {
		delete(s.entries, sess.ID)
		s.mu.Unlock()
		http.SetCookie(w, s.cookie(""))
		return
	}
	s.entries[sess.ID] = &sessionEntry{
		data: cloneData(sess.data), csrf: sess.csrf, lastSeen: time.Now(),
	}
	created := sess.created
	sess.created = false
	s.mu.Unlock()
	if created {
		http.SetCookie(w, s.cookie(sess.ID))
	}
}

func (s *SessionStore) cookie(value string) *http.Cookie {
	c := &http.Cookie{
		Name:     s.CookieName,
		Value:    value,
		Path:     "/",
		HttpOnly: true,
		Secure:   s.Secure,
		SameSite: s.SameSite,
	}
	if value == "" {
		c.MaxAge = -1
	} else if s.MaxAge > 0 {
		c.MaxAge = int(s.MaxAge / time.Second)
	}
	return c
}

// Drop removes a session id, used by tests and by an explicit reset.
func (s *SessionStore) Drop(id string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.entries, id)
}
