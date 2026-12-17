//! The ORM first slice: validations, callbacks and associations proven together.

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::error::{Error, Result};
use crate::orm::{Column, ColumnType, Database, Model, TableSchema, Validate, Validation};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Article {
    id: Option<i64>,
    title: String,
    slug: String,
}

impl Model for Article {
    const COLUMNS: &'static [&'static str] = &["id", "title", "slug"];

    fn table_name() -> String {
        "articles".to_string()
    }

    fn id(&self) -> Option<i64> {
        self.id
    }

    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }

    fn from_row(row: Json) -> Result<Self> {
        serde_json::from_value(row).map_err(|err| Error::database(err.to_string()))
    }

    fn to_row(&self) -> Result<Json> {
        serde_json::to_value(self).map_err(|err| Error::database(err.to_string()))
    }

    fn before_save(&mut self) -> Result<()> {
        if self.slug.is_empty() && !self.title.trim().is_empty() {
            self.slug = self.title.trim().to_ascii_lowercase().replace(' ', "-");
        }
        Ok(())
    }
}

impl Validate for Article {
    fn validate(&self) -> Validation {
        Validation::new()
            .presence("title", &self.title)
            .length_max("title", &self.title, 40)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Note {
    id: Option<i64>,
    article_id: i64,
    body: String,
}

impl Model for Note {
    const COLUMNS: &'static [&'static str] = &["id", "article_id", "body"];

    fn table_name() -> String {
        "notes".to_string()
    }

    fn id(&self) -> Option<i64> {
        self.id
    }

    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }

    fn from_row(row: Json) -> Result<Self> {
        serde_json::from_value(row).map_err(|err| Error::database(err.to_string()))
    }

    fn to_row(&self) -> Result<Json> {
        serde_json::to_value(self).map_err(|err| Error::database(err.to_string()))
    }
}

fn articles_schema() -> TableSchema {
    let mut schema = TableSchema::new("articles");
    schema.push(Column {
        name: "id".to_string(),
        kind: ColumnType::BigInt,
        nullable: false,
        primary_key: true,
        limit: None,
    });
    schema.push(Column {
        name: "title".to_string(),
        kind: ColumnType::Text,
        nullable: false,
        primary_key: false,
        limit: None,
    });
    schema.push(Column {
        name: "slug".to_string(),
        kind: ColumnType::Text,
        nullable: false,
        primary_key: false,
        limit: None,
    });
    schema
}

fn notes_schema() -> TableSchema {
    let mut schema = TableSchema::new("notes");
    schema.push(Column {
        name: "id".to_string(),
        kind: ColumnType::BigInt,
        nullable: false,
        primary_key: true,
        limit: None,
    });
    schema.push(Column {
        name: "article_id".to_string(),
        kind: ColumnType::BigInt,
        nullable: false,
        primary_key: false,
        limit: None,
    });
    schema.push(Column {
        name: "body".to_string(),
        kind: ColumnType::Text,
        nullable: false,
        primary_key: false,
        limit: None,
    });
    schema
}

#[tokio::test]
async fn validations_callbacks_and_associations_work_together() {
    for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
        db.adapter().ensure_table(&articles_schema()).await.unwrap();
        db.adapter().ensure_table(&notes_schema()).await.unwrap();

        let blank = Article {
            id: None,
            title: "   ".to_string(),
            slug: String::new(),
        };
        assert_eq!(blank.validate().on("title"), Some("can't be blank"));

        let too_long = Article {
            id: None,
            title: "x".repeat(41),
            slug: String::new(),
        };
        assert!(too_long
            .validate()
            .on("title")
            .unwrap()
            .contains("too long"));

        let mut article = Article {
            id: None,
            title: "Hello World".to_string(),
            slug: String::new(),
        };
        assert!(article.validate().is_empty());
        article.save(&db).await.unwrap();
        let article_id = article.id.unwrap();
        assert_eq!(article.slug, "hello-world");

        for body in ["first note", "second note"] {
            Note {
                id: None,
                article_id,
                body: body.to_string(),
            }
            .save(&db)
            .await
            .unwrap();
        }

        let notes = db.has_many::<Note>("article_id", article_id).await.unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].body, "first note");
        assert_eq!(notes[1].body, "second note");
    }
}
