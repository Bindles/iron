#![cfg(feature = "mysql")]

//! The store contract against a MySQL service.
//!
//! Set `IRON_AUTH_SQLX_MYSQL_URL` to run these tests. Without it they skip.

mod support;

use iron_auth_sqlx::mysql::{MySqlStore, MIGRATOR};
use sqlx::mysql::MySqlPoolOptions;

use support::contract_suite;

static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn fresh() -> Option<(MySqlStore, tokio::sync::MutexGuard<'static, ()>)> {
    let url = std::env::var("IRON_AUTH_SQLX_MYSQL_URL").ok()?;
    let guard = LOCK.lock().await;
    let pool = MySqlPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .expect("connect to IRON_AUTH_SQLX_MYSQL_URL");
    MIGRATOR.run(&pool).await.unwrap();
    for statement in [
        "TRUNCATE TABLE auth_tokens",
        "TRUNCATE TABLE auth_api_tokens",
        "TRUNCATE TABLE auth_totp",
        "TRUNCATE TABLE audit_events",
        "TRUNCATE TABLE users",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    Some((MySqlStore::new(pool), guard))
}

contract_suite!(fresh);
