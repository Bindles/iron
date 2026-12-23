//! Pure Content-Security-Policy editing for the hot-reload refresh client.
//!
//! This crate is the executable policy record for `hotreload-axum`'s live
//! refresh. It parses a Content-Security-Policy, decides whether the injected
//! refresh client may run, and edits a policy only where the client needs one
//! of a few things: one SHA-256 hash for the inline client, one SHA-256 hash
//! for the injected overlay stylesheet when inline styles are not allowed, and
//! one narrow `connect-src` path each for the event stream, its fallback
//! status poll and the reload report endpoint. It never adds `'unsafe-inline'`,
//! a wildcard host or a whole-origin connection.
//!
//! The crate uses the contract structure borrowed from Rattle (Requires,
//! Ensures, Panics, Effects, Termination) without a Rattle or AnTT dependency.
//! Every public function is total and panic-free, with no I/O, clocks, locks or
//! global state. Bounded proofs live in `verification/kani/src/hotreload_csp.rs`;
//! contract-mutation tests live in `tests/contract_mutations.rs`.
//!
//! # Model
//!
//! A [`Policy`] is a list of [`Directive`] values. A directive has a name and a
//! list of source tokens. [`Policy::parse`] reads untrusted text and refuses
//! anything with a comma (a policy list, or a URL with a comma, cannot be
//! edited safely by guessing). [`Policy::directives`], [`Directive::name`] and
//! [`Directive::sources`] expose the logical record without exposing how it is
//! stored.

/// The path of the live-refresh event stream.
pub const EVENTS_PATH: &str = "/__hotreload/events";

/// The path of the reload report endpoint.
pub const REPORT_PATH: &str = "/__hotreload/report";

/// The path of the fallback status poll.
pub const STATUS_PATH: &str = "/__hotreload/status";

/// Wrap one SHA-256 hash name in quotes for a CSP source list.
///
/// # Requires
/// `hash_name` is `sha256-` followed by only standard base64 characters
/// (`A-Z`, `a-z`, `0-9`, `+`, `/`, `=`) and no whitespace. The
/// `hotreload-axum` host passes the output of its SHA-256/base64 calculation.
/// This is a caller contract, not a runtime check.
///
/// # Ensures
/// Returns `'<hash_name>'`: the result starts with `'sha256-`, ends with `'`,
/// and its interior contains only base64 characters and `-`. It is one valid
/// CSP source token: it contains no whitespace, `;`, `,` or inner `'`. It is
/// never `'unsafe-inline'`, `'self'` or `*`.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. This is a pure string construction.
///
/// # Termination
/// Returns after one allocation and copy proportional to `hash_name.len()`.
pub fn hash_source(hash_name: &str) -> String {
    let mut source = String::with_capacity(hash_name.len() + 2);
    source.push('\'');
    source.push_str(hash_name);
    source.push('\'');
    source
}

/// Whether a Host header value can be the host part of a CSP source.
///
/// # Requires
/// None.
///
/// # Ensures
/// Returns `true` if and only if `host` is non-empty and contains no character
/// that is whitespace or a control character, and none of
/// `/ \ ' " ; , ( ) * ? # @ %`. In particular `*` can never pass, so a host
/// cannot turn a path source into a wildcard host, and `;` or `,` can never
/// split one source into two. Returns `false` for the empty string.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. This is a pure predicate.
///
/// # Termination
/// Returns after at most one pass over `host.chars()`.
pub fn usable_host(host: &str) -> bool {
    !host.is_empty()
        && !host.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | '\'' | '"' | ';' | ',' | '(' | ')' | '*' | '?' | '#' | '@' | '%'
                )
        })
}

/// The CSP sources the refresh client needs for its host connections.
///
/// # Requires
/// None.
///
/// # Ensures
/// When `host` is `Some(host)` and [`usable_host`] accepts it, returns exactly
/// `[host + EVENTS_PATH, host + STATUS_PATH, host + REPORT_PATH]` (three
/// narrow path sources, never a whole origin). Otherwise returns exactly
/// `["'self'"]`. Every returned source is one valid CSP token with no
/// whitespace, `;` or `,`. A path source contains no `'` or `*`. No returned
/// source is `'unsafe-inline'`, `'none'` or `*`, so these values can never
/// widen a policy to inline script or a wildcard.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. This is a pure construction.
///
/// # Termination
/// Returns after copying the host at most three times and the three fixed
/// paths.
pub fn connect_sources(host: Option<&str>) -> Vec<String> {
    match host {
        Some(host) if usable_host(host) => vec![
            format!("{host}{EVENTS_PATH}"),
            format!("{host}{STATUS_PATH}"),
            format!("{host}{REPORT_PATH}"),
        ],
        _ => vec!["'self'".to_string()],
    }
}

/// One CSP directive: a name and its source tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directive {
    name: String,
    sources: Vec<String>,
}

impl Directive {
    /// Build a directive from tokens that already obey the CSP token grammar.
    ///
    /// # Requires
    /// `name` is non-empty. Each source is non-empty. None of them contains
    /// whitespace, `;` or `,`. [`Policy::parse`] always produces directives
    /// that meet this contract.
    ///
    /// # Ensures
    /// Returns a directive with exactly that name and those sources, in order.
    /// The caller can observe them through [`Directive::name`],
    /// [`Directive::sources`] or [`Policy::render`].
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns after copying the name and sources once.
    pub fn from_tokens(name: &str, sources: &[&str]) -> Directive {
        Directive {
            name: name.to_string(),
            sources: sources.iter().map(|source| (*source).to_string()).collect(),
        }
    }

    /// The directive name, such as `script-src`.
    ///
    /// # Requires
    /// The directive was built by [`Directive::from_tokens`] or
    /// [`Policy::parse`].
    ///
    /// # Ensures
    /// Returns the stored name. Directive lookups compare names
    /// case-insensitively; rendering keeps the original spelling.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns in constant time.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The directive source tokens, in policy order.
    ///
    /// # Requires
    /// The directive was built by [`Directive::from_tokens`] or
    /// [`Policy::parse`].
    ///
    /// # Ensures
    /// Returns the stored source tokens in their original order, verbatim.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns in constant time.
    pub fn sources(&self) -> &[String] {
        &self.sources
    }

    fn has_source(&self, source: &str) -> bool {
        self.sources
            .iter()
            .any(|value| value.eq_ignore_ascii_case(source))
    }

    fn has_nonce_or_hash(&self) -> bool {
        self.sources.iter().any(|value| {
            let lower = value.to_ascii_lowercase();
            lower.starts_with("'nonce-")
                || lower.starts_with("'sha256-")
                || lower.starts_with("'sha384-")
                || lower.starts_with("'sha512-")
        })
    }

    /// Add one source. `'none'` is removed because it only means "nothing"
    /// when it is the sole source; keeping it beside a real source reads as a
    /// contradiction even though browsers ignore it.
    fn add_source(&mut self, source: &str) {
        self.sources
            .retain(|value| !value.eq_ignore_ascii_case("'none'"));
        // Compare exactly for sources we add: a hash is case-sensitive, and a
        // different-case path is a different URL. Keywords keep the
        // case-insensitive checks above.
        if !self.sources.iter().any(|value| value == source) {
            self.sources.push(source.to_string());
        }
    }
}

/// A parsed Content-Security-Policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    directives: Vec<Directive>,
}

impl Policy {
    /// Parse one policy. Any comma is refused: it can separate policies, and
    /// it can also occur in a URL. Guessing wrong would corrupt the policy, so
    /// the page is left untouched.
    ///
    /// # Requires
    /// None. Any UTF-8 text is accepted.
    ///
    /// # Ensures
    /// Returns `None` if and only if `text` contains a comma. Otherwise
    /// returns `Some(policy)`: each `;`-separated part contributes one
    /// directive when it has a token (first token is the name, the rest are
    /// sources); empty or whitespace-only parts are skipped. The result is
    /// canonical: `Policy::parse(&policy.render()) == Some(policy)`.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns after one pass over `text`.
    pub fn parse(text: &str) -> Option<Policy> {
        if text.contains(',') {
            return None;
        }
        let mut directives = Vec::new();
        for part in text.split(';') {
            let mut tokens = part.split_whitespace();
            let Some(name) = tokens.next() else {
                continue;
            };
            directives.push(Directive {
                name: name.to_string(),
                sources: tokens.map(str::to_string).collect(),
            });
        }
        Some(Policy { directives })
    }

    /// Build a policy from directives that already obey the token grammar.
    ///
    /// # Requires
    /// Every directive was built by [`Directive::from_tokens`] and obeys its
    /// contract, or came from [`Policy::parse`].
    ///
    /// # Ensures
    /// Returns a policy with exactly those directives in the same order.
    /// `Policy::parse(&policy.render()) == Some(policy)`.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns in constant time; it moves the vector without copying tokens.
    pub fn from_directives(directives: Vec<Directive>) -> Policy {
        Policy { directives }
    }

    /// The logical policy record: the directives in policy order.
    ///
    /// # Requires
    /// The policy was produced by [`Policy::parse`] or
    /// [`Policy::from_directives`] with valid directives.
    ///
    /// # Ensures
    /// Returns the stored directives in order, including duplicates if the
    /// input contained them.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns in constant time.
    pub fn directives(&self) -> &[Directive] {
        &self.directives
    }

    /// Render the policy in canonical form.
    ///
    /// # Requires
    /// Every directive obeys [`Directive::from_tokens`]'s token contract.
    ///
    /// # Ensures
    /// Directives are joined with `"; "`. A directive with no sources renders
    /// as its name; otherwise its name, one space, and its sources joined with
    /// one space. The output contains no comma or `;` inside a token, parsing
    /// it again gives back the same policy, and rendering is deterministic.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns after one pass over the directives and sources.
    pub fn render(&self) -> String {
        self.directives
            .iter()
            .map(|directive| {
                if directive.sources.is_empty() {
                    directive.name.clone()
                } else {
                    format!("{} {}", directive.name, directive.sources.join(" "))
                }
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.directives
            .iter()
            .position(|directive| directive.name.eq_ignore_ascii_case(name))
    }

    fn script_index(&self) -> Option<usize> {
        self.find("script-src-elem")
            .or_else(|| self.find("script-src"))
            .or_else(|| self.find("default-src"))
    }

    fn connect_index(&self) -> Option<usize> {
        self.find("connect-src")
            .or_else(|| self.find("default-src"))
    }

    fn style_index(&self) -> Option<usize> {
        self.find("style-src-elem")
            .or_else(|| self.find("style-src"))
            .or_else(|| self.find("default-src"))
    }

    /// The directive a CSP2 browser uses when this policy has
    /// `style-src-elem`.
    fn style_fallback_index(&self) -> Option<usize> {
        let effective = self.style_index()?;
        if !self.directives[effective]
            .name
            .eq_ignore_ascii_case("style-src-elem")
        {
            return None;
        }
        self.find("style-src").or_else(|| self.find("default-src"))
    }

    /// A sandbox without scripts cannot run the client, and one without a
    /// same-origin context cannot read the status response. Either way, leave
    /// the page untouched rather than inject a client that cannot work.
    ///
    /// # Requires
    /// Every directive obeys [`Directive::from_tokens`]'s token contract.
    ///
    /// # Ensures
    /// Returns `true` if and only if a directive named `sandbox`
    /// (case-insensitive, first match) is present and does not list both
    /// `allow-scripts` and `allow-same-origin` (case-insensitive). A policy
    /// with no `sandbox` directive returns `false`.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns after one pass over the directives and the sandbox sources.
    pub fn sandboxed(&self) -> bool {
        let Some(index) = self.find("sandbox") else {
            return false;
        };
        let directive = &self.directives[index];
        !(directive.has_source("allow-scripts") && directive.has_source("allow-same-origin"))
    }

    /// The directive a CSP2 browser uses when this policy has
    /// `script-src-elem`. CSP3 browsers use `script-src-elem`; older ones fall
    /// back to `script-src`, then `default-src`.
    fn script_fallback_index(&self) -> Option<usize> {
        let effective = self.script_index()?;
        if !self.directives[effective]
            .name
            .eq_ignore_ascii_case("script-src-elem")
        {
            return None;
        }
        self.find("script-src").or_else(|| self.find("default-src"))
    }

    fn directive_allows_external(directive: &Directive) -> bool {
        !directive.has_source("'strict-dynamic'")
            && (directive.has_source("'self'") || directive.has_source("*"))
    }

    /// Whether the external client `<script src="/__hotreload.js">` is allowed.
    ///
    /// # Requires
    /// Every directive obeys [`Directive::from_tokens`]'s token contract.
    ///
    /// # Ensures
    /// Returns `true` when the policy has no `script-src-elem`, `script-src`
    /// or `default-src` directive. Otherwise the effective script directive
    /// (first of `script-src-elem`, `script-src`, `default-src`, matched
    /// case-insensitively) must list `'self'` or `*` and must not list
    /// `'strict-dynamic'`; when the effective directive is `script-src-elem`
    /// and a fallback (`script-src`, else `default-src`) exists, that fallback
    /// must meet the same rule. Keyword checks are case-insensitive.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns after one pass over the directives and the relevant sources.
    pub fn allows_external_client(&self) -> bool {
        let Some(index) = self.script_index() else {
            return true;
        };
        if !Self::directive_allows_external(&self.directives[index]) {
            return false;
        }
        if let Some(fallback) = self.script_fallback_index() {
            if !Self::directive_allows_external(&self.directives[fallback]) {
                return false;
            }
        }
        true
    }

    fn directive_allows_inline(directive: &Directive) -> bool {
        directive.has_source("'unsafe-inline'")
            && !directive.has_source("'strict-dynamic'")
            && !directive.has_nonce_or_hash()
    }

    /// Whether an inline `<script>` is allowed without adding a hash.
    ///
    /// # Requires
    /// Every directive obeys [`Directive::from_tokens`]'s token contract.
    ///
    /// # Ensures
    /// Returns `true` when the policy has no effective script directive.
    /// Otherwise each relevant directive (the effective one, plus the CSP2
    /// fallback when the effective one is `script-src-elem`) must list
    /// `'unsafe-inline'`, must not list `'strict-dynamic'`, and must not list
    /// a nonce or hash source (a token starting, case-insensitively, with
    /// `'nonce-`, `'sha256-`, `'sha384-` or `'sha512-`). A directive that lists
    /// `'unsafe-inline'` beside a nonce, hash or `'strict-dynamic'` does not
    /// allow inline script, because browsers ignore `'unsafe-inline'` then.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns after one pass over the directives and the relevant sources.
    pub fn allows_inline_client(&self) -> bool {
        let Some(index) = self.script_index() else {
            return true;
        };
        if !Self::directive_allows_inline(&self.directives[index]) {
            return false;
        }
        if let Some(fallback) = self.script_fallback_index() {
            if !Self::directive_allows_inline(&self.directives[fallback]) {
                return false;
            }
        }
        true
    }

    /// Whether the injected inline `<style>` element is allowed without adding
    /// a hash.
    ///
    /// # Requires
    /// Every directive obeys [`Directive::from_tokens`]'s token contract.
    ///
    /// # Ensures
    /// Returns `true` when the policy has no effective style directive.
    /// Otherwise each relevant directive (the effective one, plus the CSP2
    /// fallback when the effective one is `style-src-elem`) must list
    /// `'unsafe-inline'`, must not list `'strict-dynamic'`, and must not list
    /// a nonce or hash source. A directive that lists `'unsafe-inline'` beside
    /// a nonce, hash or `'strict-dynamic'` does not allow inline style,
    /// because browsers ignore `'unsafe-inline'` then.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns after one pass over the directives and the relevant sources.
    pub fn allows_inline_style(&self) -> bool {
        let Some(index) = self.style_index() else {
            return true;
        };
        if !Self::directive_allows_inline(&self.directives[index]) {
            return false;
        }
        if let Some(fallback) = self.style_fallback_index() {
            if !Self::directive_allows_inline(&self.directives[fallback]) {
                return false;
            }
        }
        true
    }

    /// Allow the one inline refresh client by adding its hash.
    ///
    /// # Requires
    /// `hash` is the output of [`hash_source`] for a valid digest: one quoted
    /// `'sha256-…'` source token with no whitespace, `;`, `,` or inner `'`.
    /// In particular it is not `'unsafe-inline'`, `'none'` or `*`. Every
    /// directive obeys [`Directive::from_tokens`]'s token contract.
    ///
    /// # Ensures
    /// * If the policy has no `script-src-elem`, `script-src` or `default-src`
    ///   directive, the policy is unchanged.
    /// * The effective script directive (first of `script-src-elem`,
    ///   `script-src`, `default-src`, matched case-insensitively) is edited
    ///   unless it already allows inline script by the per-directive rule of
    ///   [`Policy::allows_inline_client`]; then it stays byte-for-byte
    ///   unchanged, so existing inline scripts keep working.
    /// * Editing a `default-src` directive never changes `default-src`: a new
    ///   `script-src` directive is appended with the old `default-src` sources
    ///   and `hash`.
    /// * When the effective directive is `script-src-elem` and a CSP2 fallback
    ///   (`script-src`, else `default-src`) exists, the fallback is edited in
    ///   the same way, including a new `script-src` when it is `default-src`.
    /// * An edited directive loses every `'none'` source (case-insensitive)
    ///   and gains `hash` at the end unless that exact token is already
    ///   present. Existing sources keep their order.
    /// * No other directive changes. No source other than `hash` is added
    ///   anywhere, so `'unsafe-inline'` and `*` are never added. At most one
    ///   directive is appended, and only a `script-src`.
    /// * The edit is idempotent: calling `add_script_hash` twice with the same
    ///   `hash` produces the same policy as one call.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// Mutates this policy's directives; allocates while copying sources.
    ///
    /// # Termination
    /// Returns after one pass over the directives and the sources of the
    /// edited directives.
    pub fn add_script_hash(&mut self, hash: &str) {
        let Some(index) = self.script_index() else {
            return;
        };
        self.add_script_hash_to(index, hash);
        if let Some(fallback) = self.script_fallback_index() {
            self.add_script_hash_to(fallback, hash);
        }
    }

    fn add_script_hash_to(&mut self, index: usize, hash: &str) {
        // Do not add a hash to a directive that already allows inline script:
        // the presence of a hash would make `'unsafe-inline'` ignored and
        // could break the page's other inline scripts.
        if Self::directive_allows_inline(&self.directives[index]) {
            return;
        }
        if self.find("default-src") == Some(index) {
            let mut directive = Directive {
                name: "script-src".to_string(),
                sources: self.directives[index].sources.clone(),
            };
            directive.add_source(hash);
            self.directives.push(directive);
        } else {
            self.directives[index].add_source(hash);
        }
    }

    /// Allow the one injected inline stylesheet, with the same fallback rules
    /// as the script hash.
    ///
    /// # Requires
    /// `hash` is one quoted hash source from [`hash_source`], and every
    /// directive obeys [`Directive::from_tokens`]'s token contract.
    ///
    /// # Ensures
    /// * Let the effective style directive be the first `style-src-elem`,
    ///   `style-src` or `default-src` (matched case-insensitively). If none
    ///   exists, the policy is unchanged.
    /// * An effective directive that already allows inline style (see
    ///   [`Policy::allows_inline_style`]) is not changed.
    /// * When the effective directive is `default-src`, a new `style-src`
    ///   directive is appended with the `default-src` sources and `hash`; the
    ///   `default-src` directive itself is unchanged.
    /// * Otherwise `hash` is added to the effective directive and, when the
    ///   effective directive is `style-src-elem` and a fallback exists, to the
    ///   fallback too (creating `style-src` from `default-src` when needed).
    /// * Adding `hash` removes any `'none'` source and never adds
    ///   `'unsafe-inline'`, a wildcard or another token. Existing sources keep
    ///   their order and an exact duplicate hash is not added.
    /// * No other directive changes, and the edit is idempotent.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// Mutates this policy's directives; allocates while copying sources.
    ///
    /// # Termination
    /// Returns after one pass over the directives and the edited sources.
    pub fn add_style_hash(&mut self, hash: &str) {
        let Some(index) = self.style_index() else {
            return;
        };
        self.add_style_hash_to(index, hash);
        if let Some(fallback) = self.style_fallback_index() {
            self.add_style_hash_to(fallback, hash);
        }
    }

    fn add_style_hash_to(&mut self, index: usize, hash: &str) {
        if Self::directive_allows_inline(&self.directives[index]) {
            return;
        }
        if self.find("default-src") == Some(index) {
            let mut directive = Directive {
                name: "style-src".to_string(),
                sources: self.directives[index].sources.clone(),
            };
            directive.add_source(hash);
            self.directives.push(directive);
        } else {
            self.directives[index].add_source(hash);
        }
    }

    /// Let the refresh client reach one host route.
    ///
    /// # Requires
    /// `source` is one element of [`connect_sources`]'s output for some host:
    /// either `'self'` or a usable host joined to a path. In particular it is
    /// not `'unsafe-inline'`, `'none'`, `'unsafe-eval'`, a nonce or hash, or
    /// `*`, and it contains no whitespace, `;`, `,` or inner `'`. Every
    /// directive obeys [`Directive::from_tokens`]'s token contract.
    ///
    /// # Ensures
    /// * Let the effective connect directive be the first `connect-src`, else
    ///   `default-src` (matched case-insensitively). If neither exists, the
    ///   policy is unchanged.
    /// * If that directive already lists `'self'` or `*` (case-insensitive),
    ///   the policy is unchanged: no source, including `'none'`, is removed or
    ///   added.
    /// * Otherwise, a `connect-src` directive is edited in place: it loses
    ///   every `'none'` source (case-insensitive) and gains `source` at the
    ///   end unless that exact token is already present. Existing sources keep
    ///   their order.
    /// * When only `default-src` exists, no `default-src` source changes: a new
    ///   `connect-src` directive is appended with the old `default-src` sources
    ///   and `source`.
    /// * No other directive changes. No source other than `source` is added
    ///   anywhere, so `'unsafe-inline'`, `*` and whole origins are never added
    ///   by this function. At most one directive is appended, and only a
    ///   `connect-src`.
    /// * The edit is idempotent: calling `ensure_connect` twice with the same
    ///   `source` produces the same policy as one call.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// Mutates this policy's directives; allocates while copying sources.
    ///
    /// # Termination
    /// Returns after one pass over the directives and the sources of the
    /// edited directive.
    pub fn ensure_connect(&mut self, source: &str) {
        let Some(index) = self.connect_index() else {
            return;
        };
        if self.directives[index].has_source("'self'") || self.directives[index].has_source("*") {
            return;
        }
        if self.find("connect-src") == Some(index) {
            self.directives[index].add_source(source);
        } else {
            let mut directive = Directive {
                name: "connect-src".to_string(),
                sources: self.directives[index].sources.clone(),
            };
            directive.add_source(source);
            self.directives.push(directive);
        }
    }
}
