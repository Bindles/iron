//! CSRF, the error page and the guard contract.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::AdminController;
use iron::prelude::*;
use iron_orm::{
    Column, ColumnType, Database, FieldMeta, Model, QueryBuilder, TableSchema, Validate, Validation,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

#[tokio::test]
async fn a_post_without_a_token_is_refused_before_the_action() {
    let app = app().await;
    let response = app
        .call(Request::post("/admin/posts").form("posts[title]=No%20token&posts[body]=x"))
        .await;
    assert_eq!(response.status, Status::UNPROCESSABLE_ENTITY);
    let html = response.body_string();
    assert!(
        html.contains("verify CSRF token"),
        "the pipeline refused the post: {html}"
    );
    assert_eq!(
        Post::count(app.database()).await.unwrap(),
        0,
        "the action never ran"
    );
}

/// A model whose `query` counts how many times an action reached the ORM.
static QUERIES: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Counted {
    id: Option<i64>,
    name: String,
}

impl Model for Counted {
    const COLUMNS: &'static [&'static str] = &["id", "name"];
    const FIELDS: &'static [FieldMeta] = &[
        FieldMeta {
            name: "id",
            kind: ColumnType::BigInt,
            nullable: false,
            primary_key: true,
        },
        FieldMeta {
            name: "name",
            kind: ColumnType::Text,
            nullable: false,
            primary_key: false,
        },
    ];

    fn id(&self) -> Option<i64> {
        self.id
    }

    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }

    fn from_row(row: Json) -> iron_orm::Result<Self> {
        serde_json::from_value(row).map_err(|error| iron::Error::database(error.to_string()))
    }

    fn to_row(&self) -> iron_orm::Result<Json> {
        serde_json::to_value(self).map_err(|error| iron::Error::database(error.to_string()))
    }

    fn query(db: &Database) -> QueryBuilder<Self> {
        QUERIES.fetch_add(1, Ordering::SeqCst);
        QueryBuilder::new(db.clone())
    }
}

impl Validate for Counted {
    fn validate(&self) -> Validation {
        Validation::new().presence("name", &self.name)
    }
}

struct CountedAdmin;

impl crate::AdminResource for CountedAdmin {
    type Model = Counted;

    fn resource_name() -> &'static str {
        "counted"
    }
}

/// An application-side guard around the admin.
///
/// The crate has no policy. The app owns the filter and forwards the seven
/// actions; `into_context` gives the context back so Iron commits the session.
struct Guarded {
    ctx: Option<Context>,
}

impl Guarded {
    fn take(&mut self) -> Result<Context> {
        self.ctx
            .take()
            .ok_or_else(|| Error::internal("the admin action ran without a context"))
    }
}

#[iron::async_trait]
impl Controller for Guarded {
    fn new(context: Context) -> Self {
        Guarded { ctx: Some(context) }
    }

    fn context(&self) -> &Context {
        self.ctx.as_ref().expect("the context is present")
    }

    fn context_mut(&mut self) -> &mut Context {
        self.ctx.as_mut().expect("the context is present")
    }

    fn filters(&self) -> Vec<Filter> {
        vec![Filter::new("require_admin")]
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        if name == "require_admin" && self.context().header("x-admin") != Some("1") {
            return Err(Error::forbidden("the admin is closed"));
        }
        Ok(())
    }

    async fn index(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Counted, CountedAdmin>::new(ctx);
        let result = admin.index().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn show(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Counted, CountedAdmin>::new(ctx);
        let result = admin.show().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn new_form(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Counted, CountedAdmin>::new(ctx);
        let result = admin.new_form().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn create(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Counted, CountedAdmin>::new(ctx);
        let result = admin.create().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn edit(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Counted, CountedAdmin>::new(ctx);
        let result = admin.edit().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn update(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Counted, CountedAdmin>::new(ctx);
        let result = admin.update().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn destroy(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Counted, CountedAdmin>::new(ctx);
        let result = admin.destroy().await;
        self.ctx = Some(admin.into_context());
        result
    }
}

fn counted_table() -> TableSchema {
    let mut table = TableSchema::new("counted");
    for meta in Counted::FIELDS {
        table.push(Column {
            name: meta.name.to_string(),
            kind: meta.kind,
            nullable: meta.nullable,
            primary_key: meta.primary_key,
            limit: None,
        });
    }
    table
}

async fn guarded_app() -> Application {
    let mut app = Application::new("guarded-admin");
    app.database()
        .adapter()
        .ensure_table(&counted_table())
        .await
        .unwrap();
    app.routes().namespace("admin", |routes| {
        routes.resources::<Guarded>("counted");
    });
    app
}

#[tokio::test]
async fn the_guard_refuses_before_the_admin_and_uses_the_error_page() {
    let app = guarded_app().await;
    // One test owns the counter, so the parallel suite cannot race it.
    QUERIES.store(0, Ordering::SeqCst);

    let refused = get(&app, "/admin/counted").await;
    assert_eq!(refused.status, Status::FORBIDDEN);
    let html = refused.body_string();
    assert!(
        !html.contains("admin-header"),
        "a refused request gets the framework error page, not the admin: {html}"
    );
    assert_eq!(
        QUERIES.load(Ordering::SeqCst),
        0,
        "the guard refused before the admin queried the database"
    );

    let allowed = app
        .call(Request::get("/admin/counted").header("x-admin", "1"))
        .await;
    assert_eq!(allowed.status, Status::OK, "{}", allowed.body_string());
    let html = allowed.body_string();
    assert!(html.contains("admin-header"), "the admin layout: {html}");
    assert!(
        QUERIES.load(Ordering::SeqCst) > 0,
        "the action queried after the guard passed"
    );
}

#[tokio::test]
async fn a_failed_action_renders_the_admin_layout_only_after_the_guard_passes() {
    let app = guarded_app().await;
    let page = app
        .call(Request::get("/admin/counted/new").header("x-admin", "1"))
        .await;
    assert_eq!(page.status, Status::OK);
    let cookie = page
        .headers
        .get("set-cookie")
        .expect("the page starts a session")
        .split(';')
        .next()
        .expect("the cookie has a value")
        .to_string();
    let session = super::Session {
        cookie,
        html: page.body_string(),
    };
    let body = format!("authenticity_token={}&counted[name]=", session.token());

    let refused = app
        .call(
            Request::post("/admin/counted")
                .header("cookie", &session.cookie)
                .form(body.clone()),
        )
        .await;
    assert_eq!(refused.status, Status::FORBIDDEN);
    let refused_html = refused.body_string();
    assert!(
        !refused_html.contains("admin-header"),
        "the admin never runs without the guard: {refused_html}"
    );

    let allowed = app
        .call(
            Request::post("/admin/counted")
                .header("cookie", &session.cookie)
                .header("x-admin", "1")
                .form(body),
        )
        .await;
    assert_eq!(
        allowed.status,
        Status::UNPROCESSABLE_ENTITY,
        "{}",
        allowed.body_string()
    );
    let html = allowed.body_string();
    assert!(
        html.contains("admin-header"),
        "the admin layout renders after the guard passes: {html}"
    );
    assert!(html.contains("Name can"), "the model's message: {html}");
}
