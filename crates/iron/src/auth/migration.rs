use crate::orm::{ColumnType, Migration, Schema};

/// The first auth migration: `users` and `auth_tokens`.
///
/// The `users` table has Devise's security columns. The shared token table is
/// used by password reset, confirmation, unlock, remember-me, magic links and
/// TOTP recovery codes; it is why the user row does not grow six token columns.
/// Every flow hashes its token, gives it a purpose and an expiry, and deletes
/// the row when it is consumed.
///
/// This migration alone does not create `auth_totp`, `auth_api_tokens` or
/// `audit_events`. Use [`migrations`] (or
/// [`Application::install_auth`](crate::Application::install_auth), which adds
/// all five) for a full install.
pub fn migration() -> Migration {
    Migration::new("20261208000001", "create_auth", create_auth)
}

/// One idempotent migration for a named scope's four prefixed tables.
///
/// The default scope (empty prefix) reuses [`migrations`]. A named scope
/// creates `<prefix>users`, `<prefix>auth_tokens`, `<prefix>auth_api_tokens`
/// and `<prefix>auth_totp`, with index names prefixed through their table
/// names. The shared `audit_events` table is ensured in the same migration.
/// The migration is reversible and drops only that scope's four tables.
pub fn scoped_migrations(scope: &str, table_prefix: &str) -> Vec<Migration> {
    if table_prefix.is_empty() {
        return migrations().to_vec();
    }
    let prefix = table_prefix.to_string();
    let run_prefix = prefix.clone();
    let revert_prefix = prefix.clone();
    let mut version = String::from("20261217");
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in table_prefix.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    version.push_str(&format!("{:06}", hash % 1_000_000));
    let migration = Migration::new(
        version,
        format!("create_auth_{scope}"),
        |_schema: &mut Schema| {},
    )
    .with_dynamic_run(move |schema| create_scope_schema(schema, &run_prefix))
    .with_dynamic_revert(move |schema| {
        for base in ["users", "auth_tokens", "auth_api_tokens", "auth_totp"] {
            schema.drop_table(&format!("{revert_prefix}{base}"));
        }
    });
    vec![migration]
}

fn create_scope_schema(schema: &mut Schema, prefix: &str) {
    let users = format!("{prefix}users");
    let tokens = format!("{prefix}auth_tokens");
    let api_tokens = format!("{prefix}auth_api_tokens");
    let totp = format!("{prefix}auth_totp");
    schema.create_table(&users, |table| {
        table.string("email", 254);
        table.string("encrypted_password", 255);
        table.timestamp("confirmed_at");
        table.integer("failed_attempts");
        table.timestamp("locked_at");
        table.integer("sign_in_count");
        table.timestamp("current_sign_in_at");
        table.timestamp("last_sign_in_at");
        table.string("current_sign_in_ip", 64);
        table.string("last_sign_in_ip", 64);
        table.integer("session_version");
        table.string("oauth_provider", 32);
        table.string("oauth_subject", 255);
        table.timestamps();
    });
    schema.add_unique_index(&users, &["email"]);
    schema.add_unique_index(&users, &["oauth_subject"]);

    schema.create_table(&tokens, |table| {
        table.references("user");
        table.string("purpose", 32);
        table.string("digest", 64);
        table.timestamp("expires_at");
        table.timestamps();
    });
    schema.add_unique_index(&tokens, &["digest"]);
    schema.add_index(&tokens, &["user_id", "purpose"]);

    schema.create_table(&totp, |table| {
        table.references("user");
        table.string("secret", 64);
        table.timestamp("enabled_at");
        table.timestamps();
        table.big_integer("last_used_step");
    });
    schema.add_unique_index(&totp, &["user_id"]);

    schema.create_table(&api_tokens, |table| {
        table.references("user");
        table.string("name", 100);
        table.string("digest", 64);
        table.timestamp("expires_at");
        table.timestamp("last_used_at");
        table.timestamps();
        table.text("scopes");
    });
    schema.add_unique_index(&api_tokens, &["digest"]);
    schema.add_index(&api_tokens, &["user_id"]);
    create_auth_audit_events(schema);
}

/// Every migration auth needs, in order: the users and token tables, the TOTP
/// secret table, the API-token table, the audit table, then the TOTP replay
/// column. The API-token migration adds the `scopes` column to an existing
/// table as well as a new one, and the replay migration adds
/// `last_used_step` to an existing table. Recovery codes use the token table.
pub fn migrations() -> [Migration; 5] {
    [
        migration(),
        Migration::new("20261210000001", "create_auth_totp", create_auth_totp),
        // The new version also adds `scopes` to a table created by the older
        // 20261211000001 migration. A changed migration body alone is not
        // enough: an already-recorded version would never run again.
        Migration::new(
            "20261212000001",
            "create_auth_api_tokens",
            create_auth_api_tokens,
        ),
        Migration::new(
            "20261213000001",
            "create_auth_audit_events",
            create_auth_audit_events,
        ),
        Migration::new(
            "20261214000001",
            "add_auth_totp_last_used_step",
            add_auth_totp_last_used_step,
        ),
    ]
}

fn create_auth(schema: &mut Schema) {
    schema.create_table("users", |table| {
        table.string("email", 254);
        table.string("encrypted_password", 255);
        table.timestamp("confirmed_at");
        table.integer("failed_attempts");
        table.timestamp("locked_at");
        table.integer("sign_in_count");
        table.timestamp("current_sign_in_at");
        table.timestamp("last_sign_in_at");
        table.string("current_sign_in_ip", 64);
        table.string("last_sign_in_ip", 64);
        table.integer("session_version");
        table.string("oauth_provider", 32);
        table.string("oauth_subject", 255);
        table.timestamps();
    });
    schema.add_unique_index("users", &["email"]);
    // SQLite, PostgreSQL and MySQL all allow many NULLs in a unique index, so
    // only linked provider identities are constrained.
    schema.add_unique_index("users", &["oauth_subject"]);

    schema.create_table("auth_tokens", |table| {
        table.references("user");
        table.string("purpose", 32);
        table.string("digest", 64);
        table.timestamp("expires_at");
        table.timestamps();
    });
    schema.add_unique_index("auth_tokens", &["digest"]);
    schema.add_index("auth_tokens", &["user_id", "purpose"]);
}

fn create_auth_totp(schema: &mut Schema) {
    schema.create_table("auth_totp", |table| {
        table.references("user");
        table.string("secret", 64);
        table.timestamp("enabled_at");
        table.timestamps();
    });
    schema.add_unique_index("auth_totp", &["user_id"]);
}

/// Add the TOTP replay guard to a table that already exists.
///
/// A valid authenticator code is recorded on its clock step before it is
/// accepted, so the same code cannot be used twice inside its window. A new
/// column, not a changed table body: an already-recorded version would never
/// run again.
fn add_auth_totp_last_used_step(schema: &mut Schema) {
    schema.add_column("auth_totp", "last_used_step", ColumnType::BigInt);
}

fn create_auth_audit_events(schema: &mut Schema) {
    schema.create_table("audit_events", |table| {
        // A deleted account leaves its history behind; the actor becomes NULL.
        table.references("user");
        table.required_string("action");
        table.required_string("result");
        table.string("ip", 64);
        table.string("user_agent", 512);
        table.text("metadata");
        table.timestamps();
    });
    schema.add_index("audit_events", &["user_id", "created_at"]);
    schema.add_index("audit_events", &["action", "created_at"]);
    schema.add_index("audit_events", &["created_at"]);
}

fn create_auth_api_tokens(schema: &mut Schema) {
    schema.create_table("auth_api_tokens", |table| {
        table.references("user");
        table.string("name", 100);
        table.string("digest", 64);
        table.timestamp("expires_at");
        table.timestamp("last_used_at");
        table.timestamps();
        // Creating a table also adds a missing column to an existing table,
        // so an older auth_api_tokens table gains scopes here. Text has no
        // 255-byte ceiling: 32 scopes can exceed a VARCHAR(255).
        table.text("scopes");
    });
    schema.add_unique_index("auth_api_tokens", &["digest"]);
    schema.add_index("auth_api_tokens", &["user_id"]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orm::Database;

    fn old_api_tokens(schema: &mut Schema) {
        schema.create_table("auth_api_tokens", |table| {
            table.references("user");
            table.string("name", 100);
            table.string("digest", 64);
            table.timestamp("expires_at");
            table.timestamp("last_used_at");
            table.timestamps();
        });
        schema.add_unique_index("auth_api_tokens", &["digest"]);
        schema.add_index("auth_api_tokens", &["user_id"]);
    }

    #[tokio::test]
    async fn a_new_version_adds_scopes_to_an_existing_api_token_table() {
        let db = Database::memory();
        db.migrate(&[
            migration(),
            Migration::new("20261210000001", "create_auth_totp", create_auth_totp),
            Migration::new("20261211000001", "create_auth_api_tokens", old_api_tokens),
        ])
        .await
        .unwrap();
        let before = db
            .adapter()
            .schema("auth_api_tokens")
            .await
            .unwrap()
            .unwrap();
        assert!(before.columns.iter().all(|column| column.name != "scopes"));

        db.migrate(&migrations()).await.unwrap();
        let after = db
            .adapter()
            .schema("auth_api_tokens")
            .await
            .unwrap()
            .unwrap();
        assert!(after.columns.iter().any(|column| column.name == "scopes"));
        assert!(after.columns.iter().any(|column| column.name == "digest"));
    }
}
