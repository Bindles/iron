package auth

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"net/http"
	"time"
)

// Session is one request's view of server-side state. A browser only carries
// the opaque id; values and the CSRF token stay in the session backend.
type Session struct {
	store       *SessionStore
	ID          string
	created     bool
	destroyed   bool
	previousIDs []string
	data        map[string]string
	csrf        string
	err         error
}

// Err reports a backend failure while loading or committing the session.
// Application handlers that call Sessions().Load or Commit should check it
// before they trust the session. The auth handler turns it into a 503.
func (s *Session) Err() error {
	if s == nil {
		return nil
	}
	return s.err
}

// Get returns a session value, or "" when the key is absent.
func (s *Session) Get(key string) string { return s.data[key] }

// lookup returns a session value and whether the key is present. An empty
// stored value is different from an absent key.
func (s *Session) lookup(key string) (string, bool) {
	value, ok := s.data[key]
	return value, ok
}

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
	// 256 bits, as NIST SP 800-63B asks of a session secret. The value the
	// browser holds is never the value the backend stores; sessionKey hashes it.
	b := make([]byte, 32)
	if _, err := rand.Read(b); err != nil {
		panic("auth: crypto/rand unavailable: " + err.Error())
	}
	return hex.EncodeToString(b)
}

// sessionKey is the backend key for a browser session id. A leaked session
// table therefore contains digests, not values a client can put in a cookie.
// Existing sessions stored by an older version are invalid after this change.
func sessionKey(id string) string {
	sum := sha256.Sum256([]byte(id))
	return hex.EncodeToString(sum[:])
}

// SessionStore owns the cookie policy and the request session lifecycle. The
// records live in a SessionBackend, so the same cookie contract works with the
// in-memory default or a shared PostgreSQL backend.
type SessionStore struct {
	CookieName string
	MaxAge     time.Duration
	Secure     bool
	SameSite   http.SameSite

	backend SessionBackend
}

// NewSessionStore returns a store backed by memory. A zero maxAge makes the
// browser cookie a session cookie and disables expiry of the server-side
// record. Auth state still times out after Config.Timeout; values an
// application stores in a zero-age session live until the backend removes
// them.
func NewSessionStore(cookieName string, maxAge time.Duration) *SessionStore {
	return NewSessionStoreWithBackend(cookieName, maxAge, NewMemorySessionBackend())
}

// NewSessionStoreWithBackend returns a store with the supplied persistence
// backend. A nil backend uses the in-memory default. The backend is the seam
// for a shared session table, Redis or another multi-process store.
func NewSessionStoreWithBackend(cookieName string, maxAge time.Duration, backend SessionBackend) *SessionStore {
	if backend == nil {
		backend = NewMemorySessionBackend()
	}
	return &SessionStore{
		CookieName: cookieName,
		MaxAge:     maxAge,
		SameSite:   http.SameSiteLaxMode,
		backend:    backend,
	}
}

func validID(id string) bool {
	if len(id) != 64 {
		return false
	}
	for _, c := range id {
		if (c < '0' || c > '9') && (c < 'a' || c > 'f') {
			return false
		}
	}
	return true
}

// Load returns the cookie session, or a fresh empty one. A backend failure is
// recorded on the returned session; call Err and do not trust the session.
func (s *SessionStore) Load(r *http.Request) *Session {
	now := time.Now()
	var id string
	if c, err := r.Cookie(s.CookieName); err == nil && validID(c.Value) {
		id = c.Value
	}
	if id != "" {
		record, err := s.backend.Load(r.Context(), sessionKey(id), now)
		if err == nil && record != nil {
			return &Session{
				store: s, ID: id, data: cloneData(record.Data), csrf: record.CSRF,
			}
		}
		if err != nil && !errors.Is(err, ErrSessionNotFound) {
			return &Session{
				store: s, ID: newID(), created: true,
				data: map[string]string{}, csrf: newID(), err: err,
			}
		}
	}
	return &Session{
		store: s, ID: newID(), created: true, data: map[string]string{}, csrf: newID(),
	}
}

func cloneData(in map[string]string) map[string]string {
	out := make(map[string]string, len(in))
	for k, v := range in {
		out[k] = v
	}
	return out
}

// Lookup returns a session value without creating a cookie. It is intended for
// diagnostics and tests; request handlers should use Load.
func (s *SessionStore) Lookup(id, key string) (string, bool) {
	record, err := s.backend.Load(context.Background(), sessionKey(id), time.Now())
	if err != nil || record == nil {
		return "", false
	}
	value, ok := record.Data[key]
	return value, ok
}

// Commit persists the session and writes or clears its cookie. It uses a
// background context for callers that have no request context; prefer
// CommitContext when you have a deadline or cancellation signal. The returned
// error is also available from Session.Err. A backend error never writes a new
// session cookie, so the browser is not given an id that was not stored.
func (s *SessionStore) Commit(sess *Session, w http.ResponseWriter) error {
	return s.CommitContext(context.Background(), sess, w)
}

// CommitContext is Commit with a caller-supplied context for the backend write.
// A canceled context fails the commit; no new session cookie is written.
func (s *SessionStore) CommitContext(ctx context.Context, sess *Session, w http.ResponseWriter) error {
	if ctx == nil {
		ctx = context.Background()
	}
	if sess == nil || sess.store != s {
		return nil
	}
	if sess.err != nil {
		return sess.err
	}

	now := time.Now()
	var expires time.Time
	if s.MaxAge > 0 {
		expires = now.Add(s.MaxAge)
	}

	if sess.destroyed {
		ids := append(append([]string{}, sess.previousIDs...), sess.ID)
		for _, id := range ids {
			if err := s.backend.Delete(ctx, sessionKey(id)); err != nil {
				sess.err = err
				return err
			}
		}
		sess.previousIDs = nil
		http.SetCookie(w, s.cookie(""))
		return nil
	}

	if sess.ID == "" {
		err := errors.New("auth: session has no id")
		sess.err = err
		return err
	}

	record := SessionRecord{
		Data: cloneData(sess.data), CSRF: sess.csrf, LastSeen: now, ExpiresAt: expires,
	}
	retire := make([]string, len(sess.previousIDs))
	for index, id := range sess.previousIDs {
		retire[index] = sessionKey(id)
	}
	if err := s.backend.Save(ctx, sessionKey(sess.ID), record, retire); err != nil {
		sess.err = err
		return err
	}
	sess.previousIDs = nil
	created := sess.created
	sess.created = false
	if created {
		http.SetCookie(w, s.cookie(sess.ID))
	}
	return nil
}

// PruneExpired asks a backend that supports pruning to remove expired records.
// The memory backend and the PostgreSQL example implement it. Other backends
// may return nil; run their own cleanup job instead.
func (s *SessionStore) PruneExpired(ctx context.Context) error {
	pruner, ok := s.backend.(SessionPruner)
	if !ok {
		return nil
	}
	return pruner.DeleteExpired(ctx, time.Now())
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
func (s *SessionStore) Drop(id string) error {
	return s.backend.Delete(context.Background(), sessionKey(id))
}
