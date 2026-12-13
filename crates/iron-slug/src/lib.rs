//! Stable, URL-safe slugs with history and redirect lookup.
//!
//! A slug is ASCII lowercase letters and digits joined by single hyphens. It
//! is safe in a path without escaping. The crate is framework-neutral: a web
//! host, a job or a CLI can use it, and an adapter can store the result in any
//! database.
//!
//! ```
//! use iron_slug::{Slug, Slugger};
//!
//! let slug = Slug::new("Café Déjà Vu").unwrap();
//! assert_eq!(slug.as_str(), "cafe-deja-vu");
//!
//! let slugger = Slugger::new(80);
//! let unique = slugger.unique("Hello World", |candidate| candidate == "hello-world").unwrap();
//! assert_eq!(unique.as_str(), "hello-world-2");
//! ```
//!
//! # Limits
//!
//! - **Latin text only.** Common Latin accents fold to ASCII. Other scripts
//!   are dropped, so a title written only in Chinese, Japanese or Cyrillic has
//!   no slug.
//! - **The slug is not a unique key by itself.** The database still owns the
//!   unique constraint. [`Slugger::unique`] is a helper; a concurrent writer
//!   can take the same candidate between the check and the insert.
//! - **History is in memory.** [`SlugHistory`] records old-to-current routes,
//!   but an application must persist that map if it must survive a restart.
//! - **No locale rules.** Folding is a fixed table, not full Unicode
//!   transliteration. A title in a language without a table entry becomes an
//!   empty slug and is an error at [`Slug::new`].

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

/// The default maximum slug length in bytes.
pub const DEFAULT_MAX_LEN: usize = 80;

/// The largest number of suffixes [`Slugger::unique`] tries before it stops.
const MAX_UNIQUE_ATTEMPTS: u32 = 1_000_000;

/// A non-empty, URL-safe slug.
///
/// The inner string is normalized by [`Slug::new`]. Constructing a value
/// directly is not possible, so code that receives a `Slug` can trust the
/// characters and the single-hyphen rule.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Slug(String);

impl Slug {
    /// Build a slug from text, using [`DEFAULT_MAX_LEN`].
    ///
    /// Returns [`Error::Empty`] when the text has no Latin letters or digits
    /// after folding. The result is ASCII lowercase and never starts or ends
    /// with a hyphen.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::Slug;
    ///
    /// assert_eq!(Slug::new("Hello, World!").unwrap().as_str(), "hello-world");
    /// assert!(Slug::new("!!!").is_err());
    /// ```
    pub fn new(input: &str) -> Result<Slug, Error> {
        Slug::with_max_len(input, DEFAULT_MAX_LEN)
    }

    /// Build a slug from text with an explicit byte limit.
    ///
    /// A limit of zero is [`Error::MaxLength`]. A limit that cuts every letter
    /// away is [`Error::Empty`]. The result is never longer than `max_len`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::Slug;
    ///
    /// let slug = Slug::with_max_len("Hello wonderful world", 12).unwrap();
    /// assert_eq!(slug.as_str(), "hello-wonder");
    /// assert_eq!(slug.len(), 12);
    /// ```
    pub fn with_max_len(input: &str, max_len: usize) -> Result<Slug, Error> {
        if max_len == 0 {
            return Err(Error::MaxLength);
        }
        let value = slugify_with_max_len(input, max_len);
        if value.is_empty() {
            Err(Error::Empty)
        } else {
            Ok(Slug(value))
        }
    }

    /// The normalized slug text.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::Slug;
    ///
    /// assert_eq!(Slug::new("A B").unwrap().as_str(), "a-b");
    /// ```
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consume the slug and return its string.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::Slug;
    ///
    /// assert_eq!(Slug::new("A B").unwrap().into_string(), "a-b");
    /// ```
    pub fn into_string(self) -> String {
        self.0
    }

    /// The slug length in bytes.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::Slug;
    ///
    /// assert_eq!(Slug::new("abc").unwrap().len(), 3);
    /// ```
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the slug is empty.
    ///
    /// A valid [`Slug`] is never empty. This method exists so the type follows
    /// the usual string-like API.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::Slug;
    ///
    /// assert!(!Slug::new("abc").unwrap().is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Display for Slug {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for Slug {
    type Err = Error;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Slug::new(input)
    }
}

/// Turn text into a bounded slug with the default limit.
///
/// This is the same normalization as [`Slug::new`], but an empty result is
/// returned as an empty string instead of an error. Use [`Slug::new`] when
/// the caller must reject a title with no Latin letters or digits.
///
/// # Examples
///
/// ```
/// use iron_slug::slugify;
///
/// assert_eq!(slugify("Café Déjà Vu"), "cafe-deja-vu");
/// assert_eq!(slugify("!!!"), "");
/// ```
pub fn slugify(input: &str) -> String {
    slugify_with_max_len(input, DEFAULT_MAX_LEN)
}

/// Turn text into a bounded slug with an explicit byte limit.
///
/// A zero limit returns an empty string. An empty result is also possible when
/// all characters are unsupported or punctuation. The result is never longer
/// than `max_len` bytes.
///
/// # Examples
///
/// ```
/// use iron_slug::slugify_with_max_len;
///
/// assert_eq!(slugify_with_max_len("Hello wonderful world", 12), "hello-wonder");
/// ```
pub fn slugify_with_max_len(input: &str, max_len: usize) -> String {
    if max_len == 0 {
        return String::new();
    }

    let mut output = String::with_capacity(input.len().min(max_len));
    let mut pending_hyphen = false;

    for character in input.to_lowercase().chars() {
        if is_combining_mark(character) {
            continue;
        }
        if character.is_ascii_alphanumeric() {
            if pending_hyphen && !output.is_empty() {
                output.push('-');
            }
            output.push(character);
            pending_hyphen = false;
        } else if let Some(folded) = fold_latin(character) {
            for folded_character in folded.chars() {
                if pending_hyphen && !output.is_empty() {
                    output.push('-');
                    pending_hyphen = false;
                }
                output.push(folded_character);
            }
            pending_hyphen = false;
        } else if !output.is_empty() {
            pending_hyphen = true;
        }
    }

    truncate(&output, max_len)
}

fn is_combining_mark(character: char) -> bool {
    matches!(character, '\u{0300}'..='\u{036f}')
}

/// Fold the common Latin letters used in European titles. Unknown characters
/// return `None`; the caller treats them as a word boundary.
fn fold_latin(character: char) -> Option<&'static str> {
    let folded = match character {
        'a' | 'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'c' | 'ç' | 'ć' | 'č' => "c",
        'd' | 'ď' | 'đ' | 'ð' => "d",
        'e' | 'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'g' | 'ğ' | 'ģ' => "g",
        'i' | 'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'l' | 'ł' | 'ľ' | 'ĺ' => "l",
        'n' | 'ñ' | 'ń' | 'ň' | 'ņ' => "n",
        'o' | 'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'r' | 'ŕ' | 'ř' => "r",
        's' | 'ś' | 'š' | 'ş' | 'ſ' => "s",
        't' | 'ť' | 'ţ' => "t",
        'u' | 'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'y' | 'ý' | 'ÿ' => "y",
        'z' | 'ź' | 'ž' | 'ż' => "z",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        'þ' => "th",
        'ĳ' => "ij",
        _ => return None,
    };
    Some(folded)
}

fn truncate(value: &str, max_len: usize) -> String {
    if value.len() <= max_len {
        return value.to_string();
    }
    // `value` is ASCII, so the byte index is also a character boundary.
    value[..max_len].trim_end_matches('-').to_string()
}

/// Fit a base slug and a suffix into `max_len`. Cut at a hyphen when that
/// leaves a whole word, so `hello-world` becomes `hello-2`, not `hello-w-2`.
fn fit_with_suffix(base: &str, suffix: &str, max_len: usize) -> Option<String> {
    if suffix.len() >= max_len {
        return None;
    }
    let available = max_len - suffix.len();
    if base.len() <= available {
        return Some(format!("{base}{suffix}"));
    }
    let prefix = truncate(base, available);
    if prefix.is_empty() {
        return None;
    }
    let cut = prefix
        .rfind('-')
        .filter(|index| *index > 0)
        .map_or(prefix.as_str(), |index| &prefix[..index]);
    Some(format!("{cut}{suffix}"))
}

/// Build slugs with one maximum length, including unique candidates.
///
/// # Examples
///
/// ```
/// use iron_slug::Slugger;
///
/// let slugger = Slugger::new(20);
/// let base = slugger.slug("Hello World").unwrap();
/// assert_eq!(base.as_str(), "hello-world");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slugger {
    max_len: usize,
}

impl Default for Slugger {
    fn default() -> Self {
        Slugger {
            max_len: DEFAULT_MAX_LEN,
        }
    }
}

impl Slugger {
    /// Build a slugger with a maximum length. Zero becomes one, because a
    /// slug must contain at least one character.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::Slugger;
    ///
    /// assert_eq!(Slugger::new(0).max_len(), 1);
    /// ```
    pub fn new(max_len: usize) -> Slugger {
        Slugger {
            max_len: max_len.max(1),
        }
    }

    /// The maximum slug length in bytes.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::Slugger;
    ///
    /// assert_eq!(Slugger::new(42).max_len(), 42);
    /// ```
    pub fn max_len(&self) -> usize {
        self.max_len
    }

    /// Build one slug from text.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::Slugger;
    ///
    /// let slug = Slugger::new(80).slug("Hello World").unwrap();
    /// assert_eq!(slug.as_str(), "hello-world");
    /// ```
    pub fn slug(&self, input: &str) -> Result<Slug, Error> {
        Slug::with_max_len(input, self.max_len)
    }

    /// Build a slug whose text is not already taken.
    ///
    /// The base slug is returned when `exists` is false for it. Otherwise the
    /// helper tries `-2`, `-3` and so on. The suffix is stable for the same
    /// input and the same set of taken slugs. When the suffix would cross the
    /// limit, the helper cuts at the last whole word; if no suffix can fit, it
    /// returns [`Error::Exhausted`].
    ///
    /// The check and the later insert are separate operations. A database
    /// unique constraint is still required.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::Slugger;
    ///
    /// let slugger = Slugger::new(80);
    /// let slug = slugger
    ///     .unique("Hello World", |candidate| candidate == "hello-world")
    ///     .unwrap();
    /// assert_eq!(slug.as_str(), "hello-world-2");
    /// ```
    pub fn unique<F>(&self, input: &str, mut exists: F) -> Result<Slug, Error>
    where
        F: FnMut(&str) -> bool,
    {
        let base = self.slug(input)?;
        if !exists(base.as_str()) {
            return Ok(base);
        }

        for number in 2..=MAX_UNIQUE_ATTEMPTS {
            let suffix = format!("-{number}");
            let candidate = match fit_with_suffix(base.as_str(), &suffix, self.max_len) {
                Some(candidate) => candidate,
                None => return Err(Error::Exhausted),
            };
            if !exists(&candidate) {
                // `fit_with_suffix` only returns ASCII letters, digits and
                // single hyphens, so this cannot fail.
                return Ok(Slug(candidate));
            }
        }
        Err(Error::Exhausted)
    }
}

/// A map of old slugs to the current slug.
///
/// The map follows chains, so `old -> middle -> current` resolves `old` to
/// `current`. Recording an edge that would create a cycle is an error. The
/// history is in memory; persist it with the application's own store if it
/// must survive a restart.
///
/// ```
/// use iron_slug::SlugHistory;
///
/// let mut history = SlugHistory::new();
/// history.record("old-post", "new-post").unwrap();
/// assert_eq!(history.target_of("old-post"), Some("new-post"));
/// ```
#[derive(Debug, Default)]
pub struct SlugHistory {
    redirects: HashMap<String, String>,
}

impl SlugHistory {
    /// Create an empty history.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::SlugHistory;
    ///
    /// assert!(SlugHistory::new().is_empty());
    /// ```
    pub fn new() -> SlugHistory {
        SlugHistory::default()
    }

    /// Record that `old` now points to `current`.
    ///
    /// Both values must already be valid slug text: ASCII lowercase letters,
    /// digits and single hyphens, with no leading or trailing hyphen. An edge
    /// from a slug to itself is ignored. An edge that closes a cycle is
    /// [`Error::Cycle`].
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::SlugHistory;
    ///
    /// let mut history = SlugHistory::new();
    /// history.record("old-post", "new-post").unwrap();
    /// assert_eq!(history.target_of("old-post"), Some("new-post"));
    /// ```
    pub fn record(&mut self, old: &str, current: &str) -> Result<(), Error> {
        if !is_slug_text(old) || !is_slug_text(current) {
            return Err(Error::InvalidSlug);
        }
        if old == current {
            return Ok(());
        }
        if self.reaches(current, old) {
            return Err(Error::Cycle);
        }
        self.redirects.insert(old.to_string(), current.to_string());
        Ok(())
    }

    /// Return the current slug for an old slug, following chains.
    ///
    /// Returns `None` for an unknown slug and for a cycle. A current slug that
    /// has no redirect is also `None`; use [`SlugHistory::contains`] if the
    /// caller needs to know whether an alias exists.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::SlugHistory;
    ///
    /// let mut history = SlugHistory::new();
    /// history.record("a", "b").unwrap();
    /// history.record("b", "c").unwrap();
    /// assert_eq!(history.target_of("a"), Some("c"));
    /// ```
    pub fn target_of<'a>(&'a self, old: &'a str) -> Option<&'a str> {
        let mut current = old;
        let mut steps = 0;
        while let Some(next) = self.redirects.get(current) {
            if next == old || steps >= self.redirects.len() {
                return None;
            }
            current = next;
            steps += 1;
        }
        if steps == 0 {
            None
        } else {
            Some(current)
        }
    }

    /// Remove one old slug from the history.
    ///
    /// Returns `true` when the slug was present. Removing an alias does not
    /// remove other aliases that point through it.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::SlugHistory;
    ///
    /// let mut history = SlugHistory::new();
    /// history.record("old", "new").unwrap();
    /// assert!(history.remove("old"));
    /// assert!(!history.remove("old"));
    /// ```
    pub fn remove(&mut self, old: &str) -> bool {
        self.redirects.remove(old).is_some()
    }

    /// Whether an old slug has a redirect record.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::SlugHistory;
    ///
    /// let mut history = SlugHistory::new();
    /// history.record("old", "new").unwrap();
    /// assert!(history.contains("old"));
    /// assert!(!history.contains("new"));
    /// ```
    pub fn contains(&self, old: &str) -> bool {
        self.redirects.contains_key(old)
    }

    /// The number of redirect records.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::SlugHistory;
    ///
    /// assert_eq!(SlugHistory::new().len(), 0);
    /// ```
    pub fn len(&self) -> usize {
        self.redirects.len()
    }

    /// Whether the history has no redirect records.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::SlugHistory;
    ///
    /// assert!(SlugHistory::new().is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.redirects.is_empty()
    }

    /// Iterate over the recorded old-to-current edges.
    ///
    /// Edges are not resolved here; use [`SlugHistory::target_of`] for the
    /// final target.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_slug::SlugHistory;
    ///
    /// let mut history = SlugHistory::new();
    /// history.record("old", "new").unwrap();
    /// assert_eq!(history.iter().collect::<Vec<_>>(), vec![("old", "new")]);
    /// ```
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.redirects
            .iter()
            .map(|(old, current)| (old.as_str(), current.as_str()))
    }

    fn reaches(&self, from: &str, target: &str) -> bool {
        let mut current = from;
        for _ in 0..=self.redirects.len() {
            if current == target {
                return true;
            }
            match self.redirects.get(current) {
                Some(next) => current = next,
                None => return false,
            }
        }
        false
    }
}

/// Whether text is already in the normalized slug form.
fn is_slug_text(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// A slug failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The input has no Latin letters or digits after folding.
    Empty,
    /// A zero maximum length is not a valid slug.
    MaxLength,
    /// The text is not a normalized slug.
    InvalidSlug,
    /// The requested redirect would create a cycle.
    Cycle,
    /// No unique suffix fits under the maximum length.
    Exhausted,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Empty => formatter.write_str("the input has no slug characters"),
            Error::MaxLength => formatter.write_str("a slug must have a positive maximum length"),
            Error::InvalidSlug => formatter.write_str("the text is not a normalized slug"),
            Error::Cycle => formatter.write_str("the redirect would create a cycle"),
            Error::Exhausted => formatter.write_str("no unique slug fits the maximum length"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_common_latin_accents() {
        assert_eq!(slugify("Café Déjà Vu"), "cafe-deja-vu");
        assert_eq!(slugify("Straße Æther Œuvre"), "strasse-aether-oeuvre");
        assert_eq!(slugify("Crème brûlée"), "creme-brulee");
    }

    #[test]
    fn returns_empty_for_punctuation_only() {
        assert_eq!(slugify("!!! --- ???"), "");
        assert_eq!(slugify("   "), "");
        assert!(matches!(Slug::new("!!!"), Err(Error::Empty)));
    }

    #[test]
    fn enforces_the_maximum_length() {
        let slug = Slug::with_max_len("Hello wonderful world", 12).unwrap();
        assert_eq!(slug.as_str(), "hello-wonder");
        assert_eq!(slug.len(), 12);
        assert_eq!(slugify_with_max_len("Hello", 0), "");
        assert!(matches!(
            Slug::with_max_len("Hello", 0),
            Err(Error::MaxLength)
        ));
    }

    #[test]
    fn adds_stable_unique_suffixes() {
        let slugger = Slugger::new(80);
        let mut taken = vec!["hello-world".to_string()];
        let first = slugger
            .unique("Hello World", |candidate| {
                taken.iter().any(|slug| slug == candidate)
            })
            .unwrap();
        assert_eq!(first.as_str(), "hello-world-2");
        taken.push(first.into_string());
        let second = slugger
            .unique("Hello World", |candidate| {
                taken.iter().any(|slug| slug == candidate)
            })
            .unwrap();
        assert_eq!(second.as_str(), "hello-world-3");
    }

    #[test]
    fn cuts_at_a_word_before_adding_a_suffix() {
        let slugger = Slugger::new(8);
        let slug = slugger
            .unique("Hello World", |candidate| candidate == "hello-wo")
            .unwrap();
        assert_eq!(slug.as_str(), "hello-2");
    }

    #[test]
    fn records_and_resolves_history() {
        let mut history = SlugHistory::new();
        history.record("old-post", "middle-post").unwrap();
        history.record("middle-post", "new-post").unwrap();
        assert_eq!(history.target_of("old-post"), Some("new-post"));
        assert_eq!(history.target_of("new-post"), None);
        assert!(history.contains("old-post"));
        assert_eq!(history.len(), 2);
        assert!(history.remove("old-post"));
        assert!(!history.contains("old-post"));
    }

    #[test]
    fn rejects_cycles() {
        let mut history = SlugHistory::new();
        history.record("a", "b").unwrap();
        assert!(matches!(history.record("b", "a"), Err(Error::Cycle)));
        assert_eq!(history.target_of("a"), Some("b"));
    }

    #[test]
    fn a_redundant_alias_can_be_shortened() {
        let mut history = SlugHistory::new();
        history.record("a", "b").unwrap();
        history.record("b", "c").unwrap();
        history.record("a", "c").unwrap();

        assert_eq!(history.target_of("a"), Some("c"));
        assert_eq!(history.target_of("b"), Some("c"));
        assert_eq!(history.len(), 2);
    }

    #[test]
    fn normalizes_case_and_punctuation() {
        assert_eq!(slugify("  HELLO,   World!  "), "hello-world");
        assert_eq!(slugify("don't stop"), "don-t-stop");
        assert_eq!(slugify("C++ & Rust"), "c-rust");
    }

    #[test]
    fn handles_combining_marks() {
        assert_eq!(slugify("e\u{301}"), "e");
        assert_eq!(slugify("A\u{030a}"), "a");
    }

    #[test]
    fn rejects_invalid_history_text() {
        let mut history = SlugHistory::new();
        assert!(matches!(
            history.record("Old", "new"),
            Err(Error::InvalidSlug)
        ));
        assert!(matches!(
            history.record("old", "new--post"),
            Err(Error::InvalidSlug)
        ));
    }

    #[test]
    fn exposes_display_and_parse() {
        let slug = Slug::new("Hello World").unwrap();
        assert_eq!(slug.to_string(), "hello-world");
        assert_eq!("Hello World".parse::<Slug>().unwrap(), slug);
    }
}
