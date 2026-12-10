> **No authentication.** This crate has no sign-in page, no roles and no
> policy. An application that mounts the admin without its own guard has an
> open admin. The **Guard it** section shows a filter and a forwarding wrapper.

# iron-admin

`iron-admin` is an ActiveAdmin-shaped CRUD layer for iron. One implementation
of `AdminResource` describes one model; `AdminController<M, R>` then answers
the seven RESTful actions:

- an index with a search box, sortable columns and pagination;
- a show page;
- a form with the model's own validation messages;
- create, update and delete.

Everything is server-rendered HTML with one embedded stylesheet. There is no
JavaScript, no client-side router and no second routing mechanism.

## A resource

```rust
use iron_admin::{AdminResource, Field};

pub struct PostsAdmin;

impl AdminResource for PostsAdmin {
    type Model = crate::models::Post;

    fn resource_name() -> &'static str {
        "posts"
    }

    fn fields() -> Vec<Field> {
        vec![
            Field::new("title").searchable().sortable(),
            Field::textarea("body"),
            Field::boolean("published"),
        ]
    }

    fn search_fields() -> Vec<&'static str> {
        vec!["title", "body"]
    }

    fn per_page() -> u32 {
        25
    }
}
```

The fields start from the model's compile-time `M::FIELDS`. `id`,
`created_at` and `updated_at` are read-only by default. A `Field` override
wins: it can change the widget, add a label, or hide the column. The admin
never reads the live table schema at request time, so a migration that drifts
from the model is a startup test failure, not a page that guesses.

## Mount it

```rust
pub fn draw(app: &mut Application) {
    app.routes().namespace("admin", |routes| {
        // TODO: put this namespace behind your sign-in guard.
        routes.resources::<AdminController<Post, PostsAdmin>>("posts");
    });
}
```

The router gives the controller the name `admin/posts` and the paths
`/admin/posts`. The controller name decides the log label and the base path;
the admin builds its own HTML, so no view files are needed.

## Generate it

```sh
iron generate admin posts
```

The model must exist first. The generator writes `src/admin.rs` (or appends one
resource to it), adds `mod admin;`, and inserts the namespace block with the
guard TODO. It refuses a missing model and names the path it looked for. A
project from `iron new` already has this crate in `Cargo.toml`; add the
dependency by hand to a project generated before the crate existed.

The blog demo in `examples/blog` is the end-to-end example: a session filter
around `AdminController<Post, PostsAdmin>`; its index and create requests run
on memory, JSON and SQLite in `examples/blog/tests/admin.rs`, and the suite
covers search, pagination, edit, delete, CSRF and the guard.

## Guard it

The crate deliberately has no `AdminPolicy` and no authorization hook. The
application owns the guard. Wrap the admin in its own controller with a
filter, and forward the actions with `into_context`:

```rust
use iron::prelude::*;
use iron_admin::AdminController;

pub struct GuardedAdmin {
    ctx: Option<Context>,
}

#[iron::async_trait]
impl Controller for GuardedAdmin {
    fn new(context: Context) -> Self {
        GuardedAdmin { ctx: Some(context) }
    }

    fn context(&self) -> &Context {
        self.ctx.as_ref().expect("the context is present")
    }

    fn context_mut(&mut self) -> &mut Context {
        self.ctx.as_mut().expect("the context is present")
    }

    fn filters(&self) -> Vec<Filter> {
        vec![Filter::new("require_user")]
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        if name == "require_user" && self.context().session().get("user_id").is_none() {
            return Err(Error::forbidden("sign in first"));
        }
        Ok(())
    }

    async fn index(&mut self) -> Result<Response> {
        let context = self.ctx.take().expect("the context is present");
        let mut admin = AdminController::<Post, PostsAdmin>::new(context);
        let result = admin.index().await;
        self.ctx = Some(admin.into_context());
        result
    }

    // show, new_form, create, edit, update and destroy forward the same way.
}
```

Then mount `GuardedAdmin` instead of `AdminController`. A refused request
never reaches the admin: Iron renders its own 403 page, and the admin layout
and any query are never built.

## Forms and CSRF

The forms are ordinary Iron forms. Each one carries
`authenticity_token` from the session, an update posts `_method=patch`, and
delete posts `_method=delete`. A post without the token is refused by Iron's
CSRF check before the action runs. There is no JavaScript, so delete is a
plain button and there is no confirmation dialog.

## What v1 does not do

- Authentication, authorization, roles or a login page. The application owns
  them.
- A dashboard. A landing page needs a compile-time list of resources.
- Filters beyond the text search, saved scopes, bulk actions or CSV export.
- Audit logs, soft deletes, multi-tenancy or impersonation.
- File or image uploads in admin forms.
- Nested resources, inline editing or drag-and-drop ordering.
- A JavaScript client, a SPA or a client-side router.

## Building without iron

The default `iron` feature adds `AdminController`. With
`--no-default-features` the crate has the resource trait, field resolution and
the three render functions only, so another adapter can reuse them. The core
does not depend on `iron`, `tokio` or `axum`.
