//! The load hooks run on a load, not on construction or a direct write.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::Result;
use crate::orm::{Database, Model};

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
#[model(after_find = "mark_loaded")]
struct LoadedPost {
    id: Option<i64>,
    title: String,
    loaded: bool,
    updated_at: String,
}

impl LoadedPost {
    fn mark_loaded(&mut self) -> Result<()> {
        self.loaded = true;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
#[model(after_find = "mark_found", after_initialize = "mark_initialized")]
struct InitializedPost {
    id: Option<i64>,
    title: String,
    found: bool,
    initialized: bool,
    updated_at: String,
}

impl InitializedPost {
    fn mark_found(&mut self) -> Result<()> {
        self.found = true;
        Ok(())
    }

    fn mark_initialized(&mut self) -> Result<()> {
        if !self.found {
            return Err(crate::error::Error::database(
                "after_initialize ran before after_find",
            ));
        }
        self.initialized = true;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
#[model(after_initialize = "mark_initialized_only")]
struct InitOnlyPost {
    id: Option<i64>,
    title: String,
    initialized: bool,
    reject: bool,
}

impl InitOnlyPost {
    fn mark_initialized_only(&mut self) -> Result<()> {
        if self.reject {
            return Err(crate::error::Error::database("load rejected"));
        }
        self.initialized = true;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
struct PlainPost {
    id: Option<i64>,
    title: String,
}

fn row() -> serde_json::Value {
    json!({
        "id": 7,
        "title": "Direct",
        "loaded": false,
        "updated_at": "",
    })
}

fn initialized_row() -> serde_json::Value {
    json!({
        "id": 7,
        "title": "Direct",
        "found": false,
        "initialized": false,
        "updated_at": "",
    })
}

#[tokio::test]
async fn after_find_runs_on_load_only() {
    for (name, db) in [
        ("memory", Database::memory()),
        ("sqlite", Database::sqlite_memory().unwrap()),
    ] {
        let saved = LoadedPost {
            id: None,
            title: "Hello".to_string(),
            loaded: false,
            updated_at: String::new(),
        }
        .create(&db)
        .await
        .unwrap();
        assert!(!saved.loaded, "{name}: create must not run after_find");

        let found = LoadedPost::find(&db, saved.id.unwrap()).await.unwrap();
        assert!(found.loaded, "{name}: find must run after_find");

        let all = LoadedPost::all(&db).await.unwrap();
        assert!(all[0].loaded, "{name}: all must run after_find");

        let built = LoadedPost::from_row(row()).unwrap();
        assert!(!built.loaded, "{name}: from_row is a pure codec");
        let loaded = LoadedPost::from_row_loaded(row()).unwrap();
        assert!(loaded.loaded, "{name}: from_row_loaded runs after_find");

        let (initialized, new) = LoadedPost::query(&db)
            .find_or_initialize_by("title", "New", || LoadedPost {
                id: None,
                title: String::new(),
                loaded: false,
                updated_at: String::new(),
            })
            .await
            .unwrap();
        assert!(new);
        assert!(
            !initialized.loaded,
            "{name}: find_or_initialize_by builds a record"
        );

        // A local `loaded = false` survives a direct write because the write
        // path uses the pure codec. Running the hook would set it back to true.
        let mut touched = LoadedPost::find(&db, saved.id.unwrap()).await.unwrap();
        assert!(touched.loaded);
        touched.loaded = false;
        touched.touch(&db).await.unwrap();
        assert!(!touched.loaded, "{name}: touch must not run after_find");

        let mut updated = LoadedPost::find(&db, saved.id.unwrap()).await.unwrap();
        assert!(updated.loaded);
        updated.loaded = false;
        updated
            .update_columns(&db, vec![("title", json!("Changed"))])
            .await
            .unwrap();
        assert!(
            !updated.loaded,
            "{name}: update_columns must not run after_find"
        );

        let plain = PlainPost {
            id: None,
            title: "Plain".to_string(),
        }
        .create(&db)
        .await
        .unwrap();
        let loaded = PlainPost::find(&db, plain.id.unwrap()).await.unwrap();
        assert_eq!(
            loaded.title, "Plain",
            "{name}: default after_find is a no-op"
        );
    }
}

#[tokio::test]
async fn load_hooks_run_after_find_then_after_initialize() {
    for (name, db) in [
        ("memory", Database::memory()),
        ("sqlite", Database::sqlite_memory().unwrap()),
    ] {
        let saved = InitializedPost {
            id: None,
            title: "Hello".to_string(),
            found: false,
            initialized: false,
            updated_at: String::new(),
        }
        .create(&db)
        .await
        .unwrap();
        assert!(
            !saved.found && !saved.initialized,
            "{name}: create must not run the load hooks"
        );

        let found = InitializedPost::find(&db, saved.id.unwrap()).await.unwrap();
        assert!(
            found.found && found.initialized,
            "{name}: find must run after_find then after_initialize"
        );

        let all = InitializedPost::all(&db).await.unwrap();
        assert!(
            all[0].found && all[0].initialized,
            "{name}: all must run both load hooks"
        );

        let built = InitializedPost::from_row(initialized_row()).unwrap();
        assert!(
            !built.found && !built.initialized,
            "{name}: from_row is a pure codec"
        );

        let loaded = InitializedPost::from_row_loaded(initialized_row()).unwrap();
        assert!(
            loaded.found && loaded.initialized,
            "{name}: from_row_loaded must run both load hooks"
        );

        let (initialized, new) = InitializedPost::query(&db)
            .find_or_initialize_by("title", "New", || InitializedPost {
                id: None,
                title: String::new(),
                found: false,
                initialized: false,
                updated_at: String::new(),
            })
            .await
            .unwrap();
        assert!(new);
        assert!(
            !initialized.found && !initialized.initialized,
            "{name}: a new record does not run the load hooks"
        );

        let (existing, new) = InitializedPost::query(&db)
            .find_or_initialize_by("title", "Hello", || InitializedPost {
                id: None,
                title: String::new(),
                found: false,
                initialized: false,
                updated_at: String::new(),
            })
            .await
            .unwrap();
        assert!(
            !new,
            "{name}: find_or_initialize_by must find the saved row"
        );
        assert!(
            existing.found && existing.initialized,
            "{name}: a found record runs both load hooks"
        );
    }
}

#[test]
fn after_initialize_alone_runs_and_can_stop_a_load() {
    let loaded = InitOnlyPost::from_row_loaded(json!({
        "id": 1,
        "title": "Hello",
        "initialized": false,
        "reject": false,
    }))
    .unwrap();
    assert!(
        loaded.initialized,
        "after_initialize runs without after_find"
    );

    let rejected = InitOnlyPost::from_row_loaded(json!({
        "id": 1,
        "title": "Hello",
        "initialized": false,
        "reject": true,
    }));
    assert!(
        rejected.is_err(),
        "an error in after_initialize stops the load"
    );
}
