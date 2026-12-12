use crate::orm::{Migration, Schema};

/// The first auth migration: `users` and `auth_tokens`.
///
/// The `users` table has Devise's security columns. The shared token table is
/// used by password reset, confirmation, unlock, remember-me, magic links and
/// TOTP recovery codes; it is why the user row does not grow six token columns.
/// Every flow hashes its token, gives it a purpose and an expiry, and deletes
/// the row when it is consumed.
///
/// This migration alone does not create `auth_totp` or `auth_api_tokens`. Use
/// [`migrations`] (or [`Application::install_auth`](crate::Application::install_auth),
/// which adds all three) for a full install.
pub fn migration() -> Migration {
    Migration::new("20261208000001", "create_auth", create_auth)
}

/// Every migration auth needs, in order: the users and token tables, the TOTP
/// secret table, then the API-token table. Recovery codes use the token table.
pub fn migrations() -> [Migration; 3] {
    [
        migration(),
        Migration::new("20261210000001", "create_auth_totp", create_auth_totp),
        Migration::new(
            "20261211000001",
            "create_auth_api_tokens",
            create_auth_api_tokens,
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

fn create_auth_api_tokens(schema: &mut Schema) {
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
