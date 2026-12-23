//! Contract-mutation tests for the pure hot-reload CSP policy record.
//!
//! Each checker accepts the real function and must reject every deliberate
//! mutant: an added `'unsafe-inline'` or wildcard, a dropped source, a broken
//! fallback, a changed `default-src`, a skipped `'none'` cleanup, a duplicated
//! hash, a wildcard host, a broader connect source and a comma-splitting parse.
//! The mutants are local closures over the public policy API.

use hotreload_csp::{
    connect_sources, hash_source, usable_host, Directive, Policy, EVENTS_PATH, REPORT_PATH,
    STATUS_PATH,
};

const HASH: &str = "'sha256-AAAA'";
const CONNECT: &str = "localhost:3000/__hotreload/events";

fn parse(text: &str) -> Policy {
    Policy::parse(text).expect("sample policy parses")
}

fn view(policy: &Policy) -> Vec<(String, Vec<String>)> {
    policy
        .directives()
        .iter()
        .map(|directive| (directive.name().to_string(), directive.sources().to_vec()))
        .collect()
}

fn rebuild(model: &[(String, Vec<String>)]) -> Policy {
    let directives = model
        .iter()
        .map(|(name, sources)| {
            let refs: Vec<&str> = sources.iter().map(String::as_str).collect();
            Directive::from_tokens(name, &refs)
        })
        .collect();
    Policy::from_directives(directives)
}

fn edit_model(text: &str, edit: impl FnOnce(&mut Vec<(String, Vec<String>)>)) -> Option<String> {
    let mut model = view(&Policy::parse(text)?);
    edit(&mut model);
    Some(rebuild(&model).render())
}

fn cleaned(sources: &[String]) -> Vec<&str> {
    sources
        .iter()
        .filter(|source| !source.eq_ignore_ascii_case("'none'"))
        .map(String::as_str)
        .collect()
}

fn expected_new<'a>(seed: &'a [String], added: &'a str) -> Vec<&'a str> {
    let mut expected = cleaned(seed);
    if !expected.contains(&added) {
        expected.push(added);
    }
    expected
}

fn sources_eq(sources: &[String], expected: &[&str]) -> bool {
    sources.len() == expected.len()
        && sources
            .iter()
            .zip(expected)
            .all(|(source, want)| source.as_str() == *want)
}

fn is_cleaned_or_plus(sources: &[String], old: &[String], added: &str) -> bool {
    let base = cleaned(old);
    (sources.len() == base.len()
        && sources
            .iter()
            .zip(&base)
            .all(|(source, want)| source.as_str() == *want))
        || (sources.len() == base.len() + 1
            && sources
                .iter()
                .zip(&base)
                .all(|(source, want)| source.as_str() == *want)
            && sources.last().map(String::as_str) == Some(added))
}

fn duplicate_sources(sources: &[String]) -> bool {
    for (index, source) in sources.iter().enumerate() {
        if sources[index + 1..].iter().any(|other| other == source) {
            return true;
        }
    }
    false
}

fn allows_inline_directive(sources: &[String]) -> bool {
    let has = |needle: &str| {
        sources
            .iter()
            .any(|source| source.eq_ignore_ascii_case(needle))
    };
    let has_hash = sources.iter().any(|source| {
        let bytes = source.as_bytes();
        ["'nonce-", "'sha256-", "'sha384-", "'sha512-"]
            .iter()
            .any(|prefix| {
                bytes.len() >= prefix.len()
                    && bytes[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
            })
    });
    has("'unsafe-inline'") && !has("'strict-dynamic'") && !has_hash
}

fn has_directive(policy: &Policy, name: &str) -> bool {
    policy
        .directives()
        .iter()
        .any(|directive| directive.name().eq_ignore_ascii_case(name))
}

fn first_index(policy: &Policy, name: &str) -> Option<usize> {
    policy
        .directives()
        .iter()
        .position(|directive| directive.name().eq_ignore_ascii_case(name))
}

fn effective_script(policy: &Policy) -> Option<usize> {
    first_index(policy, "script-src-elem")
        .or_else(|| first_index(policy, "script-src"))
        .or_else(|| first_index(policy, "default-src"))
}

fn effective_connect(policy: &Policy) -> Option<usize> {
    first_index(policy, "connect-src").or_else(|| first_index(policy, "default-src"))
}

fn source_allowed(allowed: &[String], source: &str, added: &str) -> bool {
    source == added || allowed.iter().any(|old| old == source)
}

fn check_hash_source(wrap: &dyn Fn(&str) -> String) -> bool {
    for digest in ["AAAA", "abc+/=", "", "0123456789ABCDEF"] {
        let name = format!("sha256-{digest}");
        let source = wrap(&name);
        if source != format!("'{name}'") {
            return false;
        }
        if !source.starts_with("'sha256-") || !source.ends_with('\'') {
            return false;
        }
        if source.len() != name.len() + 2 {
            return false;
        }
        let inner = &source[1..source.len() - 1];
        if inner != name {
            return false;
        }
        if inner.contains('\'')
            || inner.contains(';')
            || inner.contains(',')
            || inner.chars().any(char::is_whitespace)
        {
            return false;
        }
        if inner.bytes().any(|byte| {
            !(byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'-'))
        }) {
            return false;
        }
        if source == "'unsafe-inline'" || source == "'self'" || source == "*" {
            return false;
        }
    }
    true
}

fn check_usable_host(accept: &dyn Fn(&str) -> bool) -> bool {
    for host in [
        "localhost:3000",
        "127.0.0.1:8080",
        "[::1]:3000",
        "example.com",
        "my-host.local",
    ] {
        if !accept(host) {
            return false;
        }
    }
    for host in [
        "", "*", "a b", "a\tb", "a\nb", "a;b", "a,b", "a/b", "a\\b", "a'b", "a\"b", "a(b", "a)b",
        "a?b", "a#b", "a@b", "a%b", "a\u{7f}b",
    ] {
        if accept(host) {
            return false;
        }
    }
    true
}

fn check_connect_sources(sources_for: &dyn Fn(Option<&str>) -> Vec<String>) -> bool {
    let self_only = vec!["'self'".to_string()];
    if sources_for(None) != self_only {
        return false;
    }
    for host in ["", "*", "a;b", "a,b", "a/b", "a'b", "a b", "host\tname"] {
        if sources_for(Some(host)) != self_only {
            return false;
        }
    }
    for host in ["localhost:3000", "127.0.0.1:8080", "example.com"] {
        let expected = vec![
            format!("{host}{EVENTS_PATH}"),
            format!("{host}{STATUS_PATH}"),
            format!("{host}{REPORT_PATH}"),
        ];
        if sources_for(Some(host)) != expected {
            return false;
        }
    }
    let safe_token = |source: &str, allow_quotes: bool| -> bool {
        !source.is_empty()
            && source != "'unsafe-inline'"
            && source != "'none'"
            && source != "*"
            && !source.contains('*')
            && !source.contains(';')
            && !source.contains(',')
            && !source.chars().any(char::is_whitespace)
            && (allow_quotes || !source.contains('\''))
    };
    if !sources_for(Some("localhost:3000"))
        .iter()
        .all(|source| safe_token(source, false))
    {
        return false;
    }
    if !sources_for(Some("*"))
        .iter()
        .all(|source| safe_token(source, true))
    {
        return false;
    }
    true
}

fn check_parse(parse_fn: &dyn Fn(&str) -> Option<Policy>) -> bool {
    if parse_fn("default-src 'none', script-src 'self'").is_some() {
        return false;
    }
    if parse_fn("img-src https://cdn.example/a,b").is_some() {
        return false;
    }
    let Some(empty) = parse_fn("  ; ; ") else {
        return false;
    };
    if !empty.directives().is_empty() || !empty.render().is_empty() {
        return false;
    }
    let Some(sandbox) = parse_fn("sandbox") else {
        return false;
    };
    if view(&sandbox) != vec![("sandbox".to_string(), Vec::new())] {
        return false;
    }
    if sandbox.render() != "sandbox" {
        return false;
    }

    let text = "  ; default-src   'none' ;  script-src 'self' 'strict-dynamic' ; ";
    let Some(parsed) = parse_fn(text) else {
        return false;
    };
    let expected_view = vec![
        ("default-src".to_string(), vec!["'none'".to_string()]),
        (
            "script-src".to_string(),
            vec!["'self'".to_string(), "'strict-dynamic'".to_string()],
        ),
    ];
    if view(&parsed) != expected_view {
        return false;
    }
    if parsed.render() != "default-src 'none'; script-src 'self' 'strict-dynamic'" {
        return false;
    }
    let Some(reparsed) = parse_fn(&parsed.render()) else {
        return false;
    };
    reparsed == parsed
}

fn check_sandboxed(sandboxed: &dyn Fn(&Policy) -> bool) -> bool {
    [
        ("sandbox", true),
        ("sandbox allow-scripts", true),
        ("sandbox allow-same-origin", true),
        ("sandbox allow-scripts allow-same-origin", false),
        ("sandbox allow-scripts allow-same-origin allow-forms", false),
        ("SANDBOX ALLOW-SCRIPTS allow-same-origin", false),
        ("style-src 'none'; sandbox allow-scripts", true),
        ("default-src 'none'", false),
    ]
    .iter()
    .all(|(text, expected)| sandboxed(&parse(text)) == *expected)
}

fn check_allows_external(allows: &dyn Fn(&Policy) -> bool) -> bool {
    [
        ("img-src *", true),
        ("script-src 'self'", true),
        ("script-src *", true),
        ("SCRIPT-SRC 'SELF'", true),
        ("script-src 'none'", false),
        ("script-src 'self' 'strict-dynamic'", false),
        ("script-src-elem 'self'; script-src 'self'", true),
        ("script-src-elem 'self'; script-src 'none'", false),
        ("script-src-elem 'self'; default-src 'none'", false),
        ("script-src-elem *; script-src *", true),
        (
            "script-src-elem 'self' 'strict-dynamic'; script-src 'self'",
            false,
        ),
        ("default-src 'self'", true),
        ("default-src 'none'", false),
    ]
    .iter()
    .all(|(text, expected)| allows(&parse(text)) == *expected)
}

fn check_allows_inline(allows: &dyn Fn(&Policy) -> bool) -> bool {
    [
        ("img-src *", true),
        ("script-src 'unsafe-inline'", true),
        ("script-src 'UNSAFE-INLINE'", true),
        ("script-src 'self'", false),
        ("script-src 'unsafe-inline' 'strict-dynamic'", false),
        ("script-src 'unsafe-inline' 'nonce-abc'", false),
        ("script-src 'unsafe-inline' 'sha256-old'", false),
        ("script-src 'unsafe-inline' 'sha384-old'", false),
        ("script-src 'unsafe-inline' 'sha512-old'", false),
        ("script-src-elem 'unsafe-inline'; script-src 'self'", false),
        (
            "script-src-elem 'unsafe-inline'; script-src 'unsafe-inline'",
            true,
        ),
        (
            "script-src-elem 'unsafe-inline'; default-src 'unsafe-inline'",
            true,
        ),
    ]
    .iter()
    .all(|(text, expected)| allows(&parse(text)) == *expected)
}

fn check_add_script_hash(transform: &dyn Fn(&str, &str) -> Option<String>) -> bool {
    const CASES: [&str; 9] = [
        "default-src 'none' https://cdn.example",
        "script-src 'self' 'none'",
        "script-src 'unsafe-inline'",
        "script-src 'strict-dynamic' 'unsafe-inline'",
        "script-src-elem 'none'; script-src 'self'",
        "script-src-elem 'self'; default-src 'none'",
        "style-src 'unsafe-inline'; img-src *",
        "script-src 'sha256-AAAA'",
        "script-src 'none' 'sha256-AAAA'",
    ];
    for text in CASES {
        let Some(before) = Policy::parse(text) else {
            return false;
        };
        let Some(out) = transform(text, HASH) else {
            return false;
        };
        let Some(after) = Policy::parse(&out) else {
            return false;
        };
        if after.render() != out {
            return false;
        }
        let before_view = view(&before);
        let after_view = view(&after);
        if after_view.len() < before_view.len() || after_view.len() > before_view.len() + 1 {
            return false;
        }
        let mut before_all: Vec<String> = Vec::new();
        for (_, sources) in &before_view {
            before_all.extend(sources.iter().cloned());
        }
        for (_, sources) in &after_view {
            for source in sources {
                if !source_allowed(&before_all, source, HASH) {
                    return false;
                }
            }
        }
        let default_seed = before_view
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("default-src"))
            .map(|(_, sources)| sources.clone());
        for index in 0..before_view.len() {
            let (old_name, old_sources) = &before_view[index];
            let (new_name, new_sources) = &after_view[index];
            if old_name != new_name {
                return false;
            }
            let script = old_name.eq_ignore_ascii_case("script-src")
                || old_name.eq_ignore_ascii_case("script-src-elem");
            if old_name.eq_ignore_ascii_case("default-src") {
                if new_sources != old_sources {
                    return false;
                }
            } else if !script && new_sources != old_sources {
                return false;
            }
            if allows_inline_directive(old_sources) && new_sources != old_sources {
                return false;
            }
            if new_sources != old_sources {
                if new_sources
                    .iter()
                    .any(|source| source.eq_ignore_ascii_case("'none'"))
                {
                    return false;
                }
                if duplicate_sources(new_sources) {
                    return false;
                }
                if !is_cleaned_or_plus(new_sources, old_sources, HASH) {
                    return false;
                }
            }
        }
        if after_view.len() > before_view.len() {
            let (new_name, new_sources) = &after_view[before_view.len()];
            if new_name != "script-src" {
                return false;
            }
            let Some(seed) = default_seed.as_deref() else {
                return false;
            };
            if !sources_eq(new_sources, &expected_new(seed, HASH)) {
                return false;
            }
        }
        match text {
            "script-src 'unsafe-inline'"
            | "style-src 'unsafe-inline'; img-src *"
            | "script-src 'sha256-AAAA'" => {
                if after_view != before_view {
                    return false;
                }
            }
            "default-src 'none' https://cdn.example" => {
                if after_view.len() != before_view.len() + 1 {
                    return false;
                }
                if !sources_eq(
                    &after_view[before_view.len()].1,
                    &["https://cdn.example", HASH],
                ) {
                    return false;
                }
            }
            "script-src-elem 'none'; script-src 'self'" => {
                if !after_view[0].1.iter().any(|source| source == HASH)
                    || !after_view[1].1.iter().any(|source| source == HASH)
                {
                    return false;
                }
            }
            "script-src-elem 'self'; default-src 'none'" => {
                if !after_view[0].1.iter().any(|source| source == HASH) {
                    return false;
                }
                if after_view.len() != before_view.len() + 1 {
                    return false;
                }
                if !sources_eq(&after_view[before_view.len()].1, &[HASH]) {
                    return false;
                }
            }
            "script-src 'strict-dynamic' 'unsafe-inline'"
            | "script-src 'self' 'none'"
            | "script-src 'none' 'sha256-AAAA'"
                if !after_view[0].1.iter().any(|source| source == HASH) =>
            {
                return false;
            }
            _ => {}
        }
        let Some(out2) = transform(&out, HASH) else {
            return false;
        };
        if out2 != out {
            return false;
        }
    }
    true
}

fn check_ensure_connect(transform: &dyn Fn(&str, &str) -> Option<String>) -> bool {
    const CASES: [&str; 11] = [
        "connect-src 'none'",
        "connect-src 'none' https://api.example",
        "connect-src 'self' 'none'",
        "connect-src *",
        "connect-src 'self' https://api.example",
        "connect-src 'none' localhost:3000/__hotreload/events",
        "default-src 'none' https://cdn.example",
        "default-src 'self'",
        "default-src *",
        "img-src *; style-src 'unsafe-inline'",
        "connect-src 'none' 'sha256-old'",
    ];
    for source in [CONNECT, "'self'"] {
        for text in CASES {
            let Some(before) = Policy::parse(text) else {
                return false;
            };
            let Some(out) = transform(text, source) else {
                return false;
            };
            let Some(after) = Policy::parse(&out) else {
                return false;
            };
            if after.render() != out {
                return false;
            }
            let before_view = view(&before);
            let after_view = view(&after);
            if after_view.len() < before_view.len() || after_view.len() > before_view.len() + 1 {
                return false;
            }
            let mut before_all: Vec<String> = Vec::new();
            for (_, sources) in &before_view {
                before_all.extend(sources.iter().cloned());
            }
            for (_, sources) in &after_view {
                for value in sources {
                    if !source_allowed(&before_all, value, source) {
                        return false;
                    }
                    if value.eq_ignore_ascii_case("'unsafe-inline'")
                        && !before_all
                            .iter()
                            .any(|old| old.eq_ignore_ascii_case("'unsafe-inline'"))
                    {
                        return false;
                    }
                }
            }
            let effective = before_view
                .iter()
                .position(|(name, _)| name.eq_ignore_ascii_case("connect-src"))
                .or_else(|| {
                    before_view
                        .iter()
                        .position(|(name, _)| name.eq_ignore_ascii_case("default-src"))
                });
            let permissive = effective.is_some_and(|index| {
                let sources = &before_view[index].1;
                sources
                    .iter()
                    .any(|value| value.eq_ignore_ascii_case("'self'"))
                    || sources.iter().any(|value| value == "*")
            });
            if (effective.is_none() || permissive) && after_view != before_view {
                return false;
            }
            let default_seed = before_view
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("default-src"))
                .map(|(_, sources)| sources.clone());
            for index in 0..before_view.len() {
                let (old_name, old_sources) = &before_view[index];
                let (new_name, new_sources) = &after_view[index];
                if old_name != new_name {
                    return false;
                }
                let connect = old_name.eq_ignore_ascii_case("connect-src");
                if !connect && new_sources != old_sources {
                    return false;
                }
                if new_sources != old_sources {
                    if new_sources
                        .iter()
                        .any(|value| value.eq_ignore_ascii_case("'none'"))
                    {
                        return false;
                    }
                    if duplicate_sources(new_sources) {
                        return false;
                    }
                    if !is_cleaned_or_plus(new_sources, old_sources, source) {
                        return false;
                    }
                }
            }
            if after_view.len() > before_view.len() {
                let (new_name, new_sources) = &after_view[before_view.len()];
                if new_name != "connect-src" {
                    return false;
                }
                let Some(seed) = default_seed.as_deref() else {
                    return false;
                };
                if !sources_eq(new_sources, &expected_new(seed, source)) {
                    return false;
                }
            }
            if let Some(index) = effective {
                if !permissive {
                    let edited = if before_view[index].0.eq_ignore_ascii_case("connect-src") {
                        &after_view[index].1
                    } else if let Some((_, sources)) = after_view.get(before_view.len()) {
                        sources
                    } else {
                        return false;
                    };
                    if !edited.iter().any(|value| value == source) {
                        return false;
                    }
                }
            }
            let Some(out2) = transform(&out, source) else {
                return false;
            };
            if out2 != out {
                return false;
            }
        }
    }
    true
}

#[test]
fn hash_source_checker_rejects_mutants() {
    let real = |name: &str| hash_source(name);
    assert!(check_hash_source(&real));
    assert!(!check_hash_source(&|name: &str| name.to_string()));
    assert!(!check_hash_source(&|name: &str| format!("'{name};")));
    assert!(!check_hash_source(&|name: &str| format!("'{name}' ")));
    assert!(!check_hash_source(
        &|_name: &str| "'unsafe-inline'".to_string()
    ));
    assert!(!check_hash_source(&|name: &str| format!(
        "'{}'",
        name.replace("sha256-", "sha512-")
    )));
    assert!(!check_hash_source(&|name: &str| format!("'{name}")));
}

#[test]
fn usable_host_checker_rejects_mutants() {
    let real = |host: &str| usable_host(host);
    assert!(check_usable_host(&real));
    assert!(!check_usable_host(&|_host: &str| true));
    assert!(!check_usable_host(&|_host: &str| false));
    assert!(!check_usable_host(
        &|host: &str| host == "*" || usable_host(host)
    ));
    assert!(!check_usable_host(
        &|host: &str| host.is_empty() || usable_host(host)
    ));
    assert!(!check_usable_host(&|host: &str| host != "*"
        && !host.contains(';')
        && !host.contains(' ')
        && !host.is_empty()));
    assert!(!check_usable_host(
        &|host: &str| usable_host(host) && !host.contains(':')
    ));
    assert!(!check_usable_host(
        &|host: &str| usable_host(host) && !host.contains(':')
    ));
    assert!(!check_usable_host(
        &|host: &str| usable_host(host) && !host.contains('[')
    ));
}

#[test]
fn connect_sources_checker_rejects_mutants() {
    let real = |host: Option<&str>| connect_sources(host);
    assert!(check_connect_sources(&real));
    assert!(!check_connect_sources(&|host: Option<&str>| match host {
        Some(host) if usable_host(host) => connect_sources(Some(host)),
        _ => vec!["*".to_string()],
    }));
    assert!(!check_connect_sources(&|host: Option<&str>| match host {
        Some(host) if usable_host(host) => connect_sources(Some(host)),
        _ => vec!["'none'".to_string()],
    }));
    assert!(!check_connect_sources(&|host: Option<&str>| match host {
        Some(host) if usable_host(host) =>
            vec![format!("http://{host}"), format!("http://{host}"),],
        _ => vec!["'self'".to_string()],
    }));
    assert!(!check_connect_sources(&|host: Option<&str>| match host {
        Some(host) if usable_host(host) => vec![format!("{host}{EVENTS_PATH}")],
        _ => vec!["'self'".to_string()],
    }));
    assert!(!check_connect_sources(&|host: Option<&str>| match host {
        Some(host) if !host.is_empty() => vec![
            format!("{host}{EVENTS_PATH}"),
            format!("{host}{STATUS_PATH}"),
        ],
        _ => vec!["'self'".to_string()],
    }));
    assert!(!check_connect_sources(&|host: Option<&str>| match host {
        Some(host) if usable_host(host) => vec![
            format!("{host}{EVENTS_PATH}"),
            format!("{host}{STATUS_PATH}"),
        ],
        _ => vec!["'self'".to_string()],
    }));
    assert!(!check_connect_sources(&|host: Option<&str>| match host {
        Some(host) if usable_host(host) => vec![
            format!("*{EVENTS_PATH}"),
            format!("*{STATUS_PATH}"),
            format!("*{REPORT_PATH}"),
        ],
        _ => vec!["'self'".to_string()],
    }));
}

#[test]
fn parse_checker_rejects_mutants() {
    let real = |text: &str| Policy::parse(text);
    assert!(check_parse(&real));
    assert!(!check_parse(&|text: &str| Policy::parse(
        &text.replace(',', " ")
    )));
    assert!(!check_parse(&|text: &str| Policy::parse(text).map(
        |policy| {
            let mut directives = policy.directives().to_vec();
            directives.pop();
            Policy::from_directives(directives)
        }
    )));
    assert!(!check_parse(&|text: &str| Policy::parse(text).map(
        |policy| {
            let directives = policy
                .directives()
                .iter()
                .filter(|directive| !directive.sources().is_empty())
                .cloned()
                .collect();
            Policy::from_directives(directives)
        }
    )));
    assert!(!check_parse(&|text: &str| Policy::parse(text).map(
        |policy| {
            let directives = policy
                .directives()
                .iter()
                .map(|directive| {
                    let refs: Vec<&str> = directive.sources().iter().map(String::as_str).collect();
                    Directive::from_tokens(&directive.name().to_ascii_uppercase(), &refs)
                })
                .collect();
            Policy::from_directives(directives)
        }
    )));
    assert!(!check_parse(&|text: &str| Policy::parse(text).map(
        |policy| {
            let directives = policy
                .directives()
                .iter()
                .map(|directive| Directive::from_tokens(directive.name(), &[]))
                .collect();
            Policy::from_directives(directives)
        }
    )));
    assert!(!check_parse(&|_text: &str| Some(Policy::from_directives(
        Vec::new()
    ))));
}

#[test]
fn sandboxed_checker_rejects_mutants() {
    let real = |policy: &Policy| policy.sandboxed();
    assert!(check_sandboxed(&real));
    assert!(!check_sandboxed(&|_policy: &Policy| false));
    assert!(!check_sandboxed(&|policy: &Policy| has_directive(
        policy, "sandbox"
    )));
    let one_token = |policy: &Policy| match first_index(policy, "sandbox") {
        None => false,
        Some(index) => {
            let sources = policy.directives()[index].sources();
            let has = |needle: &str| {
                sources
                    .iter()
                    .any(|source| source.eq_ignore_ascii_case(needle))
            };
            !(has("allow-scripts") || has("allow-same-origin"))
        }
    };
    assert!(!check_sandboxed(&one_token));
    let forgets_same_origin = |policy: &Policy| match first_index(policy, "sandbox") {
        None => false,
        Some(index) => !policy.directives()[index]
            .sources()
            .iter()
            .any(|source| source.eq_ignore_ascii_case("allow-scripts")),
    };
    assert!(!check_sandboxed(&forgets_same_origin));
    let case_sensitive = |policy: &Policy| match first_index(policy, "sandbox") {
        None => false,
        Some(index) => {
            let sources = policy.directives()[index].sources();
            !(sources.iter().any(|source| source == "allow-scripts")
                && sources.iter().any(|source| source == "allow-same-origin"))
        }
    };
    assert!(!check_sandboxed(&case_sensitive));
}

#[test]
fn external_client_checker_rejects_mutants() {
    let real = |policy: &Policy| policy.allows_external_client();
    assert!(check_allows_external(&real));
    assert!(!check_allows_external(&|_policy: &Policy| true));
    assert!(!check_allows_external(&|_policy: &Policy| false));
    let ignores_strict_dynamic = |policy: &Policy| -> bool {
        let allows = |sources: &[String]| {
            sources
                .iter()
                .any(|source| source.eq_ignore_ascii_case("'self'") || source == "*")
        };
        let Some(index) = effective_script(policy) else {
            return true;
        };
        if !allows(policy.directives()[index].sources()) {
            return false;
        }
        if first_index(policy, "script-src-elem").is_some() {
            if let Some(fallback) =
                first_index(policy, "script-src").or_else(|| first_index(policy, "default-src"))
            {
                if !allows(policy.directives()[fallback].sources()) {
                    return false;
                }
            }
        }
        true
    };
    assert!(!check_allows_external(&ignores_strict_dynamic));
    let ignores_fallback = |policy: &Policy| -> bool {
        let allows = |sources: &[String]| {
            sources
                .iter()
                .any(|source| source.eq_ignore_ascii_case("'self'") || source == "*")
                && !sources
                    .iter()
                    .any(|source| source.eq_ignore_ascii_case("'strict-dynamic'"))
        };
        let Some(index) = effective_script(policy) else {
            return true;
        };
        allows(policy.directives()[index].sources())
    };
    assert!(!check_allows_external(&ignores_fallback));
    let self_only = |policy: &Policy| -> bool {
        let Some(index) = effective_script(policy) else {
            return true;
        };
        let sources = policy.directives()[index].sources();
        sources
            .iter()
            .any(|source| source.eq_ignore_ascii_case("'self'"))
            && !sources
                .iter()
                .any(|source| source.eq_ignore_ascii_case("'strict-dynamic'"))
    };
    assert!(!check_allows_external(&self_only));
}

#[test]
fn inline_client_checker_rejects_mutants() {
    let real = |policy: &Policy| policy.allows_inline_client();
    assert!(check_allows_inline(&real));
    assert!(!check_allows_inline(&|_policy: &Policy| true));
    assert!(!check_allows_inline(&|_policy: &Policy| false));
    let ignores_hash = |policy: &Policy| -> bool {
        let Some(index) = effective_script(policy) else {
            return true;
        };
        let sources = policy.directives()[index].sources();
        sources
            .iter()
            .any(|source| source.eq_ignore_ascii_case("'unsafe-inline'"))
            && !sources
                .iter()
                .any(|source| source.eq_ignore_ascii_case("'strict-dynamic'"))
    };
    assert!(!check_allows_inline(&ignores_hash));
    let ignores_strict_dynamic = |policy: &Policy| -> bool {
        let Some(index) = effective_script(policy) else {
            return true;
        };
        let sources = policy.directives()[index].sources();
        sources
            .iter()
            .any(|source| source.eq_ignore_ascii_case("'unsafe-inline'"))
    };
    assert!(!check_allows_inline(&ignores_strict_dynamic));
    let checks_effective_only = |policy: &Policy| -> bool {
        let Some(index) = effective_script(policy) else {
            return true;
        };
        let sources = policy.directives()[index].sources();
        sources
            .iter()
            .any(|source| source.eq_ignore_ascii_case("'unsafe-inline'"))
            && !sources
                .iter()
                .any(|source| source.eq_ignore_ascii_case("'strict-dynamic'"))
            && !sources.iter().any(|source| {
                let bytes = source.as_bytes();
                ["'nonce-", "'sha256-", "'sha384-", "'sha512-"]
                    .iter()
                    .any(|prefix| {
                        bytes.len() >= prefix.len()
                            && bytes[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
                    })
            })
    };
    assert!(!check_allows_inline(&checks_effective_only));
}

#[test]
fn add_script_hash_checker_rejects_mutants() {
    let real = |text: &str, hash: &str| -> Option<String> {
        let mut policy = Policy::parse(text)?;
        policy.add_script_hash(hash);
        Some(policy.render())
    };
    assert!(check_add_script_hash(&real));

    let adds_unsafe_inline = |text: &str, hash: &str| -> Option<String> {
        let out = real(text, hash)?;
        edit_model(&out, |model| {
            if let Some((_, sources)) = model.iter_mut().find(|(name, _)| {
                name.eq_ignore_ascii_case("script-src")
                    || name.eq_ignore_ascii_case("script-src-elem")
                    || name.eq_ignore_ascii_case("default-src")
            }) {
                sources.push("'unsafe-inline'".to_string());
            }
        })
    };
    assert!(!check_add_script_hash(&adds_unsafe_inline));

    let adds_wildcard = |text: &str, hash: &str| -> Option<String> {
        let out = real(text, hash)?;
        edit_model(&out, |model| {
            if let Some((_, sources)) = model.iter_mut().find(|(name, _)| {
                name.eq_ignore_ascii_case("script-src")
                    || name.eq_ignore_ascii_case("script-src-elem")
                    || name.eq_ignore_ascii_case("connect-src")
            }) {
                sources.push("*".to_string());
            }
        })
    };
    assert!(!check_add_script_hash(&adds_wildcard));

    let drops_existing_source = |text: &str, hash: &str| -> Option<String> {
        let out = real(text, hash)?;
        edit_model(&out, |model| {
            if let Some((_, sources)) = model.iter_mut().find(|(name, _)| {
                name.eq_ignore_ascii_case("script-src")
                    || name.eq_ignore_ascii_case("script-src-elem")
            }) {
                *sources = vec![hash.to_string()];
            }
        })
    };
    assert!(!check_add_script_hash(&drops_existing_source));

    let edits_default_directly = |text: &str, hash: &str| -> Option<String> {
        let before = Policy::parse(text)?;
        let has_script =
            has_directive(&before, "script-src") || has_directive(&before, "script-src-elem");
        let has_default = has_directive(&before, "default-src");
        if !has_script && has_default {
            edit_model(text, |model| {
                if let Some((_, sources)) = model
                    .iter_mut()
                    .find(|(name, _)| name.eq_ignore_ascii_case("default-src"))
                {
                    sources.retain(|source| !source.eq_ignore_ascii_case("'none'"));
                    if !sources.iter().any(|source| source == hash) {
                        sources.push(hash.to_string());
                    }
                }
            })
        } else {
            real(text, hash)
        }
    };
    assert!(!check_add_script_hash(&edits_default_directly));

    let skips_fallback = |text: &str, hash: &str| -> Option<String> {
        let before = Policy::parse(text)?;
        let Some(index) = first_index(&before, "script-src-elem") else {
            return real(text, hash);
        };
        edit_model(text, |model| {
            let (_, sources) = &mut model[index];
            if !allows_inline_directive(sources) {
                sources.retain(|source| !source.eq_ignore_ascii_case("'none'"));
                if !sources.iter().any(|source| source == hash) {
                    sources.push(hash.to_string());
                }
            }
        })
    };
    assert!(!check_add_script_hash(&skips_fallback));

    let hashes_inline_policy = |text: &str, hash: &str| -> Option<String> {
        let before = Policy::parse(text)?;
        let Some(index) =
            first_index(&before, "script-src-elem").or_else(|| first_index(&before, "script-src"))
        else {
            return real(text, hash);
        };
        if allows_inline_directive(before.directives()[index].sources()) {
            edit_model(text, |model| {
                model[index].1.push(hash.to_string());
            })
        } else {
            real(text, hash)
        }
    };
    assert!(!check_add_script_hash(&hashes_inline_policy));

    let keeps_none = |text: &str, hash: &str| -> Option<String> {
        let input = Policy::parse(text)?;
        let out = real(text, hash)?;
        let had_none = input.directives().iter().any(|directive| {
            directive
                .sources()
                .iter()
                .any(|source| source.eq_ignore_ascii_case("'none'"))
        });
        if !had_none {
            return Some(out);
        }
        edit_model(&out, |model| {
            if let Some((_, sources)) = model.iter_mut().find(|(name, _)| {
                name.eq_ignore_ascii_case("script-src")
                    || name.eq_ignore_ascii_case("script-src-elem")
            }) {
                if !sources
                    .iter()
                    .any(|source| source.eq_ignore_ascii_case("'none'"))
                {
                    sources.insert(0, "'none'".to_string());
                }
            }
        })
    };
    assert!(!check_add_script_hash(&keeps_none));

    let skips_hash = |text: &str, _hash: &str| -> Option<String> {
        let before = Policy::parse(text)?;
        Some(before.render())
    };
    assert!(!check_add_script_hash(&skips_hash));

    let duplicates_present_hash = |text: &str, hash: &str| -> Option<String> {
        let input = Policy::parse(text)?;
        let had_hash = input
            .directives()
            .iter()
            .any(|directive| directive.sources().iter().any(|source| source == hash));
        let out = real(text, hash)?;
        if !had_hash {
            return Some(out);
        }
        edit_model(&out, |model| {
            if let Some((_, sources)) = model.iter_mut().find(|(name, _)| {
                name.eq_ignore_ascii_case("script-src")
                    || name.eq_ignore_ascii_case("script-src-elem")
            }) {
                sources.push(hash.to_string());
            }
        })
    };
    assert!(!check_add_script_hash(&duplicates_present_hash));
}

#[test]
fn ensure_connect_checker_rejects_mutants() {
    let real = |text: &str, source: &str| -> Option<String> {
        let mut policy = Policy::parse(text)?;
        policy.ensure_connect(source);
        Some(policy.render())
    };
    assert!(check_ensure_connect(&real));

    let adds_when_permissive = |text: &str, source: &str| -> Option<String> {
        let before = Policy::parse(text)?;
        let out = real(text, source)?;
        let permissive = effective_connect(&before).is_some_and(|index| {
            let sources = before.directives()[index].sources();
            sources
                .iter()
                .any(|value| value.eq_ignore_ascii_case("'self'"))
                || sources.iter().any(|value| value == "*")
        });
        if !permissive {
            return Some(out);
        }
        edit_model(text, |model| {
            if let Some((_, sources)) = model
                .iter_mut()
                .find(|(name, _)| name.eq_ignore_ascii_case("connect-src"))
            {
                sources.push(source.to_string());
            } else if let Some((_, sources)) = model
                .iter_mut()
                .find(|(name, _)| name.eq_ignore_ascii_case("default-src"))
            {
                sources.push(source.to_string());
            }
        })
    };
    assert!(!check_ensure_connect(&adds_when_permissive));

    let edits_default_directly = |text: &str, source: &str| -> Option<String> {
        let before = Policy::parse(text)?;
        let has_connect = has_directive(&before, "connect-src");
        let has_default = has_directive(&before, "default-src");
        let default_permissive = first_index(&before, "default-src").is_some_and(|index| {
            let sources = before.directives()[index].sources();
            sources
                .iter()
                .any(|value| value.eq_ignore_ascii_case("'self'"))
                || sources.iter().any(|value| value == "*")
        });
        if !has_connect && has_default && !default_permissive {
            edit_model(text, |model| {
                if let Some((_, sources)) = model
                    .iter_mut()
                    .find(|(name, _)| name.eq_ignore_ascii_case("default-src"))
                {
                    sources.retain(|value| !value.eq_ignore_ascii_case("'none'"));
                    if !sources.iter().any(|value| value == source) {
                        sources.push(source.to_string());
                    }
                }
            })
        } else {
            real(text, source)
        }
    };
    assert!(!check_ensure_connect(&edits_default_directly));

    let adds_wildcard = |text: &str, source: &str| -> Option<String> {
        let out = real(text, source)?;
        edit_model(&out, |model| {
            if let Some((_, sources)) = model
                .iter_mut()
                .find(|(name, _)| name.eq_ignore_ascii_case("connect-src"))
            {
                sources.push("*".to_string());
            }
        })
    };
    assert!(!check_ensure_connect(&adds_wildcard));

    let drops_existing_source = |text: &str, source: &str| -> Option<String> {
        let out = real(text, source)?;
        edit_model(&out, |model| {
            if let Some((_, sources)) = model
                .iter_mut()
                .find(|(name, _)| name.eq_ignore_ascii_case("connect-src"))
            {
                *sources = vec![source.to_string()];
            }
        })
    };
    assert!(!check_ensure_connect(&drops_existing_source));

    let creates_connect_when_none = |text: &str, source: &str| -> Option<String> {
        let before = Policy::parse(text)?;
        if effective_connect(&before).is_some() {
            return real(text, source);
        }
        edit_model(text, |model| {
            model.push(("connect-src".to_string(), vec![source.to_string()]));
        })
    };
    assert!(!check_ensure_connect(&creates_connect_when_none));

    let keeps_none = |text: &str, source: &str| -> Option<String> {
        let input = Policy::parse(text)?;
        let out = real(text, source)?;
        let had_none = input.directives().iter().any(|directive| {
            directive
                .sources()
                .iter()
                .any(|value| value.eq_ignore_ascii_case("'none'"))
        });
        if !had_none {
            return Some(out);
        }
        edit_model(&out, |model| {
            if let Some((_, sources)) = model
                .iter_mut()
                .find(|(name, _)| name.eq_ignore_ascii_case("connect-src"))
            {
                if !sources
                    .iter()
                    .any(|value| value.eq_ignore_ascii_case("'none'"))
                {
                    sources.insert(0, "'none'".to_string());
                }
            }
        })
    };
    assert!(!check_ensure_connect(&keeps_none));

    let duplicates_source = |text: &str, source: &str| -> Option<String> {
        let out = real(text, source)?;
        edit_model(&out, |model| {
            if let Some((_, sources)) = model
                .iter_mut()
                .find(|(name, _)| name.eq_ignore_ascii_case("connect-src"))
            {
                if sources.iter().any(|value| value == source) {
                    sources.push(source.to_string());
                }
            }
        })
    };
    assert!(!check_ensure_connect(&duplicates_source));

    let skips_self = |text: &str, source: &str| -> Option<String> {
        let before = Policy::parse(text)?;
        if source == "'self'" {
            return Some(before.render());
        }
        real(text, source)
    };
    assert!(!check_ensure_connect(&skips_self));

    let skips_connect = |text: &str, _source: &str| -> Option<String> {
        let before = Policy::parse(text)?;
        Some(before.render())
    };
    assert!(!check_ensure_connect(&skips_connect));
}
