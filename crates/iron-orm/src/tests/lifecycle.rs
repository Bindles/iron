//! after_find runs on a load only; after_initialize runs on a load and on an insert.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::Result;
use crate::{Database, Model};

#[derive(Debug, Clone, Serialize, Deserialize, iron_orm::Model)]
#[model(crate = "iron_orm", after_find = "mark_loaded")]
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

#[derive(Debug, Clone, Serialize, Deserialize, iron_orm::Model)]
#[model(
    crate = "iron_orm",
    after_find = "mark_found",
    after_initialize = "mark_initialized"
)]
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
        // A loaded row has an id; a new record has none and runs no after_find.
        if self.id.is_some() && !self.found {
            return Err(crate::Error::database(
                "after_initialize ran before after_find",
            ));
        }
        self.initialized = true;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, iron_orm::Model)]
#[model(crate = "iron_orm", after_initialize = "mark_initialized_only")]
struct InitOnlyPost {
    id: Option<i64>,
    title: String,
    initialized: bool,
    reject: bool,
}

impl InitOnlyPost {
    fn mark_initialized_only(&mut self) -> Result<()> {
        if self.reject {
            return Err(crate::Error::database("load rejected"));
        }
        self.initialized = true;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, iron_orm::Model)]
#[model(crate = "iron_orm")]
struct PlainPost {
    id: Option<i64>,
    title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, iron_orm::Model)]
#[model(
    crate = "iron_orm",
    after_find = "count_found",
    after_initialize = "count_initialized"
)]
struct CountedPost {
    id: Option<i64>,
    title: String,
    found: i64,
    initialized: i64,
}

impl CountedPost {
    fn count_found(&mut self) -> Result<()> {
        self.found += 1;
        Ok(())
    }

    fn count_initialized(&mut self) -> Result<()> {
        self.initialized += 1;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, iron_orm::Model)]
#[model(
    crate = "iron_orm",
    after_find = "mark_found",
    after_initialize = "mark_initialized"
)]
struct CountedComment {
    id: Option<i64>,
    post_id: i64,
    found: i64,
    initialized: i64,
}

impl CountedComment {
    fn mark_found(&mut self) -> Result<()> {
        if self.initialized != 0 {
            return Err(crate::Error::database(
                "after_find ran after after_initialize",
            ));
        }
        self.found += 1;
        Ok(())
    }

    fn mark_initialized(&mut self) -> Result<()> {
        // A loaded row has an id; a new record has none and runs no after_find.
        if self.id.is_some() && self.found == 0 {
            return Err(crate::Error::database(
                "after_initialize ran before after_find",
            ));
        }
        self.initialized += 1;
        Ok(())
    }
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
            !saved.found && saved.initialized,
            "{name}: create runs after_initialize, not after_find"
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

#[tokio::test]
async fn a_new_record_runs_after_initialize_once_when_saved() {
    for (name, db) in [
        ("memory", Database::memory()),
        ("sqlite", Database::sqlite_memory().unwrap()),
    ] {
        let post = CountedPost {
            id: None,
            title: "New".to_string(),
            found: 0,
            initialized: 0,
        };
        assert_eq!(
            (post.found, post.initialized),
            (0, 0),
            "{name}: a literal runs no hook"
        );

        let mut saved = post.create(&db).await.unwrap();
        assert_eq!(
            (saved.found, saved.initialized),
            (0, 1),
            "{name}: create runs after_initialize, not after_find"
        );

        saved.title = "Updated".to_string();
        saved.save(&db).await.unwrap();
        assert_eq!(
            (saved.found, saved.initialized),
            (0, 1),
            "{name}: an update does not run it again"
        );

        let loaded = CountedPost::find(&db, saved.id.unwrap()).await.unwrap();
        assert_eq!(
            (loaded.found, loaded.initialized),
            (1, 2),
            "{name}: a load adds one to each counter"
        );

        let mut manual = CountedPost {
            id: None,
            title: "Manual".to_string(),
            found: 0,
            initialized: 0,
        };
        manual.initialize_new().unwrap();
        assert_eq!(
            (manual.found, manual.initialized),
            (0, 1),
            "{name}: initialize_new also runs it before a save"
        );

        let rejected = InitOnlyPost {
            id: None,
            title: "Rejected".to_string(),
            initialized: false,
            reject: true,
        }
        .create(&db)
        .await;
        assert!(
            rejected.is_err(),
            "{name}: an insert-hook error stops the insert"
        );
        assert_eq!(
            InitOnlyPost::count(&db).await.unwrap(),
            0,
            "{name}: the rejected insert wrote no row"
        );
    }
}

#[tokio::test]
async fn load_hooks_run_on_association_loads() {
    for (name, db) in [
        ("memory", Database::memory()),
        ("sqlite", Database::sqlite_memory().unwrap()),
    ] {
        for body in 0..2 {
            let mut comment = CountedComment {
                id: None,
                post_id: 7,
                found: 0,
                initialized: 0,
            }
            .create(&db)
            .await
            .unwrap_or_else(|error| panic!("{name}: create failed: {error} for {body}"));
            // Create ran after_initialize; reset the stored counters so this
            // test measures the load alone.
            comment
                .update_columns(&db, vec![("found", json!(0)), ("initialized", json!(0))])
                .await
                .unwrap();
        }

        let children = db.has_many::<CountedComment>("post_id", 7).await.unwrap();
        assert_eq!(children.len(), 2, "{name}: both children load");
        for child in &children {
            assert_eq!(
                (child.found, child.initialized),
                (1, 1),
                "{name}: an association load runs after_find then after_initialize"
            );
        }
    }
}

#[tokio::test]
async fn a_failing_init_hook_stops_all_instead_of_returning_a_short_list() {
    for (name, db) in [
        ("memory", Database::memory()),
        ("sqlite", Database::sqlite_memory().unwrap()),
    ] {
        let good = InitOnlyPost {
            id: None,
            title: "Good".to_string(),
            initialized: false,
            reject: false,
        }
        .create(&db)
        .await
        .unwrap();
        // Save would run after_initialize and reject this row, so insert it
        // with the flag off and set it with a direct write.
        let mut bad = InitOnlyPost {
            id: None,
            title: "Bad".to_string(),
            initialized: false,
            reject: false,
        }
        .create(&db)
        .await
        .unwrap();
        bad.update_columns(&db, vec![("reject", json!(true))])
            .await
            .unwrap();

        let error = InitOnlyPost::all(&db).await.unwrap_err();
        assert!(
            format!("{error}").contains("load rejected"),
            "{name}: {error}"
        );
        assert!(
            InitOnlyPost::find(&db, bad.id.unwrap()).await.is_err(),
            "{name}: find on the rejected row is an error"
        );
        assert!(
            InitOnlyPost::find(&db, good.id.unwrap()).await.is_ok(),
            "{name}: the readable row is still readable"
        );
    }
}
