//! Stage 3's exit test: the form builder and i18n, through the real engine.
//!
//! The unit tests in [`crate::view::form`] and [`crate::view::i18n`] cover each helper.
//! This test does what the plan asks of a stage: it renders a template with
//! the engine, reads the names a browser would submit, parses them with
//! [`crate::params::Params`], and checks that a nested form comes back as the
//! tree `accepts_nested_attributes_for` expects. The second test renders a
//! new locale's plural rules through the same table the original five use.

use serde_json::json;

use crate::params::Params;
use crate::view::helpers::call;
use crate::view::i18n::Translations;
use crate::view::{assigns, ViewEngine};

/// The `(name, value)` pairs a browser would submit for the inputs and
/// textareas in `html`.
///
/// Only the shapes this test writes are handled; a checkbox has no value
/// distinction here and a select is checked separately. Values are decoded
/// from the HTML escaping the builder applies, because that is what the
/// browser sends.
fn form_pairs(html: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for input in html.split("<input ").skip(1) {
        let tag = input.split('>').next().unwrap_or("");
        let Some(name) = attribute(tag, "name") else {
            continue;
        };
        let value = attribute(tag, "value").unwrap_or_default();
        pairs.push((name, value));
    }
    for select in html.split("<select ").skip(1) {
        let (tag, rest) = select.split_once('>').unwrap_or((select, ""));
        let Some(name) = attribute(tag, "name") else {
            continue;
        };
        let body = rest.split("</select>").next().unwrap_or("");
        let mut value = String::new();
        for option in body.split("<option ").skip(1) {
            let tag = option.split('>').next().unwrap_or("");
            let Some(option_value) = attribute(tag, "value") else {
                continue;
            };
            if value.is_empty() {
                value = option_value.clone();
            }
            if tag.split_whitespace().any(|part| part == "selected") {
                value = option_value;
                break;
            }
        }
        pairs.push((name, value));
    }
    for area in html.split("<textarea ").skip(1) {
        let (tag, rest) = area.split_once('>').unwrap_or((area, ""));
        let Some(name) = attribute(tag, "name") else {
            continue;
        };
        let value = rest.split("</textarea>").next().unwrap_or("");
        pairs.push((name, unescape(value)));
    }
    pairs
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let marker = format!("{name}=\"");
    let start = tag.find(&marker)? + marker.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(unescape(&rest[..end]))
}

fn unescape(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Build the query string a browser would send from the pairs.
fn query_string(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| {
            format!(
                "{}={}",
                percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC),
                percent_encoding::utf8_percent_encode(value, percent_encoding::NON_ALPHANUMERIC)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

const NESTED_FORM: &str = r#"<%- form_with_resource("posts", @post, "", "stack", @form_options) do |form| %>
  <%- form.text_field("title") %>
  <%- form.select("status", @statuses) %>
  <%- form.file_field("cover", "image/*") %>
  <%- form.rich_text_area("body") %>
  <%- fields_for(form, "comments_attributes", 0, @comment) do |comment| %>
    <%- comment.text_field("author") %>
    <%- comment.text_area("body", "Reply", 3) %>
  <% end %>
  <%- form.submit("Save", "button") %>
<% end %>
"#;

#[test]
fn a_nested_form_round_trips_through_params() {
    let root = std::env::temp_dir().join(format!(
        "iron-stage-three-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let engine = ViewEngine::new(&root, true);
    let mut assigns = assigns();
    assigns.insert(
        "post".to_string(),
        json!({"id": 7, "title": "Rust", "status": "published", "body": "Body"}),
    );
    assigns.insert(
        "statuses".to_string(),
        json!([["draft", "Draft"], ["published", "Published"]]),
    );
    assigns.insert("form_options".to_string(), json!({"remote": true}));
    assigns.insert(
        "comment".to_string(),
        json!({"author": "Ada", "body": "<hello>"}),
    );
    assigns.insert("csrf_token".to_string(), json!("token-123"));

    let html = engine.render_source(NESTED_FORM, &assigns).unwrap();

    // A persisted record patches its member URL, and the file field made the
    // form multipart; the options object marked it remote.
    assert!(
        html.starts_with(
            "<form method=\"post\" action=\"/posts/7\" class=\"stack\" \
             enctype=\"multipart/form-data\" data-remote=\"true\">"
        ),
        "{html}"
    );
    assert!(html.contains("name=\"_method\" value=\"patch\""));
    assert!(html.contains("name=\"authenticity_token\" value=\"token-123\""));
    assert!(html.contains(
        "<select name=\"post[status]\" id=\"post_status\">\
         <option value=\"draft\">Draft</option>\
         <option value=\"published\" selected>Published</option></select>"
    ));
    assert!(html.contains(
        "<input type=\"file\" name=\"post[cover]\" id=\"post_cover\" accept=\"image/*\">"
    ));
    assert!(html.contains("data-rich-text=\"true\""));
    assert!(html.contains("name=\"post[comments_attributes][0][author]\""));
    assert!(html.contains("id=\"post_comments_attributes_0_body\""));

    let pairs = form_pairs(&html);
    let params = Params::parse_query(&query_string(&pairs));

    assert_eq!(params.dig(&["post", "title"]), Some("Rust"));
    assert_eq!(params.dig(&["post", "status"]), Some("published"));
    assert_eq!(params.dig(&["post", "body"]), Some("Body"));
    assert_eq!(
        params.dig(&["post", "comments_attributes", "0", "author"]),
        Some("Ada")
    );
    // The child's value survives escaping and the round trip intact.
    assert_eq!(
        params.dig(&["post", "comments_attributes", "0", "body"]),
        Some("<hello>")
    );
    assert_eq!(
        params
            .require("post")
            .unwrap()
            .strings("comments_attributes"),
        Vec::<String>::new(),
        "a nested object is not mistaken for a list"
    );

    // The nested tree is an object keyed by index, which is the shape
    // `save_with_nested` and Rails' nested attributes use.
    let nested = params
        .require("post")
        .unwrap()
        .nested("comments_attributes")
        .unwrap();
    assert!(nested.str("0").is_none(), "the index is not a scalar");
    assert_eq!(
        nested.nested("0").unwrap().str("author"),
        Some("Ada"),
        "the index is a key of its own"
    );

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn check_box_sends_one_value_and_no_hidden_companion() {
    assert_eq!(
        call(
            "check_box",
            &[json!("post"), json!("published"), json!(true)]
        )
        .unwrap(),
        json!(
            "<input type=\"checkbox\" name=\"post[published]\" id=\"post_published\" \
             value=\"1\" checked>"
        )
    );
    assert_eq!(
        call(
            "check_box",
            &[json!("post"), json!("published"), json!(false)]
        )
        .unwrap(),
        json!(
            "<input type=\"checkbox\" name=\"post[published]\" id=\"post_published\" \
             value=\"1\">"
        )
    );

    // Why there is no hidden `0`: a repeated key becomes a list here, and a
    // list is not a scalar, so the companion would turn a checked box into
    // `false`.
    let duplicate = Params::parse_query("post[published]=0&post[published]=1");
    assert!(!duplicate.nested("post").unwrap().bool("published"));
    let alone = Params::parse_query("post[published]=1");
    assert!(alone.nested("post").unwrap().bool("published"));
}

#[test]
fn a_widget_name_parses_through_params() {
    let mut form = serde_json::Value::Null;
    crate::view::form::call_block(
        "form_with",
        &[json!({ "id": 7, "views": 3 }), json!("/posts/7")],
        Some("t"),
        &mut |builder, _out| {
            form = builder.clone();
            Ok(())
        },
    )
    .unwrap();
    let html = crate::view::form::call_method(&form, "number_field", &[json!("views")])
        .unwrap()
        .unwrap();
    let name = html
        .split("name=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let params = Params::parse_query(&format!("{name}=3"));
    assert_eq!(params.dig(&["post", "views"]), Some("3"));
}

#[test]
fn a_new_locale_passes_the_shared_plural_table() {
    // Polish is Stage 3's new locale: one for 1, few for 2–4 (not 12–14),
    // many otherwise. The messages name their form so the table is the
    // assertion, as it is for the five original locales.
    let mut translations = Translations::new("en");
    translations
        .load_str(
            "pl",
            r#"{"items": {
                "one": "one",
                "few": "few",
                "many": "many",
                "other": "other"
            }}"#,
        )
        .unwrap();
    let engine = ViewEngine::new(std::env::temp_dir(), true)
        .with_i18n(translations)
        .with_locale("pl");

    for (count, expected) in [
        (0, "many"),
        (1, "one"),
        (2, "few"),
        (4, "few"),
        (5, "many"),
        (12, "many"),
        (21, "many"),
        (22, "few"),
        (25, "many"),
    ] {
        let html = engine
            .render_source("<%= t(\"items\", @count) %>", &{
                let mut assigns = assigns();
                assigns.insert("count".to_string(), json!(count));
                assigns
            })
            .unwrap();
        assert_eq!(html, expected, "Polish selects `{expected}` for {count}");
    }

    // A locale of the call, and a default, reach the helper positionally.
    let mut vars = assigns();
    vars.insert("vars".to_string(), json!({}));
    let html = engine
        .render_source("<%= t(\"missing\", 0, @vars, \"pl\", \"Brak\") %>", &vars)
        .unwrap();
    assert_eq!(html, "Brak");

    let missing = engine
        .render_source("<%= t(\"missing\", 0, @vars, \"pl\") %>", &vars)
        .unwrap();
    assert_eq!(missing, "translation missing: pl.missing");
}
