//! Models.
//!
//! `Note` becomes table `notes` by the framework's naming convention. The
//! fields are the table's columns; `id`, `created_at` and `updated_at` follow
//! the same convention as the other iron examples.

use serde::{Deserialize, Serialize};

/// One note in the reference workload.
#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
pub struct Note {
    pub id: Option<i64>,
    pub title: String,
    pub body: String,
    /// Display order. The seeded notes use 1..=12.
    pub position: i64,
    pub created_at: String,
    pub updated_at: String,
}
