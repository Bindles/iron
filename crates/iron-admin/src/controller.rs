//! The Iron adapter: a normal [`Controller`](iron::Controller).

use std::marker::PhantomData;

use iron::prelude::*;
use iron_orm::{Direction, Model, Validate};

use crate::render::{render_index, Page, RenderContext};
use crate::resolve_fields;
use crate::resource::AdminResource;

/// One admin resource, mounted as an ordinary Iron controller.
///
/// `AdminController<Post, PostsAdmin>` answers the seven RESTful actions.
/// Search, sort, pagination, forms and the delete button are all plain HTML:
/// there is no JavaScript and no second routing mechanism.
///
/// There is **no authentication** here. Mount the namespace behind the
/// application's own guard; see the crate README.
///
/// ```
/// use iron::prelude::*;
/// use iron_admin::{AdminController, AdminResource};
/// # use serde::{Deserialize, Serialize};
/// # #[derive(Default, Serialize, Deserialize, iron_orm::Model)]
/// # #[model(crate = "iron_orm")]
/// # struct Post { id: Option<i64>, title: String }
/// # impl iron_orm::Validate for Post {
/// #     fn validate(&self) -> iron_orm::Validation { iron_orm::Validation::new() }
/// # }
/// # struct PostsAdmin;
/// # impl AdminResource for PostsAdmin {
/// #     type Model = Post;
/// #     fn resource_name() -> &'static str { "posts" }
/// # }
/// fn mount(app: &mut Application) {
///     app.routes().namespace("admin", |routes| {
///         // TODO: put this namespace behind your sign-in guard.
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

        let (mut total, mut rows) = builder
            .clone()
            .page(requested, per_page)
            .count_and_all()
            .await?;
        let page = Page {
            number: requested,
            per_page,
            total,
        };
        let current = page.number.max(1).min(page.last());
        if current != requested {
            // A page past the end is the last page, so the client sees rows
            // rather than an empty table.
            (total, rows) = builder.page(current, per_page).count_and_all().await?;
        }
        let page = Page {
            number: current,
            per_page,
            total,
        };

        let flash: Vec<(String, String)> = self
            .ctx
            .flash()
            .iter()
            .map(|(kind, message)| (kind.to_string(), message.to_string()))
            .collect();
        let base_path = format!("/{}", self.ctx.target.controller);
        let effective_sort = sort.as_deref().filter(|name| sortable.contains(name));
        let html = render_index::<M, R>(
            &rows,
            page,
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
