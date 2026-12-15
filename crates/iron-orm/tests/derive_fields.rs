//! The derive's compile-time metadata and its crate-path option.
//!
//! This is an integration test, so it sees `iron` as an external crate, the
//! same way an application does. The alias test would not compile if the
//! derive still emitted a hard-coded `::iron` path.

extern crate iron_orm as iron_fixture;

use iron_orm::{ColumnType, FieldMeta, Model};

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, iron_orm::Model)]
#[model(crate = "iron_orm")]
struct Article {
    id: Option<i64>,
    title: String,
    body: Option<String>,
    views: i32,
    score: f64,
    published: bool,
    created_at: String,
    metadata: serde_json::Value,
}

fn field(fields: &'static [FieldMeta], name: &str) -> FieldMeta {
    *fields
        .iter()
        .find(|field| field.name == name)
        .unwrap_or_else(|| panic!("no field named {name}"))
}

#[test]
fn fields_describe_every_column() {
    assert_eq!(
        Article::COLUMNS,
        &[
            "id",
            "title",
            "body",
            "views",
            "score",
            "published",
            "created_at",
            "metadata",
        ]
    );

    let id = field(Article::FIELDS, "id");
    assert_eq!(id.kind, ColumnType::BigInt);
    assert!(id.nullable);
    assert!(id.primary_key);

    let title = field(Article::FIELDS, "title");
    assert_eq!(title.kind, ColumnType::Text);
    assert!(!title.nullable);
    assert!(!title.primary_key);

    assert_eq!(field(Article::FIELDS, "body").kind, ColumnType::Text);
    assert!(field(Article::FIELDS, "body").nullable);
    assert_eq!(field(Article::FIELDS, "views").kind, ColumnType::Integer);
    assert_eq!(field(Article::FIELDS, "score").kind, ColumnType::Float);
    assert_eq!(
        field(Article::FIELDS, "published").kind,
        ColumnType::Boolean
    );
    assert_eq!(
        field(Article::FIELDS, "created_at").kind,
        ColumnType::Timestamp
    );
    assert_eq!(field(Article::FIELDS, "metadata").kind, ColumnType::Json);
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, iron_orm::Model)]
#[model(crate = "iron_fixture", table = "aliases")]
struct Aliased {
    id: Option<i64>,
    name: String,
}

#[test]
fn a_crate_option_changes_every_emitted_path() {
    assert_eq!(Aliased::table_name(), "aliases");
    assert_eq!(field(Aliased::FIELDS, "name").kind, ColumnType::Text);
    assert_eq!(
        <Aliased as Model>::COLUMNS,
        &["id".to_string(), "name".to_string()]
    );
}
