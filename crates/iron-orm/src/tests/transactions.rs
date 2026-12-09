//! Transactions and savepoints, on the in-memory and SQLite adapters.

use serde_json::json;

use crate::testing::{row, schema, Post};
use crate::{Column, ColumnType, Database, Index, Model, Query, TableSchema};
use iron_foundation::error::{Error, Result};

#[tokio::test]
async fn a_transaction_keeps_every_write_when_it_succeeds() {
    let db = Database::memory();
    db.transaction(|db| async move {
        Post::new("inside").save(&db).await?;
        Post::new("also inside").save(&db).await?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(Post::count(&db).await.unwrap(), 2);
}

#[tokio::test]
async fn a_transaction_undoes_every_write_when_it_fails() {
    let db = Database::memory();
    Post::new("before").save(&db).await.unwrap();

    let error = db
        .transaction(|db| async move {
            Post::new("first").save(&db).await?;
            Post::new("second").save(&db).await?;
            Err::<(), _>(Error::internal("boom"))
        })
        .await
        .unwrap_err();

    assert_eq!(error.message(), "boom");
    assert_eq!(Post::count(&db).await.unwrap(), 1);

    // A rolled-back insert gives its id back, so the next row takes it.
    let mut next = Post::new("after");
    next.save(&db).await.unwrap();
    assert_eq!(next.id, Some(2));
}

#[tokio::test]
async fn a_write_on_another_handle_waits_for_a_rollback() {
    let db = Database::memory();
    Post::new("before").save(&db).await.unwrap();
    let writer = db.clone();
    let stored = db.clone();
    let (inside_tx, inside_rx) = tokio::sync::oneshot::channel();

    let transaction = tokio::spawn(async move {
        db.transaction(|db| async move {
            inside_tx.send(()).ok();
            // Give the other writer time to reach the lock and wait.
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            Post::new("undone").save(&db).await?;
            Err::<(), _>(Error::internal("rollback"))
        })
        .await
    });

    inside_rx.await.unwrap();
    let write = tokio::spawn(async move {
        let mut post = Post::new("survives");
        post.save(&writer).await.unwrap();
    });

    let rolled_back = tokio::time::timeout(std::time::Duration::from_secs(5), transaction)
        .await
        .expect("the transaction must not deadlock")
        .unwrap();
    assert!(rolled_back.is_err());
    write.await.unwrap();

    // The write was serialised with the transaction, so the rollback
    // could not erase it.
    let titles: Vec<String> = Post::all(&stored)
        .await
        .unwrap()
        .into_iter()
        .map(|post| post.title)
        .collect();
    assert_eq!(titles, vec!["before", "survives"]);
}

#[tokio::test]
async fn two_transactions_serialise() {
    let db = Database::memory();
    let failing = db.clone();
    let succeeding = db.clone();

    let first = tokio::spawn(async move {
        failing
            .transaction(|db| async move {
                Post::new("undone").save(&db).await?;
                // Give the other transaction time to reach the write lock.
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                Err::<(), _>(Error::internal("rollback"))
            })
            .await
    });
    let second = tokio::spawn(async move {
        let mut post = Post::new("survives");
        succeeding
            .transaction(|db| async move { post.save(&db).await })
            .await
    });

    let (first, second) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        (first.await.unwrap(), second.await.unwrap())
    })
    .await
    .expect("two transactions must not deadlock");
    assert!(first.is_err());
    assert!(second.is_ok());

    // The first transaction's rollback must not have erased the second's
    // commit: the two were serialised.
    let titles: Vec<String> = Post::all(&db)
        .await
        .unwrap()
        .into_iter()
        .map(|post| post.title)
        .collect();
    assert_eq!(titles, vec!["survives"]);
}

#[tokio::test]
async fn a_panic_in_a_nested_transaction_unwinds_through_both() {
    let db = Database::memory();
    let inner = db.clone();
    let panicked = tokio::spawn(async move {
        inner
            .transaction(|db| async move {
                Post::new("outer").save(&db).await?;
                let nested: Result<()> = db
                    .transaction(|db| async move {
                        Post::new("nested").save(&db).await?;
                        if Post::count(&db).await? == 2 {
                            panic!("boom in the savepoint");
                        }
                        Ok(())
                    })
                    .await;
                nested
            })
            .await
    })
    .await;

    // The savepoint restores, then the outer transaction does too, and the
    // panic resumes through both.
    assert!(panicked.is_err());
    assert_eq!(Post::count(&db).await.unwrap(), 0);
}

#[tokio::test]
async fn a_panic_rolls_back_before_it_unwinds() {
    let db = Database::memory();
    let inner = db.clone();
    let panicked = tokio::spawn(async move {
        inner
            .transaction(|db| async move {
                Post::new("undone").save(&db).await?;
                if Post::count(&db).await? == 1 {
                    panic!("boom after a write");
                }
                Ok(())
            })
            .await
    })
    .await;

    // The panic resumed, so it stays a bug and stays visible.
    assert!(panicked.is_err());
    assert_eq!(Post::count(&db).await.unwrap(), 0);
}

#[tokio::test]
async fn a_rollback_undoes_schema_changes_too() {
    let db = Database::memory();
    let result = db
        .transaction(|db| async move {
            let mut schema = TableSchema::new("scratch");
            schema.push(Column {
                name: "id".to_string(),
                kind: ColumnType::BigInt,
                nullable: false,
                primary_key: true,
                limit: None,
            });
            db.adapter().ensure_table(&schema).await?;
            Err::<(), _>(Error::internal("no"))
        })
        .await;
    assert!(result.is_err());
    assert!(!db.tables().await.unwrap().contains(&"scratch".to_string()));
}

#[tokio::test]
async fn transactions_work_on_sqlite() {
    let db = Database::sqlite_memory().unwrap();
    Post::new("kept").save(&db).await.unwrap();

    let error = db
        .transaction(|db| async move {
            Post::new("discarded").save(&db).await?;
            Err::<(), _>(Error::internal("rollback"))
        })
        .await
        .unwrap_err();
    assert_eq!(error.message(), "rollback");

    let posts = Post::all(&db).await.unwrap();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].title, "kept");
}

#[tokio::test]
async fn nested_transactions_are_savepoints() {
    let db = Database::memory();
    db.adapter().ensure_table(&schema()).await.unwrap();
    let outer = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        db.transaction(|db| async move {
            db.adapter()
                .insert("posts", row(&[("title", json!("kept"))]))
                .await?;
            // A nested transaction must not wait for the write lock its
            // own caller is holding, and its rollback must undo only
            // its own writes.
            let nested: Result<()> = db
                .transaction(|db| async move {
                    db.adapter()
                        .insert("posts", row(&[("title", json!("undone"))]))
                        .await?;
                    Err(Error::database("no"))
                })
                .await;
            assert!(nested.is_err());
            Ok::<(), Error>(())
        })
        .await
    })
    .await
    .expect("a nested transaction must not deadlock");
    assert!(outer.is_ok());

    let titles: Vec<String> = db
        .adapter()
        .select("posts", &Query::new())
        .await
        .unwrap()
        .iter()
        .map(|post| post.get("title").unwrap().as_str().unwrap().to_string())
        .collect();
    assert_eq!(titles, vec!["kept"]);
}

#[tokio::test]
async fn a_rollback_restores_the_tables_indexes() {
    for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
        db.adapter().ensure_table(&schema()).await.unwrap();
        let unique = Index {
            name: "index_posts_on_title".to_string(),
            columns: vec!["title".to_string()],
            unique: true,
        };
        db.adapter().create_index("posts", &unique).await.unwrap();
        db.adapter()
            .insert("posts", row(&[("title", json!("kept"))]))
            .await
            .unwrap();

        let result = db
            .transaction(|db| async move {
                db.adapter()
                    .insert("posts", row(&[("title", json!("inside"))]))
                    .await?;
                Err::<(), _>(Error::database("rollback"))
            })
            .await;
        assert!(result.is_err());

        // Rebuilding the table during the rollback must put the index back,
        // or the unique constraint silently stops being enforced.
        assert_eq!(
            db.adapter().indexes("posts").await.unwrap(),
            vec![unique],
            "a rollback must preserve a table's indexes"
        );
        let duplicate = db
            .adapter()
            .insert("posts", row(&[("title", json!("kept"))]))
            .await;
        assert!(
            duplicate.is_err(),
            "the unique index must still be enforced after a rollback"
        );
    }
}

#[tokio::test]
async fn a_rollback_keeps_a_write_that_finished_first() {
    let db = Database::memory();
    db.adapter().ensure_table(&schema()).await.unwrap();
    db.adapter()
        .insert("posts", row(&[("title", json!("kept"))]))
        .await
        .unwrap();

    assert!(db
        .transaction(|_db| async move { Err::<(), _>(Error::database("no")) })
        .await
        .is_err());
    assert_eq!(
        db.adapter()
            .select("posts", &Query::new())
            .await
            .unwrap()
            .len(),
        1
    );
}
