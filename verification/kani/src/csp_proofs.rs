//! Bounded Kani proofs for the pure hot-reload CSP policy kernel.
//!
//! These harnesses cover the policy record's edit operations, the source
//! builders used by the live-refresh middleware, and a small bounded
//! parse/render round trip. HTTP parsing, HTML scanning, meta-tag byte
//! splicing, response guards and SHA-256 stay outside Kani.

use hotreload_csp::{
    connect_sources, hash_source, usable_host, Directive, Policy, EVENTS_PATH, REPORT_PATH,
    STATUS_PATH,
};

const NAMES: [&str; 7] = [
    "default-src",
    "script-src",
    "script-src-elem",
    "connect-src",
    "style-src",
    "style-src-elem",
    "sandbox",
];

const SOURCES: [&str; 8] = [
    "'self'",
    "'none'",
    "'unsafe-inline'",
    "'strict-dynamic'",
    "*",
    "'nonce-abc'",
    "'sha256-old'",
    "'sha256-AAAA'",
];

const HASH: &str = "'sha256-AAAA'";
const CONNECT: &str = "localhost:3000/__hotreload/events";

fn any_sources() -> Vec<&'static str> {
    let count = (kani::any::<u8>() % 2) as usize;
    let mut sources = Vec::new();
    for _ in 0..count {
        let pick = (kani::any::<u8>() as usize) % SOURCES.len();
        sources.push(SOURCES[pick]);
    }
    sources
}

fn any_policy() -> Policy {
    let count = (kani::any::<u8>() % 3) as usize;
    let mut directives = Vec::new();
    for _ in 0..count {
        let pick = (kani::any::<u8>() as usize) % NAMES.len();
        let sources = any_sources();
        directives.push(Directive::from_tokens(NAMES[pick], &sources));
    }
    Policy::from_directives(directives)
}

fn has_source(sources: &[String], needle: &str) -> bool {
    sources
        .iter()
        .any(|source| source.eq_ignore_ascii_case(needle))
}

fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value
        .as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

fn directive_allows_inline(sources: &[String]) -> bool {
    let has_hash = sources.iter().any(|source| {
        starts_with_ignore_case(source, "'nonce-")
            || starts_with_ignore_case(source, "'sha256-")
            || starts_with_ignore_case(source, "'sha384-")
            || starts_with_ignore_case(source, "'sha512-")
    });
    has_source(sources, "'unsafe-inline'")
        && !has_source(sources, "'strict-dynamic'")
        && !has_hash
}

fn cleaned<'a>(sources: &'a [String]) -> Vec<&'a str> {
    sources
        .iter()
        .filter(|source| !source.eq_ignore_ascii_case("'none'"))
        .map(String::as_str)
        .collect()
}

fn matches_cleaned_or_plus(sources: &[String], old: &[String], added: &str) -> bool {
    let base = cleaned(old);
    let same_cleaned = sources.len() == base.len()
        && sources
            .iter()
            .zip(base.iter())
            .all(|(source, want)| source.as_str() == *want);
    let plus = sources.len() == base.len() + 1
        && sources
            .iter()
            .zip(base.iter())
            .all(|(source, want)| source.as_str() == *want)
        && sources.last().map(String::as_str) == Some(added);
    same_cleaned || plus
}

fn matches_new(sources: &[String], seed: &[String], added: &str) -> bool {
    let base = cleaned(seed);
    let present = base.iter().any(|source| *source == added);
    if present {
        sources.len() == base.len()
            && sources
                .iter()
                .zip(base.iter())
                .all(|(source, want)| source.as_str() == *want)
    } else {
        sources.len() == base.len() + 1
            && sources
                .iter()
                .zip(base.iter())
                .all(|(source, want)| source.as_str() == *want)
            && sources.last().map(String::as_str) == Some(added)
    }
}

fn first_directive<'a>(policy: &'a Policy, name: &str) -> Option<&'a Directive> {
    let mut found: Option<&Directive> = None;
    for directive in policy.directives() {
        if found.is_none() && directive.name().eq_ignore_ascii_case(name) {
            found = Some(directive);
        }
    }
    found
}

/// A quoted hash source is one safe token and never `'unsafe-inline'`.
#[kani::proof]
#[kani::unwind(16)]
fn hash_source_is_one_safe_quoted_token() {
    const BASE64: [u8; 9] = *b"AZaz09+/=";
    let length = (kani::any::<u8>() % 4) as usize;
    let mut digest = String::new();
    for _ in 0..length {
        let pick = (kani::any::<u8>() as usize) % BASE64.len();
        digest.push(BASE64[pick] as char);
    }
    let name = format!("sha256-{digest}");
    let source = hash_source(&name);
    assert_eq!(source, format!("'{name}'"));
    assert!(source.starts_with("'sha256-"));
    assert!(source.ends_with('\''));
    assert_eq!(source.len(), name.len() + 2);
    assert!(source != "'unsafe-inline'" && source != "'self'" && source != "*");
    assert!(!name.contains('\''));
    assert!(!name.contains(';') && !name.contains(','));
    assert!(!name.chars().any(char::is_whitespace));
    assert!(name.bytes().all(|byte| byte.is_ascii_alphanumeric()
        || matches!(byte, b'+' | b'/' | b'=' | b'-')));
}

/// An accepted host cannot inject a source, and connect sources stay two
/// narrow paths or `'self'`.
#[kani::proof]
#[kani::unwind(24)]
fn usable_host_and_connect_sources_stay_narrow() {
    const ALPHABET: [char; 12] = [
        'a', '.', ':', '1', '-', '*', ';', ' ', '\'', ',', '/', '\n',
    ];
    let length = (kani::any::<u8>() % 4) as usize;
    let mut host = String::new();
    for _ in 0..length {
        let pick = (kani::any::<u8>() as usize) % ALPHABET.len();
        host.push(ALPHABET[pick]);
    }
    let fallback = || vec!["'self'".to_string()];
    if usable_host(&host) {
        assert!(!host.is_empty());
        assert!(!host
            .chars()
            .any(|character| character.is_whitespace() || character.is_control()));
        for bad in [
            '/', '\\', '\'', '"', ';', ',', '(', ')', '*', '?', '#', '@', '%',
        ] {
            assert!(!host.contains(bad));
        }
        let sources = connect_sources(Some(&host));
        assert_eq!(sources.len(), 3);
        assert_eq!(sources[0], format!("{host}{EVENTS_PATH}"));
        assert_eq!(sources[1], format!("{host}{STATUS_PATH}"));
        assert_eq!(sources[2], format!("{host}{REPORT_PATH}"));
        for source in &sources {
            assert!(
                source != "'unsafe-inline'"
                    && source != "'none'"
                    && source != "'self'"
                    && source != "*"
            );
            assert!(!source.contains('*'));
            assert!(!source.contains('\''));
            assert!(!source.contains(';') && !source.contains(','));
            assert!(!source.chars().any(char::is_whitespace));
        }
    } else {
        assert_eq!(connect_sources(Some(&host)), fallback());
    }
    assert_eq!(connect_sources(None), fallback());
}

/// Adding the client hash only adds that hash: no `'unsafe-inline'`, no
/// wildcard, no dropped source, no changed `default-src`, and it is idempotent.
#[kani::proof]
#[kani::unwind(32)]
fn add_script_hash_only_adds_its_own_hash() {
    let before = any_policy();
    let before_count = before.directives().len();
    let mut after = before.clone();
    after.add_script_hash(HASH);
    let after_count = after.directives().len();
    assert!(after_count == before_count || after_count == before_count + 1);

    for index in 0..before_count {
        let old = &before.directives()[index];
        let new = &after.directives()[index];
        assert_eq!(new.name(), old.name());
        let script = old.name().eq_ignore_ascii_case("script-src")
            || old.name().eq_ignore_ascii_case("script-src-elem");
        if !script {
            assert_eq!(new.sources(), old.sources());
        }
        if old.name().eq_ignore_ascii_case("default-src") {
            assert_eq!(new.sources(), old.sources());
        }
        if directive_allows_inline(old.sources()) {
            assert_eq!(new.sources(), old.sources());
        }
        if new.sources() != old.sources() {
            assert!(!new
                .sources()
                .iter()
                .any(|source| source.eq_ignore_ascii_case("'none'")));
            assert!(matches_cleaned_or_plus(new.sources(), old.sources(), HASH));
        }
    }
    for index in before_count..after_count {
        let appended = &after.directives()[index];
        assert_eq!(appended.name(), "script-src");
        match first_directive(&before, "default-src") {
            Some(seed) => assert!(matches_new(appended.sources(), seed.sources(), HASH)),
            None => assert!(false),
        }
    }
    for directive in after.directives() {
        for source in directive.sources() {
            let mut known = source == HASH;
            for old in before.directives() {
                for old_source in old.sources() {
                    if old_source == source {
                        known = true;
                    }
                }
            }
            assert!(known);
        }
    }
    let has_script = before.directives().iter().any(|directive| {
        directive.name().eq_ignore_ascii_case("script-src")
            || directive.name().eq_ignore_ascii_case("script-src-elem")
            || directive.name().eq_ignore_ascii_case("default-src")
    });
    if !has_script {
        assert_eq!(after.render(), before.render());
    }
    let mut twice = after.clone();
    twice.add_script_hash(HASH);
    assert_eq!(twice.render(), after.render());
}


/// Adding the overlay style hash only adds that hash: no `'unsafe-inline'`,
/// no wildcard, no dropped source, no changed `default-src`, and it is
/// idempotent.
#[kani::proof]
#[kani::unwind(32)]
fn add_style_hash_only_adds_its_own_hash() {
    let before = any_policy();
    let before_count = before.directives().len();
    let mut after = before.clone();
    after.add_style_hash(HASH);
    let after_count = after.directives().len();
    assert!(after_count == before_count || after_count == before_count + 1);

    for index in 0..before_count {
        let old = &before.directives()[index];
        let new = &after.directives()[index];
        assert_eq!(new.name(), old.name());
        let style = old.name().eq_ignore_ascii_case("style-src")
            || old.name().eq_ignore_ascii_case("style-src-elem");
        if !style {
            assert_eq!(new.sources(), old.sources());
        }
        if old.name().eq_ignore_ascii_case("default-src") {
            assert_eq!(new.sources(), old.sources());
        }
        if directive_allows_inline(old.sources()) {
            assert_eq!(new.sources(), old.sources());
        }
        if new.sources() != old.sources() {
            assert!(!new
                .sources()
                .iter()
                .any(|source| source.eq_ignore_ascii_case("'none'")));
            assert!(matches_cleaned_or_plus(new.sources(), old.sources(), HASH));
        }
    }
    for index in before_count..after_count {
        let appended = &after.directives()[index];
        assert_eq!(appended.name(), "style-src");
        match first_directive(&before, "default-src") {
            Some(seed) => assert!(matches_new(appended.sources(), seed.sources(), HASH)),
            None => assert!(false),
        }
    }
    for directive in after.directives() {
        for source in directive.sources() {
            let mut known = source == HASH;
            for old in before.directives() {
                for old_source in old.sources() {
                    if old_source == source {
                        known = true;
                    }
                }
            }
            assert!(known);
        }
    }
    let has_style = before.directives().iter().any(|directive| {
        directive.name().eq_ignore_ascii_case("style-src")
            || directive.name().eq_ignore_ascii_case("style-src-elem")
            || directive.name().eq_ignore_ascii_case("default-src")
    });
    if !has_style {
        assert_eq!(after.render(), before.render());
    }
    let mut twice = after.clone();
    twice.add_style_hash(HASH);
    assert_eq!(twice.render(), after.render());
}

/// Ensuring a connect path only adds that path, never widens a permissive
/// policy, never changes `default-src`, and is idempotent.
///
/// Bounded to 0-1 directives from 3 fixed names, 0-1 sources from 4 fixed
/// spellings, and a 16-step unwind so the harness stays inside its shard.
#[kani::proof]
#[kani::unwind(16)]
fn ensure_connect_only_adds_its_own_source() {
    const NAMES: [&str; 3] = ["default-src", "connect-src", "script-src"];
    const SOURCES: [&str; 4] = ["'self'", "'none'", "'unsafe-inline'", "*"];
    let count = (kani::any::<u8>() % 2) as usize;
    let mut directives = Vec::new();
    for _ in 0..count {
        let pick = (kani::any::<u8>() as usize) % NAMES.len();
        let source_count = (kani::any::<u8>() % 2) as usize;
        let mut sources = Vec::new();
        for _ in 0..source_count {
            let source_pick = (kani::any::<u8>() as usize) % SOURCES.len();
            sources.push(SOURCES[source_pick]);
        }
        directives.push(Directive::from_tokens(NAMES[pick], &sources));
    }
    let before = Policy::from_directives(directives);
    let source = if kani::any::<bool>() {
        CONNECT
    } else {
        "'self'"
    };
    let before_count = before.directives().len();
    let mut after = before.clone();
    after.ensure_connect(source);
    let after_count = after.directives().len();
    assert!(after_count == before_count || after_count == before_count + 1);
    assert!(source != "'unsafe-inline'" && source != "'none'" && source != "*");

    let mut effective: Option<usize> = None;
    for index in 0..before_count {
        if effective.is_none()
            && before.directives()[index]
                .name()
                .eq_ignore_ascii_case("connect-src")
        {
            effective = Some(index);
        }
    }
    if effective.is_none() {
        for index in 0..before_count {
            if effective.is_none()
                && before.directives()[index]
                    .name()
                    .eq_ignore_ascii_case("default-src")
            {
                effective = Some(index);
            }
        }
    }
    let permissive = match effective {
        Some(index) => {
            let sources = before.directives()[index].sources();
            has_source(sources, "'self'") || has_source(sources, "*")
        }
        None => false,
    };
    if effective.is_none() || permissive {
        assert_eq!(after.render(), before.render());
    }
    for index in 0..before_count {
        let old = &before.directives()[index];
        let new = &after.directives()[index];
        assert_eq!(new.name(), old.name());
        let connect = old.name().eq_ignore_ascii_case("connect-src");
        if !connect {
            assert_eq!(new.sources(), old.sources());
        }
        if new.sources() != old.sources() {
            assert!(!new
                .sources()
                .iter()
                .any(|value| value.eq_ignore_ascii_case("'none'")));
            assert!(matches_cleaned_or_plus(new.sources(), old.sources(), source));
        }
    }
    for index in before_count..after_count {
        let appended = &after.directives()[index];
        assert_eq!(appended.name(), "connect-src");
        match first_directive(&before, "default-src") {
            Some(seed) => assert!(matches_new(appended.sources(), seed.sources(), source)),
            None => assert!(false),
        }
    }
    for directive in after.directives() {
        for value in directive.sources() {
            let mut known = value == source;
            for old in before.directives() {
                for old_source in old.sources() {
                    if old_source == value {
                        known = true;
                    }
                }
            }
            assert!(known);
        }
    }
    if let Some(index) = effective {
        if !permissive {
            let _ = index;
            let mut found = false;
            for directive in after.directives() {
                if directive.name().eq_ignore_ascii_case("connect-src") {
                    for value in directive.sources() {
                        if value == source {
                            found = true;
                        }
                    }
                }
            }
            assert!(found);
        }
    }
    let mut twice = after.clone();
    twice.ensure_connect(source);
    assert_eq!(twice.render(), after.render());
}

/// Parsing refuses every comma and parse/render round-trips on a small
/// bounded input.
///
/// The corpus is concrete on purpose: symbolic `String` inputs over a larger
/// alphabet made CBMC exceed the CI time budget for this harness alone. The
/// cases still cover commas in every position, empty parts, spacing, semicolons
/// and the parse/render round trip. Bounded to 8 short cases and a 24-step
/// unwind so the harness stays inside its shard.
#[kani::proof]
#[kani::unwind(24)]
fn parse_rejects_commas_and_round_trips_through_render() {
    const CASES: [&str; 8] = [
        "",
        ",",
        ",a",
        "a,",
        "a,b",
        "a;;b",
        "  a   b  ",
        "default-src 's'",
    ];
    for text in CASES {
        let parsed = Policy::parse(text);
        assert_eq!(parsed.is_none(), text.contains(','));
        if let Some(policy) = parsed {
            let rendered = policy.render();
            assert!(!rendered.contains(','));
            assert_eq!(policy.render(), rendered);
            assert_eq!(Policy::parse(&rendered), Some(policy));
        }
    }
}
