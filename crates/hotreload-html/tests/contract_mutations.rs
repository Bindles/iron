//! Contract-mutation tests for the pure hot-reload HTML helpers.
//!
//! Each checker accepts the real function and must reject every deliberate
//! mutant: a scanner that reads raw text, ignores comments, raw-text elements
//! or quoted attributes; an attribute parser with wrong ranges, wrong order or
//! decoded values; a meta-policy selector that is case-sensitive, skips
//! trimming, forgets decoding or uses relative ranges; decoders and escapers
//! with wrong cases; a body-end inserter with the wrong marker; and response
//! guards that skip one condition or move the size limit.

use hotreload_html::{
    attributes, content_length_within_limit, decode_html_entities, escape_attr,
    insert_before_body_end, is_html_content_type, meta_policy_tags, meta_tags, response_eligible,
    status_has_no_body, Attribute, MetaPolicyTag, ResponseFacts, MAX_HTML_BYTES,
};

fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value
        .as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

fn scan_mutant(
    text: &str,
    skip_comments: bool,
    skip_raw: bool,
    quote_aware: bool,
) -> Vec<(usize, usize)> {
    let lowered = text.to_ascii_lowercase();
    let bytes = lowered.as_bytes();
    let mut tags = Vec::new();
    let mut index = 0;
    while let Some(offset) = lowered[index..].find('<') {
        index += offset;
        if skip_comments && lowered[index..].starts_with("<!--") {
            match lowered[index + 4..].find("-->") {
                Some(end) => {
                    index += 4 + end + 3;
                    continue;
                }
                None => break,
            }
        }
        let mut end = index + 1;
        if quote_aware {
            let mut quote = None;
            while end < bytes.len() {
                match quote {
                    Some(open) if bytes[end] == open => quote = None,
                    Some(_) => {}
                    None => match bytes[end] {
                        b'"' | b'\'' => quote = Some(bytes[end]),
                        b'>' => break,
                        _ => {}
                    },
                }
                end += 1;
            }
        } else {
            while end < bytes.len() && bytes[end] != b'>' {
                end += 1;
            }
        }
        if end >= bytes.len() {
            break;
        }
        let name_start = index + 1;
        let mut name_end = name_start;
        while name_end < end && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'-')
        {
            name_end += 1;
        }
        let name = &lowered[name_start..name_end];
        if skip_raw && matches!(name, "script" | "style" | "title" | "textarea") {
            let close = format!("</{name}");
            let found = lowered[index..]
                .find(&close)
                .map(|offset| index + offset)
                .unwrap_or(lowered.len());
            let mut raw_end = found + close.len();
            while raw_end < lowered.len() && bytes[raw_end] != b'>' {
                raw_end += 1;
            }
            index = (raw_end + 1).min(lowered.len());
            continue;
        }
        if name == "meta" {
            tags.push((index, end + 1));
        }
        index = end + 1;
    }
    tags
}

fn check_meta_tags(find: &dyn Fn(&str) -> Vec<(usize, usize)>) -> bool {
    let samples = [
        "<meta>",
        "<META charset=utf-8>",
        "<html><head><meta a=b><meta c='d'></head><body></body></html>",
        "<!-- > <meta> --><meta>",
        "<meta><!-- <meta>",
        "<div title=\"<meta>\"></div><meta>",
        "<div title=\"><meta>\"></div>",
        "<script>const x = '<meta>';</script><meta>",
        "<SCRIPT><meta></ScRiPt><meta>",
        "<script><meta><META>",
        "<style><meta></style><meta>",
        "<title><meta></title><meta>",
        "<textarea><meta></textarea><meta>",
        "<meta data-x=\"a>b\"><meta>",
        "<meta><meta",
        "<metaé><meta content='é'>",
        "<div title='<meta>'><meta>",
        "",
        "no tags < metadata >",
    ];
    for text in samples {
        let tags = find(text);
        let mut previous_end = 0;
        for &(start, end) in &tags {
            if start >= end
                || end > text.len()
                || start < previous_end
                || !text.is_char_boundary(start)
                || !text.is_char_boundary(end)
            {
                return false;
            }
            let tag = &text[start..end];
            if !starts_with_ignore_case(tag, "<meta") || !tag.ends_with('>') {
                return false;
            }
            previous_end = end;
        }
    }
    let expected = [
        ("<meta>", 1),
        ("<META charset=utf-8>", 1),
        (
            "<html><head><meta a=b><meta c='d'></head><body></body></html>",
            2,
        ),
        ("<!-- > <meta> --><meta>", 1),
        ("<meta><!-- <meta>", 1),
        ("<div title=\"<meta>\"></div><meta>", 1),
        ("<div title=\"><meta>\"></div>", 0),
        ("<script>const x = '<meta>';</script><meta>", 1),
        ("<SCRIPT><meta></ScRiPt><meta>", 1),
        ("<script><meta><META>", 0),
        ("<style><meta></style><meta>", 1),
        ("<title><meta></title><meta>", 1),
        ("<textarea><meta></textarea><meta>", 1),
        ("<meta data-x=\"a>b\"><meta>", 2),
        ("<meta><meta", 1),
        ("<metaé><meta content='é'>", 2),
        ("<div title='<meta>'><meta>", 1),
        ("", 0),
        ("no tags < metadata >", 0),
    ];
    expected
        .iter()
        .all(|(text, wanted)| find(text).len() == *wanted)
}

#[test]
fn meta_tags_checker_rejects_scanning_mutants() {
    let good = |text: &str| meta_tags(text);
    let naive = |text: &str| {
        let lowered = text.to_ascii_lowercase();
        let mut tags = Vec::new();
        let mut index = 0;
        while let Some(offset) = lowered[index..].find("<meta") {
            let start = index + offset;
            let Some(end) = lowered[start..].find('>') else {
                break;
            };
            tags.push((start, start + end + 1));
            index = start + end + 1;
        }
        tags
    };
    assert!(check_meta_tags(&good));
    assert!(!check_meta_tags(&naive));
    assert!(!check_meta_tags(&|text| scan_mutant(
        text, false, true, true
    )));
    assert!(!check_meta_tags(&|text| scan_mutant(
        text, true, false, true
    )));
    assert!(!check_meta_tags(&|text| scan_mutant(
        text, true, true, false
    )));
}

fn check_attributes(parse: &dyn Fn(&str) -> Vec<Attribute>) -> bool {
    let samples = [
        "<meta http-equiv=\"Content-Security-Policy\" content='default-src \"none\"' data-x=abc empty=\"\" novalue flag>",
        "<meta   data-a = \"x>y\"  data-b=1 />",
        "<meta A=1 a=2>",
        "<meta content=\"a&amp;b\">",
        "<META CONTENT=x>",
        "<meta>",
        "<meta/>",
        "<meta data-x='a>b' data-y=\"c'd\">",
    ];
    for tag in samples {
        for attribute in parse(tag) {
            if attribute.name.is_empty()
                || attribute.value_start > attribute.value_end
                || attribute.value_end > tag.len()
                || !tag.is_char_boundary(attribute.value_start)
                || !tag.is_char_boundary(attribute.value_end)
                || &tag[attribute.value_start..attribute.value_end] != attribute.value.as_str()
            {
                return false;
            }
            match attribute.quote {
                '"' | '\'' => {
                    if attribute.value_start == 0
                        || attribute.value_end >= tag.len()
                        || tag.as_bytes()[attribute.value_start - 1] != attribute.quote as u8
                        || tag.as_bytes()[attribute.value_end] != attribute.quote as u8
                    {
                        return false;
                    }
                }
                '\0' => {}
                _ => return false,
            }
        }
    }
    let view = |tag: &str| -> Vec<(String, String, char)> {
        parse(tag)
            .into_iter()
            .map(|attribute| (attribute.name, attribute.value, attribute.quote))
            .collect()
    };
    let first = "<meta http-equiv=\"Content-Security-Policy\" content='default-src \"none\"' data-x=abc empty=\"\" novalue flag>";
    if view(first)
        != vec![
            (
                "http-equiv".to_string(),
                "Content-Security-Policy".to_string(),
                '"',
            ),
            (
                "content".to_string(),
                "default-src \"none\"".to_string(),
                '\'',
            ),
            ("data-x".to_string(), "abc".to_string(), '\0'),
            ("empty".to_string(), String::new(), '"'),
        ]
    {
        return false;
    }
    if view("<meta   data-a = \"x>y\"  data-b=1 />")
        != vec![
            ("data-a".to_string(), "x>y".to_string(), '"'),
            ("data-b".to_string(), "1".to_string(), '\0'),
        ]
    {
        return false;
    }
    if view("<meta A=1 a=2>")
        != vec![
            ("A".to_string(), "1".to_string(), '\0'),
            ("a".to_string(), "2".to_string(), '\0'),
        ]
    {
        return false;
    }
    if view("<meta content=\"a&amp;b\">")
        != vec![("content".to_string(), "a&amp;b".to_string(), '"')]
    {
        return false;
    }
    if view("<META CONTENT=x>") != vec![("CONTENT".to_string(), "x".to_string(), '\0')] {
        return false;
    }
    [
        "",
        "<div a=b>",
        "<metadata a=b>",
        "<meta-x a=b>",
        "<met",
        "<meta",
    ]
    .iter()
    .all(|tag| parse(tag).is_empty())
}

#[test]
fn attributes_checker_rejects_parsing_mutants() {
    let good = |tag: &str| attributes(tag);
    assert!(check_attributes(&good));

    let shifted = |tag: &str| {
        attributes(tag)
            .into_iter()
            .map(|attribute| Attribute {
                value_start: attribute.value_start.saturating_sub(1),
                ..attribute
            })
            .collect()
    };
    assert!(!check_attributes(&shifted));

    let reversed = |tag: &str| {
        let mut attributes = attributes(tag);
        attributes.reverse();
        attributes
    };
    assert!(!check_attributes(&reversed));

    let dropped = |tag: &str| {
        let mut attributes = attributes(tag);
        attributes.pop();
        attributes
    };
    assert!(!check_attributes(&dropped));

    let decoded = |tag: &str| {
        attributes(tag)
            .into_iter()
            .map(|attribute| Attribute {
                value: decode_html_entities(&attribute.value),
                ..attribute
            })
            .collect()
    };
    assert!(!check_attributes(&decoded));

    let kept = |tag: &str| {
        let mut attributes = attributes(tag);
        if tag.contains(" flag") {
            attributes.push(Attribute {
                name: "flag".to_string(),
                value: String::new(),
                value_start: 5,
                value_end: 5,
                quote: '\0',
            });
        }
        attributes
    };
    assert!(!check_attributes(&kept));

    let unguarded = |tag: &str| {
        if starts_with_ignore_case(tag, "<meta") {
            attributes(tag)
        } else if tag == "<div a=b>" {
            vec![Attribute {
                name: "a".to_string(),
                value: "b".to_string(),
                value_start: 7,
                value_end: 8,
                quote: '\0',
            }]
        } else {
            Vec::new()
        }
    };
    assert!(!check_attributes(&unguarded));
}

fn meta_policy_mutant(
    text: &str,
    case_sensitive: bool,
    trim_value: bool,
    decode_value: bool,
    absolute_ranges: bool,
    first_attribute: bool,
) -> Vec<MetaPolicyTag> {
    let mut tags = Vec::new();
    for (start, end) in meta_tags(text) {
        let tag = &text[start..end];
        let attrs = attributes(tag);
        let find = |name: &str| -> Option<&Attribute> {
            let matches = |attribute: &&Attribute| {
                if case_sensitive {
                    attribute.name == name
                } else {
                    attribute.name.eq_ignore_ascii_case(name)
                }
            };
            if first_attribute {
                attrs.iter().find(matches)
            } else {
                attrs.iter().rev().find(matches)
            }
        };
        let Some(http_equiv) = find("http-equiv") else {
            continue;
        };
        let value = if trim_value {
            http_equiv.value.trim()
        } else {
            http_equiv.value.as_str()
        };
        let matches = if case_sensitive {
            value == "Content-Security-Policy"
        } else {
            value.eq_ignore_ascii_case("content-security-policy")
        };
        if !matches {
            continue;
        }
        let Some(content) = find("content") else {
            continue;
        };
        tags.push(MetaPolicyTag {
            value_start: if absolute_ranges {
                start + content.value_start
            } else {
                content.value_start
            },
            value_end: if absolute_ranges {
                start + content.value_end
            } else {
                content.value_end
            },
            quote: content.quote,
            decoded: if decode_value {
                decode_html_entities(&content.value)
            } else {
                content.value.clone()
            },
        });
    }
    tags
}

fn check_meta_policy_tags(find: &dyn Fn(&str) -> Vec<MetaPolicyTag>) -> bool {
    let samples = [
        "<html><head><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'\"><meta http-equiv=\"refresh\" content=\"0\"><meta content=\"x\" http-equiv=\" content-security-policy \"></head></html>",
        "<script><meta http-equiv=\"Content-Security-Policy\" content=\"a\"></script><meta http-equiv='Content-Security-Policy' content='b&amp;c'>",
        "<!-- <meta http-equiv=\"Content-Security-Policy\" content=\"a\"> -->",
        "<meta http-equiv=content-security-policy content=default-src>",
        "<META HTTP-EQUIV=Content-Security-Policy CONTENT=\"a\">",
        "<meta http-equiv=\"Content-Security-Policy\" content=\"a,b\"><meta http-equiv=\"Content-Security-Policy\" content=\"c\">",
        "<meta http-equiv=content-security-policy content>",
        "<meta http-equiv=\"refresh\" http-equiv=\"Content-Security-Policy\" content=\"a\">",
        "<meta http-equiv=\"Content-Security-Policy\" http-equiv=\"refresh\" content=\"a\">",
        "<meta http-equiv=\"Content-Security-Policy\" content=\"a&amp;b\" content=\"second\">",
        "<meta content=\"a\" http-equiv=\"Content-Security-Policy\">",
        "<meta http-equiv=\"Content-Security-Policy\" content=\"\">",
    ];
    for text in samples {
        let tags = find(text);
        let mut previous_end = 0;
        for tag in &tags {
            if tag.value_start < previous_end
                || tag.value_end > text.len()
                || tag.value_start > tag.value_end
                || !text.is_char_boundary(tag.value_start)
                || !text.is_char_boundary(tag.value_end)
                || tag.decoded != decode_html_entities(&text[tag.value_start..tag.value_end])
            {
                return false;
            }
            match tag.quote {
                '"' | '\'' => {
                    if tag.value_start == 0
                        || tag.value_end >= text.len()
                        || text.as_bytes()[tag.value_start - 1] != tag.quote as u8
                        || text.as_bytes()[tag.value_end] != tag.quote as u8
                    {
                        return false;
                    }
                }
                '\0' => {}
                _ => return false,
            }
            previous_end = tag.value_end;
        }
    }
    let view = |text: &str| -> Vec<(String, char)> {
        find(text)
            .into_iter()
            .map(|tag| (tag.decoded, tag.quote))
            .collect()
    };
    let first = "<html><head><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'\"><meta http-equiv=\"refresh\" content=\"0\"><meta content=\"x\" http-equiv=\" content-security-policy \"></head></html>";
    if view(first)
        != vec![
            ("default-src 'none'".to_string(), '"'),
            ("x".to_string(), '"'),
        ]
    {
        return false;
    }
    let script = "<script><meta http-equiv=\"Content-Security-Policy\" content=\"a\"></script><meta http-equiv='Content-Security-Policy' content='b&amp;c'>";
    if view(script) != vec![("b&c".to_string(), '\'')] {
        return false;
    }
    if !view("<!-- <meta http-equiv=\"Content-Security-Policy\" content=\"a\"> -->").is_empty() {
        return false;
    }
    if view("<meta http-equiv=content-security-policy content=default-src>")
        != vec![("default-src".to_string(), '\0')]
    {
        return false;
    }
    if view("<META HTTP-EQUIV=Content-Security-Policy CONTENT=\"a\">")
        != vec![("a".to_string(), '"')]
    {
        return false;
    }
    if view("<meta http-equiv=\"Content-Security-Policy\" content=\"a,b\"><meta http-equiv=\"Content-Security-Policy\" content=\"c\">")
        != vec![("a,b".to_string(), '"'), ("c".to_string(), '"')]
    {
        return false;
    }
    if !view("<meta http-equiv=content-security-policy content>").is_empty() {
        return false;
    }
    if !view("<meta http-equiv=\"refresh\" http-equiv=\"Content-Security-Policy\" content=\"a\">")
        .is_empty()
    {
        return false;
    }
    if view("<meta http-equiv=\"Content-Security-Policy\" http-equiv=\"refresh\" content=\"a\">")
        != vec![("a".to_string(), '"')]
    {
        return false;
    }
    if view("<meta http-equiv=\"Content-Security-Policy\" content=\"a&amp;b\" content=\"second\">")
        != vec![("a&b".to_string(), '"')]
    {
        return false;
    }
    if view("<meta content=\"a\" http-equiv=\"Content-Security-Policy\">")
        != vec![("a".to_string(), '"')]
    {
        return false;
    }
    if view("<meta http-equiv=\"Content-Security-Policy\" content=\"\">")
        != vec![(String::new(), '"')]
    {
        return false;
    }
    true
}

#[test]
fn meta_policy_tags_checker_rejects_selection_mutants() {
    let good = |text: &str| meta_policy_tags(text);
    assert!(check_meta_policy_tags(&good));

    let consistent_model = |text: &str| meta_policy_mutant(text, false, true, true, true, true);
    assert!(check_meta_policy_tags(&consistent_model));

    assert!(!check_meta_policy_tags(&|text| meta_policy_mutant(
        text, true, true, true, true, true
    )));
    assert!(!check_meta_policy_tags(&|text| meta_policy_mutant(
        text, false, false, true, true, true
    )));
    assert!(!check_meta_policy_tags(&|text| meta_policy_mutant(
        text, false, true, false, true, true
    )));
    assert!(!check_meta_policy_tags(&|text| meta_policy_mutant(
        text, false, true, true, false, true
    )));
    assert!(!check_meta_policy_tags(&|text| meta_policy_mutant(
        text, false, true, true, true, false
    )));
}

fn check_decode(decode: &dyn Fn(&str) -> String) -> bool {
    let cases = [
        ("", ""),
        ("plain", "plain"),
        ("&amp;&lt;&gt;&quot;&apos;", "&<>\"'"),
        ("&AMP;&Apos;", "&'"),
        ("&#39;&#x27;&#X2F;", "''/"),
        ("a&amp;b&#65;c&#x41;d", "a&bAcAd"),
        ("&eacute;", "&eacute;"),
        ("&amp", "&amp"),
        ("&#xZZ;", "&#xZZ;"),
        ("&#xD800;", "&#xD800;"),
        ("&#x110000;", "&#x110000;"),
        ("&#;", "&#;"),
        ("&&amp;", "&&"),
        ("&amp;amp;", "&amp;"),
        ("x & y", "x & y"),
        ("é&amp;ü", "é&ü"),
        ("&#0;", "\0"),
        ("a&b", "a&b"),
    ];
    cases.iter().all(|(input, wanted)| decode(input) == *wanted)
}

#[test]
fn decode_checker_rejects_entity_mutants() {
    let good = |value: &str| decode_html_entities(value);
    assert!(check_decode(&good));
    let double = |value: &str| decode_html_entities(&decode_html_entities(value));
    assert!(!check_decode(&double));
    let no_semicolon = |value: &str| decode_html_entities(value).replace("&amp", "&");
    assert!(!check_decode(&no_semicolon));
    let extra_named = |value: &str| decode_html_entities(value).replace("&eacute;", "é");
    assert!(!check_decode(&extra_named));
    let drops_unknown = |value: &str| decode_html_entities(value).replace("&#xZZ;", "");
    assert!(!check_decode(&drops_unknown));
    let surrogate = |value: &str| decode_html_entities(value).replace("&#xD800;", "\u{FFFD}");
    assert!(!check_decode(&surrogate));
}

fn check_escape(escape: &dyn Fn(&str, char) -> String) -> bool {
    let exact = [
        ("a&b<c>d\"e'f", '"', "a&amp;b&lt;c&gt;d&quot;e'f"),
        ("a&b<c>d\"e'f", '\'', "a&amp;b&lt;c&gt;d\"e&#39;f"),
        ("", '"', ""),
        ("", '\'', ""),
        ("é ü", '"', "é ü"),
        ("&&<<>>", '\'', "&amp;&amp;&lt;&lt;&gt;&gt;"),
        ("\"'", '"', "&quot;'"),
        ("\"'", '\'', "\"&#39;"),
    ];
    if !exact
        .iter()
        .all(|(value, quote, wanted)| escape(value, *quote) == *wanted)
    {
        return false;
    }
    let safe = [
        "a&b<c>d\"e'f",
        "&amp;",
        "<meta content='x'>",
        "\"quoted\"",
        "''",
    ];
    safe.iter().all(|value| {
        ['"', '\''].iter().all(|quote| {
            let escaped = escape(value, *quote);
            !escaped.contains('<') && !escaped.contains('>') && !escaped.contains(*quote)
        })
    })
}

#[test]
fn escape_checker_rejects_escaping_mutants() {
    let good = |value: &str, quote: char| escape_attr(value, quote);
    assert!(check_escape(&good));
    let raw_gt = |value: &str, quote: char| escape_attr(value, quote).replace("&gt;", ">");
    assert!(!check_escape(&raw_gt));
    let always_double = |value: &str, _quote: char| escape_attr(value, '"');
    assert!(!check_escape(&always_double));
    let apos_entity =
        |value: &str, quote: char| escape_attr(value, quote).replace("&#39;", "&apos;");
    assert!(!check_escape(&apos_entity));
    let raw_amp = |value: &str, quote: char| escape_attr(value, quote).replace("&amp;", "&");
    assert!(!check_escape(&raw_amp));
    let swapped =
        |value: &str, quote: char| escape_attr(value, if quote == '"' { '\'' } else { '"' });
    assert!(!check_escape(&swapped));
}

fn check_round_trip(
    escape: &dyn Fn(&str, char) -> String,
    decode: &dyn Fn(&str) -> String,
) -> bool {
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
    values.iter().all(|value| {
        ['"', '\'']
            .iter()
            .all(|quote| decode(&escape(value, *quote)) == *value)
    })
}

#[test]
fn round_trip_checker_rejects_mismatched_mutants() {
    let escape = |value: &str, quote: char| escape_attr(value, quote);
    let decode = |value: &str| decode_html_entities(value);
    assert!(check_round_trip(&escape, &decode));
    let over_escaped =
        |value: &str, quote: char| escape_attr(value, quote).replace("&amp;", "&amp;amp;");
    assert!(!check_round_trip(&over_escaped, &decode));
    let decode_loses_apos = |value: &str| decode_html_entities(value).replace("&#39;", "?");
    assert!(!check_round_trip(&escape, &decode_loses_apos));
    let raw_amp_escape = |value: &str, quote: char| escape_attr(value, quote).replace("&amp;", "&");
    assert!(!check_round_trip(&raw_amp_escape, &decode));
}

fn check_insert(insert: &dyn Fn(&str, &str) -> String) -> bool {
    let cases = [
        (
            "<html><body>a</body></html>",
            "TAG",
            "<html><body>aTAG</body></html>",
        ),
        (
            "<html><body></body><body>b</body></html>",
            "TAG",
            "<html><body></body><body>bTAG</body></html>",
        ),
        ("<BODY>x</BODY>", "TAG", "<BODY>xTAG</BODY>"),
        ("<html>no body</html>", "TAG", "<html>no body</html>TAG"),
        ("", "TAG", "TAG"),
        ("é</body>ü", "T", "éT</body>ü"),
        ("</body>", "T", "T</body>"),
        ("</body></body>", "T", "</body>T</body>"),
    ];
    cases.iter().all(|(html, tag, wanted)| {
        let output = insert(html, tag);
        if output != *wanted {
            return false;
        }
        let marker = html
            .to_ascii_lowercase()
            .rfind("</body>")
            .unwrap_or(html.len());
        output.len() == html.len() + tag.len()
            && output[..marker] == html[..marker]
            && &output[marker..marker + tag.len()] == *tag
            && output[marker + tag.len()..] == html[marker..]
    })
}

#[test]
fn insert_checker_rejects_placement_mutants() {
    let good = |html: &str, tag: &str| insert_before_body_end(html, tag);
    assert!(check_insert(&good));
    let append = |html: &str, tag: &str| format!("{html}{tag}");
    assert!(!check_insert(&append));
    let first = |html: &str, tag: &str| {
        let lowered = html.to_ascii_lowercase();
        match lowered.find("</body>") {
            Some(marker) => format!("{}{tag}{}", &html[..marker], &html[marker..]),
            None => format!("{html}{tag}"),
        }
    };
    assert!(!check_insert(&first));
    let case_sensitive = |html: &str, tag: &str| match html.rfind("</body>") {
        Some(marker) => format!("{}{tag}{}", &html[..marker], &html[marker..]),
        None => format!("{html}{tag}"),
    };
    assert!(!check_insert(&case_sensitive));
    let after = |html: &str, tag: &str| {
        let lowered = html.to_ascii_lowercase();
        match lowered.rfind("</body>") {
            Some(marker) => format!("{}{tag}{}", &html[..marker + 7], &html[marker + 7..]),
            None => format!("{html}{tag}"),
        }
    };
    assert!(!check_insert(&after));
}

fn check_is_html(is_html: &dyn Fn(&str) -> bool) -> bool {
    let cases = [
        ("text/html", true),
        ("TEXT/HTML", true),
        ("text/html; charset=utf-8", true),
        ("text/html ;x", true),
        (" text/html ", true),
        ("text/html;", true),
        ("Text/Html;Charset=UTF-8", true),
        ("text/html;charset=utf-8; extra", true),
        ("", false),
        (" ", false),
        ("text/htmlx", false),
        ("text/htm", false),
        ("application/xhtml+xml", false),
        ("text/plain", false),
        ("text/htmlx; charset=utf-8", false),
        ("text / html", false),
        (";text/html", false),
    ];
    cases
        .iter()
        .all(|(value, wanted)| is_html(value) == *wanted)
}

#[test]
fn content_type_checker_rejects_predicate_mutants() {
    let good = |value: &str| is_html_content_type(value);
    assert!(check_is_html(&good));
    let contains = |value: &str| value.to_ascii_lowercase().contains("text/html");
    assert!(!check_is_html(&contains));
    let no_split = |value: &str| value.trim().eq_ignore_ascii_case("text/html");
    assert!(!check_is_html(&no_split));
    let no_trim = |value: &str| {
        value
            .split_once(';')
            .map_or(value, |(before, _)| before)
            .eq_ignore_ascii_case("text/html")
    };
    assert!(!check_is_html(&no_trim));
    let case_sensitive = |value: &str| {
        value
            .split_once(';')
            .map_or(value, |(before, _)| before)
            .trim()
            == "text/html"
    };
    assert!(!check_is_html(&case_sensitive));
    let prefix = |value: &str| value.to_ascii_lowercase().starts_with("text/html");
    assert!(!check_is_html(&prefix));
}

fn check_status(has_no_body: &dyn Fn(u16) -> bool) -> bool {
    for status in (0u16..=999).chain([1000, 1999, 65535]) {
        let wanted = (100..=199).contains(&status) || status == 204 || status == 304;
        if has_no_body(status) != wanted {
            return false;
        }
    }
    true
}

#[test]
fn status_checker_rejects_body_rule_mutants() {
    let good = |status: u16| status_has_no_body(status);
    assert!(check_status(&good));
    let only_204_and_304 = |status: u16| status == 204 || status == 304;
    assert!(!check_status(&only_204_and_304));
    let includes_205 = |status: u16| {
        (100..=199).contains(&status) || status == 204 || status == 205 || status == 304
    };
    assert!(!check_status(&includes_205));
    let open_1xx = |status: u16| (100..=200).contains(&status) || status == 204 || status == 304;
    assert!(!check_status(&open_1xx));
    let skips_304 = |status: u16| (100..=199).contains(&status) || status == 204;
    assert!(!check_status(&skips_304));
}

fn check_content_length(within: &dyn Fn(&str) -> bool) -> bool {
    let cases = [
        ("0", true),
        ("1", true),
        ("123", true),
        ("8388607", true),
        ("8388608", true),
        ("", false),
        ("abc", false),
        ("-1", false),
        ("1.5", false),
        (" 100", false),
        ("100 ", false),
        ("8388609", false),
        ("999999999999999999999999", false),
        ("0x10", false),
    ];
    if !cases.iter().all(|(value, wanted)| within(value) == *wanted) {
        return false;
    }
    let boundary = MAX_HTML_BYTES.to_string();
    let over = (MAX_HTML_BYTES + 1).to_string();
    within(&boundary)
        && !within(&over)
        && !within("+")
        && within("+100")
            == "+100"
                .parse::<usize>()
                .is_ok_and(|length| length <= MAX_HTML_BYTES)
}

#[test]
fn length_checker_rejects_limit_mutants() {
    let good = |value: &str| content_length_within_limit(value);
    assert!(check_content_length(&good));
    let ignores_limit = |value: &str| value.parse::<usize>().is_ok();
    assert!(!check_content_length(&ignores_limit));
    let strict_limit = |value: &str| {
        value
            .parse::<usize>()
            .is_ok_and(|length| length < MAX_HTML_BYTES)
    };
    assert!(!check_content_length(&strict_limit));
    let accepts_plus_one = |value: &str| {
        value
            .parse::<usize>()
            .is_ok_and(|length| length <= MAX_HTML_BYTES + 1)
    };
    assert!(!check_content_length(&accepts_plus_one));
    let trimmed = |value: &str| {
        value
            .trim()
            .parse::<usize>()
            .is_ok_and(|length| length <= MAX_HTML_BYTES)
    };
    assert!(!check_content_length(&trimmed));
    let accepts_any_nonempty = |value: &str| !value.is_empty();
    assert!(!check_content_length(&accepts_any_nonempty));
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

fn check_response_eligible(eligible: &dyn Fn(&ResponseFacts<'_>) -> bool) -> bool {
    let base = facts(Some("text/html; charset=utf-8"), Some("123"), 200, false);
    if !eligible(&base) {
        return false;
    }
    let cases: [(ResponseFacts<'_>, bool); 26] = [
        (base, true),
        (facts(Some("TEXT/HTML"), Some("0"), 200, false), true),
        (
            facts(Some("text/html ; charset=x"), Some("8388608"), 500, false),
            true,
        ),
        (facts(Some("text/html"), Some("1"), 205, false), true),
        (facts(Some("text/html"), Some("1"), 404, false), true),
        (facts(None, Some("123"), 200, false), false),
        (
            facts(Some("application/json"), Some("123"), 200, false),
            false,
        ),
        (facts(Some("text/htmlx"), Some("123"), 200, false), false),
        (
            facts(Some("application/xhtml+xml"), Some("123"), 200, false),
            false,
        ),
        (facts(Some("text/html"), None, 200, false), true),
        (facts(Some("text/html"), Some(""), 200, false), true),
        (facts(Some("text/html"), Some("abc"), 200, false), true),
        (facts(Some("text/html"), Some("8388609"), 200, false), false),
        (facts(Some("text/html"), Some("123"), 100, false), false),
        (facts(Some("text/html"), Some("123"), 199, false), false),
        (facts(Some("text/html"), Some("123"), 204, false), false),
        (facts(Some("text/html"), Some("123"), 304, false), false),
        (facts(Some("text/html"), Some("123"), 200, true), false),
        (facts(None, None, 204, true), false),
        (facts(Some("text/html"), Some("123"), 0, false), true),
        (facts(Some("text/html"), Some("123"), 999, false), true),
        (
            facts(Some(" text/HTML ;x"), Some("8388608"), 201, false),
            true,
        ),
        (facts(Some("text/html"), Some("-1"), 200, false), true),
        (facts(Some(""), Some("123"), 200, false), false),
        (
            ResponseFacts {
                max_html_bytes: 10,
                ..facts(Some("text/html"), Some("10"), 200, false)
            },
            true,
        ),
        (
            ResponseFacts {
                max_html_bytes: 10,
                ..facts(Some("text/html"), Some("11"), 200, false)
            },
            false,
        ),
    ];
    cases
        .iter()
        .all(|(input, wanted)| eligible(input) == *wanted)
}

#[test]
fn eligibility_checker_rejects_guard_mutants() {
    let good = |facts: &ResponseFacts<'_>| response_eligible(facts);
    assert!(check_response_eligible(&good));

    let ignores_encoding = |facts: &ResponseFacts<'_>| {
        response_eligible(&ResponseFacts {
            has_content_encoding: false,
            ..*facts
        })
    };
    assert!(!check_response_eligible(&ignores_encoding));

    let ignores_status = |facts: &ResponseFacts<'_>| {
        if status_has_no_body(facts.status) {
            response_eligible(&ResponseFacts {
                status: 200,
                ..*facts
            })
        } else {
            response_eligible(facts)
        }
    };
    assert!(!check_response_eligible(&ignores_status));

    let rejects_missing_length = |facts: &ResponseFacts<'_>| {
        if facts.content_length.is_none() {
            false
        } else {
            response_eligible(facts)
        }
    };
    assert!(!check_response_eligible(&rejects_missing_length));

    let ignores_configured_max = |facts: &ResponseFacts<'_>| {
        response_eligible(&ResponseFacts {
            max_html_bytes: MAX_HTML_BYTES,
            ..*facts
        })
    };
    assert!(!check_response_eligible(&ignores_configured_max));

    let accepts_oversize = |facts: &ResponseFacts<'_>| {
        if facts.content_length == Some("8388609") {
            response_eligible(&ResponseFacts {
                content_length: Some("1"),
                ..*facts
            })
        } else {
            response_eligible(facts)
        }
    };
    assert!(!check_response_eligible(&accepts_oversize));

    let drops_semicolon = |facts: &ResponseFacts<'_>| {
        let content_type = facts.content_type.filter(|value| !value.contains(';'));
        response_eligible(&ResponseFacts {
            content_type,
            ..*facts
        })
    };
    assert!(!check_response_eligible(&drops_semicolon));

    let ignores_304 = |facts: &ResponseFacts<'_>| {
        response_eligible(&ResponseFacts {
            status: if facts.status == 304 {
                200
            } else {
                facts.status
            },
            ..*facts
        })
    };
    assert!(!check_response_eligible(&ignores_304));
}
