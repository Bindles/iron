//! The iron side of the shared `crud-auth-upload-v1` fixture.
//!
//! The database is prepared by the scoreboard harness. This process owns only
//! HTTP, sessions, CSRF and the upload write.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use iron::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize, Model)]
struct User {
    id: Option<i64>,
    email: String,
    password_hash: String,
    created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Model)]
struct Post {
    id: Option<i64>,
    title: String,
    body: String,
    published: i64,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Model)]
struct Upload {
    id: Option<i64>,
    filename: String,
    byte_size: i64,
    created_at: String,
}

pub struct Health {
    ctx: Context,
}

#[iron::controller]
impl Health {
    async fn index(&mut self) -> Result<Response> {
        let _ = &self.ctx;
        Ok(Response::text("ok"))
    }
}

pub struct Posts {
    ctx: Context,
}

#[iron::controller]
impl Posts {
    async fn index(&mut self) -> Result<Response> {
        let posts = Post::query(self.ctx.db()).limit(20).all().await?;
        let token = escape_html(self.ctx.csrf_token());
        let mut rows = String::new();
        for post in &posts {
            rows.push_str(&format!(
                "<li><a href=\"/posts/{}\">{}</a> {}</li>",
                post.id.unwrap_or_default(),
                escape_html(&post.title),
                if post.published != 0 {
                    "published"
                } else {
                    "draft"
                }
            ));
        }
        Ok(Response::html(format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Posts</title></head><body>\
             <h1>Fixture posts</h1><ul>{rows}</ul>\
             <form method=\"post\" action=\"/posts\">\
             <input type=\"hidden\" name=\"authenticity_token\" value=\"{token}\">\
             <label>Title <input name=\"title\"></label>\
             <label>Body <textarea name=\"body\"></textarea></label>\
             <label><input type=\"checkbox\" name=\"published\" value=\"1\"> Published</label>\
             <button type=\"submit\">Create</button></form>\
             <p><a href=\"/sign-in\">Sign in</a></p></body></html>"
        )))
    }

    async fn show(&mut self) -> Result<Response> {
        let post = Post::find(self.ctx.db(), self.ctx.id()?).await?;
        Ok(Response::html(format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{}</title></head>\
             <body><h1>{}</h1><p>{}</p><p>{}</p><p><a href=\"/posts\">All posts</a></p></body></html>",
            escape_html(&post.title),
            escape_html(&post.title),
            escape_html(&post.body),
            if post.published != 0 { "published" } else { "draft" }
        )))
    }

    async fn create(&mut self) -> Result<Response> {
        signed_in_user(&self.ctx)?;
        let title = self
            .ctx
            .params
            .str("title")
            .unwrap_or_default()
            .trim()
            .to_string();
        let body = self
            .ctx
            .params
            .str("body")
            .unwrap_or_default()
            .trim()
            .to_string();
        if title.is_empty() || body.is_empty() {
            return Err(Error::unprocessable("title and body are required"));
        }
        let now = now_iso();
        let mut post = Post {
            id: None,
            title,
            body,
            published: i64::from(self.ctx.params.bool("published")),
            created_at: now.clone(),
            updated_at: now,
        };
        post.save(self.ctx.db()).await?;
        Ok(self.ctx.redirect_to_see_other("/posts"))
    }
}

pub struct SignIn {
    ctx: Context,
}

#[iron::controller]
impl SignIn {
    async fn index(&mut self) -> Result<Response> {
        let token = escape_html(self.ctx.csrf_token());
        Ok(Response::html(format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Sign in</title></head>\
             <body><h1>Sign in</h1><form method=\"post\" action=\"/sign-in\">\
             <input type=\"hidden\" name=\"authenticity_token\" value=\"{token}\">\
             <label>Email <input type=\"email\" name=\"email\"></label>\
             <label>Password <input type=\"password\" name=\"password\"></label>\
             <button type=\"submit\">Sign in</button></form></body></html>"
        )))
    }

    async fn create(&mut self) -> Result<Response> {
        let email = self.ctx.params.str("email").unwrap_or_default().trim();
        let password = self.ctx.params.str("password").unwrap_or_default();
        let user = User::query(self.ctx.db())
            .where_eq("email", email)
            .first()
            .await?
            .ok_or_else(|| Error::unprocessable("invalid email or password"))?;
        let digest = format!("{:x}", Sha256::digest(password.as_bytes()));
        if digest != user.password_hash {
            return Err(Error::unprocessable("invalid email or password"));
        }
        let id = user.id.unwrap_or_default();
        self.ctx.session_mut().regenerate();
        self.ctx.session_mut().set("user_id", id.to_string());
        Ok(self.ctx.redirect_to_see_other("/posts"))
    }
}

pub struct Uploads {
    ctx: Context,
}

#[iron::controller]
impl Uploads {
    async fn create(&mut self) -> Result<Response> {
        signed_in_user(&self.ctx)?;
        let form = self.ctx.multipart()?;
        let file = form
            .file("file")
            .ok_or_else(|| Error::unprocessable("a file part is required"))?;
        let dir = upload_dir();
        fs::create_dir_all(&dir)?;
        let filename = format!("upload-{}.bin", now_nanos());
        let path = dir.join(&filename);
        fs::write(&path, file.data())?;
        let mut upload = Upload {
            id: None,
            filename,
            byte_size: file.data().len() as i64,
            created_at: now_iso(),
        };
        upload.save(self.ctx.db()).await?;
        Ok(self.ctx.redirect_to_see_other("/posts"))
    }
}

fn signed_in_user(ctx: &Context) -> Result<i64> {
    ctx.session()
        .get("user_id")
        .and_then(|value| value.parse::<i64>().ok())
        .ok_or_else(|| Error::unauthorized("sign in required"))
}

fn upload_dir() -> PathBuf {
    env::var_os("UPLOAD_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("uploads"))
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default()
}

fn now_iso() -> String {
    time::now().to_iso8601()
}

fn escape_html(value: &str) -> String {
    escape_html_str(value)
}

fn escape_html_str(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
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

#[tokio::main]
async fn main() -> Result<()> {
    let database = env::var("FIXTURE_DB").map_err(|_| Error::internal("FIXTURE_DB is required"))?;
    let port = env::var("PORT")
        .map_err(|_| Error::internal("PORT is required"))?
        .parse::<u16>()
        .map_err(|error| Error::internal(format!("invalid PORT: {error}")))?;
    let upload = upload_dir();

    let mut config = Config::new("iron-fixture")
        .with_environment(Environment::Production)
        .with_bind("127.0.0.1", port)
        .with_sqlite_database(database)
        .with_storage_path(upload)
        .with_secure_cookies(false)
        .with_max_body_bytes(2 * 1024 * 1024);
    config.log_requests = false;
    config.eager_load_views = false;

    let mut app = Application::with_config(config)?;
    app.get::<Health>("/health", "index");
    app.get::<Posts>("/posts", "index");
    app.get::<Posts>("/posts/:id", "show");
    app.post::<Posts>("/posts", "create");
    app.get::<SignIn>("/sign-in", "index");
    app.post::<SignIn>("/sign-in", "create");
    app.post::<Uploads>("/uploads", "create");
    app.redirect("/", "/posts");
    app.run_default().await
}
