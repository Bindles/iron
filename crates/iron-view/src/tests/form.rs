//! The five widgets: names, model values, dates, radios and passwords.

use super::*;
use crate::form::{call_block, call_method};
use serde_json::json;

fn builder(model: Json) -> Json {
    let mut captured = Json::Null;
    call_block(
        "form_with",
        &[model, json!("/posts/7")],
        Some("token"),
        &mut |form, _out| {
            captured = form.clone();
            Ok(())
        },
    )
    .unwrap();
    captured
}

#[test]
fn number_email_password_and_date_widgets() {
    let form = builder(json!({
        "id": 7,
        "views": 3,
        "author_email": "a@b.c",
        "password": "secret",
        "published_on": "2026-12-10T09:00:00Z"
    }));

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
    let form = builder(json!({ "id": 7, "published_on": "10/12/2026" }));
    let error = call_method(&form, "date_field", &[json!("published_on")]).unwrap_err();
    assert!(
        error.message().contains("published_on"),
        "{}",
        error.message()
    );
}

#[test]
fn a_date_field_checks_the_calendar() {
    let accepted = builder(json!({ "id": 7, "published_on": "2024-02-29" }));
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
        let form = builder(json!({ "id": 7, "published_on": date }));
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
    let form = builder(json!({ "id": 7, "status": "draft" }));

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

#[test]
fn a_file_field_still_makes_the_form_multipart() {
    let html = call_block(
        "form_with",
        &[json!(null), json!("/posts")],
        None,
        &mut |form, out| {
            out.push_str(
                &call_method(form, "file_field", &[json!("cover")])
                    .unwrap()
                    .unwrap(),
            );
            Ok(())
        },
    )
    .unwrap()
    .unwrap();

    assert!(
        html.starts_with("<form method=\"post\" action=\"/posts\" enctype=\"multipart/form-data\""),
        "{html}"
    );
}
