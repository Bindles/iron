//! The one persistent model in the proof app: a document owned by an account.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// A document created and searched through the API.
///
/// The table is `api_documents` (the derived plural of `ApiDocument`). Every
/// row belongs to one auth user id. `visibility` is `private` or `public`;
/// search still scopes every query to the owner, so public only widens what
/// the owner may filter inside their own documents.
#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
pub struct ApiDocument {
    /// Primary key, assigned on insert.
    pub id: Option<i64>,
    /// The auth user that owns the document.
    pub owner_id: i64,
    /// Document title.
    pub title: String,
    /// Document body.
    pub body: String,
    /// `private` (the default) or `public`.
    pub visibility: String,
    /// Creation timestamp, maintained by the ORM.
    pub created_at: String,
    /// Last update timestamp, maintained by the ORM.
    pub updated_at: String,
}

impl ApiDocument {
    /// The public JSON representation. Owner ids and internal timestamps stay
    /// out of the payload because the route is already owner-scoped.
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "title": self.title,
            "body": self.body,
            "visibility": self.visibility,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
        })
    }
}
