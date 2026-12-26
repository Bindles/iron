#![cfg(all(feature = "postgres", feature = "auth"))]

//! AUTH-01 scoped auth migrations against a live PostgreSQL server.
//!
//! This test is ignored by default because it needs a live database. It
//! creates the default `user` scope and the named `admin` scope, checks the
//! prefixed tables and indexes, proves the migration is idempotent, uses both
//! scopes, and rolls the named scope back without touching the default scope:
//!
//! ```text
//! IRON_POSTGRES_URL=postgresql://postgres@127.0.0.1:5432/iron_test \
//!     cargo test -p iron --test auth_scopes_postgres -- --ignored
//! ```
//!
//! Point `IRON_POSTGRES_URL` at a throwaway database: the test drops the
//! tables it uses and refuses to run if the database holds any other table.

use std::sync::Arc;

use iron::auth::{AuthConfig, MemoryMailer};
use iron::http::Request;
use iron::orm::{Database, Migrator};
use iron::Application;

const SCOPE_TABLES: [&str; 9] = [
    "users",
    "auth_tokens",
    "auth_api_tokens",
    "auth_totp",
    "admin_users",
    "admin_auth_tokens",
    "admin_auth_api_tokens",
    "admin_auth_totp",
    "audit_events",
];

async fn cleanup(db: &Database) {
    for table in SCOPE_TABLES.iter().copied().chain(["_iron_migrations"]) {
        let _ = db.adapter().drop_table(table).await;
    }
}

#[tokio::test]
#[ignore = "needs a live PostgreSQL at IRON_POSTGRES_URL"]
async fn scoped_auth_migrations_work_on_postgres() {
    let url = std::env::var("IRON_POSTGRES_URL")
        .expect("IRON_POSTGRES_URL must name a live PostgreSQL database");
    let db = Database::postgres(&url)
        .await
        .expect("connect to PostgreSQL");
    cleanup(&db).await;
    let unrelated = db.adapter().tables().await.unwrap();
    assert!(
        unrelated.is_empty(),
        "IRON_POSTGRES_URL must name a disposable database; found unrelated tables {unrelated:?}"
    );

    let mut app = Application::new("scope-postgres");
    app.set_database(db.clone());
    app.install_auth(AuthConfig::default()).unwrap();
    let mailer = Arc::new(MemoryMailer::new());
    let mut admin = AuthConfig::for_scope("admin").unwrap();
    admin.base_url = "http://example.test".to_string();
    app.install_auth_in("admin", admin, mailer).unwrap();
    app.migrate().await.unwrap();

    let tables = db.adapter().tables().await.unwrap();
    for name in SCOPE_TABLES {
        assert!(
            tables.contains(&name.to_string()),
            "missing table {name}: {tables:?}"
        );
    }

    // The named scope's indexes are prefixed, so they cannot collide with the
    // default scope on PostgreSQL where index names are schema-global.
    let admin_user_indexes = db.adapter().indexes("admin_users").await.unwrap();
    let admin_user_names: Vec<&str> = admin_user_indexes
        .iter()
        .map(|index| index.name.as_str())
        .collect();
    assert!(
        admin_user_names.contains(&"index_admin_users_on_email"),
        "{admin_user_names:?}"
    );
    assert!(
        admin_user_names.contains(&"index_admin_users_on_oauth_subject"),
        "{admin_user_names:?}"
    );
    let token_indexes = db.adapter().indexes("admin_auth_tokens").await.unwrap();
    assert!(token_indexes
        .iter()
        .any(|index| index.name == "index_admin_auth_tokens_on_digest"));
    for table in [
        "admin_users",
        "admin_auth_tokens",
        "admin_auth_api_tokens",
        "admin_auth_totp",
    ] {
        for index in db.adapter().indexes(table).await.unwrap() {
            assert!(
                index.name.starts_with("index_admin_"),
                "unprefixed index {} on {table}",
                index.name
            );
        }
    }
    let user_indexes = db.adapter().indexes("users").await.unwrap();
    assert!(
        user_indexes
            .iter()
            .any(|index| index.name == "index_users_on_email"),
        "the default scope keeps its own index names"
    );

    // The same migration list runs again without changing the schema.
    let report = Migrator::new(app.migrations().to_vec())
        .migrate(&db)
        .await
        .unwrap();
    assert!(report.applied.is_empty(), "{:?}", report.applied);

    // Both scopes store separate accounts in their prefixed tables.
    let email = "same@example.com";
    app.auth()
        .unwrap()
        .register(
            email,
            "correct horse battery staple",
            "correct horse battery staple",
        )
        .await
        .unwrap();
    app.auth_in("admin")
        .unwrap()
        .register(
            email,
            "another correct horse battery staple",
            "another correct horse battery staple",
        )
        .await
        .unwrap();
    let mut user_session = app.auth().unwrap().sessions().load(&Request::get("/"));
    app.auth()
        .unwrap()
        .sign_in(
            email,
            "correct horse battery staple",
            false,
            None,
            &mut user_session,
        )
        .await
        .unwrap();
    assert_eq!(
        app.auth()
            .unwrap()
            .current_user(&user_session)
            .await
            .unwrap()
            .unwrap()
            .email,
        email
    );
    let mut admin_session = app
        .auth_in("admin")
        .unwrap()
        .sessions()
        .load(&Request::get("/admin"));
    app.auth_in("admin")
        .unwrap()
        .sign_in(
            email,
            "another correct horse battery staple",
            false,
            None,
            &mut admin_session,
        )
        .await
        .unwrap();
    assert_eq!(
        app.auth_in("admin")
            .unwrap()
            .current_user(&admin_session)
            .await
            .unwrap()
            .unwrap()
            .email,
        email
    );

    // Rollback drops only the named scope's four tables.
    let undone = Migrator::new(app.migrations().to_vec())
        .rollback(&db, 1)
        .await
        .unwrap();
    assert_eq!(undone.len(), 1);
    let tables = db.adapter().tables().await.unwrap();
    for dropped in [
        "admin_users",
        "admin_auth_tokens",
        "admin_auth_api_tokens",
        "admin_auth_totp",
    ] {
        assert!(!tables.contains(&dropped.to_string()), "{dropped} stayed");
    }
    for kept in [
        "users",
        "auth_tokens",
        "auth_api_tokens",
        "auth_totp",
        "audit_events",
    ] {
        assert!(tables.contains(&kept.to_string()), "{kept} was dropped");
    }

    cleanup(&db).await;
}
