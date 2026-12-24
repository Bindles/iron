//! `iron certify` — run the shared conformance suite for an iron host.
//!
//! The command wraps the shared runner in `iron-conformance`: it loads the
//! shared cases, starts or connects to the iron fixture, runs every selected
//! case and returns the schema-1 report. The JSON report adds two fields that
//! the schema allows: `verdict`, a one-line summary with the counts, and
//! `next_actions`, a short ordered list for a person or coding agent.
//!
//! Exit codes match the runner: `0` when the selected suite passes, `1` when a
//! case fails, `3` when a required case is skipped, and `2` for a setup or
//! usage error. A completed failing run still prints the report; a setup error
//! uses the stable CLI error envelope.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use iron_conformance::{
    load_cases_dir, run_cases, CaseStatus, IronHost, LevelFilter, Report, ReportCase, RunOptions,
    EXIT_FAILURE, EXIT_PASS, EXIT_SKIP,
};
use serde_json::{json, Value};

use crate::cli::CertifyLevel;
use crate::envelope::Failure;

/// Environment variable that names the cases directory, when `--cases` is absent.
pub const ENV_CASES: &str = "IRON_CONFORMANCE_CASES";
/// Environment variable that names the fixture URL or command, when `--fixture` is absent.
pub const ENV_FIXTURE: &str = "IRON_CONFORMANCE_FIXTURE";

/// Options for one `iron certify` run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub host: String,
    pub cases: Option<String>,
    pub fixture: Option<String>,
    pub report: Option<String>,
    pub level: CertifyLevel,
    pub filter: Option<String>,
    pub fail_on_skip: bool,
}

/// Run `iron certify` and return the process exit code.
pub fn run(options: Options, json: bool) -> u8 {
    match execute(&options, json) {
        Ok((code, output)) => {
            print!("{output}");
            let _ = io::stdout().flush();
            code
        }
        Err(failure) => failure.report(json),
    }
}

/// Produce the exit code and output for one run without printing it.
pub(crate) fn execute(options: &Options, json: bool) -> Result<(u8, String), Failure> {
    if options.host != "iron" {
        return Err(setup_failure(
            format!("unknown host adapter `{}` (available: iron)", options.host),
            vec!["Run `iron certify --host iron` or omit --host.".to_string()],
        ));
    }
    let cases_dir = resolve_cases_dir(options)?;
    let cases = load_cases_dir(&cases_dir).map_err(|error| {
        setup_failure(
            format!(
                "could not load shared cases from `{}`: {error}",
                cases_dir.display()
            ),
            vec![
                "Check that --cases or IRON_CONFORMANCE_CASES points at the shared conformance/cases directory.".to_string(),
                "Run `iron certify --help` for usage.".to_string(),
            ],
        )
    })?;
    if cases.is_empty() {
        return Err(setup_failure(
            format!("no shared cases found under `{}`", cases_dir.display()),
            vec!["Point --cases at a directory with shared case JSON files.".to_string()],
        ));
    }
    let fixture = resolve_fixture(options, &cases_dir)?;
    let mut host = IronHost::with_default_timeout(&fixture).map_err(|error| {
        setup_failure(
            format!("could not start the conformance fixture: {error}"),
            vec![
                "Check --fixture URL|COMMAND (or IRON_CONFORMANCE_FIXTURE) and that the fixture starts on loopback.".to_string(),
                "Start the fixture with `CONFORMANCE=1` or pass a fixture command, then try again.".to_string(),
            ],
        )
    })?;
    let run_options = RunOptions {
        filter: options.filter.clone(),
        level: match options.level {
            CertifyLevel::Core => LevelFilter::Core,
            CertifyLevel::All => LevelFilter::All,
        },
        fail_on_skip: options.fail_on_skip,
        ..RunOptions::default()
    };
    let result = run_cases(&mut host, &cases, &run_options).map_err(|error| {
        setup_failure(
            format!("conformance setup failed: {error}"),
            vec![
                "Check the fixture handshake and that the fixture spec version matches the runner."
                    .to_string(),
                "Run `iron certify` again after fixing the fixture.".to_string(),
            ],
        )
    })?;

    let document = report_document(&result.report, result.exit_code);
    let document_text = serde_json::to_string_pretty(&document).map_err(|error| {
        setup_failure(
            format!("could not encode the conformance report: {error}"),
            vec!["Report this error as a bug in `iron certify`.".to_string()],
        )
    })?;
    if let Some(path) = options.report.as_deref() {
        let mut text = document_text.clone();
        text.push('\n');
        write_report(Path::new(path), &text).map_err(|error| {
            failure(
                2,
                "certify_report",
                format!("could not write report `{path}`: {error}"),
                vec!["Choose a writable path with --report PATH.".to_string()],
            )
        })?;
    }
    let output = if json {
        format!("{document_text}\n")
    } else {
        render_text(&result.report, result.exit_code, options.report.as_deref())
    };
    Ok((result.exit_code, output))
}

fn setup_failure(summary: impl Into<String>, next_actions: Vec<String>) -> Failure {
    failure(2, "certify_setup", summary, next_actions)
}

fn failure(
    exit_code: u8,
    code: &'static str,
    summary: impl Into<String>,
    next_actions: Vec<String>,
) -> Failure {
    Failure {
        exit_code,
        code,
        summary: summary.into(),
        where_: "iron certify".to_string(),
        next_actions,
    }
}

fn write_report(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, text)
}

fn resolve_cases_dir(options: &Options) -> Result<PathBuf, Failure> {
    if let Some(value) = options.cases.as_deref() {
        return existing_dir(PathBuf::from(value), "the --cases path");
    }
    if let Ok(value) = std::env::var(ENV_CASES) {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return existing_dir(PathBuf::from(trimmed), ENV_CASES);
        }
    }
    let cwd = std::env::current_dir().map_err(|error| {
        setup_failure(
            format!("could not read the current directory: {error}"),
            vec!["Run `iron certify --cases DIR` from the repository root.".to_string()],
        )
    })?;
    find_cases_dir(&cwd).ok_or_else(|| {
        setup_failure(
            "no shared cases directory found; pass --cases DIR or set IRON_CONFORMANCE_CASES"
                .to_string(),
            vec![
                "Run from the iron repository root, or pass `--cases conformance/cases`."
                    .to_string(),
                "Run `iron certify --help` for usage.".to_string(),
            ],
        )
    })
}

fn existing_dir(path: PathBuf, label: &str) -> Result<PathBuf, Failure> {
    if path.is_dir() {
        Ok(path)
    } else {
        Err(setup_failure(
            format!("{label} `{}` is not a directory", path.display()),
            vec!["Pass the shared conformance/cases directory with --cases DIR.".to_string()],
        ))
    }
}

/// Find `conformance/cases` in the current directory or one of its parents.
fn find_cases_dir(start: &Path) -> Option<PathBuf> {
    for ancestor in start.ancestors() {
        let candidate = ancestor.join("conformance").join("cases");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

fn resolve_fixture(options: &Options, cases_dir: &Path) -> Result<String, Failure> {
    if let Some(value) = options.fixture.as_deref() {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    if let Ok(value) = std::env::var(ENV_FIXTURE) {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    let cases_abs = std::path::absolute(cases_dir).unwrap_or_else(|_| cases_dir.to_path_buf());
    let root = cases_abs
        .ancestors()
        .find(|ancestor| ancestor.join("examples/conformance/Cargo.toml").is_file())
        .map(Path::to_path_buf);
    let Some(root) = root else {
        return Err(setup_failure(
            "no fixture given and no workspace conformance-fixture found; pass --fixture URL|COMMAND or set IRON_CONFORMANCE_FIXTURE".to_string(),
            vec![
                "Start the fixture and pass `--fixture http://127.0.0.1:PORT`.".to_string(),
                "Or pass a command, e.g. `--fixture \"cargo run -q -p conformance-fixture -- --port 0\"`.".to_string(),
            ],
        ));
    };
    if let Some(binary) = find_fixture_binary(&root) {
        return Ok(format!("\"{}\" --port 0", binary.display()));
    }
    let manifest = root.join("examples").join("conformance").join("Cargo.toml");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    Ok(format!(
        "\"{}\" run --quiet --manifest-path \"{}\" -- --port 0",
        cargo,
        manifest.display()
    ))
}

/// Prefer an already built fixture beside the CLI or in the workspace target
/// directory; fall back to `cargo run` when it has not been built yet.
fn find_fixture_binary(root: &Path) -> Option<PathBuf> {
    let name = format!("conformance-fixture{}", std::env::consts::EXE_SUFFIX);
    let mut candidates = Vec::new();
    if let Some(raw) = std::env::var_os("CARGO_TARGET_DIR") {
        let target = PathBuf::from(raw);
        let target = if target.is_absolute() {
            target
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(&target))
                .unwrap_or(target)
        };
        candidates.push(target.join("debug").join(&name));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(&name));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join(&name));
            }
        }
    }
    candidates.push(root.join("target").join("debug").join(&name));
    candidates.into_iter().find(|path| path.is_file())
}

/// The schema-1 report plus the additive `verdict` and `next_actions` fields.
pub(crate) fn report_document(report: &Report, exit_code: u8) -> Value {
    let mut document = serde_json::to_value(report).unwrap_or_else(|_| json!({}));
    if let Some(object) = document.as_object_mut() {
        object.insert(
            "verdict".to_string(),
            json!(verdict_line(report, exit_code)),
        );
        object.insert(
            "next_actions".to_string(),
            json!(next_actions(report, exit_code)),
        );
    }
    document
}

/// One-line verdict with the case counts.
pub(crate) fn verdict_line(report: &Report, exit_code: u8) -> String {
    let status = match exit_code {
        EXIT_PASS => "pass",
        EXIT_FAILURE => "fail",
        EXIT_SKIP => "skip",
        _ => "incomplete",
    };
    format!(
        "{status}: {} passed, {} failed, {} skipped ({} total)",
        report.summary.pass, report.summary.fail, report.summary.skip, report.summary.total
    )
}

/// Ordered next actions for a person or agent reading the report.
pub(crate) fn next_actions(report: &Report, exit_code: u8) -> Vec<String> {
    let mut actions = Vec::new();
    if exit_code == EXIT_PASS {
        actions.push("Attach this report as the conformance evidence for this change.".to_string());
        actions.push(
            "Rerun `iron certify` after changing the host, fixture or shared cases.".to_string(),
        );
        return actions;
    }
    if let Some(case) = report.cases.iter().find(|case| case.status.is_failure()) {
        let detail = case.message.as_deref().unwrap_or("see the report");
        actions.push(format!("Fix case `{}` first: {detail}", case.id));
    }
    if exit_code == EXIT_SKIP {
        if let Some(case) = report
            .cases
            .iter()
            .find(|case| case.status == CaseStatus::Skip)
        {
            let detail = case.message.as_deref().unwrap_or("skipped");
            actions.push(format!(
                "Make skipped case `{}` run and pass (a skip is not a pass): {detail}",
                case.id
            ));
        } else {
            actions.push(
                "A skipped case is not a pass; make every required case run and pass.".to_string(),
            );
        }
    }
    actions.push("Run `iron certify` again after the fix and compare the new report.".to_string());
    actions
}

/// Human output: one-line verdict, failed case lines, next actions and the report path.
fn render_text(report: &Report, exit_code: u8, report_path: Option<&str>) -> String {
    let mut out = String::new();
    out.push_str(&format!("verdict: {}\n", verdict_line(report, exit_code)));
    let failures: Vec<&ReportCase> = report
        .cases
        .iter()
        .filter(|case| case.status.is_failure())
        .collect();
    if !failures.is_empty() {
        out.push_str("failures:\n");
        for case in failures {
            out.push_str(&format!(
                "  - {}: {}\n",
                case.id,
                case.message.as_deref().unwrap_or("failed")
            ));
        }
    }
    out.push_str("next actions:\n");
    for action in next_actions(report, exit_code) {
        out.push_str(&format!("  - {action}\n"));
    }
    if let Some(path) = report_path {
        out.push_str(&format!("report: {path}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_conformance::{CaseStatus, ReportCase, Summary};
    use serde_json::Value;
    use std::process::Command;
    use std::sync::OnceLock;

    fn workspace_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates directory")
            .parent()
            .expect("repository root")
            .to_path_buf()
    }

    fn fixture_binary() -> PathBuf {
        static BINARY: OnceLock<PathBuf> = OnceLock::new();
        BINARY
            .get_or_init(|| {
                let root = workspace_root();
                let target = match std::env::var_os("CARGO_TARGET_DIR") {
                    Some(raw) => {
                        let path = PathBuf::from(raw);
                        if path.is_absolute() {
                            path
                        } else {
                            std::env::current_dir()
                                .map(|cwd| cwd.join(&path))
                                .unwrap_or(path)
                        }
                    }
                    None => root.join("target"),
                };
                let binary = target.join("debug").join(format!(
                    "conformance-fixture{}",
                    std::env::consts::EXE_SUFFIX
                ));
                if !binary.is_file() {
                    let cargo = std::env::var_os("CARGO")
                        .unwrap_or_else(|| std::ffi::OsString::from("cargo"));
                    let status = Command::new(cargo)
                        .arg("build")
                        .arg("--quiet")
                        .arg("--manifest-path")
                        .arg(root.join("Cargo.toml"))
                        .arg("-p")
                        .arg("conformance-fixture")
                        .status()
                        .expect("run cargo build for conformance-fixture");
                    assert!(
                        status.success(),
                        "cargo build -p conformance-fixture failed"
                    );
                }
                assert!(
                    binary.is_file(),
                    "fixture binary missing at {}",
                    binary.display()
                );
                binary
            })
            .clone()
    }

    fn fixture_command() -> String {
        format!("\"{}\" --port 0", fixture_binary().display())
    }

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "iron-certify-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create temp directory");
        path
    }

    fn report_schema() -> Value {
        let path = workspace_root().join("conformance/schema/report.schema.json");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        serde_json::from_str(&text).expect("report schema JSON")
    }

    fn resolve_ref<'a>(root: &'a Value, reference: &str) -> &'a Value {
        let mut current = root;
        for part in reference.trim_start_matches("#/").split('/') {
            let key = part.replace("~1", "/").replace("~0", "~");
            current = current
                .get(&key)
                .unwrap_or_else(|| panic!("unresolved $ref `{reference}`"));
        }
        current
    }

    fn type_matches(instance: &Value, kind: &str) -> bool {
        match kind {
            "object" => instance.is_object(),
            "array" => instance.is_array(),
            "string" => instance.is_string(),
            "integer" => instance.is_i64() || instance.is_u64(),
            "number" => instance.is_number(),
            "boolean" => instance.is_boolean(),
            "null" => instance.is_null(),
            other => panic!("unsupported schema type `{other}`"),
        }
    }

    fn pattern_matches(pattern: &str, text: &str) -> bool {
        match pattern {
            "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$" => {
                let bytes = text.as_bytes();
                bytes.len() == 20
                    && bytes[4] == b'-'
                    && bytes[7] == b'-'
                    && bytes[10] == b'T'
                    && bytes[13] == b':'
                    && bytes[16] == b':'
                    && bytes[19] == b'Z'
                    && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
                        .iter()
                        .all(|index| bytes[*index].is_ascii_digit())
            }
            "^[0-9a-f]{64}$" => {
                text.len() == 64
                    && text
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            }
            other => panic!("unsupported pattern in the small test validator: {other}"),
        }
    }

    /// Validate the keywords used by `conformance/schema/report.schema.json`.
    fn validate_schema(root: &Value, schema: &Value, instance: &Value, path: &str) -> Vec<String> {
        let mut errors = Vec::new();
        let map = match schema {
            Value::Bool(true) => return errors,
            Value::Bool(false) => {
                errors.push(format!("{path}: false schema"));
                return errors;
            }
            Value::Object(map) => map,
            _ => return errors,
        };
        if let Some(Value::String(reference)) = map.get("$ref") {
            errors.extend(validate_schema(
                root,
                resolve_ref(root, reference),
                instance,
                path,
            ));
        }
        if let Some(Value::Array(list)) = map.get("allOf") {
            for sub in list {
                errors.extend(validate_schema(root, sub, instance, path));
            }
        }
        if let Some(if_schema) = map.get("if") {
            if validate_schema(root, if_schema, instance, path).is_empty() {
                if let Some(then_schema) = map.get("then") {
                    errors.extend(validate_schema(root, then_schema, instance, path));
                }
            }
        }
        match map.get("type") {
            Some(Value::String(kind)) => {
                if !type_matches(instance, kind) {
                    errors.push(format!("{path}: expected type {kind}"));
                    return errors;
                }
            }
            Some(Value::Array(kinds)) => {
                let ok = kinds
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|kind| type_matches(instance, kind));
                if !ok {
                    errors.push(format!("{path}: expected one of {kinds:?}"));
                    return errors;
                }
            }
            _ => {}
        }
        if let Some(expected) = map.get("const") {
            if instance != expected {
                errors.push(format!("{path}: expected const {expected}, got {instance}"));
            }
        }
        if let Some(Value::Array(options)) = map.get("enum") {
            if !options.iter().any(|option| option == instance) {
                errors.push(format!("{path}: {instance} is not in the enum"));
            }
        }
        if let Value::String(text) = instance {
            if let Some(Value::String(pattern)) = map.get("pattern") {
                if !pattern_matches(pattern, text) {
                    errors.push(format!("{path}: `{text}` does not match `{pattern}`"));
                }
            }
            if let Some(Value::Number(min)) = map.get("minLength") {
                if text.chars().count() < min.as_u64().unwrap_or(0) as usize {
                    errors.push(format!("{path}: shorter than minLength {min}"));
                }
            }
        }
        if let Value::Number(number) = instance {
            if let Some(Value::Number(min)) = map.get("minimum") {
                if number.as_f64().unwrap_or(0.0) < min.as_f64().unwrap_or(0.0) {
                    errors.push(format!("{path}: below minimum {min}"));
                }
            }
        }
        if let Some(Value::Object(properties)) = map.get("properties") {
            if let Value::Object(object) = instance {
                for (name, property_schema) in properties {
                    if let Some(value) = object.get(name) {
                        errors.extend(validate_schema(
                            root,
                            property_schema,
                            value,
                            &format!("{path}.{name}"),
                        ));
                    }
                }
            }
        }
        if let Some(Value::Array(required)) = map.get("required") {
            if let Value::Object(object) = instance {
                for name in required.iter().filter_map(Value::as_str) {
                    if !object.contains_key(name) {
                        errors.push(format!("{path}: missing required `{name}`"));
                    }
                }
            }
        }
        if let Some(items) = map.get("items") {
            if let Value::Array(array) = instance {
                for (index, item) in array.iter().enumerate() {
                    errors.extend(validate_schema(
                        root,
                        items,
                        item,
                        &format!("{path}[{index}]"),
                    ));
                }
            }
        }
        errors
    }

    fn assert_report_schema(document: &Value) {
        let schema = report_schema();
        let errors = validate_schema(&schema, &schema, document, "$");
        assert!(
            errors.is_empty(),
            "report does not match report.schema.json:\n{errors:#?}\n{document:#}"
        );
    }

    fn sample_case(id: &str, status: CaseStatus) -> ReportCase {
        ReportCase {
            id: id.to_string(),
            status,
            duration_ms: 5,
            step: if status.is_failure() { Some(1) } else { None },
            expected: if status.is_failure() {
                Some(json!(200))
            } else {
                None
            },
            actual: if status.is_failure() {
                Some(json!(500))
            } else {
                None
            },
            message: if status.is_failure() {
                Some("status: expected 200, got 500".to_string())
            } else {
                None
            },
        }
    }

    fn sample_report(cases: Vec<ReportCase>) -> Report {
        let pass = cases
            .iter()
            .filter(|case| case.status == CaseStatus::Pass)
            .count();
        let fail = cases.iter().filter(|case| case.status.is_failure()).count();
        let skip = cases
            .iter()
            .filter(|case| case.status == CaseStatus::Skip)
            .count();
        Report {
            schema: 1,
            host: "iron".to_string(),
            host_version: "1.0.0".to_string(),
            fixture_spec: 7,
            runner: "iron-conformance".to_string(),
            started: "2026-12-20T00:00:00Z".to_string(),
            cases_hash: "a".repeat(64),
            summary: Summary {
                total: cases.len(),
                pass,
                fail,
                skip,
            },
            cases,
        }
    }

    #[test]
    fn verdict_and_next_actions_describe_pass_fail_and_skip() {
        let pass = sample_report(vec![sample_case("orm.pass", CaseStatus::Pass)]);
        assert_eq!(
            verdict_line(&pass, EXIT_PASS),
            "pass: 1 passed, 0 failed, 0 skipped (1 total)"
        );
        let pass_actions = next_actions(&pass, EXIT_PASS);
        assert!(pass_actions[0].contains("conformance evidence"));

        let fail = sample_report(vec![
            sample_case("orm.pass", CaseStatus::Pass),
            sample_case("orm.fail", CaseStatus::Fail),
        ]);
        assert_eq!(
            verdict_line(&fail, EXIT_FAILURE),
            "fail: 1 passed, 1 failed, 0 skipped (2 total)"
        );
        let fail_actions = next_actions(&fail, EXIT_FAILURE);
        assert!(fail_actions[0].contains("`orm.fail`"));
        assert!(fail_actions[0].contains("expected 200, got 500"));

        let skip = sample_report(vec![sample_case("orm.skip", CaseStatus::Skip)]);
        assert_eq!(
            verdict_line(&skip, EXIT_SKIP),
            "skip: 0 passed, 0 failed, 1 skipped (1 total)"
        );
        assert!(next_actions(&skip, EXIT_SKIP)
            .iter()
            .any(|action| action.contains("skip is not a pass")));

        let text = render_text(&fail, EXIT_FAILURE, Some("out/report.json"));
        assert!(text.starts_with("verdict: fail: 1 passed, 1 failed, 0 skipped (2 total)\n"));
        assert!(text.contains("failures:\n  - orm.fail: status: expected 200, got 500\n"));
        assert!(text.contains("next actions:\n"));
        assert!(text.contains("report: out/report.json\n"));

        let document = report_document(&pass, EXIT_PASS);
        assert_eq!(
            document["verdict"],
            "pass: 1 passed, 0 failed, 0 skipped (1 total)"
        );
        assert!(!document["next_actions"].as_array().unwrap().is_empty());
        assert_report_schema(&document);
    }

    #[test]
    fn unknown_host_is_a_setup_failure() {
        let options = Options {
            host: "go".to_string(),
            cases: None,
            fixture: None,
            report: None,
            level: CertifyLevel::Core,
            filter: None,
            fail_on_skip: false,
        };
        let failure = execute(&options, true).expect_err("go is not an iron host adapter");
        assert_eq!(failure.exit_code, 2);
        assert_eq!(failure.code, "certify_setup");
        assert_eq!(failure.where_, "iron certify");
        assert!(failure.summary.contains("unknown host adapter `go`"));
        assert!(failure.document()["error"]["nextActions"].is_array());
    }

    #[test]
    fn certify_passes_on_the_fixture_and_writes_a_valid_report() {
        let cases = workspace_root().join("conformance").join("cases");
        let output_dir = temp_dir("pass");
        let report_path = output_dir.join("report.json");
        let options = Options {
            host: "iron".to_string(),
            cases: Some(cases.display().to_string()),
            fixture: Some(fixture_command()),
            report: Some(report_path.display().to_string()),
            level: CertifyLevel::Core,
            filter: Some("orm.posts.http_lists_seed_posts".to_string()),
            fail_on_skip: false,
        };

        let (code, output) = execute(&options, true).expect("certify pass");
        assert_eq!(code, 0, "{output}");
        let document: Value = serde_json::from_str(&output).expect("certify JSON");
        assert_report_schema(&document);
        assert_eq!(document["schema"], 1);
        assert_eq!(document["host"], "iron");
        assert_eq!(document["summary"]["total"], 1);
        assert_eq!(document["summary"]["pass"], 1);
        assert_eq!(document["summary"]["fail"], 0);
        assert_eq!(document["summary"]["skip"], 0);
        assert_eq!(document["cases"][0]["status"], "pass");
        assert_eq!(
            document["verdict"],
            "pass: 1 passed, 0 failed, 0 skipped (1 total)"
        );
        assert!(!document["next_actions"].as_array().unwrap().is_empty());

        let written = std::fs::read_to_string(&report_path).expect("read report file");
        assert_eq!(written, output, "the --report file matches the JSON output");
        let written_document: Value = serde_json::from_str(&written).expect("report JSON");
        assert_report_schema(&written_document);

        let _ = std::fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn certify_returns_nonzero_on_a_seeded_failure() {
        let cases_dir = temp_dir("failure-cases");
        let failed_case = json!({
            "schema": 1,
            "id": "certify.seeded_failure",
            "feature": "certify.seeded",
            "level": "core",
            "steps": [{
                "when": {"kind": "http", "method": "GET", "path": "/__conformance/ready"},
                "then": {"status": 599}
            }]
        });
        std::fs::write(
            cases_dir.join("seeded_failure.json"),
            serde_json::to_string_pretty(&failed_case).unwrap(),
        )
        .expect("write seeded case");

        let options = Options {
            host: "iron".to_string(),
            cases: Some(cases_dir.display().to_string()),
            fixture: Some(fixture_command()),
            report: None,
            level: CertifyLevel::Core,
            filter: None,
            fail_on_skip: false,
        };

        let (code, output) = execute(&options, true).expect("certify seeded failure");
        assert_eq!(code, 1, "{output}");
        let document: Value = serde_json::from_str(&output).expect("certify failure JSON");
        assert_report_schema(&document);
        assert_eq!(document["schema"], 1);
        assert_eq!(document["summary"]["total"], 1);
        assert_eq!(document["summary"]["pass"], 0);
        assert_eq!(document["summary"]["fail"], 1);
        assert_eq!(document["summary"]["skip"], 0);
        assert_eq!(document["cases"][0]["status"], "fail");
        assert_eq!(document["cases"][0]["expected"], 599);
        assert_eq!(document["cases"][0]["actual"], 200);
        assert_eq!(
            document["verdict"],
            "fail: 0 passed, 1 failed, 0 skipped (1 total)"
        );
        assert!(document["next_actions"][0]
            .as_str()
            .unwrap()
            .contains("certify.seeded_failure"));

        let (human_code, human) = execute(&options, false).expect("certify human failure");
        assert_eq!(human_code, 1);
        assert!(human.starts_with("verdict: fail: 0 passed, 1 failed, 0 skipped (1 total)\n"));
        assert!(human.contains("failures:\n  - certify.seeded_failure:"));
        assert!(human.contains("next actions:\n"));

        let _ = std::fs::remove_dir_all(&cases_dir);
    }
}
