//! Shared fixtures for the Iron adapter's tests.

mod index;

use iron::prelude::*;
use iron_orm::{Column, TableSchema};
use serde::{Deserialize, Serialize};

use crate::field::Field;
use crate::{AdminController, AdminResource};

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron_orm::Model)]
#[model(crate = "iron_orm")]
pub struct Post {
    pub id: Option<i64>,
    pub title: String,
    pub body: String,
    pub published: bool,
    pub created_at: String,
    pub updated_at: String,
}

impl iron_orm::Validate for Post {
    fn validate(&self) -> iron_orm::Validation {
        iron_orm::Validation::new()
            .presence("title", &self.title)
            .presence("body", &self.body)
    }
}

pub struct PostsAdmin;

impl AdminResource for PostsAdmin {
    type Model = Post;

    fn resource_name() -> &'static str {
        "posts"
    }

    fn fields() -> Vec<Field> {
        vec![
            Field::new("title").searchable().sortable(),
            Field::textarea("body").searchable(),
            Field::boolean("published"),
        ]
    }

    fn search_fields() -> Vec<&'static str> {
        vec!["title", "body"]
    }

    fn per_page() -> u32 {
        10
    }
}

/// The table the test app runs on: exactly the model's declaration.
pub fn table() -> TableSchema {
    let mut table = TableSchema::new("posts");
    for meta in Post::FIELDS {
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

pub async fn app() -> Application {
    let mut app = Application::new("admin-tests");
    app.database()
        .adapter()
        .ensure_table(&table())
        .await
        .expect("the test table is created");
    app.routes().namespace("admin", |routes| {
        routes.resources::<AdminController<Post, PostsAdmin>>("posts");
    });
    app
}

pub async fn seed(app: &Application, count: usize) {
    for index in 1..=count {
        let mut post = Post {
            title: format!("Post {index:02}"),
            body: format!("Body {index}"),
            published: index % 2 == 0,
            ..Post::default()
        };
        post.save(app.database()).await.expect("the seed row saves");
    }
}

pub async fn get(app: &Application, path: &str) -> Response {
    app.call(Request::get(path)).await
}
