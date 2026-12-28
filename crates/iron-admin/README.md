> **No authentication of its own.** This crate has no sign-in page, no roles
> and no policy. Generated admin routes wrap the controller in
> `iron::auth::RequireSignIn`, which requires a signed-in user when the app
> installs the default auth scope and leaves the admin open when it does not.
> An application that mounts the admin without a guard has an open admin. The
> **Guard it** section shows a filter and a forwarding wrapper.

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
never reads the live table schema at request time, so a field override has to
name a column the model actually has. The form calls `M::validate`; implement
`iron::orm::Validate` for the model (the generated model already does).

## Mount it

```rust
pub fn draw(app: &mut Application) {
    app.routes().namespace("admin", |routes| {
        // The wrapper in "Guard it" runs the filter first.
        routes.resources::<GuardedAdmin>("posts");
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
resource to it), adds `mod admin;`, and inserts the namespace block wrapped in
`iron::auth::RequireSignIn`. It refuses a missing model and names the path it
looked for. It
also adds the sibling `iron-admin` path to `Cargo.toml`, next to the existing
`iron` dependency; a project from `iron new` gets that dependency only when it
generates an admin.

The blog demo in `examples/blog` is the end-to-end example: an
`iron::auth` filter around `AdminController<Post, PostsAdmin>`; its index and
create requests run on memory, JSON and SQLite in
`examples/blog/tests/admin.rs`, and the suite covers search, pagination, edit,
delete, CSRF and the guard.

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
        if name == "require_user" {
            // `current_user` is available when the app installs `iron::auth`
            // and enables its `auth` feature.
            let user = self.context().current_user().await?;
            if !user.is_some_and(|user| user.email == ADMIN_EMAIL) {
                return Err(Error::forbidden("sign in first"));
            }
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

### Generated routes and `RequireSignIn`

The generated route uses
`iron::auth::RequireSignIn<AdminController<Model, Resource>>`. Its rule is:

- When the app installs the **default** auth scope (`Application::install_auth`,
  which `iron generate auth` does), every admin action requires a signed-in
  user. A signed-out visitor is redirected (`302`) to
  `/auth/login?next=<encoded path and query>`. The login page says
  "Sign in to continue.", keeps `next` in a hidden field, and after a successful
  sign-in returns the visitor to that admin page. Register and the TOTP step
  carry `next` the same way.
- `next` must be a same-origin absolute path: it starts with one `/`, is at
  most 2048 bytes, and contains no backslash or control characters. Anything
  else (an absolute URL, `//host`, an empty value) is ignored and sign-in uses
  `after_sign_in_path`.
- When the app does **not** install the default auth scope (no
  `iron generate auth`), no auth service is present, so `RequireSignIn` passes
  every request through and the admin stays open as before.
- A named scope installed only with `install_auth_in` is not the default
  scope. Guard it with the built-in named variant:
  `iron::auth::RequireSignIn<AdminController<Model, Resource>, ScopeMarker>`,
  where `ScopeMarker` implements `iron::auth::AuthScope` with
  `const SCOPE: &'static str = "admin"` (or the scope name). It redirects to
  that scope's login path and returns after sign-in. The hand-written guard
  from the example above still works when you need a custom policy; it can
  reach the named auth service through `Context::auth_scope("admin")`.

The generator sets `app_name` in `src/auth.rs` from the `APP_NAME` constant in
`src/main.rs`, so generated auth pages name the app instead of "iron".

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

## Works with the rest of iron

The crate is an Iron package now: it depends on `iron` and reads the model's
`FIELDS` metadata plus the app's `Validate` implementation. It adds no
authentication and no policy. Pair it with:

- `iron::auth` for sign-in and `Context::current_user()` in the guard;
- `iron-policy` for per-record rules (the admin's guard decides who may enter;
  a policy decides which posts a signed-in editor may change);
- `iron-pagination` for the application's own pages; the admin index uses it
  too, with a bounded page window.

`crates/iron-admin` has no dependency beyond `iron`, `iron-pagination`,
`serde_json` and `percent-encoding`, all already in the workspace.
