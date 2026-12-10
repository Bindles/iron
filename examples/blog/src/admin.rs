//! The demo's admin: one resource and a session guard.
//!
//! # No production authentication
//!
//! This is a demo gate, not a login system: one shared password from
//! `IRON_ADMIN_PASSWORD` (default `demo`), kept in the session. Replace it with
//! the application's own sign-in and user check before deploying; the
//! `iron-admin` crate has no authentication on purpose.
//!
//! The crate builds its HTML, so the admin needs no view files. The guard is an
//! ordinary controller filter: a refusal returns 403 before the admin runs, and
//! `into_context` gives the context back so Iron still commits the session.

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

/// `/admin/posts`, behind the demo's session check.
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
        if name == "require_admin" && self.context().session().get("admin") != Some("1") {
            return Err(Error::forbidden(
                "the admin needs a session; sign in at /admin/sign_in",
            ));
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

/// `/admin/sign_in`, the demo's shared-password gate.
pub struct AdminSignInController {
    ctx: Context,
}

#[iron::async_trait]
impl Controller for AdminSignInController {
    iron::controller_context!();

    async fn index(&mut self) -> Result<Response> {
        let token = self.ctx.csrf_token();
        Ok(Response::html(format!(
            r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Admin sign in · blog</title>
  <link rel="stylesheet" href="/app.css">
</head>
<body>
  <main>
    <h1>Admin</h1>
    <p>The demo admin is behind one shared password. Set
      <code>IRON_ADMIN_PASSWORD</code> to change it.</p>
    <form class="form" method="post" action="/admin/sign_in">
      <input type="hidden" name="authenticity_token" value="{token}">
      <label>Password <input type="password" name="password" autofocus></label>
      <button class="button" type="submit">Sign in</button>
    </form>
  </main>
</body>
</html>
"#
        )))
    }

    async fn create(&mut self) -> Result<Response> {
        let expected = std::env::var("IRON_ADMIN_PASSWORD").unwrap_or_else(|_| "demo".to_string());
        if self.ctx.param("password").unwrap_or_default() != expected {
            return Err(Error::forbidden("the admin password is wrong"));
        }
        self.ctx.session_mut().set("admin", "1");
        Ok(self.ctx.redirect_to("/admin/posts"))
    }
}
