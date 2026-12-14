#![cfg(feature = "auth")]

//! The auth migrations apply to an empty database and match the core schema.
//!
//! The five migrations are forward-only on purpose. A rollback refuses rather
//! than guess an inverse that would drop a table the application may depend on.

use iron::auth::migrations;
use iron::orm::{Database, Migrator};

const VERSIONS: [&str; 5] = [
    "20261208000001",
    "20261210000001",
    "20261212000001",
    "20261213000001",
    "20261214000001",
];

const TABLES: [&str; 5] = [
    "users",
    "auth_tokens",
    "auth_api_tokens",
    "auth_totp",
    "audit_events",
];

#[tokio::test]
async fn an_empty_database_gets_the_five_auth_tables() {
    let db = Database::memory();
    let applied = db.migrate(&migrations()).await.unwrap();
    assert_eq!(applied, VERSIONS);

    let tables = db.tables().await.unwrap();
    for name in TABLES {
        assert!(
            tables.iter().any(|table| table == name),
            "missing auth table `{name}`"
        );
    }

    for expected in iron_auth_core::SCHEMA {
        let actual = db
            .adapter()
            .schema(expected.name)
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("missing table `{}`", expected.name));
        let actual_columns: Vec<&str> = actual
            .columns
            .iter()
            .map(|column| column.name.as_str())
            .collect();
        let expected_columns: Vec<&str> =
            expected.columns.iter().map(|column| column.name).collect();
        assert_eq!(
            actual_columns, expected_columns,
            "columns differ for `{}`",
            expected.name
        );
    }

    assert!(
        db.migrate(&migrations()).await.unwrap().is_empty(),
        "a second run must apply nothing"
    );
}

#[tokio::test]
async fn a_rollback_refuses_a_forward_only_auth_migration() {
    assert!(
        migrations()
            .iter()
            .all(|migration| migration.revert.is_none()),
        "every auth migration must be forward-only"
    );
    let db = Database::memory();
    let migrator = Migrator::new(migrations().to_vec());
    migrator.run(&db).await.unwrap();

    let error = migrator.rollback(&db, 1).await.unwrap_err();
    assert!(
        error.message().contains("declares no `down`"),
        "unexpected rollback error: {}",
        error.message()
    );
    assert!(
        db.adapter().schema("users").await.unwrap().is_some(),
        "the refused rollback must leave the schema in place"
    );
}
