//! Full fixture implementation for fixture spec v11.
//!
//! The fixture keeps the eight spec tables in an in-memory SQLite database and
//! exposes the `/posts` pipeline, the auth router, the audit, flags, tenancy,
//! media, local disk storage, webhooks and jobs/scheduler adapters, files,
//! table jobs and the test-only routes under `/__conformance`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use iron::audit::MemoryAuditStore;
use iron::auth::{Auth, AuthConfig, Email, Mailer};
use iron::flags::MemoryFlags;
use iron::orm::Database;
use iron::session::SessionStore;
use iron_trace::{Event, Phase, Trace};
use rusqlite::types::Value as SqlValue;
use rusqlite::types::ValueRef;
use rusqlite::{params_from_iter, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

use crate::spec::{spec, AssociationSpec, ColumnSpec, FixtureSpec, ModelSpec, RuleSpec, TableSpec};
use crate::time::{format_utc, parse_utc};
use crate::Handshake;

/// The seed password from `conformance/fixture/spec.json`.
pub const SEED_PASSWORD: &str = "correct horse battery staple";

const TRACE_RING_LIMIT: usize = 50;

type ApiError = (StatusCode, String);
type ApiResult<T> = Result<T, ApiError>;

fn bad(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

fn internal(message: impl Into<String>) -> ApiError {
    (StatusCode::INTERNAL_SERVER_ERROR, message.into())
}

pub(crate) fn parse_json_object(body: &Bytes) -> ApiResult<Map<String, Value>> {
    let value: Value = serde_json::from_slice(body).map_err(|_| bad("invalid JSON"))?;
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(bad("body must be a JSON object")),
    }
}

pub(crate) fn check_allowed_fields(object: &Map<String, Value>, allowed: &[&str]) -> ApiResult<()> {
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(bad(format!("unknown field `{key}`")));
    }
    Ok(())
}

const JSON_CONTENT_TYPE: &str = "application/json; charset=utf-8";

fn json_bytes_response(status: StatusCode, body: Vec<u8>) -> Response {
    (status, [(header::CONTENT_TYPE, JSON_CONTENT_TYPE)], body).into_response()
}

pub(crate) fn json_error(status: StatusCode, message: impl Into<String>) -> Response {
    let value = json!({ "error": message.into() });
    let body =
        serde_json::to_vec(&value).unwrap_or_else(|_| b"{\"error\":\"internal error\"}".to_vec());
    json_bytes_response(status, body)
}

pub(crate) fn json_response(status: StatusCode, value: Value) -> Response {
    let body = serde_json::to_vec(&value).unwrap_or_else(|_| b"null".to_vec());
    json_bytes_response(status, body)
}

fn not_found() -> Response {
    json_error(StatusCode::NOT_FOUND, "not found")
}

async fn router_not_found(_state: State<Arc<AppState>>) -> Response {
    not_found()
}

async fn method_not_allowed(_state: State<Arc<AppState>>) -> Response {
    json_error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed")
}

/// Application state shared by every fixture route.
pub struct AppState {
    pub enabled: bool,
    pub fixture: Arc<Fixture>,
}

/// Fixture state, test clock, files, trace and lazily built auth router.
pub struct Fixture {
    inner: Mutex<FixtureInner>,
    auth_router: tokio::sync::Mutex<Option<(u64, Router)>>,
    pub(crate) flags: Arc<RwLock<MemoryFlags>>,
    pub(crate) tenancy: crate::tenancy::TenancyState,
    pub(crate) media: crate::media::MediaState,
    pub(crate) storage: crate::storage::StorageState,
    pub(crate) webhooks: crate::webhooks::WebhooksState,
    pub(crate) jobs: crate::jobs::JobsState,
    base_url: String,
}

pub(crate) struct FixtureInner {
    conn: Connection,
    pub(crate) clock: i64,
    files: BTreeMap<String, StoredFile>,
    storage_dir: PathBuf,
    trace: VecDeque<Trace>,
    trace_seq: u64,
    pub(crate) audit: MemoryAuditStore,
    users_generation: u64,
    auth_confirmable: bool,
}

struct StoredFile {
    content_type: String,
    path: PathBuf,
}

impl Drop for FixtureInner {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.storage_dir);
    }
}

impl Fixture {
    pub fn new(
        base_url: &str,
        audit: MemoryAuditStore,
        flags: Arc<RwLock<MemoryFlags>>,
    ) -> Result<Self, String> {
        let inner = FixtureInner::new(audit)?;
        let jobs = crate::jobs::JobsState::new()?;
        let fixture = Fixture {
            inner: Mutex::new(inner),
            auth_router: tokio::sync::Mutex::new(None),
            flags,
            tenancy: crate::tenancy::TenancyState::new(),
            media: crate::media::MediaState::new(),
            storage: crate::storage::StorageState::new()?,
            webhooks: crate::webhooks::WebhooksState::new(),
            jobs,
            base_url: base_url.trim_end_matches('/').to_string(),
        };
        fixture.clear_flags();
        Ok(fixture)
    }

    /// Drop the current auth router so the next auth request gets a fresh
    /// database and seeded accounts. The router is rebuilt lazily.
    pub async fn clear_auth(&self) {
        *self.auth_router.lock().await = None;
    }

    /// Set email confirmation for the user and admin auth scopes and force the
    /// next auth request to rebuild the router. Reset restores the spec default.
    fn set_auth_confirmable(&self, enabled: bool) -> bool {
        let mut guard = lock_fixture(self);
        guard.auth_confirmable = enabled;
        guard.users_generation += 1;
        enabled
    }

    /// Clear the host-owned flag store. Resets every flag definition.
    fn clear_flags(&self) {
        let mut guard = self
            .flags
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = MemoryFlags::new();
    }

    /// Reset all fixture state: tables, seed, clock, mail, table jobs, queue
    /// and scheduler files, trace, audit, storage blobs, files, flags, tenancy,
    /// media and webhooks.
    pub fn reset(&self) -> Result<(), String> {
        self.clear_flags();
        self.tenancy.clear();
        self.media.clear();
        self.storage.clear()?;
        self.webhooks.clear();
        self.jobs.clear()?;
        let mut guard = lock_fixture(self);
        reset_inner(&mut guard)
    }

    pub async fn auth_router(self: &Arc<Self>) -> Result<Router, String> {
        let (generation, confirmable) = {
            let inner = lock_fixture(self);
            (inner.users_generation, inner.auth_confirmable)
        };
        let mut guard = self.auth_router.lock().await;
        if let Some((stored_generation, router)) = guard.as_ref() {
            if *stored_generation == generation {
                return Ok(router.clone());
            }
        }

        let users = read_fixture_users(&lock_fixture(self))?;
        let db = Database::sqlite_memory().map_err(|error| error.to_string())?;
        db.migrate(&iron::auth::migrations())
            .await
            .map_err(|error| error.to_string())?;
        let sessions = Arc::new(SessionStore::new("conformance_session", 3600));
        let config = AuthConfig {
            app_name: "conformance-fixture".to_string(),
            base_url: self.base_url.clone(),
            maximum_attempts: spec().auth.maximum_attempts,
            throttle_attempts: spec().auth.throttle_attempts,
            trust_proxy_headers: spec().auth.trust_proxy_headers,
            confirmable,
            ..AuthConfig::default()
        };
        let mailer: Arc<dyn Mailer> = Arc::new(FixtureMailer {
            fixture: Arc::downgrade(self),
        });
        let auth =
            build_auth_with_confirmed_seed(self, &db, &users, sessions, config, mailer.clone())
                .await?;
        // AUTH-01: the admin scope lives in the same database under prefixed
        // tables and mounts at /admin/auth.
        db.migrate(&iron::auth::scoped_migrations("admin", "admin_"))
            .await
            .map_err(|error| error.to_string())?;
        let mut admin_config = AuthConfig::for_scope("admin").map_err(|error| error.to_string())?;
        admin_config.app_name = "conformance-fixture".to_string();
        admin_config.base_url = self.base_url.clone();
        admin_config.maximum_attempts = spec().auth.maximum_attempts;
        admin_config.throttle_attempts = spec().auth.throttle_attempts;
        admin_config.trust_proxy_headers = spec().auth.trust_proxy_headers;
        admin_config.confirmable = confirmable;
        let admin_sessions = Arc::new(SessionStore::new("_iron_auth_admin_session", 3600));
        let admin =
            build_auth_with_confirmed_seed(self, &db, &users, admin_sessions, admin_config, mailer)
                .await?;
        let router = auth.router().merge(admin.router());
        *guard = Some((generation, router.clone()));
        Ok(router)
    }
}

/// Build an auth facade whose seeded accounts are always confirmed, then build
/// the real facade with the configured confirmation mode on the same database.
async fn build_auth_with_confirmed_seed(
    fixture: &Arc<Fixture>,
    db: &Database,
    users: &[FixtureUserSeed],
    sessions: Arc<SessionStore>,
    config: AuthConfig,
    mailer: Arc<dyn Mailer>,
) -> Result<Auth, String> {
    let seed_config = AuthConfig {
        confirmable: false,
        ..config.clone()
    };
    let seeder = Auth::new_with_mailer(db.clone(), sessions.clone(), seed_config, mailer.clone())
        .map_err(|error| error.to_string())?;
    seeder.with_clock(fixture_clock(Arc::downgrade(fixture)));
    for user in users {
        seed_auth_user(&seeder, db, user).await?;
    }
    let auth = Auth::new_with_mailer(db.clone(), sessions, config, mailer)
        .map_err(|error| error.to_string())?;
    auth.with_clock(fixture_clock(Arc::downgrade(fixture)));
    Ok(auth)
}

struct FixtureUserSeed {
    email: String,
    encrypted_password: String,
    created_at: String,
    updated_at: String,
}

fn read_fixture_users(inner: &FixtureInner) -> Result<Vec<FixtureUserSeed>, String> {
    let mut statement = inner
        .conn
        .prepare(
            "SELECT \"email\", \"encrypted_password\", \"created_at\", \"updated_at\" FROM \"users\" ORDER BY \"id\" ASC",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok(FixtureUserSeed {
                email: row.get(0)?,
                encrypted_password: row.get(1)?,
                created_at: row.get(2)?,
                updated_at: row.get(3)?,
            })
        })
        .map_err(|error| error.to_string())?;
    let mut users = Vec::new();
    for row in rows {
        users.push(row.map_err(|error| error.to_string())?);
    }
    Ok(users)
}

async fn seed_auth_user(auth: &Auth, db: &Database, user: &FixtureUserSeed) -> Result<(), String> {
    // Registration creates the row through the normal auth path; then the
    // fixture's stored hash and test-clock timestamps replace the generated
    // values so seed and `given` users sign in with the spec password hash.
    let Ok(public) = auth
        .register(&user.email, SEED_PASSWORD, SEED_PASSWORD)
        .await
    else {
        return Ok(());
    };
    let mut changes = Map::new();
    changes.insert(
        "encrypted_password".to_string(),
        json!(user.encrypted_password),
    );
    changes.insert("confirmed_at".to_string(), json!(user.created_at));
    changes.insert("created_at".to_string(), json!(user.created_at));
    changes.insert("updated_at".to_string(), json!(user.updated_at));
    let table = format!("{}users", auth.config().table_prefix);
    db.adapter()
        .update(&table, public.id, changes)
        .await
        .map_err(|error| format!("could not sync auth user {}: {error}", user.email))?;
    Ok(())
}

struct FixtureMailer {
    fixture: Weak<Fixture>,
}

#[async_trait]
impl Mailer for FixtureMailer {
    async fn deliver(&self, email: Email) -> iron::Result<()> {
        if let Some(fixture) = self.fixture.upgrade() {
            let guard = lock_fixture(&fixture);
            let now = format_utc(guard.clock);
            guard
                .conn
                .execute(
                    "INSERT INTO \"mails\" (\"from_address\", \"to_address\", \"subject\", \"body\", \"created_at\") VALUES (?1, ?2, ?3, ?4, ?5)",
                    rusqlite::params!["noreply@example.com", email.to, email.subject, email.body, now],
                )
                .map_err(|error| iron::Error::internal(format!("mail insert failed: {error}")))?;
        }
        Ok(())
    }
}

fn fixture_clock(fixture: Weak<Fixture>) -> impl Fn() -> i64 + Send + Sync + 'static {
    move || {
        fixture
            .upgrade()
            .map(|fixture| lock_fixture(&fixture).clock)
            .unwrap_or_default()
    }
}

pub(crate) fn lock_fixture(fixture: &Fixture) -> MutexGuard<'_, FixtureInner> {
    fixture
        .inner
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl FixtureInner {
    fn new(audit: MemoryAuditStore) -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|error| error.to_string())?;
        initialize_schema(&conn)?;
        let clock = parse_utc(&spec().default_seed.clock_at)
            .ok_or_else(|| "invalid fixture clock starts_at".to_string())?;
        let storage_dir = create_storage_dir()?;
        let mut inner = FixtureInner {
            conn,
            clock,
            files: BTreeMap::new(),
            storage_dir,
            trace: VecDeque::new(),
            trace_seq: 0,
            audit,
            users_generation: 0,
            auth_confirmable: false,
        };
        reset_inner(&mut inner)?;
        Ok(inner)
    }
}

fn create_storage_dir() -> Result<PathBuf, String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "iron-conformance-storage-{}-{counter}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path)
        .map_err(|error| format!("could not create storage temp dir: {error}"))?;
    Ok(path)
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn sql_type(kind: &str) -> &'static str {
    match kind {
        "integer" | "boolean" => "INTEGER",
        "text" | "timestamp" => "TEXT",
        _ => "TEXT",
    }
}

fn sql_default(value: &Value) -> String {
    match value {
        Value::Null => "NULL".to_string(),
        Value::Bool(flag) => {
            if *flag {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        Value::Number(number) => number.to_string(),
        Value::String(text) => format!("'{}'", text.replace('\'', "''")),
        other => format!("'{}'", other.to_string().replace('\'', "''")),
    }
}

fn initialize_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(|error| error.to_string())?;
    for table in &spec().tables {
        let mut definitions = Vec::new();
        let single_primary = if table.primary_key.len() == 1 {
            Some(table.primary_key[0].as_str())
        } else {
            None
        };
        for column in &table.columns {
            let mut definition =
                format!("{} {}", quote_ident(&column.name), sql_type(&column.kind));
            let inline_primary = single_primary == Some(column.name.as_str());
            if inline_primary && column.auto_increment {
                definition.push_str(" PRIMARY KEY AUTOINCREMENT");
            } else {
                if !column.nullable {
                    definition.push_str(" NOT NULL");
                }
                if inline_primary {
                    definition.push_str(" PRIMARY KEY");
                }
                if let Some(default) = &column.default {
                    definition.push_str(" DEFAULT ");
                    definition.push_str(&sql_default(default));
                }
            }
            if let Some(reference) = &column.references {
                definition.push_str(&format!(
                    " REFERENCES {}({})",
                    quote_ident(&reference.table),
                    quote_ident(&reference.column)
                ));
                if let Some(action) = &reference.on_delete {
                    definition.push_str(&format!(" ON DELETE {}", action.to_ascii_uppercase()));
                }
            }
            definitions.push(definition);
        }
        if table.primary_key.len() > 1 {
            let keys: Vec<String> = table
                .primary_key
                .iter()
                .map(|key| quote_ident(key))
                .collect();
            definitions.push(format!("PRIMARY KEY ({})", keys.join(", ")));
        }
        let sql = format!(
            "CREATE TABLE {} (\n  {}\n)",
            quote_ident(&table.name),
            definitions.join(",\n  ")
        );
        conn.execute_batch(&sql)
            .map_err(|error| format!("create table `{}`: {error}", table.name))?;
    }
    for table in &spec().tables {
        for index in &table.indexes {
            let columns: Vec<String> = index.columns.iter().map(|name| quote_ident(name)).collect();
            let unique = if index.unique { "UNIQUE " } else { "" };
            let sql = format!(
                "CREATE {unique}INDEX {} ON {} ({})",
                quote_ident(&index.name),
                quote_ident(&table.name),
                columns.join(", ")
            );
            conn.execute_batch(&sql)
                .map_err(|error| format!("create index `{}`: {error}", index.name))?;
        }
    }
    Ok(())
}

fn spec_table(name: &str) -> ApiResult<&'static TableSpec> {
    spec()
        .tables
        .iter()
        .find(|table| table.name == name)
        .ok_or_else(|| bad(format!("unknown table `{name}`")))
}

fn spec_model(name: &str) -> ApiResult<&'static ModelSpec> {
    spec()
        .models
        .get(name)
        .ok_or_else(|| bad(format!("unknown model `{name}`")))
}

fn table_for_model(model: &ModelSpec) -> ApiResult<&'static TableSpec> {
    spec_table(&model.table)
}

fn reset_inner(inner: &mut FixtureInner) -> Result<(), String> {
    let starts_at = parse_utc(&spec().default_seed.clock_at)
        .ok_or_else(|| "invalid fixture clock starts_at".to_string())?;
    inner.clock = starts_at;
    inner.auth_confirmable = spec().auth.confirmable;
    let clock_string = format_utc(inner.clock);

    let tx = inner
        .conn
        .transaction()
        .map_err(|error| error.to_string())?;
    for table in spec().tables.iter().rev() {
        tx.execute(&format!("DELETE FROM {}", quote_ident(&table.name)), [])
            .map_err(|error| format!("clear table `{}`: {error}", table.name))?;
    }
    let has_sequence: Option<String> = tx
        .query_row(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'sqlite_sequence'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    if has_sequence.is_some() {
        tx.execute("DELETE FROM sqlite_sequence", [])
            .map_err(|error| format!("reset sqlite_sequence: {error}"))?;
    }

    for table in &spec().tables {
        if let Some(rows) = spec().default_seed.rows.get(&table.name) {
            for row in rows {
                let object = row
                    .as_object()
                    .ok_or_else(|| format!("seed row for `{}` is not an object", table.name))?;
                let (columns, binds) = build_given_row(table, object, &clock_string)
                    .map_err(|(_, message)| message)?;
                insert_binds(&tx, &table.name, &columns, &binds).map_err(|error| error.1)?;
            }
        }
        if table.auto_increment_column().is_some() {
            if let Some(next) = spec().default_seed.next_ids.get(&table.name).copied() {
                set_next_auto_id(&tx, &table.name, next)?;
            }
        }
    }
    tx.commit().map_err(|error| error.to_string())?;

    inner.files.clear();
    let _ = std::fs::remove_dir_all(&inner.storage_dir);
    inner.storage_dir = create_storage_dir()?;
    inner.trace.clear();
    inner.trace_seq = 0;
    inner.audit.clear().map_err(|error| error.to_string())?;
    inner.users_generation += 1;
    Ok(())
}

fn insert_binds(
    conn: &Connection,
    table: &str,
    columns: &[String],
    binds: &[SqlValue],
) -> ApiResult<()> {
    if columns.is_empty() {
        conn.execute(
            &format!("INSERT INTO {} DEFAULT VALUES", quote_ident(table)),
            [],
        )
        .map_err(|error| bad(format!("insert failed: {error}")))?;
        return Ok(());
    }
    let names: Vec<String> = columns.iter().map(|name| quote_ident(name)).collect();
    let placeholders = vec!["?"; columns.len()].join(", ");
    let sql = format!(
        "INSERT INTO {} ({}) VALUES ({placeholders})",
        quote_ident(table),
        names.join(", ")
    );
    conn.execute(&sql, params_from_iter(binds.iter()))
        .map_err(|error| bad(format!("insert failed: {error}")))?;
    Ok(())
}

fn set_next_auto_id(conn: &Connection, table: &str, next: u64) -> Result<(), String> {
    if next <= 1 {
        conn.execute(
            "DELETE FROM sqlite_sequence WHERE name = ?1",
            rusqlite::params![table],
        )
        .map_err(|error| error.to_string())?;
        return Ok(());
    }
    let seq = (next - 1) as i64;
    let changed = conn
        .execute(
            "UPDATE sqlite_sequence SET seq = ?1 WHERE name = ?2",
            rusqlite::params![seq, table],
        )
        .map_err(|error| error.to_string())?;
    if changed == 0 {
        conn.execute(
            "INSERT INTO sqlite_sequence (name, seq) VALUES (?1, ?2)",
            rusqlite::params![table, seq],
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn normalize_column_value(column: &ColumnSpec, value: &Value) -> Result<Value, String> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    match column.kind.as_str() {
        "integer" => value
            .as_i64()
            .map(Value::from)
            .ok_or_else(|| format!("column `{}` expects an integer", column.name)),
        "boolean" => value
            .as_bool()
            .map(Value::Bool)
            .ok_or_else(|| format!("column `{}` expects a boolean", column.name)),
        "text" => value
            .as_str()
            .map(|text| Value::String(text.to_string()))
            .ok_or_else(|| format!("column `{}` expects a string", column.name)),
        "timestamp" => {
            let text = value
                .as_str()
                .ok_or_else(|| format!("column `{}` expects a timestamp string", column.name))?;
            let seconds = parse_utc(text).ok_or_else(|| {
                format!("column `{}` expects an ISO 8601 UTC timestamp", column.name)
            })?;
            Ok(Value::String(format_utc(seconds)))
        }
        other => Err(format!("unsupported column type `{other}`")),
    }
}

fn bind_column_value(column: &ColumnSpec, value: &Value) -> SqlValue {
    match value {
        Value::Null => SqlValue::Null,
        Value::Bool(flag) if column.kind == "boolean" => {
            SqlValue::Integer(if *flag { 1 } else { 0 })
        }
        Value::Number(number) => number
            .as_i64()
            .map(SqlValue::Integer)
            .unwrap_or_else(|| SqlValue::Real(number.as_f64().unwrap_or(0.0))),
        Value::Bool(flag) if column.kind == "integer" => {
            SqlValue::Integer(if *flag { 1 } else { 0 })
        }
        Value::String(text) => SqlValue::Text(text.clone()),
        other => SqlValue::Text(other.to_string()),
    }
}

fn build_given_row(
    table: &TableSpec,
    raw: &Map<String, Value>,
    clock: &str,
) -> Result<(Vec<String>, Vec<SqlValue>), ApiError> {
    for key in raw.keys() {
        if table.column(key).is_none() {
            return Err(bad(format!(
                "unknown column `{key}` for table `{}`",
                table.name
            )));
        }
    }
    let mut columns = Vec::new();
    let mut binds = Vec::new();
    for column in &table.columns {
        if let Some(value) = raw.get(&column.name) {
            let normalized = normalize_column_value(column, value)
                .map_err(|message| bad(format!("table `{}`: {message}", table.name)))?;
            if normalized.is_null() && !column.nullable {
                return Err(bad(format!(
                    "column `{}` on table `{}` cannot be null",
                    column.name, table.name
                )));
            }
            columns.push(column.name.clone());
            binds.push(bind_column_value(column, &normalized));
        } else if column.kind == "timestamp"
            && (column.name == "created_at" || column.name == "updated_at")
        {
            columns.push(column.name.clone());
            binds.push(SqlValue::Text(clock.to_string()));
        } else if let Some(default) = &column.default {
            let normalized = normalize_column_value(column, default)
                .map_err(|message| bad(format!("table `{}`: {message}", table.name)))?;
            columns.push(column.name.clone());
            binds.push(bind_column_value(column, &normalized));
        } else if column.auto_increment {
            // Omit the column and let SQLite pick the next automatic id.
        } else if column.nullable {
            columns.push(column.name.clone());
            binds.push(SqlValue::Null);
        } else {
            return Err(bad(format!(
                "missing required column `{}` for table `{}`",
                column.name, table.name
            )));
        }
    }
    Ok((columns, binds))
}

fn select_columns(table: &TableSpec, qualifier: &str) -> String {
    table
        .columns
        .iter()
        .map(|column| format!("{}.{}", quote_ident(qualifier), quote_ident(&column.name)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn value_ref_to_json(column: &ColumnSpec, value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => match column.kind.as_str() {
            "boolean" => Value::Bool(number != 0),
            "integer" => Value::from(number),
            _ => Value::String(number.to_string()),
        },
        ValueRef::Real(number) => serde_json::Number::from_f64(number)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        ValueRef::Text(bytes) => {
            let text = String::from_utf8_lossy(bytes).into_owned();
            match column.kind.as_str() {
                "boolean" => Value::Bool(text != "0" && !text.is_empty()),
                "integer" => text
                    .parse::<i64>()
                    .map(Value::from)
                    .unwrap_or(Value::String(text)),
                _ => Value::String(text),
            }
        }
        ValueRef::Blob(bytes) => Value::String(String::from_utf8_lossy(bytes).into_owned()),
    }
}

fn table_row_to_json(table: &TableSpec, row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let mut object = Map::new();
    for (index, column) in table.columns.iter().enumerate() {
        let value = row.get_ref(index)?;
        object.insert(column.name.clone(), value_ref_to_json(column, value));
    }
    Ok(Value::Object(object))
}

fn query_table_rows(
    conn: &Connection,
    table: &TableSpec,
    sql: &str,
    binds: &[SqlValue],
) -> ApiResult<Vec<Value>> {
    let mut statement = conn
        .prepare(sql)
        .map_err(|error| internal(error.to_string()))?;
    let mut rows = statement
        .query(params_from_iter(binds.iter()))
        .map_err(|error| internal(error.to_string()))?;
    let mut output = Vec::new();
    while let Some(row) = rows.next().map_err(|error| internal(error.to_string()))? {
        output.push(table_row_to_json(table, row).map_err(|error| internal(error.to_string()))?);
    }
    Ok(output)
}

fn fetch_row_by_id(
    conn: &Connection,
    table: &TableSpec,
    pk: &str,
    id: i64,
) -> ApiResult<Option<Value>> {
    let sql = format!(
        "SELECT {} FROM {} WHERE {}.{} = ?1",
        select_columns(table, &table.name),
        quote_ident(&table.name),
        quote_ident(&table.name),
        quote_ident(pk)
    );
    let mut rows = query_table_rows(conn, table, &sql, &[SqlValue::Integer(id)])?;
    Ok(rows.pop())
}

fn parse_id(value: &Value) -> Result<i64, String> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .ok_or_else(|| "id must be an integer".to_string()),
        Value::String(text) => text
            .trim()
            .parse::<i64>()
            .map_err(|_| "id must be an integer".to_string()),
        _ => Err("id must be an integer".to_string()),
    }
}

fn parse_path_id(id: &str) -> Option<i64> {
    id.trim().parse::<i64>().ok()
}

fn where_clause(table: &TableSpec, value: &Value) -> Result<(String, Vec<SqlValue>), String> {
    let object = value
        .as_object()
        .ok_or_else(|| "where must be an object".to_string())?;
    if object.len() != 1 {
        return Err("where object must have exactly one key".to_string());
    }
    let (key, operand) = object.iter().next().expect("object has one entry");
    match key.as_str() {
        "and" | "or" => {
            let items = operand
                .as_array()
                .ok_or_else(|| format!("where `{key}` must be an array"))?;
            if items.is_empty() {
                return Err(format!("where `{key}` must not be empty"));
            }
            let mut clauses = Vec::new();
            let mut binds = Vec::new();
            for item in items {
                let (clause, item_binds) = where_clause(table, item)?;
                clauses.push(format!("({clause})"));
                binds.extend(item_binds);
            }
            let separator = if key == "and" { " AND " } else { " OR " };
            Ok((format!("({})", clauses.join(separator)), binds))
        }
        "not" => {
            let (clause, binds) = where_clause(table, operand)?;
            Ok((format!("(NOT {clause})"), binds))
        }
        field => {
            let column = table
                .column(field)
                .ok_or_else(|| format!("unknown column `{field}`"))?;
            let qualified = format!("{}.{}", quote_ident(&table.name), quote_ident(field));
            match operand {
                Value::Null => Ok((format!("{qualified} IS NULL"), Vec::new())),
                Value::Bool(flag) if column.kind == "boolean" => Ok((
                    format!("{qualified} = ?"),
                    vec![SqlValue::Integer(if *flag { 1 } else { 0 })],
                )),
                Value::Number(number) if column.kind == "integer" => match number.as_i64() {
                    Some(integer) => {
                        Ok((format!("{qualified} = ?"), vec![SqlValue::Integer(integer)]))
                    }
                    None => Ok(("0 = 1".to_string(), Vec::new())),
                },
                Value::String(text) if column.kind == "text" || column.kind == "timestamp" => Ok((
                    format!("{qualified} = ?"),
                    vec![SqlValue::Text(text.clone())],
                )),
                Value::Object(_) | Value::Array(_) => {
                    Err(format!("where value for `{field}` must be a scalar"))
                }
                // Type-exact equality: a value of the wrong JSON type matches no rows.
                _ => Ok(("0 = 1".to_string(), Vec::new())),
            }
        }
    }
}

fn parse_order_fields(table: &TableSpec, value: &Value) -> Result<Vec<(String, bool)>, String> {
    let names = match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => {
            if items.is_empty() {
                return Err("order must not be empty".to_string());
            }
            let mut names = Vec::new();
            for item in items {
                names.push(
                    item.as_str()
                        .ok_or_else(|| "order entries must be strings".to_string())?
                        .to_string(),
                );
            }
            names
        }
        _ => return Err("order must be a field name or a non-empty array".to_string()),
    };
    let mut fields = Vec::new();
    for name in names {
        let (descending, column_name) = if let Some(rest) = name.strip_prefix('-') {
            (true, rest)
        } else {
            (false, name.as_str())
        };
        if column_name.is_empty() || table.column(column_name).is_none() {
            return Err(format!("unknown order column `{name}`"));
        }
        fields.push((column_name.to_string(), descending));
    }
    Ok(fields)
}

fn order_clause(table: &TableSpec, order: Option<&Value>) -> Result<String, String> {
    let mut fields = match order {
        Some(value) => parse_order_fields(table, value)?,
        None => Vec::new(),
    };
    // Primary key ascending is the final tie-breaker.
    for key in &table.primary_key {
        fields.push((key.clone(), false));
    }
    let parts: Vec<String> = fields
        .iter()
        .map(|(name, descending)| {
            format!(
                "{}.{} {}",
                quote_ident(&table.name),
                quote_ident(name),
                if *descending { "DESC" } else { "ASC" }
            )
        })
        .collect();
    Ok(format!(" ORDER BY {}", parts.join(", ")))
}

fn is_blank(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.trim().is_empty(),
        _ => false,
    }
}

fn format_matches(pattern: &str, value: &str) -> bool {
    if pattern == "^[^@\\s]+@[^@\\s]+$" {
        let mut parts = value.split('@');
        let left = parts.next().unwrap_or_default();
        let right = parts.next().unwrap_or_default();
        return parts.next().is_none()
            && !left.is_empty()
            && !right.is_empty()
            && !left
                .chars()
                .any(|character| character.is_whitespace() || character == '@')
            && !right
                .chars()
                .any(|character| character.is_whitespace() || character == '@');
    }
    false
}

fn push_error(errors: &mut Map<String, Value>, field: &str, message: &str) {
    let entry = errors
        .entry(field.to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Value::Array(messages) = entry {
        messages.push(Value::String(message.to_string()));
    }
}

fn validate_model(
    conn: &Connection,
    model_name: &str,
    table: &TableSpec,
    row: &Map<String, Value>,
    exclude_id: Option<i64>,
    context: &str,
) -> ApiResult<Map<String, Value>> {
    let mut errors = Map::new();
    let rules: &[RuleSpec] = spec()
        .validations
        .get(model_name)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for rule in rules {
        if !rule.on.is_empty() && !rule.on.iter().any(|name| name == context) {
            continue;
        }
        let value = row.get(&rule.field);
        match rule.rule.as_str() {
            "required" => {
                if is_blank(value) {
                    push_error(&mut errors, &rule.field, &rule.message);
                }
            }
            "format" => {
                if let Some(found) = value {
                    if !found.is_null() {
                        let matches = match (rule.pattern.as_deref(), found.as_str()) {
                            (Some(pattern), Some(text)) => format_matches(pattern, text),
                            _ => false,
                        };
                        if !matches {
                            push_error(&mut errors, &rule.field, &rule.message);
                        }
                    }
                }
            }
            "unique" => {
                let column = table.column(&rule.field).ok_or_else(|| {
                    internal(format!("validation field `{}` missing", rule.field))
                })?;
                // Null values are not compared, matching iron::orm uniqueness.
                if value.is_none_or(Value::is_null) {
                    continue;
                }
                let mut sql = format!(
                    "SELECT COUNT(*) FROM {} WHERE {}.{} = ?",
                    quote_ident(&table.name),
                    quote_ident(&table.name),
                    quote_ident(&rule.field)
                );
                let mut binds: Vec<SqlValue> = Vec::new();
                if let Some(found) = value {
                    binds.push(bind_column_value(column, found));
                }
                for scope in &rule.scope {
                    let scope_column = table.column(scope).ok_or_else(|| {
                        internal(format!("validation scope field `{scope}` missing"))
                    })?;
                    match row.get(scope) {
                        None | Some(Value::Null) => {
                            sql.push_str(&format!(
                                " AND {}.{} IS NULL",
                                quote_ident(&table.name),
                                quote_ident(scope)
                            ));
                        }
                        Some(found) => {
                            sql.push_str(&format!(
                                " AND {}.{} = ?",
                                quote_ident(&table.name),
                                quote_ident(scope)
                            ));
                            binds.push(bind_column_value(scope_column, found));
                        }
                    }
                }
                if let Some(exclude) = exclude_id {
                    if table.primary_key.len() == 1 {
                        sql.push_str(&format!(
                            " AND {}.{} <> ?",
                            quote_ident(&table.name),
                            quote_ident(&table.primary_key[0])
                        ));
                        binds.push(SqlValue::Integer(exclude));
                    }
                }
                let count: i64 = conn
                    .query_row(&sql, params_from_iter(binds.iter()), |result| result.get(0))
                    .map_err(|error| internal(error.to_string()))?;
                if count > 0 {
                    push_error(&mut errors, &rule.field, &rule.message);
                }
            }
            "exists" => {
                if value.is_some_and(|found| !is_blank(Some(found))) {
                    let exists = match value.and_then(|found| parse_id(found).ok()) {
                        Some(id) => {
                            let target = rule
                                .table
                                .as_deref()
                                .ok_or_else(|| internal("exists rule has no table"))?;
                            let count: i64 = conn
                                .query_row(
                                    &format!(
                                        "SELECT COUNT(*) FROM {} WHERE \"id\" = ?1",
                                        quote_ident(target)
                                    ),
                                    rusqlite::params![id],
                                    |result| result.get(0),
                                )
                                .map_err(|error| internal(error.to_string()))?;
                            count > 0
                        }
                        None => false,
                    };
                    if !exists {
                        push_error(&mut errors, &rule.field, &rule.message);
                    }
                }
            }
            other => {
                return Err(internal(format!("unknown validation rule `{other}`")));
            }
        }
    }
    Ok(errors)
}

fn errors_value(errors: &Map<String, Value>) -> Value {
    Value::Object(errors.clone())
}

fn build_model_values(
    clock: &str,
    model_name: &str,
    table: &TableSpec,
    attributes: &Map<String, Value>,
) -> ApiResult<Map<String, Value>> {
    for key in attributes.keys() {
        if table.column(key).is_none() {
            return Err(bad(format!(
                "unknown column `{key}` for model `{model_name}`"
            )));
        }
    }

    let mut values = Map::new();
    for column in &table.columns {
        if column.kind == "timestamp"
            && (column.name == "created_at" || column.name == "updated_at")
        {
            values.insert(column.name.clone(), Value::String(clock.to_string()));
        } else if let Some(raw) = attributes.get(&column.name) {
            let normalized = normalize_column_value(column, raw)
                .map_err(|message| bad(format!("model `{model_name}`: {message}")))?;
            values.insert(column.name.clone(), normalized);
        } else if column.auto_increment {
            // Let SQLite assign the id when the attribute is omitted.
        } else if let Some(default) = &column.default {
            let normalized = normalize_column_value(column, default)
                .map_err(|message| bad(format!("model `{model_name}`: {message}")))?;
            values.insert(column.name.clone(), normalized);
        } else {
            // Nullable columns default to null; missing non-null columns are
            // caught by validation or by the NOT NULL constraint.
            values.insert(column.name.clone(), Value::Null);
        }
    }
    Ok(values)
}

fn model_save(
    conn: &Connection,
    clock: &str,
    model_name: &str,
    attributes: &Map<String, Value>,
    context: &str,
) -> ApiResult<Value> {
    let model = spec_model(model_name)?;
    let table = table_for_model(model)?;
    let values = build_model_values(clock, model_name, table, attributes)?;

    let mut errors = validate_model(conn, model_name, table, &values, None, context)?;
    if let Some(id_value) = attributes.get(&model.primary_key) {
        let id = parse_id(id_value)
            .map_err(|message| bad(format!("model `{model_name}`: {message}")))?;
        if fetch_row_by_id(conn, table, &model.primary_key, id)?.is_some() {
            push_error(&mut errors, &model.primary_key, "has already been taken");
        }
    }
    if !errors.is_empty() {
        return Ok(json!({ "row": null, "errors": errors_value(&errors) }));
    }

    let columns: Vec<String> = table
        .columns
        .iter()
        .filter(|column| values.contains_key(&column.name))
        .map(|column| column.name.clone())
        .collect();
    let binds: Vec<SqlValue> = table
        .columns
        .iter()
        .filter(|column| values.contains_key(&column.name))
        .map(|column| {
            let value = &values[&column.name];
            bind_column_value(column, value)
        })
        .collect();
    insert_binds(conn, &table.name, &columns, &binds)?;

    let inserted_id = if let Some(id_value) = values.get(&model.primary_key) {
        parse_id(id_value).map_err(bad)?
    } else {
        conn.last_insert_rowid()
    };
    let row = fetch_row_by_id(conn, table, &model.primary_key, inserted_id)?
        .ok_or_else(|| internal("saved row was not found"))?;
    Ok(json!({ "row": row, "errors": {} }))
}

fn model_update(
    conn: &Connection,
    clock: &str,
    model_name: &str,
    id: i64,
    attributes: &Map<String, Value>,
    context: &str,
) -> ApiResult<Value> {
    let model = spec_model(model_name)?;
    let table = table_for_model(model)?;
    for key in attributes.keys() {
        if table.column(key).is_none() {
            return Err(bad(format!(
                "unknown column `{key}` for model `{model_name}`"
            )));
        }
    }

    let existing = match fetch_row_by_id(conn, table, &model.primary_key, id)? {
        Some(row) => row,
        None => {
            return Ok(json!({
                "row": null,
                "errors": { "id": ["not found"] }
            }));
        }
    };
    let mut values = existing
        .as_object()
        .cloned()
        .ok_or_else(|| internal("stored row is not an object"))?;
    let mut errors = Map::new();

    if let Some(id_value) = attributes.get(&model.primary_key) {
        let requested = parse_id(id_value)
            .map_err(|message| bad(format!("model `{model_name}`: {message}")))?;
        if requested != id {
            push_error(&mut errors, &model.primary_key, "cannot be changed");
        }
    }
    for column in &table.columns {
        if column.name == model.primary_key {
            continue;
        }
        if column.kind == "timestamp" && column.name == "updated_at" {
            values.insert(column.name.clone(), Value::String(clock.to_string()));
            continue;
        }
        if column.kind == "timestamp" && column.name == "created_at" {
            continue;
        }
        if let Some(raw) = attributes.get(&column.name) {
            let normalized = normalize_column_value(column, raw)
                .map_err(|message| bad(format!("model `{model_name}`: {message}")))?;
            values.insert(column.name.clone(), normalized);
        }
    }

    let validation_errors = validate_model(conn, model_name, table, &values, Some(id), context)?;
    for (field, messages) in validation_errors {
        errors.insert(field, messages);
    }
    if !errors.is_empty() {
        return Ok(json!({ "row": null, "errors": errors_value(&errors) }));
    }

    let mut assignments = Vec::new();
    let mut binds = Vec::new();
    for column in &table.columns {
        if column.name == model.primary_key {
            continue;
        }
        assignments.push(format!("{} = ?", quote_ident(&column.name)));
        binds.push(bind_column_value(column, &values[&column.name]));
    }
    binds.push(SqlValue::Integer(id));
    let sql = format!(
        "UPDATE {} SET {} WHERE {} = ?",
        quote_ident(&table.name),
        assignments.join(", "),
        quote_ident(&model.primary_key)
    );
    conn.execute(&sql, params_from_iter(binds.iter()))
        .map_err(|error| bad(format!("update failed: {error}")))?;
    let row = fetch_row_by_id(conn, table, &model.primary_key, id)?
        .ok_or_else(|| internal("updated row was not found"))?;
    Ok(json!({ "row": row, "errors": {} }))
}

/// Pending transaction hooks: queued while the transaction is open, fired only
/// after COMMIT or ROLLBACK.
struct PendingHooks {
    queued: Vec<&'static str>,
    fired: Vec<String>,
}

impl PendingHooks {
    fn new(hook: &'static str) -> PendingHooks {
        PendingHooks {
            queued: vec![hook],
            fired: Vec::new(),
        }
    }

    fn fire(&mut self) {
        self.fired.extend(self.queued.drain(..).map(str::to_string));
    }
}

fn model_transaction(
    conn: &Connection,
    clock: &str,
    model_name: &str,
    outcome: &str,
    attributes: &Map<String, Value>,
) -> ApiResult<Value> {
    let model = spec_model(model_name)?;
    let table = table_for_model(model)?;
    let values = build_model_values(clock, model_name, table, attributes)?;
    let mut errors = validate_model(conn, model_name, table, &values, None, "")?;
    if let Some(id_value) = attributes.get(&model.primary_key) {
        let id = parse_id(id_value)
            .map_err(|message| bad(format!("model `{model_name}`: {message}")))?;
        if fetch_row_by_id(conn, table, &model.primary_key, id)?.is_some() {
            push_error(&mut errors, &model.primary_key, "has already been taken");
        }
    }
    if !errors.is_empty() {
        return Ok(json!({
            "outcome": "rollback",
            "committed": false,
            "row": null,
            "errors": errors_value(&errors),
            "callbacks_before_outcome": [],
            "callbacks": []
        }));
    }

    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(|error| internal(format!("begin transaction failed: {error}")))?;
    let inserted = (|| -> ApiResult<(i64, Value)> {
        let columns: Vec<String> = table
            .columns
            .iter()
            .filter(|column| values.contains_key(&column.name))
            .map(|column| column.name.clone())
            .collect();
        let binds: Vec<SqlValue> = table
            .columns
            .iter()
            .filter(|column| values.contains_key(&column.name))
            .map(|column| bind_column_value(column, &values[&column.name]))
            .collect();
        insert_binds(conn, &table.name, &columns, &binds)?;
        let inserted_id = if let Some(id_value) = values.get(&model.primary_key) {
            parse_id(id_value).map_err(bad)?
        } else {
            conn.last_insert_rowid()
        };
        let row = fetch_row_by_id(conn, table, &model.primary_key, inserted_id)?
            .ok_or_else(|| internal("saved row was not found"))?;
        Ok((inserted_id, row))
    })();
    let (_inserted_id, row) = match inserted {
        Ok(value) => value,
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(error);
        }
    };

    let hook = if outcome == "commit" {
        "after_commit"
    } else {
        "after_rollback"
    };
    let mut hooks = PendingHooks::new(hook);
    let callbacks_before_outcome = hooks.fired.clone();
    if outcome == "commit" {
        if let Err(error) = conn.execute_batch("COMMIT") {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(internal(format!("commit failed: {error}")));
        }
    } else if let Err(error) = conn.execute_batch("ROLLBACK") {
        return Err(internal(format!("rollback failed: {error}")));
    }
    hooks.fire();
    let committed = outcome == "commit";
    Ok(json!({
        "outcome": outcome,
        "committed": committed,
        "row": if committed { Some(row) } else { None },
        "errors": {},
        "callbacks_before_outcome": callbacks_before_outcome,
        "callbacks": hooks.fired,
    }))
}

fn model_destroy(conn: &Connection, model_name: &str, id: i64) -> ApiResult<Value> {
    let model = spec_model(model_name)?;
    let table = table_for_model(model)?;
    let count = conn
        .execute(
            &format!(
                "DELETE FROM {} WHERE {} = ?1",
                quote_ident(&table.name),
                quote_ident(&model.primary_key)
            ),
            rusqlite::params![id],
        )
        .map_err(|error| bad(format!("delete failed: {error}")))?;
    Ok(json!({ "count": count }))
}

fn model_all(
    conn: &Connection,
    model_name: &str,
    where_value: Option<&Value>,
    order: Option<&Value>,
    limit: Option<u64>,
    offset: Option<u64>,
) -> ApiResult<Value> {
    let model = spec_model(model_name)?;
    let table = table_for_model(model)?;
    let (mut sql, mut binds) = (
        format!(
            "SELECT {} FROM {}",
            select_columns(table, &table.name),
            quote_ident(&table.name)
        ),
        Vec::<SqlValue>::new(),
    );
    if let Some(where_value) = where_value {
        let (clause, where_binds) = where_clause(table, where_value).map_err(bad)?;
        sql.push_str(" WHERE ");
        sql.push_str(&clause);
        binds.extend(where_binds);
    }
    sql.push_str(&order_clause(table, order).map_err(bad)?);
    if let Some(limit) = limit {
        sql.push_str(" LIMIT ? OFFSET ?");
        binds.push(SqlValue::Integer(limit as i64));
        binds.push(SqlValue::Integer(offset.unwrap_or(0) as i64));
    } else if let Some(offset) = offset {
        if offset > 0 {
            sql.push_str(" LIMIT -1 OFFSET ?");
            binds.push(SqlValue::Integer(offset as i64));
        }
    }
    let rows = query_table_rows(conn, table, &sql, &binds)?;
    Ok(json!({ "rows": rows }))
}

fn model_count(
    conn: &Connection,
    model_name: &str,
    where_value: Option<&Value>,
) -> ApiResult<Value> {
    let model = spec_model(model_name)?;
    let table = table_for_model(model)?;
    let mut sql = format!("SELECT COUNT(*) FROM {}", quote_ident(&table.name));
    let mut binds = Vec::new();
    if let Some(where_value) = where_value {
        let (clause, where_binds) = where_clause(table, where_value).map_err(bad)?;
        sql.push_str(" WHERE ");
        sql.push_str(&clause);
        binds.extend(where_binds);
    }
    let count: i64 = conn
        .query_row(&sql, params_from_iter(binds.iter()), |row| row.get(0))
        .map_err(|error| internal(error.to_string()))?;
    Ok(json!({ "count": count }))
}

fn model_association(
    conn: &Connection,
    model_name: &str,
    id: i64,
    name: &str,
    where_value: Option<&Value>,
    order: Option<&Value>,
) -> ApiResult<Value> {
    let model = spec_model(model_name)?;
    let source_table = table_for_model(model)?;
    let association: &AssociationSpec = model.associations.get(name).ok_or_else(|| {
        bad(format!(
            "unknown association `{name}` for model `{model_name}`"
        ))
    })?;
    let target_table = spec_table(&association.table)?;

    // Validate the order field before the source-row lookup can return early.
    let order_sql = order_clause(target_table, order).map_err(bad)?;
    let source = fetch_row_by_id(conn, source_table, &model.primary_key, id)?;
    let Some(source) = source else {
        return Ok(json!({ "rows": [] }));
    };

    let mut binds: Vec<SqlValue> = Vec::new();
    let mut sql: String;
    match association.kind.as_str() {
        "belongs_to" => {
            let foreign_value = source
                .get(&association.foreign_key)
                .cloned()
                .unwrap_or(Value::Null);
            if foreign_value.is_null() {
                return Ok(json!({ "rows": [] }));
            }
            let foreign_id = parse_id(&foreign_value)
                .map_err(|message| bad(format!("association foreign key: {message}")))?;
            sql = format!(
                "SELECT {} FROM {} WHERE {}.{} = ?",
                select_columns(target_table, &target_table.name),
                quote_ident(&target_table.name),
                quote_ident(&target_table.name),
                quote_ident(&model.primary_key)
            );
            binds.push(SqlValue::Integer(foreign_id));
        }
        "has_many" => {
            sql = format!(
                "SELECT {} FROM {} WHERE {}.{} = ?",
                select_columns(target_table, &target_table.name),
                quote_ident(&target_table.name),
                quote_ident(&target_table.name),
                quote_ident(&association.foreign_key)
            );
            binds.push(SqlValue::Integer(id));
        }
        "has_many_through" => {
            let join_table = association
                .join_table
                .as_deref()
                .ok_or_else(|| internal("has_many_through association has no join_table"))?;
            let other_key = association
                .other_key
                .as_deref()
                .ok_or_else(|| internal("has_many_through association has no other_key"))?;
            sql = format!(
                "SELECT DISTINCT {} FROM {} INNER JOIN {} ON {}.{} = {}.{} WHERE {}.{} = ?",
                select_columns(target_table, &target_table.name),
                quote_ident(&target_table.name),
                quote_ident(join_table),
                quote_ident(join_table),
                quote_ident(other_key),
                quote_ident(&target_table.name),
                quote_ident(&model.primary_key),
                quote_ident(join_table),
                quote_ident(&association.foreign_key)
            );
            binds.push(SqlValue::Integer(id));
        }
        other => return Err(internal(format!("unknown association kind `{other}`"))),
    }
    if let Some(where_value) = where_value {
        let (clause, where_binds) = where_clause(target_table, where_value).map_err(bad)?;
        sql.push_str(" AND ");
        sql.push_str(&clause);
        binds.extend(where_binds);
    }
    sql.push_str(&order_sql);
    let rows = query_table_rows(conn, target_table, &sql, &binds)?;
    Ok(json!({ "rows": rows }))
}

fn validate_model_request_where(table: &TableSpec, value: &Value) -> ApiResult<()> {
    where_clause(table, value).map(|_| ()).map_err(bad)
}

fn optional_context(object: &Map<String, Value>) -> ApiResult<String> {
    match object.get("context") {
        None => Ok(String::new()),
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.trim().to_string()),
        Some(_) => Err(bad("context must be a non-empty string")),
    }
}

fn handle_model(inner: &mut FixtureInner, request: &Value) -> ApiResult<Value> {
    let object = request
        .as_object()
        .ok_or_else(|| bad("model request must be a JSON object"))?;
    if let Some(kind) = object.get("kind") {
        if kind.as_str() != Some("model") {
            return Err(bad("request kind must be `model`"));
        }
    }
    let op = object
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("missing model op"))?;

    if op == "sql" {
        let statement = object
            .get("statement")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("sql op requires a statement string"))?;
        let binds_value = object.get("binds");
        let mut binds: Vec<SqlValue> = Vec::new();
        if let Some(value) = binds_value {
            let array = value
                .as_array()
                .ok_or_else(|| bad("sql binds must be an array"))?;
            for bind in array {
                binds.push(json_to_sql_bind(bind).map_err(bad)?);
            }
        }
        let mut statement = inner
            .conn
            .prepare(statement)
            .map_err(|error| bad(format!("sql prepare failed: {error}")))?;
        if statement.column_count() == 0 {
            statement
                .execute(params_from_iter(binds.iter()))
                .map_err(|error| bad(format!("sql execute failed: {error}")))?;
            return Ok(json!({ "rows": [] }));
        }
        let column_names: Vec<String> = statement.column_names().map(str::to_string).collect();
        let mut rows = statement
            .query(params_from_iter(binds.iter()))
            .map_err(|error| bad(format!("sql query failed: {error}")))?;
        let mut output = Vec::new();
        while let Some(row) = rows
            .next()
            .map_err(|error| bad(format!("sql row failed: {error}")))?
        {
            let mut object = Map::new();
            for (index, name) in column_names.iter().enumerate() {
                let value: rusqlite::types::Value = row
                    .get(index)
                    .map_err(|error| bad(format!("sql column failed: {error}")))?;
                object.insert(name.clone(), sql_value_to_json(value));
            }
            output.push(Value::Object(object));
        }
        return Ok(json!({ "rows": output }));
    }

    let model_name = object
        .get("model")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("missing model"))?;
    let model = spec_model(model_name)?;
    let table = table_for_model(model)?;
    let clock = format_utc(inner.clock);

    match op {
        "find" => {
            let id =
                parse_id(object.get("id").ok_or_else(|| bad("find requires id"))?).map_err(bad)?;
            let row = fetch_row_by_id(&inner.conn, table, &model.primary_key, id)?;
            Ok(json!({ "row": row }))
        }
        "all" => {
            if let Some(where_value) = object.get("where") {
                validate_model_request_where(table, where_value)?;
            }
            let where_value = object.get("where");
            let limit = optional_nonnegative_u64(object, "limit")?;
            let offset = optional_nonnegative_u64(object, "offset")?;
            model_all(
                &inner.conn,
                model_name,
                where_value,
                object.get("order"),
                limit,
                offset,
            )
        }
        "count" => {
            if let Some(where_value) = object.get("where") {
                validate_model_request_where(table, where_value)?;
            }
            model_count(&inner.conn, model_name, object.get("where"))
        }
        "association" => {
            let id = parse_id(
                object
                    .get("id")
                    .ok_or_else(|| bad("association requires id"))?,
            )
            .map_err(bad)?;
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("association requires name"))?;
            if let Some(where_value) = object.get("where") {
                let association = model
                    .associations
                    .get(name)
                    .ok_or_else(|| bad(format!("unknown association `{name}`")))?;
                let target = spec_table(&association.table)?;
                validate_model_request_where(target, where_value)?;
            }
            model_association(
                &inner.conn,
                model_name,
                id,
                name,
                object.get("where"),
                object.get("order"),
            )
        }
        "save" => {
            let attributes = object
                .get("attributes")
                .and_then(Value::as_object)
                .ok_or_else(|| bad("save requires an attributes object"))?;
            let context = optional_context(object)?;
            let outcome = model_save(&inner.conn, &clock, model_name, attributes, &context)?;
            if model_name == "User" && outcome.get("row").is_some_and(Value::is_object) {
                inner.users_generation += 1;
            }
            Ok(outcome)
        }
        "update" => {
            let id = parse_id(object.get("id").ok_or_else(|| bad("update requires id"))?)
                .map_err(bad)?;
            let attributes = object
                .get("attributes")
                .and_then(Value::as_object)
                .ok_or_else(|| bad("update requires an attributes object"))?;
            let context = optional_context(object)?;
            let outcome = model_update(&inner.conn, &clock, model_name, id, attributes, &context)?;
            if model_name == "User" && outcome.get("row").is_some_and(Value::is_object) {
                inner.users_generation += 1;
            }
            Ok(outcome)
        }
        "transaction" => {
            let outcome = object
                .get("outcome")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("transaction requires outcome commit or rollback"))?;
            if outcome != "commit" && outcome != "rollback" {
                return Err(bad("transaction outcome must be commit or rollback"));
            }
            let attributes = object
                .get("attributes")
                .and_then(Value::as_object)
                .ok_or_else(|| bad("transaction requires an attributes object"))?;
            let result = model_transaction(&inner.conn, &clock, model_name, outcome, attributes)?;
            if model_name == "User" && result.get("row").is_some_and(Value::is_object) {
                inner.users_generation += 1;
            }
            Ok(result)
        }
        "destroy" => {
            let id = parse_id(object.get("id").ok_or_else(|| bad("destroy requires id"))?)
                .map_err(bad)?;
            let outcome = model_destroy(&inner.conn, model_name, id)?;
            if model_name == "User" && outcome.get("count").and_then(Value::as_i64).unwrap_or(0) > 0
            {
                inner.users_generation += 1;
            }
            Ok(outcome)
        }
        other => Err(bad(format!("unknown op `{other}`"))),
    }
}

fn optional_nonnegative_u64(object: &Map<String, Value>, key: &str) -> ApiResult<Option<u64>> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| bad(format!("{key} must be a non-negative integer"))),
    }
}

fn json_to_sql_bind(value: &Value) -> Result<SqlValue, String> {
    match value {
        Value::Null => Ok(SqlValue::Null),
        Value::Bool(flag) => Ok(SqlValue::Integer(if *flag { 1 } else { 0 })),
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                Ok(SqlValue::Integer(integer))
            } else if let Some(real) = number.as_f64() {
                Ok(SqlValue::Real(real))
            } else {
                Err("unsupported numeric bind value".to_string())
            }
        }
        Value::String(text) => Ok(SqlValue::Text(text.clone())),
        _ => Err("sql bind values must be null, boolean, number or string".to_string()),
    }
}

fn sql_value_to_json(value: rusqlite::types::Value) -> Value {
    match value {
        rusqlite::types::Value::Null => Value::Null,
        rusqlite::types::Value::Integer(number) => Value::from(number),
        rusqlite::types::Value::Real(number) => serde_json::Number::from_f64(number)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        rusqlite::types::Value::Text(text) => Value::String(text),
        rusqlite::types::Value::Blob(bytes) => {
            Value::String(String::from_utf8_lossy(&bytes).into_owned())
        }
    }
}

fn apply_given(inner: &mut FixtureInner, value: &Value) -> ApiResult<u64> {
    let object = value
        .as_object()
        .ok_or_else(|| bad("given body must be a JSON object"))?;
    for key in object.keys() {
        if !matches!(key.as_str(), "replace" | "records") {
            return Err(bad(format!("unknown field `{key}`")));
        }
    }

    let mut replace: Vec<String> = Vec::new();
    let mut records: BTreeMap<String, Vec<Value>> = BTreeMap::new();

    if let Some(replace_value) = object.get("replace") {
        match replace_value {
            Value::Array(items) => {
                for item in items {
                    let table_name = item
                        .as_str()
                        .ok_or_else(|| bad("replace table names must be strings"))?;
                    spec_table(table_name)?;
                    replace.push(table_name.to_string());
                }
            }
            Value::Object(mapping) => {
                for (table_name, rows_value) in mapping {
                    spec_table(table_name)?;
                    let rows = rows_value
                        .as_array()
                        .ok_or_else(|| bad("replace object values must be arrays of rows"))?;
                    replace.push(table_name.clone());
                    let entry = records.entry(table_name.clone()).or_default();
                    for row in rows {
                        if !row.is_object() {
                            return Err(bad("given rows must be objects"));
                        }
                        entry.push(row.clone());
                    }
                }
            }
            _ => return Err(bad("replace must be an array or an object")),
        }
    }

    if let Some(records_value) = object.get("records") {
        let mapping = records_value
            .as_object()
            .ok_or_else(|| bad("records must be an object"))?;
        for (table_name, rows_value) in mapping {
            let table = spec_table(table_name)?;
            let rows = rows_value
                .as_array()
                .ok_or_else(|| bad(format!("records for `{table_name}` must be an array")))?;
            for row in rows {
                let row_object = row
                    .as_object()
                    .ok_or_else(|| bad("given rows must be objects"))?;
                for key in row_object.keys() {
                    if table.column(key).is_none() {
                        return Err(bad(format!(
                            "unknown column `{key}` for table `{table_name}`"
                        )));
                    }
                }
            }
            records
                .entry(table_name.clone())
                .or_default()
                .extend(rows.iter().cloned());
        }
    }

    let clock_string = format_utc(inner.clock);
    let tx = inner
        .conn
        .transaction()
        .map_err(|error| internal(error.to_string()))?;
    tx.execute_batch("PRAGMA defer_foreign_keys = ON;")
        .map_err(|error| internal(error.to_string()))?;
    let mut affected: BTreeSet<String> = BTreeSet::new();
    for table_name in &replace {
        tx.execute(&format!("DELETE FROM {}", quote_ident(table_name)), [])
            .map_err(|error| bad(format!("clear table `{table_name}` failed: {error}")))?;
        affected.insert(table_name.clone());
    }

    let mut inserted = 0u64;
    for (table_name, rows) in &records {
        let table = spec_table(table_name)?;
        for row in rows {
            let row_object = row
                .as_object()
                .ok_or_else(|| bad("given rows must be objects"))?;
            let (columns, binds) = build_given_row(table, row_object, &clock_string)?;
            insert_binds(&tx, table_name, &columns, &binds)?;
            inserted += 1;
            affected.insert(table_name.clone());
        }
    }

    for table_name in &affected {
        let table = spec_table(table_name)?;
        if table.auto_increment_column().is_some() {
            let max_id: Option<i64> = tx
                .query_row(
                    &format!("SELECT MAX(\"id\") FROM {}", quote_ident(table_name)),
                    [],
                    |row| row.get(0),
                )
                .map_err(|error| internal(error.to_string()))?;
            let next = max_id.map(|value| (value + 1) as u64).unwrap_or(1);
            set_next_auto_id(&tx, table_name, next).map_err(internal)?;
        }
    }

    tx.commit()
        .map_err(|error| bad(format!("given commit failed: {error}")))?;
    if affected.contains("users") {
        inner.users_generation += 1;
    }
    Ok(inserted)
}

async fn conformance_route_check(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    use iron_conformance::route_check::{
        match_route, normalize_method, normalize_path, ROUTE_CHECK_ROUTES,
    };
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let raw_method = match query.get("method") {
        Some(value) => value,
        None => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "route-check requires method and path",
            )
        }
    };
    let raw_path = match query.get("path") {
        Some(value) => value,
        None => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "route-check requires method and path",
            )
        }
    };
    let method = match normalize_method(raw_method) {
        Ok(method) => method,
        Err(message) => return json_error(StatusCode::BAD_REQUEST, message),
    };
    let path = match normalize_path(raw_path) {
        Ok(path) => path,
        Err(message) => return json_error(StatusCode::BAD_REQUEST, message),
    };
    let mut matched = None;
    for (route_method, pattern) in ROUTE_CHECK_ROUTES {
        if *route_method != "*" && !route_method.eq_ignore_ascii_case(&method) {
            continue;
        }
        if let Some(params) = match_route(pattern, &path) {
            matched = Some((*pattern, params));
            break;
        }
    }
    match matched {
        Some((route, params)) => json_response(
            StatusCode::OK,
            json!({
                "matched": true,
                "method": method,
                "path": path,
                "route": route,
                "params": params,
                "reason": Value::Null,
            }),
        ),
        None => json_response(
            StatusCode::OK,
            json!({
                "matched": false,
                "method": method,
                "path": path,
                "route": Value::Null,
                "params": {},
                "reason": format!("no route matches {method} {path}"),
            }),
        ),
    }
}

/// Build the axum router for the fixture.
pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/posts", get(posts_index).post(posts_create))
        .route(
            "/posts/{id}",
            get(posts_show).patch(posts_update).delete(posts_delete),
        )
        .route("/files", post(files_upload))
        .route("/files/{id}", get(files_download))
        .route("/webhooks/test", post(webhooks_test))
        .route("/jobs/run", post(jobs_run))
        .route("/auth", any(auth_dispatch))
        .route("/auth/{*path}", any(auth_dispatch))
        .route("/admin/auth", any(auth_dispatch))
        .route("/admin/auth/{*path}", any(auth_dispatch))
        .route("/__conformance/ready", get(ready))
        .route("/__conformance/reset", post(conformance_reset))
        .route("/__conformance/clock", post(conformance_clock))
        .route(
            "/__conformance/auth/confirmable",
            post(conformance_auth_confirmable),
        )
        .route("/__conformance/given", post(conformance_given))
        .route("/__conformance/model", post(conformance_model))
        .route("/__conformance/route-check", get(conformance_route_check))
        .route("/__conformance/mail", get(conformance_mail))
        .route("/__conformance/mail/clear", post(conformance_mail_clear))
        .route("/__conformance/jobs", get(conformance_jobs))
        .route("/__conformance/trace", get(conformance_trace))
        .route("/__conformance/trace/clear", post(conformance_trace_clear))
        .merge(crate::audit::routes())
        .merge(crate::flags::routes())
        .merge(crate::tenancy::routes())
        .merge(crate::media::routes())
        .merge(crate::storage::routes())
        .merge(crate::webhooks::routes())
        .merge(crate::jobs::routes())
        .fallback(router_not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            trace_middleware,
        ))
        .with_state(state)
}

pub(crate) fn require_enabled(state: &AppState) -> Option<Response> {
    (!state.enabled).then(not_found)
}

async fn ready(State(state): State<Arc<AppState>>) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    Json(Handshake::new()).into_response()
}

async fn conformance_reset(State(state): State<Arc<AppState>>) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    state.fixture.clear_auth().await;
    match state.fixture.reset() {
        Ok(()) => json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "seed": spec().seed,
                "clock": spec().default_seed.clock_at
            }),
        ),
        Err(error) => json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn conformance_clock(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => return json_error(StatusCode::BAD_REQUEST, format!("invalid JSON: {error}")),
    };
    let Some(object) = value.as_object() else {
        return json_error(StatusCode::BAD_REQUEST, "clock body must be a JSON object");
    };
    if object.len() != 1 {
        return json_error(
            StatusCode::BAD_REQUEST,
            "clock body must contain exactly one of `at` or `advance`",
        );
    }
    let mut guard = lock_fixture(&state.fixture);
    if let Some(at) = object.get("at") {
        let Some(text) = at.as_str() else {
            return json_error(StatusCode::BAD_REQUEST, "`at` must be a timestamp string");
        };
        let Some(seconds) = parse_utc(text) else {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("`at` is not an ISO 8601 UTC timestamp: {text}"),
            );
        };
        guard.clock = seconds;
    } else if let Some(advance) = object.get("advance") {
        let Some(seconds) = advance.as_u64() else {
            return json_error(
                StatusCode::BAD_REQUEST,
                "`advance` must be a non-negative integer",
            );
        };
        let Ok(seconds) = i64::try_from(seconds) else {
            return json_error(StatusCode::BAD_REQUEST, "`advance` is too large");
        };
        match guard.clock.checked_add(seconds) {
            Some(next) => guard.clock = next,
            None => return json_error(StatusCode::BAD_REQUEST, "clock overflow"),
        }
    } else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "clock body must contain exactly one of `at` or `advance`",
        );
    }
    json_response(StatusCode::OK, json!({ "now": format_utc(guard.clock) }))
}

async fn conformance_auth_confirmable(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => return json_error(StatusCode::BAD_REQUEST, format!("invalid JSON: {error}")),
    };
    let Some(object) = value.as_object() else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "confirmable body must be a JSON object",
        );
    };
    if object.len() != 1 || !object.contains_key("confirmable") {
        return json_error(
            StatusCode::BAD_REQUEST,
            "confirmable body must contain exactly `confirmable`",
        );
    }
    let Some(enabled) = object.get("confirmable").and_then(Value::as_bool) else {
        return json_error(StatusCode::BAD_REQUEST, "`confirmable` must be a boolean");
    };
    let enabled = state.fixture.set_auth_confirmable(enabled);
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "confirmable": enabled }),
    )
}

async fn conformance_given(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => return json_error(StatusCode::BAD_REQUEST, format!("invalid JSON: {error}")),
    };
    let mut guard = lock_fixture(&state.fixture);
    match apply_given(&mut guard, &value) {
        Ok(inserted) => json_response(StatusCode::OK, json!({ "ok": true, "inserted": inserted })),
        Err((status, message)) => json_error(status, message),
    }
}

async fn conformance_model(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => return json_error(StatusCode::BAD_REQUEST, format!("invalid JSON: {error}")),
    };
    let mut guard = lock_fixture(&state.fixture);
    match handle_model(&mut guard, &value) {
        Ok(result) => json_response(StatusCode::OK, result),
        Err((status, message)) => json_error(status, message),
    }
}

async fn conformance_mail(State(state): State<Arc<AppState>>) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let guard = lock_fixture(&state.fixture);
    let table = match spec_table("mails") {
        Ok(table) => table,
        Err((_, message)) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, message),
    };
    let sql = format!(
        "SELECT {} FROM \"mails\" ORDER BY \"mails\".\"id\" ASC",
        select_columns(table, "mails")
    );
    match query_table_rows(&guard.conn, table, &sql, &[]) {
        Ok(rows) => json_response(StatusCode::OK, Value::Array(rows)),
        Err((status, message)) => json_error(status, message),
    }
}

async fn conformance_mail_clear(State(state): State<Arc<AppState>>) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let guard = lock_fixture(&state.fixture);
    match guard.conn.execute("DELETE FROM \"mails\"", []) {
        Ok(cleared) => json_response(StatusCode::OK, json!({ "cleared": cleared })),
        Err(error) => json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

async fn conformance_jobs(State(state): State<Arc<AppState>>) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let guard = lock_fixture(&state.fixture);
    let table = match spec_table("jobs") {
        Ok(table) => table,
        Err((_, message)) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, message),
    };
    let query = |status: &str| -> ApiResult<Vec<Value>> {
        let sql = format!(
            "SELECT {} FROM \"jobs\" WHERE \"jobs\".\"status\" = ?1 ORDER BY \"jobs\".\"id\" ASC",
            select_columns(table, "jobs")
        );
        query_table_rows(
            &guard.conn,
            table,
            &sql,
            &[SqlValue::Text(status.to_string())],
        )
    };
    let enqueued = match query("queued") {
        Ok(rows) => rows,
        Err((status, message)) => return json_error(status, message),
    };
    let performed = match query("performed") {
        Ok(rows) => rows,
        Err((status, message)) => return json_error(status, message),
    };
    json_response(
        StatusCode::OK,
        json!({ "enqueued": enqueued, "performed": performed }),
    )
}

async fn conformance_trace(State(state): State<Arc<AppState>>) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let guard = lock_fixture(&state.fixture);
    let traces: Vec<Value> = guard
        .trace
        .iter()
        .map(|trace| serde_json::to_value(trace).unwrap_or(Value::Null))
        .collect();
    json_response(StatusCode::OK, Value::Array(traces))
}

async fn conformance_trace_clear(State(state): State<Arc<AppState>>) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let mut guard = lock_fixture(&state.fixture);
    let cleared = guard.trace.len();
    guard.trace.clear();
    json_response(StatusCode::OK, json!({ "cleared": cleared }))
}

async fn posts_index(State(state): State<Arc<AppState>>) -> Response {
    let guard = lock_fixture(&state.fixture);
    let table = match spec_table("posts") {
        Ok(table) => table,
        Err((status, message)) => return json_error(status, message),
    };
    let sql = format!(
        "SELECT {} FROM \"posts\" ORDER BY \"posts\".\"id\" ASC",
        select_columns(table, "posts")
    );
    match query_table_rows(&guard.conn, table, &sql, &[]) {
        Ok(rows) => json_response(StatusCode::OK, json!({ "posts": rows })),
        Err((status, message)) => json_error(status, message),
    }
}

async fn posts_create(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "invalid JSON"),
    };
    let Some(object) = value.as_object() else {
        return json_error(StatusCode::BAD_REQUEST, "invalid JSON");
    };
    const ALLOWED: &[&str] = &["id", "user_id", "title", "body", "published"];
    if object.keys().any(|key| !ALLOWED.contains(&key.as_str())) {
        return json_error(StatusCode::BAD_REQUEST, "invalid JSON");
    }
    let guard = lock_fixture(&state.fixture);
    let clock = format_utc(guard.clock);
    match model_save(&guard.conn, &clock, "Post", object, "") {
        Ok(outcome) => {
            let errors = outcome.get("errors").and_then(Value::as_object);
            if errors.is_some_and(|errors| !errors.is_empty()) {
                return json_response(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    json!({ "errors": outcome.get("errors").cloned().unwrap_or(Value::Null) }),
                );
            }
            json_response(
                StatusCode::CREATED,
                json!({ "post": outcome.get("row").cloned().unwrap_or(Value::Null) }),
            )
        }
        Err((status, message)) => json_error(status, message),
    }
}

async fn posts_show(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let Some(id) = parse_path_id(&id) else {
        return json_error(StatusCode::NOT_FOUND, "not found");
    };
    let guard = lock_fixture(&state.fixture);
    let table = match spec_table("posts") {
        Ok(table) => table,
        Err((status, message)) => return json_error(status, message),
    };
    match fetch_row_by_id(&guard.conn, table, "id", id) {
        Ok(Some(row)) => json_response(StatusCode::OK, json!({ "post": row })),
        Ok(None) => json_error(StatusCode::NOT_FOUND, "not found"),
        Err((status, message)) => json_error(status, message),
    }
}

async fn posts_update(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "invalid JSON"),
    };
    let Some(object) = value.as_object() else {
        return json_error(StatusCode::BAD_REQUEST, "invalid JSON");
    };
    const ALLOWED: &[&str] = &["user_id", "title", "body", "published"];
    if object.keys().any(|key| !ALLOWED.contains(&key.as_str())) {
        return json_error(StatusCode::BAD_REQUEST, "unknown field");
    }
    let Some(id) = parse_path_id(&id) else {
        return json_error(StatusCode::NOT_FOUND, "not found");
    };
    let guard = lock_fixture(&state.fixture);
    let table = match spec_table("posts") {
        Ok(table) => table,
        Err((status, message)) => return json_error(status, message),
    };
    match fetch_row_by_id(&guard.conn, table, "id", id) {
        Ok(Some(_)) => {}
        Ok(None) => return json_error(StatusCode::NOT_FOUND, "not found"),
        Err((status, message)) => return json_error(status, message),
    }
    let clock = format_utc(guard.clock);
    match model_update(&guard.conn, &clock, "Post", id, object, "") {
        Ok(outcome) => {
            let errors = outcome.get("errors").and_then(Value::as_object);
            if errors.is_some_and(|errors| !errors.is_empty()) {
                return json_response(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    json!({ "errors": outcome.get("errors").cloned().unwrap_or(Value::Null) }),
                );
            }
            json_response(
                StatusCode::OK,
                json!({ "post": outcome.get("row").cloned().unwrap_or(Value::Null) }),
            )
        }
        Err((status, message)) => json_error(status, message),
    }
}

async fn posts_delete(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let Some(id) = parse_path_id(&id) else {
        return json_error(StatusCode::NOT_FOUND, "not found");
    };
    let guard = lock_fixture(&state.fixture);
    match guard.conn.execute(
        "DELETE FROM \"posts\" WHERE \"id\" = ?1",
        rusqlite::params![id],
    ) {
        Ok(0) => json_error(StatusCode::NOT_FOUND, "not found"),
        Ok(_) => json_response(StatusCode::OK, json!({ "deleted": 1 })),
        Err(error) => json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

async fn files_upload(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .unwrap_or("application/octet-stream")
        .to_string();
    let bytes = body.to_vec();
    let hash = sha256_hex(&bytes);
    let size = bytes.len();
    let mut guard = lock_fixture(&state.fixture);
    let path = guard.storage_dir.join(&hash);
    if let Err(error) = std::fs::write(&path, &bytes) {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("storage write failed: {error}"),
        );
    }
    guard.files.insert(
        hash.clone(),
        StoredFile {
            content_type: content_type.clone(),
            path,
        },
    );
    json_response(
        StatusCode::CREATED,
        json!({
            "file": {
                "id": hash,
                "size": size,
                "content_type": content_type
            }
        }),
    )
}

async fn files_download(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let stored = {
        let guard = lock_fixture(&state.fixture);
        guard
            .files
            .get(&id)
            .map(|file| (file.path.clone(), file.content_type.clone()))
    };
    let Some((path, content_type)) = stored else {
        return json_error(StatusCode::NOT_FOUND, "not found");
    };
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(_) => return json_error(StatusCode::NOT_FOUND, "not found"),
    };
    let header_value = HeaderValue::from_str(&content_type)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, header_value)
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn webhooks_test() -> Response {
    json_response(StatusCode::OK, json!({ "received": true }))
}

async fn jobs_run(State(state): State<Arc<AppState>>) -> Response {
    let guard = lock_fixture(&state.fixture);
    let now = format_utc(guard.clock);
    match guard.conn.execute(
        "UPDATE \"jobs\" SET \"status\" = 'performed', \"attempts\" = \"attempts\" + 1, \"updated_at\" = ?1 WHERE \"status\" = 'queued'",
        rusqlite::params![now],
    ) {
        Ok(performed) => json_response(StatusCode::OK, json!({ "performed": performed })),
        Err(error) => json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

fn fixture_bearer_session(fixture: &Fixture, headers: &HeaderMap) -> Option<Value> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    let digest = sha256_hex(token.as_bytes());
    let guard = lock_fixture(fixture);
    let token_row: Option<(i64, Option<String>)> = guard
        .conn
        .query_row(
            "SELECT \"user_id\", \"expires_at\" FROM \"api_tokens\" WHERE \"digest\" = ?1",
            rusqlite::params![digest],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .ok()?;
    let (user_id, expires_at) = token_row?;
    if let Some(expires_at) = expires_at {
        let expires = parse_utc(&expires_at)?;
        if expires <= guard.clock {
            return None;
        }
    }
    let users = spec_table("users").ok()?;
    let user = fetch_row_by_id(&guard.conn, users, "id", user_id).ok()??;
    let created_at = user["created_at"]
        .as_str()
        .and_then(parse_utc)
        .map(|seconds| {
            format_utc(seconds)
                .replace('T', " ")
                .trim_end_matches('Z')
                .to_string()
        })
        .unwrap_or_default();
    Some(json!({
        "user": {
            "id": user["id"],
            "email": user["email"],
            "confirmed": false,
            "google_connected": false,
            "password_set": true,
            "totp_enabled": false,
            "totp_recovery_codes": 0,
            "locked": false,
            "created_at": created_at,
            "sign_in_count": 0,
            "current_sign_in_at": "",
            "current_sign_in_ip": "",
            "last_sign_in_at": "",
            "last_sign_in_ip": ""
        },
        "csrf_token": ""
    }))
}

async fn auth_dispatch(State(state): State<Arc<AppState>>, request: Request) -> Response {
    if matches!(request.uri().path(), "/auth/" | "/admin/auth/") {
        return not_found();
    }
    if request.method() == Method::GET && request.uri().path() == "/auth/session" {
        if let Some(body) = fixture_bearer_session(&state.fixture, request.headers()) {
            return json_response(StatusCode::OK, body);
        }
    }
    match state.fixture.auth_router().await {
        Ok(router) => match router.oneshot(request).await {
            Ok(response) => response,
            Err(infallible) => match infallible {},
        },
        Err(error) => json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn trace_middleware(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let method = request.method().as_str().to_string();
    let path = request.uri().path().to_string();
    let request_id = request
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let started = Instant::now();
    let response = next.run(request).await;
    if path.starts_with("/__conformance") {
        return response;
    }
    let status = response.status().as_u16();
    let (parts, body) = response.into_parts();
    let collected = axum::body::to_bytes(body, usize::MAX)
        .await
        .unwrap_or_default();
    let bytes = collected.len() as u64;
    let request_id = record_trace(
        &state.fixture,
        &method,
        &path,
        request_id,
        status,
        started.elapsed(),
        bytes,
    );
    let mut response = Response::from_parts(parts, Body::from(collected));
    if let Ok(value) = HeaderValue::from_str(&request_id) {
        response.headers_mut().insert("x-request-id", value);
    }
    response
}

fn trace_route(_method: &str, path: &str) -> Option<String> {
    if path == "/posts" {
        Some("/posts".to_string())
    } else if path.starts_with("/posts/") {
        Some("/posts/:id".to_string())
    } else if path == "/files" {
        Some("/files".to_string())
    } else if path.starts_with("/files/") {
        Some("/files/:id".to_string())
    } else if path == "/webhooks/test" {
        Some("/webhooks/test".to_string())
    } else if path == "/jobs/run" {
        Some("/jobs/run".to_string())
    } else if path == "/audit" {
        Some("/audit".to_string())
    } else if path.starts_with("/audit/") && path.ends_with("/restore") {
        Some("/audit/:id/restore".to_string())
    } else if path.starts_with("/audit/") && path.ends_with("/replay") {
        Some("/audit/:id/replay".to_string())
    } else if path == "/flags" {
        Some("/flags".to_string())
    } else if path.starts_with("/flags/") && path.ends_with("/evaluate") {
        Some("/flags/:name/evaluate".to_string())
    } else if path.starts_with("/flags/") {
        Some("/flags/:name".to_string())
    } else if path == "/auth" || path.starts_with("/auth/") {
        Some("/auth/*".to_string())
    } else if path == "/admin/auth" || path.starts_with("/admin/auth/") {
        Some("/admin/auth/*".to_string())
    } else {
        None
    }
}

fn trace_controller(method: &str, path: &str) -> String {
    match (method, path) {
        ("GET", "/posts") => "PostsController#index".to_string(),
        ("POST", "/posts") => "PostsController#create".to_string(),
        ("GET", path) if path.starts_with("/posts/") => "PostsController#show".to_string(),
        ("PATCH", path) if path.starts_with("/posts/") => "PostsController#update".to_string(),
        ("DELETE", path) if path.starts_with("/posts/") => "PostsController#destroy".to_string(),
        ("POST", "/files") => "FilesController#create".to_string(),
        ("GET", path) if path.starts_with("/files/") => "FilesController#show".to_string(),
        ("POST", "/webhooks/test") => "WebhooksController#create".to_string(),
        ("POST", "/jobs/run") => "JobsController#run".to_string(),
        ("GET", "/audit") => "AuditController#index".to_string(),
        ("POST", "/audit") => "AuditController#record".to_string(),
        ("POST", path) if path.starts_with("/audit/") && path.ends_with("/restore") => {
            "AuditController#restore".to_string()
        }
        ("POST", path) if path.starts_with("/audit/") && path.ends_with("/replay") => {
            "AuditController#replay".to_string()
        }
        ("GET", "/flags") => "FlagsController#index".to_string(),
        ("PUT", path) if path.starts_with("/flags/") && !path.ends_with("/evaluate") => {
            "FlagsController#upsert".to_string()
        }
        ("GET", path) if path.starts_with("/flags/") && path.ends_with("/evaluate") => {
            "FlagsController#evaluate".to_string()
        }
        ("GET", "/tenants") => "TenancyController#index".to_string(),
        ("POST", "/tenants") => "TenancyController#create".to_string(),
        ("GET", path) if path.starts_with("/tenants/") => "TenancyController#show".to_string(),
        ("DELETE", path) if path.starts_with("/tenants/") => {
            "TenancyController#destroy".to_string()
        }
        ("GET", path)
            if path == "/tenancy/items"
                || path.starts_with("/tenancy/items/")
                || path.starts_with("/t/") && path.contains("/tenancy/items") =>
        {
            if path.ends_with("/tenancy/items") {
                "TenancyItemsController#index".to_string()
            } else {
                "TenancyItemsController#show".to_string()
            }
        }
        ("PUT", path)
            if path.starts_with("/tenancy/items/")
                || path.starts_with("/t/") && path.contains("/tenancy/items") =>
        {
            "TenancyItemsController#upsert".to_string()
        }
        (_, path) if path == "/auth" || path.starts_with("/auth/") => {
            "AuthController#dispatch".to_string()
        }
        (_, path) if path == "/admin/auth" || path.starts_with("/admin/auth/") => {
            "AdminAuthController#dispatch".to_string()
        }
        _ => "Router#dispatch".to_string(),
    }
}

fn trace_query(method: &str, path: &str) -> String {
    match (method, path) {
        ("GET", "/posts") => "select posts".to_string(),
        ("POST", "/posts") => "insert posts".to_string(),
        ("GET", path) if path.starts_with("/posts/") => "select posts".to_string(),
        ("PATCH", path) if path.starts_with("/posts/") => "update posts".to_string(),
        ("DELETE", path) if path.starts_with("/posts/") => "delete posts".to_string(),
        ("POST", "/files") => "insert files".to_string(),
        ("GET", path) if path.starts_with("/files/") => "select files".to_string(),
        ("POST", "/jobs/run") => "update jobs".to_string(),
        ("GET", "/audit") => "select audit_events".to_string(),
        ("POST", "/audit") => "insert audit_events".to_string(),
        ("POST", path) if path.starts_with("/audit/") => "select audit_events".to_string(),
        ("GET", "/flags") => "select flags".to_string(),
        ("PUT", path) if path.starts_with("/flags/") => "upsert flags".to_string(),
        ("GET", path) if path.starts_with("/flags/") => "select flags".to_string(),
        ("GET", "/tenants") => "select tenants".to_string(),
        ("POST", "/tenants") => "insert tenants".to_string(),
        ("GET", path) if path.starts_with("/tenants/") => "select tenants".to_string(),
        ("DELETE", path) if path.starts_with("/tenants/") => "delete tenants".to_string(),
        ("GET", path) if path.contains("/tenancy/items") => "select tenant_items".to_string(),
        ("PUT", path) if path.contains("/tenancy/items") => "upsert tenant_items".to_string(),
        _ => "select".to_string(),
    }
}

fn record_trace(
    fixture: &Fixture,
    method: &str,
    path: &str,
    request_id: Option<String>,
    status: u16,
    elapsed: Duration,
    bytes: u64,
) -> String {
    let mut guard = lock_fixture(fixture);
    guard.trace_seq += 1;
    let sequence = guard.trace_seq;
    let clock = format_utc(guard.clock);
    let started_at = format!("{}.000Z", clock.trim_end_matches('Z'));
    let effective_id = request_id.unwrap_or_else(|| format!("req-{sequence}"));
    let route = trace_route(method, path);
    let mut trace = Trace::new(
        effective_id.clone(),
        method.to_ascii_uppercase(),
        path,
        started_at,
    );
    if let Some(route) = route.clone() {
        trace = trace.with_route(route);
    }
    let route_pattern = route.unwrap_or_else(|| path.to_string());
    let dispatch_method = if method == "HEAD" { "GET" } else { method };
    trace
        .push(Event::new(Phase::Route, "match", 0.0, 0.0).with_data("route", json!(route_pattern)));
    let controller_id = trace.push(Event::new(
        Phase::Controller,
        trace_controller(dispatch_method, path),
        0.0,
        0.0,
    ));
    trace.push(
        Event::new(Phase::Query, trace_query(dispatch_method, path), 0.0, 0.0)
            .with_parent(controller_id),
    );
    trace.push(
        Event::new(Phase::Render, "json", 0.0, 0.0)
            .with_parent(controller_id)
            .with_data("format", json!("json")),
    );
    if status >= 400 {
        trace.push(Event::new(Phase::Controller, "error", 0.0, 0.0));
    }
    trace.push(Event::new(Phase::Response, "send", 0.0, 0.0).with_data("bytes", json!(bytes)));
    let total_ms = elapsed.as_secs_f64() * 1000.0;
    let total_ms = if total_ms > 0.0 { total_ms } else { 0.001 };
    trace.finish(status, total_ms);
    if trace.validate().is_ok() {
        if guard.trace.len() >= TRACE_RING_LIMIT {
            guard.trace.pop_front();
        }
        guard.trace.push_back(trace);
    }
    effective_id
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// Validate the included spec at startup so a broken contract fails loudly.
pub fn validate_spec() -> Result<(), String> {
    let spec: &FixtureSpec = spec();
    if spec.fixture_spec != crate::SPEC_VERSION {
        return Err(format!(
            "fixture spec version {} does not match fixture shell {}",
            spec.fixture_spec,
            crate::SPEC_VERSION
        ));
    }
    if spec.protocol_version != crate::PROTOCOL_VERSION {
        return Err(format!(
            "fixture protocol version {} does not match fixture shell {}",
            spec.protocol_version,
            crate::PROTOCOL_VERSION
        ));
    }
    let expected_capabilities: Vec<String> = crate::CAPABILITIES
        .iter()
        .map(|capability| capability.to_string())
        .collect();
    if spec.handshake.capabilities != expected_capabilities {
        return Err("fixture handshake capabilities do not match the spec".to_string());
    }
    if spec.clock.starts_at != spec.default_seed.clock_at {
        return Err("fixture clock starts_at does not match default seed clock".to_string());
    }
    if spec.auth.maximum_attempts == 0 {
        return Err("fixture auth maximum_attempts must be greater than zero".to_string());
    }
    if spec.auth.throttle_attempts == 0 {
        return Err("fixture auth throttle_attempts must be greater than zero".to_string());
    }
    Ok(())
}
