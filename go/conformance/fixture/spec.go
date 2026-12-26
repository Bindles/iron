// Package fixture implements the Go conformance fixture and host adapter for
// the shared auth and ORM cases.
//
// The fixture follows CONFORMANCE.md section 6 and conformance/fixture/spec.json
// fixture spec v11 for the http, model, clock, mail, trace, audit, flags, tenancy,
// webhooks, media, storage and jobs capabilities. The Go auth port
// is mounted at /auth and the /posts pipeline uses the same model rules.
package fixture

import (
	"bytes"
	"encoding/json"
	"fmt"
	"regexp"
	"time"
)

const (
	// SpecVersion is the fixture spec version reported in the handshake.
	SpecVersion = 11
	// ProtocolVersion is the fixture protocol version.
	ProtocolVersion = 1
	// Seed is the fixed handshake seed.
	Seed = 1
	// HostName is the host name reported in the handshake.
	HostName = "go"
	// HostVersion is the host version reported in the handshake.
	HostVersion = "0.1.0"
	// DefaultClockAt is the clock start restored by reset.
	DefaultClockAt = "2026-01-01T00:00:00Z"
	// AuthMaximumAttempts is the fixture lockout threshold from spec.json auth.
	AuthMaximumAttempts = 2
	// AuthThrottleAttempts is the account login throttle budget from spec.json auth.
	AuthThrottleAttempts = 2
	// AuthTrustProxyHeaders matches spec.json auth trust_proxy_headers.
	AuthTrustProxyHeaders = true
	// AuthConfirmable is the default email-confirmation mode from spec.json auth.
	AuthConfirmable = false
)

// ReferenceDef is a foreign key reference from a column to a table column.
type ReferenceDef struct {
	Table    string `json:"table"`
	Column   string `json:"column"`
	OnDelete string `json:"on_delete"`
}

// ColumnDef is one table column from the fixture spec.
type ColumnDef struct {
	Name          string
	Kind          string
	Nullable      bool
	AutoIncrement bool
	HasDefault    bool
	Default       any
	Reference     *ReferenceDef
}

// TableDef is one fixture table from the fixture spec.
type TableDef struct {
	Name       string
	PrimaryKey []string
	Columns    []ColumnDef
}

// Column returns the named column definition or nil.
func (t *TableDef) Column(name string) *ColumnDef {
	for index := range t.Columns {
		if t.Columns[index].Name == name {
			return &t.Columns[index]
		}
	}
	return nil
}

// AutoIncrementColumn returns the single auto-increment primary key column.
func (t *TableDef) AutoIncrementColumn() *ColumnDef {
	if len(t.PrimaryKey) != 1 {
		return nil
	}
	column := t.Column(t.PrimaryKey[0])
	if column != nil && column.AutoIncrement {
		return column
	}
	return nil
}

// AssociationDef is one model association.
type AssociationDef struct {
	Kind       string
	Table      string
	ForeignKey string
	JoinTable  string
	OtherKey   string
}

// ModelDef is one fixture model.
type ModelDef struct {
	Name         string
	Table        string
	PrimaryKey   string
	Associations map[string]AssociationDef
}

// RuleDef is one validation rule.
type RuleDef struct {
	Field   string
	Rule    string
	Message string
	Pattern string
	Table   string
	Scope   []string
	On      []string
}

var tables = []TableDef{
	{
		Name: "users", PrimaryKey: []string{"id"},
		Columns: []ColumnDef{
			{Name: "id", Kind: "integer", AutoIncrement: true},
			{Name: "email", Kind: "text"},
			{Name: "name", Kind: "text"},
			{Name: "admin", Kind: "boolean", HasDefault: true, Default: false},
			{Name: "encrypted_password", Kind: "text"},
			{Name: "created_at", Kind: "timestamp"},
			{Name: "updated_at", Kind: "timestamp"},
		},
	},
	{
		Name: "posts", PrimaryKey: []string{"id"},
		Columns: []ColumnDef{
			{Name: "id", Kind: "integer", AutoIncrement: true},
			{Name: "user_id", Kind: "integer", Reference: &ReferenceDef{Table: "users", Column: "id", OnDelete: "cascade"}},
			{Name: "title", Kind: "text"},
			{Name: "body", Kind: "text", HasDefault: true, Default: ""},
			{Name: "published", Kind: "boolean", HasDefault: true, Default: false},
			{Name: "created_at", Kind: "timestamp"},
			{Name: "updated_at", Kind: "timestamp"},
		},
	},
	{
		Name: "comments", PrimaryKey: []string{"id"},
		Columns: []ColumnDef{
			{Name: "id", Kind: "integer", AutoIncrement: true},
			{Name: "post_id", Kind: "integer", Reference: &ReferenceDef{Table: "posts", Column: "id", OnDelete: "cascade"}},
			{Name: "user_id", Kind: "integer", Reference: &ReferenceDef{Table: "users", Column: "id", OnDelete: "cascade"}},
			{Name: "body", Kind: "text"},
			{Name: "created_at", Kind: "timestamp"},
			{Name: "updated_at", Kind: "timestamp"},
		},
	},
	{
		Name: "tags", PrimaryKey: []string{"id"},
		Columns: []ColumnDef{
			{Name: "id", Kind: "integer", AutoIncrement: true},
			{Name: "name", Kind: "text"},
			{Name: "created_at", Kind: "timestamp"},
			{Name: "updated_at", Kind: "timestamp"},
		},
	},
	{
		Name: "post_tags", PrimaryKey: []string{"post_id", "tag_id"},
		Columns: []ColumnDef{
			{Name: "post_id", Kind: "integer", Reference: &ReferenceDef{Table: "posts", Column: "id", OnDelete: "cascade"}},
			{Name: "tag_id", Kind: "integer", Reference: &ReferenceDef{Table: "tags", Column: "id", OnDelete: "cascade"}},
		},
	},
	{
		Name: "api_tokens", PrimaryKey: []string{"id"},
		Columns: []ColumnDef{
			{Name: "id", Kind: "integer", AutoIncrement: true},
			{Name: "user_id", Kind: "integer", Reference: &ReferenceDef{Table: "users", Column: "id", OnDelete: "cascade"}},
			{Name: "name", Kind: "text"},
			{Name: "digest", Kind: "text"},
			{Name: "scopes", Kind: "text", HasDefault: true, Default: "[]"},
			{Name: "expires_at", Kind: "timestamp", Nullable: true},
			{Name: "last_used_at", Kind: "timestamp", Nullable: true},
			{Name: "created_at", Kind: "timestamp"},
			{Name: "updated_at", Kind: "timestamp"},
		},
	},
	{
		Name: "jobs", PrimaryKey: []string{"id"},
		Columns: []ColumnDef{
			{Name: "id", Kind: "integer", AutoIncrement: true},
			{Name: "queue", Kind: "text", HasDefault: true, Default: "default"},
			{Name: "kind", Kind: "text"},
			{Name: "payload", Kind: "text", HasDefault: true, Default: "{}"},
			{Name: "status", Kind: "text", HasDefault: true, Default: "queued"},
			{Name: "attempts", Kind: "integer", HasDefault: true, Default: int64(0)},
			{Name: "created_at", Kind: "timestamp"},
			{Name: "updated_at", Kind: "timestamp"},
		},
	},
	{
		Name: "mails", PrimaryKey: []string{"id"},
		Columns: []ColumnDef{
			{Name: "id", Kind: "integer", AutoIncrement: true},
			{Name: "from_address", Kind: "text"},
			{Name: "to_address", Kind: "text"},
			{Name: "subject", Kind: "text"},
			{Name: "body", Kind: "text"},
			{Name: "created_at", Kind: "timestamp"},
		},
	},
}

var models = map[string]ModelDef{
	"User": {
		Name: "User", Table: "users", PrimaryKey: "id",
		Associations: map[string]AssociationDef{
			"posts":      {Kind: "has_many", Table: "posts", ForeignKey: "user_id"},
			"comments":   {Kind: "has_many", Table: "comments", ForeignKey: "user_id"},
			"api_tokens": {Kind: "has_many", Table: "api_tokens", ForeignKey: "user_id"},
		},
	},
	"Post": {
		Name: "Post", Table: "posts", PrimaryKey: "id",
		Associations: map[string]AssociationDef{
			"comments": {Kind: "has_many", Table: "comments", ForeignKey: "post_id"},
			"tags":     {Kind: "has_many_through", Table: "tags", JoinTable: "post_tags", ForeignKey: "post_id", OtherKey: "tag_id"},
			"user":     {Kind: "belongs_to", Table: "users", ForeignKey: "user_id"},
		},
	},
	"Comment": {
		Name: "Comment", Table: "comments", PrimaryKey: "id",
		Associations: map[string]AssociationDef{
			"post": {Kind: "belongs_to", Table: "posts", ForeignKey: "post_id"},
			"user": {Kind: "belongs_to", Table: "users", ForeignKey: "user_id"},
		},
	},
	"Tag": {
		Name: "Tag", Table: "tags", PrimaryKey: "id",
		Associations: map[string]AssociationDef{
			"posts": {Kind: "has_many_through", Table: "posts", JoinTable: "post_tags", ForeignKey: "tag_id", OtherKey: "post_id"},
		},
	},
	"ApiToken": {
		Name: "ApiToken", Table: "api_tokens", PrimaryKey: "id",
		Associations: map[string]AssociationDef{
			"user": {Kind: "belongs_to", Table: "users", ForeignKey: "user_id"},
		},
	},
	"Job":  {Name: "Job", Table: "jobs", PrimaryKey: "id", Associations: map[string]AssociationDef{}},
	"Mail": {Name: "Mail", Table: "mails", PrimaryKey: "id", Associations: map[string]AssociationDef{}},
}

var validations = map[string][]RuleDef{
	"User": {
		{Field: "email", Rule: "required", Message: "can't be blank"},
		{Field: "email", Rule: "format", Pattern: `^[^@\s]+@[^@\s]+$`, Message: "is invalid"},
		{Field: "email", Rule: "unique", Message: "has already been taken"},
		{Field: "name", Rule: "required", Message: "can't be blank"},
		{Field: "encrypted_password", Rule: "required", Message: "can't be blank"},
	},
	"Post": {
		{Field: "title", Rule: "required", Message: "can't be blank"},
		{Field: "user_id", Rule: "required", Message: "can't be blank"},
		{Field: "user_id", Rule: "exists", Table: "users", Message: "must exist"},
		{Field: "body", Rule: "required", On: []string{"create"}, Message: "can't be blank"},
		{Field: "body", Rule: "required", On: []string{"update"}, Message: "must not be blank on update"},
		{Field: "body", Rule: "required", On: []string{"publish"}, Message: "must be present to publish"},
		{Field: "title", Rule: "unique", Scope: []string{"user_id"}, On: []string{"scoped"}, Message: "has already been taken"},
	},
	"Comment": {
		{Field: "body", Rule: "required", Message: "can't be blank"},
		{Field: "post_id", Rule: "required", Message: "can't be blank"},
		{Field: "post_id", Rule: "exists", Table: "posts", Message: "must exist"},
		{Field: "user_id", Rule: "required", Message: "can't be blank"},
		{Field: "user_id", Rule: "exists", Table: "users", Message: "must exist"},
	},
	"Tag": {
		{Field: "name", Rule: "required", Message: "can't be blank"},
		{Field: "name", Rule: "unique", Message: "has already been taken"},
	},
	"ApiToken": {
		{Field: "user_id", Rule: "required", Message: "can't be blank"},
		{Field: "user_id", Rule: "exists", Table: "users", Message: "must exist"},
		{Field: "name", Rule: "required", Message: "can't be blank"},
		{Field: "digest", Rule: "required", Message: "can't be blank"},
		{Field: "digest", Rule: "unique", Message: "has already been taken"},
	},
	"Job": {
		{Field: "kind", Rule: "required", Message: "can't be blank"},
	},
}

const seedPasswordPHC = "$argon2id$v=19$m=19456,t=2,p=1$Y29uZm9ybWFuY2Utc2FsdA$9W1CsDdhPDrExG2qeFXrJDMhX8cMzS+DuxzNqiRo+PY"

const seedRowsJSON = `{
  "users": [
    {"id": 1, "email": "ada@example.com", "name": "Ada Lovelace", "admin": true, "encrypted_password": "$argon2id$v=19$m=19456,t=2,p=1$Y29uZm9ybWFuY2Utc2FsdA$9W1CsDdhPDrExG2qeFXrJDMhX8cMzS+DuxzNqiRo+PY", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"},
    {"id": 2, "email": "grace@example.com", "name": "Grace Hopper", "admin": false, "encrypted_password": "$argon2id$v=19$m=19456,t=2,p=1$Y29uZm9ybWFuY2Utc2FsdA$9W1CsDdhPDrExG2qeFXrJDMhX8cMzS+DuxzNqiRo+PY", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"},
    {"id": 3, "email": "alan@example.com", "name": "Alan Turing", "admin": false, "encrypted_password": "$argon2id$v=19$m=19456,t=2,p=1$Y29uZm9ybWFuY2Utc2FsdA$9W1CsDdhPDrExG2qeFXrJDMhX8cMzS+DuxzNqiRo+PY", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"}
  ],
  "posts": [
    {"id": 10, "user_id": 1, "title": "First post", "body": "The first seeded post.", "published": true, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"},
    {"id": 11, "user_id": 1, "title": "Second post", "body": "Another post by Ada.", "published": true, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"},
    {"id": 12, "user_id": 2, "title": "Draft post", "body": "Not published yet.", "published": false, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"}
  ],
  "comments": [
    {"id": 100, "post_id": 10, "user_id": 2, "body": "Nice first post.", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"},
    {"id": 101, "post_id": 10, "user_id": 3, "body": "Thanks for sharing.", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"}
  ],
  "tags": [
    {"id": 200, "name": "tech", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"},
    {"id": 201, "name": "news", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"}
  ],
  "post_tags": [
    {"post_id": 10, "tag_id": 200},
    {"post_id": 10, "tag_id": 201}
  ],
  "api_tokens": [
    {"id": 300, "user_id": 1, "name": "seed token", "digest": "0278946087fb658223ded2cc86e59215aa6b5b8e95ce1e176a3422f6b6ae592a", "scopes": "[\"read\"]", "expires_at": "2027-01-01T00:00:00Z", "last_used_at": null, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"}
  ]
}`

func tableByName(name string) (*TableDef, error) {
	for index := range tables {
		if tables[index].Name == name {
			return &tables[index], nil
		}
	}
	return nil, fmt.Errorf("unknown table `%s`", name)
}

func modelByName(name string) (ModelDef, error) {
	model, ok := models[name]
	if !ok {
		return ModelDef{}, fmt.Errorf("unknown model `%s`", name)
	}
	return model, nil
}

func tableForModel(model ModelDef) (*TableDef, error) {
	return tableByName(model.Table)
}

func defaultCapabilities() []string {
	return []string{"http", "model", "clock", "mail", "jobs", "trace", "audit", "flags", "tenancy", "webhooks", "media", "storage"}
}

var isoUTCRegexp = regexp.MustCompile(`^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,9})?Z$`)

// ParseUTC parses YYYY-MM-DDTHH:MM:SSZ with an optional fractional part.
func ParseUTC(input string) (int64, bool) {
	if !isoUTCRegexp.MatchString(input) {
		return 0, false
	}
	base := input[:19] + "Z"
	parsed, err := time.Parse("2006-01-02T15:04:05Z", base)
	if err != nil {
		return 0, false
	}
	return parsed.UTC().Unix(), true
}

// FormatUTC formats seconds since the Unix epoch as YYYY-MM-DDTHH:MM:SSZ.
func FormatUTC(seconds int64) string {
	return time.Unix(seconds, 0).UTC().Format("2006-01-02T15:04:05Z")
}

func decodeJSON(data []byte) (any, error) {
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.UseNumber()
	var value any
	if err := decoder.Decode(&value); err != nil {
		return nil, err
	}
	var extra any
	if err := decoder.Decode(&extra); err == nil {
		return nil, fmt.Errorf("trailing content after JSON value")
	}
	return value, nil
}
