//! Falsifier tests for the promise ledger's P2 and P3.
//!
//! P2 says `save` writes but never validates. P3 says building or dropping a
//! query touches no storage; only awaiting an execution point does. These
//! tests observe both claims instead of leaving them to a source reading.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::error::{Error, Result};
use crate::orm::testing::{seed, CountingAdapter, Post};
use crate::orm::{Database, Model, Validate, Validation};

/// Set by the test-only `Validate` impl below. It is the observation P2's
/// falsifier needs: if `save` decides to validate, this becomes true.
///
/// The model is private to this test, so no other test can validate it and
/// race this flag.
static VALIDATED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UnvalidatedPost {
    id: Option<i64>,
    title: String,
}

impl UnvalidatedPost {
    fn new(title: &str) -> UnvalidatedPost {
        UnvalidatedPost {
            id: None,
            title: title.to_string(),
        }
    }
}

impl Model for UnvalidatedPost {
    const COLUMNS: &'static [&'static str] = &["id", "title"];

    fn table_name() -> String {
        "unvalidated_posts".to_string()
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

impl Validate for UnvalidatedPost {
    fn validate(&self) -> Validation {
        VALIDATED.store(true, Ordering::SeqCst);
        Validation::new().presence("title", &self.title)
    }
}

#[tokio::test]
async fn save_writes_a_row_that_validation_would_reject() {
    VALIDATED.store(false, Ordering::SeqCst);
    let db = Database::memory();
    let mut post = UnvalidatedPost::new("");

    post.save(&db).await.unwrap();

    // The row exists even though the model's own validation rejects it. A
    // `save` that starts validating would leave the recorder true here.
    assert_eq!(UnvalidatedPost::count(&db).await.unwrap(), 1);
    assert!(
        !VALIDATED.load(Ordering::SeqCst),
        "save called validate; P2 is false"
    );

    // The validation is real, and it is the caller's separate call.
    let errors = post.validate();
    assert_eq!(errors.on("title"), Some("can't be blank"));
    assert!(
        VALIDATED.load(Ordering::SeqCst),
        "the test's validate did not run"
    );
}

#[tokio::test]
async fn a_query_executes_only_when_awaited() {
    let counting = Arc::new(CountingAdapter::new());
    let db = Database::with_adapter(counting.clone());
    seed(&db).await;

    let before = counting.selects();
    let query = Post::query(&db).where_eq("title", "first");
    assert_eq!(counting.selects(), before, "building a query selected rows");

    drop(query);
    assert_eq!(counting.selects(), before, "dropping a query selected rows");

    let rows = Post::query(&db)
        .where_eq("title", "first")
        .all()
        .await
        .unwrap();
    assert_eq!(
        counting.selects(),
        before + 1,
        "awaiting `all` did not select exactly once"
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "first");

    let before_first = counting.selects();
    let query = Post::query(&db).where_eq("title", "first");
    drop(query);
    assert_eq!(
        counting.selects(),
        before_first,
        "dropping a `first` query selected rows"
    );
    let first = Post::query(&db)
        .where_eq("title", "first")
        .first()
        .await
        .unwrap();
    assert_eq!(
        counting.selects(),
        before_first + 1,
        "awaiting `first` did not select exactly once"
    );
    assert_eq!(first.unwrap().title, "first");

    let before_count = counting.counts();
    let query = Post::query(&db).where_eq("title", "first");
    drop(query);
    assert_eq!(
        counting.counts(),
        before_count,
        "dropping a `count` query counted rows"
    );
    let count = Post::query(&db)
        .where_eq("title", "first")
        .count()
        .await
        .unwrap();
    assert_eq!(
        counting.counts(),
        before_count + 1,
        "awaiting `count` did not count exactly once"
    );
    assert_eq!(count, 1);
}
