//! The shared `crud-auth-upload-v1` fixture on axum.
//!
//! This is a benchmark fixture, not product code. It keeps one SQLite
//! connection behind a mutex, in-memory sessions and a per-session CSRF token.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::extract::{Form, Multipart, Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const COOKIE: &str = "fixture_session";
const NOW: &str = "2026-12-13T00:00:00Z";

#[derive(Clone)]
struct Session {
    token: String,
    user_id: Option<i64>,
    csrf: String,
}

struct AppState {
    db: Mutex<Connection>,
    sessions: Mutex<HashMap<String, Session>>,
    upload_dir: PathBuf,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db_path = env::var("FIXTURE_DB").map_err(|_| "FIXTURE_DB is required")?;
    let port: u16 = env::var("PORT")
        .unwrap_or_else(|_| "4102".to_string())
        .parse()
        .map_err(|_| "PORT must be a number")?;
    let upload_dir = PathBuf::from(env::var("UPLOAD_DIR").map_err(|_| "UPLOAD_DIR is required")?);
    fs::create_dir_all(&upload_dir)?;

    let connection = Connection::open(&db_path)?;
    let state = Arc::new(AppState {
        db: Mutex::new(connection),
        sessions: Mutex::new(HashMap::new()),
        upload_dir,
    });

    let app = Router::new()
        .route("/health", get(health))
        .route("/", get(root))
        .route("/posts", get(list_posts).post(create_post))
        .route("/posts/{id}", get(show_post))
        .route("/sign-in", get(sign_in_form).post(sign_in))
        .route("/uploads", post(upload))
        .with_state(state);

    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("axum fixture listening on http://{address}");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn health() -> &'static str {
    "ok"
}

async fn root() -> Response {
    redirect("/posts")
}

async fn list_posts(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let (session, new_session) = session_for(&state, &headers);
    let posts = {
        let db = state
            .db
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let mut statement = db
            .prepare("SELECT id, title, body, published FROM posts ORDER BY id LIMIT 20")
            .map_err(internal)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)? != 0,
                ))
            })
            .map_err(internal)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(internal)?
    };

    let mut items = String::new();
    for (id, title, _body, published) in posts {
        items.push_str(&format!(
            "<li><a href=\"/posts/{id}\">{}</a> <small>{}</small></li>",
            escape(&title),
            if published { "published" } else { "draft" }
        ));
    }
    let body = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <title>Fixture posts</title></head><body><h1>Fixture posts</h1>\
         <form method=\"post\" action=\"/posts\">\
         <input type=\"hidden\" name=\"authenticity_token\" value=\"{}\">\
         <label>Title <input name=\"title\"></label>\
         <label>Body <textarea name=\"body\"></textarea></label>\
         <label><input type=\"checkbox\" name=\"published\" value=\"1\"> Published</label>\
         <button type=\"submit\">Create</button></form>\
         <ul>{items}</ul><p><a href=\"/sign-in\">Sign in</a></p></body></html>",
        session.csrf
    );
    Ok(with_cookie(
        Html(body).into_response(),
        &session,
        new_session,
    ))
}

async fn show_post(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<Response, StatusCode> {
    let post = {
        let db = state
            .db
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        db.query_row(
            "SELECT title, body, published FROM posts WHERE id = ?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? != 0,
                ))
            },
        )
        .optional()
        .map_err(internal)?
    };
    let Some((title, body, published)) = post else {
        return Err(StatusCode::NOT_FOUND);
    };
    Ok(Html(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <title>{}</title></head><body><h1>{}</h1><p>{}</p>\
         <p>{}</p><p><a href=\"/posts\">Back</a></p></body></html>",
        escape(&title),
        escape(&title),
        escape(&body),
        if published { "published" } else { "draft" }
    ))
    .into_response())
}

async fn sign_in_form(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let (session, new_session) = session_for(&state, &headers);
    Ok(with_cookie(
        Html(format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
             <title>Sign in</title></head><body><h1>Sign in</h1>\
             <form method=\"post\" action=\"/sign-in\">\
             <input type=\"hidden\" name=\"authenticity_token\" value=\"{}\">\
             <label>Email <input name=\"email\" type=\"email\"></label>\
             <label>Password <input name=\"password\" type=\"password\"></label>\
             <button type=\"submit\">Sign in</button></form></body></html>",
            session.csrf
        ))
        .into_response(),
        &session,
        new_session,
    ))
}

async fn sign_in(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response, StatusCode> {
    let (session, _new_session) = session_for(&state, &headers);
    if form.get("authenticity_token") != Some(&session.csrf) {
        return Err(StatusCode::FORBIDDEN);
    }
    let email = form.get("email").map(String::as_str).unwrap_or_default();
    let password = form.get("password").map(String::as_str).unwrap_or_default();
    let user = {
        let db = state
            .db
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        db.query_row(
            "SELECT id, password_hash FROM users WHERE email = ?1",
            [email],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(internal)?
    };
    let Some((user_id, hash)) = user else {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    };
    if sha256_hex(password) != hash {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }

    let rotated = Session {
        token: Uuid::new_v4().simple().to_string(),
        user_id: Some(user_id),
        csrf: Uuid::new_v4().simple().to_string(),
    };
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        sessions.remove(&session.token);
        sessions.insert(rotated.token.clone(), rotated.clone());
    }
    Ok(with_cookie(redirect("/posts"), &rotated, true))
}

async fn create_post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response, StatusCode> {
    let session = session_for(&state, &headers).0;
    require_write(&session, &form)?;
    let title = form
        .get("title")
        .map(|value| value.trim())
        .unwrap_or_default();
    let body = form
        .get("body")
        .map(|value| value.trim())
        .unwrap_or_default();
    if title.is_empty() || body.is_empty() {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let published = form.get("published").is_some_and(|value| value == "1");
    {
        let db = state
            .db
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        db.execute(
            "INSERT INTO posts (title, body, published, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?4)",
            params![title, body, i64::from(published), NOW],
        )
        .map_err(internal)?;
    }
    Ok(redirect("/posts"))
}

async fn upload(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Result<Response, StatusCode> {
    let session = session_for(&state, &headers).0;
    let mut token = None;
    let mut file = None;
    while let Some(field) = multipart.next_field().await.map_err(internal)? {
        let name = field.name().unwrap_or_default().to_string();
        if name == "authenticity_token" {
            token = Some(field.text().await.map_err(internal)?);
        } else if name == "file" {
            let filename = field.file_name().unwrap_or("upload.bin").to_string();
            let bytes = field.bytes().await.map_err(internal)?;
            file = Some((filename, bytes));
        }
    }
    if token.as_deref() != Some(session.csrf.as_str()) || session.user_id.is_none() {
        return Err(StatusCode::FORBIDDEN);
    }
    let Some((filename, bytes)) = file else {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    };
    if bytes.len() != 1024 * 1024 {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let stored = state
        .upload_dir
        .join(format!("{}.bin", Uuid::new_v4().simple()));
    fs::write(stored, &bytes).map_err(internal)?;
    {
        let db = state
            .db
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        db.execute(
            "INSERT INTO uploads (filename, byte_size, created_at) VALUES (?1, ?2, ?3)",
            params![filename, bytes.len() as i64, NOW],
        )
        .map_err(internal)?;
    }
    Ok(redirect("/posts"))
}

fn session_for(state: &AppState, headers: &HeaderMap) -> (Session, bool) {
    if let Some(token) = cookie_token(headers) {
        if let Ok(sessions) = state.sessions.lock() {
            if let Some(session) = sessions.get(&token) {
                return (session.clone(), false);
            }
        }
    }
    let session = Session {
        token: Uuid::new_v4().simple().to_string(),
        user_id: None,
        csrf: Uuid::new_v4().simple().to_string(),
    };
    if let Ok(mut sessions) = state.sessions.lock() {
        sessions.insert(session.token.clone(), session.clone());
    }
    (session, true)
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|cookies| {
            cookies.split(';').map(str::trim).find_map(|pair| {
                pair.strip_prefix(COOKIE)
                    .and_then(|rest| rest.strip_prefix('='))
                    .map(str::to_string)
            })
        })
}

fn require_write(session: &Session, form: &HashMap<String, String>) -> Result<(), StatusCode> {
    if session.user_id.is_none() || form.get("authenticity_token") != Some(&session.csrf) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

fn with_cookie(mut response: Response, session: &Session, set: bool) -> Response {
    if set {
        let cookie = format!("{COOKIE}={}; Path=/; HttpOnly; SameSite=Lax", session.token);
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            response.headers_mut().insert(header::SET_COOKIE, value);
        }
    }
    response
}

fn redirect(location: &'static str) -> Response {
    (
        StatusCode::SEE_OTHER,
        [(header::LOCATION, HeaderValue::from_static(location))],
    )
        .into_response()
}

fn internal(error: impl std::fmt::Display) -> StatusCode {
    eprintln!("axum fixture error: {error}");
    StatusCode::INTERNAL_SERVER_ERROR
}

fn sha256_hex(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}
