package auth

import (
	"context"
	"errors"
	"sync"
	"time"
)

// ErrSessionNotFound reports an unknown or expired session id.
var ErrSessionNotFound = errors.New("auth: session not found")

// SessionRecord is the persisted part of a session.
type SessionRecord struct {
	Data      map[string]string
	CSRF      string
	LastSeen  time.Time
	ExpiresAt time.Time
}

// SessionBackend persists session records for SessionStore. Implementations
// must be safe for concurrent use.
//
// Save must be atomic: delete every id in retire and upsert the current record
// in one transaction. A crash must not leave an old pre-login id usable after
// rotation. Load returns ErrSessionNotFound for an unknown or expired id.
type SessionBackend interface {
	Load(ctx context.Context, id string, now time.Time) (*SessionRecord, error)
	Save(ctx context.Context, id string, record SessionRecord, retire []string) error
	Delete(ctx context.Context, id string) error
}

// SessionPruner is implemented by backends that can remove expired records.
// SessionStore.PruneExpired calls it when present.
type SessionPruner interface {
	DeleteExpired(ctx context.Context, now time.Time) error
}

// MemorySessionBackend is a concurrency-safe in-memory SessionBackend for
// tests, examples and single-process deployments.
type MemorySessionBackend struct {
	mu      sync.Mutex
	entries map[string]*SessionRecord
}

// NewMemorySessionBackend returns an empty in-memory backend.
func NewMemorySessionBackend() *MemorySessionBackend {
	return &MemorySessionBackend{entries: map[string]*SessionRecord{}}
}

func cloneSessionRecord(in *SessionRecord) *SessionRecord {
	if in == nil {
		return nil
	}
	out := *in
	out.Data = cloneData(in.Data)
	if out.Data == nil {
		out.Data = map[string]string{}
	}
	return &out
}

// Load returns a copy of the record. Expired records are removed.
func (m *MemorySessionBackend) Load(_ context.Context, id string, now time.Time) (*SessionRecord, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	record, ok := m.entries[id]
	if !ok {
		return nil, ErrSessionNotFound
	}
	if !record.ExpiresAt.IsZero() && !now.Before(record.ExpiresAt) {
		delete(m.entries, id)
		return nil, ErrSessionNotFound
	}
	return cloneSessionRecord(record), nil
}

// Save retires old ids and replaces the current record under one lock.
func (m *MemorySessionBackend) Save(_ context.Context, id string, record SessionRecord, retire []string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, old := range retire {
		delete(m.entries, old)
	}
	if len(m.entries) >= 10_000 {
		now := time.Now()
		for key, entry := range m.entries {
			if !entry.ExpiresAt.IsZero() && !now.Before(entry.ExpiresAt) {
				delete(m.entries, key)
			}
		}
	}
	m.entries[id] = cloneSessionRecord(&record)
	return nil
}

// Delete removes one record. An unknown id is not an error.
func (m *MemorySessionBackend) Delete(_ context.Context, id string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	delete(m.entries, id)
	return nil
}

// DeleteExpired removes every expired record.
func (m *MemorySessionBackend) DeleteExpired(_ context.Context, now time.Time) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	for key, entry := range m.entries {
		if !entry.ExpiresAt.IsZero() && !now.Before(entry.ExpiresAt) {
			delete(m.entries, key)
		}
	}
	return nil
}
