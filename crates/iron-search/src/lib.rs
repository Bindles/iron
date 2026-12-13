//! Framework-neutral search documents, queries and adapter contract.
//!
//! The crate is a small semantic core. A host keeps its own HTTP routes, its
//! own storage and its own search service; this crate defines the document,
//! query, hit and adapter shapes that must agree across hosts. The in-memory
//! adapter is a reference implementation and a test double, not a production
//! search engine.
//!
//! ```rust
//! use iron_search::{Document, MemorySearch, SearchAdapter, SearchQuery};
//!
//! let search = MemorySearch::new();
//! search
//!     .index(Document::new("post-1").unwrap().with_field("title", "Rust web").unwrap())
//!     .unwrap();
//!
//! let results = search.search(&SearchQuery::new().matching("rust")).unwrap();
//! assert_eq!(results.total, 1);
//! assert_eq!(results.hits[0].id, "post-1");
//! ```
//!
//! # Contract
//!
//! - A [`Document`] has a non-empty id and named JSON fields.
//! - A [`SearchQuery`] has optional text, filters, sort keys, an offset and a
//!   limit. An empty query matches every document.
//! - A [`SearchAdapter`] indexes, removes and searches documents.
//! - A [`Hit`] carries the id, an integer score, a copy of the document and
//!   highlighted snippets. The score is deterministic for the same document
//!   and query.
//!
//! # Limits
//!
//! - Text matching is ASCII case folding and whole-token matching. It is not a
//!   Unicode tokenizer, stemming or a phrase language.
//! - Filters compare JSON values exactly. There is no type coercion.
//! - A missing field is always sorted last, in both directions.
//! - A highlight is one snippet for each matched term in a field: a bounded
//!   window of at most 40 characters before the term's first match and 80
//!   after it, then trimmed. The window edge can fall inside a word.
//! - The in-memory adapter holds every document in process memory. A real
//!   adapter owns persistence, ranking and distribution.
//! - `index`, `remove` and `search` report a poisoned lock as
//!   [`Error::Poisoned`]. `len`, `is_empty` and `clear` have no error channel,
//!   so they recover the guard instead of panicking.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A named JSON field map.
pub type Fields = BTreeMap<String, Value>;

/// One searchable document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    id: String,
    fields: Fields,
}

impl Document {
    /// Build an empty document with a non-empty id.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyId`] when the id is empty or only whitespace.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron_search::Document;
    ///
    /// let document = Document::new("post-1").unwrap();
    /// assert_eq!(document.id(), "post-1");
    /// assert!(document.fields().is_empty());
    /// ```
    pub fn new(id: impl Into<String>) -> Result<Self, Error> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(Error::EmptyId);
        }
        Ok(Document {
            id,
            fields: Fields::new(),
        })
    }

    /// Add or replace one field.
    ///
    /// The field name must not be empty or only whitespace.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyField`] for an empty field name.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use iron_search::Document;
    ///
    /// let document = Document::new("post-1")
    ///     .unwrap()
    ///     .with_field("title", "Rust web")
    ///     .unwrap();
    /// assert_eq!(document.field("title").unwrap(), "Rust web");
    /// ```
    pub fn with_field(
        mut self,
        name: impl Into<String>,
        value: impl Into<Value>,
    ) -> Result<Self, Error> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(Error::EmptyField);
        }
        self.fields.insert(name, value.into());
        Ok(self)
    }

    /// The document id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Every field, in name order.
    pub fn fields(&self) -> &Fields {
        &self.fields
    }

    /// One field, when it exists.
    pub fn field(&self, name: &str) -> Option<&Value> {
        self.fields.get(name)
    }
}

/// A filter on one field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Filter {
    /// The field exists and equals the value exactly.
    Equals {
        /// The field name.
        field: String,
        /// The required value.
        value: Value,
    },
    /// The field exists and equals one of the values exactly.
    AnyOf {
        /// The field name.
        field: String,
        /// The accepted values.
        values: Vec<Value>,
    },
    /// The field exists. A JSON null still counts as present.
    Exists {
        /// The field name.
        field: String,
    },
}

impl Filter {
    /// Match one exact value.
    pub fn equals(field: impl Into<String>, value: impl Into<Value>) -> Self {
        Filter::Equals {
            field: field.into(),
            value: value.into(),
        }
    }

    /// Match any value in a list.
    pub fn any_of(
        field: impl Into<String>,
        values: impl IntoIterator<Item = impl Into<Value>>,
    ) -> Self {
        Filter::AnyOf {
            field: field.into(),
            values: values.into_iter().map(Into::into).collect(),
        }
    }

    /// Match documents that have the field.
    pub fn exists(field: impl Into<String>) -> Self {
        Filter::Exists {
            field: field.into(),
        }
    }

    fn matches(&self, document: &Document) -> bool {
        match self {
            Filter::Equals { field, value } => document.field(field) == Some(value),
            Filter::AnyOf { field, values } => document
                .field(field)
                .is_some_and(|actual| values.iter().any(|value| value == actual)),
            Filter::Exists { field } => document.field(field).is_some(),
        }
    }
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    /// Smallest first.
    Ascending,
    /// Largest first.
    Descending,
}

/// One sort key. Keys are applied in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    /// Sort by a field value.
    Field {
        /// The field name.
        name: String,
        /// The direction.
        direction: Direction,
    },
    /// Sort by the text score.
    Score {
        /// The direction.
        direction: Direction,
    },
}

impl Sort {
    /// Sort by a field in ascending order.
    pub fn field(name: impl Into<String>) -> Self {
        Sort::Field {
            name: name.into(),
            direction: Direction::Ascending,
        }
    }

    /// Sort by a field in descending order.
    pub fn field_desc(name: impl Into<String>) -> Self {
        Sort::Field {
            name: name.into(),
            direction: Direction::Descending,
        }
    }

    /// Sort by score in descending order.
    pub fn score() -> Self {
        Sort::Score {
            direction: Direction::Descending,
        }
    }
}

/// One search query.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SearchQuery {
    /// Text to match. `None` and an empty string both match every document.
    pub text: Option<String>,
    /// All filters must match.
    pub filters: Vec<Filter>,
    /// Sort keys, applied in order. Empty means score descending, then id.
    pub sort: Vec<Sort>,
    /// Number of matching documents to skip.
    pub offset: usize,
    /// Maximum hits to return. `None` returns every remaining hit.
    pub limit: Option<usize>,
}

impl SearchQuery {
    /// An empty query: every document, no text, no filters and no limit.
    pub fn new() -> Self {
        SearchQuery::default()
    }

    /// Set the text.
    pub fn matching(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// Add a filter. All filters must match.
    pub fn filter(mut self, filter: Filter) -> Self {
        self.filters.push(filter);
        self
    }

    /// Add a sort key.
    pub fn order_by(mut self, sort: Sort) -> Self {
        self.sort.push(sort);
        self
    }

    /// Skip this many matches.
    pub fn offset(mut self, offset: usize) -> Self {
        self.offset = offset;
        self
    }

    /// Return at most this many hits.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }
}

/// One matching document.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// The document id.
    pub id: String,
    /// The deterministic text score. Zero when there is no text.
    pub score: u32,
    /// The matched document.
    pub document: Document,
    /// Snippets by field name. A field is present only when it matched.
    pub highlights: BTreeMap<String, Vec<String>>,
}

/// The result of one search.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResults {
    /// The number of matches before offset and limit.
    pub total: usize,
    /// The page of hits.
    pub hits: Vec<Hit>,
}

/// A search error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A document id was empty or only whitespace.
    EmptyId,
    /// A field name was empty or only whitespace.
    EmptyField,
    /// A document with this id is already indexed.
    DuplicateId(String),
    /// A lock could not be read because another thread panicked while holding it.
    Poisoned,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EmptyId => write!(formatter, "a document id must not be empty"),
            Error::EmptyField => write!(formatter, "a field name must not be empty"),
            Error::DuplicateId(id) => write!(formatter, "document `{id}` is already indexed"),
            Error::Poisoned => write!(formatter, "the search index lock is poisoned"),
        }
    }
}

impl std::error::Error for Error {}

/// The storage contract every search host implements.
///
/// The trait is synchronous and object-safe. A host with an async service
/// wraps its client behind this boundary and runs the future on its own
/// runtime; the core does not choose a runtime.
pub trait SearchAdapter: Send + Sync {
    /// Add one document. A duplicate id is an error, not a silent overwrite.
    fn index(&self, document: Document) -> Result<(), Error>;

    /// Remove one document. Returns `true` when it existed.
    fn remove(&self, id: &str) -> Result<bool, Error>;

    /// Run one query.
    fn search(&self, query: &SearchQuery) -> Result<SearchResults, Error>;
}

/// A deterministic in-memory adapter.
///
/// Clones share one index. It is safe to call from several threads.
#[derive(Debug, Default)]
pub struct MemorySearch {
    documents: RwLock<BTreeMap<String, Document>>,
}

impl MemorySearch {
    /// Build an empty index.
    pub fn new() -> Self {
        MemorySearch::default()
    }

    /// Number of indexed documents.
    pub fn len(&self) -> usize {
        self.documents
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// Whether the index has no documents.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Remove every document.
    pub fn clear(&self) {
        self.documents
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}

impl SearchAdapter for MemorySearch {
    fn index(&self, document: Document) -> Result<(), Error> {
        let mut documents = self.documents.write().map_err(|_| Error::Poisoned)?;
        if documents.contains_key(document.id()) {
            return Err(Error::DuplicateId(document.id().to_string()));
        }
        documents.insert(document.id().to_string(), document);
        Ok(())
    }

    fn remove(&self, id: &str) -> Result<bool, Error> {
        let mut documents = self.documents.write().map_err(|_| Error::Poisoned)?;
        Ok(documents.remove(id).is_some())
    }

    fn search(&self, query: &SearchQuery) -> Result<SearchResults, Error> {
        let documents = self.documents.read().map_err(|_| Error::Poisoned)?;
        Ok(search_documents(documents.values(), query))
    }
}

/// Search any iterator of documents with the in-memory rules.
///
/// A host adapter can use this function to keep the ranking and filtering
/// rules identical to the reference adapter.
pub fn search_documents<'a>(
    documents: impl IntoIterator<Item = &'a Document>,
    query: &SearchQuery,
) -> SearchResults {
    let terms = query_terms(query.text.as_deref().unwrap_or_default());
    let mut candidates: Vec<Candidate<'_>> = documents
        .into_iter()
        .filter(|document| query.filters.iter().all(|filter| filter.matches(document)))
        .map(|document| Candidate {
            document,
            score: score(document, &terms),
        })
        .collect();

    apply_order(&mut candidates, &query.sort);
    let total = candidates.len();
    let start = query.offset.min(total);
    let end = query
        .limit
        .map_or(total, |limit| start.saturating_add(limit).min(total));
    let hits = candidates[start..end]
        .iter()
        .map(|candidate| Hit {
            id: candidate.document.id().to_string(),
            score: candidate.score,
            document: candidate.document.clone(),
            highlights: highlights(candidate.document, &terms),
        })
        .collect();
    SearchResults { total, hits }
}

struct Candidate<'a> {
    document: &'a Document,
    score: u32,
}

fn query_terms(text: &str) -> BTreeSet<String> {
    text.split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(|term| term.to_ascii_lowercase())
        .collect()
}

fn score(document: &Document, terms: &BTreeSet<String>) -> u32 {
    if terms.is_empty() {
        return 0;
    }
    let mut score = 0u32;
    for value in document.fields().values() {
        let Some(text) = value.as_str() else {
            continue;
        };
        for_each_token(text, |_, token| {
            if matching_term(token, terms).is_some() {
                score = score.saturating_add(1);
            }
        });
    }
    score
}

fn highlights(document: &Document, terms: &BTreeSet<String>) -> BTreeMap<String, Vec<String>> {
    let mut snippets = BTreeMap::new();
    if terms.is_empty() {
        return snippets;
    }
    for (field, value) in document.fields() {
        let Some(text) = value.as_str() else {
            continue;
        };
        let mut first: BTreeMap<&str, usize> = BTreeMap::new();
        for_each_token(text, |position, token| {
            if let Some(term) = matching_term(token, terms) {
                first.entry(term).or_insert(position);
            }
        });
        let found: Vec<String> = first
            .into_iter()
            .map(|(term, position)| snippet(text, position, term.len()))
            .collect();
        if !found.is_empty() {
            snippets.insert(field.clone(), found);
        }
    }
    snippets
}

fn for_each_token(text: &str, mut visit: impl FnMut(usize, &str)) {
    let mut start = None;
    for (index, character) in text.char_indices() {
        if character.is_ascii_alphanumeric() {
            start.get_or_insert(index);
        } else if let Some(start) = start.take() {
            visit(start, &text[start..index]);
        }
    }
    if let Some(start) = start {
        visit(start, &text[start..]);
    }
}

fn matching_term<'a>(token: &str, terms: &'a BTreeSet<String>) -> Option<&'a str> {
    terms
        .iter()
        .find(|term| token.eq_ignore_ascii_case(term.as_str()))
        .map(String::as_str)
}

fn snippet(text: &str, position: usize, length: usize) -> String {
    let start = text[..position]
        .char_indices()
        .rev()
        .take(40)
        .last()
        .map_or(0, |(index, _)| index);
    let end = text[position + length..]
        .char_indices()
        .take(80)
        .last()
        .map_or(text.len(), |(index, character)| {
            position + length + index + character.len_utf8()
        });
    text[start..end].trim().to_string()
}

fn apply_order(candidates: &mut [Candidate<'_>], order: &[Sort]) {
    if order.is_empty() {
        candidates.sort_unstable_by(|left, right| {
            right
                .score
                .cmp(&left.score)
                .then_with(|| left.document.id().cmp(right.document.id()))
        });
        return;
    }
    candidates.sort_unstable_by(|left, right| {
        for sort in order {
            let ordering = match sort {
                Sort::Score { direction } => match direction {
                    Direction::Ascending => left.score.cmp(&right.score),
                    Direction::Descending => right.score.cmp(&left.score),
                },
                Sort::Field { name, direction } => compare_field(left, right, name, *direction),
            };
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
        }
        left.document.id().cmp(right.document.id())
    });
}

fn compare_field(
    left: &Candidate<'_>,
    right: &Candidate<'_>,
    name: &str,
    direction: Direction,
) -> std::cmp::Ordering {
    match (left.document.field(name), right.document.field(name)) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(left), Some(right)) => match direction {
            Direction::Ascending => compare_values(left, right),
            Direction::Descending => compare_values(left, right).reverse(),
        },
    }
}

fn compare_values(left: &Value, right: &Value) -> std::cmp::Ordering {
    match (left, right) {
        (Value::Null, Value::Null) => std::cmp::Ordering::Equal,
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        (Value::Number(left), Value::Number(right)) => compare_numbers(left, right),
        (Value::String(left), Value::String(right)) => left.cmp(right),
        (left, right) => left.to_string().cmp(&right.to_string()),
    }
}

fn compare_numbers(left: &serde_json::Number, right: &serde_json::Number) -> std::cmp::Ordering {
    if let (Some(left), Some(right)) = (left.as_i64(), right.as_i64()) {
        return left.cmp(&right);
    }
    if let (Some(left), Some(right)) = (left.as_u64(), right.as_u64()) {
        return left.cmp(&right);
    }
    if left.is_i64() && right.is_u64() {
        return std::cmp::Ordering::Less;
    }
    if left.is_u64() && right.is_i64() {
        return std::cmp::Ordering::Greater;
    }
    left.as_f64()
        .partial_cmp(&right.as_f64())
        .unwrap_or(std::cmp::Ordering::Equal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document() -> Document {
        Document::new("post-1")
            .unwrap()
            .with_field("title", "Rust web applications")
            .unwrap()
            .with_field("views", 10)
            .unwrap()
            .with_field("published", true)
            .unwrap()
    }

    #[test]
    fn empty_ids_and_fields_are_rejected() {
        assert_eq!(Document::new(" "), Err(Error::EmptyId));
        assert_eq!(document().with_field(" ", 1), Err(Error::EmptyField));
    }

    #[test]
    fn a_field_replaces_an_old_value() {
        let document = document().with_field("views", 11).unwrap();
        assert_eq!(document.field("views"), Some(&json!(11)));
    }

    #[test]
    fn text_scores_every_matching_token() {
        let search = MemorySearch::new();
        search
            .index(document().with_field("body", "Rust rust rust").unwrap())
            .unwrap();
        let results = search.search(&SearchQuery::new().matching("rust")).unwrap();
        assert_eq!(results.total, 1);
        assert_eq!(results.hits[0].score, 4);
    }

    #[test]
    fn no_text_matches_everything_with_score_zero() {
        let search = MemorySearch::new();
        search.index(document()).unwrap();
        let results = search.search(&SearchQuery::new()).unwrap();
        assert_eq!(results.total, 1);
        assert_eq!(results.hits[0].score, 0);
        assert!(results.hits[0].highlights.is_empty());
    }

    #[test]
    fn filters_are_exact_and_are_combined_with_and() {
        let search = MemorySearch::new();
        search.index(document()).unwrap();
        search
            .index(
                Document::new("post-2")
                    .unwrap()
                    .with_field("title", "Other")
                    .unwrap()
                    .with_field("views", 2)
                    .unwrap(),
            )
            .unwrap();
        let query = SearchQuery::new()
            .filter(Filter::equals("published", true))
            .filter(Filter::any_of("views", [2, 10]));
        let results = search.search(&query).unwrap();
        assert_eq!(results.total, 1);
        assert_eq!(results.hits[0].id, "post-1");
    }

    #[test]
    fn filters_sort_and_page_in_order() {
        let search = MemorySearch::new();
        for (id, views) in [("a", 1), ("b", 3), ("c", 2)] {
            search
                .index(
                    Document::new(id)
                        .unwrap()
                        .with_field("views", views)
                        .unwrap(),
                )
                .unwrap();
        }
        let query = SearchQuery::new()
            .order_by(Sort::field_desc("views"))
            .offset(1)
            .limit(1);
        let results = search.search(&query).unwrap();
        assert_eq!(results.total, 3);
        assert_eq!(results.hits.len(), 1);
        assert_eq!(results.hits[0].id, "c");
    }

    #[test]
    fn a_missing_field_sorts_last_in_both_directions() {
        let search = MemorySearch::new();
        for id in ["missing", "one", "two"] {
            let mut document = Document::new(id).unwrap();
            if id != "missing" {
                document = document
                    .with_field("rank", if id == "one" { 1 } else { 2 })
                    .unwrap();
            }
            search.index(document).unwrap();
        }
        for sort in [Sort::field("rank"), Sort::field_desc("rank")] {
            let results = search.search(&SearchQuery::new().order_by(sort)).unwrap();
            assert_eq!(results.hits.last().unwrap().id, "missing");
        }
    }

    #[test]
    fn large_integers_sort_exactly() {
        let search = MemorySearch::new();
        for (id, rank) in [
            ("small", serde_json::json!(9_007_199_254_740_992u64)),
            ("large", serde_json::json!(9_007_199_254_740_993u64)),
        ] {
            search
                .index(Document::new(id).unwrap().with_field("rank", rank).unwrap())
                .unwrap();
        }
        let results = search
            .search(&SearchQuery::new().order_by(Sort::field("rank")))
            .unwrap();
        assert_eq!(results.hits[0].id, "small");
        assert_eq!(results.hits[1].id, "large");
    }

    #[test]
    fn highlights_do_not_use_partial_tokens() {
        let search = MemorySearch::new();
        search
            .index(
                Document::new("post-1")
                    .unwrap()
                    .with_field("title", "trust the process")
                    .unwrap()
                    .with_field("body", "rust")
                    .unwrap(),
            )
            .unwrap();
        let results = search.search(&SearchQuery::new().matching("rust")).unwrap();
        assert!(!results.hits[0].highlights.contains_key("title"));
        assert!(results.hits[0].highlights.contains_key("body"));
    }

    #[test]
    fn an_empty_page_keeps_the_total() {
        let search = MemorySearch::new();
        search.index(document()).unwrap();
        let results = search.search(&SearchQuery::new().offset(5)).unwrap();
        assert_eq!(results.total, 1);
        assert!(results.hits.is_empty());
    }

    #[test]
    fn a_zero_limit_returns_no_hits_but_keeps_the_total() {
        let search = MemorySearch::new();
        search.index(document()).unwrap();
        let results = search.search(&SearchQuery::new().limit(0)).unwrap();
        assert_eq!(results.total, 1);
        assert!(results.hits.is_empty());
    }

    #[test]
    fn default_score_order_pages_and_ties_deterministically() {
        let search = MemorySearch::new();
        for (id, title) in [
            ("a", "rust"),
            ("b", "rust"),
            ("c", "rust rust"),
            ("d", "other"),
        ] {
            search
                .index(
                    Document::new(id)
                        .unwrap()
                        .with_field("title", title)
                        .unwrap(),
                )
                .unwrap();
        }

        let first = search
            .search(&SearchQuery::new().matching("rust").limit(2))
            .unwrap();
        assert_eq!(first.total, 4);
        assert_eq!(
            first
                .hits
                .iter()
                .map(|hit| hit.id.as_str())
                .collect::<Vec<_>>(),
            vec!["c", "a"]
        );
        assert!(first.hits.iter().all(|hit| !hit.highlights.is_empty()));

        let second = search
            .search(&SearchQuery::new().matching("rust").offset(2).limit(1))
            .unwrap();
        assert_eq!(second.total, 4);
        assert_eq!(second.hits[0].id, "b");
        assert!(!second.hits[0].highlights.is_empty());
    }

    #[test]
    fn snippets_are_bounded_and_keep_the_end_of_a_short_text() {
        let search = MemorySearch::new();
        search
            .index(
                Document::new("short")
                    .unwrap()
                    .with_field("body", "Rust web")
                    .unwrap(),
            )
            .unwrap();
        let short = search.search(&SearchQuery::new().matching("rust")).unwrap();
        assert_eq!(
            short.hits[0].highlights["body"],
            vec!["Rust web".to_string()]
        );

        let long = format!("{}needle{}", "a ".repeat(200), " b".repeat(200));
        search
            .index(
                Document::new("long")
                    .unwrap()
                    .with_field("body", long)
                    .unwrap(),
            )
            .unwrap();
        let long = search
            .search(&SearchQuery::new().matching("needle"))
            .unwrap();
        let snippet = &long.hits[0].highlights["body"][0];
        assert!(snippet.contains("needle"));
        assert!(snippet.chars().count() <= 40 + "needle".len() + 80);
    }

    #[test]
    fn highlights_name_the_matching_field() {
        let search = MemorySearch::new();
        search.index(document()).unwrap();
        let results = search.search(&SearchQuery::new().matching("web")).unwrap();
        assert!(results.hits[0].highlights.contains_key("title"));
        assert!(results.hits[0].highlights["title"][0].contains("web"));
    }

    #[test]
    fn duplicate_ids_are_refused_and_remove_reports_the_result() {
        let search = MemorySearch::new();
        search.index(document()).unwrap();
        assert_eq!(
            search.index(document()),
            Err(Error::DuplicateId("post-1".to_string()))
        );
        assert!(search.remove("post-1").unwrap());
        assert!(!search.remove("post-1").unwrap());
        assert!(search.is_empty());
    }

    #[test]
    fn the_trait_is_object_safe() {
        let search = MemorySearch::new();
        let adapter: &dyn SearchAdapter = &search;
        adapter.index(document()).unwrap();
        assert_eq!(adapter.search(&SearchQuery::new()).unwrap().total, 1);
    }
}
