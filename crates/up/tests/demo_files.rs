use std::path::Path;

use iron_up::demo::{blog_program, coverage, coverage_of_up, DEMO_FILES};
use iron_up::{parse, print, Language};

#[test]
fn demo_files_match_canonical_printing() {
    let program = blog_program();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (language, relative) in DEMO_FILES {
        let path = root.join(relative);
        let on_disk = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("could not read {}: {error}", path.display()))
            .replace("\r\n", "\n");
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
