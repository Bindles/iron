#![deny(missing_docs)]

//! An ActiveAdmin-shaped CRUD layer for iron.
//!
//! One [`AdminResource`] implementation describes one model. The controller
//! then gives that model an index with search, sort and pagination, a show
//! page, a form, and create/update/delete actions.
//!
//! ```
//! use iron_admin::{AdminResource, Field};
//!
//! # struct PostsAdmin;
//! # impl AdminResource for PostsAdmin {
//! #     type Model = Post;
//! #     fn resource_name() -> &'static str { "posts" }
//! # }
//! # use serde::{Deserialize, Serialize};
//! # #[derive(Default, Serialize, Deserialize, iron::Model)]
//! #
//! # struct Post { id: Option<i64>, title: String }
//! # impl iron::orm::Validate for Post {
//! #     fn validate(&self) -> iron::orm::Validation { iron::orm::Validation::new() }
//! # }
//! let fields = PostsAdmin::fields();
//! assert!(fields.is_empty());
//! ```
//!
//! # There is no authentication in this crate
//!
//! The admin is a normal controller. It has no sign-in page, no roles and no
//! policy. An application that mounts it without a guard has an open admin.
//!
//! Mount it behind the application's own filter. The controller is wrapped so
//! the filter runs first; a refusal is `Error::forbidden`:
//!
//! ```ignore
//! fn filters(&self) -> Vec<Filter> {
//!     vec![Filter::new("require_admin")]
//! }
//!
//! async fn run_filter(&mut self, name: &str) -> Result<()> {
//!     if name == "require_admin" {
//!         let user = self.context().current_user().await?;
//!         if !user.is_some_and(|user| user.email == ADMIN_EMAIL) {
//!             return Err(Error::forbidden("sign in first"));
//!         }
//!     }
//!     Ok(())
//! }
//! ```
//!
//! The wrapper itself is the application's; see the crate README for the
//! forwarding actions and [`AdminController::into_context`].
//!
//! `iron generate admin NAME` writes a generic, fail-closed `GuardedAdmin<M, R>`
//! into `src/admin.rs` and mounts it by default. The guard returns 403 until
//! its `run_filter` is configured; Iron's CSRF check still runs before the
//! filter on unsafe requests. `--no-guard` is the explicit opt-out: it mounts
//! [`AdminController`] directly and writes no wrapper.
//!
//! The crate is an Iron package: it reads the model's `FIELDS` metadata and
//! runs through Iron's controller pipeline. It has no authentication and no
//! policy; mount it behind the application's own guard.

/// The Iron adapter: [`AdminController`] and its actions.
pub mod controller;
pub mod field;
mod fields;
mod html;
mod render;
mod resource;

pub use controller::AdminController;
pub use field::{Field, ResolvedField, Widget};
pub use fields::resolve_fields;
pub use html::CSS;
pub use iron_pagination::{Page, Paginator};
pub use render::{render_form, render_index, render_show, FormAction, RenderContext};
pub use resource::AdminResource;

#[cfg(test)]
mod tests;
