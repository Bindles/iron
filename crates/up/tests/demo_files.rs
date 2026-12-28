use std::path::Path;

use iron_up::demo::{blog_program, coverage, coverage_of_up, DEMO_FILES};
use iron_up::{parse, print, Language};

#[test]
fn demo_files_match_canonical_printing() {
    let program = blog_program();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (language, relative) in DEMO_FILES {
        let path = root.join(relative);
        let raw = std::fs::read(&path)
            .unwrap_or_else(|error| panic!("could not read {}: {error}", path.display()));
        if raw.iter().any(|b| *b == 13) {
            panic!(
                "{relative} contains a carriage return; the .up demo files must use LF line endings (see .gitattributes `*.up text eol=lf`)"
            );
        }
        let on_disk = String::from_utf8(raw)
            .unwrap_or_else(|error| panic!("could not read {} as UTF-8: {error}", path.display()));
        let expected = print(&program, *language).unwrap();
        assert_eq!(
            on_disk, expected,
            "{relative} must be an exact printing of the demo tree"
        );
        assert_eq!(
            parse(*language, &on_disk).unwrap(),
            program,
            "{relative} must parse back to the demo tree"
        );
    }
}

#[test]
fn demo_coverage_is_measured_and_complete_for_the_demo() {
    let coverage = coverage();
    assert_eq!(coverage.total_lines, 32);
    assert_eq!(coverage.covered_lines, 32);
    assert!((coverage.percent() - 100.0).abs() < f64::EPSILON);
}

#[test]
fn coverage_refuses_lines_outside_the_core() {
    let mut source = print(&blog_program(), Language::Up).unwrap();
    source.push_str("  before_action require_login\n");
    let error = coverage_of_up(&source).expect_err("out-of-core lines must be refused");
    assert!(error.to_string().starts_with("Rust-only"));
}
