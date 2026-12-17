//! Shared-case smoke test for the iron fixture.

use iron_conformance::{
    load_cases_dir, run_cases, CaseStatus, IronHost, LevelFilter, RunOptions, EXIT_PASS,
};
use std::path::PathBuf;

const CASES_HASH: &str = "6967f6ab3893eb72dc211b1c8bb9bfb073c1e977592db63aefc959ff6c29acae";

#[test]
fn iron_fixture_passes_all_shared_cases() {
    let cases_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/cases");
    let cases = load_cases_dir(&cases_dir).expect("shared cases should load");
    assert_eq!(cases.len(), 47, "expected all shared cases");

    let executable = env!("CARGO_BIN_EXE_conformance-fixture");
    let command = format!("\"{executable}\" --port 0");
    let mut host = IronHost::with_default_timeout(&command).expect("fixture should start");
    let result = run_cases(
        &mut host,
        &cases,
        &RunOptions {
            level: LevelFilter::All,
            ..RunOptions::default()
        },
    )
    .expect("shared run should not fail setup");

    for case in &result.report.cases {
        if case.status != CaseStatus::Pass {
            eprintln!(
                "case {} status {}: {}",
                case.id,
                case.status,
                case.message.as_deref().unwrap_or("")
            );
        }
    }
    assert_eq!(result.exit_code, EXIT_PASS);
    assert_eq!(result.report.summary.total, 47);
    assert_eq!(result.report.summary.pass, 47);
    assert_eq!(result.report.summary.fail, 0);
    assert_eq!(result.report.summary.skip, 0);
    assert_eq!(result.report.host, "iron");
    assert_eq!(result.report.fixture_spec, 4);
    assert_eq!(result.report.cases_hash, CASES_HASH);
}
