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
//! # #[derive(Default, Serialize, Deserialize, iron_orm::Model)]
//! # #[model(crate = "iron_orm")]
//! # struct Post { id: Option<i64>, title: String }
//! # impl iron_orm::Validate for Post {
//! #     fn validate(&self) -> iron_orm::Validation { iron_orm::Validation::new() }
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
//!     if name == "require_admin" && self.context().session().get("user_id").is_none() {
//!         return Err(Error::forbidden("sign in first"));
//!     }
//!     Ok(())
//! }
//! ```
//!
//! The wrapper itself is the application's; see the crate README for the
//! forwarding actions and [`AdminController::into_context`].
//!
//! # The core builds without `iron`
//!
//! The default `iron` feature adds [`AdminController`]. With
//! `--no-default-features` the crate contains the resource trait, field
//! resolution and the HTML render functions only, so another adapter can use
//! them.

/// The Iron adapter: [`AdminController`] and its actions.
#[cfg(feature = "iron")]
pub mod controller;
pub mod field;
mod fields;
mod html;
mod render;
mod resource;

#[cfg(feature = "iron")]
pub use controller::AdminController;
pub use field::{Field, ResolvedField, Widget};
pub use fields::resolve_fields;
pub use html::CSS;
pub use render::{render_form, render_index, render_show, FormAction, Page, RenderContext};
pub use resource::AdminResource;

#[cfg(all(test, feature = "iron"))]
mod tests;
