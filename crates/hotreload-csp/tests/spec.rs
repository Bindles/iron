//! Specification tests for the pure hot-reload CSP policy record.

use hotreload_csp::{
    connect_sources, hash_source, usable_host, Directive, Policy, EVENTS_PATH, REPORT_PATH,
    STATUS_PATH,
};

const HASH_NAME: &str = "sha256-AAAA";
const HASH: &str = "'sha256-AAAA'";
const CONNECT: &str = "localhost:3000/__hotreload/events";

fn policy(text: &str) -> Policy {
    Policy::parse(text).expect("test policy parses")
}

fn view(policy: &Policy) -> Vec<(&str, Vec<&str>)> {
    policy
        .directives()
        .iter()
        .map(|directive| {
            (
                directive.name(),
                directive.sources().iter().map(String::as_str).collect(),
            )
        })
        .collect()
}

#[test]
fn parse_splits_directives_and_skips_empty_parts() {
    let parsed = policy("  ; default-src   'none' ;  script-src 'self' 'strict-dynamic' ; ");
    assert_eq!(
        view(&parsed),
        vec![
            ("default-src", vec!["'none'"]),
            ("script-src", vec!["'self'", "'strict-dynamic'"]),
        ]
    );
    assert_eq!(
        parsed.render(),
        "default-src 'none'; script-src 'self' 'strict-dynamic'"
    );
    assert_eq!(Policy::parse(&parsed.render()), Some(parsed));

    let sandbox = policy("sandbox");
    assert_eq!(view(&sandbox), vec![("sandbox", vec![])]);
    assert_eq!(sandbox.render(), "sandbox");
}

#[test]
fn parse_rejects_a_comma_even_inside_a_url() {
    assert!(Policy::parse("default-src 'none', script-src 'self'").is_none());
    assert!(Policy::parse("img-src https://cdn.example/a,b").is_none());
    assert!(Policy::parse("default-src 'none'").is_some());
}

#[test]
fn empty_policy_round_trips() {
    let empty = policy("  ; ; ");
    assert!(empty.directives().is_empty());
    assert_eq!(empty.render(), "");
    assert_eq!(Policy::parse(""), Some(empty.clone()));
    assert!(empty.allows_external_client());
    assert!(empty.allows_inline_client());
    assert!(!empty.sandboxed());
}

#[test]
fn render_and_parse_round_trip_is_canonical() {
    for text in [
        "default-src 'none'; script-src 'self' 'unsafe-inline'",
        "script-src-elem 'self'; default-src *",
        "sandbox allow-scripts allow-same-origin",
    ] {
        let parsed = policy(text);
        assert_eq!(parsed.render(), text);
        let reparsed = policy(&parsed.render());
        assert_eq!(reparsed, parsed);
        assert_eq!(reparsed.render(), parsed.render());
    }

    let built = Policy::from_directives(vec![
        Directive::from_tokens("default-src", &["'none'"]),
        Directive::from_tokens("script-src", &["'self'", HASH]),
    ]);
    assert_eq!(
        built.render(),
        "default-src 'none'; script-src 'self' 'sha256-AAAA'"
    );
    assert_eq!(Policy::parse(&built.render()), Some(built));
}

#[test]
fn sandboxed_requires_both_allow_scripts_and_allow_same_origin() {
    assert!(policy("sandbox").sandboxed());
    assert!(policy("sandbox allow-scripts").sandboxed());
    assert!(policy("sandbox allow-same-origin").sandboxed());
    assert!(policy("style-src 'none'; sandbox allow-scripts").sandboxed());
    assert!(!policy("sandbox allow-scripts allow-same-origin").sandboxed());
    assert!(!policy("sandbox allow-scripts allow-same-origin allow-forms").sandboxed());
    assert!(!policy("SANDBOX ALLOW-SCRIPTS allow-same-origin").sandboxed());
    assert!(!policy("default-src 'none'").sandboxed());
}

#[test]
fn external_client_requires_self_or_wildcard_without_strict_dynamic() {
    assert!(policy("img-src *").allows_external_client());
    assert!(policy("script-src 'self'").allows_external_client());
    assert!(policy("script-src *").allows_external_client());
    assert!(policy("SCRIPT-SRC 'SELF'").allows_external_client());
    assert!(!policy("script-src 'none'").allows_external_client());
    assert!(!policy("script-src 'self' 'strict-dynamic'").allows_external_client());
    assert!(policy("script-src-elem 'self'; script-src 'self'").allows_external_client());
    assert!(!policy("script-src-elem 'self'; script-src 'none'").allows_external_client());
    assert!(!policy("script-src-elem 'self'; default-src 'none'").allows_external_client());
    assert!(policy("script-src-elem *; script-src *").allows_external_client());
    assert!(
        !policy("script-src-elem 'self' 'strict-dynamic'; script-src 'self'")
            .allows_external_client()
    );
    assert!(policy("default-src 'self'").allows_external_client());
    assert!(!policy("default-src 'none'").allows_external_client());
}

#[test]
fn inline_client_requires_unsafe_inline_without_hash_nonce_or_strict_dynamic() {
    assert!(policy("img-src *").allows_inline_client());
    assert!(policy("script-src 'unsafe-inline'").allows_inline_client());
    assert!(policy("script-src 'UNSAFE-INLINE'").allows_inline_client());
    assert!(!policy("script-src 'self'").allows_inline_client());
    assert!(!policy("script-src 'unsafe-inline' 'strict-dynamic'").allows_inline_client());
    assert!(!policy("script-src 'unsafe-inline' 'nonce-abc'").allows_inline_client());
    assert!(!policy("script-src 'unsafe-inline' 'sha256-old'").allows_inline_client());
    assert!(!policy("script-src 'unsafe-inline' 'sha384-old'").allows_inline_client());
    assert!(!policy("script-src 'unsafe-inline' 'sha512-old'").allows_inline_client());
    assert!(
        policy("script-src-elem 'unsafe-inline'; script-src 'unsafe-inline'")
            .allows_inline_client()
    );
    assert!(!policy("script-src-elem 'unsafe-inline'; script-src 'self'").allows_inline_client());
    assert!(
        policy("script-src-elem 'unsafe-inline'; default-src 'unsafe-inline'")
            .allows_inline_client()
    );
}

#[test]
fn add_script_hash_to_a_strict_policy_creates_script_src_and_keeps_default_src() {
    let mut parsed = policy("default-src 'none' https://cdn.example");
    parsed.add_script_hash(HASH);
    assert_eq!(
        view(&parsed),
        vec![
            ("default-src", vec!["'none'", "https://cdn.example"]),
            ("script-src", vec!["https://cdn.example", HASH]),
        ]
    );
    assert_eq!(
        parsed.render(),
        "default-src 'none' https://cdn.example; script-src https://cdn.example 'sha256-AAAA'"
    );
    assert!(parsed.directives().iter().all(|directive| {
        !directive.name().eq_ignore_ascii_case("default-src")
            || directive.sources().iter().any(|source| source == "'none'")
    }));
}

#[test]
fn add_script_hash_edits_script_src_in_place_and_drops_none() {
    let mut parsed = policy("script-src 'self' 'none'");
    parsed.add_script_hash(HASH);
    assert_eq!(view(&parsed), vec![("script-src", vec!["'self'", HASH])]);

    let mut parsed = policy("script-src 'none'");
    parsed.add_script_hash(HASH);
    assert_eq!(view(&parsed), vec![("script-src", vec![HASH])]);
}

#[test]
fn add_script_hash_updates_script_src_elem_and_its_csp2_fallback() {
    let mut parsed = policy("script-src-elem 'none'; script-src 'self'");
    parsed.add_script_hash(HASH);
    assert_eq!(
        view(&parsed),
        vec![
            ("script-src-elem", vec![HASH]),
            ("script-src", vec!["'self'", HASH]),
        ]
    );

    let mut parsed = policy("script-src-elem 'self'; default-src 'none'");
    parsed.add_script_hash(HASH);
    assert_eq!(
        view(&parsed),
        vec![
            ("script-src-elem", vec!["'self'", HASH]),
            ("default-src", vec!["'none'"]),
            ("script-src", vec![HASH]),
        ]
    );
}

#[test]
fn add_script_hash_leaves_an_inline_policy_unchanged() {
    let mut parsed = policy("script-src 'unsafe-inline'");
    let before = parsed.clone();
    parsed.add_script_hash(HASH);
    assert_eq!(parsed, before);
    assert_eq!(parsed.render(), "script-src 'unsafe-inline'");
    assert!(parsed.allows_inline_client());
}

#[test]
fn add_script_hash_adds_when_strict_dynamic_suppresses_unsafe_inline() {
    let mut parsed = policy("script-src 'strict-dynamic' 'unsafe-inline'");
    parsed.add_script_hash(HASH);
    assert_eq!(
        view(&parsed),
        vec![(
            "script-src",
            vec!["'strict-dynamic'", "'unsafe-inline'", HASH]
        )]
    );
    assert!(!parsed.allows_inline_client());
}

#[test]
fn add_script_hash_is_idempotent_and_does_not_duplicate_a_present_hash() {
    let mut parsed = policy("script-src 'none' 'sha256-AAAA'");
    parsed.add_script_hash(HASH);
    assert_eq!(view(&parsed), vec![("script-src", vec![HASH])]);
    let once = parsed.clone();
    parsed.add_script_hash(HASH);
    assert_eq!(parsed, once);

    let mut parsed = policy("default-src 'none'");
    parsed.add_script_hash(HASH);
    let once = parsed.clone();
    parsed.add_script_hash(HASH);
    assert_eq!(parsed, once);
    assert_eq!(
        view(&parsed),
        vec![("default-src", vec!["'none'"]), ("script-src", vec![HASH]),]
    );
}

#[test]
fn add_script_hash_leaves_a_policy_without_script_directives_unchanged() {
    let mut parsed = policy("style-src 'unsafe-inline'; img-src *");
    let before = parsed.clone();
    parsed.add_script_hash(HASH);
    assert_eq!(parsed, before);
}

#[test]
fn ensure_connect_edits_connect_src_and_drops_none() {
    let mut parsed = policy("connect-src 'none' https://api.example");
    parsed.ensure_connect(CONNECT);
    assert_eq!(
        view(&parsed),
        vec![("connect-src", vec!["https://api.example", CONNECT])]
    );

    let mut parsed = policy("connect-src 'none'");
    parsed.ensure_connect(CONNECT);
    assert_eq!(view(&parsed), vec![("connect-src", vec![CONNECT])]);
}

#[test]
fn ensure_connect_creates_connect_src_from_default_src_and_keeps_default_src() {
    let mut parsed = policy("default-src 'none' https://cdn.example");
    parsed.ensure_connect(CONNECT);
    assert_eq!(
        view(&parsed),
        vec![
            ("default-src", vec!["'none'", "https://cdn.example"]),
            ("connect-src", vec!["https://cdn.example", CONNECT]),
        ]
    );
}

#[test]
fn ensure_connect_leaves_a_permissive_or_connect_free_policy_unchanged() {
    for text in [
        "connect-src 'self'",
        "connect-src 'self' 'none'",
        "connect-src *",
        "connect-src 'SELF' https://api.example",
        "default-src 'self'",
        "default-src *",
        "img-src *; style-src 'unsafe-inline'",
    ] {
        let before = policy(text);
        let mut edited = before.clone();
        edited.ensure_connect(CONNECT);
        assert_eq!(edited, before, "{text}");
        assert_eq!(edited.render(), text, "{text}");
    }
}

#[test]
fn ensure_connect_is_idempotent_and_deduplicates() {
    let mut parsed = policy("default-src 'none'");
    parsed.ensure_connect(CONNECT);
    let once = parsed.clone();
    parsed.ensure_connect(CONNECT);
    assert_eq!(parsed, once);

    let mut parsed = policy(&format!("connect-src 'none' {CONNECT}"));
    parsed.ensure_connect(CONNECT);
    assert_eq!(view(&parsed), vec![("connect-src", vec![CONNECT])]);

    let mut parsed = policy("connect-src 'none'");
    parsed.ensure_connect("'self'");
    let once = parsed.clone();
    parsed.ensure_connect("'self'");
    assert_eq!(parsed, once);
    assert_eq!(view(&parsed), vec![("connect-src", vec!["'self'"])]);
}

#[test]
fn script_hash_source_is_one_quoted_token() {
    assert_eq!(hash_source(HASH_NAME), HASH);
    assert_eq!(hash_source("sha256-abc+/="), "'sha256-abc+/='");
    for name in [HASH_NAME, "sha256-abc+/=", "sha256-"] {
        let source = hash_source(name);
        assert!(source.starts_with("'sha256-"));
        assert!(source.ends_with('\''));
        assert_eq!(source.len(), name.len() + 2);
        assert_ne!(source, "'unsafe-inline'");
        assert_ne!(source, "'self'");
        assert_ne!(source, "*");
        let inner = &source[1..source.len() - 1];
        assert_eq!(inner, name);
        assert!(inner
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'-')));
        assert!(!inner.contains('\''));
        assert!(!inner.contains(';') && !inner.contains(','));
        assert!(!inner.chars().any(char::is_whitespace));
    }
}

#[test]
fn usable_host_rejects_empty_bad_characters_and_wildcards() {
    for host in [
        "localhost:3000",
        "127.0.0.1:8080",
        "[::1]:3000",
        "example.com",
        "my-host.local",
    ] {
        assert!(usable_host(host), "{host}");
    }
    for host in [
        "", "*", "a b", "a\tb", "a\nb", "a;b", "a,b", "a/b", "a\\b", "a'b", "a\"b", "a(b", "a)b",
        "a?b", "a#b", "a@b", "a%b", "a\u{7f}b",
    ] {
        assert!(!usable_host(host), "{host:?}");
    }
}

#[test]
fn connect_sources_are_narrow_paths_or_self() {
    assert_eq!(
        connect_sources(Some("localhost:3000")),
        vec![
            format!("localhost:3000{EVENTS_PATH}"),
            format!("localhost:3000{STATUS_PATH}"),
            format!("localhost:3000{REPORT_PATH}"),
        ]
    );
    assert_eq!(
        connect_sources(Some("127.0.0.1:8080")),
        vec![
            format!("127.0.0.1:8080{EVENTS_PATH}"),
            format!("127.0.0.1:8080{STATUS_PATH}"),
            format!("127.0.0.1:8080{REPORT_PATH}"),
        ]
    );
    for host in [
        None,
        Some(""),
        Some("*"),
        Some("a;b"),
        Some("a,b"),
        Some("a/b"),
        Some("a'b"),
        Some("a b"),
    ] {
        let sources = connect_sources(host);
        assert_eq!(sources, vec!["'self'".to_string()], "{host:?}");
        assert!(sources
            .iter()
            .all(|source| source != "'unsafe-inline'" && source != "'none'" && source != "*"));
    }
    for source in connect_sources(Some("localhost:3000")) {
        assert!(!source.contains('\''));
        assert!(!source.contains('*'));
        assert!(!source.contains(';') && !source.contains(','));
        assert!(!source.chars().any(char::is_whitespace));
    }
}

#[test]
fn inline_style_requires_unsafe_inline_without_hash_nonce_or_strict_dynamic() {
    assert!(policy("img-src *").allows_inline_style());
    assert!(policy("style-src 'unsafe-inline'").allows_inline_style());
    assert!(policy("STYLE-SRC 'UNSAFE-INLINE'").allows_inline_style());
    assert!(!policy("style-src 'self'").allows_inline_style());
    assert!(!policy("style-src 'none'").allows_inline_style());
    assert!(policy("style-src 'unsafe-inline'; script-src 'self'").allows_inline_style());
    assert!(!policy("style-src 'unsafe-inline' 'strict-dynamic'").allows_inline_style());
    assert!(!policy("style-src 'unsafe-inline' 'nonce-abc'").allows_inline_style());
    assert!(!policy("style-src 'unsafe-inline' 'sha256-old'").allows_inline_style());
    assert!(
        policy("style-src-elem 'unsafe-inline'; style-src 'unsafe-inline'").allows_inline_style()
    );
    assert!(!policy("style-src-elem 'unsafe-inline'; style-src 'self'").allows_inline_style());
    assert!(!policy("style-src-elem 'unsafe-inline'; default-src 'nope'").allows_inline_style());
    assert!(policy("default-src 'unsafe-inline'").allows_inline_style());
}

#[test]
fn add_style_hash_creates_a_style_src_from_default_src_and_keeps_fallbacks() {
    let mut from_default = policy("default-src 'self'");
    from_default.add_style_hash(HASH);
    assert_eq!(
        view(&from_default),
        vec![
            ("default-src", vec!["'self'"]),
            ("style-src", vec!["'self'", HASH]),
        ]
    );

    let mut elem = policy("style-src-elem 'self'; style-src 'none'");
    elem.add_style_hash(HASH);
    assert_eq!(
        view(&elem),
        vec![
            ("style-src-elem", vec!["'self'", HASH]),
            ("style-src", vec![HASH]),
        ]
    );

    let mut already = policy("style-src 'unsafe-inline'");
    already.add_style_hash(HASH);
    assert_eq!(view(&already), vec![("style-src", vec!["'unsafe-inline'"])]);

    let mut twice = policy("default-src 'self'");
    twice.add_style_hash(HASH);
    let once = twice.clone();
    twice.add_style_hash(HASH);
    assert_eq!(twice, once);

    let mut no_style = policy("img-src 'self'");
    no_style.add_style_hash(HASH);
    assert_eq!(no_style, policy("img-src 'self'"));
}
