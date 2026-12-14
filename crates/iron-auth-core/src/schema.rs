//! The canonical auth schema.
//!
//! The core defines the tables as data. It does not use `iron::orm::Schema` and
//! it does not open a connection. The iron adapter renders this data into
//! `orm::Migration` values. The SQL stores ship the same tables as SQL files
//! and compare them in a test.
//!
//! The columns mirror the current iron auth migration exactly, including its
//! nullable business columns. The service enforces presence and format; a later
//! migration can tighten the SQL columns without changing the trait.

/// A column's storage class, before a backend maps it to a SQL type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnKind {
    /// A 64-bit integer.
    BigInt,
    /// A 32-bit integer.
    Integer,
    /// Variable-length text.
    Text,
    /// A timestamp stored as text by the current schema.
    Timestamp,
}

/// One column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    /// The column name.
    pub name: &'static str,
    /// The storage class.
    pub kind: ColumnKind,
    /// Whether the column accepts NULL.
    pub nullable: bool,
    /// Whether the column is the primary key.
    pub primary_key: bool,
}

/// One index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Index {
    /// The index name.
    pub name: &'static str,
    /// The columns, in order.
    pub columns: &'static [&'static str],
    /// Whether the index is unique.
    pub unique: bool,
}

/// One table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Table {
    /// The table name.
    pub name: &'static str,
    /// The columns.
    pub columns: &'static [Column],
    /// The indexes.
    pub indexes: &'static [Index],
}

impl Table {
    /// Find a column by name.
    pub fn column(&self, name: &str) -> Option<&'static Column> {
        self.columns.iter().find(|column| column.name == name)
    }

    /// Find an index by name.
    pub fn index(&self, name: &str) -> Option<&'static Index> {
        self.indexes.iter().find(|index| index.name == name)
    }
}

const fn column(name: &'static str, kind: ColumnKind, nullable: bool, primary_key: bool) -> Column {
    Column {
        name,
        kind,
        nullable,
        primary_key,
    }
}

/// The `users` columns, in schema order.
///
/// The nullable business columns are the current iron migration's shape. The
/// service validates them on every write; the store does not guess.
pub const USERS_COLUMNS: &[Column] = &[
    column("id", ColumnKind::BigInt, false, true),
    column("email", ColumnKind::Text, true, false),
    column("encrypted_password", ColumnKind::Text, true, false),
    column("confirmed_at", ColumnKind::Timestamp, true, false),
    column("failed_attempts", ColumnKind::Integer, true, false),
    column("locked_at", ColumnKind::Timestamp, true, false),
    column("sign_in_count", ColumnKind::Integer, true, false),
    column("current_sign_in_at", ColumnKind::Timestamp, true, false),
    column("last_sign_in_at", ColumnKind::Timestamp, true, false),
    column("current_sign_in_ip", ColumnKind::Text, true, false),
    column("last_sign_in_ip", ColumnKind::Text, true, false),
    column("session_version", ColumnKind::Integer, true, false),
    column("oauth_provider", ColumnKind::Text, true, false),
    column("oauth_subject", ColumnKind::Text, true, false),
    column("created_at", ColumnKind::Timestamp, false, false),
    column("updated_at", ColumnKind::Timestamp, false, false),
];

/// The `auth_tokens` columns, in schema order.
pub const AUTH_TOKENS_COLUMNS: &[Column] = &[
    column("id", ColumnKind::BigInt, false, true),
    column("user_id", ColumnKind::BigInt, true, false),
    column("purpose", ColumnKind::Text, true, false),
    column("digest", ColumnKind::Text, true, false),
    column("expires_at", ColumnKind::Timestamp, true, false),
    column("created_at", ColumnKind::Timestamp, false, false),
    column("updated_at", ColumnKind::Timestamp, false, false),
];

/// The `auth_api_tokens` columns, in schema order.
pub const AUTH_API_TOKENS_COLUMNS: &[Column] = &[
    column("id", ColumnKind::BigInt, false, true),
    column("user_id", ColumnKind::BigInt, true, false),
    column("name", ColumnKind::Text, true, false),
    column("digest", ColumnKind::Text, true, false),
    column("expires_at", ColumnKind::Timestamp, true, false),
    column("last_used_at", ColumnKind::Timestamp, true, false),
    column("created_at", ColumnKind::Timestamp, false, false),
    column("updated_at", ColumnKind::Timestamp, false, false),
    // Added after the first API-token table, so it is last physically too.
    column("scopes", ColumnKind::Text, true, false),
];

/// The `audit_events` columns, in schema order.
pub const AUDIT_EVENTS_COLUMNS: &[Column] = &[
    column("id", ColumnKind::BigInt, false, true),
    column("user_id", ColumnKind::BigInt, true, false),
    column("action", ColumnKind::Text, false, false),
    column("result", ColumnKind::Text, false, false),
    column("ip", ColumnKind::Text, true, false),
    column("user_agent", ColumnKind::Text, true, false),
    column("metadata", ColumnKind::Text, true, false),
    column("created_at", ColumnKind::Timestamp, false, false),
    column("updated_at", ColumnKind::Timestamp, false, false),
];

/// The `auth_totp` columns, in schema order.
pub const AUTH_TOTP_COLUMNS: &[Column] = &[
    column("id", ColumnKind::BigInt, false, true),
    column("user_id", ColumnKind::BigInt, true, false),
    column("secret", ColumnKind::Text, true, false),
    column("enabled_at", ColumnKind::Timestamp, true, false),
    column("created_at", ColumnKind::Timestamp, false, false),
    column("updated_at", ColumnKind::Timestamp, false, false),
    // Added after the first TOTP table, so it is last physically too.
    column("last_used_step", ColumnKind::BigInt, true, false),
];

const USERS_INDEXES: &[Index] = &[
    Index {
        name: "index_users_on_email",
        columns: &["email"],
        unique: true,
    },
    Index {
        name: "index_users_on_oauth_subject",
        columns: &["oauth_subject"],
        unique: true,
    },
];

const AUTH_TOKENS_INDEXES: &[Index] = &[
    Index {
        name: "index_auth_tokens_on_digest",
        columns: &["digest"],
        unique: true,
    },
    Index {
        name: "index_auth_tokens_on_user_id_and_purpose",
        columns: &["user_id", "purpose"],
        unique: false,
    },
];

const AUTH_API_TOKENS_INDEXES: &[Index] = &[
    Index {
        name: "index_auth_api_tokens_on_digest",
        columns: &["digest"],
        unique: true,
    },
    Index {
        name: "index_auth_api_tokens_on_user_id",
        columns: &["user_id"],
        unique: false,
    },
];

const AUTH_TOTP_INDEXES: &[Index] = &[Index {
    name: "index_auth_totp_on_user_id",
    columns: &["user_id"],
    unique: true,
}];

const AUDIT_EVENTS_INDEXES: &[Index] = &[
    Index {
        name: "index_audit_events_on_user_id_and_created_at",
        columns: &["user_id", "created_at"],
        unique: false,
    },
    Index {
        name: "index_audit_events_on_action_and_created_at",
        columns: &["action", "created_at"],
        unique: false,
    },
    Index {
        name: "index_audit_events_on_created_at",
        columns: &["created_at"],
        unique: false,
    },
];

/// The full auth schema.
pub const SCHEMA: &[Table] = &[
    Table {
        name: "users",
        columns: USERS_COLUMNS,
        indexes: USERS_INDEXES,
    },
    Table {
        name: "auth_tokens",
        columns: AUTH_TOKENS_COLUMNS,
        indexes: AUTH_TOKENS_INDEXES,
    },
    Table {
        name: "auth_api_tokens",
        columns: AUTH_API_TOKENS_COLUMNS,
        indexes: AUTH_API_TOKENS_INDEXES,
    },
    Table {
        name: "auth_totp",
        columns: AUTH_TOTP_COLUMNS,
        indexes: AUTH_TOTP_INDEXES,
    },
    Table {
        name: "audit_events",
        columns: AUDIT_EVENTS_COLUMNS,
        indexes: AUDIT_EVENTS_INDEXES,
    },
];

/// Find a table by name.
pub fn table(name: &str) -> Option<&'static Table> {
    SCHEMA.iter().find(|table| table.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_has_the_five_auth_tables() {
        let names: Vec<&str> = SCHEMA.iter().map(|table| table.name).collect();
        assert_eq!(
            names,
            [
                "users",
                "auth_tokens",
                "auth_api_tokens",
                "auth_totp",
                "audit_events"
            ]
        );
    }

    #[test]
    fn users_keeps_the_devise_security_columns() {
        let users = table("users").unwrap();
        assert_eq!(users.columns.len(), 16);
        assert!(users.column("id").unwrap().primary_key);
        assert!(users.column("oauth_subject").unwrap().nullable);
        assert!(users.column("email").unwrap().nullable);
        assert!(users.index("index_users_on_email").unwrap().unique);
        assert!(users.index("index_users_on_oauth_subject").unwrap().unique);
    }

    #[test]
    fn tokens_have_a_unique_digest_and_a_user_purpose_index() {
        let tokens = table("auth_tokens").unwrap();
        assert_eq!(tokens.columns.len(), 7);
        assert!(tokens.column("digest").is_some());
        assert!(tokens.index("index_auth_tokens_on_digest").unwrap().unique);
        assert_eq!(
            tokens
                .index("index_auth_tokens_on_user_id_and_purpose")
                .unwrap()
                .columns,
            &["user_id", "purpose"]
        );
    }

    #[test]
    fn totp_tracks_the_last_used_step() {
        let totp = table("auth_totp").unwrap();
        let step = totp.column("last_used_step").unwrap();
        assert!(step.nullable, "an account without a used code has no step");
        assert_eq!(step.kind, ColumnKind::BigInt);
        assert!(totp.index("index_auth_totp_on_user_id").unwrap().unique);
    }

    #[test]
    fn audit_events_keep_a_nullable_actor_and_time_indexes() {
        let audit = table("audit_events").unwrap();
        assert_eq!(audit.columns.len(), 9);
        assert!(audit.column("user_id").unwrap().nullable);
        assert!(!audit.column("action").unwrap().nullable);
        assert_eq!(
            audit
                .index("index_audit_events_on_user_id_and_created_at")
                .unwrap()
                .columns,
            &["user_id", "created_at"]
        );
    }
}
