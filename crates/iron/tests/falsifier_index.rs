//! P8's evidence index is checked, not trusted.
//!
//! `FALSIFIERS.md` cites a test by name for every promise it can. A renamed or
//! deleted test leaves a dead citation that reads like proof. This test extracts
//! the function-shaped names from the Evidence paragraphs, normalizes Markdown
//! line breaks, and checks that each one is still a test function in the
//! workspace.
//!
//! It deliberately checks only names that look like functions, not paths,
//! generic calls or API types. A cited API method such as `Model::save` is not a
//! test and is not expected to carry a `#[test]` attribute.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const TEST_ATTRIBUTES: &[&str] = &["#[test]", "#[tokio::test", "#[test_case"];

/// API methods named in the ledger that are not tests. Kept explicit: a test
/// with one of these names would be missed, so the list is reviewable.
const NOT_TESTS: &[&str] = &["before_save", "has_one", "serve"];

#[test]
fn every_test_named_in_the_falsifiers_still_exists() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let falsifiers =
        fs::read_to_string(root.join("FALSIFIERS.md")).expect("read the workspace FALSIFIERS.md");
    let names = evidence_test_names(&falsifiers);
    assert!(
        names.len() >= 20,
        "extracted only {} function-shaped evidence names; the parser is probably too weak",
        names.len()
    );

    let sources = rust_sources(&root);
    assert!(
        sources.len() >= 100,
        "found only {} Rust sources under crates/ and examples/",
        sources.len()
    );

    let missing: Vec<&String> = names
        .iter()
        .filter(|name| !NOT_TESTS.contains(&name.as_str()))
        .filter(|name| !is_test_function(&sources, name))
        .collect();

    assert!(
        missing.is_empty(),
        "FALSIFIERS.md cites {} test name(s) that no longer exist as test functions:\n{}",
        missing.len(),
        missing
            .iter()
            .map(|name| name.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );

    println!(
        "checked {} evidence names; {} are test functions, {} are documented API names",
        names.len(),
        names.len()
            - NOT_TESTS
                .iter()
                .filter(|name| names.contains(**name))
                .count(),
        NOT_TESTS
            .iter()
            .filter(|name| names.contains(**name))
            .count()
    );

    // The detector must fail on a renamed test, not just return false for
    // every name. This is an in-memory sanity check; no file is modified.
    let sample = names.iter().next().expect("at least one evidence name");
    assert!(is_test_function(&sources, sample));
    assert!(!is_test_function(&sources, &format!("{sample}_renamed")));
}

/// The function-shaped names in the `Evidence` paragraphs.
///
/// Sections are bounded by `**Evidence.**` and `**Status.**`; only backtick
/// spans there are considered. Spans with paths, spaces, generics or uppercase
/// types are prose or API references, not test names.
fn evidence_test_names(markdown: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut rest = markdown;

    while let Some(start) = rest.find("**Evidence.**") {
        rest = &rest[start + "**Evidence.**".len()..];
        let evidence = match rest.find("**Status.**") {
            Some(end) => &rest[..end],
            None => rest,
        };

        for span in evidence.split('`').skip(1).step_by(2) {
            if let Some(name) = function_name(span) {
                names.insert(name.to_string());
            }
        }

        // Move past this Evidence paragraph so the next `find` cannot match it
        // again. If there is no Status, this is the last section.
        rest = match rest.find("**Status.**") {
            Some(end) => &rest[end + "**Status.**".len()..],
            None => "",
        };
    }

    names
}

/// The last segment of a test-shaped function reference, normalized.
fn function_name(span: &str) -> Option<String> {
    // A name split over a Markdown line break is still one name:
    // `router::tests::\nnested_resources_use_the_foreign_key`.
    let normalized: String = span.split_whitespace().collect::<Vec<_>>().join(" ");
    let normalized = normalized
        .replace(" :: ", "::")
        .replace(":: ", "::")
        .replace(" ::", "::");
    let normalized = normalized.trim().trim_end_matches("()");

    if normalized.is_empty()
        || normalized.contains(' ')
        || normalized.chars().any(|character| {
            matches!(
                character,
                '/' | '\\' | '<' | '>' | '{' | '}' | '[' | ']' | '=' | '.' | '"' | '\''
            )
        })
    {
        return None;
    }

    // `Model::save`, `Adapter`, `QueryBuilder` are API references. A lowercase
    // path such as `query::tests::...` is a test reference.
    let first = normalized.split("::").next().unwrap_or(normalized);
    if first.chars().next().is_some_and(char::is_uppercase) {
        return None;
    }

    let last = normalized.rsplit("::").next().unwrap_or(normalized);
    if last.is_empty()
        || !last.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
        })
        || last
            .chars()
            .next()
            .is_some_and(|character| character.is_ascii_digit())
    {
        return None;
    }

    // A bare `save` or `all` is usually prose about an API. Test names carry an
    // underscore; qualified test names already passed the module check above.
    if !normalized.contains("::") && !last.contains('_') {
        return None;
    }

    Some(last.to_string())
}

struct Source {
    text: String,
}

/// Every `.rs` file under `crates/` and `examples/`, excluding build output.
fn rust_sources(root: &Path) -> Vec<Source> {
    let mut sources = Vec::new();
    for directory in ["crates", "examples"] {
        collect_rust(&root.join(directory), &mut sources);
    }
    sources
}

fn collect_rust(directory: &Path, sources: &mut Vec<Source>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if path.file_name().and_then(|name| name.to_str()) == Some("target") {
                continue;
            }
            collect_rust(&path, sources);
        } else if path.extension().and_then(|extension| extension.to_str()) == Some("rs") {
            if let Ok(text) = fs::read_to_string(&path) {
                sources.push(Source { text });
            }
        }
    }
}

/// Whether `name` is defined as a function with a test attribute within twenty
/// lines above it. Twenty covers doc comments and extra attributes; a helper
/// function without an attribute is not evidence.
fn is_test_function(sources: &[Source], name: &str) -> bool {
    let signature = format!("fn {name}(");
    sources.iter().any(|source| {
        let lines: Vec<&str> = source.text.lines().collect();
        lines.iter().enumerate().any(|(index, line)| {
            line.contains(&signature)
                && lines[index.saturating_sub(20)..=index]
                    .iter()
                    .any(|candidate| {
                        TEST_ATTRIBUTES
                            .iter()
                            .any(|attribute| candidate.contains(attribute))
                    })
        })
    })
}
