//! Pure HTML scanning and response eligibility for the hot-reload live refresh.
//!
//! This crate holds the non-CSP half of `hotreload-axum`'s response rewrite:
//!
//! - [`meta_tags`], [`attributes`] and [`meta_policy_tags`] find
//!   `<meta http-equiv="Content-Security-Policy" ...>` elements by walking
//!   tags, not raw text. A `<meta>` inside an attribute value, a comment, or a
//!   `script`, `style`, `title` or `textarea` element is not an element and is
//!   never reported.
//! - [`decode_html_entities`] and [`escape_attr`] convert between HTML
//!   attribute text and decoded policy text.
//! - [`insert_before_body_end`] places the injected client tag before the last
//!   closing `</body>` tag, or at the end of the document when there is none.
//! - [`response_eligible`] is the response guard: an HTML `Content-Type`, a
//!   status that can carry a body, no `Content-Encoding`, and either no
//!   `Content-Length` (a chunked body, read up to the caller's cap) or a
//!   `Content-Length` that is at most `max_html_bytes`.
//!
//! The crate uses the contract structure borrowed from Rattle (Requires,
//! Ensures, Panics, Effects, Termination) without a Rattle or AnTT dependency.
//! Every public function is total and panic-free, with no I/O, clocks, locks or
//! global state. Bounded proofs live in `verification/kani/src/html_proofs.rs`;
//! contract-mutation tests live in `tests/contract_mutations.rs`.
//!
//! # Model
//!
//! A document is a UTF-8 string. Byte positions are always character
//! boundaries: every delimiter the scanner looks for (`<`, `>`, quotes,
//! whitespace, `=`, `/`) is ASCII. [`meta_tags`] yields non-overlapping
//! `[start, end)` ranges in document order. [`attributes`] yields attribute
//! names, raw values and byte ranges relative to one tag. [`meta_policy_tags`]
//! yields the decoded `content` value and its absolute range for each meta
//! policy element.

/// Maximum HTML body the live-refresh layer will read and rewrite: 8 MiB.
pub const MAX_HTML_BYTES: usize = 8 * 1024 * 1024;

/// One attribute of a `<meta ...>` tag.
///
/// `value_start..value_end` is the byte range of the raw attribute value
/// inside the tag string passed to [`attributes`]; it excludes the quotes.
/// `quote` is `'"'` or `'\''` for a quoted value, or `'\0'` for an unquoted
/// value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    /// The attribute name as written.
    pub name: String,
    /// The raw attribute value as written, without quotes or entity decoding.
    pub value: String,
    /// Byte offset of the first byte of the value inside the tag.
    pub value_start: usize,
    /// Byte offset one past the last byte of the value inside the tag.
    pub value_end: usize,
    /// The quote character around the value, or `'\0'` for an unquoted value.
    pub quote: char,
}

/// One `<meta http-equiv="Content-Security-Policy" content="...">` element.
///
/// `value_start..value_end` is the absolute byte range of the raw `content`
/// attribute value in the document, excluding quotes. `quote` is the quote
/// character around it, or `'\0'` for an unquoted value. `decoded` is
/// [`decode_html_entities`] applied to the raw value, ready to be parsed as a
/// policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaPolicyTag {
    /// Byte offset of the first byte of the raw value in the document.
    pub value_start: usize,
    /// Byte offset one past the last byte of the raw value in the document.
    pub value_end: usize,
    /// The quote character around the value, or `'\0'` for an unquoted value.
    pub quote: char,
    /// The decoded `content` value.
    pub decoded: String,
}

/// Response facts that decide whether the body may be read and rewritten.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResponseFacts<'a> {
    /// The `Content-Type` value as UTF-8 text, or `None` when absent or not
    /// UTF-8.
    pub content_type: Option<&'a str>,
    /// The `Content-Length` value as UTF-8 text, or `None` when absent or not
    /// UTF-8.
    pub content_length: Option<&'a str>,
    /// The HTTP status code.
    pub status: u16,
    /// Whether a `Content-Encoding` header is present (with any value).
    pub has_content_encoding: bool,
    /// The largest HTML body the caller will read and rewrite, in bytes.
    pub max_html_bytes: usize,
}

/// Find every `<meta ...>` tag in the document.
///
/// The scanner walks tags, not raw text. It skips HTML comments, quoted
/// attribute values and the raw-text elements `script`, `style`, `title` and
/// `textarea` (to the end of the element or document). A tag name is compared
/// ASCII case-insensitively.
///
/// # Requires
/// None.
///
/// # Ensures
/// Returns byte ranges `(start, end)` in document order. For each range:
/// `start < end <= text.len()`, both ends are UTF-8 character boundaries,
/// `&text[start..end]` starts with `<meta` (ASCII case-insensitive) and ends
/// with `>`, and the ranges do not overlap. No `<meta` text inside a comment,
/// a quoted attribute value or a raw-text element is reported. An unclosed
/// comment or tag ends the scan without a partial range. An unclosed raw-text
/// element skips to the end of the document.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Allocates the result and a lowercase copy of `text`.
///
/// # Termination
/// The scan index strictly increases after each tag or skipped region and
/// never passes `text.len()`.
pub fn meta_tags(text: &str) -> Vec<(usize, usize)> {
    let lowered = text.to_ascii_lowercase();
    let bytes = lowered.as_bytes();
    let mut tags = Vec::new();
    let mut index = 0;
    while let Some(offset) = lowered[index..].find('<') {
        index += offset;
        if lowered[index..].starts_with("<!--") {
            match lowered[index + 4..].find("-->") {
                Some(end) => index += 4 + end + 3,
                None => break,
            }
            continue;
        }
        let Some(end) = tag_end(bytes, index) else {
            break;
        };
        let name_start = index + 1;
        let mut name_end = name_start;
        while name_end < end && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'-')
        {
            name_end += 1;
        }
        let name = &lowered[name_start..name_end];
        if matches!(name, "script" | "style" | "title" | "textarea") {
            index = raw_element_end(&lowered, index, name);
            continue;
        }
        if name == "meta" {
            tags.push((index, end + 1));
        }
        index = end + 1;
    }
    tags
}

/// The index of the `>` that ends the tag at `start`, ignoring a `>` inside a
/// quoted attribute value.
fn tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut quote = None;
    let mut index = start + 1;
    while index < bytes.len() {
        match quote {
            Some(open) if bytes[index] == open => quote = None,
            Some(_) => {}
            None => match bytes[index] {
                b'"' | b'\'' => quote = Some(bytes[index]),
                b'>' => return Some(index),
                _ => {}
            },
        }
        index += 1;
    }
    None
}

/// Skip a raw-text element, including its closing tag. An unclosed element runs
/// to the end of the document, as it does in a browser.
fn raw_element_end(lowered: &str, start: usize, name: &str) -> usize {
    let close = format!("</{name}");
    let found = lowered[start..]
        .find(&close)
        .map(|offset| start + offset)
        .unwrap_or(lowered.len());
    let mut end = found + close.len();
    while end < lowered.len() && lowered.as_bytes()[end] != b'>' {
        end += 1;
    }
    (end + 1).min(lowered.len())
}

/// Read the attributes of one `<meta ...>` tag.
///
/// A `tag` returned by [`meta_tags`] starts with `<meta` (ASCII
/// case-insensitive) followed by a byte that is not a name character. For any
/// other input, including a string that starts with a longer name such as
/// `<metadata`, this function returns an empty list.
///
/// # Requires
/// None.
///
/// # Ensures
/// Returns each attribute in source order. Attribute names and raw values are
/// returned as written. For each attribute, `value_start <= value_end <=
/// tag.len()`, both positions are UTF-8 character boundaries of `tag`,
/// `value == tag[value_start..value_end]`, and `quote` is the delimiting
/// quote or `'\0'` for an unquoted value. When a quoted value is terminated
/// inside `tag`, the byte before `value_start` and the byte at `value_end` are
/// the quote character; an unterminated quoted value ends at `tag.len()`. A
/// name without `=` is skipped; duplicate names are all returned.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Allocates one name and one value string per attribute.
///
/// # Termination
/// The cursor strictly advances on every loop pass and never passes
/// `tag.len()`.
pub fn attributes(tag: &str) -> Vec<Attribute> {
    if tag.len() < 5
        || !tag.as_bytes()[..5].eq_ignore_ascii_case(b"<meta")
        || tag
            .as_bytes()
            .get(5)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
    {
        return Vec::new();
    }
    let bytes = tag.as_bytes();
    let mut attributes = Vec::new();
    let mut index = 5;
    while index < bytes.len() {
        while index < bytes.len() && (bytes[index].is_ascii_whitespace() || bytes[index] == b'/') {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] == b'>' {
            break;
        }
        let name_start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && !matches!(bytes[index], b'=' | b'>' | b'/')
        {
            index += 1;
        }
        let name = tag[name_start..index].to_string();
        if name.is_empty() {
            index += 1;
            continue;
        }
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != b'=' {
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let (value_start, value_end, quote) = match bytes[index] {
            b'"' | b'\'' => {
                let quote = bytes[index] as char;
                index += 1;
                let start = index;
                while index < bytes.len() && bytes[index] != quote as u8 {
                    index += 1;
                }
                let end = index;
                if index < bytes.len() {
                    index += 1;
                }
                (start, end, quote)
            }
            _ => {
                let start = index;
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && bytes[index] != b'>'
                {
                    index += 1;
                }
                (start, index, '\0')
            }
        };
        attributes.push(Attribute {
            name,
            value: tag[value_start..value_end].to_string(),
            value_start,
            value_end,
            quote,
        });
    }
    attributes
}

/// Find every meta Content-Security-Policy element and decode its value.
///
/// A meta element counts when its first `http-equiv` attribute has a value
/// that equals `content-security-policy` ASCII case-insensitively after
/// trimming whitespace, and it has a `content` attribute. Attribute names are
/// matched ASCII case-insensitively.
///
/// # Requires
/// None.
///
/// # Ensures
/// Returns one [`MetaPolicyTag`] per matching element, in document order.
/// Each tag's `value_start..value_end` is the absolute byte range of the raw
/// `content` value in `text` (excluding quotes), both positions are UTF-8
/// character boundaries of `text`, `value_end <= text.len()`, and `decoded ==
/// decode_html_entities(&text[value_start..value_end])`. Meta elements inside
/// comments, attribute values or raw-text elements are not returned. This
/// function does not parse the policy text, so one unparsable policy does not
/// hide another tag; the caller decides.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Allocates one decoded value per matching element.
///
/// # Termination
/// One pass over the tags from [`meta_tags`] and one attribute list per tag.
pub fn meta_policy_tags(text: &str) -> Vec<MetaPolicyTag> {
    let mut tags = Vec::new();
    for (start, end) in meta_tags(text) {
        let tag = &text[start..end];
        let attributes = attributes(tag);
        let Some(http_equiv) = attributes
            .iter()
            .find(|attribute| attribute.name.eq_ignore_ascii_case("http-equiv"))
        else {
            continue;
        };
        if !http_equiv
            .value
            .trim()
            .eq_ignore_ascii_case("content-security-policy")
        {
            continue;
        }
        let Some(content) = attributes
            .iter()
            .find(|attribute| attribute.name.eq_ignore_ascii_case("content"))
        else {
            continue;
        };
        tags.push(MetaPolicyTag {
            value_start: start + content.value_start,
            value_end: start + content.value_end,
            quote: content.quote,
            decoded: decode_html_entities(&content.value),
        });
    }
    tags
}

/// Decode the character references HTML permits in an attribute value.
///
/// Recognizes `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;` (ASCII
/// case-insensitive) and decimal `&#NNN;` and hexadecimal `&#xHHH;` /
/// `&#XHHH;` references that name a Unicode scalar value. Any other `&` or
/// unknown reference is kept literally.
///
/// # Requires
/// None.
///
/// # Ensures
/// For each reference above, returns the decoded character; leaves every other
/// character unchanged. A reference with no `;`, an unknown name, an empty or
/// invalid number, a number outside the Unicode scalar range or a surrogate
/// is not consumed: its `&` stays in the output and scanning resumes after it.
/// `decode_html_entities(&escape_attr(value, quote)) == value` for `quote` in
/// `{'"', '\''}` and every `value`.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Allocates the decoded string.
///
/// # Termination
/// Each loop pass consumes at least the `&` it found.
pub fn decode_html_entities(value: &str) -> String {
    let mut decoded = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(amp) = rest.find('&') {
        decoded.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semicolon) = after.find(';') else {
            decoded.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semicolon];
        let character = match entity.to_ascii_lowercase().as_str() {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix('#')
                .and_then(|number| {
                    if let Some(hex) = number
                        .strip_prefix('x')
                        .or_else(|| number.strip_prefix('X'))
                    {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        number.parse::<u32>().ok()
                    }
                })
                .and_then(char::from_u32),
        };
        if let Some(character) = character {
            decoded.push(character);
            rest = &after[semicolon + 1..];
        } else {
            decoded.push('&');
            rest = after;
        }
    }
    decoded.push_str(rest);
    decoded
}

/// Escape `value` for use inside a quoted HTML attribute.
///
/// # Requires
/// `quote` is `'"'` or `'\''`: the quote that delimits the attribute.
///
/// # Ensures
/// Returns `value` with `&`, `<` and `>` replaced by `&amp;`, `&lt;` and
/// `&gt;`, and every `"` replaced by `&quot;` when `quote` is `'"'`, or every
/// `'` replaced by `&#39;` when `quote` is `'\''`. The result contains no
/// `<`, `>` or `quote` character. The other quote character stays as written.
/// `decode_html_entities(&escape_attr(value, quote)) == value`.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Allocates the escaped string.
///
/// # Termination
/// One pass over `value.chars()`.
pub fn escape_attr(value: &str, quote: char) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' if quote == '"' => escaped.push_str("&quot;"),
            '\'' if quote == '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// Insert `tag` just before the last closing `</body>` tag.
///
/// # Requires
/// None.
///
/// # Ensures
/// Finds the last occurrence of `</body>` in `html` compared ASCII
/// case-insensitively. If found at byte position `p`, returns `html[..p] +
/// tag + html[p..]`; otherwise returns `html + tag`. The result has length
/// `html.len() + tag.len()`, and removing the inserted `tag` at position `p`
/// (or at the end) yields `html` unchanged.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Allocates the result and a lowercase copy of `html`.
///
/// # Termination
/// One case-folded scan and one copy of both inputs.
pub fn insert_before_body_end(html: &str, tag: &str) -> String {
    let lowered = html.to_ascii_lowercase();
    let marker = lowered.rfind("</body>").unwrap_or(html.len());
    let mut output = String::with_capacity(html.len() + tag.len());
    output.push_str(&html[..marker]);
    output.push_str(tag);
    output.push_str(&html[marker..]);
    output
}

/// Whether a `Content-Type` header value names HTML.
///
/// # Requires
/// None.
///
/// # Ensures
/// Takes the text before the first `;`, trims whitespace from both ends, and
/// compares it ASCII case-insensitively with `text/html`. So `text/html`,
/// `Text/HTML; charset=utf-8` and ` text/html ; ...` are true; `text/htmlx`,
/// `application/xhtml+xml` and the empty string are false.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Pure predicate.
///
/// # Termination
/// One split and comparison over `content_type`.
pub fn is_html_content_type(content_type: &str) -> bool {
    let media_type = content_type
        .split_once(';')
        .map_or(content_type, |(before, _)| before);
    media_type.trim().eq_ignore_ascii_case("text/html")
}

/// Whether an HTTP status code forbids a response body.
///
/// # Requires
/// None.
///
/// # Ensures
/// Returns `true` for 1xx (`100..=199`), `204` and `304`; returns `false` for
/// every other code, including `200`, `205` and codes outside `100..=599`.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Pure predicate.
///
/// # Termination
/// Two integer comparisons.
pub fn status_has_no_body(status: u16) -> bool {
    (100..=199).contains(&status) || status == 204 || status == 304
}

/// Whether a `Content-Length` value is readable and within [`MAX_HTML_BYTES`].
///
/// # Requires
/// None.
///
/// # Ensures
/// Returns `content_length.parse::<usize>().is_ok_and(|length| length <=
/// MAX_HTML_BYTES)`. A missing, empty, non-numeric or too-large value is
/// refused. `0` is accepted (an empty body is handled later by the caller).
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Pure predicate.
///
/// # Termination
/// One decimal parse over `content_length`.
pub fn content_length_within_limit(content_length: &str) -> bool {
    content_length
        .parse::<usize>()
        .is_ok_and(|length| length <= MAX_HTML_BYTES)
}

/// Whether the live-refresh layer may read and rewrite a response body.
///
/// # Requires
/// None.
///
/// # Ensures
/// Returns `true` if and only if all of these hold:
/// - `facts.content_type` is `Some` and [`is_html_content_type`] accepts it;
/// - [`status_has_no_body`] is false for `facts.status`;
/// - `facts.has_content_encoding` is false;
/// - when `facts.content_length` is `Some(raw)` and `raw` parses as a
///   `usize`, that length is at most `facts.max_html_bytes`.
///
/// A missing or non-numeric `Content-Length` is treated as unknown (chunked)
/// and accepted: the caller reads the body with its own byte limit. A parsed
/// length over `max_html_bytes` is refused. An empty body is not decided here.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Pure predicate.
///
/// # Termination
/// Bounded checks on five fields.
pub fn response_eligible(facts: &ResponseFacts<'_>) -> bool {
    if facts.has_content_encoding
        || status_has_no_body(facts.status)
        || !facts.content_type.is_some_and(is_html_content_type)
    {
        return false;
    }
    match facts.content_length {
        None => true,
        Some(raw) => raw
            .parse::<usize>()
            .ok()
            .is_none_or(|length| length <= facts.max_html_bytes),
    }
}
