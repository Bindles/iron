//! Models, queries, associations, migrations and the database adapters.
//!
//! The ORM lives in [`iron_orm`]; this module re-exports it so
//! `iron::orm::...` and [`crate::prelude`] keep the same paths.

pub use iron_orm::*;
