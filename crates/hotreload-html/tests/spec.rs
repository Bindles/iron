//! Specification tests for the pure hot-reload HTML helpers.

use hotreload_html::{
    attributes, content_length_within_limit, decode_html_entities, escape_attr,
    insert_before_body_end, is_html_content_type, meta_policy_tags, meta_tags, response_eligible,
    status_has_no_body, ResponseFacts, MAX_HTML_BYTES,
};

fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value
        .as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

#[test]
fn max_html_bytes_is_eight_mebibytes() {
    assert_eq!(MAX_HTML_BYTES, 8 * 1024 * 1024);
}

#[test]
fn meta_tags_finds_meta_tags_in_order() {
    let text =
        "<html><head><meta charset=\"utf-8\"><META http-equiv=x></head><body><meta/></body></html>";
    let tags = meta_tags(text);
    assert_eq!(tags.len(), 3);
    let slices: Vec<&str> = tags.iter().map(|&(start, end)| &text[start..end]).collect();
    assert_eq!(
        slices,
        vec!["<meta charset=\"utf-8\">", "<META http-equiv=x>", "<meta/>"]
    );
    for &(start, end) in &tags {
        assert!(start < end && end <= text.len());
        assert!(text.is_char_boundary(start) && text.is_char_boundary(end));
        assert!(starts_with_ignore_case(&text[start..end], "<meta"));
        assert!(text[start..end].ends_with('>'));
    }
    assert!(tags.windows(2).all(|window| window[0].1 <= window[1].0));
}

#[test]
fn meta_tags_skips_comments_attributes_and_raw_text() {
    let text = concat!(
        "<!-- > <meta a=b> -->",
        "<div title=\"<meta c=d>\">",
        "<div title=\"><meta e=f>\"></div>",
        "<script>const x = '<meta g=h>';</script>",
        "<SCRIPT><meta><META></ScRiPt>",
        "<style>/* <meta> */</style>",
        "<title><meta></title>",
        "<textarea><meta></textarea>",
        "<meta id=real>",
    );
    let tags = meta_tags(text);
    assert_eq!(tags.len(), 1);
    let (start, end) = tags[0];
    assert_eq!(&text[start..end], "<meta id=real>");
}

#[test]
fn meta_tags_handles_a_greater_than_inside_a_quoted_attribute() {
    let text = "<meta data-x=\"a>b\"><meta id=second>";
    let tags = meta_tags(text);
    assert_eq!(tags.len(), 2);
    assert_eq!(&text[tags[0].0..tags[0].1], "<meta data-x=\"a>b\">");
    assert_eq!(&text[tags[1].0..tags[1].1], "<meta id=second>");
}

#[test]
fn meta_tags_ignores_non_meta_names_and_unclosed_tags() {
    assert!(meta_tags("<metadata>").is_empty());
    assert!(meta_tags("<meta-x>").is_empty());
    assert!(meta_tags("x < meta >").is_empty());
    assert!(meta_tags("<meta a=b").is_empty());
    assert!(meta_tags("<meta>").len() == 1);
    let partial = "<meta a=b><meta";
    let tags = meta_tags(partial);
    assert_eq!(tags.len(), 1);
    assert_eq!(&partial[tags[0].0..tags[0].1], "<meta a=b>");
}

#[test]
fn meta_tags_stops_at_an_unclosed_comment() {
    let text = "<meta><!-- <meta>";
    let tags = meta_tags(text);
    assert_eq!(tags.len(), 1);
    assert_eq!(&text[tags[0].0..tags[0].1], "<meta>");
}

#[test]
fn meta_tags_skips_unclosed_raw_text_to_the_end() {
    assert!(meta_tags("<script><meta><META>").is_empty());
    assert!(meta_tags("<style><meta>").is_empty());
    assert!(meta_tags("<title><meta>").is_empty());
    assert!(meta_tags("<textarea><meta>").is_empty());

    let closed = "<script>x</script><meta y=2>";
    let tags = meta_tags(closed);
    assert_eq!(tags.len(), 1);
    assert_eq!(&closed[tags[0].0..tags[0].1], "<meta y=2>");
}

#[test]
fn meta_tags_ranges_are_character_boundaries_around_unicode() {
    let text = "é<meta content=é><meta title='ü'>";
    let tags = meta_tags(text);
    assert_eq!(tags.len(), 2);
    for &(start, end) in &tags {
        assert!(text.is_char_boundary(start) && text.is_char_boundary(end));
        assert!(starts_with_ignore_case(&text[start..end], "<meta"));
    }
    assert_eq!(&text[tags[0].0..tags[0].1], "<meta content=é>");
    assert_eq!(&text[tags[1].0..tags[1].1], "<meta title='ü'>");
}

#[test]
fn attributes_read_quoted_and_unquoted_values() {
    let tag = "<meta http-equiv=\"Content-Security-Policy\" content='default-src \"none\"' data-x=abc empty=\"\" novalue flag>";
    let parsed = attributes(tag);
    let view: Vec<(&str, &str, char)> = parsed
        .iter()
        .map(|attribute| {
            (
                attribute.name.as_str(),
                attribute.value.as_str(),
                attribute.quote,
            )
        })
        .collect();
    assert_eq!(
        view,
        vec![
            ("http-equiv", "Content-Security-Policy", '"'),
            ("content", "default-src \"none\"", '\''),
            ("data-x", "abc", '\0'),
            ("empty", "", '"'),
        ]
    );
    for attribute in &parsed {
        assert!(!attribute.name.is_empty());
        assert!(attribute.value_start <= attribute.value_end);
        assert!(attribute.value_end <= tag.len());
        assert!(tag.is_char_boundary(attribute.value_start));
        assert!(tag.is_char_boundary(attribute.value_end));
        assert_eq!(
            &tag[attribute.value_start..attribute.value_end],
            attribute.value
        );
        match attribute.quote {
            '"' | '\'' => {
                assert_eq!(
                    tag.as_bytes()[attribute.value_start - 1],
                    attribute.quote as u8
                );
                assert_eq!(tag.as_bytes()[attribute.value_end], attribute.quote as u8);
            }
            '\0' => {}
            other => panic!("unexpected quote {other:?}"),
        }
    }
    let empty = parsed
        .iter()
        .find(|attribute| attribute.name == "empty")
        .unwrap();
    assert_eq!(empty.value_start, empty.value_end);
}

#[test]
fn attributes_handle_spacing_and_a_greater_than_in_quotes() {
    let tag = "<meta   data-a = \"x>y\"  data-b=1 />";
    let parsed = attributes(tag);
    let view: Vec<(&str, &str, char)> = parsed
        .iter()
        .map(|attribute| {
            (
                attribute.name.as_str(),
                attribute.value.as_str(),
                attribute.quote,
            )
        })
        .collect();
    assert_eq!(view, vec![("data-a", "x>y", '"'), ("data-b", "1", '\0')]);
    assert_eq!(
        attributes("<meta content=abc />")
            .iter()
            .map(|attribute| (attribute.name.as_str(), attribute.value.as_str()))
            .collect::<Vec<_>>(),
        vec![("content", "abc")]
    );
}

#[test]
fn attributes_keep_duplicates_in_order_and_preserve_case() {
    let parsed = attributes("<meta Data-X=1 data-x=2 A='3'>");
    let view: Vec<(&str, &str, char)> = parsed
        .iter()
        .map(|attribute| {
            (
                attribute.name.as_str(),
                attribute.value.as_str(),
                attribute.quote,
            )
        })
        .collect();
    assert_eq!(
        view,
        vec![
            ("Data-X", "1", '\0'),
            ("data-x", "2", '\0'),
            ("A", "3", '\'')
        ]
    );
}

#[test]
fn attributes_are_total_for_non_meta_input() {
    for input in [
        "",
        "<div a=b>",
        "<metadata a=b>",
        "<meta-x a=b>",
        "<met",
        "<meta",
        "<meta>",
    ] {
        assert!(attributes(input).is_empty(), "{input:?}");
    }
    let parsed = attributes("<META CONTENT=x>");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].name, "CONTENT");
    assert_eq!(parsed[0].value, "x");
}

#[test]
fn meta_policy_tags_finds_csp_meta_tags_in_any_attribute_order() {
    let text = concat!(
        "<html><head>",
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'\">",
        "<meta http-equiv=\"refresh\" content=\"0\">",
        "<meta content=\"x\" http-equiv=\" content-security-policy \">",
        "</head></html>",
    );
    let tags = meta_policy_tags(text);
    let view: Vec<(&str, char)> = tags
        .iter()
        .map(|tag| (tag.decoded.as_str(), tag.quote))
        .collect();
    assert_eq!(view, vec![("default-src 'none'", '"'), ("x", '"')]);
    for tag in &tags {
        let raw = &text[tag.value_start..tag.value_end];
        assert_eq!(tag.decoded, decode_html_entities(raw));
        assert_eq!(text.as_bytes()[tag.value_start - 1], tag.quote as u8);
        assert_eq!(text.as_bytes()[tag.value_end], tag.quote as u8);
    }
    assert_eq!(
        &text[tags[0].value_start..tags[0].value_end],
        "default-src 'none'"
    );
    assert_eq!(&text[tags[1].value_start..tags[1].value_end], "x");
}

#[test]
fn meta_policy_tags_decode_entities_and_ignore_wrappers() {
    let text = concat!(
        "<script><meta http-equiv=\"Content-Security-Policy\" content=\"a\"></script>",
        "<!-- <meta http-equiv=\"Content-Security-Policy\" content=\"b\"> -->",
        "<meta http-equiv='Content-Security-Policy' content='b&amp;c'>",
    );
    let tags = meta_policy_tags(text);
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].decoded, "b&c");
    assert_eq!(tags[0].quote, '\'');
    assert_eq!(&text[tags[0].value_start..tags[0].value_end], "b&amp;c");
    assert!(
        meta_policy_tags("<meta http-equiv=\"Content-Security-Policy\" content=\"unclosed>")
            .is_empty()
    );
}

#[test]
fn meta_policy_tags_report_unquoted_and_empty_values() {
    let unquoted =
        meta_policy_tags("<meta http-equiv=content-security-policy content=default-src>");
    assert_eq!(unquoted.len(), 1);
    assert_eq!(unquoted[0].decoded, "default-src");
    assert_eq!(unquoted[0].quote, '\0');

    let empty = "<meta http-equiv=\"Content-Security-Policy\" content=\"\">";
    let tags = meta_policy_tags(empty);
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].decoded, "");
    assert_eq!(tags[0].quote, '"');
    assert_eq!(tags[0].value_start, tags[0].value_end);

    assert!(meta_policy_tags("<meta http-equiv=content-security-policy content>").is_empty());
    assert!(meta_policy_tags("<meta http-equiv=Content-Security-Policy>").is_empty());
    assert!(meta_policy_tags("<meta content=default-src>").is_empty());
}

#[test]
fn meta_policy_tags_use_first_matching_attributes_and_keep_order() {
    assert!(meta_policy_tags(
        "<meta http-equiv=\"refresh\" http-equiv=\"Content-Security-Policy\" content=\"a\">"
    )
    .is_empty());
    let first_ok = meta_policy_tags(
        "<meta http-equiv=\"Content-Security-Policy\" http-equiv=\"refresh\" content=\"a\">",
    );
    assert_eq!(first_ok.len(), 1);
    assert_eq!(first_ok[0].decoded, "a");

    let duplicate_content = meta_policy_tags(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"a&amp;b\" content=\"second\">",
    );
    assert_eq!(duplicate_content.len(), 1);
    assert_eq!(duplicate_content[0].decoded, "a&b");

    let two = "<meta http-equiv=\"Content-Security-Policy\" content=\"a,b\"><meta http-equiv=\"Content-Security-Policy\" content=\"c\">";
    let tags = meta_policy_tags(two);
    let decoded: Vec<&str> = tags.iter().map(|tag| tag.decoded.as_str()).collect();
    assert_eq!(decoded, vec!["a,b", "c"]);
    assert!(tags[0].value_end <= tags[1].value_start);
}

#[test]
fn meta_policy_tags_are_case_insensitive_and_decode_unquoted_values() {
    let text = "<META HTTP-EQUIV=Content-Security-Policy CONTENT=\"a\"><meta http-equiv=CONTENT-SECURITY-POLICY content=x&amp;y>";
    let tags = meta_policy_tags(text);
    let view: Vec<(&str, char)> = tags
        .iter()
        .map(|tag| (tag.decoded.as_str(), tag.quote))
        .collect();
    assert_eq!(view, vec![("a", '"'), ("x&y", '\0')]);
}

#[test]
fn decode_html_entities_decodes_named_and_numeric_references() {
    assert_eq!(decode_html_entities("&amp;&lt;&gt;&quot;&apos;"), "&<>\"'");
    assert_eq!(decode_html_entities("&AMP;&Apos;"), "&'");
    assert_eq!(decode_html_entities("&#39;&#x27;&#X2F;"), "''/");
    assert_eq!(decode_html_entities("a&amp;b&#65;c&#x41;d"), "a&bAcAd");
    assert_eq!(decode_html_entities("é&amp;ü"), "é&ü");
    assert_eq!(decode_html_entities("&#0;"), "\0");
}

#[test]
fn decode_html_entities_keeps_bad_references_literal() {
    for value in [
        "&eacute;",
        "&amp",
        "&#xZZ;",
        "&#xD800;",
        "&#x110000;",
        "&#;",
        "x & y",
        "a&b",
    ] {
        assert_eq!(decode_html_entities(value), value, "{value:?}");
    }
    assert_eq!(decode_html_entities("&&amp;"), "&&");
    assert_eq!(decode_html_entities("&amp;amp;"), "&amp;");
}

#[test]
fn escape_attr_escapes_for_each_quote() {
    assert_eq!(
        escape_attr("a&b<c>d\"e'f", '"'),
        "a&amp;b&lt;c&gt;d&quot;e'f"
    );
    assert_eq!(
        escape_attr("a&b<c>d\"e'f", '\''),
        "a&amp;b&lt;c&gt;d\"e&#39;f"
    );
    assert_eq!(escape_attr("é ü", '"'), "é ü");
    assert_eq!(escape_attr("&&&", '\''), "&amp;&amp;&amp;");
    assert_eq!(escape_attr("", '"'), "");
}

#[test]
fn escape_and_decode_round_trip() {
    let values = [
        "",
        "plain",
        "a&b<c>d\"e'f",
        "&amp;",
        "&#39;",
        "<meta content='x'>",
        "é ü & < >",
        "&&;;##xx",
        "line\nbreak\ttab",
    ];
    for value in values {
        for quote in ['"', '\''] {
            let escaped = escape_attr(value, quote);
            assert!(!escaped.contains('<'));
            assert!(!escaped.contains('>'));
            assert!(!escaped.contains(quote));
            assert_eq!(decode_html_entities(&escaped), value, "{quote:?}");
        }
    }
}

#[test]
fn insert_before_body_end_places_the_tag_before_the_last_body() {
    assert_eq!(
        insert_before_body_end("<html><body>a</body></html>", "TAG"),
        "<html><body>aTAG</body></html>"
    );
    assert_eq!(
        insert_before_body_end("<html><body></body><BODY>b</BODY></html>", "TAG"),
        "<html><body></body><BODY>bTAG</BODY></html>"
    );
    assert_eq!(
        insert_before_body_end("<html>no body</html>", "TAG"),
        "<html>no body</html>TAG"
    );
    assert_eq!(insert_before_body_end("", "TAG"), "TAG");
    assert_eq!(insert_before_body_end("é</body>ü", "T"), "éT</body>ü");
    assert_eq!(
        insert_before_body_end("</body></body>", "T"),
        "</body>T</body>"
    );
}

#[test]
fn is_html_content_type_matches_html_media_type() {
    for value in [
        "text/html",
        "TEXT/HTML",
        "text/html; charset=utf-8",
        "text/html ;x",
        " text/html ",
        "text/html;",
        "Text/Html;Charset=UTF-8",
        "text/html;charset=utf-8; extra",
    ] {
        assert!(is_html_content_type(value), "{value:?}");
    }
    for value in [
        "",
        " ",
        "text/htmlx",
        "text/htm",
        "application/xhtml+xml",
        "text/plain",
        "text/htmlx; charset=utf-8",
        "text / html",
        ";text/html",
    ] {
        assert!(!is_html_content_type(value), "{value:?}");
    }
}

#[test]
fn status_has_no_body_covers_1xx_204_and_304_only() {
    for status in [100, 101, 199, 204, 304] {
        assert!(status_has_no_body(status), "{status}");
    }
    for status in [0, 99, 200, 205, 206, 300, 404, 500, 999] {
        assert!(!status_has_no_body(status), "{status}");
    }
}

#[test]
fn content_length_within_limit_checks_parse_and_bound() {
    let limit = MAX_HTML_BYTES;
    for value in [
        "0",
        "1",
        "123",
        &(limit - 1).to_string(),
        &limit.to_string(),
    ] {
        assert!(content_length_within_limit(value), "{value}");
    }
    for value in [
        String::new(),
        "abc".to_string(),
        "-1".to_string(),
        "1.5".to_string(),
        " 100".to_string(),
        "100 ".to_string(),
        (limit + 1).to_string(),
        "999999999999999999999999".to_string(),
        "0x10".to_string(),
        "+".to_string(),
    ] {
        assert!(!content_length_within_limit(&value), "{value:?}");
    }
    assert_eq!(
        content_length_within_limit("+100"),
        "+100".parse::<usize>().is_ok_and(|length| length <= limit)
    );
}

fn facts<'a>(
    content_type: Option<&'a str>,
    content_length: Option<&'a str>,
    status: u16,
    has_content_encoding: bool,
) -> ResponseFacts<'a> {
    ResponseFacts {
        content_type,
        content_length,
        status,
        has_content_encoding,
        max_html_bytes: MAX_HTML_BYTES,
    }
}

#[test]
fn response_eligible_accepts_a_plain_html_response() {
    assert!(response_eligible(&facts(
        Some("text/html; charset=utf-8"),
        Some("123"),
        200,
        false,
    )));
    assert!(response_eligible(&facts(
        Some("TEXT/HTML"),
        Some("0"),
        200,
        false,
    )));
    assert!(response_eligible(&facts(
        Some("text/html"),
        Some(&MAX_HTML_BYTES.to_string()),
        500,
        false,
    )));
    assert!(response_eligible(&facts(
        Some("text/html"),
        Some("1"),
        205,
        false,
    )));
    assert!(response_eligible(&facts(
        Some("text/html"),
        Some("1"),
        0,
        false,
    )));
}

#[test]
fn response_eligible_rejects_each_guard_failure() {
    let html = Some("text/html");
    let length = Some("123");
    assert!(response_eligible(&facts(html, length, 200, false)));

    for content_type in [
        None,
        Some("application/json"),
        Some("text/htmlx"),
        Some("application/xhtml+xml"),
    ] {
        assert!(!response_eligible(&facts(content_type, length, 200, false)));
    }
    assert!(!response_eligible(&facts(
        html,
        Some("8388609"),
        200,
        false
    )));
    for content_length in [None, Some(""), Some("abc"), Some("-1")] {
        assert!(response_eligible(&facts(html, content_length, 200, false)));
    }
    for status in [100, 199, 204, 304] {
        assert!(!response_eligible(&facts(html, length, status, false)));
    }
    assert!(!response_eligible(&facts(html, length, 200, true)));
    assert!(!response_eligible(&facts(None, None, 204, true)));
}

#[test]
fn response_eligible_uses_the_configured_size_cap() {
    let small = ResponseFacts {
        content_type: Some("text/html"),
        content_length: Some("10"),
        status: 200,
        has_content_encoding: false,
        max_html_bytes: 10,
    };
    assert!(response_eligible(&small));
    let over = ResponseFacts {
        content_length: Some("11"),
        ..small
    };
    assert!(!response_eligible(&over));
}
