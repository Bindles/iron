//! Pure hot-reload decisions shared by the host and the browser client.
//!
//! The browser client in `live.js` is plain JavaScript that Rattle-style
//! proofs cannot reach. These functions are the shipped decision tables as
//! total, panic-free Rust: every input returns an in-place action or a known
//! full-reload reason, and an unknown change never reaches an in-place path.
//! The host validates reports against the same reason list, and the fixture
//! `tests/decisions_cases.json` is checked by both the Rust and Bun tests so
//! the two sides stay in step.
//!
//! Contracts use the fixed sections `Requires`, `Ensures`, `Panics`, `Effects`
//! and `Termination`. A precondition is the caller's contract, not a runtime
//! check; every function here accepts all values of its parameter types.

/// Every reason a generation can reload the page.
///
/// The order matches `live.js` and the server's report validation.
pub const RELOAD_REASONS: &[&str] = &[
    "asset",
    "unknown-change",
    "style-unavailable",
    "no-dom",
    "no-baseline",
    "no-baseline-stamp",
    "baseline-race",
    "fetch-failed",
    "non-html",
    "redirected",
    "missing-document",
    "document-changed",
    "head-changed",
    "inline-style-csp",
    "script-changed",
    "shape-changed",
    "template-changed",
    "server-restarted",
];

/// A reason code for a full page reload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReloadReason {
    /// A public asset changed.
    Asset,
    /// The status named a change kind the client does not know.
    UnknownChange,
    /// A style change cannot be swapped in place.
    StyleUnavailable,
    /// The page has no DOM or parser available.
    NoDom,
    /// The page has no baseline document.
    NoBaseline,
    /// The baseline or document has no generation stamp.
    NoBaselineStamp,
    /// The baseline generation and the document generation differ.
    BaselineRace,
    /// The new HTML could not be fetched.
    FetchFailed,
    /// The new response is not HTML.
    NonHtml,
    /// The new response redirected away from the page.
    Redirected,
    /// The parsed document is missing a required part.
    MissingDocument,
    /// The document root element changed.
    DocumentChanged,
    /// The `<head>` changed in a way the patch cannot apply.
    HeadChanged,
    /// Inline `<style>` text changed under the CSP guard.
    InlineStyleCsp,
    /// A script changed.
    ScriptChanged,
    /// The DOM shape changed in a way the patch cannot apply.
    ShapeChanged,
    /// A `<template>` changed without a content fragment.
    TemplateChanged,
    /// The server restarted with a new session.
    ServerRestarted,
}

impl ReloadReason {
    /// The wire code for this reason.
    ///
    /// # Requires
    /// None. Every [`ReloadReason`] value is accepted.
    ///
    /// # Ensures
    /// Returns one of [`RELOAD_REASONS`], and the same code that
    /// [`ReloadReason::from_code`] parses back to this value.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None. This is a pure mapping.
    ///
    /// # Termination
    /// Returns after one match.
    pub fn as_str(self) -> &'static str {
        match self {
            ReloadReason::Asset => "asset",
            ReloadReason::UnknownChange => "unknown-change",
            ReloadReason::StyleUnavailable => "style-unavailable",
            ReloadReason::NoDom => "no-dom",
            ReloadReason::NoBaseline => "no-baseline",
            ReloadReason::NoBaselineStamp => "no-baseline-stamp",
            ReloadReason::BaselineRace => "baseline-race",
            ReloadReason::FetchFailed => "fetch-failed",
            ReloadReason::NonHtml => "non-html",
            ReloadReason::Redirected => "redirected",
            ReloadReason::MissingDocument => "missing-document",
            ReloadReason::DocumentChanged => "document-changed",
            ReloadReason::HeadChanged => "head-changed",
            ReloadReason::InlineStyleCsp => "inline-style-csp",
            ReloadReason::ScriptChanged => "script-changed",
            ReloadReason::ShapeChanged => "shape-changed",
            ReloadReason::TemplateChanged => "template-changed",
            ReloadReason::ServerRestarted => "server-restarted",
        }
    }

    /// Parse one reason code.
    ///
    /// # Requires
    /// None. Any string is accepted.
    ///
    /// # Ensures
    /// Returns `Some` only for a code in [`RELOAD_REASONS`], and the result
    /// for a code from [`ReloadReason::as_str`] is that value. Any other
    /// string, including an empty string or mixed case, returns `None`.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None. This is a pure comparison chain.
    ///
    /// # Termination
    /// Returns after at most one comparison per variant.
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "asset" => Some(ReloadReason::Asset),
            "unknown-change" => Some(ReloadReason::UnknownChange),
            "style-unavailable" => Some(ReloadReason::StyleUnavailable),
            "no-dom" => Some(ReloadReason::NoDom),
            "no-baseline" => Some(ReloadReason::NoBaseline),
            "no-baseline-stamp" => Some(ReloadReason::NoBaselineStamp),
            "baseline-race" => Some(ReloadReason::BaselineRace),
            "fetch-failed" => Some(ReloadReason::FetchFailed),
            "non-html" => Some(ReloadReason::NonHtml),
            "redirected" => Some(ReloadReason::Redirected),
            "missing-document" => Some(ReloadReason::MissingDocument),
            "document-changed" => Some(ReloadReason::DocumentChanged),
            "head-changed" => Some(ReloadReason::HeadChanged),
            "inline-style-csp" => Some(ReloadReason::InlineStyleCsp),
            "script-changed" => Some(ReloadReason::ScriptChanged),
            "shape-changed" => Some(ReloadReason::ShapeChanged),
            "template-changed" => Some(ReloadReason::TemplateChanged),
            "server-restarted" => Some(ReloadReason::ServerRestarted),
            _ => None,
        }
    }
}

impl std::fmt::Display for ReloadReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Whether `reason` is one of [`RELOAD_REASONS`].
///
/// # Requires
/// None. Any string is accepted.
///
/// # Ensures
/// Returns `true` exactly when `reason` equals one entry of
/// [`RELOAD_REASONS`], matching the case exactly.
///
/// # Panics
/// Never.
///
/// # Effects
/// None.
///
/// # Termination
/// Scans the fixed 18-entry list once.
pub fn is_reload_reason(reason: &str) -> bool {
    RELOAD_REASONS.contains(&reason)
}

/// Options for [`change_plan`].
///
/// The defaults match a page that can patch in place: styles are swappable,
/// the page has a DOM and a baseline, the route is not skipped and there is
/// no baseline reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangePlanOptions {
    /// Whether the page has a usable same-origin stylesheet.
    pub style_swappable: bool,
    /// Whether the changed route does not cover the current page.
    pub route_skipped: bool,
    /// Whether the page has a DOM and a parser.
    pub has_dom: bool,
    /// Whether the page has a baseline document.
    pub has_baseline: bool,
    /// The baseline reason, when the baseline is stamped but not clean.
    pub baseline_reason: Option<ReloadReason>,
}

impl Default for ChangePlanOptions {
    fn default() -> Self {
        ChangePlanOptions {
            style_swappable: true,
            route_skipped: false,
            has_dom: true,
            has_baseline: true,
            baseline_reason: None,
        }
    }
}

/// What the client does for one status change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangePlan {
    /// Rewrite stylesheet links in place.
    Styles,
    /// Swap styles, then patch markup in place.
    MarkupStyle,
    /// Patch changed text and attributes in place.
    Markup,
    /// The changed route does not cover this page; do nothing.
    Skip,
    /// Reload the page with a known reason.
    Reload(ReloadReason),
}

impl ChangePlan {
    /// The action code for an in-place plan, or `None` for a reload.
    ///
    /// # Requires
    /// None. Every [`ChangePlan`] value is accepted.
    ///
    /// # Ensures
    /// Returns `Some("styles")`, `Some("markup-style")`, `Some("markup")` or
    /// `Some("skip")` for the matching action, and `None` for
    /// [`ChangePlan::Reload`].
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns after one match.
    pub fn action_code(self) -> Option<&'static str> {
        match self {
            ChangePlan::Styles => Some("styles"),
            ChangePlan::MarkupStyle => Some("markup-style"),
            ChangePlan::Markup => Some("markup"),
            ChangePlan::Skip => Some("skip"),
            ChangePlan::Reload(_) => None,
        }
    }

    /// The reload reason for a reload plan, or `None` for an in-place plan.
    ///
    /// # Requires
    /// None. Every [`ChangePlan`] value is accepted.
    ///
    /// # Ensures
    /// Returns `Some(reason)` exactly for [`ChangePlan::Reload`] and `None`
    /// for every action.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns after one match.
    pub fn reload_reason(self) -> Option<ReloadReason> {
        match self {
            ChangePlan::Reload(reason) => Some(reason),
            _ => None,
        }
    }
}

/// The single client decision table for one status change.
///
/// # Requires
/// None. Any change code and options are accepted.
///
/// # Ensures
/// - `"style"`: [`ChangePlan::Reload`] with [`ReloadReason::StyleUnavailable`]
///   when styles are not swappable, else [`ChangePlan::Styles`].
/// - `"markup-style"`: style-unavailable first, then [`ChangePlan::Styles`]
///   for a skipped route, then `no-dom`, then `no-baseline`, then the given
///   baseline reason, else [`ChangePlan::MarkupStyle`].
/// - `"markup"`: [`ChangePlan::Skip`] for a skipped route, then `no-dom`,
///   then `no-baseline`, then the given baseline reason, else
///   [`ChangePlan::Markup`].
/// - `"build"`: `no-dom`, then `no-baseline`, then the given baseline reason,
///   else [`ChangePlan::Markup`]. A skipped route does not skip a build.
/// - `"asset"`: [`ChangePlan::Reload`] with [`ReloadReason::Asset`].
/// - Any other change, including the empty string and mixed case:
///   [`ChangePlan::Reload`] with [`ReloadReason::UnknownChange`].
///
/// Every result is either a known in-place action or a [`ReloadReason`];
/// unknown input never reaches an in-place path.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. This is a pure decision.
///
/// # Termination
/// Returns after at most three comparisons.
pub fn change_plan(change: &str, options: ChangePlanOptions) -> ChangePlan {
    use ChangePlan::{Markup, MarkupStyle, Reload, Skip, Styles};
    match change {
        "style" => {
            if !options.style_swappable {
                return Reload(ReloadReason::StyleUnavailable);
            }
            Styles
        }
        "markup-style" => {
            if !options.style_swappable {
                return Reload(ReloadReason::StyleUnavailable);
            }
            if options.route_skipped {
                return Styles;
            }
            shared_patch_block(options, MarkupStyle)
        }
        "markup" => {
            if options.route_skipped {
                return Skip;
            }
            shared_patch_block(options, Markup)
        }
        "build" => shared_patch_block(options, Markup),
        "asset" => Reload(ReloadReason::Asset),
        _ => Reload(ReloadReason::UnknownChange),
    }
}

/// The shared `markup`/`build`/`markup-style` tail: DOM, baseline, then the
/// baseline reason, else the in-place action.
fn shared_patch_block(options: ChangePlanOptions, action: ChangePlan) -> ChangePlan {
    if !options.has_dom {
        return ChangePlan::Reload(ReloadReason::NoDom);
    }
    if !options.has_baseline {
        return ChangePlan::Reload(ReloadReason::NoBaseline);
    }
    if let Some(reason) = options.baseline_reason {
        return ChangePlan::Reload(reason);
    }
    action
}

/// Why a baseline cannot be patched, or `None` when both stamps agree.
///
/// # Requires
/// None. Missing stamps are `None`.
///
/// # Ensures
/// - When either argument is `None`, returns
///   `Some(ReloadReason::NoBaselineStamp)`.
/// - When both are `Some` and unequal, returns
///   `Some(ReloadReason::BaselineRace)`.
/// - When both are `Some` and equal, returns `None`.
///
/// # Panics
/// Never.
///
/// # Effects
/// None.
///
/// # Termination
/// Returns after at most two comparisons.
pub fn baseline_generation_reason(
    baseline_generation: Option<u64>,
    current_document_generation: Option<u64>,
) -> Option<ReloadReason> {
    let (Some(baseline), Some(current)) = (baseline_generation, current_document_generation) else {
        return Some(ReloadReason::NoBaselineStamp);
    };
    if baseline != current {
        return Some(ReloadReason::BaselineRace);
    }
    None
}

/// The facts behind the document-patch decision, in check order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DocumentPatchFacts {
    /// Both documents parsed and carry an element, head and body.
    pub has_document: bool,
    /// The two root elements have the same node name.
    pub same_root_node: bool,
    /// Inline `<style>` text differs.
    pub styles_changed: bool,
    /// The page's Content-Security-Policy guards inline styles.
    pub style_guard: bool,
    /// The `<head>` plan reason, or `None` when the head can be patched.
    pub head_plan_reason: Option<ReloadReason>,
    /// The generation stamp of the new document, when it has one.
    pub after_generation: Option<u64>,
    /// The generation the client has already seen, when it is a number.
    pub seen: Option<u64>,
}

/// The reload reason for a parsed baseline/new document pair before any DOM
/// patch runs, or `None` when the pair can be diffed safely.
///
/// # Requires
/// None. Every [`DocumentPatchFacts`] value is accepted.
///
/// # Ensures
/// Checked in this fixed order:
/// 1. `!has_document` -> [`ReloadReason::MissingDocument`].
/// 2. `!same_root_node` -> [`ReloadReason::DocumentChanged`].
/// 3. `styles_changed && style_guard` -> [`ReloadReason::InlineStyleCsp`].
/// 4. `head_plan_reason` -> that reason.
/// 5. `after_generation < seen` (both present) ->
///    [`ReloadReason::BaselineRace`].
/// 6. Otherwise `None`.
///
/// A later check never overrides an earlier one, and every non-`None` result
/// is a [`ReloadReason`].
///
/// # Panics
/// Never.
///
/// # Effects
/// None.
///
/// # Termination
/// Returns after at most five comparisons.
pub fn document_patch_decision(facts: DocumentPatchFacts) -> Option<ReloadReason> {
    if !facts.has_document {
        return Some(ReloadReason::MissingDocument);
    }
    if !facts.same_root_node {
        return Some(ReloadReason::DocumentChanged);
    }
    if facts.styles_changed && facts.style_guard {
        return Some(ReloadReason::InlineStyleCsp);
    }
    if let Some(reason) = facts.head_plan_reason {
        return Some(reason);
    }
    if let (Some(after), Some(seen)) = (facts.after_generation, facts.seen) {
        if after < seen {
            return Some(ReloadReason::BaselineRace);
        }
    }
    None
}

/// Whether a route pattern covers a pathname.
///
/// A literal segment matches itself, `:name` matches one segment and `*name`
/// matches the rest of the path (including no segments). Trailing slashes are
/// ignored and empty segments do not count.
///
/// # Requires
/// None. Any pathname and pattern are accepted.
///
/// # Ensures
/// - A pattern that does not start with `/` matches nothing.
/// - A `*` segment matches at any depth, including the empty tail.
/// - A `:name` segment matches any single segment.
/// - Otherwise every segment must match literally and the counts must be
///   equal.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Paths are split into borrowed slices.
///
/// # Termination
/// Scans each segment of the pattern once.
pub fn route_matches(pathname: &str, pattern: &str) -> bool {
    if !pattern.starts_with('/') {
        return false;
    }
    let clean_path = strip_trailing_slashes(pathname);
    let pattern_path = strip_trailing_slashes(pattern);
    let path_parts: Vec<&str> = clean_path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let pattern_parts: Vec<&str> = pattern_path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    for (index, part) in pattern_parts.iter().enumerate() {
        if part.starts_with('*') {
            return true;
        }
        let Some(path_part) = path_parts.get(index) else {
            return false;
        };
        if part.starts_with(':') {
            continue;
        }
        if part != path_part {
            return false;
        }
    }
    path_parts.len() == pattern_parts.len()
}

fn strip_trailing_slashes(value: &str) -> &str {
    if value.len() > 1 {
        value.trim_end_matches('/')
    } else {
        value
    }
}

/// The reload reason for a fetched response, or `None` when it is safe to
/// parse and patch.
///
/// # Requires
/// None. `page_url` should be an absolute URL; a relative or malformed page
/// URL yields [`ReloadReason::Redirected`], never a panic.
///
/// # Ensures
/// Checked in this fixed order:
/// 1. `!ok` -> [`ReloadReason::FetchFailed`].
/// 2. A `content_type` that does not contain `text/html` (case-insensitive)
///    -> [`ReloadReason::NonHtml`].
/// 3. A `final_url` that is empty is treated as `page_url`.
/// 4. An unparseable page or final URL -> [`ReloadReason::Redirected`].
/// 5. A different origin, path or query string ->
///    [`ReloadReason::Redirected`].
/// 6. Otherwise `None`.
///
/// Host and scheme comparisons ignore ASCII case; a root-relative final URL
/// resolves against the page origin.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. URL parts are small owned strings.
///
/// # Termination
/// Scans the two URLs once.
pub fn response_reason(
    ok: bool,
    content_type: Option<&str>,
    final_url: Option<&str>,
    page_url: &str,
) -> Option<ReloadReason> {
    if !ok {
        return Some(ReloadReason::FetchFailed);
    }
    let content_type = content_type.unwrap_or("").to_ascii_lowercase();
    if !content_type.contains("text/html") {
        return Some(ReloadReason::NonHtml);
    }
    let Some(page) = parse_absolute_url(page_url) else {
        return Some(ReloadReason::Redirected);
    };
    let input = final_url
        .filter(|value| !value.is_empty())
        .unwrap_or(page_url);
    let Some(final_parts) = resolve_url(input, &page) else {
        return Some(ReloadReason::Redirected);
    };
    if final_parts.origin != page.origin
        || final_parts.path != page.path
        || final_parts.search != page.search
    {
        return Some(ReloadReason::Redirected);
    }
    None
}

/// The generation a report may record: never ahead of the server generation.
///
/// # Requires
/// None. Any two generations are accepted.
///
/// # Ensures
/// Returns the smaller of `reported` and `current`, so the recorded
/// `last_reload.generation` can never pass the server's current generation.
///
/// # Panics
/// Never.
///
/// # Effects
/// None.
///
/// # Termination
/// Returns after one comparison.
pub fn bound_report_generation(reported: u64, current: u64) -> u64 {
    reported.min(current)
}

struct UrlParts {
    origin: String,
    path: String,
    search: String,
}

fn parse_absolute_url(input: &str) -> Option<UrlParts> {
    let (scheme, rest) = input.split_once("://")?;
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    {
        return None;
    }
    let rest = rest.split('#').next().unwrap_or(rest);
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return None;
    }
    let (path, search) = split_path_query(&rest[authority_end..]);
    let path = if path.is_empty() { "/" } else { path };
    Some(UrlParts {
        origin: format!(
            "{}://{}",
            scheme.to_ascii_lowercase(),
            authority.to_ascii_lowercase()
        ),
        path: path.to_string(),
        search: search.to_string(),
    })
}

fn resolve_url(input: &str, page: &UrlParts) -> Option<UrlParts> {
    let input = input.split('#').next().unwrap_or(input);
    if let Some(rest) = input.strip_prefix("//") {
        let scheme = page
            .origin
            .split_once("://")
            .map(|(scheme, _)| scheme)
            .unwrap_or("http");
        return parse_absolute_url(&format!("{scheme}://{rest}"));
    }
    if input.starts_with('/') {
        let (path, search) = split_path_query(input);
        return Some(UrlParts {
            origin: page.origin.clone(),
            path: path.to_string(),
            search: search.to_string(),
        });
    }
    parse_absolute_url(input)
}

fn split_path_query(after: &str) -> (&str, &str) {
    match after.split_once('?') {
        Some((path, _)) => (path, &after[path.len()..]),
        None => (after, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_code_round_trips_and_the_list_has_no_duplicates() {
        assert_eq!(RELOAD_REASONS.len(), 18);
        for (index, code) in RELOAD_REASONS.iter().enumerate() {
            assert!(is_reload_reason(code), "{code}");
            let reason = ReloadReason::from_code(code).expect("known code");
            assert_eq!(reason.as_str(), *code);
            assert_eq!(reason.to_string(), *code);
            assert!(!RELOAD_REASONS[..index].contains(code), "duplicate {code}");
        }
        assert!(!is_reload_reason(""));
        assert!(!is_reload_reason("Asset"));
        assert!(!is_reload_reason("made-up"));
        assert!(ReloadReason::from_code("made-up").is_none());
    }

    #[test]
    fn change_plan_never_sends_unknown_input_to_an_in_place_path() {
        for change in ["", "unknown", "Asset", "styles", "reload", "markup "] {
            assert_eq!(
                change_plan(change, ChangePlanOptions::default()),
                ChangePlan::Reload(ReloadReason::UnknownChange),
                "{change:?}"
            );
        }
        let action = change_plan("markup", ChangePlanOptions::default());
        assert_eq!(action.action_code(), Some("markup"));
        assert_eq!(action.reload_reason(), None);
        let reload = change_plan("asset", ChangePlanOptions::default());
        assert_eq!(reload.action_code(), None);
        assert_eq!(reload.reload_reason(), Some(ReloadReason::Asset));
    }

    #[test]
    fn change_plan_check_order_is_stable() {
        let options = ChangePlanOptions {
            style_swappable: false,
            route_skipped: true,
            has_dom: false,
            has_baseline: false,
            baseline_reason: Some(ReloadReason::BaselineRace),
        };
        assert_eq!(
            change_plan("markup-style", options),
            ChangePlan::Reload(ReloadReason::StyleUnavailable)
        );
        let options = ChangePlanOptions {
            style_swappable: true,
            ..options
        };
        assert_eq!(change_plan("markup-style", options), ChangePlan::Styles);
        let options = ChangePlanOptions {
            route_skipped: false,
            ..options
        };
        assert_eq!(
            change_plan("markup-style", options),
            ChangePlan::Reload(ReloadReason::NoDom)
        );
        let options = ChangePlanOptions {
            has_dom: true,
            ..options
        };
        assert_eq!(
            change_plan("markup-style", options),
            ChangePlan::Reload(ReloadReason::NoBaseline)
        );
        let options = ChangePlanOptions {
            has_baseline: true,
            ..options
        };
        assert_eq!(
            change_plan("markup-style", options),
            ChangePlan::Reload(ReloadReason::BaselineRace)
        );
    }

    #[test]
    fn route_matching_covers_literals_params_wildcards_and_slashes() {
        assert!(route_matches("/", "/"));
        assert!(route_matches("/about/", "/about"));
        assert!(route_matches("/about", "/about/"));
        assert!(route_matches("/posts/42", "/posts/:id"));
        assert!(route_matches("/posts/42", "/posts/:id/*rest"));
        assert!(route_matches("/files/a/b", "/files/*path"));
        assert!(!route_matches("/posts/42/edit", "/posts/:id"));
        assert!(!route_matches("/posts", "/posts/:id"));
        assert!(!route_matches("/about", "/"));
        assert!(!route_matches("/about", "about"));
    }

    #[test]
    fn baseline_stamps_are_checked_for_presence_and_equality() {
        assert_eq!(baseline_generation_reason(Some(3), Some(3)), None);
        assert_eq!(baseline_generation_reason(Some(0), Some(0)), None);
        assert_eq!(
            baseline_generation_reason(None, Some(3)),
            Some(ReloadReason::NoBaselineStamp)
        );
        assert_eq!(
            baseline_generation_reason(Some(3), None),
            Some(ReloadReason::NoBaselineStamp)
        );
        assert_eq!(
            baseline_generation_reason(Some(2), Some(3)),
            Some(ReloadReason::BaselineRace)
        );
        assert_eq!(
            baseline_generation_reason(Some(4), Some(3)),
            Some(ReloadReason::BaselineRace)
        );
    }

    #[test]
    fn response_reason_accepts_only_same_page_html() {
        assert_eq!(
            response_reason(
                true,
                Some("text/html"),
                Some("http://localhost:3000/page"),
                "http://localhost:3000/page"
            ),
            None
        );
        assert_eq!(
            response_reason(
                true,
                Some("TEXT/HTML; charset=utf-8"),
                None,
                "http://localhost:3000/page"
            ),
            None
        );
        assert_eq!(
            response_reason(
                true,
                Some("text/html"),
                Some("/page?x=1"),
                "http://localhost:3000/page?x=1"
            ),
            None
        );
        assert_eq!(
            response_reason(false, Some("text/html"), None, "http://localhost:3000/page"),
            Some(ReloadReason::FetchFailed)
        );
        assert_eq!(
            response_reason(true, Some("text/plain"), None, "http://localhost:3000/page"),
            Some(ReloadReason::NonHtml)
        );
        assert_eq!(
            response_reason(
                true,
                Some("text/html"),
                Some("http://localhost:3000/other"),
                "http://localhost:3000/page"
            ),
            Some(ReloadReason::Redirected)
        );
        assert_eq!(
            response_reason(
                true,
                Some("text/html"),
                Some("http://localhost:4000/page"),
                "http://localhost:3000/page"
            ),
            Some(ReloadReason::Redirected)
        );
        assert_eq!(
            response_reason(
                true,
                Some("text/html"),
                Some("http://localhost:3000/page?x=1"),
                "http://localhost:3000/page"
            ),
            Some(ReloadReason::Redirected)
        );
        assert_eq!(
            response_reason(true, Some("text/html"), None, "not a url"),
            Some(ReloadReason::Redirected)
        );
    }

    #[test]
    fn document_patch_decision_keeps_the_check_order() {
        let base = DocumentPatchFacts {
            has_document: true,
            same_root_node: true,
            ..DocumentPatchFacts::default()
        };
        assert_eq!(
            document_patch_decision(DocumentPatchFacts::default()),
            Some(ReloadReason::MissingDocument)
        );
        assert_eq!(
            document_patch_decision(DocumentPatchFacts {
                same_root_node: false,
                ..base
            }),
            Some(ReloadReason::DocumentChanged)
        );
        assert_eq!(
            document_patch_decision(DocumentPatchFacts {
                styles_changed: true,
                style_guard: true,
                head_plan_reason: Some(ReloadReason::HeadChanged),
                ..base
            }),
            Some(ReloadReason::InlineStyleCsp)
        );
        assert_eq!(
            document_patch_decision(DocumentPatchFacts {
                styles_changed: true,
                head_plan_reason: Some(ReloadReason::HeadChanged),
                ..base
            }),
            Some(ReloadReason::HeadChanged)
        );
        assert_eq!(
            document_patch_decision(DocumentPatchFacts {
                after_generation: Some(3),
                seen: Some(4),
                ..base
            }),
            Some(ReloadReason::BaselineRace)
        );
        assert_eq!(
            document_patch_decision(DocumentPatchFacts {
                after_generation: Some(4),
                seen: Some(4),
                ..base
            }),
            None
        );
        assert_eq!(document_patch_decision(base), None);
    }

    #[test]
    fn report_generation_never_passes_the_server_generation() {
        assert_eq!(bound_report_generation(4, 4), 4);
        assert_eq!(bound_report_generation(2, 4), 2);
        assert_eq!(bound_report_generation(99, 4), 4);
        assert_eq!(bound_report_generation(u64::MAX, 0), 0);
    }
}
