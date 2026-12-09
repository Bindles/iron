use crate::orm::{Migration, Schema};

/// The schema for [`Auth`](super::Auth).
///
/// It creates one `users` table with Devise's security columns and one
/// `auth_tokens` table shared by password reset, confirmation, unlock,
/// remember-me and magic links. The shared table is why the user row does not
/// grow five token columns: every flow hashes its token, gives it a purpose
/// and an expiry, and deletes the row when it is consumed.
///
/// Add this to an application's migrations before calling
/// [`Application::install_auth`](crate::Application::install_auth), or let
/// `install_auth` add it.
pub fn migration() -> Migration {
    Migration::new("20261208000001", "create_auth", create_auth)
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
