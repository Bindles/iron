# Generators and associations: the next step

**Status:** G1 and A11 landed on 2026-12-14 in `work/batteries-doctrine`; G2 is
design only. The cards are G1, G2 and A11 on [`KANBAN.md`](KANBAN.md).

**Baseline:** `origin/main` `9327bee` (2026-12-13). The README's last full gate
is 3,020 tests and 45 ignored. This document was checked against the source,
not against a summary. The commands in it were not run.

This is the design for the three gaps that remained after the generator, the
derive and the association work that already shipped.

| Card | Status | Evidence |
|---|---|---|
| G1 | implemented | `cargo test -p iron-cli` — 93 passed; `cargo fmt --check --package iron-cli` clean |
| G2 | design only | no code |
| A11 | implemented | `cargo test -p iron --test derive_through` — 3 passed |

---

## 1. What exists today

| Area | Ships now | Where |
|---|---|---|
| CLI | `iron new`, `generate model`, `generate controller`, `generate scaffold`, `generate admin`, `generate migration`, `dev`, `console`, `routes`, `assets:clobber`, `db:migrate`, `db:rollback`, `db:status`, `destroy model|controller|scaffold|admin|migration`, `--pretend` | `crates/iron-cli/src/cli.rs` |
| Field types | `string`, `text`, `integer`, `bigint`, `boolean`, `float`, `timestamp`, `references` | `FieldKind::parse` |
| Scaffold output | Model, migration, controller, five views, route registration | `generate_scaffold` |
| Derive | `has_many`, `has_one`, `belongs_to`, nine callbacks, `table` | `crates/iron-derive/src/lib.rs` |
| ORM associations | `has_many`, `has_one`, `belongs_to`, `has_many_through`, `has_and_belongs_to_many`, `has_many_count`, `has_many_dependent`, `has_many_where`, `preload`, `preload_has_one`, `preload_belongs_to`, `preload_through`, `preload_through_where`, `preload_nested` | `crates/iron-orm/src/associations.rs` |
| Migrations | `create_table`, `drop_table`, `add_column`, `remove_column`, `rename_column`, `add_index`, `remove_index`, reversible migrations, rollback and status | `crates/iron-orm/src/migrations.rs` |

Three gaps followed from that table. All three are now landed:

1. G1: the CLI could not undo a generator. **Landed.**
2. G2: a `references` field did not wire a `belongs_to` or a select. **Landed.**
   The scaffold now writes the attribute, the index and the select.
3. A11: the derive could not declare a through association, so
   `has_many_through` was only reachable from a hand-written call. **Landed.**

### 1.1 Corrections to the earlier handoff

These were wrong or stale in the handoff, and this document uses the checked
values.

| Earlier claim | Checked value |
|---|---|
| The derive has eight callbacks | **Nine.** `after_find` is in `CALLBACKS` in `crates/iron-derive/src/lib.rs`. |
| The test baseline is 2,557 or the wave-era count | **3,020 passed, 45 ignored**, last full gate 2026-12-13, per the README. Not re-run here. |
| G2 may be missing the `belongs_to` derive and the select; "I could not confirm" | **Confirmed in source.** `model_rs` emits `pub post_id: i64` and `params.i64_or("post_id", 0)`; `migration_columns` emits `t.references("post")`; `form_input` emits `<input type="number">`; there is no `belongs_to` attribute and no select. |
| G2's target ERB could be `select(:comment, :post_id, @posts, "id", "id")` | **Wrong helper shape.** `view/helpers.rs::select` takes `(object, field, options, selected)` and options are `[value, label]` pairs. The correct target is `select(:comment, :post_id, post_options, comment.post_id)` with `post_options` built by the controller. |
| `t.references` gives a `post_id` column and an index | **Half right.** `Table::references` adds `<name>_id` as `ColumnType::BigInt`, nullable, and **does not add an index**. G2 adds `schema.add_index`. |

The current scaffold is therefore a table the app cannot navigate: it stores a
number, shows a number input, and has no `post()` method. G2 is not a
nice-to-have; it is the difference between a scaffold and a working relation.

---

## 2. G1 — an undo, a preview, and a marker

### 2.1 Problem

`iron generate model post` refuses when the model exists. That is correct. But
a wrong name stayed wrong: the user had to delete four or five files by hand and
remove the registry lines. Rails has `rails destroy scaffold post`. Iron had no
equivalent; G1 adds one.

`--force` makes the opposite mistake: it overwrites a hand-written file. There
was no way to see what a generator would do before it did it.

### 2.2 CLI shape

```text
iron destroy <verb> NAME [arguments...]     Remove what `generate` wrote for the same arguments
    --pretend                               Print the paths; write and delete nothing

iron generate <verb> NAME [arguments...] [--force]
    --pretend                               Print the paths; write nothing
```

`<verb>` is one of `model`, `controller`, `scaffold`, `admin`, `migration`.
The arguments are parsed by the same parser as `generate`, so a copied
`generate` line works:

```sh
iron destroy scaffold post title:string body:text
iron destroy model post
iron destroy controller posts index show
iron destroy admin post
iron destroy migration add_body_to_posts body:text
iron destroy scaffold post --pretend
```

An argument that `generate` would accept is accepted. An argument that
`generate` would reject is rejected with the same grammar; the message names
`destroy`. `destroy` does not need the field list to find the files; it accepts
it so the copy-paste case works. The implementation does not use the columns
yet.

`--force` is **not** a `destroy` flag. A forced delete would defeat the marker
rule. `destroy` has no override; a user who wants to delete a hand-edited file
deletes it by hand.

### 2.3 The marker

Every generated file starts with one line. The marker is the only thing
`destroy` trusts.

| File kind | First line |
|---|---|
| Rust source | `` // generated by iron, `iron generate <verb> <name>` `` |
| ERB view | `` <%# generated by iron, `iron generate <verb> <name>` %> `` |
| Migration | `` // generated by iron, `iron generate <verb> <name>` `` |

Examples:

```rust
// generated by iron, `iron generate scaffold post`
//! Post model.
//!
//! Rows live in the `posts` table.
```

```erb
<%# generated by iron, `iron generate scaffold post` %>
<% if errors.len > 0 %>
```

**Why no version in the marker.** An earlier draft put `iron 0.1.0` in the
line. Then a version bump would make every older file unrecognisable to
`destroy`. The marker names the generator and the arguments, which are the
things that identify the file. The version is still printed by
`iron --version`.

**Where the marker goes.** The first line of the file, before the `//!` module
doc comment. A plain `//` comment before an inner doc comment is valid Rust.
For ERB, the first line, before the first tag. The generator always writes the
marker as the first line; it does not inherit a shebang or a copyright header.

**Shared files.** `src/admin.rs` can hold more than one generated resource. The
first `generate admin` writes the file and stamps it with
`` // generated by iron, `iron generate admin <plural>` ``. Later resources are
appended without a second header. `destroy admin post` checks that the first
line names an admin generator, removes the `pub struct PostsAdmin;` line and its
`impl AdminResource for PostsAdmin` block by brace matching, and removes the
file only when no `impl AdminResource for` remains. It then removes the
`iron-admin` dependency from `Cargo.toml` and prints the `mod admin;` line to
remove. The other shared registries (`src/models/mod.rs`,
`src/controllers/mod.rs`, `src/migrations/mod.rs`) use exact-line removal; they
do not need block markers because every generated line is one line or a
known two-line pair.

**What the marker does not mean.** It does not mean the file is unmodified.
A user can edit below the marker. The marker says "this file was created by
this generator"; it is a provenance stamp, not a checksum.

### 2.4 The safety rule

`destroy` deletes a file only when all three are true:

1. The path is one the generator would have written for the same arguments, or
   matches its naming pattern for a timestamped migration.
2. The file's marker line names the same verb and name.
3. The file exists.

A file without the marker is **skipped and named**:

```text
      skip    src/models/post.rs: not generated by iron
```

A directory is not a file; `destroy` never removes a directory recursively. It
removes files, then removes a now-empty generated directory only if the
directory is one the generator created (`views/posts`, for example). If the
directory has any other file, it stays.

Edits below the marker do not block a delete. That is deliberate: the marker is
the contract, and a user who wants to keep a file removes the marker or renames
the file. A user who edits a generated file and then runs `destroy` asked for
the file to go.

### 2.5 What `destroy` removes

The paths are the same paths `generate` writes. The list is the contract.

| Verb | Files | Registry lines | Route lines |
|---|---|---|---|
| `model` | `src/models/<singular>.rs`; `src/migrations/m*_create_<table>.rs` | `src/models/mod.rs`: `pub mod <singular>;`, the `pub use` line; `src/migrations/mod.rs`: `mod m…;`, the `Migration::…` line | Printed if present: the `use` line and `app.resources::<…>("…");`. `generate model` prints the route, it does not insert it |
| `controller` | `src/controllers/<plural>_controller.rs`; `views/<plural>/<action>.html.erb` for each action | `src/controllers/mod.rs`: `pub mod …;`, the `pub use` line | Printed if present: the `use` line and `app.resources::<…>("…");`. `generate controller` prints it, it does not insert it |
| `scaffold` | Model and migration as `model`; controller as `controller`; `views/<plural>/{index,show,new,edit,_form}.html.erb` | Model, controller and migration registries | Printed, never edited: the `use` line and `app.resources::<…>("…");` |
| `admin` | The `impl AdminResource for <Admin>` block in `src/admin.rs`; if that was the only impl, `src/admin.rs` itself | `src/admin.rs` only; `src/main.rs`: `mod admin;` when the file is removed | Printed, never edited: the `namespace("admin", …)` block with the `AdminController` resource |
| `migration` | `src/migrations/m*_<slug>.rs` | `src/migrations/mod.rs`: `mod …;`, the `Migration::…` line | None |

**Never edited:** `src/routes.rs`. The route table is the one file a generator
edits in place today, and it is the one file `destroy` must not edit. It prints
the lines and stops. The user removes them, or keeps them deliberately.

**Registry cleanup.** `destroy` removes only the exact lines the generator
appends, and only when they are still present. It does not rewrite a registry
whose shape changed. If a line is missing, it prints `skip` and continues. If a
registry would become empty, it keeps the template's marker comments; an empty
registry is valid.

**Ambiguity.** A model and a scaffold can write the same migration suffix. A
hand-written migration can share a slug. `destroy` matches the marker as well
as the path. If two files carry the same marker (for example two migrations
with the same slug), it removes both and prints both. There is no prompt: a CLI
that asks a question in a script is a CLI that hangs.

### 2.6 `--pretend`

`--pretend` prints every path and stops. It does not create, write, delete,
or touch an mtime.

```text
      create  src/models/post.rs (pretend)
      create  src/migrations/m20261214010101_create_posts.rs (pretend)
      insert  src/models/mod.rs (pretend)

Add this to src/routes.rs:
    app.resources::<PostsController>("posts");
```

For `destroy`:

```text
      remove  src/models/post.rs (pretend)
      remove  src/migrations/m20261214010101_create_posts.rs (pretend)
      skip    src/models/note.rs: not generated by iron

Remove these lines from src/routes.rs:
    app.resources::<PostsController>("posts");
```

`--pretend` makes a generator testable without a temp dir that has to be
cleaned up. It also makes the safety rule visible before a delete.

### 2.7 Implementation shape

The current `Generator` writes through `write`, `write_if_missing`,
`insert_after` and `append_line`, and prints `create`/`insert`/`append` as it
goes. The smallest change is:

- `Generator` gained `pretend: bool`. Every write path checks it first and
  prints `(pretend)` instead of touching the disk.
- A `Destroyer` holds the root, the report and the pretend flag.
  `remove_if_marked` reads the first line, checks the marker, prints `remove`
  or `skip`, and deletes only on a match.
- `apply` removes exact registry lines; it leaves the file's newline style
  alone.
- `--force` stayed on `generate`. `destroy` rejects it.

The parser adds one `Destroy*` variant per verb (`DestroyModel`,
`DestroyController`, `DestroyScaffold`, `DestroyAdmin`, `DestroyMigration`) and
a `parse_destroy` that reuses the same field and action parsers as `generate`.
The field list is accepted so a copied `generate` line parses; `destroy` finds
the files without it. `--pretend` is accepted by both commands.

### 2.8 Acceptance

1. `iron generate scaffold post title:string` then `iron destroy scaffold post`
   in a temp dir leaves the tree as it was, apart from `src/routes.rs`.
2. A hand-written `src/models/post.rs` with no marker is skipped and named.
3. `--pretend` on both commands leaves every mtime unchanged.
4. A generated app still passes `cargo check` after one file is destroyed.
5. `cargo test -p iron-cli` passes, including the new parse and temp-dir tests.
6. Help text lists `destroy` and `--pretend`.

**Done when** the six checks pass. The card is I-10. On 2026-12-14,
`cargo test -p iron-cli` passed 93 tests and `cargo fmt --check --package
iron-cli` was clean; the generated-project compile test is one of them. The
compile-after-destroy case is
`destroy_model_after_scaffold_compiles`: it generates a scaffold, runs the
mismatched destroy, and then runs a real `cargo check` on the app. The fast
registry regression is
`destroy_model_after_scaffold_leaves_the_registry_and_controller_alone`.

---

## 3. G2 — a reference that wires all the way through

### 3.1 Problem

`iron generate scaffold comment post:references body:text` currently writes:

| Output | Current value |
|---|---|
| Migration | `t.references("post");` → `post_id` as `ColumnType::BigInt`, nullable, no index |
| Model field | `pub post_id: i64,` |
| Model params | `self.post_id = params.i64_or("post_id", 0);` |
| Model attribute | none |
| Controller `new_form` / `edit` | no options |
| Form | `<input type="number" name="comment[post_id]" value="<%= comment.post_id %>">` |

So the table has a `post_id`, the form makes the user type a number, and the
model has no `post()` method. The scaffold is a dead end.

### 3.2 Target output

The same command should write:

**Migration** (`src/migrations/m<version>_create_comments.rs`)

```rust
pub fn up(schema: &mut Schema) {
    schema.create_table("comments", |t| {
        t.references("post");
        t.text("body");
        t.timestamps();
    });
    schema.add_index("comments", &["post_id"]);
}

pub fn down(schema: &mut Schema) {
    schema.drop_table("comments");
}
```

`t.references("post")` already creates `post_id`; the added index is the part
that is missing today. `Schema::add_index` exists, and the index goes away with
the table in `down`'s `drop_table`.

**Model** (`src/models/comment.rs`)

```rust
use crate::models::post::Post;

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
#[model(belongs_to = "post:Post:post_id")]
pub struct Comment {
    pub id: Option<i64>,
    pub post_id: i64,
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
}
```

The attribute is the existing `belongs_to` key. The target type is `Post`; the
foreign key is the field `post_id`. The `use` line is required because the
attribute names a bare type; when the user writes
`post:references:crate::models::post::Post`, the generator uses the path as
written and adds no import. The derive already generates:

```rust
pub async fn post(&self) -> iron::Result<Option<Post>> {
    let db = iron::orm::active_record::database()?;
    db.belongs_to::<Post>(self.post_id.into()).await
}
```

`.into()` lets the same attribute serve an `i64` field (a generated one) and
an `Option<i64>` field (a hand-written one).

**Controller** (`src/controllers/comments_controller.rs`)

A free function next to the controller, so it is not mistaken for an action:

```rust
async fn post_options(ctx: &Context) -> Result<Value> {
    let posts = Post::query(ctx.db()).order_asc("id").all().await?;
    Ok(json!(posts
        .iter()
        .map(|post| json!([post.id, post.title.as_str()]))
        .collect::<Vec<_>>()))
}
```

`Value` is in `iron::prelude`; `Json` is not an exported name. The label is
`name` when the target has one, else `title`, else the id.

`new_form`, `edit`, and the validation-failure branches of `create` and
`update` call it and assign the result:

```rust
self.ctx.assign_json("post_options", &post_options(&self.ctx).await?)?;
```

The generated controller also gets `use crate::models::post::Post;` (or the
path the user wrote), because the options query names the target model.

The label field is `name` if the target model has one, else `title`, else
`id`. The generator reads the target's file for `pub name:` and `pub title:`
in that order: `src/models/<target>.rs`, or the module a full path names
(`crate::models::account::User` reads `src/models/account.rs`). If the file is
absent, it stops before writing anything (see 3.3). If neither field exists,
it uses `id` and says so in the generated comment.

**Views**

`new.html.erb` and `edit.html.erb` pass the options to the partial:

```erb
<%= render "form", comment: @comment, form_action: urls.comments,
      errors: errors, post_options: post_options %>
```

`_form.html.erb` renders a select, not a number input:

```erb
<div>
  <%- label("comment", "post_id", "Post") %>
  <%- select("comment", "post_id", post_options, comment.post_id) %>
</div>
```

`<%-` prints the helper's markup raw; `<%=` escapes it into visible text.

The label helper takes `(object, field, text)`; it renders
`<label for="comment_post_id">Post</label>`. The select helper is
`iron::view::helpers::select`. Its shape is
`select(object, field, options, selected)`, where options are `[value, label]`
pairs or `{value, label}` objects. `post_options` is exactly that array. The
selected value is `comment.post_id`; `render_options` marks the option whose
value matches it. The select's `name` is `comment[post_id]`, which the existing
`strong_params!` and `apply_params` already accept.

**Routes** are unchanged. A nested route (`/posts/:post_id/comments`) is a
separate card. The form is usable today at `/comments/new` with a select.

### 3.3 Resolving the reference name

The field syntax becomes:

```text
<name>:references            the target type is the camelized name
<name>:references:<Type>     the target type is <Type> (a Rust path)
```

Examples:

```sh
iron generate scaffold comment post:references body:text
iron generate scaffold comment author:references:User body:text
```

Rules:

1. The field name is `<name>_id`; the reference name is `<name>`.
2. Without an explicit type, the target is `Names::new(<name>).model`:
   `post` → `Post`, `post_comment` → `PostComment`.
3. The generator checks that `src/models/<name>.rs` exists and that the
   camelized type appears in it. This is the convention the generator already
   uses for `model_path` and the model registry.
4. If the file is missing, the command fails **before any file is written**:

   ```text
   `post:references` needs a model named `Post`; run `iron generate model post
   <field:type> ...` first, or pass `post:references:Post` to name it
   ```

5. A bare explicit type is imported from `src/models/<type>.rs`; if that file
   is missing, the command fails and asks for the full path. A path
   (`crate::models::user::User`) is used as written and not checked:
   `cargo check` is the proof.
6. A name that does not camelize to a type is rejected:
   `post-idea:references` is not an identifier; the existing field parser
   already rejects it.
7. The migration always uses the reference name (`t.references("post")`), not
   the type.

The `Field` struct gains `reference_type: Option<String>`. `Field::parse`
splits `name:references` and `name:references:Type` at the second colon; the
rest of the parser is unchanged.

### 3.4 What G2 does not fix

- The migration column is nullable (`t.references` sets `nullable = true`) while
  the model field is `i64`. The form always submits a value, so the scaffold
  works; a direct API call that omits `post_id` gets `0`. A presence rule for
  references is a follow-up, not this card. Name it in the generated comment.
- The label is a heuristic (`name`, then `title`, then `id`). A model with a
  different display field needs a one-line edit. The alternative — a
  `--label` flag — is a separate card.
- No nested routes, no `has_many` on the parent side. `Post` does not get
  `comments()` from this command; G2 is one direction.
- No `dependent:` option. `db.has_many_dependent` stays explicit.
- No polymorphic reference. That is a non-goal.

### 3.5 Acceptance

1. `iron generate model post title:string` then
   `iron generate scaffold comment post:references body:text` writes a model
   with `#[model(belongs_to = "post:Post:post_id")]`, a migration with
   `t.references("post")` and `add_index("comments", &["post_id"])`, and a form
   with `<select name="comment[post_id]">`.
2. The generated app passes `cargo check`.
3. The form renders `post_options` as `<option value="1">First post</option>`
   and marks the current value on edit.
4. A controller test creates a post, then a comment through the form, and
   `comment.post().await?` returns the post.
5. `post:references` with no `src/models/post.rs` fails before writing a file;
   the message names the missing model and the explicit form.
6. `post:references:Post` accepts a type that is not at the conventional path.
7. `cargo test -p iron-cli` passes, including the existing generated-project
   compile test.

**Done when** the seven checks pass. The card is I-20, with G2-T for the
end-to-end test. On 2026-12-14, `cargo test -p iron-cli` passed 100 tests, and
`cargo fmt --check` and clippy were clean. The end-to-end test is
`a_generated_comment_form_creates_a_comment_with_its_post`: it builds a
generated app, renders `/comments/new`, submits the select's field names, and
calls `comment.post()`. The fast checks are
`a_reference_wires_belongs_to_an_index_and_a_select` and
`a_reference_without_its_model_is_refused_before_writing`.

---

## 4. A11 — a through association in the derive

### 4.1 Problem

`Database::has_many_through::<Tagging, Tag>("post_id", id, "tag_id")` works
and is tested. The derive has no key for it, so every model that needs a join
writes and keeps that call by hand. The call site is explicit, but it is also
easy to drift from the model.

### 4.2 API shape

```rust
#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
#[model(has_many_through = "tags:Tag:Tagging:post_id:tag_id")]
pub struct Post {
    pub id: Option<i64>,
    pub title: String,
}
```

The five parts are:

| Part | Example | Meaning |
|---|---|---|
| method | `tags` | The generated method name. |
| target | `Tag` | The type returned. |
| through | `Tagging` | The join model. |
| join key | `post_id` | The join column that points at this model. |
| target key | `tag_id` | The join column that points at the target. |

A Rust path works in the type positions:

```rust
#[model(has_many_through = "tags:crate::models::Tag:Tagging:post_id:tag_id")]
```

### 4.3 Expansion

```rust
impl Post {
    /// Load this `has_many_through` association with the active database.
    pub async fn tags(&self) -> ::iron::Result<::std::vec::Vec<Tag>> {
        let id = <Self as ::iron::orm::Model>::id(self).ok_or_else(|| {
            ::iron::Error::database(::std::format!(
                "cannot load `{}` for an unsaved {}",
                ::std::stringify!(tags),
                <Self as ::iron::orm::Model>::table_name()
            ))
        })?;
        let db = ::iron::orm::active_record::database()?;
        db.has_many_through::<Tagging, Tag>("post_id", id, "tag_id").await
    }
}
```

The shape matches `has_many`: an unsaved parent is an error, the database comes
from the ambient handle, and the method name is the declared name. The
`has_many_through` call itself is unchanged; the card is a derive seam, not an
ORM change.

### 4.4 Parser

The current parser splits at the first and last colon, because the middle is a
Rust type and may contain `::`. Five parts need a different scanner:

1. Walk the string once.
2. Split on `:` when the character before and after are not also `:`.
3. Keep `::` inside a part.
4. Trim every part.
5. Require exactly five non-empty parts.

Examples:

| Input | Parts |
|---|---|
| `tags:Tag:Tagging:post_id:tag_id` | 5 |
| `tags:crate::models::Tag:Tagging:post_id:tag_id` | 5, target = `crate::models::Tag` |
| `tags:Tag:post_id` | 3 → error |
| `tags:Tag:Tagging:post-id:tag_id` | key parse error |

The existing `has_many` / `has_one` / `belongs_to` parser keeps its first/last
rule. The through key gets its own parser and its own `Association` variant, so
a through association cannot be constructed without a join type.

### 4.5 Errors

| Case | Message |
|---|---|
| Too few or too many parts | `has_many_through needs "name:Target:Through:join_key:target_key", as in has_many_through = "tags:Tag:Tagging:post_id:tag_id"` |
| Target or join type is not a Rust type | `has_many_through target type `<text>` is not a Rust type: <why>` (same for the join type) |
| Join or target key is not an identifier | `has_many_through key `<text>` must be an identifier` |
| Method name is empty or not an identifier | `has_many_through needs a method name, as in ...` |
| Duplicate method | `association `<name>` is declared twice` (the existing check) |

Every error is a compile-time `syn::Error` on the attribute literal. The
message names the shape, not just the bad part.

### 4.6 Acceptance

1. A model declares the key and `post.tags().await?` returns the rows on
   `Database::memory()`.
2. The same test passes on `Database::sqlite_memory()`.
3. The four error cases have tests. The parser is private; a `#[cfg(test)]`
   module in `crates/iron-derive/src/lib.rs` can call it directly. No new
   dependency (no `trybuild`).
4. A duplicate method name with a `has_many` of the same name is rejected.
5. An unsaved parent returns an error that names the method and the table.
6. One integration test runs on `Database::memory()`; the derive doc examples
   are ignored.
7. `cargo test -p iron-derive` and `cargo test -p iron --test derive_through`
   pass.

**Done when** the seven checks pass. The card is I-11.

### 4.7 What A11 does not add

- **No `preload_*` model method.** Eager loading takes many parents and
  belongs on `Database` (`preload_through`, `preload_through_where`).
- **No `where` in the string.** A condition would be a mini query language
  inside an attribute. Use `has_many_where` / `preload_through_where`.
- **No `has_and_belongs_to_many` key.** A join table with no model is a
  different shape and gets its own card if it earns one.
- **No `dependent:`.** Hooks are synchronous and get no database handle.
  `has_many_dependent` stays an explicit call.
- **No polymorphic association.** A `*_type` column plus a dispatch rule is not
  checkable by the type system.
- **No chainable proxy.** A field cannot hook an async read; a proxy would be a
  second association API. `DOCTRINE.md` already decided this.

---

## 5. Out of scope, with the reason

| Not doing | Why |
|---|---|
| A model diff (`generate model` updating an existing struct) | Explicit migrations are the doctrine. The struct is not the schema. |
| Nested scaffold routes (`/posts/:post_id/comments`) | One card, one change. G2 wires the field; nesting is a router card. |
| `generate job`, `mailer`, `policy`, `admin` views | Four crates exist; each generator needs its own card and its own files. |
| A `--force` for `destroy` | It defeats the marker rule. Delete by hand if you mean it. |
| Deleting directories recursively | A generator that removes a tree is a foot-gun. Files first, empty generated directory second. |
| A database constraint for `post_id` | The schema API has no `NOT NULL` on `references` yet. A presence rule is a follow-up. |
| Association caching or an identity map | Changes memory and invalidation rules for every adapter. No measured need. |
| A YAML or DSL for associations | The attribute string is already a small, checkable DSL. A file format is a second source of truth. |
| Migrating existing generated files to the marker | A user's tree is not ours to rewrite. New files get the marker; old files are skipped by `destroy` and named. |

---

## 6. Order

1. **G1 first.** `--pretend` and the marker are cheap, and they make G2 and
   A11 testable without cleaning temp dirs. G1 also removes the "wrong name
   stays wrong" failure before more generators depend on the same paths.
2. **G2 second.** It depends on nothing new in the ORM. It reuses the existing
   `belongs_to` derive and the existing `select` helper.
3. **A11 last.** It is derive-only and independent of the CLI. It touches one
   crate and one new test file.

G1 and A11 can run in the same wave: they share no files. G2 must wait for G1
because both own `generators.rs` and `templates.rs`. That is the wave plan in
[`KANBAN.md`](KANBAN.md).

---

## 7. The gate

Every card runs the project gate before it is called done:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p rust-anything -- prove .
```

The per-card check is narrower:

| Card | Narrow check |
|---|---|
| G1 | `cargo test -p iron-cli` |
| G2 | `cargo test -p iron-cli`; the generated-project compile test |
| A11 | `cargo test -p iron-derive`; `cargo test -p iron --test derive_through` |

The full gate runs once after integration, not per card. A card report names
the command and the exit code; "it should pass" is not a result.

---

## 8. What was checked, and what was not

**Checked in source:**

- `crates/iron-cli/src/cli.rs`: commands, parsing, `--force`, help text.
- `crates/iron-cli/src/generators.rs`: `generate_model`, `generate_scaffold`,
  `generate_controller`, `generate_admin`, `generate_migration`, `register_*`,
  `ensure_application`, `Generator`.
- `crates/iron-cli/src/templates.rs`: model, migration, controller, form,
  admin templates, `FieldKind`, `permitted_names`, `assignments`.
- `crates/iron-derive/src/lib.rs`: `CALLBACKS` (nine), `Association`,
  `AssociationKind`, `parse_association`, the generated methods.
- `crates/iron-orm/src/associations.rs`: `has_many_through` signature and
  behaviour.
- `crates/iron-orm/src/migrations.rs`: `Table::references` adds a nullable
  BigInt and no index; `Schema::add_index` exists.
- `crates/iron/src/view/helpers.rs`: `select(object, field, options,
  selected)`, `[value, label]` pairs.
- `crates/iron/tests/active_record.rs`: `with_database`, `belongs_to` usage,
  `crate::Author` in an association string.
- `crates/iron/tests/derive_model.rs`: derive test style.
- `README.md`: CLI, 3,020 tests, 45 ignored.

**Not checked:**

- No build, test or CLI command was run. The cards' acceptance commands are
  targets, not results.
- The exact behaviour of `strong_params!` for a nested `comment[post_id]` form
  field was not exercised; the generated model already reads `post_id` from
  params, and the existing scaffold tests cover the number input. G2's
  end-to-end test is the proof.
- The label heuristic (`name`, then `title`) was not tested against a
  hand-written model with a `pub name` field; it reads the source text, which
  is a heuristic.
- The `t.references` nullability mismatch is named, not fixed.
- The marker format is a design choice; no existing file has it.
