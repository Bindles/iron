> **No authentication.** This crate has no sign-in page, no roles and no
> policy. An application that mounts `AdminController` without its own guard
> has an open admin. `iron generate admin` is fail-closed by default: it writes
> a `GuardedAdmin<M, R>` wrapper that returns 403 until the application fills
> in its check. The **Guard it** section shows how.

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

The generator's default route uses the fail-closed wrapper it writes into
`src/admin.rs`:

```rust
pub fn draw(app: &mut Application) {
    app.routes().namespace("admin", |routes| {
        // Fail-closed by default: GuardedAdmin returns 403 until its
        // `run_filter` is configured in src/admin.rs.
        routes.resources::<crate::admin::GuardedAdmin<
            crate::models::Post,
            crate::admin::PostsAdmin,
        >>("posts");
    });
}
```

The router gives the controller the name `admin/posts` and the paths
`/admin/posts`. The controller name decides the log label and the base path;
the admin builds its own HTML, so no view files are needed. `GuardedAdmin`
returns `R::resource_name()` from `controller_name()`, so wrapping a resource
does not change its route names or paths.

Mounting `iron_admin::AdminController<M, R>` directly is also possible. Only do
it when your own filter or wrapper runs first; the crate cannot enforce a
guard on a bare controller.

## Generate it

```sh
iron generate admin posts
```

The model must exist first. The generator writes `src/admin.rs` (or appends one
resource to it), adds `mod admin;`, and inserts the namespace block after the
`// iron:routes` marker in `src/routes.rs`. It refuses a missing model and names
the path it looked for. It also adds the sibling `iron-admin` path to
`Cargo.toml`, next to the existing `iron` dependency; a project from `iron new`
gets that dependency only when it generates an admin.

### Fail-closed by default

Without flags, the generator writes one generic wrapper into `src/admin.rs`:

```rust
pub struct GuardedAdmin<M, R> {
    ctx: Option<iron::Context>,
    _marker: std::marker::PhantomData<(M, R)>,
}
```

The wrapper implements `iron::Controller` and adds one filter,
`admin_authorize`. Its generated `run_filter` returns
`Error::forbidden("the admin guard is not configured")` whenever it runs. The
refusal happens in Iron's filter phase, before `AdminController` runs: no admin
layout is rendered and no query runs. Iron checks CSRF before filters, so an
unsafe request with a missing or bad token fails CSRF with 422 first; a request
that reaches the guard gets 403. All seven actions — index, show, new, create,
edit, update and destroy — are forwarded through `AdminController`, and
`into_context` puts the request context back after each action so session and
flash changes are committed.

The generated route uses the wrapper automatically:

```rust
routes.resources::<crate::admin::GuardedAdmin<
    crate::models::Post,
    crate::admin::PostsAdmin,
>>("posts");
```

The route comment says the admin is fail-closed and points at
`GuardedAdmin::run_filter` in `src/admin.rs`.

### Opt out with `--no-guard`

```sh
iron generate admin posts --no-guard
```

`--no-guard` is an explicit opt-out. It writes no wrapper and mounts the
controller directly:

```rust
routes.resources::<iron_admin::AdminController<
    crate::models::Post,
    crate::admin::PostsAdmin,
>>("posts");
```

The route comment warns that the route is open unless an outer guard protects
`/admin`. Use this only when the application already has middleware or a
wrapper in front of the admin namespace, or in a test with its own guard.
`destroy admin` refuses `--no-guard`.

### Adding and regenerating resources

- The wrapper is generic over `<M, R>`, so a second `iron generate admin comment`
  reuses the existing `GuardedAdmin` in `src/admin.rs`; it does not add a second
  wrapper.
- If `src/admin.rs` already exists without a wrapper and the generator is run
  without `--no-guard`, the wrapper is appended once. An admin generated with
  `--no-guard` can therefore be upgraded by rerunning the command.
- A known route block for the same resource — guarded, direct or the older TODO
  template — is replaced in place, including blocks formatted across lines or
  saved with CRLF line endings. Regenerating with or without `--no-guard` does
  not add a duplicate route. Commented-out routes are ignored.
- A custom admin route is not guessed at. When the guard is requested, the
  generator returns an error before changing `Cargo.toml`, `src/routes.rs` or
  `src/admin.rs`; rerun with `--no-guard` to accept the custom route. With
  `--no-guard`, a custom route is left unchanged and reported.
- Switching the last guarded resource to `--no-guard` removes the exact,
  untouched `GuardedAdmin` block from `src/admin.rs` so the app has no dead
  wrapper warning. A wrapper the application has edited is kept.
- `--pretend` prints the files and changes and writes nothing.

The blog demo in `examples/blog` is the end-to-end example with a configured
guard: `GuardedPostsAdmin` in `examples/blog/src/admin.rs` checks
`Context::current_user()` and an email allowlist, returns 403 before the admin
runs, and wraps `AdminController<Post, PostsAdmin>`. Its index and create
requests run on memory, JSON and SQLite in `examples/blog/tests/admin.rs`; the
suite covers search, pagination, edit, delete, CSRF and the guard.

## Guard it

The crate deliberately has no `AdminPolicy` and no authorization hook. The
application owns the guard. The generated `GuardedAdmin<M, R>` is the
application's own controller wrapper; replace the TODO in its `run_filter`
with the application's check.

```rust
use iron::prelude::*;

fn filters(&self) -> Vec<Filter> {
    vec![Filter::new("admin_authorize")]
}

async fn run_filter(&mut self, name: &str) -> Result<()> {
    if name == "admin_authorize" {
        // `current_user` is available when the app installs `iron::auth`
        // and enables its `auth` feature.
        let user = self.context().current_user().await?;
        if !user.is_some_and(|user| user.email == ADMIN_EMAIL) {
            return Err(Error::forbidden("sign in first"));
        }
    }
    Ok(())
}
```

Each generated forwarding action follows the same pattern:

```rust
async fn index(&mut self) -> Result<Response> {
    let context = self.ctx.take().expect("the admin context is present");
    let mut admin = AdminController::<Post, PostsAdmin>::new(context);
    let result = admin.index().await;
    self.ctx = Some(admin.into_context());
    result
}
```

`show`, `new_form`, `create`, `edit`, `update` and `destroy` forward the same
way. A refused request never reaches the admin: Iron renders its own 403 page,
and the admin layout and any query are never built. A request that passes the
filter reuses the same session, CSRF token and flash; `into_context` is what
keeps a create, update or delete flash from being lost.

If the application has several admin resources, one generic `GuardedAdmin` in
`src/admin.rs` covers all of them because the resource's `controller_name()`
comes from `R::resource_name()`. To use a different guard per resource, write a
separate wrapper or extend `run_filter` to branch on `R::resource_name()`.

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

## Follow-up map

The detailed plan and acceptance tests for the next admin cards live in
[`specs/05-admin.md`](https://github.com/Bindles/iron/blob/main/specs/05-admin.md#follow-up-map). In short:

| Item | Status | Summary |
|---|---|---|
| Generate safe guard | Done | Default generated routes use fail-closed `GuardedAdmin<M, R>`; `--no-guard` is the explicit opt-out; upgrades handle formatted, CRLF and legacy routes safely. |
| Add admin roles | Planned | Keep roles in the application's user source; the guard reads the current user and a role or membership check. |
| Confirm admin deletes | Planned | Add a no-JavaScript GET confirmation page before the existing CSRF-protected POST destroy. |
| Add relation fields | Planned | Replace numeric foreign-key inputs with selects that load labels, with a safe fallback for large or missing tables. |
| Admin dashboard | Planned | Add a compile-time list of resources with links to each admin index, behind the same guard. |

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
