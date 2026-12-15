# Three specs: ORM, views, admin

Status: approved. The decisions are locked in the table below. Work runs one
card at a time, in the order 01 ORM → 04 views → 05 admin.

Order: **01 ORM → 04 views → 05 admin**. Each spec is one branch, one card at a
time, and the full gate after every card.

## What I found in the tree

Iron is not a greenfield. The 0.1.0 tree already has:

| Area | Already there |
|---|---|
| Routing | `resources`, `namespace`, `scope`, nested, shallow, constraints, member/collection, path helpers |
| Controllers | `Controller` trait, filters, strong params, session, flash, CSRF, `rescue_from`, formats, streaming |
| ORM | `#[derive(Model)]`, query builder, associations, eager loading, 8 callbacks, dirty tracking, nested attributes, transactions, validations, 5 adapters |
| Migrations | schema builder, reversible migrations, rollback, status |
| Views | ERB subset, layouts, partials, `content_for`, filters, form builder, assets, i18n |
| CLI | `new`, `generate model/controller/scaffold/migration`, `routes`, `db:*`, `console`, `dev` |

So "do 1, 4, 5" cannot mean "build them from zero". It means:

1. **ORM** — make it a crate the Rust ecosystem can use without Axum, and close
   five ActiveRecord gaps.
4. **Views** — make it a crate the ecosystem can use without Axum, and close the
   helper and form gaps that the admin needs.
5. **Admin** — build the missing ActiveAdmin-shaped layer on top of both.

## The three specs

| Spec | Crate | Why |
|---|---|---|
| [01 ORM](01-orm.md) | `iron-foundation`, `iron-orm` | An ORM behind the whole web stack is not reusable. Model metadata and the remaining gaps fix that. |
| [04 Views](04-views.md) | `iron-view` | A template engine that needs `iron` cannot be used by an Axum or Actix app. |
| [05 Admin](05-admin.md) | `iron-admin` | Iron has scaffolds but no reusable admin UI. |

## Crate graph after the work

```text
iron-foundation  Error, Result, Status, http vocabulary, inflect, time
   |  (no axum, no tokio)
   +-- iron-orm     Models, queries, migrations, adapters
   +-- iron-view    ViewEngine, helpers, forms, i18n, assets
          \        /
           iron        Controllers, router, session, flash, server
             |
          iron-admin   Core HTML + Iron adapter + generator
          (core: iron-foundation + iron-orm; the Iron feature adds iron)
```

`iron` re-exports every moved module under its old path. `iron::orm::Model`,
`iron::view::ViewEngine`, `iron::Error` and `iron::Result` keep working. The
suite is the proof.

## The gate

Every card ends with:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p rust-anything -- prove .
```

Plus the card's own exit test. No new dependency without a stated reason. No
public rename or removal; additions only, unless a card argues the break.

## Decisions (locked)

| # | Decision | Answer |
|---|---|---|
| D1 | What does "do 1 and 4" mean? | Extract both into crates, then close the gaps. |
| D2 | Which ORM work? | The full set: O2, O4–O10. |
| D3 | Which view work? | The listed six helpers and five widgets (V1–V5). |
| D4 | How does an admin resource register? | Typed `AdminController<M, R>` through `resources`. |
| D5 | How does the admin authorize a user? | No auth in the crate. The app wraps the admin in its own filter. |
| D6 | The Devise current-user API? | Not needed: D5 removed the seam. |
| D7 | What is in admin v1? | CRUD, search, sort and pagination. No dashboard. |
| D8 | Publish name? | `ironrails`, with `iron` kept as the library name. |
| D9 | Workflow? | Branch, one commit per card, no push. |

D5 has one consequence that the specs state plainly: the admin crate has no
`AdminPolicy`. It is an ordinary controller, and an app that mounts it without
a guard has an open admin. That is an honest, documented edge, not a hidden
default. The generator writes a TODO beside the route and the README shows the
guard.

## What is deliberately not here

- Ruby semantics: open classes, `method_missing`, monkey-patching.
- An association proxy that chains (`post.comments.published`). Iron's call-site
  helpers stay the one way.
- Database-level foreign keys and MVCC (D1 in `PORTING.md`).
- A second template engine, a second form API, or a second admin mechanism.
- A JavaScript client. The admin is server-rendered HTML and one stylesheet.
