//! Bounded Kani proofs for the pure hot-reload HTML helpers.
//!
//! The harnesses cover the meta-tag scanner, attribute ranges, the
//! escape/decode round trip, body-end insertion and the response guard on
//! small bounded inputs. HTTP parsing, CSP policy parsing, SHA-256 and the
//! response body transport stay outside Kani.

use hotreload_html::{
    attributes, content_length_within_limit, decode_html_entities, escape_attr,
    insert_before_body_end, is_html_content_type, meta_policy_tags, meta_tags, response_eligible,
    status_has_no_body, ResponseFacts, MAX_HTML_BYTES,
};

const DOC_FRAGMENTS: [&str; 12] = [
    "<meta>",
    "<META b=1>",
    "<!--",
    "-->",
    "<script>",
    "</script>",
    "<style>",
    "</style>",
    "<title>",
    "</title>",
    "<textarea>",
    "</textarea>",
];

const POLICY_TAGS: [&str; 5] = [
    "<meta http-equiv=\"Content-Security-Policy\" content=\"a\">",
    "<meta content='b&amp;c' http-equiv=' content-security-policy '>",
    "<meta http-equiv=\"Content-Security-Policy\">",
    "<meta http-equiv=\"refresh\" content=\"0\">",
    "<meta content=\"x\">",
];

const ATTRIBUTE_ALPHABET: [char; 12] =
    [' ', '=', '"', '\'', '/', '>', 'a', 'b', 'c', '&', ';', 'é'];

const VALUE_ALPHABET: [char; 12] = ['&', '<', '>', '"', '\'', 'a', 'm', 'p', '#', 'x', '1', ';'];

const TYPE_ALPHABET: [char; 14] = [
    't', 'e', 'x', 'T', '/', 'h', 'm', 'l', ';', ' ', 'j', 's', 'o', 'n',
];

const LENGTH_ALPHABET: [char; 10] = ['0', '1', '8', '3', '4', '9', '+', '-', 'a', ' '];

fn any_string(alphabet: &[char], max_len: u8) -> String {
    let len = (kani::any::<u8>() % (max_len + 1)) as usize;
    let mut text = String::new();
    for _ in 0..len {
        let pick = (kani::any::<u8>() as usize) % alphabet.len();
        text.push(alphabet[pick]);
    }
    text
}

/// Every range returned by `meta_tags` is a non-overlapping, ordered `<meta`
/// tag range with character-boundary ends inside the document.
///
/// Bounded to 1-2 fragments from the 12 fixed spellings so the scan stays small.
#[kani::proof]
#[kani::unwind(64)]
fn meta_tags_fragment_ranges_are_ordered_meta_tags() {
    let count = 1 + (kani::any::<u8>() % 2) as usize;
    let mut text = String::new();
    for _ in 0..count {
        let pick = (kani::any::<u8>() as usize) % DOC_FRAGMENTS.len();
        text.push_str(DOC_FRAGMENTS[pick]);
    }
    let tags = meta_tags(&text);
    let mut previous_end = 0;
    for (start, end) in tags {
        assert!(start < end);
        assert!(end <= text.len());
        assert!(start >= previous_end);
        assert!(text.is_char_boundary(start));
        assert!(text.is_char_boundary(end));
        let tag = &text[start..end];
        assert!(tag.len() >= 5);
        assert!(tag.as_bytes()[..5].eq_ignore_ascii_case(b"<meta"));
        assert!(tag.ends_with('>'));
        previous_end = end;
    }
    if text.as_str() == "<script><meta>" {
        assert!(meta_tags(&text).is_empty());
    }
}

/// Each candidate meta policy tag yields at most one result; its value range
/// is in bounds, on character boundaries, and decodes to the same text.
///
/// Bounded to 5 fixed spellings from 6 and a 64-step unwind.
#[kani::proof]
#[kani::unwind(64)]
fn meta_policy_tags_are_in_bounds_and_decoded() {
    let index = (kani::any::<u8>() as usize) % POLICY_TAGS.len();
    let text = POLICY_TAGS[index];
    let tags = meta_policy_tags(text);
    assert!(tags.len() <= 1);
    for tag in &tags {
        assert!(tag.value_start <= tag.value_end);
        assert!(tag.value_end <= text.len());
        assert!(text.is_char_boundary(tag.value_start));
        assert!(text.is_char_boundary(tag.value_end));
        assert_eq!(
            tag.decoded,
            decode_html_entities(&text[tag.value_start..tag.value_end])
        );
        match tag.quote {
            '"' | '\'' => {
                assert!(tag.value_start > 0);
                assert_eq!(text.as_bytes()[tag.value_start - 1], tag.quote as u8);
                assert!(tag.value_end < text.len());
                assert_eq!(text.as_bytes()[tag.value_end], tag.quote as u8);
            }
            '\0' => {}
            _ => panic!("unexpected quote"),
        }
    }
    if index < 3 {
        assert_eq!(tags.len(), 1);
    } else {
        assert!(tags.is_empty());
    }
}

/// Attribute ranges stay inside the tag, on character boundaries, and the
/// quoted ranges point at the delimiters that were present.
///
/// Bounded to at most 4 attribute characters after `<meta` and a 48-step unwind.
#[kani::proof]
#[kani::unwind(48)]
fn attributes_stay_in_bounds() {
    let mut tag = String::from("<meta");
    let len = (kani::any::<u8>() % 5) as usize;
    for _ in 0..len {
        let pick = (kani::any::<u8>() as usize) % ATTRIBUTE_ALPHABET.len();
        tag.push(ATTRIBUTE_ALPHABET[pick]);
    }
    tag.push('>');
    for attribute in attributes(&tag) {
        assert!(!attribute.name.is_empty());
        assert!(attribute.value_start <= attribute.value_end);
        assert!(attribute.value_end <= tag.len());
        assert!(tag.is_char_boundary(attribute.value_start));
        assert!(tag.is_char_boundary(attribute.value_end));
        assert_eq!(
            &tag[attribute.value_start..attribute.value_end],
            attribute.value.as_str()
        );
        match attribute.quote {
            '"' | '\'' => {
                assert!(attribute.value_start > 0);
                assert_eq!(
                    tag.as_bytes()[attribute.value_start - 1],
                    attribute.quote as u8
                );
                if attribute.value_end < tag.len() {
                    assert_eq!(tag.as_bytes()[attribute.value_end], attribute.quote as u8);
                } else {
                    assert_eq!(attribute.value_end, tag.len());
                }
            }
            '\0' => {}
            _ => panic!("unexpected quote"),
        }
    }
    assert!(attributes("<div a=b>").is_empty());
}

/// Escaping then decoding returns the original value; the escaped text has no
/// `<`, `>` or active quote.
///
/// Bounded to at most 3 characters from the value alphabet and a 48-step unwind.
#[kani::proof]
#[kani::unwind(48)]
fn escape_and_decode_round_trip() {
    let len = (kani::any::<u8>() % 4) as usize;
    let mut value = String::new();
    for _ in 0..len {
        let pick = (kani::any::<u8>() as usize) % VALUE_ALPHABET.len();
        value.push(VALUE_ALPHABET[pick]);
    }
    let quote = if kani::any::<bool>() { '"' } else { '\'' };
    let escaped = escape_attr(&value, quote);
    assert!(!escaped.contains('<'));
    assert!(!escaped.contains('>'));
    assert!(!escaped.contains(quote));
    assert_eq!(decode_html_entities(&escaped), value);
}

/// Inserting the client tag keeps every byte of the document and places the
/// tag before the last closing `</body>` or at the end.
///
/// Bounded to 0-2 fragments from 6 fixed spellings instead of up to 8 arbitrary
/// characters, so the `</body>` branch stays covered with fewer paths.
#[kani::proof]
#[kani::unwind(48)]
fn insert_before_body_end_preserves_html() {
    const BODY_FRAGMENTS: [&str; 6] = ["</body>", "</BODY>", "<body>", "<div>", "x", " "];
    let count = (kani::any::<u8>() % 3) as usize;
    let mut html = String::new();
    for _ in 0..count {
        let pick = (kani::any::<u8>() as usize) % BODY_FRAGMENTS.len();
        html.push_str(BODY_FRAGMENTS[pick]);
    }
    let tag = "<script src=\"/__hotreload.js\" defer></script>";
    let output = insert_before_body_end(&html, tag);
    assert_eq!(output.len(), html.len() + tag.len());
    let marker = html
        .to_ascii_lowercase()
        .rfind("</body>")
        .unwrap_or(html.len());
    assert!(html.is_char_boundary(marker));
    assert_eq!(&output[..marker], &html[..marker]);
    assert_eq!(&output[marker..marker + tag.len()], tag);
    assert_eq!(&output[marker + tag.len()..], &html[marker..]);
    if marker == html.len() {
        assert!(output.ends_with(tag));
    } else {
        assert!(output[marker + tag.len()..]
            .to_ascii_lowercase()
            .starts_with("</body>"));
    }
}

/// Response eligibility holds exactly when every guard holds, and the length
/// and status helpers match their stated rules.
///
/// Bounded to a 4-character content type, a 3-character content length and a
/// 48-step unwind.
#[kani::proof]
#[kani::unwind(48)]
fn response_eligibility_matches_each_guard() {
    let status: u16 = kani::any();
    assert_eq!(
        status_has_no_body(status),
        (100..=199).contains(&status) || status == 204 || status == 304
    );

    let content_type = if kani::any::<bool>() {
        Some(any_string(&TYPE_ALPHABET, 4))
    } else {
        None
    };
    let content_length = if kani::any::<bool>() {
        Some(any_string(&LENGTH_ALPHABET, 3))
    } else {
        None
    };
    let has_content_encoding: bool = kani::any();
    let facts = ResponseFacts {
        content_type: content_type.as_deref(),
        content_length: content_length.as_deref(),
        status,
        has_content_encoding,
        max_html_bytes: MAX_HTML_BYTES,
    };

    if let Some(value) = facts.content_type {
        let media_type = value.split_once(';').map_or(value, |(before, _)| before);
        assert_eq!(
            is_html_content_type(value),
            media_type.trim().eq_ignore_ascii_case("text/html")
        );
    }
    if let Some(raw) = facts.content_length {
        assert_eq!(
            content_length_within_limit(raw),
            raw.parse::<usize>()
                .is_ok_and(|length| length <= MAX_HTML_BYTES)
        );
    }

    let html = facts.content_type.is_some_and(is_html_content_type);
    let length_ok = facts.content_length.is_none_or(|raw| {
        raw.parse::<usize>()
            .ok()
            .is_none_or(|length| length <= MAX_HTML_BYTES)
    });
    let expected = !has_content_encoding && !status_has_no_body(status) && html && length_ok;
    assert_eq!(response_eligible(&facts), expected);
    if response_eligible(&facts) {
        assert!(!has_content_encoding);
        assert!(!status_has_no_body(status));
        assert!(html);
        assert!(length_ok);
    }
}
