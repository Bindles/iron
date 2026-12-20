//! Direct proof for ORM constraints and callbacks (A2-11): validation
//! contexts, scoped uniqueness validation and transaction outcome callbacks
//! on both the in-memory adapter and SQLite.

use std::sync::Mutex;

use iron::orm::{Database, Model, Validate, Validation, ValidationContext};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

fn databases() -> Vec<(&'static str, Database)> {
    vec![
        ("memory", Database::memory()),
        (
            "sqlite",
            Database::sqlite_memory().expect("in-memory sqlite"),
        ),
    ]
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
struct Account {
    id: Option<i64>,
    tenant_id: i64,
    email: String,
    slug: String,
    password: String,
    title: String,
    published_at: String,
}

impl Validate for Account {
    fn validate(&self) -> Validation {
        Validation::new()
            .presence("email", &self.email)
            .presence("slug", &self.slug)
    }

    fn validate_in(&self, context: ValidationContext) -> Validation {
        match context {
            ValidationContext::Create => self.validate().presence("password", &self.password),
            ValidationContext::Update => self.validate().presence("title", &self.title),
            ValidationContext::Custom("publish") => {
                self.validate().presence("published_at", &self.published_at)
            }
            ValidationContext::Custom(_) => self.validate(),
        }
    }
}

fn account(tenant_id: i64, slug: &str) -> Account {
    Account {
        id: None,
        tenant_id,
        email: format!("{slug}@{tenant_id}.example.com"),
        slug: slug.to_string(),
        password: "correct horse battery staple".to_string(),
        title: "Hello".to_string(),
        published_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

#[test]
fn validation_contexts_select_the_matching_rules() {
    let blank = Account::default();
    let plain = blank.validate();
    assert_eq!(plain.on("email"), Some("can't be blank"));
    assert_eq!(plain.on("slug"), Some("can't be blank"));
    assert_eq!(plain.on("password"), None);
    assert_eq!(plain.on("title"), None);
    assert_eq!(plain.on("published_at"), None);

    let create = blank.validate_create();
    assert_eq!(create.on("email"), Some("can't be blank"));
    assert_eq!(create.on("password"), Some("can't be blank"));
    assert_eq!(create.on("title"), None);
    assert_eq!(create.on("published_at"), None);

    let update = blank.validate_update();
    assert_eq!(update.on("email"), Some("can't be blank"));
    assert_eq!(update.on("title"), Some("can't be blank"));
    assert_eq!(update.on("password"), None);
    assert_eq!(update.on("published_at"), None);

    let publish = blank.validate_in(ValidationContext::Custom("publish"));
    assert_eq!(publish.on("published_at"), Some("can't be blank"));
    assert_eq!(publish.on("email"), Some("can't be blank"));
    assert_eq!(publish.on("password"), None);
    assert_eq!(publish.on("title"), None);

    let named = blank.validate_in(ValidationContext::parse("archive"));
    assert_eq!(named.len(), 2);
    assert_eq!(named.on("email"), Some("can't be blank"));
    assert_eq!(named.on("slug"), Some("can't be blank"));

    let complete = account(1, "welcome");
    assert!(complete.validate().is_empty());
    assert!(complete.validate_create().is_empty());
    assert!(complete.validate_update().is_empty());
    assert!(complete
        .validate_in(ValidationContext::Custom("publish"))
        .is_empty());
}

#[tokio::test]
async fn uniqueness_is_scoped_and_excludes_the_record_being_updated() {
    for (label, db) in databases() {
        // A table that does not exist has no conflicting rows.
        assert!(
            db.validate_uniqueness::<Account>("slug", "welcome")
                .scoped_by("tenant_id", 1)
                .validate()
                .await
                .unwrap()
                .is_empty(),
            "{label}: missing table should validate"
        );

        let mut first = account(1, "welcome");
        first.save(&db).await.unwrap();
        let first_id = first.id.expect("insert assigned an id");

        let duplicate = db
            .validate_uniqueness::<Account>("slug", "welcome")
            .scoped_by("tenant_id", 1)
            .validate()
            .await
            .unwrap();
        assert_eq!(
            duplicate.on("slug"),
            Some("has already been taken"),
            "{label}: duplicate in the same tenant must fail"
        );

        let other_tenant = db
            .validate_uniqueness::<Account>("slug", "welcome")
            .scoped_by("tenant_id", 2)
            .validate()
            .await
            .unwrap();
        assert!(
            other_tenant.is_empty(),
            "{label}: the same slug in another tenant must pass"
        );

        let other_slug = db
            .validate_uniqueness::<Account>("slug", "different")
            .scoped_by("tenant_id", 1)
            .validate()
            .await
            .unwrap();
        assert!(other_slug.is_empty(), "{label}: a new slug must pass");

        let itself = db
            .validate_uniqueness::<Account>("slug", "welcome")
            .scoped_by("tenant_id", 1)
            .except(first_id)
            .validate()
            .await
            .unwrap();
        assert!(
            itself.is_empty(),
            "{label}: a record must not conflict with itself"
        );

        let itself_optional = db
            .validate_uniqueness::<Account>("slug", "welcome")
            .scoped_by("tenant_id", 1)
            .except_id(first.id)
            .validate()
            .await
            .unwrap();
        assert!(
            itself_optional.is_empty(),
            "{label}: except_id must exclude an existing id"
        );

        // Two scope columns must both match for a conflict.
        let both_scopes = db
            .validate_uniqueness::<Account>("slug", "welcome")
            .scoped_by("tenant_id", 1)
            .scoped_by("email", "welcome@1.example.com")
            .validate()
            .await
            .unwrap();
        assert_eq!(
            both_scopes.on("slug"),
            Some("has already been taken"),
            "{label}: matching every scope must conflict"
        );

        let one_scope_differs = db
            .validate_uniqueness::<Account>("slug", "welcome")
            .scoped_by("tenant_id", 1)
            .scoped_by("email", "different@example.com")
            .validate()
            .await
            .unwrap();
        assert!(
            one_scope_differs.is_empty(),
            "{label}: a different second scope must pass"
        );

        let custom_message = db
            .validate_uniqueness::<Account>("slug", "welcome")
            .scoped_by("tenant_id", 1)
            .message("is taken")
            .validate()
            .await
            .unwrap();
        assert_eq!(custom_message.on("slug"), Some("is taken"), "{label}");

        // The database check merges with the synchronous validation result.
        let mut form = account(1, "welcome");
        form.password.clear();
        let errors = form.validate_create().merge(duplicate);
        assert_eq!(errors.on("password"), Some("can't be blank"), "{label}");
        assert_eq!(errors.on("slug"), Some("has already been taken"), "{label}");
    }
}

#[tokio::test]
async fn uniqueness_skips_null_and_refuses_unknown_columns() {
    for (label, db) in databases() {
        assert!(
            db.validate_uniqueness::<Account>("slug", Json::Null)
                .validate()
                .await
                .unwrap()
                .is_empty(),
            "{label}: a null value validates"
        );

        let unknown = db
            .validate_uniqueness::<Account>("missing", "value")
            .validate()
            .await
            .unwrap_err();
        assert!(
            unknown.message().contains("unknown column `missing`"),
            "{label}: {}",
            unknown.message()
        );

        let unknown_scope = db
            .validate_uniqueness::<Account>("slug", "value")
            .scoped_by("missing", 1)
            .validate()
            .await
            .unwrap_err();
        assert!(
            unknown_scope
                .message()
                .contains("unknown scope column `missing`"),
            "{label}: {}",
            unknown_scope.message()
        );
    }
}

/// Records emitted by `Ledger` hooks. Each test uses unique titles, so tests
/// can run in parallel and still assert on their own events.
static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn record_event(title: &str, hook: &str) {
    EVENTS.lock().unwrap().push(format!("{title}|{hook}"));
}

fn events(title: &str) -> Vec<String> {
    let prefix = format!("{title}|");
    EVENTS
        .lock()
        .unwrap()
        .iter()
        .filter(|event| event.starts_with(&prefix))
        .cloned()
        .collect()
}

fn clear_events(title: &str) {
    let prefix = format!("{title}|");
    EVENTS
        .lock()
        .unwrap()
        .retain(|event| !event.starts_with(&prefix));
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
#[model(after_commit = "record_commit", after_rollback = "record_rollback")]
struct Ledger {
    id: Option<i64>,
    title: String,
    fail_commit: bool,
}

impl Ledger {
    fn new(title: &str) -> Ledger {
        Ledger {
            id: None,
            title: title.to_string(),
            fail_commit: false,
        }
    }

    fn record_commit(&mut self) -> iron::Result<()> {
        record_event(&self.title, "after_commit");
        if self.fail_commit {
            return Err(iron::Error::database("after_commit failed"));
        }
        Ok(())
    }

    fn record_rollback(&mut self) -> iron::Result<()> {
        record_event(&self.title, "after_rollback");
        Ok(())
    }
}

#[tokio::test]
async fn after_commit_runs_after_a_save_outside_a_transaction() {
    for (label, db) in databases() {
        let title = format!("outside-{label}");
        clear_events(&title);
        let mut ledger = Ledger::new(&title);
        ledger.save(&db).await.unwrap();
        assert_eq!(
            events(&title),
            vec![format!("{title}|after_commit")],
            "{label}: outside a transaction the commit hook runs by the time save returns"
        );
        assert_eq!(Ledger::count(&db).await.unwrap(), 1);
    }
}

#[tokio::test]
async fn after_commit_is_deferred_until_the_transaction_commits() {
    for (label, db) in databases() {
        let title = format!("commit-{label}");
        clear_events(&title);
        let mut ledger = Ledger::new(&title);
        let check_title = title.clone();
        db.transaction(|db| async move {
            ledger.save(&db).await?;
            assert!(
                events(&check_title).is_empty(),
                "{label}: after_commit ran before commit"
            );
            assert_eq!(Ledger::count(&db).await?, 1);
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(
            events(&title),
            vec![format!("{title}|after_commit")],
            "{label}: after_commit must run once after commit"
        );
        assert_eq!(Ledger::count(&db).await.unwrap(), 1);
    }
}

#[tokio::test]
async fn after_rollback_runs_instead_of_after_commit_when_a_transaction_rolls_back() {
    for (label, db) in databases() {
        let title = format!("rollback-{label}");
        clear_events(&title);
        let mut ledger = Ledger::new(&title);
        let check_title = title.clone();
        let result: iron::Result<()> = db
            .transaction(|db| async move {
                ledger.save(&db).await?;
                assert!(
                    events(&check_title).is_empty(),
                    "{label}: rollback hooks ran before rollback"
                );
                Err(iron::Error::internal("undo"))
            })
            .await;
        assert!(result.is_err(), "{label}: transaction must fail");
        assert_eq!(
            events(&title),
            vec![format!("{title}|after_rollback")],
            "{label}: rollback must run after_rollback, not after_commit"
        );
        assert_eq!(
            Ledger::count(&db).await.unwrap(),
            0,
            "{label}: the row must be rolled back"
        );
    }
}

#[tokio::test]
async fn nested_savepoint_hooks_wait_for_the_outermost_commit() {
    for (label, db) in databases() {
        let outer_title = format!("nested-outer-{label}");
        let inner_title = format!("nested-inner-{label}");
        clear_events(&outer_title);
        clear_events(&inner_title);
        let mut outer = Ledger::new(&outer_title);
        let mut inner = Ledger::new(&inner_title);
        let outer_check = outer_title.clone();
        let outer_check_inner = outer_title.clone();
        let inner_check = inner_title.clone();
        let inner_in_savepoint = inner_title.clone();
        db.transaction(|db| async move {
            outer.save(&db).await?;
            let inner_result: iron::Result<()> = db
                .transaction(|db| async move {
                    inner.save(&db).await?;
                    assert!(
                        events(&inner_in_savepoint).is_empty(),
                        "{label}: savepoint hook ran during the savepoint"
                    );
                    Ok(())
                })
                .await;
            inner_result.unwrap();
            assert!(
                events(&outer_check).is_empty(),
                "{label}: outer after_commit ran when the savepoint committed"
            );
            assert!(
                events(&inner_check).is_empty(),
                "{label}: inner after_commit ran when the savepoint committed"
            );
            assert!(
                events(&outer_check_inner).is_empty(),
                "{label}: outer after_commit ran before the outer commit"
            );
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(
            events(&outer_title),
            vec![format!("{outer_title}|after_commit")],
            "{label}: outer record commits with the outer transaction"
        );
        assert_eq!(
            events(&inner_title),
            vec![format!("{inner_title}|after_commit")],
            "{label}: savepoint hooks run after the outer commit"
        );
        assert_eq!(Ledger::count(&db).await.unwrap(), 2);
    }
}

#[tokio::test]
async fn a_rolled_back_savepoint_runs_only_its_own_rollback_hooks() {
    for (label, db) in databases() {
        let outer_title = format!("savepoint-outer-{label}");
        let inner_title = format!("savepoint-inner-{label}");
        clear_events(&outer_title);
        clear_events(&inner_title);
        let mut outer = Ledger::new(&outer_title);
        let mut inner = Ledger::new(&inner_title);
        let outer_before_commit = outer_title.clone();
        let inner_before_rollback = inner_title.clone();
        let inner_after_rollback = inner_title.clone();
        db.transaction(|db| async move {
            outer.save(&db).await?;
            let inner_result: iron::Result<()> = db
                .transaction(|db| async move {
                    inner.save(&db).await?;
                    assert!(
                        events(&inner_before_rollback).is_empty(),
                        "{label}: savepoint hooks ran before rollback"
                    );
                    Err(iron::Error::internal("rollback savepoint"))
                })
                .await;
            assert!(inner_result.is_err());
            assert_eq!(
                events(&inner_after_rollback),
                vec![format!("{inner_after_rollback}|after_rollback")],
                "{label}: the savepoint rollback runs its own rollback hook"
            );
            assert!(
                events(&outer_before_commit).is_empty(),
                "{label}: the savepoint rollback fired the outer commit hook"
            );
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(
            events(&outer_title),
            vec![format!("{outer_title}|after_commit")],
            "{label}: the outer record still commits"
        );
        assert_eq!(
            events(&inner_title),
            vec![format!("{inner_title}|after_rollback")],
            "{label}: the inner record must never run after_commit"
        );
        assert_eq!(Ledger::count(&db).await.unwrap(), 1);
    }
}

#[tokio::test]
async fn destroy_uses_the_same_transaction_hooks() {
    for (label, db) in databases() {
        let outside_title = format!("destroy-outside-{label}");
        clear_events(&outside_title);
        let mut ledger = Ledger::new(&outside_title);
        ledger.save(&db).await.unwrap();
        clear_events(&outside_title);
        assert!(ledger.destroy(&db).await.unwrap());
        assert_eq!(
            events(&outside_title),
            vec![format!("{outside_title}|after_commit")],
            "{label}: destroy outside a transaction runs after_commit"
        );

        let title = format!("destroy-rollback-{label}");
        clear_events(&title);
        let mut saved = Ledger::new(&title);
        saved.save(&db).await.unwrap();
        let id = saved.id.unwrap();
        clear_events(&title);
        let mut doomed = Ledger::find(&db, id).await.unwrap();
        let check_title = title.clone();
        let result: iron::Result<()> = db
            .transaction(|db| async move {
                assert!(doomed.destroy(&db).await?);
                assert!(
                    events(&check_title).is_empty(),
                    "{label}: destroy hooks ran before rollback"
                );
                Err(iron::Error::internal("restore deleted row"))
            })
            .await;
        assert!(result.is_err());
        assert_eq!(
            events(&title),
            vec![format!("{title}|after_rollback")],
            "{label}: a rolled-back destroy runs only after_rollback"
        );
        assert!(
            Ledger::find_optional(&db, id).await.unwrap().is_some(),
            "{label}: the row must be restored"
        );
    }
}

#[tokio::test]
async fn after_commit_errors_are_reported_after_the_commit_stands() {
    for (label, db) in databases() {
        let title = format!("fail-outside-{label}");
        clear_events(&title);
        let mut ledger = Ledger::new(&title);
        ledger.fail_commit = true;
        let error = ledger.save(&db).await.unwrap_err();
        assert!(
            error.message().contains("after_commit failed"),
            "{label}: {}",
            error.message()
        );
        assert_eq!(events(&title), vec![format!("{title}|after_commit")]);
        assert_eq!(
            Ledger::count(&db).await.unwrap(),
            1,
            "{label}: a failing commit hook does not undo an automatic commit"
        );

        let tx_title = format!("fail-tx-{label}");
        clear_events(&tx_title);
        let mut ledger = Ledger::new(&tx_title);
        ledger.fail_commit = true;
        let result: iron::Result<()> = db
            .transaction(|db| async move { ledger.save(&db).await })
            .await;
        let error = result.unwrap_err();
        assert!(
            error.message().contains("after_commit failed"),
            "{label}: {}",
            error.message()
        );
        assert_eq!(events(&tx_title), vec![format!("{tx_title}|after_commit")]);
        assert_eq!(
            Ledger::count(&db).await.unwrap(),
            2,
            "{label}: the committed row stays after a commit hook error"
        );
    }
}
