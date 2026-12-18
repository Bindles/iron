//! The demo's admin: one resource behind the application's real auth.
//!
//! # The guard is the application's
//!
//! `iron-admin` has no authentication and no policy. This file supplies both
//! for the demo: `Context::current_user()` loads the account from
//! `iron::auth`, and the account's email must match `IRON_ADMIN_EMAIL`
//! (default `admin@example.com`). A signed-in reader gets a 403; an anonymous
//! request gets the same 403 before the admin runs. Replace the allowlist with
//! a role or an `iron-policy` check in a real application.
//!
//! This is the configured form of the generator's default `GuardedAdmin<M, R>`:
//! `iron generate admin` now writes a generic wrapper that returns 403 until
//! its `run_filter` is filled in. Here the check uses the seeded admin account
//! and `IRON_ADMIN_EMAIL` instead of the generated fail-closed stub.
//!
//! The crate builds its HTML, so the admin needs no view files. `into_context`
//! gives the context back after an action so Iron commits the flash from a
//! create, update or delete.

use iron::prelude::*;
use iron_admin::{AdminController, AdminResource, Field};

use crate::models::Post;

/// `src/admin.rs`'s resource, one impl for the blog's `Post`.
pub struct PostsAdmin;

impl AdminResource for PostsAdmin {
    type Model = Post;

    fn resource_name() -> &'static str {
        "posts"
    }

    fn label() -> String {
        "Posts".to_string()
    }

    fn fields() -> Vec<Field> {
        vec![
            Field::new("title").searchable().sortable(),
            Field::textarea("body").searchable(),
            Field::boolean("published"),
            Field::new("published_on").label("Publish date"),
            Field::new("category"),
            Field::new("author").read_only(),
            Field::number("user_id").read_only(),
            Field::new("preview_token").read_only(),
            Field::datetime("created_at").read_only(),
        ]
    }

    fn search_fields() -> Vec<&'static str> {
        vec!["title", "body"]
    }

    fn per_page() -> u32 {
        10
    }
}

/// The email the demo treats as an administrator.
pub fn admin_email() -> String {
    std::env::var("IRON_ADMIN_EMAIL").unwrap_or_else(|_| "admin@example.com".to_string())
}

/// `/admin/posts`, behind the application's real auth.
///
/// Each action takes the context, forwards to the typed admin, and puts the
/// context back. That last step is what lets Iron commit the flash from a
/// create, update or delete.
pub struct GuardedPostsAdmin {
    ctx: Option<Context>,
}

impl GuardedPostsAdmin {
    fn take(&mut self) -> Result<Context> {
        self.ctx
            .take()
            .ok_or_else(|| Error::internal("the admin action ran without a context"))
    }
}

#[iron::async_trait]
impl Controller for GuardedPostsAdmin {
    fn new(context: Context) -> Self {
        GuardedPostsAdmin { ctx: Some(context) }
    }

    fn context(&self) -> &Context {
        self.ctx.as_ref().expect("the context is present")
    }

    fn context_mut(&mut self) -> &mut Context {
        self.ctx.as_mut().expect("the context is present")
    }

    fn filters(&self) -> Vec<Filter> {
        vec![Filter::new("require_admin")]
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        if name == "require_admin" {
            let allowed = self
                .context()
                .current_user()
                .await?
                .is_some_and(|user| user.email == admin_email());
            if !allowed {
                return Err(Error::forbidden(
                    "the admin needs a signed-in administrator account",
                ));
            }
        }
        Ok(())
    }

    async fn index(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Post, PostsAdmin>::new(ctx);
        let result = admin.index().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn show(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Post, PostsAdmin>::new(ctx);
        let result = admin.show().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn new_form(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Post, PostsAdmin>::new(ctx);
        let result = admin.new_form().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn create(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Post, PostsAdmin>::new(ctx);
        let result = admin.create().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn edit(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Post, PostsAdmin>::new(ctx);
        let result = admin.edit().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn update(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Post, PostsAdmin>::new(ctx);
        let result = admin.update().await;
        self.ctx = Some(admin.into_context());
        result
    }

    async fn destroy(&mut self) -> Result<Response> {
        let ctx = self.take()?;
        let mut admin = AdminController::<Post, PostsAdmin>::new(ctx);
        let result = admin.destroy().await;
        self.ctx = Some(admin.into_context());
        result
    }
}
