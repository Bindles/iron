//! Controllers.
//!
//! Each controller holds a `Context` and implements the actions it supports.
//! Everything else 404s by default, which is what Rails controllers do when an
//! action does not exist.

mod comments;
mod home;
mod posts;

pub use comments::CommentsController;
pub use home::HomeController;
pub use posts::PostsController;
