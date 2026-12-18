//! The Iron adapter: a normal [`Controller`](iron::Controller).

use std::marker::PhantomData;

use iron::orm::{ColumnType, Database, Direction, Model, Validate};
use iron::prelude::*;
use iron::Params;
use iron_pagination::{Page, Paginator};
use serde_json::{Map as JsonMap, Value as Json};

use crate::field::ResolvedField;
use crate::render::{
    render_form, render_index, render_show, singular_label, FormAction, RenderContext,
};
use crate::resolve_fields;
use crate::resource::AdminResource;

/// One admin resource, mounted as an ordinary Iron controller.
///
/// `AdminController<Post, PostsAdmin>` answers the seven RESTful actions.
/// Search, sort, pagination, forms and the delete button are all plain HTML:
/// there is no JavaScript and no second routing mechanism.
///
/// There is **no authentication** here. Mount the namespace behind the
/// application's own guard; see the crate README. `iron generate admin` writes a
/// fail-closed `GuardedAdmin<M, R>` wrapper and mounts that by default; the
/// bare controller below is the explicit `--no-guard` form.
///
/// ```
/// use iron::prelude::*;
/// use iron_admin::{AdminController, AdminResource};
/// # use serde::{Deserialize, Serialize};
/// # #[derive(Default, Serialize, Deserialize, iron::Model)]
/// #
/// # struct Post { id: Option<i64>, title: String }
/// # impl iron::orm::Validate for Post {
/// #     fn validate(&self) -> iron::orm::Validation { iron::orm::Validation::new() }
/// # }
/// # struct PostsAdmin;
/// # impl AdminResource for PostsAdmin {
/// #     type Model = Post;
/// #     fn resource_name() -> &'static str { "posts" }
/// # }
/// fn mount(app: &mut Application) {
///     app.routes().namespace("admin", |routes| {
///         // Raw mount: put the namespace behind your own guard first.
///         routes.resources::<AdminController<Post, PostsAdmin>>("posts");
///     });
/// }
/// ```
pub struct AdminController<M, R> {
    ctx: Context,
    _marker: PhantomData<(M, R)>,
}

#[iron::async_trait]
impl<M, R> Controller for AdminController<M, R>
where
    M: Model + Validate + Default + Send + Sync + 'static,
    R: AdminResource<Model = M>,
{
    fn new(context: Context) -> Self {
        AdminController {
            ctx: context,
            _marker: PhantomData,
        }
    }

    fn context(&self) -> &Context {
        &self.ctx
    }

    fn context_mut(&mut self) -> &mut Context {
        &mut self.ctx
    }

    /// The resource's segment. The router adds the namespace, so this is
    /// `posts` inside `namespace("admin")`, and the controller is
    /// `admin/posts`.
    fn controller_name() -> String {
        R::resource_name().to_string()
    }

    async fn index(&mut self) -> Result<Response> {
        let fields = resolve_fields::<M, R>()?;
        let query = self.ctx.param("q").unwrap_or("").to_string();
        let sort = self.ctx.param("sort").map(str::to_string);
        let dir = match self.ctx.param("dir") {
            Some("desc") => "desc",
            _ => "asc",
        };
        let requested = self
            .ctx
            .param("page")
            .and_then(|page| page.parse::<u32>().ok())
            .unwrap_or(1)
            .max(1);
        let per_page = R::per_page().max(1);

        let mut builder = M::query(self.ctx.db());
        let search = sanitize_query(&query);
        let search_fields = R::search_fields();
        if !search.is_empty() && !search_fields.is_empty() {
            builder = builder.where_any(&search_fields, &format!("%{search}%"));
        }

        let sortable: Vec<&str> = fields
            .iter()
            .filter(|resolved| resolved.field.is_sortable())
            .map(|resolved| resolved.field.name())
            .collect();
        let (column, direction) = match sort.as_deref() {
            Some(name) if sortable.contains(&name) => (
                name,
                if dir == "desc" {
                    Direction::Desc
                } else {
                    Direction::Asc
                },
            ),
            _ => ("id", Direction::Desc),
        };
        builder = builder.reorder(column, direction);

        // Count first, then fetch one page: two statements even when the
        // requested page is past the end. Counting and fetching together would
        // pay for the rows on a page that is about to be clamped away.
        let mut paginator =
            Paginator::load(builder.clone(), Page::new(requested, per_page)).await?;
        // A page past the end still shows the last page, so a client sees rows
        // rather than an empty table. The fallback is rare; it costs one more
        // count and rows query.
        if paginator.is_out_of_range() {
            let last = Page::new(paginator.total_pages().max(1), per_page);
            paginator = Paginator::load(builder, last).await?;
        }

        let flash = self.flash_messages();
        let base_path = format!("/{}", self.ctx.target.controller);
        let effective_sort = sort.as_deref().filter(|name| sortable.contains(name));
        let html = render_index::<M, R>(
            &paginator,
            &RenderContext {
                base_path: &base_path,
                csrf_token: self.ctx.csrf_token(),
                flash: &flash,
                fields: &fields,
                query: &query,
                sort: effective_sort,
                dir,
            },
        );
        Ok(Response::html(html))
    }

    async fn show(&mut self) -> Result<Response> {
        let fields = resolve_fields::<M, R>()?;
        let id = self.ctx.id()?;
        let row = find::<M>(self.ctx.db(), id).await?;
        let flash = self.flash_messages();
        let base = self.base_path();
        let html = render_show::<M, R>(&row, &self.render_context(&base, &flash, &fields));
        Ok(Response::html(html))
    }

    async fn new_form(&mut self) -> Result<Response> {
        self.form_page(
            &M::default(),
            FormAction::Create,
            &Validation::new(),
            Status::OK,
        )
    }

    async fn create(&mut self) -> Result<Response> {
        self.persist(M::default(), FormAction::Create).await
    }

    async fn edit(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let row = find::<M>(self.ctx.db(), id).await?;
        self.form_page(&row, FormAction::Update, &Validation::new(), Status::OK)
    }

    async fn update(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let row = find::<M>(self.ctx.db(), id).await?;
        self.persist(row, FormAction::Update).await
    }

    async fn destroy(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let mut row = find::<M>(self.ctx.db(), id).await?;
        self.ctx.db().destroy(&mut row).await?;
        let message = format!("{} was deleted.", singular_label::<R>());
        self.ctx.flash_mut().notice(message);
        let base = self.base_path();
        Ok(self.ctx.redirect_to(base))
    }
}

impl<M, R> AdminController<M, R> {
    /// Take the request context back after the controller has run.
    ///
    /// An application that guards the admin wraps it in its own controller:
    /// the wrapper takes the context, forwards the action to
    /// [`AdminController`], and puts the context back so the rest of Iron's
    /// pipeline — session commit above all — still runs. Without that, the
    /// flash message from create, update or destroy would be lost.
    ///
    /// ```ignore
    /// let context = self.ctx.take().expect("the context is present");
    /// let mut admin = AdminController::<Post, PostsAdmin>::new(context);
    /// let result = admin.index().await;
    /// self.ctx = Some(admin.into_context());
    /// ```
    pub fn into_context(self) -> Context {
        self.ctx
    }
}

impl<M, R> AdminController<M, R>
where
    M: Model + Validate + Default + Send + Sync + 'static,
    R: AdminResource<Model = M>,
{
    /// The resource's path, from the routed controller name.
    fn base_path(&self) -> String {
        format!("/{}", self.ctx.target.controller)
    }

    fn flash_messages(&self) -> Vec<(String, String)> {
        self.ctx
            .flash()
            .iter()
            .map(|(kind, message)| (kind.to_string(), message.to_string()))
            .collect()
    }

    fn render_context<'a>(
        &'a self,
        base_path: &'a str,
        flash: &'a [(String, String)],
        fields: &'a [ResolvedField],
    ) -> RenderContext<'a> {
        RenderContext {
            base_path,
            csrf_token: self.ctx.csrf_token(),
            flash,
            fields,
            query: "",
            sort: None,
            dir: "asc",
        }
    }

    fn form_page(
        &mut self,
        row: &M,
        action: FormAction,
        errors: &Validation,
        status: Status,
    ) -> Result<Response> {
        let fields = resolve_fields::<M, R>()?;
        let flash = self.flash_messages();
        let base = self.base_path();
        let html = render_form::<M, R>(
            row,
            action,
            errors,
            &self.render_context(&base, &flash, &fields),
        );
        Ok(Response::html(html).with_status(status))
    }

    /// The one write path for create and update.
    ///
    /// Read-only and hidden fields are never read from the request. A missing
    /// non-boolean field keeps the row's current value; a missing checkbox is
    /// `false`, so unchecking clears it.
    async fn persist(&mut self, existing: M, action: FormAction) -> Result<Response> {
        let fields = resolve_fields::<M, R>()?;
        let params = self
            .ctx
            .params
            .nested(R::resource_name())
            .cloned()
            .unwrap_or_default();
        let mut record = existing.to_row()?.as_object().cloned().unwrap_or_default();
        let errors = apply_params(&mut record, &fields, &params);
        if !errors.is_empty() {
            // A coercion error must not throw away what the user typed: the
            // other fields in `record` are already updated, so re-render the
            // typed row (falling back to the existing one only when the whole
            // document cannot be deserialized).
            let typed = M::from_row(Json::Object(record)).unwrap_or(existing);
            return self.form_page(&typed, action, &errors, Status::UNPROCESSABLE_ENTITY);
        }

        let mut row = match M::from_row(Json::Object(record)) {
            Ok(row) => row,
            Err(error) => {
                let errors = Validation::new().add("base", error.message());
                return self.form_page(&existing, action, &errors, Status::UNPROCESSABLE_ENTITY);
            }
        };
        let errors = row.validate();
        if !errors.is_empty() {
            return self.form_page(&row, action, &errors, Status::UNPROCESSABLE_ENTITY);
        }

        self.ctx.db().save(&mut row).await?;
        let verb = match action {
            FormAction::Create => "created",
            FormAction::Update => "updated",
        };
        let message = format!("{} was {verb}.", singular_label::<R>());
        self.ctx.flash_mut().notice(message);
        let base = self.base_path();
        Ok(self.ctx.redirect_to(base))
    }
}

/// Find one row by primary key, without the trait's `async fn` future.
///
/// `QueryBuilder::first` is an inherent async function, so its future is
/// `Send` for a `Send` model. `Model::find`'s future carries no such bound and
/// cannot be held across an `async_trait` action's await.
async fn find<M: Model>(db: &Database, id: i64) -> Result<M> {
    M::query(db)
        .where_eq("id", id)
        .first()
        .await?
        .ok_or_else(|| {
            let model = iron::inflect::demodulize(std::any::type_name::<M>());
            Error::not_found(format!("Couldn't find {model} with 'id'={id}"))
        })
}

/// Copy the editable form values into `record`, coercing each through its
/// column type.
fn apply_params(
    record: &mut JsonMap<String, Json>,
    fields: &[ResolvedField],
    params: &Params,
) -> Validation {
    let mut errors = Validation::new();
    for resolved in fields {
        if resolved.field.is_read_only() || resolved.field.is_hidden() {
            continue;
        }
        let name = resolved.meta.name;
        if resolved.meta.kind == ColumnType::Boolean {
            // An absent checkbox is `false`, which is how unchecking clears it.
            record.insert(name.to_string(), Json::Bool(params.bool(name)));
            continue;
        }
        let Some(text) = params.str(name) else {
            // The form did not carry the field: keep the existing value.
            continue;
        };
        if text.is_empty()
            && matches!(
                resolved.meta.kind,
                ColumnType::Integer | ColumnType::BigInt | ColumnType::Float
            )
        {
            if resolved.meta.nullable {
                record.insert(name.to_string(), Json::Null);
            } else {
                errors = errors.add(name, "can't be blank");
            }
            continue;
        }
        if resolved.meta.kind == ColumnType::Json {
            let value =
                serde_json::from_str(text).unwrap_or_else(|_| Json::String(text.to_string()));
            record.insert(name.to_string(), value);
            continue;
        }
        match resolved.meta.kind.coerce(Json::String(text.to_string())) {
            Ok(value) => {
                record.insert(name.to_string(), value);
            }
            Err(_) => {
                errors = errors.add(name, "is not a number");
            }
        }
    }
    errors
}

/// Remove the two `LIKE` wildcards from the user's search text.
///
/// The pattern is built as `%q%`, so a `%` or `_` from the client would make
/// part of the text a wildcard. Removing them means a wildcard typed into the
/// search box is just text the page does not find.
fn sanitize_query(query: &str) -> String {
    query
        .chars()
        .filter(|character| !matches!(character, '%' | '_'))
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::sanitize_query;

    #[test]
    fn wildcard_characters_are_removed() {
        assert_eq!(sanitize_query("%"), "");
        assert_eq!(sanitize_query("R%t"), "Rt");
        assert_eq!(sanitize_query("R_st"), "Rst");
        assert_eq!(sanitize_query("  Rust  "), "Rust");
    }
}
