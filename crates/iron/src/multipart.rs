//! `multipart/form-data` request bodies.
//!
//! A form with a file input submits `multipart/form-data`, not
//! `application/x-www-form-urlencoded`. The body is a sequence of parts, each
//! with its own headers and an arbitrary byte payload:
//!
//! ```text
//! --Boundary
//! Content-Disposition: form-data; name="post[title]"
//!
//! Hello
//! --Boundary
//! Content-Disposition: form-data; name="post[cover]"; filename="cover.png"
//! Content-Type: image/png
//!
//! <bytes>
//! --Boundary--
//! ```
//!
//! Text parts become params, so a controller reads them exactly as it reads a
//! URL-encoded form. File parts (`filename` present and non-empty) are **not**
//! params: [`Params`](crate::Params) holds strings, and a file is bytes.
//! Read those with [`MultipartForm::file`] and hand them to
//! `iron-storage`'s `Blob::new`/`attach_one`.
//!
//! Parsing is byte-oriented and needs no dependency. Two limits are stated
//! rather than guessed at:
//!
//! - A part's data ends at the first `\r\n--boundary`, which is what the
//!   framing rule says. Data that contains that exact sequence is truncated —
//!   a client must choose a boundary absent from its payload, as browsers do.
//! - `filename*=` (RFC 5987's encoded form) is not decoded; browsers send
//!   `filename=` for form parts, which is what this reads.

use crate::error::{Error, Result};
use crate::http::Request;
use crate::params::Params;

/// The largest number of parts a single form may contain.
///
/// A form is a handful of fields; a body claiming thousands of parts is
/// either broken or hostile, and the cap is what keeps a small body from
/// turning into a large allocation of empty `Vec`s.
///
/// # Examples
///
/// ```
/// use iron::multipart::MAX_PARTS;
///
/// assert_eq!(MAX_PARTS, 1024);
/// ```
pub const MAX_PARTS: usize = 1024;

/// The longest boundary parameter RFC 2046 allows, in bytes.
///
/// The limit covers the parameter itself, not the `--` that precedes it in the
/// body, and a longer one is rejected rather than truncated.
const MAX_BOUNDARY: usize = 70;

/// One part of a multipart form: a text field or a file upload.
///
/// # Examples
///
/// ```
/// # use iron::multipart::MultipartForm;
/// # let body = b"--X\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHello\r\n--X--\r\n";
/// # let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
/// let part = &form.parts()[0];
/// assert_eq!(part.name(), "title");
/// assert_eq!(part.text(), "Hello");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
    data: Vec<u8>,
}

impl Part {
    /// The field name, as the form wrote it (`post[title]`).
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::multipart::MultipartForm;
    /// # let body = b"--X\r\nContent-Disposition: form-data; name=\"post[title]\"\r\n\r\nHello\r\n--X--\r\n";
    /// # let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// assert_eq!(form.parts()[0].name(), "post[title]");
    /// ```
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The filename the client sent, if it sent one.
    ///
    /// An empty filename (`filename=""`), which a browser sends for a file
    /// input left alone, is reported as `Some("")`; [`is_file`](Part::is_file)
    /// is what decides whether this part is an upload.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::multipart::MultipartForm;
    /// # let body = b"--X\r\nContent-Disposition: form-data; name=\"cover\"; filename=\"cover.png\"\r\n\r\nbytes\r\n--X--\r\n";
    /// # let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// assert_eq!(form.parts()[0].filename(), Some("cover.png"));
    /// ```
    pub fn filename(&self) -> Option<&str> {
        self.filename.as_deref()
    }

    /// The part's own `Content-Type`, if it sent one.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::multipart::MultipartForm;
    /// # let body = b"--X\r\nContent-Disposition: form-data; name=\"cover\"; filename=\"cover.png\"\r\nContent-Type: image/png\r\n\r\nbytes\r\n--X--\r\n";
    /// # let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// assert_eq!(form.parts()[0].content_type(), Some("image/png"));
    /// ```
    pub fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    /// The raw bytes of the part.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::multipart::MultipartForm;
    /// # let body = b"--X\r\nContent-Disposition: form-data; name=\"cover\"; filename=\"cover.png\"\r\n\r\nbytes\r\n--X--\r\n";
    /// # let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// assert_eq!(form.parts()[0].data(), b"bytes");
    /// ```
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Whether this part is an upload: a filename was sent and is not empty.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::multipart::MultipartForm;
    /// # let text = b"--X\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHello\r\n--X--\r\n";
    /// # let file = b"--X\r\nContent-Disposition: form-data; name=\"cover\"; filename=\"cover.png\"\r\n\r\nbytes\r\n--X--\r\n";
    /// # let text = MultipartForm::parse("multipart/form-data; boundary=X", text).unwrap();
    /// # let file = MultipartForm::parse("multipart/form-data; boundary=X", file).unwrap();
    /// assert!(!text.parts()[0].is_file());
    /// assert!(file.parts()[0].is_file());
    /// ```
    pub fn is_file(&self) -> bool {
        self.filename
            .as_deref()
            .is_some_and(|filename| !filename.is_empty())
    }

    /// The part's bytes as text, replacing invalid UTF-8 rather than failing.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::multipart::MultipartForm;
    /// # let body = b"--X\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHello\r\n--X--\r\n";
    /// # let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// assert_eq!(form.parts()[0].text(), "Hello");
    /// ```
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.data).into_owned()
    }
}

/// A parsed `multipart/form-data` body.
///
/// # Examples
///
/// ```
/// use iron::multipart::MultipartForm;
///
/// let body = b"--X\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHello\r\n--X--\r\n";
/// let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
/// assert_eq!(form.text("title"), Some("Hello"));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MultipartForm {
    parts: Vec<Part>,
}

impl MultipartForm {
    /// Parse a request whose content type is `multipart/form-data`.
    ///
    /// A request that is not multipart is a 400 rather than an empty form, so
    /// a controller that expects an upload cannot silently accept a
    /// url-encoded body.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    /// use iron::multipart::MultipartForm;
    ///
    /// let body = b"--X\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHello\r\n--X--\r\n";
    /// let request = Request::post("/posts")
    ///     .header("content-type", "multipart/form-data; boundary=X")
    ///     .body(body.to_vec());
    /// let form = MultipartForm::from_request(&request).unwrap();
    /// assert_eq!(form.text("title"), Some("Hello"));
    /// ```
    pub fn from_request(request: &Request) -> Result<MultipartForm> {
        let content_type = request.headers.get("content-type").ok_or_else(|| {
            Error::bad_request("expected a multipart/form-data request with a content type")
        })?;
        MultipartForm::parse(content_type, &request.body)
    }

    /// Parse a raw body given its `Content-Type` header value.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::multipart::MultipartForm;
    ///
    /// let body = b"--X\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHello\r\n--X--\r\n";
    /// let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// assert_eq!(form.text("title"), Some("Hello"));
    /// ```
    pub fn parse(content_type: &str, body: &[u8]) -> Result<MultipartForm> {
        let media_type = content_type
            .split(';')
            .next()
            .unwrap_or(content_type)
            .trim();
        if !media_type.eq_ignore_ascii_case("multipart/form-data") {
            return Err(Error::bad_request(format!(
                "expected multipart/form-data, got `{media_type}`"
            )));
        }
        let boundary = boundary_from(content_type)?;
        let delimiter = format!("--{boundary}").into_bytes();
        let terminator = {
            let mut bytes = b"\r\n".to_vec();
            bytes.extend_from_slice(&delimiter);
            bytes
        };

        // Anything before the first delimiter is a preamble and is ignored,
        // as RFC 2046 allows.
        let mut cursor = match find_line_delimiter(body, &delimiter, 0) {
            Some(index) => index,
            None => return Err(Error::bad_request("multipart body has no opening boundary")),
        };

        let mut parts = Vec::new();
        loop {
            cursor += delimiter.len();
            let rest = &body[cursor..];
            if rest.starts_with(b"--") {
                break;
            }
            if !rest.starts_with(b"\r\n") {
                return Err(Error::bad_request(
                    "multipart boundary is not followed by a line break",
                ));
            }
            cursor += 2;

            let header_end = match find(body, b"\r\n\r\n", cursor) {
                Some(index) => index,
                None => {
                    return Err(Error::bad_request(
                        "multipart part has no blank line before its data",
                    ))
                }
            };
            let headers = &body[cursor..header_end];
            let data_start = header_end + 4;
            let data_end = match find(body, &terminator, data_start) {
                Some(index) => index,
                None => {
                    return Err(Error::bad_request(
                        "multipart part is not terminated by a boundary",
                    ))
                }
            };

            if parts.len() >= MAX_PARTS {
                return Err(Error::bad_request(format!(
                    "multipart form has more than {MAX_PARTS} parts"
                )));
            }
            parts.push(part_from(headers, &body[data_start..data_end])?);
            // The terminator starts at the `\r\n`; the next delimiter follows it.
            cursor = data_end + 2;
        }

        Ok(MultipartForm { parts })
    }

    /// Every part, in the order the form sent them.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::multipart::MultipartForm;
    /// # let body = b"--X\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHello\r\n--X--\r\n";
    /// # let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// assert_eq!(form.parts().len(), 1);
    /// assert_eq!(form.parts()[0].name(), "title");
    /// ```
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// Whether the form had no parts.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::multipart::MultipartForm;
    ///
    /// assert!(MultipartForm::default().is_empty());
    /// let body = b"--X\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHello\r\n--X--\r\n";
    /// let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// assert!(!form.is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// The first non-file part named `name`, as text.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::multipart::MultipartForm;
    /// # let body = b"--X\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHello\r\n--X--\r\n";
    /// # let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// assert_eq!(form.text("title"), Some("Hello"));
    /// assert_eq!(form.text("missing"), None);
    /// ```
    pub fn text(&self, name: &str) -> Option<&str> {
        self.parts
            .iter()
            .find(|part| part.name == name && !part.is_file())
            .and_then(|part| std::str::from_utf8(&part.data).ok())
    }

    /// The first upload named `name`.
    ///
    /// A part with `filename=""` is not an upload, so an empty file input
    /// reads as `None` here — the same thing a browser sends when the user
    /// picked nothing.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::multipart::MultipartForm;
    /// # let body = b"--X\r\nContent-Disposition: form-data; name=\"cover\"; filename=\"cover.png\"\r\n\r\nbytes\r\n--X--\r\n";
    /// # let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// let file = form.file("cover").unwrap();
    /// assert_eq!(file.filename(), Some("cover.png"));
    /// assert!(form.file("missing").is_none());
    /// ```
    pub fn file(&self, name: &str) -> Option<&Part> {
        self.parts
            .iter()
            .find(|part| part.name == name && part.is_file())
    }

    /// Every upload, in form order.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::multipart::MultipartForm;
    /// # let body = b"--X\r\nContent-Disposition: form-data; name=\"cover\"; filename=\"cover.png\"\r\n\r\nbytes\r\n--X--\r\n";
    /// # let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// assert_eq!(form.files().count(), 1);
    /// ```
    pub fn files(&self) -> impl Iterator<Item = &Part> {
        self.parts.iter().filter(|part| part.is_file())
    }

    /// The text parts as [`Params`], so `post[title]` resolves exactly as it
    /// does for a URL-encoded form.
    ///
    /// File parts are left out: [`Params`] holds strings, and putting a
    /// filename where the field's text belongs would make an upload look like
    /// a value the controller could store.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::multipart::MultipartForm;
    /// # let body = b"--X\r\nContent-Disposition: form-data; name=\"post[title]\"\r\n\r\nHello\r\n--X--\r\n";
    /// # let form = MultipartForm::parse("multipart/form-data; boundary=X", body).unwrap();
    /// assert_eq!(form.params().dig(&["post", "title"]), Some("Hello"));
    /// ```
    pub fn params(&self) -> Params {
        Params::from_pairs(
            self.parts
                .iter()
                .filter(|part| !part.is_file())
                .map(|part| (part.name.as_str(), part.text())),
        )
    }
}

/// The boundary the content type names, unquoted.
fn boundary_from(content_type: &str) -> Result<String> {
    for parameter in content_type.split(';').skip(1) {
        let (key, value) = match parameter.split_once('=') {
            Some(pair) => pair,
            None => continue,
        };
        if !key.trim().eq_ignore_ascii_case("boundary") {
            continue;
        }
        let value = unquote(value.trim());
        if value.is_empty() {
            return Err(Error::bad_request("multipart boundary is empty"));
        }
        if value.len() > MAX_BOUNDARY {
            return Err(Error::bad_request(format!(
                "multipart boundary is longer than {MAX_BOUNDARY} bytes"
            )));
        }
        return Ok(value);
    }
    Err(Error::bad_request(
        "multipart/form-data content type has no boundary",
    ))
}

/// Build one part from its header block and data.
fn part_from(headers: &[u8], data: &[u8]) -> Result<Part> {
    let mut disposition = None;
    let mut content_type = None;
    for line in split_crlf(headers) {
        let line = std::str::from_utf8(line)
            .map_err(|_| Error::bad_request("multipart part header is not UTF-8"))?;
        if line.trim().is_empty() {
            continue;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| Error::bad_request("multipart part header has no colon"))?;
        if name.trim().eq_ignore_ascii_case("content-disposition") {
            disposition = Some(value.trim().to_string());
        } else if name.trim().eq_ignore_ascii_case("content-type") {
            content_type = Some(value.trim().to_string());
        }
    }

    let disposition = disposition
        .ok_or_else(|| Error::bad_request("multipart part has no Content-Disposition"))?;
    let (kind, parameters) = parse_disposition(&disposition)?;
    if !kind.eq_ignore_ascii_case("form-data") {
        return Err(Error::bad_request(format!(
            "multipart part is `{kind}`, not form-data"
        )));
    }
    let mut name = None;
    let mut filename = None;
    for (key, value) in parameters {
        if key.eq_ignore_ascii_case("name") {
            name = Some(value);
        } else if key.eq_ignore_ascii_case("filename") {
            filename = Some(value);
        }
    }
    let name =
        name.ok_or_else(|| Error::bad_request("multipart part's Content-Disposition has no name"))?;

    Ok(Part {
        name,
        filename,
        content_type,
        data: data.to_vec(),
    })
}

/// Split `form-data; name="a"; filename="b"` into its kind and parameters.
fn parse_disposition(disposition: &str) -> Result<(String, Vec<(String, String)>)> {
    let mut segments = split_unquoted(disposition, ';').into_iter();
    let kind = segments.next().unwrap_or_default().trim().to_string();
    let mut parameters = Vec::new();
    for segment in segments {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        let (key, value) = match segment.split_once('=') {
            Some(pair) => pair,
            None => continue,
        };
        parameters.push((key.trim().to_string(), unquote(value.trim())));
    }
    Ok((kind, parameters))
}

/// Split on `separator`, ignoring separators inside double quotes.
fn split_unquoted(text: &str, separator: char) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    for (index, character) in text.char_indices() {
        match character {
            '"' => quoted = !quoted,
            _ if character == separator && !quoted => {
                segments.push(&text[start..index]);
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }
    segments.push(&text[start..]);
    segments
}

/// Strip surrounding quotes and unescape `\"` and `\\`.
fn unquote(value: &str) -> String {
    let inner = match value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        Some(inner) => inner,
        None => return value.to_string(),
    };
    let mut out = String::with_capacity(inner.len());
    let mut characters = inner.chars();
    while let Some(character) = characters.next() {
        if character == '\\' {
            if let Some(next) = characters.next() {
                out.push(next);
                continue;
            }
        }
        out.push(character);
    }
    out
}

/// The header block's lines, without their `\r\n`.
fn split_crlf(headers: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = headers;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let (line, tail) = match find(rest, b"\r\n", 0) {
            Some(index) => (&rest[..index], &rest[index + 2..]),
            None => (rest, &rest[rest.len()..]),
        };
        rest = tail;
        Some(line)
    })
}

/// The first `--boundary` that begins a line.
fn find_line_delimiter(body: &[u8], delimiter: &[u8], from: usize) -> Option<usize> {
    let mut cursor = from;
    while let Some(index) = find(body, delimiter, cursor) {
        if index == 0 || body[index - 1] == b'\n' {
            return Some(index);
        }
        cursor = index + 1;
    }
    None
}

/// The first occurrence of `needle` in `haystack` at or after `from`.
fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > haystack.len() {
        return None;
    }
    let first = needle[0];
    let mut index = from;
    while index + needle.len() <= haystack.len() {
        if haystack[index] == first && &haystack[index..index + needle.len()] == needle {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::Status;
    use crate::params::ParamValue;

    fn parse(body: &str) -> MultipartForm {
        MultipartForm::parse("multipart/form-data; boundary=XYZ", body.as_bytes()).unwrap()
    }

    #[test]
    fn text_parts_become_params_and_files_do_not() {
        let body = "--XYZ\r\n\
             Content-Disposition: form-data; name=\"post[title]\"\r\n\
             \r\n\
             Hello\r\n\
             --XYZ\r\n\
             Content-Disposition: form-data; name=\"post[cover]\"; filename=\"cover.png\"\r\n\
             Content-Type: image/png\r\n\
             \r\n\
             fake-png-bytes\r\n\
             --XYZ--\r\n";
        let form = parse(body);

        assert_eq!(form.parts().len(), 2);
        let params = form.params();
        assert_eq!(params.dig(&["post", "title"]), Some("Hello"));
        assert!(
            params.nested("post").unwrap().get("cover").is_none(),
            "a file part is not a string param"
        );

        let file = form.file("post[cover]").expect("the upload is present");
        assert_eq!(file.filename(), Some("cover.png"));
        assert_eq!(file.content_type(), Some("image/png"));
        assert_eq!(file.data(), b"fake-png-bytes");
        assert!(file.is_file());
        assert_eq!(form.files().count(), 1);
    }

    #[test]
    fn a_quoted_boundary_is_accepted() {
        let body = "--A B\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n--A B--\r\n";
        let form =
            MultipartForm::parse("multipart/form-data; boundary=\"A B\"", body.as_bytes()).unwrap();
        assert_eq!(form.text("a"), Some("1"));
    }

    #[test]
    fn parameters_are_case_insensitive_and_extra_parameters_are_ignored() {
        let body = "--XYZ\r\n\
             CONTENT-DISPOSITION: form-data; name=\"a\"; size=3; charset=utf-8\r\n\
             \r\n\
             123\r\n\
             --XYZ--\r\n";
        let form = parse(body);
        assert_eq!(form.text("a"), Some("123"));
    }

    #[test]
    fn an_empty_filename_is_a_text_field_so_a_blank_upload_reads_as_none() {
        let body = "--XYZ\r\n\
             Content-Disposition: form-data; name=\"post[cover]\"; filename=\"\"\r\n\
             Content-Type: application/octet-stream\r\n\
             \r\n\
             \r\n\
             --XYZ--\r\n";
        let form = parse(body);
        assert!(form.file("post[cover]").is_none(), "nothing was picked");
        assert_eq!(
            form.params().nested("post").unwrap().get("cover"),
            Some(&ParamValue::Single(String::new()))
        );
    }

    #[test]
    fn the_boundary_text_mid_line_does_not_end_the_part() {
        // The framing rule is a line break *then* the delimiter, so a mention
        // that is not at the start of a line is data.
        let body = "--XYZ\r\n\
             Content-Disposition: form-data; name=\"body\"\r\n\
             \r\n\
             line one --XYZ is mentioned mid-line\r\n\
             --XYZ--\r\n";
        let form = parse(body);
        assert_eq!(
            form.text("body"),
            Some("line one --XYZ is mentioned mid-line")
        );
    }

    #[test]
    fn a_delimiter_at_the_start_of_a_data_line_ends_the_part() {
        // This is the stated limitation: the client must pick a boundary that
        // does not appear in its payload, and a payload that carries one is
        // truncated at it rather than guessed around.
        let body = "--XYZ\r\n\
             Content-Disposition: form-data; name=\"body\"\r\n\
             \r\n\
             first\r\n\
             --XYZ\r\n\
             Content-Disposition: form-data; name=\"after\"\r\n\
             \r\n\
             second\r\n\
             --XYZ--\r\n";
        let form = parse(body);
        assert_eq!(form.text("body"), Some("first"));
        assert_eq!(form.text("after"), Some("second"));
    }

    #[test]
    fn a_preamble_before_the_first_boundary_is_ignored() {
        let body = "this is not part of the form\r\n\
             --XYZ\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nvalue\r\n--XYZ--\r\n";
        let form = parse(body);
        assert_eq!(form.text("a"), Some("value"));
        assert_eq!(form.parts().len(), 1);
    }

    #[test]
    fn repeated_bracketed_keys_become_a_list() {
        let body = "--XYZ\r\n\
             Content-Disposition: form-data; name=\"post[tags][]\"\r\n\
             \r\n\
             rust\r\n\
             --XYZ\r\n\
             Content-Disposition: form-data; name=\"post[tags][]\"\r\n\
             \r\n\
             web\r\n\
             --XYZ--\r\n";
        let form = parse(body);
        let params = form.params();
        assert_eq!(
            params.require("post").unwrap().strings("tags"),
            vec!["rust", "web"]
        );
    }

    #[test]
    fn malformed_bodies_are_bad_requests() {
        let bodies = [
            "",                                                    // no boundary at all
            "--XYZ\r\nContent-Disposition: form-data; name=\"a\"", // no data terminator
            "--XYZ\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nv\r\n--XYZ--\r\n",
        ];
        // The third is well formed; the first two are not.
        assert_eq!(
            MultipartForm::parse("multipart/form-data; boundary=XYZ", bodies[0].as_bytes())
                .unwrap_err()
                .status(),
            Status::BAD_REQUEST
        );
        assert_eq!(
            MultipartForm::parse("multipart/form-data; boundary=XYZ", bodies[1].as_bytes())
                .unwrap_err()
                .status(),
            Status::BAD_REQUEST
        );
        assert!(
            MultipartForm::parse("multipart/form-data; boundary=XYZ", bodies[2].as_bytes()).is_ok()
        );
    }

    #[test]
    fn a_content_type_without_a_boundary_is_rejected() {
        let error = MultipartForm::parse("multipart/form-data", b"--X--\r\n").unwrap_err();
        assert_eq!(error.status(), Status::BAD_REQUEST);
        // The message is the limit's, not the delimiter's: a body with no
        // boundary at all would also fail the framing check, so a loose
        // assertion here would pass with the check deleted.
        assert!(
            error.message().contains("has no boundary"),
            "unexpected message: {}",
            error.message()
        );
    }

    #[test]
    fn a_plain_request_is_not_a_multipart_form() {
        let request = Request::post("/posts").form("title=Hi");
        let error = MultipartForm::from_request(&request).unwrap_err();
        assert_eq!(error.status(), Status::BAD_REQUEST);
    }

    #[test]
    fn params_from_a_multipart_request_read_the_text_fields() {
        // The regression this module closes: before it, a multipart body was
        // parsed as `key=value` pairs, so every field was garbage and the
        // upload was invisible.
        let body = "--XYZ\r\n\
             Content-Disposition: form-data; name=\"post[title]\"\r\n\
             \r\n\
             Hello\r\n\
             --XYZ\r\n\
             Content-Disposition: form-data; name=\"post[cover]\"; filename=\"c.png\"\r\n\
             Content-Type: image/png\r\n\
             \r\n\
             bytes\r\n\
             --XYZ--\r\n";
        let request = Request::post("/posts?page=2")
            .header("content-type", "multipart/form-data; boundary=XYZ")
            .body(body);
        let params = Params::from_request(&request).unwrap();

        assert_eq!(params.str("page"), Some("2"));
        assert_eq!(params.dig(&["post", "title"]), Some("Hello"));
        assert!(
            params.nested("post").unwrap().get("cover").is_none(),
            "an upload is not a string param"
        );
        let form = MultipartForm::from_request(&request).unwrap();
        assert_eq!(form.file("post[cover]").unwrap().data(), b"bytes");
    }

    #[test]
    fn a_malformed_multipart_body_is_a_bad_request_through_params() {
        let request = Request::post("/posts")
            .header("content-type", "multipart/form-data; boundary=XYZ")
            .body("--XYZ\r\nno headers");
        let error = Params::from_request(&request).unwrap_err();
        assert_eq!(error.status(), Status::BAD_REQUEST);
    }

    #[test]
    fn too_many_parts_are_rejected() {
        let mut body = String::new();
        for index in 0..=MAX_PARTS {
            body.push_str(&format!(
                "--XYZ\r\nContent-Disposition: form-data; name=\"f{index}\"\r\n\r\nv\r\n"
            ));
        }
        body.push_str("--XYZ--\r\n");
        let error =
            MultipartForm::parse("multipart/form-data; boundary=XYZ", body.as_bytes()).unwrap_err();
        assert_eq!(error.status(), Status::BAD_REQUEST);
        assert!(error.message().contains("parts"));
    }

    #[test]
    fn a_part_missing_its_disposition_is_rejected() {
        let body = "--XYZ\r\nContent-Type: text/plain\r\n\r\nv\r\n--XYZ--\r\n";
        let error =
            MultipartForm::parse("multipart/form-data; boundary=XYZ", body.as_bytes()).unwrap_err();
        assert_eq!(error.status(), Status::BAD_REQUEST);
    }

    #[test]
    fn a_long_boundary_is_rejected() {
        let boundary = "b".repeat(MAX_BOUNDARY + 1);
        let error = MultipartForm::parse(
            &format!("multipart/form-data; boundary={boundary}"),
            b"--x--\r\n",
        )
        .unwrap_err();
        assert_eq!(error.status(), Status::BAD_REQUEST);
        // Deleting the length check must fail here rather than later: a body
        // that does not contain the boundary would otherwise answer with the
        // framing message and pass a status-only assertion.
        assert!(
            error.message().contains("longer than 70"),
            "unexpected message: {}",
            error.message()
        );
    }
}
