//! Request parameters, with Rails' nested-key conventions.
//!
//! A single form submission can produce several shapes at once:
//!
//! ```text
//! post[title]=Hello&post[tags][]=rust&post[tags][]=web&page=2
//! ```
//!
//! which becomes
//!
//! ```text
//! page              -> "2"
//! post.title        -> "Hello"
//! post.tags         -> ["rust", "web"]
//! ```
//!
//! Query string, form body and JSON body are all parsed into the same
//! structure, and path parameters (`/posts/:id`) are merged in at the top
//! level, so a controller never needs to know where a value came from.

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};
use crate::http::Request;
use crate::multipart::MultipartForm;

/// One value in the parameter tree.
///
/// # Examples
///
/// ```
/// use iron::params::ParamValue;
///
/// let value = ParamValue::Single("42".to_string());
/// assert_eq!(value.as_str(), Some("42"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamValue {
    /// A single scalar, `page=2`.
    Single(String),
    /// A repeated key, `tags[]=a&tags[]=b`.
    Many(Vec<String>),
    /// A nested object, `post[title]=x`.
    Nested(Params),
}

impl ParamValue {
    /// The scalar value, if this is a `Single`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::ParamValue;
    ///
    /// assert_eq!(ParamValue::Single("42".into()).as_str(), Some("42"));
    /// assert_eq!(ParamValue::Many(vec!["a".into()]).as_str(), None);
    /// ```
    pub fn as_str(&self) -> Option<&str> {
        match self {
            ParamValue::Single(value) => Some(value),
            _ => None,
        }
    }

    /// The list, if this is `Many`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::ParamValue;
    ///
    /// let value = ParamValue::Many(vec!["rust".into(), "web".into()]);
    /// assert_eq!(value.as_slice(), Some(&["rust".to_string(), "web".to_string()][..]));
    /// assert_eq!(ParamValue::Single("x".into()).as_slice(), None);
    /// ```
    pub fn as_slice(&self) -> Option<&[String]> {
        match self {
            ParamValue::Many(values) => Some(values),
            _ => None,
        }
    }

    /// The nested params, if this is `Nested`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::{ParamValue, Params};
    ///
    /// let value = ParamValue::Nested(Params::parse_query("page=2"));
    /// assert_eq!(value.as_params().unwrap().str("page"), Some("2"));
    /// assert_eq!(ParamValue::Single("x".into()).as_params(), None);
    /// ```
    pub fn as_params(&self) -> Option<&Params> {
        match self {
            ParamValue::Nested(params) => Some(params),
            _ => None,
        }
    }

    /// Whether this value is a nested object with no entries.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::{ParamValue, Params};
    ///
    /// assert!(ParamValue::Single(String::new()).is_nil());
    /// assert!(ParamValue::Nested(Params::new()).is_nil());
    /// assert!(!ParamValue::Single("x".into()).is_nil());
    /// ```
    pub fn is_nil(&self) -> bool {
        match self {
            ParamValue::Single(value) => value.is_empty(),
            ParamValue::Many(values) => values.is_empty(),
            ParamValue::Nested(params) => params.is_empty(),
        }
    }
}

/// The largest sorted vector used for a parameter level. Below it one vector
/// replaces the tree nodes; above it a tree keeps insertion logarithmic, so a
/// form with thousands of distinct keys cannot turn parsing quadratic.
const SMALL_PARAMS_MAX: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParamMap {
    Small(Vec<(Box<str>, ParamValue)>),
    Large(BTreeMap<Box<str>, ParamValue>),
}

impl Default for ParamMap {
    fn default() -> Self {
        ParamMap::Small(Vec::new())
    }
}

enum ParamIter<'a> {
    Small(std::slice::Iter<'a, (Box<str>, ParamValue)>),
    Large(std::collections::btree_map::Iter<'a, Box<str>, ParamValue>),
}

impl<'a> Iterator for ParamIter<'a> {
    type Item = (&'a str, &'a ParamValue);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            ParamIter::Small(entries) => entries.next().map(|(key, value)| (key.as_ref(), value)),
            ParamIter::Large(entries) => entries.next().map(|(key, value)| (key.as_ref(), value)),
        }
    }
}

enum ParamIntoIter {
    Small(std::vec::IntoIter<(Box<str>, ParamValue)>),
    Large(std::collections::btree_map::IntoIter<Box<str>, ParamValue>),
}

impl Iterator for ParamIntoIter {
    type Item = (Box<str>, ParamValue);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            ParamIntoIter::Small(entries) => entries.next(),
            ParamIntoIter::Large(entries) => entries.next(),
        }
    }
}

impl ParamMap {
    fn len(&self) -> usize {
        match self {
            ParamMap::Small(entries) => entries.len(),
            ParamMap::Large(entries) => entries.len(),
        }
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn get(&self, key: &str) -> Option<&ParamValue> {
        match self {
            ParamMap::Small(entries) => position(entries, key).ok().map(|index| &entries[index].1),
            ParamMap::Large(entries) => entries.get(key),
        }
    }

    fn get_mut(&mut self, key: &str) -> Option<&mut ParamValue> {
        match self {
            ParamMap::Small(entries) => position(entries, key)
                .ok()
                .map(|index| &mut entries[index].1),
            ParamMap::Large(entries) => entries.get_mut(key),
        }
    }

    fn insert(&mut self, key: Box<str>, value: ParamValue) {
        match self {
            ParamMap::Small(entries) => match position(entries, &key) {
                Ok(index) => entries[index].1 = value,
                Err(index) => {
                    if entries.len() < SMALL_PARAMS_MAX {
                        entries.insert(index, (key, value));
                        return;
                    }
                    let taken = std::mem::take(entries);
                    let mut large: BTreeMap<Box<str>, ParamValue> = taken.into_iter().collect();
                    large.insert(key, value);
                    *self = ParamMap::Large(large);
                }
            },
            ParamMap::Large(entries) => {
                entries.insert(key, value);
            }
        }
    }

    fn iter(&self) -> ParamIter<'_> {
        match self {
            ParamMap::Small(entries) => ParamIter::Small(entries.iter()),
            ParamMap::Large(entries) => ParamIter::Large(entries.iter()),
        }
    }

    fn into_entries(self) -> ParamIntoIter {
        match self {
            ParamMap::Small(entries) => ParamIntoIter::Small(entries.into_iter()),
            ParamMap::Large(entries) => ParamIntoIter::Large(entries.into_iter()),
        }
    }
}

/// A parameter tree.
///
/// # Examples
///
/// ```
/// use iron::params::Params;
///
/// let params = Params::parse_query("post[title]=Hi&page=2");
/// assert_eq!(params.str("page"), Some("2"));
/// assert_eq!(params.dig(&["post", "title"]), Some("Hi"));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Params {
    map: ParamMap,
}

impl Params {
    /// An empty parameter tree.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::new();
    /// assert!(params.is_empty());
    /// assert_eq!(params.len(), 0);
    /// ```
    pub fn new() -> Self {
        Params::default()
    }

    fn with_capacity(capacity: usize) -> Self {
        Params {
            map: ParamMap::Small(Vec::with_capacity(capacity)),
        }
    }

    /// Build from flat key/value pairs, honouring `key[nested][]` syntax.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::from_pairs([("post[title]", "Hi"), ("page", "2")]);
    /// assert_eq!(params.dig(&["post", "title"]), Some("Hi"));
    /// assert_eq!(params.str("page"), Some("2"));
    /// ```
    pub fn from_pairs<I, K, V>(pairs: I) -> Params
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: AsRef<str>,
    {
        let mut params = Params::new();
        for (key, value) in pairs {
            params.insert_key(key.as_ref(), value.as_ref().to_string());
        }
        params
    }

    /// Parse a query string (`a=1&b[c]=2`). The leading `?` is optional.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("?q=rust%20web&post[tags][]=a");
    /// assert_eq!(params.str("q"), Some("rust web"));
    /// assert_eq!(params.require("post").unwrap().strings("tags"), vec!["a"]);
    /// ```
    pub fn parse_query(query: &str) -> Params {
        let query = query.trim_start_matches('?');
        // A small exact reservation covers the common flat form without
        // over-reserving when many bracketed keys share a few parents.
        let capacity = if query.is_empty() {
            0
        } else {
            (query.bytes().filter(|byte| *byte == b'&').count() + 1).min(4)
        };
        let mut params = Params::with_capacity(capacity);
        for pair in query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (raw_key, raw_value) = match pair.split_once('=') {
                Some((key, value)) => (key, value),
                None => (pair, ""),
            };
            let key = decode(raw_key);
            let value = decode(raw_value);
            params.insert_key(&key, value.into_owned());
        }
        params
    }

    /// Parse a JSON object into the same tree shape, so `params["post"]["title"]`
    /// works identically for forms and JSON APIs.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::from_json(&serde_json::json!({"post": {"title": "Hi"}, "draft": true}));
    /// assert_eq!(params.dig(&["post", "title"]), Some("Hi"));
    /// assert!(params.bool("draft"));
    /// ```
    pub fn from_json(value: &Json) -> Params {
        Params::from_json_owned(value.clone())
    }

    /// Consume a parsed JSON value instead of cloning every key and leaf.
    fn from_json_owned(value: Json) -> Params {
        match value {
            Json::Object(object) => {
                let mut map = ParamMap::default();
                for (key, value) in object {
                    map.insert(Box::from(key), value_to_param_owned(value));
                }
                Params { map }
            }
            _ => Params::new(),
        }
    }

    /// Parse the params for a request: query string first, then the body
    /// (url-encoded form, multipart form or JSON), body values winning.
    ///
    /// A multipart body contributes its text parts only; an uploaded file is
    /// bytes, not a string, so it is read through
    /// [`MultipartForm`](crate::multipart::MultipartForm) instead of landing
    /// here as a filename.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    /// use iron::params::Params;
    ///
    /// let request = Request::post("/posts?page=2").form("title=Hi");
    /// let params = Params::from_request(&request).unwrap();
    /// assert_eq!(params.str("page"), Some("2"));
    /// assert_eq!(params.str("title"), Some("Hi"));
    /// ```
    pub fn from_request(request: &Request) -> Result<Params> {
        Ok(Params::from_request_parts(request)?.0)
    }

    /// Parse the params and, for a multipart body, hand back the parsed form
    /// as well.
    ///
    /// The dispatcher uses this so an action that reads the uploads does not
    /// make the framework scan the body a second time: the form it attaches to
    /// the [`Context`](crate::Context) is the one this call already built.
    /// [`from_request`](Params::from_request) is the same parse with the form
    /// dropped.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    /// use iron::params::Params;
    ///
    /// let request = Request::post("/posts").form("title=Hi");
    /// let (params, form) = Params::from_request_parts(&request).unwrap();
    /// assert_eq!(params.str("title"), Some("Hi"));
    /// assert!(form.is_none());
    /// ```
    pub fn from_request_parts(request: &Request) -> Result<(Params, Option<MultipartForm>)> {
        let mut params = Params::parse_query(&request.query_string);
        if request.body.is_empty() {
            return Ok((params, None));
        }
        if request.is_json() {
            let value: Json = serde_json::from_slice(&request.body)
                .map_err(|err| Error::bad_request(format!("malformed JSON body: {err}")))?;
            params.deep_merge(Params::from_json_owned(value));
        } else if request.is_multipart() {
            // Multipart is checked before `is_form`, which also accepts it:
            // a multipart body parsed as `key=value` pairs is garbage.
            let form = MultipartForm::from_request(request)?;
            params.deep_merge(form.params());
            return Ok((params, Some(form)));
        } else if request.is_form() {
            // A valid form body borrows its bytes here. The old call built an
            // owned `String` only for the parser to read it and drop it.
            let body = String::from_utf8_lossy(&request.body);
            params.deep_merge(Params::parse_query(&body));
        }
        Ok((params, None))
    }

    fn insert_key(&mut self, key: &str, value: String) {
        // The common shapes do not need a path Vec: a flat key is one map
        // entry, and `post[title]` is one nested entry plus one flat key.
        if let Some((head, tail)) = simple_nested_key(key) {
            if tail.is_empty() {
                append_many(&mut self.map, head, value);
            } else {
                insert_scalar(&mut nested_params(&mut self.map, head).map, tail, value);
            }
            return;
        }
        if !key.contains('[') {
            insert_scalar(&mut self.map, key, value);
            return;
        }
        let path = key_path(key);
        if path.is_empty() {
            return;
        }
        insert_path(&mut self.map, &path, value);
    }

    /// Replace a top-level value.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::{ParamValue, Params};
    ///
    /// let mut params = Params::new();
    /// params.insert("post", ParamValue::Nested(Params::new()));
    /// assert!(params.nested("post").is_some());
    /// ```
    pub fn insert(&mut self, key: impl Into<String>, value: ParamValue) {
        self.map.insert(Box::from(key.into()), value);
    }

    /// Set a scalar value.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let mut params = Params::new();
    /// params.set("title", "Hi");
    /// assert_eq!(params.str("title"), Some("Hi"));
    /// ```
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.insert(key.into(), ParamValue::Single(value.into()));
    }

    /// The raw value under `key`, if present.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::{ParamValue, Params};
    ///
    /// let params = Params::parse_query("page=2");
    /// assert_eq!(params.get("page"), Some(&ParamValue::Single("2".into())));
    /// assert_eq!(params.get("missing"), None);
    /// ```
    pub fn get(&self, key: &str) -> Option<&ParamValue> {
        self.map.get(key)
    }

    /// Whether `key` is present, even with an empty value.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("q=&page=2");
    /// assert!(params.contains("q"));
    /// assert!(!params.contains("missing"));
    /// ```
    pub fn contains(&self, key: &str) -> bool {
        self.map.get(key).is_some()
    }

    /// A scalar value as `&str`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("title=Hi&tags[]=a");
    /// assert_eq!(params.str("title"), Some("Hi"));
    /// assert_eq!(params.str("tags"), None);
    /// ```
    pub fn str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(|value| value.as_str())
    }

    /// A scalar value, or `""` when present but empty / missing-as-empty.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("title=Hi&q=");
    /// assert_eq!(params.string("title"), "Hi");
    /// assert_eq!(params.string("q"), "");
    /// assert_eq!(params.string("missing"), "");
    /// ```
    pub fn string(&self, key: &str) -> String {
        self.str(key).unwrap_or_default().to_string()
    }

    /// A required scalar, erroring with 400 when missing.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("title=Hi");
    /// assert_eq!(params.require_str("title").unwrap(), "Hi");
    /// assert!(params.require_str("missing").is_err());
    /// ```
    pub fn require_str(&self, key: &str) -> Result<&str> {
        self.str(key)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| Error::bad_request(format!("missing parameter `{key}`")))
    }

    /// Parse a scalar as an integer. Missing values are an error.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("page=2&count=nope");
    /// assert_eq!(params.i64("page").unwrap(), 2);
    /// assert!(params.i64("count").is_err());
    /// assert!(params.i64("missing").is_err());
    /// ```
    pub fn i64(&self, key: &str) -> Result<i64> {
        let raw = self.require_str(key)?;
        raw.trim().parse::<i64>().map_err(|_| {
            Error::bad_request(format!("parameter `{key}` must be an integer, got `{raw}`"))
        })
    }

    /// Parse a scalar as an integer, falling back to a default.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("page=2&count=nope");
    /// assert_eq!(params.i64_or("page", 1), 2);
    /// assert_eq!(params.i64_or("count", 1), 1);
    /// assert_eq!(params.i64_or("missing", 10), 10);
    /// ```
    pub fn i64_or(&self, key: &str, default: i64) -> i64 {
        self.str(key)
            .and_then(|raw| raw.trim().parse().ok())
            .unwrap_or(default)
    }

    /// Rails-style truthiness for checkboxes: `"1"`, `"true"`, `"on"`, `"yes"`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("published=1&draft=0");
    /// assert!(params.bool("published"));
    /// assert!(!params.bool("draft"));
    /// assert!(!params.bool("missing"));
    /// ```
    pub fn bool(&self, key: &str) -> bool {
        matches!(
            self.str(key).map(|value| value.trim().to_ascii_lowercase()),
            Some(value) if matches!(value.as_str(), "1" | "true" | "on" | "yes" | "t")
        )
    }

    /// An explicitly present boolean, distinguishing "unchecked" (absent) from
    /// "checked" (present).
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("published=1");
    /// assert!(params.bool_field("published"));
    /// assert!(!params.bool_field("missing"));
    /// ```
    pub fn bool_field(&self, key: &str) -> bool {
        self.contains(key) && self.bool(key)
    }

    /// A repeated key: `tags[]=a&tags[]=b`, or a single value promoted to a list.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("tags[]=rust&tags[]=web&single=one");
    /// assert_eq!(params.strings("tags"), vec!["rust", "web"]);
    /// assert_eq!(params.strings("single"), vec!["one"]);
    /// ```
    pub fn strings(&self, key: &str) -> Vec<String> {
        match self.get(key) {
            Some(ParamValue::Many(values)) => values.clone(),
            Some(ParamValue::Single(value)) if !value.is_empty() => vec![value.clone()],
            _ => Vec::new(),
        }
    }

    /// A nested object, as in `params["post"]`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("post[title]=Hi");
    /// assert_eq!(params.nested("post").unwrap().str("title"), Some("Hi"));
    /// assert!(params.nested("missing").is_none());
    /// ```
    pub fn nested(&self, key: &str) -> Option<&Params> {
        self.get(key).and_then(|value| value.as_params())
    }

    /// A required nested object, erroring with 400 when missing.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("post[title]=Hi");
    /// assert_eq!(params.require("post").unwrap().str("title"), Some("Hi"));
    /// assert!(params.require("missing").is_err());
    /// ```
    pub fn require(&self, key: &str) -> Result<&Params> {
        self.nested(key)
            .ok_or_else(|| Error::bad_request(format!("missing parameter `{key}`")))
    }

    /// Dig into a path: `dig(&["post", "author", "name"])`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("post[author][name]=Ada");
    /// assert_eq!(params.dig(&["post", "author", "name"]), Some("Ada"));
    /// assert_eq!(params.dig(&["post", "missing"]), None);
    /// ```
    pub fn dig(&self, path: &[&str]) -> Option<&str> {
        let (first, rest) = path.split_first()?;
        if rest.is_empty() {
            return self.str(first);
        }
        self.nested(first)?.dig(rest)
    }

    /// Strong parameters: keep only the named top-level keys.
    ///
    /// This is the Rust counterpart of Rails' `params.require(:post).permit(:title, :body)`.
    /// Anything not named is dropped, which is what stops mass assignment.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("title=Hi&admin=true&body=Text");
    /// let permitted = params.permit(&["title", "body"]);
    /// assert_eq!(permitted.len(), 2);
    /// assert!(!permitted.contains("admin"));
    /// ```
    pub fn permit(&self, allowed: &[&str]) -> Params {
        let mut out = Params::new();
        for key in allowed {
            if let Some(value) = self.get(key) {
                out.insert((*key).to_string(), value.clone());
            }
        }
        out
    }

    /// Strong parameters for a nested collection under `key`.
    ///
    /// Rails writes `params.require(:post).permit(comments_attributes: [:id, :body])`;
    /// [`permit`](Params::permit) is top-level only, so this is the nested
    /// form. Each row under `key` keeps only the `allowed` keys, and the
    /// result holds only `key` — the caller already has the parent's other
    /// fields. A value under `key` that is not an object is dropped rather
    /// than passed through, so a scalar cannot reach nested assignment.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query(
    ///     "post[comments_attributes][0][body]=Hi&post[comments_attributes][0][admin]=1",
    /// );
    /// let post = params.require("post").unwrap();
    /// let filtered = post.permit_nested("comments_attributes", &["id", "body"]);
    /// let rows = filtered.require("comments_attributes").unwrap();
    /// assert_eq!(rows.nested("0").unwrap().str("body"), Some("Hi"));
    /// assert!(!rows.nested("0").unwrap().contains("admin"));
    /// ```
    pub fn permit_nested(&self, key: &str, allowed: &[&str]) -> Params {
        let mut out = Params::new();
        let Some(children) = self.nested(key) else {
            return out;
        };
        let mut rows = Params::new();
        for (index, value) in children.iter() {
            if let Some(row) = value.as_params() {
                rows.insert(index, ParamValue::Nested(row.permit(allowed)));
            }
        }
        out.insert(key, ParamValue::Nested(rows));
        out
    }

    /// The filtered nested rows under `key`, in numeric index order.
    ///
    /// This is the whole shape a nested write needs: each row keeps only the
    /// `allowed` keys (Rails' `permit(comments_attributes: [:id, :body])`),
    /// a row that is not an object is dropped, and the rows come back in the
    /// order the form sent (`0, 1, …, 10`) rather than the map's
    /// lexicographic order (`0, 10, 2`). The result is ready for
    /// [`Database::save_with_nested`](crate::orm::Database::save_with_nested).
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query(
    ///     "post[comments_attributes][10][body]=ten&post[comments_attributes][2][body]=two",
    /// );
    /// let rows = params
    ///     .require("post")
    ///     .unwrap()
    ///     .nested_rows("comments_attributes", &["id", "body"]);
    /// assert_eq!(rows.len(), 2);
    /// assert_eq!(rows[0].get("body").and_then(|value| value.as_str()), Some("two"));
    /// ```
    pub fn nested_rows(&self, key: &str, allowed: &[&str]) -> Vec<Json> {
        let filtered = self.permit_nested(key, allowed);
        let Some(children) = filtered.nested(key) else {
            return Vec::new();
        };
        let Json::Object(rows) = children.to_json() else {
            return Vec::new();
        };
        let mut rows: Vec<(String, Json)> = rows.into_iter().collect();
        rows.sort_by_key(|(index, _)| index.parse::<i64>().unwrap_or(i64::MAX));
        rows.into_iter().map(|(_, row)| row).collect()
    }

    /// [`nested_rows`](Params::nested_rows), under the shorter name the
    /// `nested_params!` macro uses.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("post[comments_attributes][0][body]=Hi");
    /// let rows = params.require("post").unwrap().rows("comments_attributes", &["body"]);
    /// assert_eq!(rows[0]["body"], "Hi");
    /// ```
    pub fn rows(&self, key: &str, allowed: &[&str]) -> Vec<Json> {
        self.nested_rows(key, allowed)
    }

    /// Keep everything except the named keys.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::from_pairs([("a", "1"), ("b", "2"), ("c", "3")]);
    /// let filtered = params.except(&["b"]);
    /// assert_eq!(filtered.len(), 2);
    /// assert!(!filtered.contains("b"));
    /// ```
    pub fn except(&self, rejected: &[&str]) -> Params {
        let mut out = Params::new();
        for (key, value) in self.iter() {
            if !rejected.contains(&key) {
                out.insert(key.to_string(), value.clone());
            }
        }
        out
    }

    /// Merge, with `other` taking precedence. Nested objects merge deeply;
    /// lists are concatenated, matching Rack's behaviour.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let mut params = Params::parse_query("post[title]=old&post[tags][]=a");
    /// params.deep_merge(Params::parse_query("post[title]=new&post[tags][]=b"));
    /// let post = params.require("post").unwrap();
    /// assert_eq!(post.str("title"), Some("new"));
    /// assert_eq!(post.strings("tags"), vec!["a", "b"]);
    /// ```
    pub fn deep_merge(&mut self, other: Params) {
        for (key, value) in other.map.into_entries() {
            match (self.map.get_mut(key.as_ref()), value) {
                (Some(ParamValue::Nested(existing)), ParamValue::Nested(incoming)) => {
                    existing.deep_merge(incoming);
                }
                (Some(ParamValue::Many(existing)), ParamValue::Many(incoming)) => {
                    existing.extend(incoming);
                }
                (Some(slot), incoming) => *slot = incoming,
                (None, incoming) => self.map.insert(key, incoming),
            }
        }
    }

    /// Deep-merge `other` into this tree, with `other`'s values winning.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let mut params = Params::parse_query("a=1");
    /// params.merge(&Params::parse_query("b=2"));
    /// assert_eq!(params.len(), 2);
    /// ```
    pub fn merge(&mut self, other: &Params) {
        self.deep_merge(other.clone());
    }

    /// Whether the tree has no keys.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let mut params = Params::new();
    /// assert!(params.is_empty());
    /// params.set("page", "2");
    /// assert!(!params.is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// How many keys the tree has at this level.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::from_pairs([("a", "1"), ("b", "2")]);
    /// assert_eq!(params.len(), 2);
    /// ```
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// The keys at this level, in sorted order.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::from_pairs([("b", "2"), ("a", "1")]);
    /// let keys: Vec<&str> = params.keys().collect();
    /// assert_eq!(keys, vec!["a", "b"]);
    /// ```
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.map.iter().map(|(key, _)| key)
    }

    /// Every key and raw value at this level.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::from_pairs([("page", "2")]);
    /// for (key, value) in params.iter() {
    ///     assert_eq!(key, "page");
    ///     assert_eq!(value.as_str(), Some("2"));
    /// }
    /// ```
    pub fn iter(&self) -> impl Iterator<Item = (&str, &ParamValue)> {
        self.map.iter()
    }

    /// Render back into a `serde_json` value, which is what views and
    /// `render json:` consume.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    ///
    /// let params = Params::parse_query("post[title]=Hi&tags[]=a");
    /// let json = params.to_json();
    /// assert_eq!(json["post"]["title"], "Hi");
    /// assert_eq!(json["tags"][0], "a");
    /// ```
    pub fn to_json(&self) -> Json {
        let mut object = JsonMap::new();
        for (key, value) in self.iter() {
            object.insert(key.to_string(), param_to_json(value));
        }
        Json::Object(object)
    }
}

/// Strong parameters without the repeated string literals.
///
/// `params.require(:post).permit(:title, :body)` becomes
/// `strong_params!(self.ctx, post: title, body)`: the object and field names
/// are written once, and unknown keys are still dropped.
///
/// The macro propagates a missing required object with `?`, so call it in a
/// function returning [`Result`](crate::Result).
///
/// # Examples
///
/// ```ignore
/// let fields = strong_params!(self.ctx, post: title, body, published);
/// ```
///
/// It reads from a [`Context`](crate::Context), because the object has to be
/// required from the request; `nested_params!` filters a collection.
#[macro_export]
macro_rules! strong_params {
    ($ctx:expr, $key:ident : $($field:ident),* $(,)?) => {
        ($ctx).permit(stringify!($key), &[$(stringify!($field)),*])?
    };
}

/// Filter a nested collection with the field names written once.
///
/// Rails writes `permit(comments_attributes: [:id, :body])`; this writes
/// `nested_params!(post, comments_attributes: id, body)` and returns the rows
/// in form order, with unknown keys dropped.
///
/// # Examples
///
/// ```
/// use iron::params::Params;
///
/// let params = Params::parse_query(
///     "post[comments_attributes][0][body]=Hi&post[comments_attributes][0][admin]=1",
/// );
/// let post = params.require("post").unwrap();
/// let rows = iron::nested_params!(post, comments_attributes: body);
/// assert_eq!(rows.len(), 1);
/// assert_eq!(rows[0]["body"], "Hi");
/// assert!(rows[0].get("admin").is_none());
/// ```
#[macro_export]
macro_rules! nested_params {
    ($params:expr, $key:ident : $($field:ident),* $(,)?) => {
        ($params).rows(stringify!($key), &[$(stringify!($field)),*])
    };
}

fn param_to_json(value: &ParamValue) -> Json {
    match value {
        ParamValue::Single(value) => Json::String(value.clone()),
        ParamValue::Many(values) => Json::Array(values.iter().cloned().map(Json::String).collect()),
        ParamValue::Nested(params) => params.to_json(),
    }
}

fn value_to_param_owned(value: Json) -> ParamValue {
    match value {
        Json::String(text) => ParamValue::Single(text),
        Json::Number(number) => ParamValue::Single(number.to_string()),
        Json::Bool(flag) => ParamValue::Single(if flag { "true" } else { "false" }.to_string()),
        Json::Null => ParamValue::Single(String::new()),
        Json::Array(items) => {
            if items
                .iter()
                .all(|item| !item.is_object() && !item.is_array())
            {
                ParamValue::Many(
                    items
                        .into_iter()
                        .map(|item| match item {
                            Json::String(text) => text,
                            other => other.to_string(),
                        })
                        .collect(),
                )
            } else {
                let mut nested = Params::new();
                for (index, item) in items.into_iter().enumerate() {
                    nested.insert(index.to_string(), value_to_param_owned(item));
                }
                ParamValue::Nested(nested)
            }
        }
        Json::Object(object) => {
            let mut map = ParamMap::default();
            for (key, value) in object {
                map.insert(Box::from(key), value_to_param_owned(value));
            }
            ParamValue::Nested(Params { map })
        }
    }
}

fn decode(raw: &str) -> Cow<'_, str> {
    // Most values have no escape at all. Borrow those instead of copying every
    // key and value into a new String before the parser sees it.
    if !raw.bytes().any(|byte| matches!(byte, b'+' | b'%')) {
        return Cow::Borrowed(raw);
    }
    // Decode `+` and `%XX` in one pass into a byte buffer. The previous path
    // allocated a copy for `+`, a second buffer for percent-decoding, and a
    // third string for the UTF-8 result.
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                decoded.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                match (hex_value(bytes[index + 1]), hex_value(bytes[index + 2])) {
                    (Some(high), Some(low)) => {
                        decoded.push((high << 4) | low);
                        index += 3;
                    }
                    _ => {
                        decoded.push(b'%');
                        index += 1;
                    }
                }
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    match String::from_utf8(decoded) {
        Ok(text) => Cow::Owned(text),
        Err(invalid) => Cow::Owned(String::from_utf8_lossy(invalid.as_bytes()).into_owned()),
    }
}

/// The sorted position of `key`, or where it would be inserted.
fn position(map: &[(Box<str>, ParamValue)], key: &str) -> std::result::Result<usize, usize> {
    map.binary_search_by(|(name, _)| name.as_ref().cmp(key))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// `post[title]` or `tags[]`, when the key has exactly one bracket pair and
/// no text after it. Anything else goes through `key_path`.
fn simple_nested_key(key: &str) -> Option<(&str, &str)> {
    let open = key.find('[')?;
    if open == 0 || !key.ends_with(']') {
        return None;
    }
    let tail = &key[open + 1..key.len() - 1];
    if tail.contains('[') || tail.contains(']') {
        return None;
    }
    Some((&key[..open], tail))
}

/// Insert a scalar at the top level, collecting a repeated key into a list.
///
/// The key is built only on insertion. A form repeats parent keys such as
/// `post` for every field, and allocating the same key for each one was pure
/// overhead.
fn insert_scalar(map: &mut ParamMap, key: &str, value: String) {
    if let Some(slot) = map.get_mut(key) {
        push_scalar(slot, value);
        return;
    }
    map.insert(Box::from(key), ParamValue::Single(value));
}

fn push_scalar(slot: &mut ParamValue, value: String) {
    match slot {
        ParamValue::Many(values) => values.push(value),
        ParamValue::Single(_) => {
            let first = match std::mem::replace(slot, ParamValue::Single(String::new())) {
                ParamValue::Single(first) => first,
                _ => String::new(),
            };
            *slot = ParamValue::Many(vec![first, value]);
        }
        nested => *nested = ParamValue::Single(value),
    }
}

/// `tags[]=a` appends; a single value under the key becomes a one-item list.
fn append_many(map: &mut ParamMap, key: &str, value: String) {
    if let Some(slot) = map.get_mut(key) {
        match slot {
            ParamValue::Many(values) => values.push(value),
            slot => *slot = ParamValue::Many(vec![value]),
        }
        return;
    }
    map.insert(Box::from(key), ParamValue::Many(vec![value]));
}

/// Get `key` as a nested object, creating or replacing the entry only when it
/// is not already one.
fn nested_params<'a>(map: &'a mut ParamMap, key: &str) -> &'a mut Params {
    if !matches!(map.get(key), Some(ParamValue::Nested(_))) {
        map.insert(Box::from(key), ParamValue::Nested(Params::new()));
    }
    match map.get_mut(key) {
        Some(ParamValue::Nested(inner)) => inner,
        _ => unreachable!("a nested entry was just inserted"),
    }
}

/// Split `post[title]` into `["post", "title"]`, and `tags[]` into
/// `["tags", ""]` where the empty tail means "append to the list".
fn key_path(key: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    match key.find('[') {
        None => parts.push(key),
        Some(index) => {
            if index > 0 {
                parts.push(&key[..index]);
            }
            let mut rest = &key[index..];
            while rest.starts_with('[') {
                match rest.find(']') {
                    Some(end) => {
                        parts.push(&rest[1..end]);
                        rest = &rest[end + 1..];
                        if rest.is_empty() {
                            break;
                        }
                    }
                    None => break,
                }
            }
        }
    }
    parts
}

fn insert_path(map: &mut ParamMap, path: &[&str], value: String) {
    let Some(&head) = path.first() else {
        return;
    };
    if path.len() == 1 {
        insert_scalar(map, head, value);
        return;
    }

    // `tags[]=a` — the empty final segment means "append".
    if path.len() == 2 && path[1].is_empty() {
        append_many(map, head, value);
        return;
    }

    let inner = nested_params(map, head);
    insert_path(&mut inner.map, &path[1..], value);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flat_query_strings() {
        let params = Params::parse_query("page=2&q=rust%20web");
        assert_eq!(params.str("page"), Some("2"));
        assert_eq!(params.str("q"), Some("rust web"));
        assert_eq!(params.i64("page").unwrap(), 2);
        assert_eq!(params.i64_or("missing", 7), 7);
    }

    #[test]
    fn decodes_plus_as_space() {
        let params = Params::parse_query("q=hello+world");
        assert_eq!(params.str("q"), Some("hello world"));
    }

    #[test]
    fn builds_nested_objects() {
        let params =
            Params::parse_query("post[title]=Hello&post[body]=World&post[author][name]=Ada");
        let post = params.require("post").unwrap();
        assert_eq!(post.str("title"), Some("Hello"));
        assert_eq!(post.str("body"), Some("World"));
        assert_eq!(post.dig(&["author", "name"]), Some("Ada"));
    }

    #[test]
    fn builds_lists_from_brackets() {
        let params = Params::parse_query("post[tags][]=rust&post[tags][]=web");
        let tags = params.require("post").unwrap().strings("tags");
        assert_eq!(tags, vec!["rust", "web"]);
    }

    #[test]
    fn repeated_top_level_keys_become_a_list() {
        let params = Params::parse_query("tag=a&tag=b&tag=c");
        assert_eq!(params.strings("tag"), vec!["a", "b", "c"]);
    }

    #[test]
    fn merges_body_over_query() {
        let request = Request::post("/posts?title=query&page=2").form("title=body&body=text");
        let params = Params::from_request(&request).unwrap();
        assert_eq!(params.str("title"), Some("body"));
        assert_eq!(params.str("body"), Some("text"));
        assert_eq!(params.str("page"), Some("2"));
    }

    #[test]
    fn merges_json_bodies() {
        let request = Request::post("/posts")
            .json(r#"{"post":{"title":"Hi","tags":["a"]},"published":true}"#);
        let params = Params::from_request(&request).unwrap();
        assert_eq!(params.dig(&["post", "title"]), Some("Hi"));
        assert_eq!(params.require("post").unwrap().strings("tags"), vec!["a"]);
        assert!(params.bool("published"));
    }

    #[test]
    fn rejects_malformed_json() {
        let request = Request::post("/posts").json("{not json");
        let error = Params::from_request(&request).unwrap_err();
        assert_eq!(error.status(), crate::http::Status::BAD_REQUEST);
    }

    #[test]
    fn strong_parameters_drop_everything_else() {
        let params = Params::parse_query("post[title]=Hi&post[admin]=true&post[body]=Text");
        let post = params.require("post").unwrap();
        let permitted = post.permit(&["title", "body"]);
        assert_eq!(permitted.str("title"), Some("Hi"));
        assert_eq!(permitted.str("body"), Some("Text"));
        assert!(!permitted.contains("admin"));
        assert_eq!(permitted.len(), 2);
    }

    #[test]
    fn permit_nested_filters_every_row() {
        let params = Params::parse_query(
            "post[comments_attributes][0][body]=ok&post[comments_attributes][0][created_at]=x\
             &post[comments_attributes][1][id]=7&post[comments_attributes][1][admin]=1",
        );
        let post = params.require("post").unwrap();
        let filtered = post.permit_nested("comments_attributes", &["id", "body"]);
        let children = filtered.require("comments_attributes").unwrap();

        assert_eq!(children.nested("0").unwrap().str("body"), Some("ok"));
        assert!(!children.nested("0").unwrap().contains("created_at"));
        assert_eq!(children.nested("1").unwrap().str("id"), Some("7"));
        assert!(!children.nested("1").unwrap().contains("admin"));

        // A missing key is an empty tree, not an error.
        assert!(post.permit_nested("missing", &["id"]).is_empty());
    }

    #[test]
    fn nested_rows_are_filtered_ordered_and_drop_non_objects() {
        let params = Params::parse_query(
            "post[comments_attributes][10][body]=ten\
             &post[comments_attributes][2][body]=two&post[comments_attributes][2][admin]=1\
             &post[comments_attributes][0][body]=zero\
             &post[comments_attributes][3]=not-an-object",
        );
        let post = params.require("post").unwrap();
        let rows = post.nested_rows("comments_attributes", &["id", "body"]);

        let bodies: Vec<&str> = rows
            .iter()
            .map(|row| row.get("body").and_then(Json::as_str).unwrap_or(""))
            .collect();
        assert_eq!(bodies, vec!["zero", "two", "ten"], "numeric index order");
        assert!(rows[1].get("admin").is_none(), "the filter applies per row");
        assert_eq!(rows.len(), 3, "the scalar row was dropped");

        assert!(post.nested_rows("missing", &["id"]).is_empty());
    }

    #[test]
    fn nested_params_macro_reads_like_the_rails_form() {
        let params = Params::parse_query(
            "post[comments_attributes][0][body]=ok&post[comments_attributes][0][admin]=1",
        );
        let post = params.require("post").unwrap();
        let rows = crate::nested_params!(&post, comments_attributes: body);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["body"], "ok");
        assert!(rows[0].get("admin").is_none());
    }

    #[test]
    fn except_removes_named_keys() {
        let params = Params::from_pairs([("a", "1"), ("b", "2"), ("c", "3")]);
        let filtered = params.except(&["b"]);
        assert_eq!(filtered.len(), 2);
        assert!(!filtered.contains("b"));
    }

    #[test]
    fn checkbox_semantics() {
        let params = Params::parse_query("published=1&draft=0");
        assert!(params.bool("published"));
        assert!(params.bool_field("published"));
        assert!(!params.bool("draft"));
        assert!(!params.bool_field("missing"));
    }

    #[test]
    fn deep_merge_combines_nested_and_concatenates_lists() {
        let mut left = Params::parse_query("post[title]=old&post[tags][]=a");
        let right = Params::parse_query("post[title]=new&post[tags][]=b");
        left.deep_merge(right);
        let post = left.require("post").unwrap();
        assert_eq!(post.str("title"), Some("new"));
        assert_eq!(post.strings("tags"), vec!["a", "b"]);
    }

    #[test]
    fn required_values_error_when_missing() {
        let params = Params::new();
        assert!(params.require_str("id").is_err());
        assert!(params.require("post").is_err());
        let params = Params::parse_query("id=abc");
        assert!(params.i64("id").is_err());
    }

    #[test]
    fn json_round_trip() {
        let params = Params::parse_query("post[title]=Hi&tags[]=a&tags[]=b");
        let json = params.to_json();
        assert_eq!(json["post"]["title"], "Hi");
        assert_eq!(json["tags"][0], "a");
        let back = Params::from_json(&json);
        assert_eq!(back.dig(&["post", "title"]), Some("Hi"));
        assert_eq!(back.strings("tags"), vec!["a", "b"]);
    }

    #[test]
    fn wide_forms_promote_to_a_tree_and_keep_order() {
        let query = (0..100)
            .rev()
            .map(|index| format!("field{index}=value{index}"))
            .collect::<Vec<_>>()
            .join("&");
        let mut params = Params::parse_query(&query);
        assert_eq!(params.len(), 100);
        let keys: Vec<&str> = params.keys().collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(keys, sorted);
        assert_eq!(params.str("field42"), Some("value42"));

        params.deep_merge(Params::parse_query(
            "field42=last&field100=one&field100=two",
        ));
        assert_eq!(params.str("field42"), Some("last"));
        assert_eq!(params.strings("field100"), vec!["one", "two"]);
        assert_eq!(params.len(), 101);
    }

    #[test]
    fn malformed_brackets_do_not_panic() {
        for query in ["a[", "a[]", "[]=x", "a[b", "=v", "a[b][c", ""] {
            let params = Params::parse_query(query);
            let _ = params.to_json();
        }
    }
}
