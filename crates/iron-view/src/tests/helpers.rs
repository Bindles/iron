//! The six helpers: output, escaping and the allow-list.

use super::*;
use crate::helpers::call;
use serde_json::json;

#[test]
fn content_tag_and_image_tag_escape_their_inputs() {
    assert_eq!(
        call(
            "content_tag",
            &[json!("section"), json!("<b>x</b>"), json!("card")]
        )
        .unwrap(),
        json!("<section class=\"card\">&lt;b&gt;x&lt;/b&gt;</section>")
    );
    assert_eq!(
        call(
            "image_tag",
            &[json!("/cover.png"), json!("\"><script>"), json!("cover")]
        )
        .unwrap(),
        json!("<img src=\"/cover.png\" alt=\"&quot;&gt;&lt;script&gt;\" class=\"cover\">")
    );
    // Empty attributes are omitted.
    assert_eq!(
        call("image_tag", &[json!("/x.png")]).unwrap(),
        json!("<img src=\"/x.png\">")
    );
}

#[test]
fn an_unknown_tag_is_refused() {
    assert!(call("content_tag", &[json!("script"), json!("x")]).is_none());
    assert!(call("content_tag", &[json!("style"), json!("x")]).is_none());
    assert!(call("content_tag", &[json!("SECTION"), json!("x")]).is_none());
}

#[test]
fn simple_format_splits_paragraphs_and_keeps_single_breaks() {
    assert_eq!(
        call("simple_format", &[json!("a\n\nb")]).unwrap(),
        json!("<p>a</p>\n<p>b</p>")
    );
    assert_eq!(
        call("simple_format", &[json!("a\nb")]).unwrap(),
        json!("<p>a<br>b</p>")
    );
    assert_eq!(
        call("simple_format", &[json!("<x>\n\ny")]).unwrap(),
        json!("<p>&lt;x&gt;</p>\n<p>y</p>")
    );
}

#[test]
fn dom_id_names_the_model_and_refuses_a_missing_id() {
    assert_eq!(
        call("dom_id", &[json!("post"), json!(7)]).unwrap(),
        json!("post_7")
    );
    assert_eq!(
        call("dom_id", &[json!("BlogPost"), json!(7)]).unwrap(),
        json!("blog_post_7")
    );
    assert!(call("dom_id", &[json!("post")]).is_none());
    assert!(call("dom_id", &[json!("post"), json!(null)]).is_none());
}

#[test]
fn numbers_use_a_ratio_and_default_precision() {
    assert_eq!(
        call("number_to_percentage", &[json!(0.875), json!(1)]).unwrap(),
        json!("87.5%")
    );
    assert_eq!(
        call("number_to_percentage", &[json!(0.25)]).unwrap(),
        json!("25%")
    );
    assert_eq!(
        call("number_with_precision", &[json!(1.23456), json!(2)]).unwrap(),
        json!("1.23")
    );
    assert_eq!(
        call("number_with_precision", &[json!(3.0)]).unwrap(),
        json!("3.00")
    );
}

#[test]
fn the_helpers_work_from_a_template() {
    let engine = ViewEngine::new("views", false);
    let mut vars = assigns();
    vars.insert("body".to_string(), json!("<b>x</b>"));

    assert_eq!(
        engine
            .render_source("<%- content_tag(\"section\", @body, \"card\") %>", &vars)
            .unwrap(),
        "<section class=\"card\">&lt;b&gt;x&lt;/b&gt;</section>"
    );
}
