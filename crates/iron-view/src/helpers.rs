//! View helpers — the Rust counterpart of `ActionView::Helpers`.
//!
//! Helpers are called from templates by name:
//!
//! ```erb
//! <%= pluralize(@posts.len, "post") %>
//! <%= truncate(@post.body, 40) %>
//! <%= time_ago(@post.created_at) %>
//! ```
//!
//! and as filters:
//!
//! ```erb
//! <%= @post.title | upcase %>
//! <%= @post.body | truncate: 80 %>
//! ```
//!
//! A helper that returns markup — `link_to`, `tag`, `button_to`, `form_tag`
//! and the field helpers — must be printed raw, because `<%= %>` escapes
//! everything it prints:
//!
//! ```erb
//! <%- link_to("All posts", urls.posts) %>
//! <%- button_to("Delete", urls.post, "delete") %>
//! ```
//!
//! A form can be bracketed with `form_tag` and `form_end`:
//!
//! ```erb
//! <%- form_tag("/posts", "post", "stack") %>
//!   <%- label("post", "title", "Title") %>
//!   <%- text_field("post", "title", @post.title) %>
//! <%- form_end() %>
//! ```
//!
//! or written as a builder block (`form_with`, `form_with_resource` and
//! `fields_for`), which reaches the same field helpers with the model's name
//! already known; [`super::form`] documents that shape.
//!
//! `t` reads the translations and locale of the render in progress:
//!
//! ```erb
//! <%= t("posts.count", 3) %>
//! <%= t("greeting", 0, @vars) %>
//! ```
//!
//! The count and the variables are positional because the engine has no
//! keyword arguments; [`crate::i18n`] documents the shape and the
//! per-locale plural rules.

use serde_json::{Map as JsonMap, Value as Json};

use super::engine::{display, truthy};
use iron_foundation::inflect;
use iron_foundation::time;

/// Call a helper by name with positional arguments.
///
/// Returns `None` for an unknown helper so the engine can report an error that
/// names the template and the expression.
/// Call a helper, with the request's CSRF token available to the ones that
/// render a form.
///
/// `button_to` and `form_tag` are the two helpers that write a form, and a
/// form that writes needs the token; every other helper is reached through
/// [`call`], so the engine has one path into the table and a helper added
/// later works from both.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::call_with;
/// # use serde_json::json;
/// let opening = call_with("form_tag", &[json!("/posts")], Some("token")).unwrap();
/// assert!(opening.as_str().unwrap().contains("authenticity_token"));
/// ```
pub fn call_with(name: &str, arguments: &[Json], csrf_token: Option<&str>) -> Option<Json> {
    match name {
        "button_to" => button_to(arguments, csrf_token),
        "form_tag" => form_tag(arguments, csrf_token),
        _ => call(name, arguments),
    }
}

/// Call the blockless helper `name`, or `None` when no helper has that name.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::call;
/// # use serde_json::json;
/// assert_eq!(call("upcase", &[json!("rust")]).unwrap(), json!("RUST"));
/// assert!(call("no_such_helper", &[]).is_none());
/// ```
pub fn call(name: &str, arguments: &[Json]) -> Option<Json> {
    let first = arguments.first();
    let text = |value: &Json| display(value);

    let result = match name {
        // ----- text ---------------------------------------------------------
        "pluralize" => {
            let count = first.and_then(|value| value.as_i64()).unwrap_or(0);
            let word = arguments.get(1).map(text).unwrap_or_default();
            let word = if count == 1 {
                word
            } else {
                inflect::pluralize(&word)
            };
            Json::String(format!("{count} {word}"))
        }
        "truncate" => {
            let value = first.map(text).unwrap_or_default();
            let limit = arguments
                .get(1)
                .and_then(|value| value.as_i64())
                .unwrap_or(30)
                .max(1) as usize;
            let value = if value.chars().count() > limit {
                if limit <= 3 {
                    // Shorter than the ellipsis: just cut.
                    value.chars().take(limit).collect()
                } else {
                    let truncated: String = value.chars().take(limit - 3).collect();
                    format!("{truncated}...")
                }
            } else {
                value
            };
            Json::String(value)
        }
        "upcase" => Json::String(first.map(text).unwrap_or_default().to_uppercase()),
        "downcase" => Json::String(first.map(text).unwrap_or_default().to_lowercase()),
        "capitalize" => {
            let value = first.map(text).unwrap_or_default();
            let mut chars = value.chars();
            Json::String(match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            })
        }
        "titleize" => Json::String(inflect::titleize(&first.map(text).unwrap_or_default())),
        "humanize" => Json::String(inflect::humanize(&first.map(text).unwrap_or_default())),
        "slugify" => Json::String(inflect::slugify(&first.map(text).unwrap_or_default())),
        "escape" => Json::String(iron_foundation::http::escape_html(
            &first.map(text).unwrap_or_default(),
        )),
        "default" => {
            let value = first.map(text).unwrap_or_default();
            if value.trim().is_empty() {
                arguments
                    .get(1)
                    .cloned()
                    .unwrap_or_else(|| Json::String(String::new()))
            } else {
                Json::String(value)
            }
        }
        "number_with_delimiter" => {
            let raw = first.map(text).unwrap_or_default();
            Json::String(with_delimiter(&raw, ','))
        }
        "join_path" => {
            let base = first.map(text).unwrap_or_default();
            let segment = arguments.get(1).map(text).unwrap_or_default();
            Json::String(join_path(&base, &segment))
        }

        // ----- time ---------------------------------------------------------
        "time_ago" => Json::String(localized_time_ago(&first.map(text).unwrap_or_default())),
        "date" => {
            let timestamp = first.map(text).unwrap_or_default();
            let format = arguments
                .get(1)
                .map(text)
                .unwrap_or_else(|| "%B %e, %Y".to_string());
            Json::String(time::strftime(&timestamp, &format))
        }
        "year" => Json::String(
            time::parse(&first.map(text).unwrap_or_default())
                .map(|time| time.year.to_string())
                .unwrap_or_default(),
        ),

        // ----- html ---------------------------------------------------------
        "link_to" => {
            let label = first.map(text).unwrap_or_default();
            let href = arguments.get(1).map(text).unwrap_or_default();
            let class = arguments.get(2).map(text).unwrap_or_default();
            let class = if class.is_empty() {
                String::new()
            } else {
                format!(" class=\"{}\"", iron_foundation::http::escape_html(&class))
            };
            Json::String(format!(
                "<a href=\"{}\"{class}>{}</a>",
                iron_foundation::http::escape_html(&href),
                iron_foundation::http::escape_html(&label)
            ))
        }
        "tag" => {
            let tag = first.map(text).unwrap_or_default();
            let content = arguments.get(1).map(text).unwrap_or_default();
            Json::String(format!(
                "<{tag}>{}</{tag}>",
                iron_foundation::http::escape_html(&content)
            ))
        }
        "t" | "translate" => translate_helper(arguments)?,
        "asset_path" => asset_path(arguments)?,
        "javascript_include_tag" => include_tag(arguments, IncludeTag::Script)?,
        // Rails calls it `stylesheet_link_tag`; the card that named this
        // helper called it `stylesheet_include_tag`, so both names reach
        // the same tag rather than one of them being an unknown helper.
        "stylesheet_link_tag" | "stylesheet_include_tag" => {
            include_tag(arguments, IncludeTag::Stylesheet)?
        }

        // ----- forms ---------------------------------------------------------
        "form_end" => form_end(),
        "text_field" => text_field(arguments)?,
        "password_field" => password_field(arguments)?,
        "email_field" => email_field(arguments)?,
        "number_field" => number_field(arguments)?,
        "text_area" => text_area(arguments)?,
        "hidden_field" => hidden_field(arguments)?,
        "label" => label(arguments)?,
        "check_box" => check_box(arguments)?,
        "select" => select(arguments)?,
        "submit" => submit(arguments)?,
        "number_to_currency" => Json::String(number_to_currency(arguments)),
        "content_tag" => content_tag(arguments)?,
        "image_tag" => image_tag(arguments)?,
        "simple_format" => Json::String(simple_format(&first.map(text).unwrap_or_default())),
        "dom_id" => dom_id(arguments)?,
        "number_to_percentage" => Json::String(number_to_percentage(arguments)),
        "number_with_precision" => Json::String(number_with_precision(arguments)),

        _ => return None,
    };
    Some(result)
}

/// Apply a `| filter` chain.
///
/// The argument is coerced the way a template author would expect: `truncate: 6`
/// passes the number 6, `truncate: "6"` passes the string.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::filter;
/// # use serde_json::json;
/// assert_eq!(
///     filter("truncate", json!("abcdefghij"), Some("6")).unwrap(),
///     json!("abc...")
/// );
/// ```
pub fn filter(name: &str, value: Json, argument: Option<&str>) -> Option<Json> {
    let mut arguments = vec![value];
    if let Some(argument) = argument {
        let text = argument.trim();
        let parsed = if let Some(inner) = text
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
        {
            Json::String(inner.to_string())
        } else if let Some(inner) = text
            .strip_prefix('\'')
            .and_then(|rest| rest.strip_suffix('\''))
        {
            Json::String(inner.to_string())
        } else if let Ok(number) = text.parse::<i64>() {
            Json::from(number)
        } else if let Ok(number) = text.parse::<f64>() {
            Json::from(number)
        } else if let Ok(flag) = text.parse::<bool>() {
            Json::Bool(flag)
        } else {
            Json::String(text.to_string())
        };
        arguments.push(parsed);
    }
    call(name, &arguments)
}

/// `<%- button_to("Delete", urls.post, "delete") %>` — a destructive action
/// as a form, not a link.
///
/// Rails renders `button_to` as a one-button form because a `DELETE` must not
/// be a GET: browsers, prefetchers and crawlers follow links, and a link that
/// destroys a row is a link that destroys a row when someone previews it. Two
/// hidden fields make the form reach the router: the session's
/// `authenticity_token`, and `_method` for anything other than GET/POST, which
/// is the same `Rack::MethodOverride` tunnel the router already honours.
///
/// The token is an argument here rather than something the helper mints,
/// because a helper has no request of its own; the view engine passes the one
/// in its assigns. Without a token the form still renders, so a page that is
/// rendered outside a request (a mailer, a static export) does not silently
/// lose its content — it just cannot submit, which is what would happen
/// anyway.
///
/// Returns `None` when there is no action to submit to.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::button_to;
/// # use serde_json::json;
/// let html = button_to(
///     &[json!("Delete"), json!("/posts/1"), json!("delete")],
///     Some("token"),
/// )
/// .unwrap();
/// assert!(html
///     .as_str()
///     .unwrap()
///     .contains("name=\"_method\" value=\"delete\""));
/// ```
pub fn button_to(arguments: &[Json], csrf_token: Option<&str>) -> Option<Json> {
    let label = arguments.first().map(display).unwrap_or_default();
    let action = arguments.get(1).map(display).unwrap_or_default();
    let method = arguments
        .get(2)
        .map(display)
        .unwrap_or_else(|| "post".to_string());
    let class = arguments.get(3).map(display).unwrap_or_default();

    if action.trim().is_empty() {
        return None;
    }

    let method = method.trim().to_ascii_lowercase();
    let form_method = if method == "get" { "get" } else { "post" };
    let class = if class.is_empty() {
        String::new()
    } else {
        format!(" class=\"{}\"", iron_foundation::http::escape_html(&class))
    };

    let mut fields = String::new();
    if form_method == "post" {
        if let Some(token) = csrf_token.filter(|token| !token.is_empty()) {
            fields.push_str(&format!(
                "<input type=\"hidden\" name=\"authenticity_token\" value=\"{}\">",
                iron_foundation::http::escape_html(token)
            ));
        }
        if method != "post" {
            fields.push_str(&format!(
                "<input type=\"hidden\" name=\"_method\" value=\"{}\">",
                iron_foundation::http::escape_html(&method)
            ));
        }
    }

    Some(Json::String(format!(
        "<form method=\"{form_method}\" action=\"{}\"{class}>{fields}<button type=\"submit\">{}</button></form>",
        iron_foundation::http::escape_html(&action),
        iron_foundation::http::escape_html(&label)
    )))
}

/// `<%- form_tag("/posts", "post", "stack") %>` — the opening tag of a form.
///
/// The engine has no block helpers, so a form is bracketed by `form_tag` and
/// [`form_end`] instead of taking a closure. `method` is the method the form
/// stands for, and an HTML form can only send GET and POST, so any other
/// method becomes a POST with a hidden `_method` field — the same tunnel
/// `button_to` uses, which the router already honours for PATCH and DELETE.
/// A POST form carries the session's `authenticity_token`; a GET form carries
/// neither it nor `_method`, because a GET must not write.
///
/// The third argument is the form's `class`, so a template can style the form
/// without writing the tag by hand. Returns `None` without an action, which
/// the engine reports against the expression that made the call, and also
/// without a method it understands: an unknown method would be tunnelled
/// into `update`, so a typo is reported rather than silently writing.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::form_tag;
/// # use serde_json::json;
/// let html = form_tag(
///     &[json!("/posts"), json!("patch"), json!("stack")],
///     Some("token"),
/// )
/// .unwrap();
/// assert!(html
///     .as_str()
///     .unwrap()
///     .starts_with("<form method=\"post\" action=\"/posts\""));
/// ```
pub fn form_tag(arguments: &[Json], csrf_token: Option<&str>) -> Option<Json> {
    let action = arguments.first().map(display).unwrap_or_default();
    if action.trim().is_empty() {
        return None;
    }
    let method = arguments
        .get(1)
        .map(display)
        .unwrap_or_else(|| "post".to_string())
        .trim()
        .to_ascii_lowercase();
    if !matches!(method.as_str(), "get" | "post" | "put" | "patch" | "delete") {
        return None;
    }
    let class = arguments.get(2).map(display).unwrap_or_default();

    let form_method = if method == "get" { "get" } else { "post" };
    let class = if class.is_empty() {
        String::new()
    } else {
        format!(" class=\"{}\"", escaped(&class))
    };

    let mut fields = String::new();
    if form_method == "post" {
        if let Some(token) = csrf_token.filter(|token| !token.is_empty()) {
            fields.push_str(&format!(
                "<input type=\"hidden\" name=\"authenticity_token\" value=\"{}\">",
                escaped(token)
            ));
        }
        if method != "post" {
            fields.push_str(&format!(
                "<input type=\"hidden\" name=\"_method\" value=\"{}\">",
                escaped(&method)
            ));
        }
    }

    let action = escaped(&action);
    Some(Json::String(format!(
        "<form method=\"{form_method}\" action=\"{action}\"{class}>{fields}"
    )))
}

/// `</form>`, closing a form that [`form_tag`] opened.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::form_end;
/// # use serde_json::json;
/// assert_eq!(form_end(), json!("</form>"));
/// ```
pub fn form_end() -> Json {
    Json::String("</form>".to_string())
}

/// `<%- text_field("post", "title", @post.title) %>` — a text input.
///
/// Same argument shape as before.
pub fn text_field(arguments: &[Json]) -> Option<Json> {
    typed_field(arguments, "text", true)
}

/// Build an `<input>` of the given `input_type`, sharing the text field's
/// argument shape: object name, attribute name, value, placeholder.
/// When `echo_value` is false the value argument is ignored, so a password
/// never reaches the HTML.
fn typed_field(arguments: &[Json], input_type: &str, echo_value: bool) -> Option<Json> {
    let (name, id) = field_attributes(arguments.first()?, arguments.get(1)?)?;
    let value = if echo_value {
        arguments.get(2).map(display).unwrap_or_default()
    } else {
        String::new()
    };
    let placeholder = arguments.get(3).map(display).unwrap_or_default();

    let name = escaped(&name);
    let id = escaped(&id);
    let value = escaped(&value);
    let placeholder = if placeholder.is_empty() {
        String::new()
    } else {
        format!(" placeholder=\"{}\"", escaped(&placeholder))
    };
    Some(Json::String(format!(
        "<input type=\"{input_type}\" name=\"{name}\" id=\"{id}\" value=\"{value}\"{placeholder}>"
    )))
}

/// `<%- password_field("user", "password", @user.password) %>` — a password input.
///
/// The value argument is ignored on purpose: a password is never written back
/// into the HTML, even when the form is redisplayed after an error. The fourth
/// argument is still the placeholder.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::password_field;
/// # use serde_json::json;
/// assert_eq!(
///     password_field(&[json!("user"), json!("password"), json!("secret")]).unwrap(),
///     json!("<input type=\"password\" name=\"user[password]\" id=\"user_password\" value=\"\">")
/// );
/// ```
pub fn password_field(arguments: &[Json]) -> Option<Json> {
    typed_field(arguments, "password", false)
}

/// `<%- email_field("user", "email", @user.email) %>` — an email input.
///
/// Same argument shape as `text_field`.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::email_field;
/// # use serde_json::json;
/// assert_eq!(
///     email_field(&[json!("user"), json!("email"), json!("a@b.com")]).unwrap(),
///     json!("<input type=\"email\" name=\"user[email]\" id=\"user_email\" value=\"a@b.com\">")
/// );
/// ```
pub fn email_field(arguments: &[Json]) -> Option<Json> {
    typed_field(arguments, "email", true)
}

/// `<%- number_field("post", "views", @post.views) %>` — a number input.
///
/// The third argument is the value and the step defaults to `1`. With four or
/// five arguments the third is the step, the fourth the value and the fifth the
/// placeholder: `number_field("post", "views", 5, @post.views)`. That matches
/// the form builder's `number_field(field, step?, value?)`.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::number_field;
/// # use serde_json::json;
/// assert_eq!(
///     number_field(&[json!("post"), json!("views"), json!(42)]).unwrap(),
///     json!("<input type=\"number\" name=\"post[views]\" id=\"post_views\" value=\"42\" step=\"1\">")
/// );
/// assert_eq!(
///     number_field(&[json!("post"), json!("views"), json!(5), json!(42)]).unwrap(),
///     json!("<input type=\"number\" name=\"post[views]\" id=\"post_views\" value=\"42\" step=\"5\">")
/// );
/// ```
pub fn number_field(arguments: &[Json]) -> Option<Json> {
    let (name, id) = field_attributes(arguments.first()?, arguments.get(1)?)?;
    let (step, value, placeholder) = if arguments.len() >= 4 {
        let step = arguments
            .get(2)
            .map(display)
            .filter(|step| !step.trim().is_empty())
            .unwrap_or_else(|| "1".to_string());
        let value = arguments.get(3).map(display).unwrap_or_default();
        let placeholder = arguments.get(4).map(display).unwrap_or_default();
        (step, value, placeholder)
    } else {
        let value = arguments.get(2).map(display).unwrap_or_default();
        ("1".to_string(), value, String::new())
    };

    let name = escaped(&name);
    let id = escaped(&id);
    let value = escaped(&value);
    let step = escaped(&step);
    let placeholder = if placeholder.is_empty() {
        String::new()
    } else {
        format!(" placeholder=\"{}\"", escaped(&placeholder))
    };
    Some(Json::String(format!(
        "<input type=\"number\" name=\"{name}\" id=\"{id}\" value=\"{value}\" step=\"{step}\"{placeholder}>"
    )))
}

/// `<%- text_area("post", "body", @post.body, "Write", 10) %>` — a textarea.
///
/// The value is the element's content, not an attribute, so it is escaped as
/// text: a body containing `</textarea>` must not end the element early. The
/// fourth argument is a placeholder and the fifth the number of rows, ten by
/// default.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::text_area;
/// # use serde_json::json;
/// assert_eq!(
///     text_area(&[json!("post"), json!("body"), json!("Hello"), json!("Write"), json!(4)])
///         .unwrap(),
///     json!("<textarea name=\"post[body]\" id=\"post_body\" rows=\"4\" placeholder=\"Write\">Hello</textarea>")
/// );
/// ```
pub fn text_area(arguments: &[Json]) -> Option<Json> {
    let (name, id) = field_attributes(arguments.first()?, arguments.get(1)?)?;
    let value = arguments.get(2).map(display).unwrap_or_default();
    let placeholder = arguments.get(3).map(display).unwrap_or_default();
    let rows = arguments
        .get(4)
        .map(display)
        .filter(|rows| !rows.trim().is_empty())
        .unwrap_or_else(|| "10".to_string());

    let name = escaped(&name);
    let id = escaped(&id);
    let rows = escaped(&rows);
    let value = escaped(&value);
    let placeholder = if placeholder.is_empty() {
        String::new()
    } else {
        format!(" placeholder=\"{}\"", escaped(&placeholder))
    };
    Some(Json::String(format!(
        "<textarea name=\"{name}\" id=\"{id}\" rows=\"{rows}\"{placeholder}>{value}</textarea>"
    )))
}

/// `<%- hidden_field("post", "id", @post.id) %>` — a hidden input.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::hidden_field;
/// # use serde_json::json;
/// assert_eq!(
///     hidden_field(&[json!("post"), json!("id"), json!(7)]).unwrap(),
///     json!("<input type=\"hidden\" name=\"post[id]\" id=\"post_id\" value=\"7\">")
/// );
/// ```
pub fn hidden_field(arguments: &[Json]) -> Option<Json> {
    let (name, id) = field_attributes(arguments.first()?, arguments.get(1)?)?;
    let value = arguments.get(2).map(display).unwrap_or_default();

    let name = escaped(&name);
    let id = escaped(&id);
    let value = escaped(&value);
    Some(Json::String(format!(
        "<input type=\"hidden\" name=\"{name}\" id=\"{id}\" value=\"{value}\">"
    )))
}

/// `<%- label("post", "title", "Title") %>` — a field's label, whose `for`
/// points at the input's id.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::label;
/// # use serde_json::json;
/// assert_eq!(
///     label(&[json!("post"), json!("title"), json!("Title")]).unwrap(),
///     json!("<label for=\"post_title\">Title</label>")
/// );
/// ```
pub fn label(arguments: &[Json]) -> Option<Json> {
    let (_, id) = field_attributes(arguments.first()?, arguments.get(1)?)?;
    let text = arguments.get(2).map(display).unwrap_or_default();

    let id = escaped(&id);
    let text = escaped(&text);
    Some(Json::String(format!("<label for=\"{id}\">{text}</label>")))
}

/// `<%- check_box("post", "published", @post.published) %>` — a checkbox.
///
/// It renders `value="1"`, which is what `Params::bool` reads as true, and it
/// renders **no** hidden `0` companion although Rails renders one. The reason
/// is this framework's `Params`: a repeated key becomes a list, and `bool`
/// reads no scalar out of a list, so `post[published]=0&post[published]=1`
/// would say *false* with the box checked. Without the companion an unchecked
/// box is simply absent, which `bool` already reads as false — the same
/// answer Rails reaches by another route.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::check_box;
/// # use serde_json::json;
/// let checked = check_box(&[json!("post"), json!("published"), json!(true)]).unwrap();
/// assert!(checked.as_str().unwrap().ends_with("value=\"1\" checked>"));
/// ```
pub fn check_box(arguments: &[Json]) -> Option<Json> {
    let (name, id) = field_attributes(arguments.first()?, arguments.get(1)?)?;
    let checked = arguments.get(2).map(truthy).unwrap_or(false);

    let name = escaped(&name);
    let id = escaped(&id);
    let checked = if checked { " checked" } else { "" };
    Some(Json::String(format!(
        "<input type=\"checkbox\" name=\"{name}\" id=\"{id}\" value=\"1\"{checked}>"
    )))
}

/// `<%- select("post", "status", @status_options, @post.status) %>` — a
/// dropdown.
///
/// Options are prepared by the controller as a JSON array, because a template
/// cannot write a nested literal: each entry is a `[value, label]` pair, or an
/// object with `value` and `label` keys. The fourth argument is the selected
/// value, compared as the text the option would submit; without it nothing is
/// selected.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::select;
/// # use serde_json::json;
/// let options = json!([["draft", "Draft"], ["published", "Published"]]);
/// let html = select(&[json!("post"), json!("status"), options, json!("published")]).unwrap();
/// assert!(html.as_str().unwrap().contains(
///     "<option value=\"published\" selected>Published</option>"
/// ));
/// ```
pub fn select(arguments: &[Json]) -> Option<Json> {
    let (name, id) = field_attributes(arguments.first()?, arguments.get(1)?)?;
    let options = arguments.get(2)?.as_array()?;
    let selected = arguments.get(3).map(display).unwrap_or_default();

    let html = render_options(options, &selected);
    let name = escaped(&name);
    let id = escaped(&id);
    Some(Json::String(format!(
        "<select name=\"{name}\" id=\"{id}\">{html}</select>"
    )))
}

/// The `<option>` list a `select` needs, shared by the blockless helper and
/// the form builder's `select`.
///
/// Each entry is a `[value, label]` pair or an object with `value` and
/// `label` keys. A pair with an empty label uses the value as its text, and
/// the option whose value equals `selected` is marked. Every value and label
/// is escaped here: the caller writes the surrounding `<select>`.
pub(crate) fn render_options(options: &[Json], selected: &str) -> String {
    let mut html = String::new();
    for option in options {
        let (value, label) = match option {
            Json::Array(pair) => (
                pair.first().map(display).unwrap_or_default(),
                pair.get(1).map(display).unwrap_or_default(),
            ),
            Json::Object(object) => (
                object.get("value").map(display).unwrap_or_default(),
                object.get("label").map(display).unwrap_or_default(),
            ),
            _ => continue,
        };
        let label = if label.is_empty() {
            value.clone()
        } else {
            label
        };
        let selected_attribute = if value == selected { " selected" } else { "" };
        let value = escaped(&value);
        let label = escaped(&label);
        html.push_str(&format!(
            "<option value=\"{value}\"{selected_attribute}>{label}</option>"
        ));
    }
    html
}

/// `<%- submit("Save post", "button") %>` — the form's submit button.
///
/// The second argument is a class, so a template can reuse the stylesheet's
/// button style without writing the element by hand. Returns `None` without a
/// label.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::submit;
/// # use serde_json::json;
/// assert_eq!(
///     submit(&[json!("Save post"), json!("button")]).unwrap(),
///     json!("<button type=\"submit\" class=\"button\">Save post</button>")
/// );
/// ```
pub fn submit(arguments: &[Json]) -> Option<Json> {
    let label = arguments.first().map(display).unwrap_or_default();
    if label.trim().is_empty() {
        return None;
    }
    let class = arguments.get(1).map(display).unwrap_or_default();

    let class = if class.is_empty() {
        String::new()
    } else {
        format!(" class=\"{}\"", escaped(&class))
    };
    let label = escaped(&label);
    Some(Json::String(format!(
        "<button type=\"submit\"{class}>{label}</button>"
    )))
}

/// `$1,234.50`, as `number_to_currency(1234.5)`; the second argument replaces
/// the unit (`number_to_currency(1234.5, "€")`).
///
/// The value is rounded to cents and grouped with commas, with the sign ahead
/// of the unit the way Rails prints it. A value that is not a number is
/// returned unchanged rather than raising: a page must not fail over a
/// formatting detail.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::number_to_currency;
/// # use serde_json::json;
/// assert_eq!(
///     number_to_currency(&[json!(1234.5)]),
///     "$1,234.50"
/// );
/// assert_eq!(
///     number_to_currency(&[json!(1234.5), json!("€")]),
///     "€1,234.50"
/// );
/// ```
pub fn number_to_currency(arguments: &[Json]) -> String {
    let raw = arguments.first().map(display).unwrap_or_default();
    let unit = arguments
        .get(1)
        .map(display)
        .unwrap_or_else(|| "$".to_string());
    let Ok(amount) = raw.trim().parse::<f64>() else {
        return raw;
    };
    let sign = if amount < 0.0 { "-" } else { "" };
    let cents = (amount.abs() * 100.0).round() as u64;
    let grouped = with_delimiter(&format!("{}.{:02}", cents / 100, cents % 100), ',');
    format!("{sign}{unit}{grouped}")
}

/// The tag `javascript_include_tag` and `stylesheet_link_tag` build.
///
/// One enum keeps the two shapes together: the name and escaping are the
/// same, and only the wrapper differs.
enum IncludeTag {
    Script,
    Stylesheet,
}

/// `<%= asset_path("app.css") %>` — the path of a compiled asset.
///
/// The manifest written by [`crate::assets::fingerprint`] is read under
/// the current render's public root; an uncompiled asset falls back to
/// `/<name>` in development. An invalid name is `None`, so the template
/// reports an unknown helper rather than an `<img src="../">` that names the
/// wrong thing.
///
/// # Examples
///
/// ```
/// # use iron_view::assets::with_root;
/// # use iron_view::helpers::asset_path;
/// # use serde_json::json;
/// // With nothing compiled, the development path is used.
/// let path = with_root(std::env::temp_dir(), || asset_path(&[json!("app.css")]));
/// assert_eq!(path.unwrap(), json!("/app.css"));
/// ```
pub fn asset_path(arguments: &[Json]) -> Option<Json> {
    let name = arguments.first().map(display)?;
    super::assets::asset_path(&name).map(Json::String)
}

/// `<%= javascript_include_tag("app.js") %>` — a script tag for an asset.
///
/// # Examples
///
/// ```
/// # use iron_view::assets::with_root;
/// # use iron_view::helpers::javascript_include_tag;
/// # use serde_json::json;
/// let tag = with_root(std::env::temp_dir(), || {
///     javascript_include_tag(&[json!("app.js")])
/// });
/// assert_eq!(tag.unwrap(), json!("<script src=\"/app.js\"></script>"));
/// ```
pub fn javascript_include_tag(arguments: &[Json]) -> Option<Json> {
    include_tag(arguments, IncludeTag::Script)
}

/// `<%= stylesheet_link_tag("app.css") %>` — a stylesheet link for an asset.
///
/// Rails' name is `stylesheet_link_tag`; `stylesheet_include_tag` reaches
/// the same helper, because the card that asked for this helper used that
/// spelling.
///
/// # Examples
///
/// ```
/// # use iron_view::assets::with_root;
/// # use iron_view::helpers::stylesheet_link_tag;
/// # use serde_json::json;
/// let tag = with_root(std::env::temp_dir(), || {
///     stylesheet_link_tag(&[json!("app.css")])
/// });
/// assert_eq!(
///     tag.unwrap(),
///     json!("<link rel=\"stylesheet\" href=\"/app.css\">")
/// );
/// ```
pub fn stylesheet_link_tag(arguments: &[Json]) -> Option<Json> {
    include_tag(arguments, IncludeTag::Stylesheet)
}

/// The common half of the two include tags.
///
/// The asset path is HTML-escaped as an attribute value: a name is a path,
/// not trusted markup, and `asset_path` refuses the names that could leave
/// `public/`. A missing or invalid name is `None`.
fn include_tag(arguments: &[Json], tag: IncludeTag) -> Option<Json> {
    let name = arguments.first().map(display)?;
    let path = escaped(&super::assets::asset_path(&name)?);
    Some(Json::String(match tag {
        IncludeTag::Script => format!("<script src=\"{path}\"></script>"),
        IncludeTag::Stylesheet => format!("<link rel=\"stylesheet\" href=\"{path}\">"),
    }))
}

/// `("post", "title")` → `("post[title]", "post_title")`: the name `Params`
/// nests and the id a label points at.
///
/// An empty model or field is a template bug rather than a value, so it is
/// `None`: an input that can never be submitted is worse than an error that
/// names the expression.
fn field_attributes(model: &Json, field: &Json) -> Option<(String, String)> {
    let model = display(model);
    let field = display(field);
    if model.trim().is_empty() || field.trim().is_empty() {
        return None;
    }
    Some((format!("{model}[{field}]"), format!("{model}_{field}")))
}

/// `time_ago` in the render's locale, with English as the fallback.
///
/// The buckets come from [`iron_foundation::time::time_ago_parts`], so a locale only
/// supplies `time.*` messages and its plural forms. A locale without them,
/// or a caller outside a render, gets the English phrase.
fn localized_time_ago(timestamp: &str) -> String {
    use iron_foundation::time::TimeAgo;
    let (key, count) = match time::time_ago_parts(timestamp) {
        TimeAgo::JustNow => ("time.just_now", None),
        TimeAgo::AboutAMinute => ("time.about_a_minute", None),
        TimeAgo::AboutAnHour => ("time.about_an_hour", None),
        TimeAgo::InTheFuture => ("time.in_the_future", None),
        TimeAgo::Unknown => ("time.unknown", None),
        TimeAgo::Seconds(count) => ("time.seconds", Some(count)),
        TimeAgo::Minutes(count) => ("time.minutes", Some(count)),
        TimeAgo::Hours(count) => ("time.hours", Some(count)),
        TimeAgo::Days(count) => ("time.days", Some(count)),
        TimeAgo::Months(count) => ("time.months", Some(count)),
        TimeAgo::Years(count) => ("time.years", Some(count)),
    };
    let variables = JsonMap::new();
    super::i18n::translate(key, count, &variables)
        .unwrap_or_else(|_| time::time_ago_in_words(timestamp))
}

/// `t("posts.count", 3, @vars, "fr", "Posts", "posts")` — the translation helper.
///
/// The key is the first argument, the count the optional second, the
/// variables the optional third (a JSON object, `@vars`), a per-call locale
/// the optional fourth and a fallback the optional fifth. The engine passes
/// positional arguments, so named variables are one object rather than
/// Rails' keyword arguments; that is documented in [`crate::i18n`].
/// An empty fourth argument means the render's locale.
///
/// The fallback and scope arguments each take either one string or an array
/// of strings: the last fallback entry is a literal string, earlier entries
/// are keys tried in order. The optional sixth argument is the scope: one
/// key or an array of keys joined with dots in front of the key, so
/// `t("count", 3, @vars, "fr", "Posts", "posts")` looks up
/// `posts.count` first. Two public forms match the helper. If Nick keeps
/// the new API, `translate_in` takes the slice form `defaults: &[&str]` and
/// `scopes: &[&str]` (`&[]` when unused). If Nick keeps the old API,
/// `translate_in` takes `default: Option<&str>` and there is no scope
/// argument; the chain and scope move to separate functions.
///
/// A missing message is Rails' visible `translation missing: locale.key`
/// marker rather than an empty string or a failed page; the module function
/// returns the error for a caller that needs it. The rendered value is
/// escaped by the engine as any other `<%= %>` value is.
fn translate_helper(arguments: &[Json]) -> Option<Json> {
    let key = arguments.first()?.as_str()?;
    let count = arguments.get(1).and_then(|value| {
        value
            .as_i64()
            .or_else(|| value.as_str().and_then(|text| text.parse::<i64>().ok()))
    });
    let variables = match arguments.get(2) {
        Some(Json::Object(variables)) => variables.clone(),
        _ => JsonMap::new(),
    };
    let locale = arguments
        .get(3)
        .and_then(Json::as_str)
        .filter(|locale| !locale.is_empty());
    let default = arguments.get(4).and_then(Json::as_str);
    let translated = super::i18n::translate_in(key, count, &variables, locale, default)
        .unwrap_or_else(|_| match locale {
            Some(locale) => super::i18n::missing_marker_in(locale, key),
            None => super::i18n::missing_marker(key),
        });
    Some(Json::String(translated))
}

/// HTML-escape one value. Every attribute and text node the form helpers
/// write goes through this: a helper returns markup, so this is the only thing
/// between a user's value and the page.
fn escaped(value: &str) -> String {
    iron_foundation::http::escape_html(value)
}

/// Append a path segment: `join_path(urls.posts, @post.id)` → `/posts/1`.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::join_path;
/// assert_eq!(join_path("/posts/", "/1"), "/posts/1");
/// assert_eq!(join_path("/posts", ""), "/posts");
/// ```
pub fn join_path(base: &str, segment: &str) -> String {
    let base = base.trim_end_matches('/');
    let segment = segment.trim_start_matches('/');
    if segment.is_empty() {
        base.to_string()
    } else {
        format!("{base}/{segment}")
    }
}

/// Group digits: `1234567` → `1,234,567`.
///
/// # Examples
///
/// ```
/// # use iron_view::helpers::with_delimiter;
/// assert_eq!(with_delimiter("1234567", ','), "1,234,567");
/// assert_eq!(with_delimiter("-1000.50", ','), "-1,000.50");
/// ```
pub fn with_delimiter(value: &str, delimiter: char) -> String {
    let (integer, fraction) = match value.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (value, None),
    };
    let negative = integer.starts_with('-');
    let digits: Vec<char> = integer.trim_start_matches('-').chars().collect();
    let mut grouped = String::new();
    for (index, digit) in digits.iter().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(delimiter);
        }
        grouped.push(*digit);
    }
    if negative {
        grouped.insert(0, '-');
    }
    match fraction {
        Some(fraction) => format!("{grouped}.{fraction}"),
        None => grouped,
    }
}

/// `<%- content_tag("section", @body, "card") %>` — a tag from a fixed list.
///
/// The tag must be one of the semantic tags a page uses; `script`, `style`
/// and an unknown name are refused, so this helper cannot write one. The
/// content and the class are escaped.
///
/// The list is `div`, `section`, `article`, `header`, `footer`, `nav`,
/// `aside`, `main`, `p`, `span`, `ul`, `ol`, `li`, `table`, `thead`, `tbody`,
/// `tr`, `td`, `th` and `h1`–`h6`.
pub fn content_tag(arguments: &[Json]) -> Option<Json> {
    const TAGS: &[&str] = &[
        "div", "section", "article", "header", "footer", "nav", "aside", "main", "p", "span", "ul",
        "ol", "li", "table", "thead", "tbody", "tr", "td", "th", "h1", "h2", "h3", "h4", "h5",
        "h6",
    ];
    let tag = arguments.first().map(display)?;
    if !TAGS.contains(&tag.as_str()) {
        return None;
    }
    let content = arguments.get(1).map(display).unwrap_or_default();
    let class = arguments.get(2).map(display).unwrap_or_default();
    let class = if class.is_empty() {
        String::new()
    } else {
        format!(" class=\"{}\"", escaped(&class))
    };
    Some(Json::String(format!(
        "<{tag}{class}>{}</{tag}>",
        escaped(&content)
    )))
}

/// `<%- image_tag("/cover.png", "Cover", "cover") %>` — an image.
///
/// The source is required; the alt text and class are omitted when empty.
/// Every attribute is escaped.
pub fn image_tag(arguments: &[Json]) -> Option<Json> {
    let src = arguments.first().map(display)?;
    let alt = arguments.get(1).map(display).unwrap_or_default();
    let class = arguments.get(2).map(display).unwrap_or_default();

    let mut html = format!("<img src=\"{}\"", escaped(&src));
    if !alt.is_empty() {
        html.push_str(&format!(" alt=\"{}\"", escaped(&alt)));
    }
    if !class.is_empty() {
        html.push_str(&format!(" class=\"{}\"", escaped(&class)));
    }
    html.push('>');
    Some(Json::String(html))
}

/// `<%- simple_format(@post.body) %>` — paragraphs from plain text.
///
/// A blank line starts a new paragraph and a single newline becomes `<br>`.
/// The input is escaped first, so no HTML in the text reaches the page.
pub fn simple_format(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    text.split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .map(|paragraph| format!("<p>{}</p>", escaped(paragraph).replace('\n', "<br>")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `dom_id("post", 7)` → `post_7` — a stable id for a record.
///
/// The model name is underscored and slugified, so `BlogPost` becomes
/// `blog_post`. An id that is missing, null or empty is refused.
pub fn dom_id(arguments: &[Json]) -> Option<Json> {
    let model = arguments.first().map(display)?;
    let id = arguments.get(1)?;
    if id.is_null() {
        return None;
    }
    let id = display(id);
    if id.trim().is_empty() {
        return None;
    }
    let model = inflect::slugify(&inflect::underscore(&model)).replace('-', "_");
    Some(Json::String(format!("{model}_{id}")))
}

/// `number_to_percentage(0.875, 1)` → `87.5%`.
///
/// The value is a ratio, not a 0–100 number, so it is multiplied by 100. The
/// precision defaults to 0. A value that is not a number is returned as text
/// rather than failing a page.
pub fn number_to_percentage(arguments: &[Json]) -> String {
    let raw = arguments.first().map(display).unwrap_or_default();
    let precision = arguments.get(1).and_then(Json::as_u64).unwrap_or(0).min(20) as usize;
    match raw.trim().parse::<f64>() {
        Ok(value) => format!("{:.*}%", precision, value * 100.0),
        Err(_) => raw,
    }
}

/// `number_with_precision(3.14159, 2)` → `3.14`.
///
/// The precision defaults to 2 and no grouping is added. A value that is not
/// a number is returned as text rather than failing a page.
pub fn number_with_precision(arguments: &[Json]) -> String {
    let raw = arguments.first().map(display).unwrap_or_default();
    let precision = arguments.get(1).and_then(Json::as_u64).unwrap_or(2).min(20) as usize;
    match raw.trim().parse::<f64>() {
        Ok(value) => format!("{value:.precision$}"),
        Err(_) => raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pluralize_helper_matches_the_inflector() {
        assert_eq!(
            call("pluralize", &[json!(1), json!("post")]).unwrap(),
            json!("1 post")
        );
        assert_eq!(
            call("pluralize", &[json!(3), json!("category")]).unwrap(),
            json!("3 categories")
        );
    }

    #[test]
    fn truncate_adds_an_ellipsis() {
        assert_eq!(
            call("truncate", &[json!("abcdefghij"), json!(6)]).unwrap(),
            json!("abc...")
        );
        assert_eq!(
            call("truncate", &[json!("short"), json!(10)]).unwrap(),
            json!("short")
        );
    }

    #[test]
    fn text_case_helpers() {
        assert_eq!(call("upcase", &[json!("abc")]).unwrap(), json!("ABC"));
        assert_eq!(call("downcase", &[json!("ABC")]).unwrap(), json!("abc"));
        assert_eq!(call("capitalize", &[json!("abc")]).unwrap(), json!("Abc"));
        assert_eq!(
            call("titleize", &[json!("post_comment")]).unwrap(),
            json!("Post Comment")
        );
    }

    #[test]
    fn default_falls_back_for_blank_values() {
        assert_eq!(
            call("default", &[json!(""), json!("n/a")]).unwrap(),
            json!("n/a")
        );
        assert_eq!(
            call("default", &[json!("x"), json!("n/a")]).unwrap(),
            json!("x")
        );
    }

    #[test]
    fn numbers_are_grouped() {
        assert_eq!(
            call("number_with_delimiter", &[json!(1234567)]).unwrap(),
            json!("1,234,567")
        );
        assert_eq!(
            call("number_with_delimiter", &[json!(-1000)]).unwrap(),
            json!("-1,000")
        );
        assert_eq!(
            call("number_with_delimiter", &[json!(999)]).unwrap(),
            json!("999")
        );
    }

    #[test]
    fn time_helpers_format_timestamps() {
        assert_eq!(
            call("date", &[json!("2026-03-07T05:04:03Z")]).unwrap(),
            json!("March  7, 2026")
        );
        assert_eq!(
            call("year", &[json!("2026-03-07T05:04:03Z")]).unwrap(),
            json!("2026")
        );
    }

    #[test]
    fn link_to_escapes_its_parts() {
        assert_eq!(
            call("link_to", &[json!("<b>"), json!("/a?b=1&c=2")]).unwrap(),
            json!("<a href=\"/a?b=1&amp;c=2\">&lt;b&gt;</a>")
        );
    }

    #[test]
    fn button_to_renders_a_form_with_the_token_and_method_override() {
        let html = button_to(
            &[json!("Delete"), json!("/posts/1"), json!("delete")],
            Some("token-123"),
        )
        .unwrap();
        assert_eq!(
            html.as_str().unwrap(),
            "<form method=\"post\" action=\"/posts/1\">\
             <input type=\"hidden\" name=\"authenticity_token\" value=\"token-123\">\
             <input type=\"hidden\" name=\"_method\" value=\"delete\">\
             <button type=\"submit\">Delete</button></form>"
        );
    }

    #[test]
    fn button_to_get_is_a_plain_form_and_post_needs_no_override() {
        let get = button_to(
            &[json!("Search"), json!("/search"), json!("get")],
            Some("t"),
        )
        .unwrap();
        let get = get.as_str().unwrap();
        assert!(get.starts_with("<form method=\"get\" action=\"/search\">"));
        assert!(!get.contains("authenticity_token"));
        assert!(!get.contains("_method"));

        let post = button_to(&[json!("Save"), json!("/posts")], Some("t")).unwrap();
        let post = post.as_str().unwrap();
        assert!(post.contains("authenticity_token"));
        assert!(!post.contains("_method"));
    }

    #[test]
    fn button_to_escapes_every_attribute() {
        let html = button_to(
            &[
                json!("<script>"),
                json!("/a?b=1&c=2"),
                json!("delete"),
                json!("x\">y"),
            ],
            Some("a\"b"),
        )
        .unwrap();
        let html = html.as_str().unwrap();
        assert!(html.contains("value=\"a&quot;b\""));
        assert!(html.contains("action=\"/a?b=1&amp;c=2\""));
        assert!(html.contains("<button type=\"submit\">&lt;script&gt;</button>"));
        assert!(html.contains("class=\"x&quot;&gt;y\""));
    }

    #[test]
    fn button_to_needs_an_action() {
        assert!(button_to(&[json!("Delete")], Some("t")).is_none());
        assert!(button_to(&[json!("Delete"), json!("")], None).is_none());
    }

    #[test]
    fn filters_reuse_helpers() {
        assert_eq!(filter("upcase", json!("abc"), None).unwrap(), json!("ABC"));
        assert_eq!(
            filter("truncate", json!("abcdefghij"), Some("6")).unwrap(),
            json!("abc...")
        );
    }

    #[test]
    fn unknown_helpers_return_none() {
        assert!(call("does_not_exist", &[]).is_none());
        assert!(filter("does_not_exist", json!("x"), None).is_none());
    }

    #[test]
    fn asset_helpers_use_the_manifest_and_fall_back() {
        let root = std::env::temp_dir().join(format!(
            "iron-asset-helpers-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let source = root.join("src");
        let public = root.join("public");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("app.css"), "body {}").unwrap();
        let compiled = {
            crate::assets::fingerprint(&public, &source).unwrap();
            crate::assets::manifest_entries(&public)["app.css"].clone()
        };

        crate::assets::with_root(&public, || {
            assert_eq!(
                call("asset_path", &[json!("app.css")]).unwrap(),
                json!(compiled)
            );
            assert_eq!(
                call("asset_path", &[json!("print.css")]).unwrap(),
                json!("/print.css")
            );
            assert_eq!(
                call("stylesheet_link_tag", &[json!("app.css")]).unwrap(),
                json!(format!("<link rel=\"stylesheet\" href=\"{compiled}\">"))
            );
            assert_eq!(
                call("javascript_include_tag", &[json!("app.js")]).unwrap(),
                json!("<script src=\"/app.js\"></script>")
            );
        });

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn include_tags_escape_paths_and_refuse_traversal() {
        crate::assets::with_root(std::env::temp_dir(), || {
            assert_eq!(
                call("stylesheet_link_tag", &[json!("a&b.css")]).unwrap(),
                json!("<link rel=\"stylesheet\" href=\"/a&amp;b.css\">")
            );
            for name in ["../app.css", "/app.css", "a\\b.css", "a:b.css"] {
                assert!(call("asset_path", &[json!(name)]).is_none());
                assert!(call("javascript_include_tag", &[json!(name)]).is_none());
                assert!(call("stylesheet_link_tag", &[json!(name)]).is_none());
            }
        });
    }

    #[test]
    fn form_tag_renders_the_token_and_the_method_override() {
        let html = call_with(
            "form_tag",
            &[json!("/posts/1"), json!("patch"), json!("stack")],
            Some("token-123"),
        )
        .unwrap();
        assert_eq!(
            html.as_str().unwrap(),
            "<form method=\"post\" action=\"/posts/1\" class=\"stack\">\
             <input type=\"hidden\" name=\"authenticity_token\" value=\"token-123\">\
             <input type=\"hidden\" name=\"_method\" value=\"patch\">"
        );
    }

    #[test]
    fn form_tag_get_and_post_carry_only_what_they_need() {
        let post = call_with("form_tag", &[json!("/posts"), json!("post")], Some("t")).unwrap();
        let post = post.as_str().unwrap();
        assert!(post.starts_with("<form method=\"post\" action=\"/posts\">"));
        assert!(post.contains("authenticity_token"));
        assert!(!post.contains("_method"));

        let get = call_with("form_tag", &[json!("/search"), json!("get")], Some("t")).unwrap();
        assert_eq!(
            get.as_str().unwrap(),
            "<form method=\"get\" action=\"/search\">"
        );
    }

    #[test]
    fn form_tag_rejects_an_unknown_method() {
        // A typo must not tunnel into `update` through the POST member route.
        assert!(form_tag(&[json!("/posts/1"), json!("pach")], Some("t")).is_none());
        assert!(form_tag(&[json!("/posts/1"), json!("delete")], Some("t")).is_some());
    }

    #[test]
    fn form_tag_needs_an_action_and_form_end_closes_it() {
        assert!(call_with("form_tag", &[], Some("t")).is_none());
        assert!(call_with("form_tag", &[json!("")], Some("t")).is_none());
        assert_eq!(call("form_end", &[]).unwrap(), json!("</form>"));
    }

    #[test]
    fn form_helpers_escape_every_attribute() {
        let html = call_with(
            "form_tag",
            &[json!("/a?b=1&c=2"), json!("patch"), json!("x\">y")],
            Some("a\"b"),
        )
        .unwrap();
        let html = html.as_str().unwrap();
        assert!(html.contains("action=\"/a?b=1&amp;c=2\""));
        assert!(html.contains("class=\"x&quot;&gt;y\""));
        assert!(html.contains("value=\"a&quot;b\""));
    }

    #[test]
    fn text_fields_carry_the_bracket_name_and_the_id() {
        assert_eq!(
            call(
                "text_field",
                &[json!("post"), json!("title"), json!("Hello")]
            )
            .unwrap(),
            json!("<input type=\"text\" name=\"post[title]\" id=\"post_title\" value=\"Hello\">")
        );
        assert_eq!(
            call(
                "text_field",
                &[
                    json!("post"),
                    json!("title"),
                    json!("Hi"),
                    json!("A clear headline"),
                ],
            )
            .unwrap(),
            json!(
                "<input type=\"text\" name=\"post[title]\" id=\"post_title\" value=\"Hi\" \
                 placeholder=\"A clear headline\">"
            )
        );
        assert_eq!(
            call("hidden_field", &[json!("post"), json!("id"), json!(7)]).unwrap(),
            json!("<input type=\"hidden\" name=\"post[id]\" id=\"post_id\" value=\"7\">")
        );
    }

    #[test]
    fn text_fields_escape_a_hostile_value() {
        assert_eq!(
            call(
                "text_field",
                &[json!("post"), json!("title"), json!("\"><script>")],
            )
            .unwrap(),
            json!(
                "<input type=\"text\" name=\"post[title]\" id=\"post_title\" \
                 value=\"&quot;&gt;&lt;script&gt;\">"
            )
        );
    }

    #[test]
    fn text_area_escapes_its_content_and_takes_rows() {
        assert_eq!(
            call(
                "text_area",
                &[json!("post"), json!("body"), json!("</textarea><b>")],
            )
            .unwrap(),
            json!(
                "<textarea name=\"post[body]\" id=\"post_body\" rows=\"10\">\
                 &lt;/textarea&gt;&lt;b&gt;</textarea>"
            )
        );
        assert_eq!(
            call(
                "text_area",
                &[
                    json!("post"),
                    json!("body"),
                    json!("x"),
                    json!("Write"),
                    json!(4),
                ],
            )
            .unwrap(),
            json!(
                "<textarea name=\"post[body]\" id=\"post_body\" rows=\"4\" \
                 placeholder=\"Write\">x</textarea>"
            )
        );
    }

    #[test]
    fn labels_point_at_their_field() {
        assert_eq!(
            call("label", &[json!("post"), json!("title"), json!("<Title>")]).unwrap(),
            json!("<label for=\"post_title\">&lt;Title&gt;</label>")
        );
    }

    #[test]
    fn select_marks_the_selected_option() {
        let options = json!([["draft", "Draft"], ["published", "Published"]]);
        assert_eq!(
            call(
                "select",
                &[json!("post"), json!("status"), options, json!("published")],
            )
            .unwrap(),
            json!(
                "<select name=\"post[status]\" id=\"post_status\">\
                 <option value=\"draft\">Draft</option>\
                 <option value=\"published\" selected>Published</option></select>"
            )
        );

        let objects = json!([{ "value": "a", "label": "A" }]);
        assert_eq!(
            call("select", &[json!("post"), json!("status"), objects]).unwrap(),
            json!(
                "<select name=\"post[status]\" id=\"post_status\">\
                 <option value=\"a\">A</option></select>"
            )
        );
    }

    #[test]
    fn select_escapes_options_and_falls_back_to_the_value() {
        let options = json!([["<x>", ""]]);
        assert_eq!(
            call("select", &[json!("post"), json!("status"), options]).unwrap(),
            json!(
                "<select name=\"post[status]\" id=\"post_status\">\
                 <option value=\"&lt;x&gt;\">&lt;x&gt;</option></select>"
            )
        );
    }

    #[test]
    fn submit_renders_a_button_with_an_optional_class() {
        assert_eq!(
            call("submit", &[json!("Save post")]).unwrap(),
            json!("<button type=\"submit\">Save post</button>")
        );
        assert_eq!(
            call("submit", &[json!("Save post"), json!("button")]).unwrap(),
            json!("<button type=\"submit\" class=\"button\">Save post</button>")
        );
        assert!(call("submit", &[json!("  ")]).is_none());
    }

    #[test]
    fn currency_is_rounded_grouped_and_units_are_replaceable() {
        assert_eq!(
            call("number_to_currency", &[json!(1234.5)]).unwrap(),
            json!("$1,234.50")
        );
        assert_eq!(
            call("number_to_currency", &[json!(-1234.5)]).unwrap(),
            json!("-$1,234.50")
        );
        assert_eq!(
            call("number_to_currency", &[json!(0)]).unwrap(),
            json!("$0.00")
        );
        assert_eq!(
            call("number_to_currency", &[json!(1234.567), json!("€")]).unwrap(),
            json!("€1,234.57")
        );
        assert_eq!(
            call("number_to_currency", &[json!("not a number")]).unwrap(),
            json!("not a number")
        );
    }

    #[test]
    fn field_helpers_need_a_model_and_a_field() {
        assert!(call("text_field", &[json!("post")]).is_none());
        assert!(call("text_field", &[json!(""), json!("title")]).is_none());
        assert!(call("text_area", &[json!("post")]).is_none());
        assert!(call("check_box", &[json!("post")]).is_none());
        assert!(call("select", &[json!("post"), json!("status")]).is_none());
        assert!(call("label", &[json!("post")]).is_none());
        assert!(call("hidden_field", &[json!("post")]).is_none());
    }

    #[test]
    fn password_field_never_echoes_the_value() {
        let html = call(
            "password_field",
            &[json!("user"), json!("password"), json!("secret")],
        )
        .unwrap();
        assert_eq!(
            html,
            json!(
                "<input type=\"password\" name=\"user[password]\" id=\"user_password\" value=\"\">"
            )
        );
        assert!(!html.as_str().unwrap().contains("secret"));
        let with_placeholder = call(
            "password_field",
            &[
                json!("user"),
                json!("password"),
                json!("secret"),
                json!("Repeat"),
            ],
        )
        .unwrap();
        assert_eq!(
            with_placeholder,
            json!("<input type=\"password\" name=\"user[password]\" id=\"user_password\" value=\"\" placeholder=\"Repeat\">")
        );
    }

    #[test]
    fn number_field_pins_its_step() {
        let with_default_step =
            call("number_field", &[json!("post"), json!("views"), json!(42)]).unwrap();
        assert_eq!(
            with_default_step,
            json!("<input type=\"number\" name=\"post[views]\" id=\"post_views\" value=\"42\" step=\"1\">")
        );
        let explicit = call(
            "number_field",
            &[json!("post"), json!("views"), json!(5), json!(42)],
        )
        .unwrap();
        assert_eq!(
            explicit,
            json!("<input type=\"number\" name=\"post[views]\" id=\"post_views\" value=\"42\" step=\"5\">")
        );
        let decimal = call(
            "number_field",
            &[
                json!("product"),
                json!("price"),
                json!("0.01"),
                json!("9.99"),
                json!("Price"),
            ],
        )
        .unwrap();
        assert_eq!(
            decimal,
            json!("<input type=\"number\" name=\"product[price]\" id=\"product_price\" value=\"9.99\" step=\"0.01\" placeholder=\"Price\">")
        );
    }

    #[test]
    fn t_and_translate_use_the_current_locale_and_count() {
        use std::sync::Arc;

        let mut translations = crate::i18n::Translations::new("en");
        translations
            .load_str(
                "en",
                r#"{
                    "greeting": "Hi %{name}",
                    "posts": { "count": { "one": "1 post", "other": "%{count} posts" } }
                }"#,
            )
            .unwrap();
        let translations = Arc::new(translations);

        crate::i18n::with_context(translations, "en", || {
            assert_eq!(
                call("t", &[json!("posts.count"), json!(3)]).unwrap(),
                json!("3 posts")
            );
            assert_eq!(
                call("translate", &[json!("posts.count"), json!(1)]).unwrap(),
                json!("1 post")
            );
            assert_eq!(
                call(
                    "t",
                    &[json!("greeting"), json!(0), json!({ "name": "Grace" })]
                )
                .unwrap(),
                json!("Hi Grace")
            );
            // A missing message is visible, not empty.
            assert_eq!(
                call("t", &[json!("posts.missing")]).unwrap(),
                json!("translation missing: en.posts.missing")
            );

            // A per-call locale is the fourth argument and a fallback the
            // fifth; the marker names the locale that was asked for.
            assert_eq!(
                call(
                    "t",
                    &[
                        json!("posts.missing"),
                        json!(0),
                        json!({}),
                        json!("fr"),
                        json!("Rien")
                    ]
                )
                .unwrap(),
                json!("Rien")
            );
            assert_eq!(
                call(
                    "t",
                    &[json!("posts.missing"), json!(0), json!({}), json!("fr")]
                )
                .unwrap(),
                json!("translation missing: fr.posts.missing")
            );
        });

        // Outside a render there is no current locale; the helper still
        // returns a marker rather than an empty string.
        assert_eq!(
            call("t", &[json!("greeting")]).unwrap(),
            json!("translation missing: greeting")
        );
        assert!(call("t", &[]).is_none());
    }
}
