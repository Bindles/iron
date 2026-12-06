#![deny(missing_docs)]

//! # iron
//!
//! A Rails-shaped web framework for Rust, built on [`tokio`] and [`axum`].
//!
//! Rails is not one library; it is a set of conventions that fit together.
//! iron keeps the ones that carry the most weight:
//!
//! | Rails | iron |
//! |---|---|
//! | `config/routes.rb` + `resources` | [`router::Router::resources`] |
//! | `ActionController::Base` | [`Controller`] |
//! | `before_action` filters | [`controller::Filter`] |
//! | `ActiveRecord::Base` | [`orm::Model`] + [`orm::Database`] |
//! | migrations (`db/migrate`) | [`orm::Migration`] |
//! | ERB views, layouts, partials | [`view::ViewEngine`] |
//! | `flash`, `session`, CSRF | [`session`], [`flash`] |
//! | `respond_to`, `render`, `redirect_to` | [`controller::Context`] |
//! | `rails generate` | `iron-cli` |
//!
//! ```no_run
//! use iron::prelude::*;
//!
//! # async fn demo() -> iron::Result<()> {
//! let mut app = Application::new("blog");
//! app.routes().resources::<PostsController>("posts");
//! app.run("127.0.0.1:3000").await
//! # }
//! # struct PostsController { ctx: Context }
//! # #[iron::async_trait]
//! # impl Controller for PostsController {
//! #     fn new(ctx: Context) -> Self { PostsController { ctx } }
//! #     fn context(&self) -> &Context { &self.ctx }
//! #     fn context_mut(&mut self) -> &mut Context { &mut self.ctx }
//! # }
//! ```
//!
//! ## How the layers stack
//!
//! `axum` owns the socket, HTTP/1.1 framing, request bodies and the route
//! table. iron compiles its Rails-style `resources` DSL into axum routes
//! (including axum's static-beats-dynamic matching), then wraps each one in a
//! controller pipeline: params → filters → action → view or redirect. That is
//! the same division of labour Rails has with Rack, and it means iron
//! inherits hyper/axum's HTTP correctness instead of reimplementing it.

// `Model` uses `async fn` in a trait for its ActiveRecord-style class methods.
// They are only ever called through a concrete type (`Post::find(...)`), never
// through `dyn Model`, so the missing auto-trait bound is not a limitation here.
#![allow(async_fn_in_trait)]

pub mod application;
pub mod config;
pub mod controller;
pub mod error;
pub mod flash;
pub mod http;
pub mod inflect;
pub mod logging;
pub mod multipart;
pub mod orm;
pub mod params;
pub mod prelude;
pub mod router;
pub mod server;
pub mod session;
pub mod time;
pub mod view;

pub use application::Application;
pub use config::Config;
pub use controller::{Context, Controller};
pub use error::{Error, Result};
pub use http::{escape_html, HeaderMap, Method, Request, Response, Status};
pub use orm::Validation;
pub use params::{ParamValue, Params};

/// Re-exported so applications do not need to depend on `async-trait`.
pub use async_trait::async_trait;

/// Derive macro that implements [`orm::Model`].
pub use iron_derive::Model;
