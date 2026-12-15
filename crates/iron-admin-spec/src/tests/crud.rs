//! Show, form, create, update and destroy through the real pipeline.

use super::*;
use crate::AdminController;
use iron::prelude::*;
use iron_orm::{
    Column, ColumnType, Database, FieldMeta, Model, QueryBuilder, TableSchema, Validate, Validation,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

async fn create_post(app: &Application, title: &str, body: &str) -> Post {
    let mut post = Post {
        title: title.to_string(),
        body: body.to_string(),
        ..Post::default()
    };
    post.save(app.database()).await.unwrap();
    post
}

#[tokio::test]
async fn create_writes_the_row_and_redirects_with_a_notice() {
    let app = app().await;
    let new_page = visit(&app, "/admin/posts/new").await;

    let response = submit(
        &app,
        Method::Post,
        "/admin/posts",
        &new_page,
        "posts[title]=Hello&posts[body]=World&posts[published]=1",
    )
    .await;
    assert_eq!(response.status, Status::FOUND, "{}", response.body_string());
    assert_eq!(response.location(), Some("/admin/posts"));

    let posts = Post::all(app.database()).await.unwrap();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].title, "Hello");
    assert_eq!(posts[0].body, "World");
    assert!(posts[0].published);

    let follow = app
        .call(Request::get("/admin/posts").header("cookie", &new_page.cookie))
        .await;
    assert!(
        follow.body_string().contains("Post was created."),
        "the flash is visible on the next request"
    );
}

#[tokio::test]
async fn an_invalid_create_is_a_422_that_keeps_the_typed_values() {
    let app = app().await;
    let new_page = visit(&app, "/admin/posts/new").await;

    let response = submit(
        &app,
        Method::Post,
        "/admin/posts",
        &new_page,
        "posts[title]=&posts[body]=Keep%20me",
    )
    .await;
    assert_eq!(response.status, Status::UNPROCESSABLE_ENTITY);
    let html = response.body_string();
    assert!(html.contains("Title can"), "{html}");
    assert!(html.contains("blank"), "{html}");
    assert!(
        html.contains("Keep me"),
        "the body the user typed is still there: {html}"
    );
    assert_eq!(Post::count(app.database()).await.unwrap(), 0);
}

#[tokio::test]
async fn update_changes_only_the_permitted_fields() {
    let app = app().await;
    let post = create_post(&app, "Before", "Old body").await;
    let id = post.id.unwrap();
    let created_at = post.created_at.clone();
    let edit_page = visit(&app, &format!("/admin/posts/{id}/edit")).await;

    let response = submit(
        &app,
        Method::Post,
        &format!("/admin/posts/{id}"),
        &edit_page,
        "_method=patch&posts[title]=After&posts[body]=New%20body&posts[id]=999&posts[created_at]=1999-01-01T00%3A00%3A00Z&posts[secret]=shh",
    )
    .await;
    assert_eq!(response.status, Status::FOUND, "{}", response.body_string());

    let stored = Post::find(app.database(), id).await.unwrap();
    assert_eq!(stored.title, "After");
    assert_eq!(stored.body, "New body");
    assert_eq!(stored.id, Some(id), "the read-only id is not writable");
    assert_eq!(
        stored.created_at, created_at,
        "the read-only timestamp is not writable"
    );
    assert_eq!(stored.secret, "", "the hidden field is not writable");
}

#[tokio::test]
async fn unchecking_a_boolean_clears_it() {
    let app = app().await;
    let mut post = create_post(&app, "Live", "Body").await;
    post.published = true;
    post.save(app.database()).await.unwrap();
    let id = post.id.unwrap();
    let edit_page = visit(&app, &format!("/admin/posts/{id}/edit")).await;

    let response = submit(
        &app,
        Method::Post,
        &format!("/admin/posts/{id}"),
        &edit_page,
        "_method=patch&posts[title]=Live&posts[body]=Body",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);

    let stored = Post::find(app.database(), id).await.unwrap();
    assert!(!stored.published, "the absent checkbox cleared the value");
}

#[tokio::test]
async fn a_missing_text_field_on_update_keeps_the_old_value() {
    let app = app().await;
    let post = create_post(&app, "Title", "Stored body").await;
    let id = post.id.unwrap();
    let edit_page = visit(&app, &format!("/admin/posts/{id}/edit")).await;

    let response = submit(
        &app,
        Method::Post,
        &format!("/admin/posts/{id}"),
        &edit_page,
        "_method=patch&posts[title]=Changed",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);

    let stored = Post::find(app.database(), id).await.unwrap();
    assert_eq!(stored.title, "Changed");
    assert_eq!(stored.body, "Stored body");
}

#[tokio::test]
async fn a_hidden_field_is_not_writable_from_create() {
    let app = app().await;
    let new_page = visit(&app, "/admin/posts/new").await;

    let response = submit(
        &app,
        Method::Post,
        "/admin/posts",
        &new_page,
        "posts[title]=Hi&posts[body]=There&posts[secret]=shh",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);

    let posts = Post::all(app.database()).await.unwrap();
    assert_eq!(posts[0].secret, "");
}

#[tokio::test]
async fn delete_removes_the_row_and_redirects() {
    let app = app().await;
    let post = create_post(&app, "Gone", "Body").await;
    let id = post.id.unwrap();
    let show_page = visit(&app, &format!("/admin/posts/{id}")).await;

    let response = submit(
        &app,
        Method::Post,
        &format!("/admin/posts/{id}"),
        &show_page,
        "_method=delete",
    )
    .await;
    assert_eq!(response.status, Status::FOUND, "{}", response.body_string());
    assert_eq!(response.location(), Some("/admin/posts"));
    assert_eq!(Post::count(app.database()).await.unwrap(), 0);

    let follow = app
        .call(Request::get("/admin/posts").header("cookie", &show_page.cookie))
        .await;
    assert!(
        follow.body_string().contains("Post was deleted."),
        "the deletion is announced"
    );
}

#[tokio::test]
async fn a_missing_id_is_a_404() {
    let app = app().await;
    let response = get(&app, "/admin/posts/999").await;
    assert_eq!(response.status, Status::NOT_FOUND);
}

#[tokio::test]
async fn show_and_edit_render_the_stored_row() {
    let app = app().await;
    let post = create_post(&app, "Shown", "The body").await;
    let id = post.id.unwrap();

    let show = visit(&app, &format!("/admin/posts/{id}")).await;
    assert!(show.html.contains("Shown"), "{}", show.html);
    assert!(show.html.contains("The body"));

    let edit = visit(&app, &format!("/admin/posts/{id}/edit")).await;
    assert!(edit.html.contains("value=\"Shown\""), "{}", edit.html);
    assert!(edit.html.contains("_method\" value=\"patch\""));
}

/// A model with a number, for the coercion-error regression.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Rating {
    id: Option<i64>,
    title: String,
    stars: i64,
}

impl Model for Rating {
    const COLUMNS: &'static [&'static str] = &["id", "title", "stars"];
    const FIELDS: &'static [FieldMeta] = &[
        FieldMeta {
            name: "id",
            kind: ColumnType::BigInt,
            nullable: false,
            primary_key: true,
        },
        FieldMeta {
            name: "title",
            kind: ColumnType::Text,
            nullable: false,
            primary_key: false,
        },
        FieldMeta {
            name: "stars",
            kind: ColumnType::BigInt,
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
        QueryBuilder::new(db.clone())
    }
}

impl Validate for Rating {
    fn validate(&self) -> Validation {
        Validation::new()
    }
}

struct RatingsAdmin;

impl crate::AdminResource for RatingsAdmin {
    type Model = Rating;

    fn resource_name() -> &'static str {
        "ratings"
    }
}

async fn ratings_app() -> Application {
    let mut app = Application::new("ratings-admin");
    let mut table = TableSchema::new("ratings");
    for meta in Rating::FIELDS {
        table.push(Column {
            name: meta.name.to_string(),
            kind: meta.kind,
            nullable: meta.nullable,
            primary_key: meta.primary_key,
            limit: None,
        });
    }
    app.database().adapter().ensure_table(&table).await.unwrap();
    app.routes().namespace("admin", |routes| {
        routes.resources::<AdminController<Rating, RatingsAdmin>>("ratings");
    });
    app
}

#[tokio::test]
async fn a_coercion_error_keeps_the_typed_values() {
    let app = ratings_app().await;
    let page = visit(&app, "/admin/ratings/new").await;
    let response = submit(
        &app,
        Method::Post,
        "/admin/ratings",
        &page,
        "ratings[title]=Keep%20me&ratings[stars]=abc",
    )
    .await;
    assert_eq!(
        response.status,
        Status::UNPROCESSABLE_ENTITY,
        "{}",
        response.body_string()
    );
    let html = response.body_string();
    assert!(html.contains("Keep me"), "the typed title survives: {html}");
    assert!(html.contains("is not a number"), "{html}");
    assert_eq!(Rating::count(app.database()).await.unwrap(), 0);
}
