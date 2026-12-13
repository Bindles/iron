//! `form_with`: the form builder, `do |form|` included.
//!
//! The blockless helpers live in [`super::helpers`]; this module is the
//! builder that a template hands to a block, so `form.text_field(...)` knows
//! the model and the attribute it belongs to:
//!
//! ```erb
//! <%- form_with(@post, @form_action) do |form| %>
//!   <%- form.label("title", "Title") %>
//!   <%- form.text_field("title", @post.title, "A clear headline") %>
//!   <%- form.select("status", @status_options) %>
//!   <%- form.check_box("published") %>
//!   <%- form.submit("Save post", "button") %>
//! <% end %>
//! ```
//!
//! `form_with_resource` is the same builder when the caller names the model's
//! class instead of its URL. Rust has no runtime class, so the class is the
//! collection segment the caller passes, and the builder derives the rest the
//! way Rails derives it from `model_name` and `persisted?`:
//!
//! ```erb
//! <%- form_with_resource("posts", @post) do |form| %>
//!   ...
//! <% end %>
//! ```
//!
//! A new record posts to `/posts`; a persisted one patches `/posts/7`.
//!
//! | Rails | iron |
//! |---|---|
//! | `form_with(model: @post)` | `form_with(@post, @form_action)`, or `form_with_resource("posts", @post)` |
//! | `form.text_field :title` | `form.text_field("title")` |
//! | `form.select :status, choices` | `form.select("status", @status_options)` |
//! | `form.file_field :cover` | `form.file_field("cover")` |
//! | `form.rich_text_area :body` | `form.rich_text_area("body")` |
//! | `form.fields_for :comments` | `fields_for(form, "comments_attributes", 0)` |
//! | `form.submit` | `form.submit("Save post")` |
//!
//! The positional arguments follow the blockless helpers: a field's value
//! is the second argument and its placeholder the third (`text_field`), with
//! a textarea's placeholder fourth and its rows fifth (`text_area`). A
//! textarea also takes the shorter `text_area(field, placeholder, rows)`. A
//! block helper's markup is printed raw in every tag form; `<%` and `<%=`
//! are not escaped, because escaping the form would print it as text.
//!
//! The arguments beyond the name:
//!
//! | helper | arguments |
//! |---|---|
//! | `select(field, options[, selected[, attributes]])` | options are `[value, label]` pairs or `{value, label}` objects; a third argument overrides the model's value, and `""` selects nothing |
//! | `file_field(field[, accept[, attributes]])` | `accept` becomes the input's `accept` attribute |
//! | `rich_text_area` | the same value, placeholder, rows and attributes arguments as `text_area` |
//! | `check_box(field[, checked[, attributes]])` | the second argument overrides the model's boolean |
//! | `date_field(field[, attributes])` | the value is the model's `YYYY-MM-DD` date |
//! | `radio_button(field, value[, attributes])` | the value is the radio's value |
//! | `number_field(field[, step[, value[, attributes]]])` | step defaults to `1` |
//! | `hidden_field`, `label` | the value or the label text; a label defaults to the humanised field |
//!
//! The last argument of a field can be an attribute object. It accepts
//! `required`, `maxlength`, `min`, `max`, `step`, `autocomplete`, `width`,
//! `height`, `aria-label`, `aria-describedby`, `aria-invalid` and
//! `aria-required`. `true` writes a bare attribute, `false` and null drop it,
//! strings are escaped, and an unknown key is ignored.
//!
//! # Nested builders
//!
//! The engine parses `helper(...) do |value|`, not `receiver.helper(...) do`,
//! because a block's head has no receiver in its grammar. The nested builder
//! is therefore a block helper of its own, with the parent first:
//!
//! ```erb
//! <%- form_with_resource("posts", @post) do |form| %>
//!   <%- fields_for(form, "comments_attributes", 0) do |comment| %>
//!     <%- comment.text_field("author") %>
//!     <%- comment.text_area("body", "", "Say something useful", 3) %>
//!   <% end %>
//! <% end %>
//! ```
//!
//! That writes `post[comments_attributes][0][author]` and
//! `post[comments_attributes][0][body]` (ids
//! `post_comments_attributes_0_author` and `post_comments_attributes_0_body`),
//! which `Params` reads back as
//! `params["post"]["comments_attributes"]["0"]["author"]` — the shape Rails'
//! `accepts_nested_attributes_for` expects. The third argument is the index
//! and may be omitted; the fourth is the child object, whose values fill the
//! fields. Nested builders nest again, so
//! `fields_for(comment, "replies_attributes", 0)` extends the same prefix.
//!
//! # What is added, and what is not
//!
//! The engine parses a helper call with a block and calls [`call_block`],
//! which is the seam this module fills for `form_with`, `form_with_resource`
//! and `fields_for`. The engine does not special-case the builder: it
//! resolves `form.text_field` through [`call_method`] like any other
//! receiver.
//!
//! Divergences are deliberate rather than approximated:
//!
//! - **No `form.fields_for`.** See above: the block syntax has no receiver,
//!   so `fields_for` is a top-level helper that takes the builder first.
//! - **No rich-text editor.** `rich_text_area` writes a real `<textarea>`
//!   with `data-rich-text="true"`; a client-side editor attaches to that
//!   attribute. No editor ships, and the value posts as plain text, which is
//!   the only shape that still submits without JavaScript.
//! - **Remote submission is a marker, not a client.** The fifth argument of
//!   `form_with`/`form_with_resource` is an options object the controller
//!   prepares (`@form_options`), as `select` takes its choices; `remote`
//!   writes `data-remote="true"` for a client library such as Rails UJS or
//!   Turbo. iron ships no such script, so the browser submits the form in
//!   the ordinary way until one is added. An unknown option is an error
//!   rather than an ignored typo.
//! - **A file field makes the form multipart.** The builder writes the
//!   block's fields before the opening tag, so it can see a `type="file"`
//!   input — its own or one written by hand — and adds
//!   `enctype="multipart/form-data"` to a POST form. Escaped field values
//!   cannot produce that text, so only real markup triggers it.
//! - **The class is a fourth optional argument**, because the blog's form
//!   styles itself with `class="stack"`. Rails passes HTML options in a
//!   hash; a template cannot write one here, so the string is positional:
//!   `form_with(model, url, method, "stack")`, or `""` for the method
//!   when only the class is given.
//!
//! A field value is HTML-escaped where it is printed and inside an
//! attribute, as the blockless helpers do. The checkbox sends one visible
//! `"1"` and no hidden `"0"`, the divergence `helpers::check_box` records:
//! a repeated key becomes a list here, so the companion would turn a
//! checked box into `false`.
//!
//! # Examples
//!
//! ```
//! # use iron::view::form::call_block;
//! # use serde_json::json;
//! let markup = call_block(
//!     "form_with",
//!     &[json!(null), json!("/posts")],
//!     Some("token"),
//!     &mut |_form, out| {
//!         out.push_str("<input name=\"post[title]\">");
//!         Ok(())
//!     },
//! )
//! .unwrap()
//! .unwrap();
//! assert!(markup.starts_with("<form method=\"post\" action=\"/posts\""));
//! assert!(markup.contains("<input name=\"post[title]\">"));
//! assert!(markup.ends_with("</form>"));
//! ```

use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};
use crate::http::escape_html;

use super::engine::{display, truthy};
use super::helpers::render_options;

/// The key the builder uses to recognise itself in an assigns value.
///
/// A block parameter is a `serde_json::Value`, so the builder is a value
/// with this private marker; [`call_method`] will not treat another object
/// as a form builder.
const FORM_MARKER: &str = "__iron_form__";

/// Rails' `form_with(model, url[, method[, class[, options]]]) do |form|`,
/// as the engine's block-helper seam.
///
/// The helper writes the opening `<form>` and its hidden fields, calls
/// `render` once with the builder value, and appends the block's output
/// before `</form>`. A helper that does not take a block returns `None`;
/// the engine reports that as an unknown block helper.
///
/// `render` receives the builder as a JSON value and writes the fields into
/// its `String`. The engine binds that value to the block parameter, so the
/// block's `<%- form.text_field(...) %>` calls reach [`call_method`].
///
/// # Examples
///
/// ```
/// # use iron::view::form::call_block;
/// # use serde_json::json;
/// let markup = call_block(
///     "form_with",
///     &[json!(null), json!("/posts")],
///     Some("token"),
///     &mut |_form, out| {
///         out.push_str("<p>fields</p>");
///         Ok(())
///     },
/// )
/// .unwrap()
/// .unwrap();
/// assert!(markup.starts_with("<form method=\"post\" action=\"/posts\""));
/// assert!(markup.contains("<p>fields</p>"));
/// // A helper that does not take a block is not one of ours.
/// assert!(call_block("upcase", &[json!("x")], None, &mut |_, _| Ok(()))
///     .unwrap()
///     .is_none());
/// ```
pub fn call_block(
    name: &str,
    arguments: &[Json],
    csrf_token: Option<&str>,
    render: &mut dyn FnMut(&Json, &mut String) -> Result<()>,
) -> Result<Option<String>> {
    match name {
        "form_with" => form_with(arguments, csrf_token, render).map(Some),
        "form_with_resource" => form_with_resource(arguments, csrf_token, render).map(Some),
        "fields_for" => fields_for(arguments, render).map(Some),
        _ => Ok(None),
    }
}

/// The options `form_with` reads from its last argument.
///
/// A template cannot write a hash literal, so the controller prepares this
/// object and the template passes it (`@form_options`), exactly as a
/// `select` receives its choices. Only `remote` is understood; another key
/// is an error instead of a silently ignored typo.
#[derive(Debug, Clone, Copy, Default)]
struct FormOptions {
    remote: bool,
}

fn parse_options(value: Option<&Json>) -> Result<FormOptions> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(FormOptions::default());
    };
    let Json::Object(options) = value else {
        return Err(Error::template(
            "`form_with` options must be an object, as in `@form_options`",
        ));
    };
    let mut parsed = FormOptions::default();
    for (key, value) in options {
        match key.as_str() {
            "remote" => parsed.remote = truthy(value),
            other => {
                return Err(Error::template(format!(
                    "`form_with` does not know the option `{other}`; it takes `remote`"
                )))
            }
        }
    }
    Ok(parsed)
}

fn form_with(
    arguments: &[Json],
    csrf_token: Option<&str>,
    render: &mut dyn FnMut(&Json, &mut String) -> Result<()>,
) -> Result<String> {
    let model = arguments.first().cloned().unwrap_or(Json::Null);
    let action = arguments.get(1).map(display).unwrap_or_default();
    if action.trim().is_empty() {
        return Err(Error::template(
            "`form_with` needs a URL, as in `form_with(@post, \"/posts\")`; \
             `form_with_resource(\"posts\", @post)` infers one",
        ));
    }

    let model_name = model_name(&action)?;
    finish_form(model, action, model_name, arguments, csrf_token, render)
}

/// Rails' `form_with(model:)` URL inference, with the class named instead.
///
/// Rails asks the model object for its class and its `to_model`; a Rust
/// struct has neither at runtime, so the caller passes the collection
/// segment the class would pluralise to (`"posts"`, as `urls.posts` gives
/// it). The rest is inferred: a new record posts to the collection, a
/// persisted one patches its member URL, and the field names use the
/// singular (`post[title]`).
fn form_with_resource(
    arguments: &[Json],
    csrf_token: Option<&str>,
    render: &mut dyn FnMut(&Json, &mut String) -> Result<()>,
) -> Result<String> {
    let resource = arguments.first().map(display).unwrap_or_default();
    let resource = resource.trim().trim_matches('/');
    if resource.is_empty() {
        return Err(Error::template(
            "`form_with_resource` needs a resource, as in \
             `form_with_resource(\"posts\", @post)`",
        ));
    }
    if resource.contains(['[', ']', '?', '#', '/']) || resource.chars().any(char::is_whitespace) {
        return Err(Error::template(format!(
            "`form_with_resource` takes one collection segment, not `{resource}`"
        )));
    }

    let model = arguments.get(1).cloned().unwrap_or(Json::Null);
    let action = if persisted(&model) {
        format!("/{resource}/{}", display(&model_value(&model, "id")))
    } else {
        format!("/{resource}")
    };
    let model_name = crate::inflect::singularize_last(resource);
    finish_form(model, action, model_name, arguments, csrf_token, render)
}

/// The half both form helpers share: the method (explicit, or inferred from
/// the model's id), the class and options, and the tag itself.
fn finish_form(
    model: Json,
    action: String,
    model_name: String,
    arguments: &[Json],
    csrf_token: Option<&str>,
    render: &mut dyn FnMut(&Json, &mut String) -> Result<()>,
) -> Result<String> {
    let method = match arguments.get(2).map(display) {
        Some(method) if !method.trim().is_empty() => method,
        _ => default_method(&model),
    };
    let class = arguments.get(3).map(display).unwrap_or_default();
    let options = parse_options(arguments.get(4))?;
    render_form(
        FormTag {
            model_name: &model_name,
            action: &action,
            method: &method,
            class: &class,
            object: model,
            options,
        },
        csrf_token,
        render,
    )
}

/// A nested builder: Rails' `form.fields_for`, with the parent first.
///
/// Arguments are the parent builder, the association key
/// (`"comments_attributes"`), an optional index and an optional child
/// object. The index is the third argument when it is a string or a number;
/// an object there is the child itself, so
/// `fields_for(form, "comments_attributes", @comment)` works without one.
///
/// The block receives a builder whose fields are named
/// `post[comments_attributes][0][body]` (id
/// `post_comments_attributes_0_body`), which is the shape
/// `Params` and `accepts_nested_attributes_for` read. A builder nests again
/// by naming its own parent builder.
fn fields_for(
    arguments: &[Json],
    render: &mut dyn FnMut(&Json, &mut String) -> Result<()>,
) -> Result<String> {
    let parent = arguments.first().and_then(builder_of).ok_or_else(|| {
        Error::template(
            "`fields_for` needs a form builder first, as in \
             `fields_for(form, \"comments_attributes\", 0)`",
        )
    })?;
    let association = arguments.get(1).map(display).unwrap_or_default();
    let association = association.trim();
    if association.is_empty()
        || association.contains(['[', ']'])
        || association.chars().any(char::is_whitespace)
    {
        return Err(Error::template(
            "`fields_for` needs a plain association name, as in `\"comments_attributes\"`",
        ));
    }

    let (index, object) = match arguments.get(2) {
        Some(Json::Object(_)) => (String::new(), arguments[2].clone()),
        Some(value) => (
            display(value),
            arguments.get(3).cloned().unwrap_or(Json::Null),
        ),
        None => (String::new(), Json::Null),
    };
    let index = index.trim();
    let suffix = if index.is_empty() {
        String::new()
    } else if index.contains(['[', ']']) || index.chars().any(char::is_whitespace) {
        return Err(Error::template(format!(
            "`fields_for` index `{index}` must be a plain key"
        )));
    } else {
        format!("[{index}]")
    };
    let id_suffix = suffix.replace('[', "_").replace(']', "");

    let mut metadata = JsonMap::new();
    metadata.insert(
        "prefix".to_string(),
        Json::String(format!("{}[{association}]{suffix}", parent.prefix)),
    );
    metadata.insert(
        "id_prefix".to_string(),
        Json::String(format!("{}_{association}{id_suffix}", parent.id_prefix)),
    );
    metadata.insert("object".to_string(), object);
    let mut builder = JsonMap::new();
    builder.insert(FORM_MARKER.to_string(), Json::Object(metadata));
    let builder = Json::Object(builder);

    let mut fields = String::new();
    render(&builder, &mut fields)?;
    Ok(fields)
}

/// The attributes of one form, gathered so the renderer takes a struct
/// rather than growing a parameter list no reviewer can count.
struct FormTag<'a> {
    model_name: &'a str,
    action: &'a str,
    method: &'a str,
    class: &'a str,
    object: Json,
    options: FormOptions,
}

/// Write the opening tag, render the block, and close the form.
fn render_form(
    tag: FormTag<'_>,
    csrf_token: Option<&str>,
    render: &mut dyn FnMut(&Json, &mut String) -> Result<()>,
) -> Result<String> {
    let method = validate_method(tag.method)?;
    let form_method = if method == "get" { "get" } else { "post" };
    let class = if tag.class.is_empty() {
        String::new()
    } else {
        format!(" class=\"{}\"", escaped(tag.class))
    };

    let mut metadata = JsonMap::new();
    metadata.insert(
        "prefix".to_string(),
        Json::String(tag.model_name.to_string()),
    );
    metadata.insert(
        "id_prefix".to_string(),
        Json::String(tag.model_name.to_string()),
    );
    metadata.insert("object".to_string(), tag.object);
    let mut builder = JsonMap::new();
    builder.insert(FORM_MARKER.to_string(), Json::Object(metadata));
    let builder = Json::Object(builder);

    let mut fields = String::new();
    render(&builder, &mut fields)?;

    // The block has already rendered, so a file input is visible here. A
    // value that a user typed cannot imitate this text: it is escaped.
    let multipart = form_method == "post"
        && (fields.contains("type=\"file\"") || fields.contains("type='file'"));
    let mut attributes = String::new();
    if multipart {
        attributes.push_str(" enctype=\"multipart/form-data\"");
    }
    if tag.options.remote {
        attributes.push_str(" data-remote=\"true\"");
    }

    let mut opening = format!(
        "<form method=\"{form_method}\" action=\"{}\"{class}{attributes}>",
        escaped(tag.action)
    );
    if form_method == "post" {
        if let Some(token) = csrf_token.filter(|token| !token.is_empty()) {
            opening.push_str(&format!(
                "<input type=\"hidden\" name=\"authenticity_token\" value=\"{}\">",
                escaped(token)
            ));
        }
        if method != "post" {
            opening.push_str(&format!(
                "<input type=\"hidden\" name=\"_method\" value=\"{}\">",
                escaped(&method)
            ));
        }
    }

    Ok(format!("{opening}{fields}</form>"))
}

/// What a builder is: the bracket prefix its fields share, the id prefix,
/// and the object its values come from.
struct Builder {
    prefix: String,
    id_prefix: String,
    object: Json,
}

/// Read the builder out of a receiver, when it is one.
fn builder_of(receiver: &Json) -> Option<Builder> {
    let Json::Object(outer) = receiver else {
        return None;
    };
    let Json::Object(metadata) = outer.get(FORM_MARKER)? else {
        return None;
    };
    Some(Builder {
        prefix: metadata.get("prefix")?.as_str()?.to_string(),
        id_prefix: metadata.get("id_prefix")?.as_str()?.to_string(),
        object: metadata.get("object").cloned().unwrap_or(Json::Null),
    })
}

/// Resolve `form.text_field(...)` when `form` is a builder value.
///
/// Returns `Ok(None)` when the receiver is not a builder (it may be an
/// ordinary value with methods of its own), and an error when it is a
/// builder and the field arguments cannot make a field. An unknown method
/// is also `None`, so the engine reports the expression it could not call.
///
/// # Examples
///
/// ```
/// # use iron::view::form::{call_block, call_method};
/// # use serde_json::json;
/// let mut builder = json!(null);
/// call_block(
///     "form_with",
///     &[json!(null), json!("/posts")],
///     None,
///     &mut |form, _out| {
///         builder = form.clone();
///         Ok(())
///     },
/// )
/// .unwrap();
/// let field = call_method(&builder, "text_field", &[json!("title"), json!("Hello")])
///     .unwrap()
///     .unwrap();
/// assert!(field.contains("name=\"post[title]\""));
/// assert!(field.contains("value=\"Hello\""));
/// // An ordinary value is not a builder.
/// assert!(call_method(&json!({}), "text_field", &[json!("title")])
///     .unwrap()
///     .is_none());
/// ```
pub fn call_method(receiver: &Json, method: &str, arguments: &[Json]) -> Result<Option<String>> {
    let Some(builder) = builder_of(receiver) else {
        return Ok(None);
    };
    if method == "submit" {
        return submit(arguments).map(Some);
    }

    let field = arguments.first().map(display).unwrap_or_default();
    if field.trim().is_empty() {
        return Err(Error::template(format!(
            "`form.{method}` needs a field name"
        )));
    }
    let name = format!("{}[{field}]", builder.prefix);
    let id = format!("{}_{field}", builder.id_prefix);
    let value = arguments
        .get(1)
        .cloned()
        .unwrap_or_else(|| model_value(&builder.object, &field));

    let html = match method {
        "label" => {
            let text = arguments
                .get(1)
                .map(display)
                .unwrap_or_else(|| humanize(&field));
            format!("<label for=\"{}\">{}</label>", escaped(&id), escaped(&text))
        }
        "text_field" => {
            // `(field, options)` asks for the model value and no placeholder;
            // `(field, value, placeholder, options)` keeps the old shape.
            let (value, placeholder, options) = if arguments.get(1).is_some_and(is_options) {
                (
                    model_value(&builder.object, &field),
                    String::new(),
                    arguments.get(1),
                )
            } else {
                (
                    value,
                    arguments.get(2).map(display).unwrap_or_default(),
                    arguments.get(3).filter(|value| is_options(value)),
                )
            };
            let placeholder = if placeholder.is_empty() {
                String::new()
            } else {
                format!(" placeholder=\"{}\"", escaped(&placeholder))
            };
            format!(
                "<input type=\"text\" name=\"{}\" id=\"{}\" value=\"{}\"{placeholder}{}>",
                escaped(&name),
                escaped(&id),
                escaped(&display(&value)),
                html_attributes(options)
            )
        }
        "text_area" | "rich_text_area" => {
            let (value, placeholder, rows, options) =
                textarea_arguments(arguments, &builder.object, &field);
            let marker = if method == "rich_text_area" {
                " data-rich-text=\"true\""
            } else {
                ""
            };
            render_textarea(&name, &id, &value, &placeholder, &rows, marker, options)
        }
        "hidden_field" => format!(
            "<input type=\"hidden\" name=\"{}\" id=\"{}\" value=\"{}\">",
            escaped(&name),
            escaped(&id),
            escaped(&display(&value))
        ),
        "check_box" => {
            let (checked, options) = if arguments.get(1).is_some_and(is_options) {
                (
                    truthy(&model_value(&builder.object, &field)),
                    arguments.get(1),
                )
            } else {
                (
                    truthy(&value),
                    arguments.get(2).filter(|value| is_options(value)),
                )
            };
            format!(
                "<input type=\"checkbox\" name=\"{}\" id=\"{}\" value=\"1\"{}{}>",
                escaped(&name),
                escaped(&id),
                if checked { " checked" } else { "" },
                html_attributes(options)
            )
        }
        "select" => {
            let choices = arguments.get(1).and_then(Json::as_array).ok_or_else(|| {
                Error::template("`form.select` needs an array of options, as in `@status_options`")
            })?;
            // A third argument selects explicitly, so `""` can mean "none";
            // without it the model's value is selected, as Rails does.
            let selected = if arguments.len() >= 3 && !is_options(&arguments[2]) {
                display(&arguments[2])
            } else {
                display(&model_value(&builder.object, &field))
            };
            let options = arguments
                .get(3)
                .or_else(|| arguments.get(2).filter(|value| is_options(value)));
            format!(
                "<select name=\"{}\" id=\"{}\"{}>{}</select>",
                escaped(&name),
                escaped(&id),
                html_attributes(options),
                render_options(choices, &selected)
            )
        }
        "file_field" => {
            let (accept, options) = if arguments.get(1).is_some_and(is_options) {
                (String::new(), arguments.get(1))
            } else {
                (
                    arguments.get(1).map(display).unwrap_or_default(),
                    arguments.get(2).filter(|value| is_options(value)),
                )
            };
            let accept = if accept.is_empty() {
                String::new()
            } else {
                format!(" accept=\"{}\"", escaped(&accept))
            };
            format!(
                "<input type=\"file\" name=\"{}\" id=\"{}\"{accept}{}>",
                escaped(&name),
                escaped(&id),
                html_attributes(options)
            )
        }
        "number_field" => {
            let step = arguments
                .get(1)
                .filter(|value| !is_options(value))
                .map(display)
                .filter(|step| !step.trim().is_empty())
                .unwrap_or_else(|| "1".to_string());
            // The second argument is the step; an explicit value is the
            // third, the options the fourth, and the model's value is the norm.
            let value = arguments
                .get(2)
                .filter(|value| !is_options(value))
                .cloned()
                .unwrap_or_else(|| model_value(&builder.object, &field));
            let options = arguments
                .get(3)
                .or_else(|| arguments.get(2).filter(|value| is_options(value)))
                .or_else(|| arguments.get(1).filter(|value| is_options(value)));
            format!(
                "<input type=\"number\" name=\"{}\" id=\"{}\" value=\"{}\" step=\"{}\"{}>",
                escaped(&name),
                escaped(&id),
                escaped(&display(&value)),
                escaped(&step),
                html_attributes(options)
            )
        }
        "email_field" => {
            let value = model_value(&builder.object, &field);
            format!(
                "<input type=\"email\" name=\"{}\" id=\"{}\" value=\"{}\">",
                escaped(&name),
                escaped(&id),
                escaped(&display(&value))
            )
        }
        "password_field" => format!(
            "<input type=\"password\" name=\"{}\" id=\"{}\">",
            escaped(&name),
            escaped(&id)
        ),
        "date_field" => {
            let date = date_value(&field, &model_value(&builder.object, &field))?;
            let value = if date.is_empty() {
                String::new()
            } else {
                format!(" value=\"{}\"", escaped(&date))
            };
            let options = arguments.get(1).filter(|value| is_options(value));
            format!(
                "<input type=\"date\" name=\"{}\" id=\"{}\"{value}{}>",
                escaped(&name),
                escaped(&id),
                html_attributes(options)
            )
        }
        "radio_button" => {
            let radio = arguments.get(1).map(display).unwrap_or_default();
            if radio.trim().is_empty() {
                return Err(Error::template(
                    "`form.radio_button` needs a value, as in `radio_button(\"status\", \"draft\")`",
                ));
            }
            let current = display(&model_value(&builder.object, &field));
            let checked = if current == radio { " checked" } else { "" };
            let radio_id = format!(
                "{}_{}_{}",
                builder.id_prefix,
                field,
                crate::inflect::slugify(&radio)
            );
            let options = arguments.get(2).filter(|value| is_options(value));
            format!(
                "<input type=\"radio\" name=\"{}\" id=\"{}\" value=\"{}\"{}{}>",
                escaped(&name),
                escaped(&radio_id),
                escaped(&radio),
                checked,
                html_attributes(options)
            )
        }
        _ => return Ok(None),
    };
    Ok(Some(html))
}

/// The value, placeholder, rows and HTML options of a textarea call.
///
/// Three shapes reach here: `(field, options)`, the shorter
/// `(field, placeholder, rows)` where a numeric third argument is the row
/// count, and `(field, value, placeholder[, rows[, options]])`.
fn textarea_arguments<'a>(
    arguments: &'a [Json],
    object: &Json,
    field: &str,
) -> (Json, String, String, Option<&'a Json>) {
    if arguments.get(1).is_some_and(is_options) {
        return (
            model_value(object, field),
            String::new(),
            "10".to_string(),
            arguments.get(1),
        );
    }
    if arguments.len() == 3
        && arguments
            .get(2)
            .map(display)
            .is_some_and(|rows| rows.trim().parse::<u32>().is_ok())
    {
        (
            model_value(object, field),
            arguments.get(1).map(display).unwrap_or_default(),
            arguments.get(2).map(display).unwrap_or_default(),
            None,
        )
    } else {
        (
            arguments
                .get(1)
                .cloned()
                .unwrap_or_else(|| model_value(object, field)),
            arguments.get(2).map(display).unwrap_or_default(),
            arguments
                .get(3)
                .map(display)
                .filter(|rows| !rows.trim().is_empty())
                .unwrap_or_else(|| "10".to_string()),
            arguments.get(4).filter(|value| is_options(value)),
        )
    }
}

fn render_textarea(
    name: &str,
    id: &str,
    value: &Json,
    placeholder: &str,
    rows: &str,
    marker: &str,
    options: Option<&Json>,
) -> String {
    let placeholder = if placeholder.is_empty() {
        String::new()
    } else {
        format!(" placeholder=\"{}\"", escaped(placeholder))
    };
    format!(
        "<textarea name=\"{}\" id=\"{}\" rows=\"{}\"{marker}{placeholder}{}>{}</textarea>",
        escaped(name),
        escaped(id),
        escaped(rows),
        html_attributes(options),
        escaped(&display(value)),
    )
}

/// Whether an argument is the HTML-attribute object rather than a value.
fn is_options(value: &Json) -> bool {
    value.is_object()
}

/// Render the allow-listed HTML attributes from a field's options object.
///
/// The leading space is included, so a caller can append the result to a tag.
/// `true` writes a bare attribute (`required`), `false` and null are skipped,
/// and every other value is escaped. Unknown keys are ignored: the object has
/// one meaning (attributes), not a second options language.
fn html_attributes(options: Option<&Json>) -> String {
    const ALLOWED: &[&str] = &[
        "aria-describedby",
        "aria-invalid",
        "aria-label",
        "aria-required",
        "autocomplete",
        "height",
        "max",
        "maxlength",
        "min",
        "required",
        "step",
        "width",
    ];
    let Some(Json::Object(options)) = options else {
        return String::new();
    };
    let mut names: Vec<&String> = options
        .keys()
        .filter(|name| ALLOWED.contains(&name.as_str()))
        .collect();
    names.sort();
    let mut html = String::new();
    for name in names {
        let value = &options[name];
        if value.is_null() || value == &Json::Bool(false) {
            continue;
        }
        if value == &Json::Bool(true) {
            html.push_str(&format!(" {name}"));
        } else {
            html.push_str(&format!(" {name}=\"{}\"", escaped(&display(value))));
        }
    }
    html
}

/// `<%- form.submit("Save post", "button") %>` — the form's submit button.
///
/// The optional second argument is a class, as the blockless helper's is,
/// so the template can reuse the stylesheet's button style.
fn submit(arguments: &[Json]) -> Result<String> {
    let label = arguments.first().map(display).unwrap_or_default();
    if label.trim().is_empty() {
        return Err(Error::template("`form.submit` needs a label"));
    }
    let class = arguments.get(1).map(display).unwrap_or_default();
    let class = if class.is_empty() {
        String::new()
    } else {
        format!(" class=\"{}\"", escaped(&class))
    };
    Ok(format!(
        "<button type=\"submit\"{class}>{}</button>",
        escaped(&label)
    ))
}

/// The value a field starts with: the model attribute, or nothing.
fn model_value(object: &Json, field: &str) -> Json {
    match object {
        Json::Object(object) => object.get(field).cloned().unwrap_or(Json::Null),
        _ => Json::Null,
    }
}

/// Whether the model is persisted, which picks `patch` over `post`.
///
/// A null id, a false id, an empty string and zero all name a record with
/// no row yet; the adapters assign positive ids.
fn persisted(model: &Json) -> bool {
    match model {
        Json::Object(object) => match object.get("id") {
            Some(Json::Number(number)) => number.as_i64().is_some_and(|id| id > 0),
            Some(Json::String(text)) => !text.trim().is_empty(),
            Some(value) => truthy(value),
            None => false,
        },
        _ => false,
    }
}

fn default_method(model: &Json) -> String {
    if persisted(model) {
        "patch".to_string()
    } else {
        "post".to_string()
    }
}

/// Validate an explicit HTTP method; a typo must not tunnel into `update`.
fn validate_method(method: &str) -> Result<String> {
    let method = method.to_ascii_lowercase();
    if matches!(method.as_str(), "get" | "post" | "put" | "patch" | "delete") {
        Ok(method)
    } else {
        Err(Error::template(format!(
            "`form_with` does not know the method `{method}`"
        )))
    }
}

/// Infer the model name from the action, the way Rails uses the model's
/// class.
///
/// `/posts/7` and `/posts/7/edit` both name `post`: a numeric segment and
/// the `new`/`edit` actions are skipped, and the resource is
/// singularised. A URL with no resource segment cannot name a field, so it
/// is an error rather than a field called `[title]`.
fn model_name(action: &str) -> Result<String> {
    let path = action
        .split(['?', '#'])
        .next()
        .unwrap_or(action)
        .trim_end_matches('/');
    let resource = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .rev()
        .find(|segment| {
            !segment.chars().all(|ch| ch.is_ascii_digit())
                && *segment != "edit"
                && *segment != "new"
        });
    match resource {
        Some(resource) => Ok(crate::inflect::singularize_last(resource)),
        None => Err(Error::template(format!(
            "`form_with` cannot infer a model name from `{action}`; \
             put the resource in the URL, as in `/posts`"
        ))),
    }
}

/// `title` → `Title`, the label text Rails humanises a missing label to.
fn humanize(field: &str) -> String {
    crate::inflect::humanize(field)
}

/// HTML-escape one value. Every attribute and text node this builder
/// writes goes through this: the helper returns markup, so this is the only
/// thing between a user's value and the page.
fn escaped(value: &str) -> String {
    escape_html(value)
}

/// The `YYYY-MM-DD` part of an RFC 3339 timestamp.
///
/// Iron stores timestamps as RFC 3339 strings, so a date input takes the
/// first ten characters. A value that is not a date is an error rather than
/// a field that silently drops it. A null or empty value is an empty field.
fn date_value(field: &str, value: &Json) -> Result<String> {
    if value.is_null() {
        return Ok(String::new());
    }
    let raw = display(value);
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(String::new());
    }
    let date = raw.get(..10).unwrap_or("");
    let bytes = date.as_bytes();
    let shape = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit());
    if !shape {
        return Err(Error::template(format!(
            "`form.date_field` for `{field}` needs a date as `YYYY-MM-DD`, not `{raw}`"
        )));
    }
    let year: u32 = date[..4].parse().unwrap_or(0);
    let month: u32 = date[5..7].parse().unwrap_or(0);
    let day: u32 = date[8..10].parse().unwrap_or(0);
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let last_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    if day < 1 || day > last_day {
        return Err(Error::template(format!(
            "`form.date_field` for `{field}` needs a real calendar date, not `{raw}`"
        )));
    }
    Ok(date.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn build(model: Json, action: &str, method: Option<&str>, fields: &str) -> String {
        let mut arguments = vec![model, json!(action)];
        if let Some(method) = method {
            arguments.push(json!(method));
        }
        call_block(
            "form_with",
            &arguments,
            Some("token-123"),
            &mut |builder, out| {
                out.push_str(fields);
                let _ = builder;
                Ok(())
            },
        )
        .unwrap()
        .unwrap()
    }

    fn form_builder(model: Json, action: &str) -> Json {
        let mut captured = Json::Null;
        call_block(
            "form_with",
            &[model, json!(action)],
            Some("t"),
            &mut |value, _| {
                captured = value.clone();
                Ok(())
            },
        )
        .unwrap()
        .unwrap();
        captured
    }

    fn nested_form(model: Json) -> Json {
        let mut captured = Json::Null;
        call_block(
            "form_with_resource",
            &[json!("posts"), model],
            Some("t"),
            &mut |value, _| {
                captured = value.clone();
                Ok(())
            },
        )
        .unwrap()
        .unwrap();
        captured
    }

    #[test]
    fn a_new_model_posts_with_the_token_and_no_override() {
        let html = build(json!({"id": null, "title": "Hi"}), "/posts", None, "");
        assert!(html.starts_with("<form method=\"post\" action=\"/posts\">"));
        assert!(html.contains("name=\"authenticity_token\" value=\"token-123\""));
        assert!(!html.contains("_method"));
        assert!(html.ends_with("</form>"));
    }

    #[test]
    fn a_persisted_model_patches_through_the_method_override() {
        let html = build(json!({"id": 7, "title": "Hi"}), "/posts/7", None, "");
        assert!(html.starts_with("<form method=\"post\" action=\"/posts/7\">"));
        assert!(html.contains("name=\"_method\" value=\"patch\""));
    }

    #[test]
    fn an_explicit_method_is_honoured_and_get_carries_no_token() {
        let delete = build(json!({"id": 7}), "/posts/7", Some("delete"), "");
        assert!(delete.contains("name=\"_method\" value=\"delete\""));
        assert!(delete.contains("authenticity_token"));

        let get = build(json!({"id": 7}), "/search", Some("get"), "");
        assert!(get.starts_with("<form method=\"get\" action=\"/search\">"));
        assert!(!get.contains("authenticity_token"));
        assert!(!get.contains("_method"));
    }

    #[test]
    fn fields_use_the_model_name_inferred_from_the_url() {
        let form = form_builder(json!({"id": 7, "title": "Rust"}), "/posts/7");
        let title = call_method(&form, "text_field", &[json!("title")])
            .unwrap()
            .unwrap();
        assert_eq!(
            title,
            "<input type=\"text\" name=\"post[title]\" id=\"post_title\" value=\"Rust\">"
        );

        let nested = form_builder(json!({}), "/posts/1/comments");
        let body = call_method(&nested, "text_field", &[json!("body")])
            .unwrap()
            .unwrap();
        assert!(body.contains("name=\"comment[body]\""));
        assert!(body.contains("id=\"comment_body\""));
    }

    #[test]
    fn a_given_value_overrides_the_model_and_the_placeholder_is_third() {
        let form = form_builder(json!({"title": "Rust"}), "/posts");
        let html = call_method(
            &form,
            "text_field",
            &[json!("title"), json!("Edited"), json!("A headline")],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            html,
            "<input type=\"text\" name=\"post[title]\" id=\"post_title\" value=\"Edited\" \
             placeholder=\"A headline\">"
        );
    }

    #[test]
    fn text_area_uses_the_model_value_placeholder_and_rows() {
        let form = form_builder(json!({"body": "Hello"}), "/posts");
        let html = call_method(
            &form,
            "text_area",
            &[json!("body"), json!("Hello"), json!("Write"), json!(4)],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            html,
            "<textarea name=\"post[body]\" id=\"post_body\" rows=\"4\" \
             placeholder=\"Write\">Hello</textarea>"
        );
    }

    #[test]
    fn text_area_takes_a_placeholder_and_rows_without_a_value() {
        let form = form_builder(json!({"body": "Hello"}), "/posts");
        let html = call_method(
            &form,
            "text_area",
            &[json!("body"), json!("Write the post"), json!(6)],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            html,
            "<textarea name=\"post[body]\" id=\"post_body\" rows=\"6\" \
             placeholder=\"Write the post\">Hello</textarea>"
        );
    }

    #[test]
    fn html_options_add_constraints_and_accessible_attributes() {
        let form = form_builder(
            json!({"title": "Rust", "body": "Hello", "when": "2026-12-12"}),
            "/posts",
        );
        let field = call_method(
            &form,
            "text_field",
            &[
                json!("title"),
                json!("Edited"),
                json!(""),
                json!({
                    "required": true,
                    "maxlength": 140,
                    "aria-describedby": "post_title_error",
                    "aria-invalid": "true",
                    "width": 20,
                    "bogus": "ignored"
                }),
            ],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            field,
            "<input type=\"text\" name=\"post[title]\" id=\"post_title\" value=\"Edited\" \
             aria-describedby=\"post_title_error\" aria-invalid=\"true\" maxlength=\"140\" \
             required width=\"20\">"
        );

        // The short shape takes options and the model's value.
        let model_value_field = call_method(
            &form,
            "text_field",
            &[json!("title"), json!({"required": true})],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            model_value_field,
            "<input type=\"text\" name=\"post[title]\" id=\"post_title\" value=\"Rust\" required>"
        );

        let area = call_method(
            &form,
            "text_area",
            &[
                json!("body"),
                json!("Hello"),
                json!("Write"),
                json!(4),
                json!({"required": true, "maxlength": 2000}),
            ],
        )
        .unwrap()
        .unwrap();
        assert!(area.contains("maxlength=\"2000\" required>Hello</textarea>"));

        let date = call_method(
            &form,
            "date_field",
            &[
                json!("when"),
                json!({"min": "2026-01-01", "max": "2026-12-31"}),
            ],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            date,
            "<input type=\"date\" name=\"post[when]\" id=\"post_when\" value=\"2026-12-12\" \
             max=\"2026-12-31\" min=\"2026-01-01\">"
        );

        let select = call_method(
            &form,
            "select",
            &[
                json!("status"),
                json!([["draft", "Draft"], ["published", "Published"]]),
                json!("draft"),
                json!({"required": true, "aria-invalid": "true"}),
            ],
        )
        .unwrap()
        .unwrap();
        assert!(select.contains("aria-invalid=\"true\" required>"));

        let checkbox = call_method(
            &form,
            "check_box",
            &[
                json!("published"),
                json!(true),
                json!({"aria-describedby": "hint"}),
            ],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            checkbox,
            "<input type=\"checkbox\" name=\"post[published]\" id=\"post_published\" \
             value=\"1\" checked aria-describedby=\"hint\">"
        );

        let radio = call_method(
            &form,
            "radio_button",
            &[json!("status"), json!("draft"), json!({"required": true})],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            radio,
            "<input type=\"radio\" name=\"post[status]\" id=\"post_status_draft\" \
             value=\"draft\" required>"
        );

        let file = call_method(
            &form,
            "file_field",
            &[
                json!("cover"),
                json!("image/png"),
                json!({"required": true}),
            ],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            file,
            "<input type=\"file\" name=\"post[cover]\" id=\"post_cover\" \
             accept=\"image/png\" required>"
        );

        let number = call_method(
            &form,
            "number_field",
            &[
                json!("views"),
                json!(1),
                json!(2),
                json!({ "min": 0, "max": 10 }),
            ],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            number,
            "<input type=\"number\" name=\"post[views]\" id=\"post_views\" value=\"2\" \
             step=\"1\" max=\"10\" min=\"0\">"
        );

        // A false/null option is absent, and a string is escaped.
        let escaped = call_method(
            &form,
            "text_field",
            &[
                json!("title"),
                json!("x"),
                json!(""),
                json!({"required": false, "min": null, "autocomplete": "\"quoted\""}),
            ],
        )
        .unwrap()
        .unwrap();
        assert!(!escaped.contains("required"));
        assert!(!escaped.contains("min="));
        assert!(escaped.contains("autocomplete=\"&quot;quoted&quot;\""));
    }

    #[test]
    fn labels_default_to_a_humanised_field() {
        let form = form_builder(json!({}), "/posts");
        assert_eq!(
            call_method(&form, "label", &[json!("title")])
                .unwrap()
                .unwrap(),
            "<label for=\"post_title\">Title</label>"
        );
        assert_eq!(
            call_method(&form, "label", &[json!("title"), json!("<Title>")])
                .unwrap()
                .unwrap(),
            "<label for=\"post_title\">&lt;Title&gt;</label>"
        );
    }

    #[test]
    fn check_box_uses_the_model_and_sends_one_value() {
        let form = form_builder(json!({"published": true}), "/posts");
        assert_eq!(
            call_method(&form, "check_box", &[json!("published")])
                .unwrap()
                .unwrap(),
            "<input type=\"checkbox\" name=\"post[published]\" id=\"post_published\" \
             value=\"1\" checked>"
        );
        let unchecked = call_method(&form, "check_box", &[json!("published"), json!(false)])
            .unwrap()
            .unwrap();
        assert!(!unchecked.contains("checked"));
        assert!(!unchecked.contains("hidden"));
    }

    #[test]
    fn select_marks_the_model_value_or_an_explicit_one() {
        let form = form_builder(json!({"status": "published"}), "/posts");
        let options = json!([["draft", "Draft"], ["published", "Published"]]);
        assert_eq!(
            call_method(&form, "select", &[json!("status"), options.clone()])
                .unwrap()
                .unwrap(),
            "<select name=\"post[status]\" id=\"post_status\">\
             <option value=\"draft\">Draft</option>\
             <option value=\"published\" selected>Published</option></select>"
        );

        assert_eq!(
            call_method(
                &form,
                "select",
                &[json!("status"), options.clone(), json!("draft")],
            )
            .unwrap()
            .unwrap(),
            "<select name=\"post[status]\" id=\"post_status\">\
             <option value=\"draft\" selected>Draft</option>\
             <option value=\"published\">Published</option></select>"
        );

        // An empty explicit selection means none, rather than the model's.
        let none = call_method(&form, "select", &[json!("status"), options, json!("")])
            .unwrap()
            .unwrap();
        assert!(!none.contains("selected"));

        assert!(call_method(&form, "select", &[json!("status")]).is_err());
    }

    #[test]
    fn a_file_field_makes_the_form_multipart() {
        let html = call_block(
            "form_with",
            &[json!({"id": null}), json!("/posts")],
            Some("t"),
            &mut |value, out| {
                out.push_str(
                    &call_method(value, "file_field", &[json!("cover"), json!("image/*")])
                        .unwrap()
                        .unwrap(),
                );
                Ok(())
            },
        )
        .unwrap()
        .unwrap();
        assert!(html.starts_with(
            "<form method=\"post\" action=\"/posts\" enctype=\"multipart/form-data\">"
        ));
        assert!(html.contains(
            "<input type=\"file\" name=\"post[cover]\" id=\"post_cover\" accept=\"image/*\">"
        ));

        // A GET form is never multipart, and a form without a file input
        // does not gain the attribute.
        let plain = build(json!({"id": null}), "/posts", None, "");
        assert!(!plain.contains("enctype"));
        let get = call_block(
            "form_with",
            &[json!({}), json!("/search"), json!("get")],
            Some("t"),
            &mut |value, out| {
                out.push_str(
                    &call_method(value, "file_field", &[json!("q")])
                        .unwrap()
                        .unwrap(),
                );
                Ok(())
            },
        )
        .unwrap()
        .unwrap();
        assert!(!get.contains("enctype"));

        // An escaped value cannot pretend to be a file input.
        let hostile = build(
            json!({}),
            "/posts",
            None,
            "<input value=\"type=&quot;file&quot;\">",
        );
        assert!(!hostile.contains("enctype"));
    }

    #[test]
    fn a_rich_text_area_is_a_textarea_marked_for_an_editor() {
        let form = form_builder(json!({"body": "Hello"}), "/posts");
        let html = call_method(&form, "rich_text_area", &[json!("body")])
            .unwrap()
            .unwrap();
        assert_eq!(
            html,
            "<textarea name=\"post[body]\" id=\"post_body\" rows=\"10\" \
             data-rich-text=\"true\">Hello</textarea>"
        );

        let with_rows = call_method(
            &form,
            "rich_text_area",
            &[json!("body"), json!("Write"), json!(4)],
        )
        .unwrap()
        .unwrap();
        assert!(with_rows.contains("rows=\"4\""));
        assert!(with_rows.contains("data-rich-text=\"true\""));
        assert!(with_rows.contains("placeholder=\"Write\""));
    }

    #[test]
    fn remote_submission_marks_the_form_for_a_client() {
        let html = call_block(
            "form_with",
            &[
                json!({"id": null}),
                json!("/posts"),
                json!(""),
                json!("stack"),
                json!({"remote": true}),
            ],
            Some("t"),
            &mut |_, _| Ok(()),
        )
        .unwrap()
        .unwrap();
        assert!(html.starts_with(
            "<form method=\"post\" action=\"/posts\" class=\"stack\" data-remote=\"true\">"
        ));

        let local = call_block(
            "form_with",
            &[
                json!({"id": null}),
                json!("/posts"),
                json!(""),
                json!(""),
                json!({"remote": false}),
            ],
            Some("t"),
            &mut |_, _| Ok(()),
        )
        .unwrap()
        .unwrap();
        assert!(!local.contains("data-remote"));

        let unknown = call_block(
            "form_with",
            &[
                json!({}),
                json!("/posts"),
                json!(""),
                json!(""),
                json!({"turbo": true}),
            ],
            Some("t"),
            &mut |_, _| Ok(()),
        )
        .unwrap_err();
        assert!(unknown.message().contains("turbo"));

        let not_an_object = call_block(
            "form_with",
            &[
                json!({}),
                json!("/posts"),
                json!(""),
                json!(""),
                json!("remote"),
            ],
            Some("t"),
            &mut |_, _| Ok(()),
        )
        .unwrap_err();
        assert!(not_an_object.message().contains("object"));
    }

    #[test]
    fn resource_inference_posts_and_patches_the_right_url() {
        let new_form = call_block(
            "form_with_resource",
            &[json!("posts"), json!({"id": null, "title": "Hi"})],
            Some("t"),
            &mut |_, _| Ok(()),
        )
        .unwrap()
        .unwrap();
        assert!(new_form.starts_with("<form method=\"post\" action=\"/posts\">"));
        assert!(!new_form.contains("_method"));

        let edit = call_block(
            "form_with_resource",
            &[json!("posts"), json!({"id": 7, "title": "Hi"})],
            Some("t"),
            &mut |_, _| Ok(()),
        )
        .unwrap()
        .unwrap();
        assert!(edit.starts_with("<form method=\"post\" action=\"/posts/7\">"));
        assert!(edit.contains("name=\"_method\" value=\"patch\""));

        // The field names still use the singular.
        let form = nested_form(json!({"id": 7}));
        assert!(call_method(&form, "text_field", &[json!("title")])
            .unwrap()
            .unwrap()
            .contains("name=\"post[title]\""));

        // A member URL given as the resource is refused rather than turned
        // into `/posts/7/title`.
        let error = call_block(
            "form_with_resource",
            &[json!("posts/7"), json!({"id": 7})],
            Some("t"),
            &mut |_, _| Ok(()),
        )
        .unwrap_err();
        assert!(error.message().contains("one collection segment"));
        assert!(call_block(
            "form_with_resource",
            &[json!("")],
            Some("t"),
            &mut |_, _| { Ok(()) }
        )
        .is_err());
    }

    #[test]
    fn fields_for_names_the_nested_attributes() {
        let form = form_builder(json!({"id": 7}), "/posts");
        let mut nested = Json::Null;
        let html = fields_for(
            &[
                form,
                json!("comments_attributes"),
                json!(0),
                json!({"body": "Hi"}),
            ],
            &mut |builder, out| {
                nested = builder.clone();
                out.push_str(
                    &call_method(builder, "text_area", &[json!("body")])
                        .unwrap()
                        .unwrap(),
                );
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(
            html,
            "<textarea name=\"post[comments_attributes][0][body]\" \
             id=\"post_comments_attributes_0_body\" rows=\"10\">Hi</textarea>"
        );
        assert!(call_method(&nested, "text_field", &[json!("author")])
            .unwrap()
            .unwrap()
            .contains("name=\"post[comments_attributes][0][author]\""));

        // Without an index the association itself is the last segment.
        let plain = fields_for(
            &[form_builder(json!({}), "/posts"), json!("comment")],
            &mut |builder, out| {
                out.push_str(
                    &call_method(builder, "text_field", &[json!("body")])
                        .unwrap()
                        .unwrap(),
                );
                Ok(())
            },
        )
        .unwrap();
        assert!(plain.contains("name=\"post[comment][body]\""));
        assert!(plain.contains("id=\"post_comment_body\""));

        // A child object may stand in for the index argument.
        let without_index = fields_for(
            &[
                form_builder(json!({}), "/posts"),
                json!("comment"),
                json!({"body": "x"}),
            ],
            &mut |builder, out| {
                out.push_str(
                    &call_method(builder, "text_field", &[json!("body")])
                        .unwrap()
                        .unwrap(),
                );
                Ok(())
            },
        )
        .unwrap();
        assert!(without_index.contains("name=\"post[comment][body]\""));
        assert!(without_index.contains("value=\"x\""));
    }

    #[test]
    fn fields_for_nests_again_and_refuses_a_non_builder() {
        let form = form_builder(json!({}), "/posts");
        let outer = fields_for(
            &[form, json!("comments_attributes"), json!(0)],
            &mut |builder, out| {
                out.push_str(
                    &fields_for(
                        &[builder.clone(), json!("replies_attributes"), json!(1)],
                        &mut |reply, out| {
                            out.push_str(
                                &call_method(reply, "text_field", &[json!("body")])
                                    .unwrap()
                                    .unwrap(),
                            );
                            Ok(())
                        },
                    )
                    .unwrap(),
                );
                Ok(())
            },
        )
        .unwrap();
        assert!(
            outer.contains("name=\"post[comments_attributes][0][replies_attributes][1][body]\"")
        );
        assert!(outer.contains("id=\"post_comments_attributes_0_replies_attributes_1_body\""));

        assert!(fields_for(
            &[json!({"not": "a builder"}), json!("comments")],
            &mut |_, _| { Ok(()) }
        )
        .is_err());
        assert!(fields_for(
            &[form_builder(json!({}), "/posts"), json!("")],
            &mut |_, _| { Ok(()) }
        )
        .is_err());
    }

    #[test]
    fn hidden_fields_and_submit_render_buttons() {
        let form = form_builder(json!({"id": 7}), "/posts/7");
        assert_eq!(
            call_method(&form, "hidden_field", &[json!("id")])
                .unwrap()
                .unwrap(),
            "<input type=\"hidden\" name=\"post[id]\" id=\"post_id\" value=\"7\">"
        );
        assert_eq!(
            call_method(&form, "submit", &[json!("Save post"), json!("button")])
                .unwrap()
                .unwrap(),
            "<button type=\"submit\" class=\"button\">Save post</button>"
        );
    }

    #[test]
    fn every_value_is_escaped() {
        let form = form_builder(json!({"title": "\"><script>"}), "/posts");
        let html = call_method(&form, "text_field", &[json!("title")])
            .unwrap()
            .unwrap();
        assert!(html.contains("value=\"&quot;&gt;&lt;script&gt;\""));
        assert!(!html.contains("<script>"));

        let action = build(json!({}), "/a?b=1&c=\"2\"", None, "");
        assert!(action.contains("action=\"/a?b=1&amp;c=&quot;2&quot;\""));
    }

    #[test]
    fn an_unknown_block_helper_or_method_returns_none() {
        assert!(call_block("form_tag", &[], None, &mut |_, _| Ok(()))
            .unwrap()
            .is_none());
        let form = form_builder(json!({}), "/posts");
        assert!(call_method(&form, "time_field", &[json!("status")])
            .unwrap()
            .is_none());
        assert!(
            call_method(&json!({"title": "not a builder"}), "text_field", &[])
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_missing_url_or_a_bad_method_is_an_error() {
        let error = call_block("form_with", &[json!({})], None, &mut |_, _| Ok(())).unwrap_err();
        assert!(error.message().contains("needs a URL"));

        let error = call_block(
            "form_with",
            &[json!({}), json!("/posts"), json!("pach")],
            None,
            &mut |_, _| Ok(()),
        )
        .unwrap_err();
        assert!(error.message().contains("pach"));

        let error = call_block("form_with", &[json!({}), json!("/")], None, &mut |_, _| {
            Ok(())
        })
        .unwrap_err();
        assert!(error.message().contains("cannot infer"));
    }

    #[test]
    fn a_builder_field_needs_a_name() {
        let form = form_builder(json!({}), "/posts");
        assert!(call_method(&form, "text_field", &[]).is_err());
        assert!(call_method(&form, "submit", &[]).is_err());
    }

    #[test]
    fn the_block_output_lands_inside_the_form_once() {
        let html = build(
            json!({"id": null}),
            "/posts",
            None,
            "<input name=\"post[title]\">",
        );
        assert_eq!(html.matches("<input").count(), 2);
        assert!(html.ends_with("</form>"));
    }

    #[test]
    fn an_optional_class_is_the_fourth_argument() {
        let html = call_block(
            "form_with",
            &[
                json!({"id": null}),
                json!("/posts"),
                json!(""),
                json!("stack"),
            ],
            Some("t"),
            &mut |_, _| Ok(()),
        )
        .unwrap()
        .unwrap();
        assert!(html.starts_with("<form method=\"post\" action=\"/posts\" class=\"stack\">"));
    }

    #[test]
    fn number_email_password_and_date_widgets() {
        let form = form_builder(
            json!({
                "id": 7,
                "views": 3,
                "author_email": "a@b.c",
                "password": "secret",
                "published_on": "2026-12-10T09:00:00Z"
            }),
            "/posts/7",
        );

        assert_eq!(
            call_method(&form, "number_field", &[json!("views"), json!(2)])
                .unwrap()
                .unwrap(),
            "<input type=\"number\" name=\"post[views]\" id=\"post_views\" value=\"3\" step=\"2\">"
        );
        assert_eq!(
            call_method(&form, "email_field", &[json!("author_email")])
                .unwrap()
                .unwrap(),
            "<input type=\"email\" name=\"post[author_email]\" id=\"post_author_email\" value=\"a@b.c\">"
        );

        let password = call_method(&form, "password_field", &[json!("password")])
            .unwrap()
            .unwrap();
        assert_eq!(
            password,
            "<input type=\"password\" name=\"post[password]\" id=\"post_password\">"
        );
        assert!(!password.contains("secret"), "a password is never echoed");

        assert_eq!(
            call_method(&form, "date_field", &[json!("published_on")])
                .unwrap()
                .unwrap(),
            "<input type=\"date\" name=\"post[published_on]\" id=\"post_published_on\" value=\"2026-12-10\">"
        );
    }

    #[test]
    fn a_date_field_refuses_a_value_that_is_not_a_date() {
        let form = form_builder(json!({ "id": 7, "published_on": "10/12/2026" }), "/posts/7");
        let error = call_method(&form, "date_field", &[json!("published_on")]).unwrap_err();
        assert!(
            error.message().contains("published_on"),
            "{}",
            error.message()
        );
    }

    #[test]
    fn a_date_field_checks_the_calendar() {
        let accepted = form_builder(json!({ "id": 7, "published_on": "2024-02-29" }), "/posts/7");
        assert_eq!(
            call_method(&accepted, "date_field", &[json!("published_on")])
                .unwrap()
                .unwrap(),
            "<input type=\"date\" name=\"post[published_on]\" id=\"post_published_on\" value=\"2024-02-29\">"
        );

        for date in [
            "2026-13-01",
            "2026-02-30",
            "2025-02-29",
            "2026-00-10",
            "2026-01-32",
        ] {
            let form = form_builder(json!({ "id": 7, "published_on": date }), "/posts/7");
            let error = call_method(&form, "date_field", &[json!("published_on")]).unwrap_err();
            assert!(
                error.message().contains("published_on"),
                "{date}: {}",
                error.message()
            );
        }
    }

    #[test]
    fn a_radio_is_checked_for_the_matching_value() {
        let form = form_builder(json!({ "id": 7, "status": "draft" }), "/posts/7");

        let draft = call_method(&form, "radio_button", &[json!("status"), json!("draft")])
            .unwrap()
            .unwrap();
        assert!(draft.contains("name=\"post[status]\""));
        assert!(draft.contains("value=\"draft\""));
        assert!(draft.ends_with(" checked>"));

        let published = call_method(
            &form,
            "radio_button",
            &[json!("status"), json!("published")],
        )
        .unwrap()
        .unwrap();
        assert!(!published.contains("checked"), "{published}");
    }
}
