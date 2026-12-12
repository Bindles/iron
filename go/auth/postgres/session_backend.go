// Package postgres provides a PostgreSQL SessionBackend for auth.SessionStore.
// It uses database/sql and the auth_sessions table described in README.md.
package postgres

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"time"

	"github.com/Bindles/iron/go/auth"
)

var (
	_ auth.SessionBackend = (*SessionBackend)(nil)
	_ auth.SessionPruner  = (*SessionBackend)(nil)
)

// SessionBackend stores sessions in the auth_sessions table. It is safe for
// concurrent use because every operation is one SQL statement or transaction.
type SessionBackend struct {
	db *sql.DB
}

// NewSessionBackend wraps db. The caller owns the database handle and supplies
// a PostgreSQL driver (for example github.com/jackc/pgx/v5/stdlib).
func NewSessionBackend(db *sql.DB) *SessionBackend {
	if db == nil {
		panic("auth/postgres: nil *sql.DB")
	}
	return &SessionBackend{db: db}
}

// Load returns one unexpired record.
func (s *SessionBackend) Load(ctx context.Context, id string, now time.Time) (*auth.SessionRecord, error) {
	var (
		record  auth.SessionRecord
		data    []byte
		expires sql.NullTime
	)
	err := s.db.QueryRowContext(ctx, `
		select csrf_token, data, last_seen_at, expires_at
		from auth_sessions
		where id = $1 and (expires_at is null or expires_at > $2)`,
		id, now,
	).Scan(&record.CSRF, &data, &record.LastSeen, &expires)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, auth.ErrSessionNotFound
	}
	if err != nil {
		return nil, err
	}
	if len(data) > 0 {
		if err := json.Unmarshal(data, &record.Data); err != nil {
			return nil, err
		}
	}
	if record.Data == nil {
		record.Data = map[string]string{}
	}
	if expires.Valid {
		record.ExpiresAt = expires.Time
	}
	return &record, nil
}

// Save retires old ids and upserts the current record in one transaction.
func (s *SessionBackend) Save(ctx context.Context, id string, record auth.SessionRecord, retire []string) error {
	data, err := json.Marshal(record.Data)
	if err != nil {
		return err
	}
	if len(record.Data) == 0 {
		data = []byte("{}")
	}
	expires := sql.NullTime{Time: record.ExpiresAt, Valid: !record.ExpiresAt.IsZero()}

	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()

	for _, old := range retire {
		if _, err := tx.ExecContext(ctx, `delete from auth_sessions where id = $1`, old); err != nil {
			return err
		}
	}
	if _, err := tx.ExecContext(ctx, `
		insert into auth_sessions (id, csrf_token, data, last_seen_at, expires_at)
		values ($1, $2, $3, $4, $5)
		on conflict (id) do update set
			csrf_token = excluded.csrf_token,
			data = excluded.data,
			last_seen_at = excluded.last_seen_at,
			expires_at = excluded.expires_at`,
		id, record.CSRF, data, record.LastSeen, expires,
	); err != nil {
		return err
	}
	return tx.Commit()
}

// Delete removes one record. An unknown id is not an error.
func (s *SessionBackend) Delete(ctx context.Context, id string) error {
	_, err := s.db.ExecContext(ctx, `delete from auth_sessions where id = $1`, id)
	return err
}

// DeleteExpired removes records whose absolute expiry has passed.
func (s *SessionBackend) DeleteExpired(ctx context.Context, now time.Time) error {
	_, err := s.db.ExecContext(ctx, `
		delete from auth_sessions
		where expires_at is not null and expires_at <= $1`, now)
	return err
}

// Schema is the table and index this backend expects. Run it with your normal
// migration path; the auth package does not migrate application tables.
const Schema = `
create table if not exists auth_sessions (
    id           text primary key,
    csrf_token   text not null,
    data         jsonb not null default '{}'::jsonb,
    last_seen_at timestamptz not null,
    expires_at   timestamptz
);

create index if not exists auth_sessions_expires_at
    on auth_sessions (expires_at);
`
