//! The three HTML render functions.
//!
//! They take a model, rows and a [`RenderContext`], and they have no HTTP
//! types. The Iron adapter builds the context; a second adapter can build the
//! same struct and reuse the output.

use iron_orm::{FieldMeta, Model, Validation};
use serde_json::{Map as JsonMap, Value as Json};

use crate::field::ResolvedField;
use crate::html::{document, encode, escape};
use crate::resource::AdminResource;

/// One page of an index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// The 1-based page number.
    pub number: u32,
    /// How many rows one page holds.
    pub per_page: u32,
    /// How many rows match the query, before pagination.
    pub total: u64,
}

impl Page {
    /// The last page number, or 1 when there are no rows.
    pub fn last(&self) -> u32 {
        let per_page = u64::from(self.per_page.max(1));
        self.total.div_ceil(per_page).max(1) as u32
    }
}

/// Whether the form creates a row or updates one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormAction {
    /// `POST /admin/posts`
    Create,
    /// `PATCH /admin/posts/:id`
    Update,
}

/// Everything the render functions need from the request, without the
/// request types themselves.
pub struct RenderContext<'a> {
    /// The resource's base path, such as `/admin/posts`.
    pub base_path: &'a str,
    /// The token the delete and form posts carry.
    pub csrf_token: &'a str,
    /// The flash messages visible on this request, as `(kind, message)`.
    pub flash: &'a [(String, String)],
    /// The resolved fields, in display order.
    pub fields: &'a [ResolvedField],
    /// The current search text, empty when there is none.
    pub query: &'a str,
    /// The column the index is sorted on, when the client asked for one.
    pub sort: Option<&'a str>,
    /// `asc` or `desc`.
    pub dir: &'a str,
}

/// Render the index: search, a sortable table, row actions and pagination.
pub fn render_index<M, R>(rows: &[M], page: Page, ctx: &RenderContext) -> String
where
    M: Model,
    R: AdminResource<Model = M>,
{
    let label = R::label();
    let mut body = header::<R>(ctx);
    body.push_str("<main>\n");
    body.push_str(&flash_messages(ctx));
    body.push_str(&format!("<h1>{}</h1>\n", escape(&label)));
    body.push_str(&search_form::<R>(ctx));

    body.push_str("<table>\n<thead>\n<tr>\n");
    for resolved in visible(ctx) {
        let name = resolved.field.name();
        let field_label = escape(&resolved.field.label_text());
        if resolved.field.is_sortable() {
            body.push_str(&format!(
                "<th><a href=\"{}\" title=\"Sort by {}\">{}{}</a></th>\n",
                sort_link(ctx, name),
                field_label,
                field_label,
                sort_marker(ctx, name)
            ));
        } else {
            body.push_str(&format!("<th>{field_label}</th>\n"));
        }
    }
    body.push_str("<th class=\"actions\">Actions</th>\n</tr>\n</thead>\n<tbody>\n");

    if rows.is_empty() {
        let columns = visible(ctx).count() + 1;
        body.push_str(&format!(
            "<tr><td colspan=\"{columns}\">No records yet.</td></tr>\n"
        ));
    }
    for row in rows {
        let values = row.to_row().ok();
        let values = values.as_ref().and_then(Json::as_object);
        body.push_str("<tr>\n");
        for resolved in visible(ctx) {
            body.push_str(&format!(
                "<td>{}</td>\n",
                escape(&display_value(values, &resolved.meta))
            ));
        }
        body.push_str(&format!(
            "<td class=\"actions\">{}</td>\n",
            row_actions(ctx, row.id())
        ));
        body.push_str("</tr>\n");
    }
    body.push_str("</tbody>\n</table>\n");
    body.push_str(&pagination(ctx, page));
    body.push_str("</main>\n");
    document(&format!("{label} · Admin"), &body)
}

/// Render the show page: every visible field, then edit and delete.
pub fn render_show<M, R>(row: &M, ctx: &RenderContext) -> String
where
    M: Model,
    R: AdminResource<Model = M>,
{
    let label = R::label();
    let mut body = header::<R>(ctx);
    body.push_str("<main>\n");
    body.push_str(&flash_messages(ctx));
    body.push_str(&format!(
        "<p><a href=\"{}\">← Back to {}</a></p>\n",
        escape(ctx.base_path),
        escape(&label)
    ));
    let title = match row.id() {
        Some(id) => format!("{} #{id}", singular_label::<R>()),
        None => singular_label::<R>(),
    };
    body.push_str(&format!("<h1>{}</h1>\n", escape(&title)));

    let values = row.to_row().ok();
    let values = values.as_ref().and_then(Json::as_object);
    body.push_str("<dl>\n");
    for resolved in visible(ctx) {
        body.push_str(&format!(
            "<dt>{}</dt><dd>{}</dd>\n",
            escape(&resolved.field.label_text()),
            escape(&display_value(values, &resolved.meta))
        ));
    }
    body.push_str("</dl>\n");

    body.push_str("<p class=\"actions\">");
    if let Some(id) = row.id() {
        body.push_str(&format!(
            "<a class=\"button\" href=\"{}/{id}/edit\">Edit</a> ",
            escape(ctx.base_path)
        ));
        body.push_str(&delete_form(ctx, id));
    }
    body.push_str("</p>\n</main>\n");
    document(&format!("{title} · {label}"), &body)
}

/// Render the new or edit form, with the model's validation messages.
pub fn render_form<M, R>(
    row: &M,
    action: FormAction,
    errors: &Validation,
    ctx: &RenderContext,
) -> String
where
    M: Model,
    R: AdminResource<Model = M>,
{
    let label = R::label();
    let singular = singular_label::<R>();
    let title = match action {
        FormAction::Create => format!("New {singular}"),
        FormAction::Update => format!("Edit {singular}"),
    };
    let mut body = header::<R>(ctx);
    body.push_str("<main>\n");
    body.push_str(&flash_messages(ctx));
    body.push_str(&format!("<h1>{}</h1>\n", escape(&title)));

    if !errors.is_empty() {
        body.push_str(&format!(
            "<div class=\"errors\"><p>This {singular} could not be saved:</p><ul>\n"
        ));
        for message in errors.full_messages() {
            body.push_str(&format!("<li>{}</li>\n", escape(&message)));
        }
        body.push_str("</ul></div>\n");
    }

    let base = escape(ctx.base_path);
    let (action_url, method_field) = match (action, row.id()) {
        (FormAction::Create, _) => (ctx.base_path.to_string(), String::new()),
        (FormAction::Update, Some(id)) => (
            format!("{}/{}", ctx.base_path, id),
            "<input type=\"hidden\" name=\"_method\" value=\"patch\">\n".to_string(),
        ),
        (FormAction::Update, None) => (ctx.base_path.to_string(), String::new()),
    };
    body.push_str(&format!(
        "<form method=\"post\" action=\"{}\">\n<input type=\"hidden\" name=\"authenticity_token\" value=\"{}\">\n{method_field}",
        escape(&action_url),
        escape(ctx.csrf_token)
    ));

    let values = row.to_row().ok();
    let values = values.as_ref().and_then(Json::as_object);
    for resolved in visible(ctx).filter(|resolved| !resolved.field.is_read_only()) {
        body.push_str(&field_input::<R>(values, resolved, errors));
    }

    let submit = match action {
        FormAction::Create => format!("Create {singular}"),
        FormAction::Update => "Save changes".to_string(),
    };
    body.push_str(&format!(
        "<button type=\"submit\">{}</button> <a class=\"button secondary\" href=\"{}\">Cancel</a>\n</form>\n</main>\n",
        escape(&submit),
        base
    ));
    document(&format!("{title} · {label}"), &body)
}

fn visible<'a, 'ctx>(ctx: &'a RenderContext<'ctx>) -> impl Iterator<Item = &'a ResolvedField> + 'a
where
    'ctx: 'a,
{
    ctx.fields
        .iter()
        .filter(|resolved| !resolved.field.is_hidden())
}

fn header<R: AdminResource>(ctx: &RenderContext) -> String {
    format!(
        "<header class=\"admin-header\"><a class=\"brand\" href=\"{}\">{}</a>\
         <nav><a href=\"{}#new\">{}</a></nav></header>\n",
        escape(ctx.base_path),
        escape(&R::label()),
        escape(ctx.base_path),
        escape(&format!("New {}", singular_label::<R>()))
    )
}

pub(crate) fn singular_label<R: AdminResource>() -> String {
    iron_foundation::inflect::titleize(&iron_foundation::inflect::singularize_last(
        R::resource_name(),
    ))
}

fn flash_messages(ctx: &RenderContext) -> String {
    let mut out = String::new();
    for (kind, message) in ctx.flash {
        out.push_str(&format!(
            "<p class=\"flash {}\">{}</p>\n",
            escape(kind),
            escape(message)
        ));
    }
    out
}

fn search_form<R: AdminResource>(ctx: &RenderContext) -> String {
    if R::search_fields().is_empty() {
        return String::new();
    }
    format!(
        "<form class=\"search\" method=\"get\" action=\"{}\">\
         <input type=\"search\" name=\"q\" value=\"{}\" placeholder=\"Search {}\">\
         <button type=\"submit\">Search</button></form>\n",
        escape(ctx.base_path),
        escape(ctx.query),
        escape(&R::label().to_lowercase())
    )
}

fn row_actions(ctx: &RenderContext, id: Option<i64>) -> String {
    let Some(id) = id else {
        return String::new();
    };
    let base = escape(ctx.base_path);
    format!(
        "<a href=\"{base}/{id}\">View</a> <a href=\"{base}/{id}/edit\">Edit</a> {}",
        delete_form(ctx, id)
    )
}

fn delete_form(ctx: &RenderContext, id: i64) -> String {
    format!(
        "<form class=\"inline\" method=\"post\" action=\"{}/{id}\">\
         <input type=\"hidden\" name=\"_method\" value=\"delete\">\
         <input type=\"hidden\" name=\"authenticity_token\" value=\"{}\">\
         <button class=\"danger\" type=\"submit\">Delete</button></form>",
        escape(ctx.base_path),
        escape(ctx.csrf_token)
    )
}

fn sort_link(ctx: &RenderContext, name: &str) -> String {
    let next = if ctx.sort == Some(name) && ctx.dir == "asc" {
        "desc"
    } else {
        "asc"
    };
    let mut pairs = Vec::new();
    if !ctx.query.is_empty() {
        pairs.push(format!("q={}", encode(ctx.query)));
    }
    pairs.push(format!("sort={}", encode(name)));
    pairs.push(format!("dir={next}"));
    format!("{}?{}", escape(ctx.base_path), pairs.join("&amp;"))
}

fn sort_marker(ctx: &RenderContext, name: &str) -> &'static str {
    if ctx.sort == Some(name) {
        if ctx.dir == "desc" {
            " ↓"
        } else {
            " ↑"
        }
    } else {
        ""
    }
}

fn pagination(ctx: &RenderContext, page: Page) -> String {
    let last = page.last();
    if last <= 1 {
        return String::new();
    }
    let current = page.number.clamp(1, last);
    let mut out = String::from("<nav class=\"pagination\" aria-label=\"Pagination\">\n");
    if current > 1 {
        out.push_str(&format!(
            "<a href=\"{}\" rel=\"prev\">Previous</a>\n",
            page_link(ctx, current - 1)
        ));
    }
    for number in 1..=last {
        if number == current {
            out.push_str(&format!(
                "<span class=\"current\" aria-current=\"page\">{number}</span>\n"
            ));
        } else {
            out.push_str(&format!(
                "<a href=\"{}\">{number}</a>\n",
                page_link(ctx, number)
            ));
        }
    }
    if current < last {
        out.push_str(&format!(
            "<a href=\"{}\" rel=\"next\">Next</a>\n",
            page_link(ctx, current + 1)
        ));
    }
    out.push_str("</nav>\n");
    out
}

fn page_link(ctx: &RenderContext, page: u32) -> String {
    let mut pairs = Vec::new();
    if !ctx.query.is_empty() {
        pairs.push(format!("q={}", encode(ctx.query)));
    }
    if let Some(sort) = ctx.sort {
        pairs.push(format!("sort={}", encode(sort)));
    }
    if !ctx.dir.is_empty() {
        pairs.push(format!("dir={}", encode(ctx.dir)));
    }
    pairs.push(format!("page={page}"));
    format!("{}?{}", escape(ctx.base_path), pairs.join("&amp;"))
}

fn field_input<R: AdminResource>(
    values: Option<&JsonMap<String, Json>>,
    resolved: &ResolvedField,
    errors: &Validation,
) -> String {
    let name = resolved.field.name();
    let input_name = format!("{}[{name}]", R::resource_name());
    let input_id = format!("field-{}", resolved.meta.name);
    let label = escape(&resolved.field.label_text());
    let value = raw_value(values, &resolved.meta);
    let error = errors
        .on(name)
        .map(|message| format!("<p class=\"field-error\">{}</p>\n", escape(message)))
        .unwrap_or_default();
    let input = match resolved.field.widget() {
        crate::field::Widget::Text => format!(
            "<input type=\"text\" id=\"{}\" name=\"{}\" value=\"{}\">",
            escape(&input_id),
            escape(&input_name),
            escape(&value)
        ),
        crate::field::Widget::Textarea => format!(
            "<textarea id=\"{}\" name=\"{}\">{}</textarea>",
            escape(&input_id),
            escape(&input_name),
            escape(&value)
        ),
        crate::field::Widget::Checkbox => {
            let checked = is_truthy(values.and_then(|values| values.get(name)));
            format!(
                "<input type=\"checkbox\" id=\"{}\" name=\"{}\" value=\"1\"{}>",
                escape(&input_id),
                escape(&input_name),
                if checked { " checked" } else { "" }
            )
        }
        crate::field::Widget::Number => {
            let step = if resolved.meta.kind == iron_orm::ColumnType::Float {
                "any"
            } else {
                "1"
            };
            format!(
                "<input type=\"number\" step=\"{step}\" id=\"{}\" name=\"{}\" value=\"{}\">",
                escape(&input_id),
                escape(&input_name),
                escape(&value)
            )
        }
        crate::field::Widget::Datetime => format!(
            "<input type=\"datetime-local\" id=\"{}\" name=\"{}\" value=\"{}\">",
            escape(&input_id),
            escape(&input_name),
            escape(&datetime_value(&value))
        ),
    };
    format!(
        "<div class=\"field\"><label for=\"{}\">{label}</label>{input}\n{error}</div>\n",
        escape(&input_id)
    )
}

fn display_value(values: Option<&JsonMap<String, Json>>, meta: &FieldMeta) -> String {
    let Some(value) = values.and_then(|values| values.get(meta.name)) else {
        return String::new();
    };
    match value {
        Json::Null => String::new(),
        Json::Bool(true) => "Yes".to_string(),
        Json::Bool(false) => "No".to_string(),
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn raw_value(values: Option<&JsonMap<String, Json>>, meta: &FieldMeta) -> String {
    let Some(value) = values.and_then(|values| values.get(meta.name)) else {
        return String::new();
    };
    match value {
        Json::Null => String::new(),
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn is_truthy(value: Option<&Json>) -> bool {
    match value {
        Some(Json::Bool(value)) => *value,
        Some(Json::String(value)) => matches!(value.as_str(), "1" | "true" | "on" | "yes"),
        Some(Json::Number(value)) => value.as_i64().is_some_and(|value| value != 0),
        _ => false,
    }
}

fn datetime_value(value: &str) -> String {
    match value.split_once('T') {
        Some((date, time)) => format!("{date}T{}", time.get(..5).unwrap_or(time)),
        None => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::field::Field;
    use iron_orm::{ColumnType, FieldMeta};
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, Default, Serialize, Deserialize, iron_orm::Model)]
    #[model(crate = "iron_orm")]
    #[allow(dead_code)]
    struct Post {
        id: Option<i64>,
        title: String,
        body: String,
        published: bool,
        rating: f64,
        published_at: String,
        secret: String,
        created_at: String,
        updated_at: String,
    }

    impl iron_orm::Validate for Post {
        fn validate(&self) -> Validation {
            Validation::new().presence("title", &self.title)
        }
    }

    struct PostsAdmin;

    impl AdminResource for PostsAdmin {
        type Model = Post;

        fn resource_name() -> &'static str {
            "posts"
        }

        fn search_fields() -> Vec<&'static str> {
            vec!["title", "body"]
        }

        fn per_page() -> u32 {
            2
        }
    }

    fn meta(name: &'static str, kind: ColumnType) -> FieldMeta {
        FieldMeta {
            name,
            kind,
            nullable: false,
            primary_key: name == "id",
        }
    }

    fn resolved(name: &'static str, kind: ColumnType, field: Field) -> ResolvedField {
        ResolvedField {
            meta: meta(name, kind),
            field,
        }
    }

    fn fields() -> Vec<ResolvedField> {
        vec![
            resolved("id", ColumnType::BigInt, Field::new("id").read_only()),
            resolved("title", ColumnType::Text, Field::new("title").searchable()),
            resolved("body", ColumnType::Text, Field::textarea("body")),
            resolved(
                "published",
                ColumnType::Boolean,
                Field::boolean("published"),
            ),
            resolved("rating", ColumnType::Float, Field::number("rating")),
            resolved(
                "published_at",
                ColumnType::Timestamp,
                Field::datetime("published_at"),
            ),
            resolved("secret", ColumnType::Text, Field::new("secret").hidden()),
        ]
    }

    fn context<'a>(fields: &'a [ResolvedField]) -> RenderContext<'a> {
        RenderContext {
            base_path: "/admin/posts",
            csrf_token: "token-123",
            flash: &[],
            fields,
            query: "",
            sort: None,
            dir: "asc",
        }
    }

    fn post() -> Post {
        Post {
            id: Some(7),
            title: "Hello".to_string(),
            body: "Body".to_string(),
            published: true,
            rating: 4.5,
            published_at: "2026-12-06T01:02:03Z".to_string(),
            secret: "Hidden value".to_string(),
            created_at: "2026-12-06T01:02:03Z".to_string(),
            updated_at: "2026-12-06T01:02:03Z".to_string(),
        }
    }

    fn page(number: u32, total: u64) -> Page {
        Page {
            number,
            per_page: 2,
            total,
        }
    }

    #[test]
    fn index_escapes_a_title_that_contains_script() {
        let mut post = post();
        post.title = "<script>alert(1)</script>".to_string();
        let fields = fields();
        let html = render_index::<Post, PostsAdmin>(&[post], page(1, 1), &context(&fields));
        assert!(
            html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
            "the title is escaped: {html}"
        );
        assert!(
            !html.contains("<script>alert"),
            "no raw script element is rendered"
        );
    }

    #[test]
    fn the_form_uses_the_widget_for_each_column_type() {
        let fields = fields();
        let html = render_form::<Post, PostsAdmin>(
            &Post::default(),
            FormAction::Create,
            &Validation::new(),
            &context(&fields),
        );
        for expected in [
            "type=\"text\" id=\"field-title\" name=\"posts[title]\"",
            "<textarea id=\"field-body\" name=\"posts[body]\"",
            "type=\"checkbox\" id=\"field-published\" name=\"posts[published]\"",
            "type=\"number\" step=\"any\" id=\"field-rating\" name=\"posts[rating]\"",
            "type=\"datetime-local\" id=\"field-published_at\" name=\"posts[published_at]\"",
            "<label for=\"field-title\">Title</label>",
        ] {
            assert!(html.contains(expected), "missing `{expected}` in {html}");
        }
    }

    #[test]
    fn a_read_only_field_is_text_in_show_and_absent_from_the_form() {
        let fields = fields();
        let html = render_show::<Post, PostsAdmin>(&post(), &context(&fields));
        assert!(html.contains("<dt>Id</dt><dd>7</dd>"), "{html}");
        assert!(html.contains("type=\"datetime-local\""));

        let form = render_form::<Post, PostsAdmin>(
            &post(),
            FormAction::Update,
            &Validation::new(),
            &context(&fields),
        );
        assert!(!form.contains("name=\"posts[id]\""));
        assert!(!form.contains("name=\"posts[created_at]\""));
    }

    #[test]
    fn a_hidden_field_is_absent_from_index_show_and_form() {
        let fields = fields();
        let index = render_index::<Post, PostsAdmin>(&[post()], page(1, 1), &context(&fields));
        let show = render_show::<Post, PostsAdmin>(&post(), &context(&fields));
        let form = render_form::<Post, PostsAdmin>(
            &post(),
            FormAction::Update,
            &Validation::new(),
            &context(&fields),
        );
        for (name, html) in [("index", index), ("show", show), ("form", form)] {
            assert!(
                !html.contains("posts[secret]") && !html.contains("Hidden value"),
                "the hidden field leaked into the {name}"
            );
            assert!(!html.contains("<th>Secret</th>"));
        }
    }

    #[test]
    fn pagination_links_keep_the_search_and_sort_and_encode_them() {
        let fields = fields();
        let mut ctx = context(&fields);
        ctx.query = "a b&c";
        ctx.sort = Some("title");
        ctx.dir = "asc";
        let html = render_index::<Post, PostsAdmin>(&[post()], page(1, 3), &ctx);
        assert!(
            html.contains(
                "href=\"/admin/posts?q=a%20b%26c&amp;sort=title&amp;dir=asc&amp;page=2\""
            ),
            "the next link keeps q and sort: {html}"
        );
        assert!(
            !html.contains("q=a b&c"),
            "the raw value is not put into the link"
        );
        assert!(html.contains("aria-current=\"page\">1</span>"));
    }

    #[test]
    fn the_stylesheet_is_a_constant() {
        let css: &'static str = crate::CSS;
        assert!(css.contains("table"));
        assert!(css.contains("admin-header"));
    }
}
