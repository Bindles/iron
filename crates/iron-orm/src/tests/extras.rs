//! The scorecard's "power" tests: bulk writes, projections, distinct,
//! aggregates pushed into SQL, `sole`, `create_or_find_by`, `touch`,
//! `update_columns`, validations and native transactions.
//!
//! Each test runs on the in-memory adapter and SQLite where both can answer,
//! so a SQL-only feature is not silently different from the portable path.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map as JsonMap, Value as Json};

use crate::error::{Error, Result};
use crate::orm::{Column, ColumnType, Database, Model, TableSchema, Tracked, Validation};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Extra {
    id: Option<i64>,
    title: String,
    views: i64,
    published: bool,
    updated_at: String,
}

impl Model for Extra {
    const COLUMNS: &'static [&'static str] = &["id", "title", "views", "published", "updated_at"];

    fn table_name() -> String {
        "extras".to_string()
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

    fn set_timestamps(&mut self, _created: &str, updated: &str) {
        if !updated.is_empty() {
            self.updated_at = updated.to_string();
        }
    }
}

impl Extra {
    fn new(title: &str, views: i64, published: bool) -> Extra {
        Extra {
            id: None,
            title: title.to_string(),
            views,
            published,
            updated_at: String::new(),
        }
    }
}

fn row(pairs: Json) -> JsonMap<String, Json> {
    pairs.as_object().expect("object").clone()
}

async fn databases() -> Vec<(&'static str, Database)> {
    vec![
        ("memory", Database::memory()),
        (
            "sqlite",
            Database::sqlite_memory().expect("in-memory sqlite"),
        ),
    ]
}

#[tokio::test]
async fn bulk_writes_insert_and_upsert_on_both_adapters() {
    for (name, db) in databases().await {
        let inserted = Extra::query(&db)
            .insert_all(vec![
                row(json!({"title": "One", "views": 1, "published": true, "updated_at": "seed"})),
                row(json!({"title": "Two", "views": 2, "published": false, "updated_at": "seed"})),
            ])
            .await
            .unwrap();
        assert_eq!(inserted, 2, "{name}");
        assert_eq!(Extra::count(&db).await.unwrap(), 2, "{name}");

        // A single statement needs one column list for every row.
        let mixed = Extra::query(&db)
            .insert_all(vec![
                row(json!({"title": "Three", "views": 3, "published": true, "updated_at": "seed"})),
                row(json!({"title": "Four"})),
            ])
            .await;
        assert!(mixed.is_err(), "{name} accepted mixed columns");

        let unknown = Extra::query(&db)
            .insert_all(vec![row(json!({"nope": 1}))])
            .await;
        assert!(unknown.is_err(), "{name} accepted an unknown column");

        let upserted = Extra::query(&db)
            .upsert_all(vec![
                row(json!({"id": 1, "title": "One edited", "views": 9, "published": true, "updated_at": "upsert"})),
                row(json!({"id": 3, "title": "Three", "views": 3, "published": true, "updated_at": "upsert"})),
            ])
            .await
            .unwrap();
        assert_eq!(upserted, 2, "{name}");
        assert_eq!(Extra::count(&db).await.unwrap(), 3, "{name}");
        let first = Extra::find(&db, 1).await.unwrap();
        assert_eq!(first.title, "One edited", "{name}");
        assert_eq!(first.views, 9, "{name}");

        let missing_id = Extra::query(&db)
            .upsert_all(vec![row(json!({"title": "No id", "updated_at": "x"}))])
            .await;
        assert!(missing_id.is_err(), "{name} upserted without an id");
    }
}

#[tokio::test]
async fn projections_distinct_and_aggregates_agree() {
    for (name, db) in databases().await {
        for (title, views, published) in [("A", 10, true), ("B", 5, true), ("C", 5, false)] {
            Extra::new(title, views, published).save(&db).await.unwrap();
        }

        let pairs = Extra::query(&db)
            .order_asc("id")
            .pluck_many(&["id", "title"])
            .await
            .unwrap();
        assert_eq!(pairs.len(), 3, "{name}");
        assert_eq!(pairs[0], vec![json!(1), json!("A")], "{name}");

        let mut values: Vec<i64> = Extra::query(&db)
            .order_asc("id")
            .pluck("views")
            .await
            .unwrap()
            .into_iter()
            .map(|value| value.as_i64().unwrap())
            .collect();
        values.sort();
        assert_eq!(values, vec![5, 5, 10], "{name}");

        let mut distinct: Vec<i64> = Extra::query(&db)
            .distinct()
            .pluck("views")
            .await
            .unwrap()
            .into_iter()
            .map(|value| value.as_i64().unwrap())
            .collect();
        distinct.sort();
        assert_eq!(distinct, vec![5, 10], "{name}");

        assert_eq!(
            Extra::query(&db)
                .where_eq("published", true)
                .distinct()
                .count()
                .await
                .unwrap(),
            2,
            "{name}"
        );
        assert_eq!(
            Extra::query(&db).distinct().count().await.unwrap(),
            3,
            "{name}"
        );

        assert_eq!(
            Extra::query(&db).sum("views").await.unwrap(),
            json!(20),
            "{name}"
        );
        assert_eq!(
            Extra::query(&db)
                .where_eq("published", false)
                .sum("views")
                .await
                .unwrap(),
            json!(5),
            "{name}"
        );
        assert_eq!(
            Extra::query(&db).average("views").await.unwrap().unwrap(),
            20.0 / 3.0,
            "{name}"
        );
        assert_eq!(
            Extra::query(&db).minimum("views").await.unwrap(),
            Some(json!(5)),
            "{name}"
        );
        assert_eq!(
            Extra::query(&db).maximum("views").await.unwrap(),
            Some(json!(10)),
            "{name}"
        );
        // A limit selects the rows an aggregate sees, and the order decides
        // which rows those are, on both paths.
        assert_eq!(
            Extra::query(&db)
                .order_asc("id")
                .limit(1)
                .sum("views")
                .await
                .unwrap(),
            json!(10),
            "{name}"
        );
        assert_eq!(
            Extra::query(&db)
                .order_desc("id")
                .limit(1)
                .sum("views")
                .await
                .unwrap(),
            json!(5),
            "{name}"
        );
        assert!(Extra::query(&db).pluck_many(&[]).await.is_err(), "{name}");
        assert!(
            Extra::query(&db).pluck_many(&["nope"]).await.is_err(),
            "{name}"
        );
    }
}

#[tokio::test]
async fn sole_requires_exactly_one_row() {
    let db = Database::memory();
    assert_eq!(
        Extra::query(&db).sole().await.unwrap_err().status(),
        crate::http::Status::NOT_FOUND
    );

    Extra::new("one", 0, true).save(&db).await.unwrap();
    assert_eq!(Extra::query(&db).sole().await.unwrap().title, "one");
    assert_eq!(
        Extra::query(&db)
            .find_sole_by("title", "one")
            .await
            .unwrap()
            .title,
        "one"
    );

    Extra::new("two", 0, true).save(&db).await.unwrap();
    assert_eq!(
        Extra::query(&db).sole().await.unwrap_err().status(),
        crate::http::Status::CONFLICT
    );
    assert_eq!(
        Extra::query(&db)
            .find_sole_by("title", "two")
            .await
            .unwrap()
            .title,
        "two"
    );
}

#[tokio::test]
async fn create_or_find_by_inserts_then_reads_a_unique_conflict() {
    let db = Database::sqlite_memory().unwrap();
    Extra::new("Seed", 0, true).save(&db).await.unwrap();
    db.adapter()
        .create_index(
            "extras",
            &crate::orm::Index {
                name: "index_extras_on_title".to_string(),
                columns: vec!["title".to_string()],
                unique: true,
            },
        )
        .await
        .unwrap();

    let build = || Extra::new("Only", 0, true);
    let first = Extra::query(&db)
        .create_or_find_by("title", "Only", build)
        .await
        .unwrap();
    assert_eq!(first.title, "Only");
    assert_eq!(Extra::count(&db).await.unwrap(), 2);

    let second = Extra::query(&db)
        .create_or_find_by("title", "Only", build)
        .await
        .unwrap();
    assert_eq!(second.id, first.id);
    assert_eq!(Extra::count(&db).await.unwrap(), 2);
}

#[tokio::test]
async fn touch_and_update_columns_write_only_what_they_name() {
    let db = Database::sqlite_memory().unwrap();
    let mut extra = Extra::new("Saved", 1, true);
    extra.updated_at = "old".to_string();
    extra.save(&db).await.unwrap();

    extra.touch(&db).await.unwrap();
    assert_ne!(extra.updated_at, "old");
    let touched = extra.updated_at.clone();
    let stored = Extra::find(&db, 1).await.unwrap();
    assert_eq!(stored.updated_at, touched);

    // A local edit that is not named stays local and is not written. The
    // local updated_at is not named either, so storage keeps the touch.
    extra.title = "local edit".to_string();
    extra.updated_at = "old again".to_string();
    extra
        .update_columns(&db, vec![("views", json!(42))])
        .await
        .unwrap();
    assert_eq!(extra.title, "local edit");
    assert_eq!(extra.views, 42);
    assert_eq!(extra.updated_at, "old again");
    let stored = Extra::find(&db, 1).await.unwrap();
    assert_eq!(stored.title, "Saved");
    assert_eq!(stored.views, 42);
    assert_eq!(stored.updated_at, touched);

    assert!(extra
        .update_columns(&db, vec![("id", json!(2))])
        .await
        .is_err());
    assert!(extra
        .update_columns(&db, vec![("nope", json!(1))])
        .await
        .is_err());

    let mut unsaved = Extra::new("fresh", 0, true);
    assert!(unsaved.touch(&db).await.is_err());
    assert!(unsaved
        .update_columns(&db, vec![("views", json!(1))])
        .await
        .is_err());
}

#[tokio::test]
async fn native_transactions_roll_back_commit_and_nest() {
    let db = Database::sqlite_memory().unwrap();
    assert!(db.adapter().supports_transactions());
    assert!(!Database::memory().adapter().supports_transactions());

    let failed: Result<()> = db
        .transaction(|db| async move {
            Extra::new("rolled back", 0, true).save(&db).await?;
            Err(Error::database("stop"))
        })
        .await;
    assert!(failed.is_err());
    assert_eq!(Extra::count(&db).await.unwrap(), 0);

    db.transaction(|db| async move {
        Extra::new("outer one", 0, true).save(&db).await?;
        let inner: Result<()> = db
            .transaction(|db| async move {
                Extra::new("inner rolled back", 0, true).save(&db).await?;
                Err(Error::database("stop inner"))
            })
            .await;
        assert!(inner.is_err());
        Extra::new("outer two", 0, true).save(&db).await?;
        Ok(())
    })
    .await
    .unwrap();
    let titles = Extra::query(&db).pluck("title").await.unwrap();
    assert_eq!(titles, vec![json!("outer one"), json!("outer two")]);

    db.transaction(|db| async move {
        Extra::new("committed", 0, true).save(&db).await?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(Extra::count(&db).await.unwrap(), 3);
}

#[tokio::test]
async fn crud_smoke_covers_create_read_update_destroy_and_bulk() {
    let db = Database::sqlite_memory().unwrap();
    let mut extra = Extra::new("One", 1, true);
    extra.save(&db).await.unwrap();
    assert_eq!(
        Extra::find(&db, extra.id.unwrap()).await.unwrap().title,
        "One"
    );

    extra.title = "Two".to_string();
    extra.save(&db).await.unwrap();
    assert_eq!(Extra::find(&db, 1).await.unwrap().title, "Two");

    assert_eq!(
        Extra::query(&db)
            .where_eq("id", 1)
            .delete_all()
            .await
            .unwrap(),
        1
    );
    assert_eq!(Extra::count(&db).await.unwrap(), 0);

    for index in 0..3 {
        Extra::new(&format!("bulk {index}"), 0, false)
            .save(&db)
            .await
            .unwrap();
    }
    let mut changes = JsonMap::new();
    changes.insert("published".to_string(), json!(true));
    assert_eq!(Extra::query(&db).update_all(changes).await.unwrap(), 3);
    assert_eq!(
        Extra::query(&db)
            .where_eq("published", true)
            .count()
            .await
            .unwrap(),
        3
    );
}

#[tokio::test]
async fn any_none_find_or_initialize_and_batches_work() {
    let db = Database::sqlite_memory().unwrap();
    assert!(!Extra::query(&db).any().await.unwrap());
    assert!(Extra::query(&db).none().await.unwrap());

    let (new, created) = Extra::query(&db)
        .find_or_initialize_by("title", "Fresh", || Extra::new("", 3, true))
        .await
        .unwrap();
    assert!(created);
    assert_eq!(new.title, "Fresh");
    assert_eq!(Extra::count(&db).await.unwrap(), 0);
    new.create(&db).await.unwrap();

    let (found, created) = Extra::query(&db)
        .find_or_initialize_by("title", "Fresh", || Extra::new("", 3, true))
        .await
        .unwrap();
    assert!(!created);
    assert_eq!(found.id, Some(1));
    assert!(Extra::query(&db).any().await.unwrap());
    assert!(!Extra::query(&db).none().await.unwrap());

    for index in 0..4 {
        Extra::new(&format!("batch {index}"), index, true)
            .save(&db)
            .await
            .unwrap();
    }
    let mut sizes = Vec::new();
    let mut ids = Vec::new();
    Extra::query(&db)
        .in_batches(2, |batch| {
            sizes.push(batch.len());
            ids.extend(batch.iter().filter_map(|extra| extra.id));
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(sizes, vec![2, 2, 1]);
    assert_eq!(ids, vec![1, 2, 3, 4, 5]);

    let mut each = 0;
    Extra::query(&db)
        .find_each(2, |_extra| {
            each += 1;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(each, 5);
    assert!(Extra::query(&db).in_batches(0, |_| Ok(())).await.is_err());
}

#[tokio::test]
async fn attribute_was_and_restore_attributes_follow_the_baseline() {
    let db = Database::memory();
    let saved = Extra::new("Saved", 1, true);
    saved.clone().create(&db).await.unwrap();
    let mut tracked = Tracked::new(saved).unwrap();
    tracked.model_mut().title = "Edited".to_string();
    tracked.model_mut().views = 9;

    assert_eq!(
        tracked.attribute_was("title").unwrap(),
        Some(json!("Saved"))
    );
    assert_eq!(tracked.attribute_was("views").unwrap(), Some(json!(1)));
    assert_eq!(
        tracked.attribute_was("published").unwrap(),
        Some(json!(true))
    );
    assert_eq!(tracked.attribute_was("nope").unwrap(), None);

    tracked.restore_attributes().unwrap();
    assert_eq!(tracked.model().title, "Saved");
    assert_eq!(tracked.model().views, 1);
    assert!(!tracked.is_changed().unwrap());
}

#[tokio::test]
async fn bulk_writes_are_atomic_across_chunks() {
    let db = Database::sqlite_memory().unwrap();
    Extra::new("seed", 0, true).save(&db).await.unwrap();
    Extra::query(&db).delete_all().await.unwrap();
    db.adapter()
        .create_index(
            "extras",
            &crate::orm::Index {
                name: "index_extras_on_title_unique".to_string(),
                columns: vec!["title".to_string()],
                unique: true,
            },
        )
        .await
        .unwrap();

    // Four columns means 225 rows per statement, so 1,000 rows are five
    // chunks and the duplicate is in the third one.
    let mut rows = Vec::new();
    for index in 0..1_000 {
        let title = if index == 0 || index == 500 {
            "duplicate".to_string()
        } else {
            format!("row {index}")
        };
        rows.push(row(json!({
            "title": title,
            "views": index,
            "published": true,
            "updated_at": "seed",
        })));
    }
    let error = Extra::query(&db).insert_all(rows).await.unwrap_err();
    assert!(error.is_unique_violation(), "{error}");
    assert_eq!(Extra::count(&db).await.unwrap(), 0);

    let filtered = Extra::query(&db)
        .where_eq("published", true)
        .insert_all(vec![row(json!({
            "title": "x",
            "views": 1,
            "published": true,
            "updated_at": "seed",
        }))])
        .await;
    assert!(filtered.is_err(), "a filtered bulk write must be refused");
}

#[tokio::test]
async fn failed_direct_writes_leave_the_model_alone() {
    let db = Database::sqlite_memory().unwrap();
    let mut extra = Extra::new("Gone", 0, true);
    extra.updated_at = "old".to_string();
    extra.save(&db).await.unwrap();
    Extra::query(&db).delete_all().await.unwrap();

    let before = extra.clone();
    assert!(extra.touch(&db).await.is_err());
    assert_eq!(extra, before);

    let mut first = Extra::new("First", 0, true);
    first.save(&db).await.unwrap();
    let mut second = Extra::new("Second", 1, true);
    second.save(&db).await.unwrap();
    db.adapter()
        .create_index(
            "extras",
            &crate::orm::Index {
                name: "index_extras_on_title_unique".to_string(),
                columns: vec!["title".to_string()],
                unique: true,
            },
        )
        .await
        .unwrap();

    let before = second.clone();
    assert!(second
        .update_columns(&db, vec![("title", json!("First"))])
        .await
        .is_err());
    assert_eq!(second, before);
}

#[tokio::test]
async fn a_cancelled_transaction_leaves_the_connection_usable() {
    use std::time::Duration;

    let db = Database::sqlite_memory().unwrap();
    let timed_out = tokio::time::timeout(
        Duration::from_millis(50),
        db.transaction(|db| async move {
            Extra::new("cancelled", 0, true).save(&db).await?;
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(())
        }),
    )
    .await;
    assert!(timed_out.is_err());
    assert_eq!(Extra::count(&db).await.unwrap(), 0);

    db.transaction(|db| async move {
        Extra::new("after", 0, true).save(&db).await?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(Extra::count(&db).await.unwrap(), 1);
}

#[tokio::test]
async fn find_or_initialize_by_coerces_the_lookup_value() {
    let mut schema = TableSchema::new("extras");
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
        name: "views".to_string(),
        kind: ColumnType::Integer,
        nullable: false,
        primary_key: false,
        limit: None,
    });
    schema.push(Column {
        name: "published".to_string(),
        kind: ColumnType::Boolean,
        nullable: false,
        primary_key: false,
        limit: None,
    });
    schema.push(Column {
        name: "updated_at".to_string(),
        kind: ColumnType::Text,
        nullable: false,
        primary_key: false,
        limit: None,
    });

    for (name, db) in databases().await {
        db.adapter().ensure_table(&schema).await.unwrap();
        Extra::new("Five", 5, true).save(&db).await.unwrap();
        let (found, created) = Extra::query(&db)
            .find_or_initialize_by("views", "5", || Extra::new("", 0, true))
            .await
            .unwrap();
        assert!(!created, "{name}");
        assert_eq!(found.views, 5, "{name}");
    }
}

#[tokio::test]
async fn create_or_find_by_does_not_mask_a_hook_error() {
    let db = Database::sqlite_memory().unwrap();
    Guarded::query(&db)
        .insert_all(vec![row(json!({"title": "Taken"}))])
        .await
        .unwrap();

    let error = Guarded::query(&db)
        .create_or_find_by("title", "Taken", || Guarded {
            id: None,
            title: "Taken".to_string(),
        })
        .await
        .unwrap_err();
    assert!(error.message().contains("hook stopped the save"), "{error}");
    assert_eq!(Guarded::count(&db).await.unwrap(), 1);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Guarded {
    id: Option<i64>,
    title: String,
}

impl Model for Guarded {
    const COLUMNS: &'static [&'static str] = &["id", "title"];

    fn table_name() -> String {
        "guardeds".to_string()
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
        Err(Error::database("hook stopped the save"))
    }
}

#[tokio::test]
async fn aggregates_cover_text_columns() {
    for (name, db) in databases().await {
        for title in ["A", "M", "Z"] {
            Extra::new(title, 1, true).save(&db).await.unwrap();
        }

        assert_eq!(
            Extra::query(&db).minimum("title").await.unwrap(),
            Some(json!("A")),
            "{name}"
        );
        assert_eq!(
            Extra::query(&db).maximum("title").await.unwrap(),
            Some(json!("Z")),
            "{name}"
        );

        // Sum and average keep the numeric rule.
        assert!(Extra::query(&db).sum("title").await.is_err(), "{name}");
        assert!(Extra::query(&db).average("title").await.is_err(), "{name}");
    }
}

#[tokio::test]
async fn absence_and_acceptance_join_the_validation_set() {
    let errors = Validation::new()
        .absence("discount", "10")
        .acceptance("terms", false);
    assert_eq!(errors.on("discount"), Some("must be blank"));
    assert_eq!(errors.on("terms"), Some("must be accepted"));

    let clean = Validation::new()
        .absence("discount", " ")
        .acceptance("terms", true);
    assert!(clean.is_empty());
}
