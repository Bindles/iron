#![cfg(feature = "postgres")]

//! The store contract against a PostgreSQL service.
//!
//! Set `IRON_AUTH_SQLX_POSTGRES_URL` to run these tests. Without it they skip,
//! so a local `cargo test -p iron-auth-sqlx --features postgres` is not a
//! failure on a host with no PostgreSQL server.

mod support;

use iron_auth_sqlx::postgres::{PostgresStore, MIGRATOR};
use sqlx::postgres::PgPoolOptions;

use support::contract_suite;

static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn fresh() -> Option<(PostgresStore, tokio::sync::MutexGuard<'static, ()>)> {
    let url = std::env::var("IRON_AUTH_SQLX_POSTGRES_URL").ok()?;
    let guard = LOCK.lock().await;
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .expect("connect to IRON_AUTH_SQLX_POSTGRES_URL");
    MIGRATOR.run(&pool).await.unwrap();
    sqlx::query(
        "TRUNCATE TABLE auth_tokens, auth_api_tokens, auth_totp, audit_events, users \
         RESTART IDENTITY",
    )
    .execute(&pool)
    .await
    .unwrap();
    Some((PostgresStore::new(pool), guard))
}

contract_suite!(fresh);
