//! `has_one_attached` / `has_many_attached` over a real database row and a
//! real service. The memory service is used so the test can assert that a
//! failed row write did not leave the uploaded object behind.

use iron::orm::{Database, Migration, Model, Schema};
use iron_storage::attachments::{
    attach_many, attach_one, detach, many, migration, one, replace, Attachment,
};
use iron_storage::{checksum, Blob, MemoryService, Service};

async fn setup() -> (Database, MemoryService) {
    let db = Database::memory();
    db.migrate(&[migration()]).await.unwrap();
    (db, MemoryService::new())
}

fn blob(filename: &str, bytes: &[u8]) -> Blob {
    Blob::new(filename, "text/plain", bytes)
}

#[tokio::test]
async fn an_attachment_round_trips_through_the_row() {
    let (db, service) = setup().await;
    let blob = blob("hello.txt", b"hello");

    let attachment = attach_one(&db, &service, "Post", 1, "avatar", &blob, b"hello")
        .await
        .unwrap();

    let id = attachment.id.expect("the insert assigned an id");
    assert_eq!(attachment.key, blob.key);
    assert_eq!(attachment.filename, "hello.txt");
    assert_eq!(attachment.content_type, "text/plain");
    assert_eq!(attachment.byte_size, 5);
    assert_eq!(attachment.checksum, checksum(b"hello"));
    assert!(!attachment.created_at.is_empty(), "the timestamp is set");
    assert_eq!(service.download(&attachment.key).await.unwrap(), b"hello");

    let found = one(&db, "Post", 1, "avatar").await.unwrap().unwrap();
    assert_eq!(found.id, Some(id));
    assert_eq!(found.key, blob.key);
    assert!(one(&db, "Post", 2, "avatar").await.unwrap().is_none());
}

#[tokio::test]
async fn two_attachments_are_distinct_and_ordered() {
    let (db, service) = setup().await;

    let rows = attach_many(
        &db,
        &service,
        "Post",
        1,
        "photos",
        &[("a.txt", "text/plain", b"a"), ("b.txt", "text/plain", b"b")],
    )
    .await
    .unwrap();

    assert_eq!(rows.len(), 2);
    let rows = many(&db, "Post", 1, "photos").await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].id < rows[1].id, "ordered by id");
    assert_eq!(rows[0].filename, "a.txt");
    assert_eq!(rows[1].filename, "b.txt");
    assert_eq!(rows[0].key, rows[0].key);
    assert_ne!(rows[0].key, rows[1].key);
    assert_eq!(service.download(&rows[1].key).await.unwrap(), b"b");

    // Another name and another record are separate sets.
    assert!(many(&db, "Post", 1, "avatar").await.unwrap().is_empty());
    assert!(many(&db, "Post", 2, "photos").await.unwrap().is_empty());
}

#[tokio::test]
async fn replace_keeps_one_row_and_deletes_the_old_object() {
    let (db, service) = setup().await;
    let old = blob("old.txt", b"old");
    let first = attach_one(&db, &service, "Post", 1, "avatar", &old, b"old")
        .await
        .unwrap();

    let new = blob("new.txt", b"new");
    let second = replace(&db, &service, "Post", 1, "avatar", &new, b"new")
        .await
        .unwrap();

    assert_eq!(second.id, first.id, "the row was updated, not duplicated");
    let rows = many(&db, "Post", 1, "avatar").await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, new.key);
    assert_eq!(rows[0].filename, "new.txt");
    assert_eq!(service.download(&new.key).await.unwrap(), b"new");
    assert!(
        !service.exists(&old.key).await.unwrap(),
        "the replaced object was deleted after the commit"
    );
}

#[tokio::test]
async fn detach_removes_the_rows_and_the_objects() {
    let (db, service) = setup().await;
    let rows = attach_many(
        &db,
        &service,
        "Post",
        1,
        "photos",
        &[("a.txt", "text/plain", b"a"), ("b.txt", "text/plain", b"b")],
    )
    .await
    .unwrap();
    let keys: Vec<String> = rows.iter().map(|row| row.key.clone()).collect();

    assert_eq!(detach(&db, &service, "Post", 1, "photos").await.unwrap(), 2);
    assert!(many(&db, "Post", 1, "photos").await.unwrap().is_empty());
    for key in keys {
        assert!(!service.exists(&key).await.unwrap(), "{key} was detached");
    }

    assert_eq!(detach(&db, &service, "Post", 1, "photos").await.unwrap(), 0);
}

#[tokio::test]
async fn a_failed_row_write_removes_the_upload() {
    // The table has every column the read needs, plus a NOT NULL column the
    // insert does not supply, so the row write fails after the object was
    // stored. (The memory adapter is schemaless, so it cannot express this.)
    fn broken_table(schema: &mut Schema) {
        schema.create_table("attachments", |table| {
            table.required_string("record_type");
            table.bigint("record_id");
            table.required_string("name");
            table.required_string("key");
            table.required_string("filename");
            table.required_string("content_type");
            table.bigint("byte_size");
            table.required_string("checksum");
            table.required_string("created_at");
            table.required_string("extra");
        });
    }

    let db = Database::sqlite_memory().unwrap();
    db.migrate(&[Migration::new("1", "broken_attachments", broken_table)])
        .await
        .unwrap();
    let service = MemoryService::new();
    let blob = blob("orphan.txt", b"bytes");

    let error = attach_one(&db, &service, "Post", 1, "avatar", &blob, b"bytes")
        .await
        .expect_err("a missing table is an error");

    assert_eq!(error.status(), iron::http::Status::INTERNAL_SERVER_ERROR);
    assert!(
        !service.exists(&blob.key).await.unwrap(),
        "the failed row write deleted the uploaded object"
    );
    assert!(
        Attachment::query(&db).all().await.unwrap().is_empty(),
        "no row was written"
    );
}
