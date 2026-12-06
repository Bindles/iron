//! `has_one_attached` and `has_many_attached`, over an explicit row.
//!
//! ActiveStorage keeps one `active_storage_attachments` row per attachment:
//! the record's class and id, the attachment's name, and the blob it points
//! at. iron keeps the same shape in an [`Attachment`] model, but the
//! association is a set of calls rather than a proxy on the record, for the
//! same reason there is no association proxy in the ORM: a Rust struct has
//! no `record.avatar` to hook.
//!
//! ```no_run
//! use iron::orm::Database;
//! use iron_storage::{attachments, Blob, MemoryService};
//!
//! # #[tokio::main]
//! # async fn main() -> iron_storage::Result<()> {
//! let db = Database::memory();
//! db.migrate(&[attachments::migration()]).await?;
//! let service = MemoryService::new();
//! let blob = Blob::new("avatar.png", "image/png", b"png");
//! attachments::attach_one(&db, &service, "User", 7, "avatar", &blob, b"png").await?;
//! let avatar = attachments::one(&db, "User", 7, "avatar").await?;
//! assert!(avatar.is_some());
//! # Ok(())
//! # }
//! ```
//!
//! The record is named by its class name and id (`"User"`, `user.id`), not
//! by a foreign key, because a polymorphic attachment cannot name every
//! model's table. That is also what Rails stores in `record_type` and
//! `record_id`.
//!
//! ## What the helpers guarantee
//!
//! The bytes are written to the service before the row, and a failed row
//! write deletes the bytes again, so a database error does not leave an
//! object nobody can find. [`replace`] (and [`attach_one`], which is the
//! `has_one_attached` setter built on it) keeps one row per name: the new
//! bytes are stored before the row is updated, and the old object is deleted
//! only after the row commits. [`detach`] removes the row before the
//! object, so a failed object delete leaves an object, never a row pointing
//! at a missing one.
//!
//! There is no transaction across the database and the object store; the
//! order of the two writes is the guarantee, and the object-store delete
//! after a committed row is best-effort. A failed delete leaves an orphan,
//! which a sweep can find; it does not corrupt the row.

use iron::orm::{Database, Migration, Model, Schema};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::{Blob, Result, Service};

/// The table the attachment rows live in.
///
/// # Examples
///
/// ```
/// assert_eq!(iron_storage::attachments::TABLE, "attachments");
/// ```
pub const TABLE: &str = "attachments";

/// One attachment of one record: Rails' `ActiveStorage::Attachment`.
///
/// The row names the record (`record_type`, `record_id`) and the attachment
/// (`name`), and carries the blob's metadata so a page can show the filename
/// and size without loading the object. The key is the service key; the bytes
/// live in the service, not in this row.
///
/// # Examples
///
/// ```
/// use iron_storage::Attachment;
///
/// let attachment = Attachment {
///     record_type: "User".to_string(),
///     record_id: 7,
///     name: "avatar".to_string(),
///     ..Attachment::default()
/// };
/// assert_eq!(attachment.name, "avatar");
/// ```
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attachment {
    /// The primary key, assigned on insert.
    pub id: Option<i64>,
    /// The record's class name, as Rails stores `record_type`.
    pub record_type: String,
    /// The record's primary key.
    pub record_id: i64,
    /// The attachment's name: `avatar`, `photos`, ...
    pub name: String,
    /// The service key the bytes are stored under.
    pub key: String,
    /// The filename as it was uploaded.
    pub filename: String,
    /// The uploaded MIME type.
    pub content_type: String,
    /// The stored size, in bytes.
    pub byte_size: i64,
    /// The FNV-1a checksum of the stored bytes.
    pub checksum: String,
    /// When the row was written.
    pub created_at: String,
}

impl Model for Attachment {
    const COLUMNS: &'static [&'static str] = &[
        "id",
        "record_type",
        "record_id",
        "name",
        "key",
        "filename",
        "content_type",
        "byte_size",
        "checksum",
        "created_at",
    ];

    fn table_name() -> String {
        TABLE.to_string()
    }

    fn id(&self) -> Option<i64> {
        self.id
    }

    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }

    fn from_row(row: Json) -> Result<Self> {
        serde_json::from_value(row).map_err(|error| crate::Error::database(error.to_string()))
    }

    fn to_row(&self) -> Result<Json> {
        serde_json::to_value(self).map_err(|error| crate::Error::database(error.to_string()))
    }

    fn created_at(&self) -> Option<&str> {
        Some(&self.created_at)
    }

    fn set_timestamps(&mut self, created: &str, _updated: &str) {
        if !created.is_empty() {
            self.created_at = created.to_string();
        }
    }
}

/// The migration that creates [`TABLE`].
///
/// Add it to the application's migration list once, before the first
/// attachment is stored. It is reversible, so a rollback drops the table and
/// the rows with it.
///
/// # Examples
///
/// ```no_run
/// use iron::orm::Database;
///
/// # #[tokio::main]
/// # async fn main() -> iron_storage::Result<()> {
/// let db = Database::memory();
/// db.migrate(&[iron_storage::attachments::migration()]).await?;
/// assert!(db.tables().await?.contains(&"attachments".to_string()));
/// # Ok(())
/// # }
/// ```
pub fn migration() -> Migration {
    Migration::reversible(
        "20261204000001",
        "create_attachments",
        create_table,
        drop_table,
    )
}

fn create_table(schema: &mut Schema) {
    schema.create_table(TABLE, |table| {
        table.required_string("record_type");
        table.bigint("record_id");
        table.required_string("name");
        table.required_string("key");
        table.required_string("filename");
        table.required_string("content_type");
        table.bigint("byte_size");
        table.required_string("checksum");
        table.required_string("created_at");
    });
    // The lookup is always the full triple: one record, one attachment name.
    schema.add_index(TABLE, &["record_type", "record_id", "name"]);
}

fn drop_table(schema: &mut Schema) {
    schema.drop_table(TABLE);
}

/// The rows for one record's attachment name, ordered by id.
async fn rows(
    db: &Database,
    record_type: &str,
    record_id: i64,
    name: &str,
) -> Result<Vec<Attachment>> {
    Attachment::query(db)
        .where_eq("record_type", record_type)
        .where_eq("record_id", record_id)
        .where_eq("name", name)
        .all()
        .await
}

/// Rails' `has_one_attached`: store one attachment, replacing any previous
/// one with the same name.
///
/// This is [`replace`] with the name a `has_one_attached :avatar` caller
/// expects; both keep exactly one row per record and name.
///
/// # Examples
///
/// ```no_run
/// use iron::orm::Database;
/// use iron_storage::{attachments, Blob, MemoryService};
///
/// # #[tokio::main]
/// # async fn main() -> iron_storage::Result<()> {
/// let db = Database::memory();
/// db.migrate(&[attachments::migration()]).await?;
/// let service = MemoryService::new();
/// let blob = Blob::new("avatar.png", "image/png", b"png");
/// let row = attachments::attach_one(&db, &service, "User", 7, "avatar", &blob, b"png").await?;
/// assert_eq!(row.filename, "avatar.png");
/// # Ok(())
/// # }
/// ```
pub async fn attach_one(
    db: &Database,
    service: &dyn Service,
    record_type: &str,
    record_id: i64,
    name: &str,
    blob: &Blob,
    bytes: &[u8],
) -> Result<Attachment> {
    replace(db, service, record_type, record_id, name, blob, bytes).await
}

/// Store new bytes for one record and name, replacing the old attachment.
///
/// The new object is uploaded first. If the row write fails, the new object
/// is deleted and the old row is untouched. If it succeeds, the old object
/// is deleted after the commit; a failure there leaves an orphan object but
/// no row pointing at it. A record that had no attachment simply gets one.
///
/// # Examples
///
/// ```no_run
/// use iron::orm::Database;
/// use iron_storage::{attachments, Blob, MemoryService};
///
/// # #[tokio::main]
/// # async fn main() -> iron_storage::Result<()> {
/// let db = Database::memory();
/// db.migrate(&[attachments::migration()]).await?;
/// let service = MemoryService::new();
/// let first = Blob::new("old.png", "image/png", b"old");
/// attachments::attach_one(&db, &service, "User", 7, "avatar", &first, b"old").await?;
/// let second = Blob::new("new.png", "image/png", b"new");
/// let row = attachments::replace(&db, &service, "User", 7, "avatar", &second, b"new").await?;
/// assert_eq!(row.filename, "new.png");
/// # Ok(())
/// # }
/// ```
pub async fn replace(
    db: &Database,
    service: &dyn Service,
    record_type: &str,
    record_id: i64,
    name: &str,
    blob: &Blob,
    bytes: &[u8],
) -> Result<Attachment> {
    service.upload(blob, bytes).await?;
    let existing = match rows(db, record_type, record_id, name).await {
        Ok(existing) => existing,
        Err(error) => {
            let _ = service.delete(&blob.key).await;
            return Err(error);
        }
    };
    let old_keys: Vec<String> = existing.iter().map(|row| row.key.clone()).collect();
    let template = Attachment {
        id: None,
        record_type: record_type.to_string(),
        record_id,
        name: name.to_string(),
        key: blob.key.clone(),
        filename: blob.filename.clone(),
        content_type: blob.content_type.clone(),
        byte_size: blob.byte_size as i64,
        checksum: blob.checksum.clone(),
        created_at: String::new(),
    };

    let written = db
        .transaction(move |db| {
            let existing = existing;
            let template = template;
            async move {
                let mut attachment = match existing.first().cloned() {
                    Some(mut row) => {
                        row.key = template.key;
                        row.filename = template.filename;
                        row.content_type = template.content_type;
                        row.byte_size = template.byte_size;
                        row.checksum = template.checksum;
                        row.save(&db).await?;
                        row
                    }
                    None => {
                        let mut row = template;
                        row.save(&db).await?;
                        row
                    }
                };
                // Rows a previous bare insert may have left behind: the
                // setter promises one row, so the older duplicates go.
                for duplicate in existing.iter().skip(1) {
                    if let Some(id) = duplicate.id {
                        if let Some(mut row) = Attachment::find_optional(&db, id).await? {
                            row.destroy(&db).await?;
                        }
                    }
                }
                attachment.reload(&db).await?;
                Ok(attachment)
            }
        })
        .await;

    match written {
        Ok(attachment) => {
            // The row is committed; deleting the replaced objects is now
            // only cleanup, so one failed delete does not undo the upload.
            for key in old_keys {
                if key != blob.key {
                    let _ = service.delete(&key).await;
                }
            }
            Ok(attachment)
        }
        Err(error) => {
            let _ = service.delete(&blob.key).await;
            Err(error)
        }
    }
}

/// Rails' `has_many_attached`: store every file under one name, in order.
///
/// Each file is `(filename, content_type, bytes)`; the blob is built by the
/// helper, as `attach` builds one from an uploaded file. The rows are
/// inserted in one transaction, so a failure stores none of them and deletes
/// the objects already uploaded.
///
/// # Examples
///
/// ```no_run
/// use iron::orm::Database;
/// use iron_storage::{attachments, MemoryService};
///
/// # #[tokio::main]
/// # async fn main() -> iron_storage::Result<()> {
/// let db = Database::memory();
/// db.migrate(&[attachments::migration()]).await?;
/// let service = MemoryService::new();
/// let rows = attachments::attach_many(
///     &db,
///     &service,
///     "Post",
///     9,
///     "photos",
///     &[("one.png", "image/png", b"1"), ("two.png", "image/png", b"2")],
/// )
/// .await?;
/// assert_eq!(rows.len(), 2);
/// # Ok(())
/// # }
/// ```
pub async fn attach_many(
    db: &Database,
    service: &dyn Service,
    record_type: &str,
    record_id: i64,
    name: &str,
    files: &[(&str, &str, &[u8])],
) -> Result<Vec<Attachment>> {
    let mut blobs: Vec<Blob> = Vec::with_capacity(files.len());
    for (filename, content_type, bytes) in files {
        let blob = Blob::new(*filename, *content_type, bytes);
        if let Err(error) = service.upload(&blob, bytes).await {
            for uploaded in &blobs {
                let _ = service.delete(&uploaded.key).await;
            }
            return Err(error);
        }
        blobs.push(blob);
    }

    let blobs_for_write = blobs.clone();
    let written = db
        .transaction(move |db| {
            let blobs = blobs_for_write;
            async move {
                let mut attachments = Vec::with_capacity(blobs.len());
                for blob in blobs {
                    let mut row = Attachment {
                        id: None,
                        record_type: record_type.to_string(),
                        record_id,
                        name: name.to_string(),
                        key: blob.key,
                        filename: blob.filename,
                        content_type: blob.content_type,
                        byte_size: blob.byte_size as i64,
                        checksum: blob.checksum,
                        created_at: String::new(),
                    };
                    row.save(&db).await?;
                    row.reload(&db).await?;
                    attachments.push(row);
                }
                Ok(attachments)
            }
        })
        .await;

    match written {
        Ok(attachments) => Ok(attachments),
        Err(error) => {
            for blob in &blobs {
                let _ = service.delete(&blob.key).await;
            }
            Err(error)
        }
    }
}

/// The first attachment of one record and name, or `None`.
///
/// This is what `has_one_attached` returns: `record.avatar` is `nil` when
/// nothing is attached. With duplicate rows from an older write, the oldest
/// row is returned, matching the id order of [`many`].
///
/// # Examples
///
/// ```no_run
/// use iron::orm::Database;
/// use iron_storage::{attachments, Blob, MemoryService};
///
/// # #[tokio::main]
/// # async fn main() -> iron_storage::Result<()> {
/// let db = Database::memory();
/// db.migrate(&[attachments::migration()]).await?;
/// let service = MemoryService::new();
/// let blob = Blob::new("avatar.png", "image/png", b"png");
/// attachments::attach_one(&db, &service, "User", 7, "avatar", &blob, b"png").await?;
/// let avatar = attachments::one(&db, "User", 7, "avatar").await?;
/// assert_eq!(avatar.unwrap().filename, "avatar.png");
/// # Ok(())
/// # }
/// ```
pub async fn one(
    db: &Database,
    record_type: &str,
    record_id: i64,
    name: &str,
) -> Result<Option<Attachment>> {
    Ok(rows(db, record_type, record_id, name)
        .await?
        .into_iter()
        .next())
}

/// Every attachment of one record and name, ordered by id.
///
/// # Examples
///
/// ```no_run
/// use iron::orm::Database;
/// use iron_storage::{attachments, MemoryService};
///
/// # #[tokio::main]
/// # async fn main() -> iron_storage::Result<()> {
/// let db = Database::memory();
/// db.migrate(&[attachments::migration()]).await?;
/// let service = MemoryService::new();
/// attachments::attach_many(
///     &db, &service, "Post", 9, "photos",
///     &[("one.png", "image/png", b"1"), ("two.png", "image/png", b"2")],
/// )
/// .await?;
/// let photos = attachments::many(&db, "Post", 9, "photos").await?;
/// assert_eq!(photos.len(), 2);
/// # Ok(())
/// # }
/// ```
pub async fn many(
    db: &Database,
    record_type: &str,
    record_id: i64,
    name: &str,
) -> Result<Vec<Attachment>> {
    rows(db, record_type, record_id, name).await
}

/// Remove every attachment of one record and name, rows before objects.
///
/// Returns how many rows were removed. The objects are deleted after their
/// rows, best-effort: an object-store failure leaves an orphan object, not a
/// row pointing at a missing one. Detaching nothing is not an error.
///
/// # Examples
///
/// ```no_run
/// use iron::orm::Database;
/// use iron_storage::{attachments, Blob, MemoryService};
///
/// # #[tokio::main]
/// # async fn main() -> iron_storage::Result<()> {
/// let db = Database::memory();
/// db.migrate(&[attachments::migration()]).await?;
/// let service = MemoryService::new();
/// let blob = Blob::new("avatar.png", "image/png", b"png");
/// attachments::attach_one(&db, &service, "User", 7, "avatar", &blob, b"png").await?;
/// let removed = attachments::detach(&db, &service, "User", 7, "avatar").await?;
/// assert_eq!(removed, 1);
/// # Ok(())
/// # }
/// ```
pub async fn detach(
    db: &Database,
    service: &dyn Service,
    record_type: &str,
    record_id: i64,
    name: &str,
) -> Result<usize> {
    let rows = rows(db, record_type, record_id, name).await?;
    let mut removed = 0;
    for mut row in rows {
        if row.destroy(db).await? {
            removed += 1;
            let _ = service.delete(&row.key).await;
        }
    }
    Ok(removed)
}
