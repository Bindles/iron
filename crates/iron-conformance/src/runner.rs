//! The conformance runner: fixture lifecycle, step assertions, captures and
//! report writing.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::Path;
use std::str::FromStr;
use std::time::Instant;

use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::case::{
    hash_cases, valid_capture_name, CaptureSpec, Case, Level, Step, Then, When, Where,
    FIXTURE_SPEC_VERSION,
};
use crate::host::{Host, HostErrorKind, StateNeeds};
use crate::matcher::{subset_matches, value_matches};
use crate::time::utc_now;

/// Report format version written by this crate.
pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// Every core case passed.
pub const EXIT_PASS: u8 = 0;
/// At least one core case failed, timed out or had an assertion failure.
pub const EXIT_FAILURE: u8 = 1;
/// Setup error: bad cases, bad fixture, handshake or version mismatch.
pub const EXIT_SETUP: u8 = 2;
/// A skip without approval.
pub const EXIT_SKIP: u8 = 3;

/// Which case levels to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LevelFilter {
    /// Run core cases only (the default, for a claim).
    #[default]
    Core,
    /// Run core, extended and quarantine cases.
    All,
}

impl LevelFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::All => "all",
        }
    }
}

impl FromStr for LevelFilter {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "core" => Ok(Self::Core),
            "all" => Ok(Self::All),
            other => Err(format!(
                "unknown level `{other}` (expected `core` or `all`)"
            )),
        }
    }
}

impl fmt::Display for LevelFilter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Options for one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOptions {
    /// Run cases whose id or feature starts with this prefix.
    pub filter: Option<String>,
    /// Core only (default) or all levels.
    pub level: LevelFilter,
    /// Treat a skip of any level as exit code 3. A skipped core case always
    /// exits with code 3.
    pub fail_on_skip: bool,
    /// Fixture spec version the runner expects from the handshake.
    pub expected_fixture_spec: u32,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            filter: None,
            level: LevelFilter::Core,
            fail_on_skip: false,
            expected_fixture_spec: FIXTURE_SPEC_VERSION,
        }
    }
}

/// A setup failure. The caller maps this to exit code 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupError {
    NoCases(String),
    Host {
        phase: &'static str,
        message: String,
    },
    FixtureSpec {
        expected: u32,
        actual: u32,
    },
}

impl SetupError {
    pub fn host(phase: &'static str, message: impl Into<String>) -> Self {
        Self::Host {
            phase,
            message: message.into(),
        }
    }
}

impl fmt::Display for SetupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCases(message) => formatter.write_str(message),
            Self::Host { phase, message } => {
                write!(formatter, "host {phase} failed: {message}")
            }
            Self::FixtureSpec { expected, actual } => write!(
                formatter,
                "fixture spec mismatch: runner expects {expected}, fixture reports {actual}"
            ),
        }
    }
}

impl std::error::Error for SetupError {}

/// The outcome of one case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseStatus {
    Pass,
    Fail,
    Timeout,
    Skip,
}

impl CaseStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Timeout => "timeout",
            Self::Skip => "skip",
        }
    }

    pub fn is_failure(self) -> bool {
        matches!(self, Self::Fail | Self::Timeout)
    }
}

impl fmt::Display for CaseStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Counts for the report. `fail` includes `timeout` cases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
pub struct Summary {
    pub total: usize,
    pub pass: usize,
    pub fail: usize,
    pub skip: usize,
}

/// One case entry in the report.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportCase {
    pub id: String,
    pub status: CaseStatus,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The JSON report from CONFORMANCE.md section 5.5, plus `cases_hash`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub schema: u32,
    pub host: String,
    pub host_version: String,
    pub fixture_spec: u32,
    pub runner: String,
    pub started: String,
    pub cases_hash: String,
    pub summary: Summary,
    pub cases: Vec<ReportCase>,
}

impl Report {
    /// Pretty JSON for the report.
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// Write the report to a path, creating its parent directory if needed.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let mut text = serde_json::to_string_pretty(self)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        text.push('\n');
        std::fs::write(path, text)
    }
}

/// The report and exit code of a completed run.
#[derive(Debug, Clone, PartialEq)]
pub struct RunResult {
    pub report: Report,
    pub exit_code: u8,
}

/// Run the selected cases against `host`. Setup errors are returned as `Err`
/// and map to exit code 2.
pub fn run_cases<H: Host + ?Sized>(
    host: &mut H,
    cases: &[Case],
    options: &RunOptions,
) -> Result<RunResult, SetupError> {
    let started = utc_now();
    run_cases_at(host, cases, options, &started)
}

/// Like [`run_cases`], with an explicit `started` timestamp for deterministic
/// report tests.
pub fn run_cases_at<H: Host + ?Sized>(
    host: &mut H,
    cases: &[Case],
    options: &RunOptions,
    started: &str,
) -> Result<RunResult, SetupError> {
    let selected: Vec<&Case> = cases
        .iter()
        .filter(|case| case_selected(case, options))
        .collect();
    if selected.is_empty() {
        let scope = match &options.filter {
            Some(prefix) => format!("filter `{prefix}`"),
            None => "the loaded cases".to_string(),
        };
        return Err(SetupError::NoCases(format!(
            "no cases matched {scope} at level {}",
            options.level
        )));
    }

    let handshake = host
        .handshake()
        .map_err(|error| SetupError::host("handshake", error.to_string()))?;
    if handshake.fixture_spec != options.expected_fixture_spec {
        return Err(SetupError::FixtureSpec {
            expected: options.expected_fixture_spec,
            actual: handshake.fixture_spec,
        });
    }
    let cases_hash = hash_cases(cases);

    let mut summary = Summary {
        total: selected.len(),
        ..Summary::default()
    };
    let mut report_cases = Vec::with_capacity(selected.len());
    let mut core_failed = false;
    let mut core_skipped = false;
    let mut any_skipped = false;

    for case in selected.iter().copied() {
        let case_start = Instant::now();
        if let Some(reason) = host.skip_reason(case) {
            any_skipped = true;
            if case.level == Level::Core {
                core_skipped = true;
            }
            summary.skip += 1;
            report_cases.push(ReportCase {
                id: case.id.clone(),
                status: CaseStatus::Skip,
                duration_ms: elapsed_ms(case_start),
                step: None,
                expected: None,
                actual: None,
                message: Some(reason),
            });
            continue;
        }

        setup_case(host, case).map_err(|message| {
            SetupError::host("setup", format!("case `{}` {message}", case.id))
        })?;

        let mut variables = BTreeMap::new();
        let mut failure: Option<FailureRecord> = None;
        let mut last_step = 0u32;

        for (index, step) in case.steps.iter().enumerate() {
            let step_number = (index + 1) as u32;
            if let Some(seconds) = step.advance {
                host.advance_clock(seconds).map_err(|error| {
                    SetupError::host(
                        "clock advance",
                        format!("case `{}` step {step_number}: {error}", case.id),
                    )
                })?;
            }

            let when = match substitute_when(&step.when, &variables) {
                Ok(when) => when,
                Err(message) => {
                    failure = Some(FailureRecord {
                        step: step_number,
                        timed_out: false,
                        expected: expected_then(step),
                        actual: Value::Null,
                        message: format!("step {step_number}: {message}"),
                    });
                    break;
                }
            };

            let actual = match host.execute_with_state(&when, state_needs(step)) {
                Ok(actual) => actual,
                Err(error) => {
                    let timed_out = error.kind == HostErrorKind::Timeout;
                    let label = if timed_out { "timeout" } else { "host error" };
                    failure = Some(FailureRecord {
                        step: step_number,
                        timed_out,
                        expected: expected_then(step),
                        actual: Value::Null,
                        message: format!("step {step_number}: {label}: {}", error.message),
                    });
                    break;
                }
            };

            if let Err(mismatch) = evaluate_then(&step.when, &step.then, &actual) {
                failure = Some(FailureRecord {
                    step: step_number,
                    timed_out: false,
                    expected: mismatch.expected,
                    actual: mismatch.actual,
                    message: format!("step {step_number}: {}", mismatch.message),
                });
                break;
            }

            if let Err(mismatch) = apply_captures(&step.capture, &actual, &mut variables) {
                failure = Some(FailureRecord {
                    step: step_number,
                    timed_out: false,
                    expected: mismatch.expected,
                    actual: mismatch.actual,
                    message: format!("step {step_number}: {}", mismatch.message),
                });
                break;
            }
            last_step = step_number;
        }

        let duration_ms = elapsed_ms(case_start);
        match failure {
            Some(record) => {
                if case.level == Level::Core {
                    core_failed = true;
                }
                summary.fail += 1;
                report_cases.push(ReportCase {
                    id: case.id.clone(),
                    status: if record.timed_out {
                        CaseStatus::Timeout
                    } else {
                        CaseStatus::Fail
                    },
                    duration_ms,
                    step: Some(record.step),
                    expected: Some(record.expected),
                    actual: Some(record.actual),
                    message: Some(record.message),
                });
            }
            None => {
                summary.pass += 1;
                report_cases.push(ReportCase {
                    id: case.id.clone(),
                    status: CaseStatus::Pass,
                    duration_ms,
                    step: Some(last_step),
                    expected: None,
                    actual: None,
                    message: None,
                });
            }
        }
    }

    let exit_code = compute_exit_code(core_failed, core_skipped, any_skipped, options.fail_on_skip);
    let report = Report {
        schema: REPORT_SCHEMA_VERSION,
        host: handshake.host,
        host_version: handshake.host_version,
        fixture_spec: handshake.fixture_spec,
        runner: format!("iron-conformance {}", env!("CARGO_PKG_VERSION")),
        started: started.to_string(),
        cases_hash,
        summary,
        cases: report_cases,
    };
    Ok(RunResult { report, exit_code })
}

fn case_selected(case: &Case, options: &RunOptions) -> bool {
    let level_ok = match options.level {
        LevelFilter::Core => case.level == Level::Core,
        LevelFilter::All => true,
    };
    if !level_ok {
        return false;
    }
    match &options.filter {
        None => true,
        Some(prefix) => case.id.starts_with(prefix) || case.feature.starts_with(prefix),
    }
}

fn compute_exit_code(
    core_failed: bool,
    core_skipped: bool,
    any_skipped: bool,
    fail_on_skip: bool,
) -> u8 {
    if core_failed {
        EXIT_FAILURE
    } else if core_skipped || (fail_on_skip && any_skipped) {
        EXIT_SKIP
    } else {
        EXIT_PASS
    }
}

fn state_needs(step: &Step) -> StateNeeds {
    let mut needs = StateNeeds::NONE;
    let then = &step.then;
    if then.mail.is_some() {
        needs = needs.union(StateNeeds::MAIL);
    }
    if then.jobs.is_some() {
        needs = needs.union(StateNeeds::JOBS);
    }
    if then.trace.is_some() {
        needs = needs.union(StateNeeds::TRACE);
    }
    if then.audit.is_some() {
        needs = needs.union(StateNeeds::AUDIT);
    }
    if then.flags.is_some() {
        needs = needs.union(StateNeeds::FLAGS);
    }
    for capture in step.capture.values() {
        let root = capture.from.split('.').next().unwrap_or_default();
        needs = needs.union(match root {
            "mail" => StateNeeds::MAIL,
            "jobs" => StateNeeds::JOBS,
            "trace" => StateNeeds::TRACE,
            "audit" => StateNeeds::AUDIT,
            "flags" => StateNeeds::FLAGS,
            _ => StateNeeds::NONE,
        });
    }
    needs
}

fn setup_case<H: Host + ?Sized>(host: &mut H, case: &Case) -> Result<(), String> {
    host.reset()
        .map_err(|error| format!("reset failed: {error}"))?;
    host.set_clock(case.clock_at())
        .map_err(|error| format!("set clock failed: {error}"))?;
    if let Some(given) = &case.given {
        host.apply_given(given)
            .map_err(|error| format!("seed failed: {error}"))?;
    }
    Ok(())
}

fn elapsed_ms(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

struct FailureRecord {
    step: u32,
    timed_out: bool,
    expected: Value,
    actual: Value,
    message: String,
}

struct AssertionFailure {
    expected: Value,
    actual: Value,
    message: String,
}

impl AssertionFailure {
    fn new(expected: Value, actual: Value, message: impl Into<String>) -> Self {
        Self {
            expected,
            actual,
            message: message.into(),
        }
    }
}

fn expected_then(step: &Step) -> Value {
    serde_json::to_value(&step.then).unwrap_or(Value::Null)
}

fn evaluate_then(when: &When, then: &Then, actual: &Value) -> Result<(), AssertionFailure> {
    if let Some(expected_status) = then.status {
        let actual_status = actual.get("status").cloned().unwrap_or(Value::Null);
        if actual_status.as_u64() != Some(u64::from(expected_status)) {
            let message = format!(
                "status: expected {expected_status}, got {}",
                short(&actual_status)
            );
            return Err(AssertionFailure::new(
                Value::from(expected_status),
                actual_status,
                message,
            ));
        }
    }

    if let Some(expected_headers) = &then.headers {
        let actual_headers = actual.get("headers").and_then(Value::as_object);
        for (name, expected_value) in expected_headers {
            let found = actual_headers.and_then(|headers| {
                headers
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(name))
            });
            match found {
                Some((_, Value::String(actual_value))) if actual_value == expected_value => {}
                Some((key, value)) => {
                    return Err(AssertionFailure::new(
                        Value::String(expected_value.clone()),
                        value.clone(),
                        format!(
                            "header `{name}` (matched header `{key}`): expected {expected_value:?}, got {}",
                            short(value)
                        ),
                    ));
                }
                None => {
                    return Err(AssertionFailure::new(
                        Value::String(expected_value.clone()),
                        Value::Null,
                        format!("header `{name}`: expected {expected_value:?}, header missing"),
                    ));
                }
            }
        }
    }

    if let Some(body) = &then.body {
        if let Some(expected_json) = &body.json {
            match actual_json(actual) {
                Some(actual_json) => {
                    if let Err(message) = subset_matches(expected_json, &actual_json) {
                        return Err(AssertionFailure::new(
                            expected_json.clone(),
                            actual_json,
                            format!("body.json: {message}"),
                        ));
                    }
                }
                None => {
                    return Err(AssertionFailure::new(
                        expected_json.clone(),
                        Value::Null,
                        "body.json: the step result has no JSON body",
                    ));
                }
            }
        }
        if let Some(expected_text) = &body.text {
            let actual_text = actual_text(actual);
            if actual_text.as_deref() != Some(expected_text.as_str()) {
                let actual_value = actual_text.map(Value::String).unwrap_or(Value::Null);
                return Err(AssertionFailure::new(
                    Value::String(expected_text.clone()),
                    actual_value,
                    "body.text: expected exact body text",
                ));
            }
        }
        if let Some(needle) = &body.contains {
            let actual_text = actual_text(actual);
            let matches = actual_text
                .as_ref()
                .is_some_and(|text| text.contains(needle.as_str()));
            if !matches {
                let actual_value = actual_text.map(Value::String).unwrap_or(Value::Null);
                return Err(AssertionFailure::new(
                    Value::String(needle.clone()),
                    actual_value,
                    format!("body.contains: expected substring {needle:?}"),
                ));
            }
        }
        if let Some(expected_html) = &body.html {
            let actual_text = actual_text(actual);
            let expected_normalized = normalize_html_space(expected_html);
            let matches = actual_text
                .as_ref()
                .is_some_and(|text| normalize_html_space(text).contains(&expected_normalized));
            if !matches {
                let actual_value = actual_text.map(Value::String).unwrap_or(Value::Null);
                return Err(AssertionFailure::new(
                    Value::String(expected_html.clone()),
                    actual_value,
                    format!(
                        "body.html: expected normalized HTML to contain {expected_normalized:?}"
                    ),
                ));
            }
        }
        if let Some(forbidden) = &body.not_contains {
            let Some(actual_value) = actual_text(actual) else {
                return Err(AssertionFailure::new(
                    Value::Array(forbidden.iter().cloned().map(Value::String).collect()),
                    Value::Null,
                    "body.not_contains: the step result has no body text",
                ));
            };
            for needle in forbidden {
                if actual_value.contains(needle.as_str()) {
                    return Err(AssertionFailure::new(
                        Value::String(format!("body without substring {needle:?}")),
                        Value::String(actual_value),
                        format!("body.not_contains: body contains forbidden substring {needle:?}"),
                    ));
                }
            }
        }
    }

    if let Some(expected_rows) = &then.rows {
        let actual_rows_value = actual.get("rows").cloned().unwrap_or(Value::Null);
        let Some(actual_rows) = actual_rows_value.as_array() else {
            return Err(AssertionFailure::new(
                Value::Array(expected_rows.clone()),
                actual_rows_value,
                "rows: expected an array",
            ));
        };
        if when.rows_are_ordered() {
            if actual_rows.len() != expected_rows.len() {
                return Err(AssertionFailure::new(
                    Value::Array(expected_rows.clone()),
                    actual_rows_value.clone(),
                    format!(
                        "rows (ordered): expected {} rows, got {}",
                        expected_rows.len(),
                        actual_rows.len()
                    ),
                ));
            }
            for (index, (expected_row, actual_row)) in
                expected_rows.iter().zip(actual_rows.iter()).enumerate()
            {
                if let Err(message) = value_matches(expected_row, actual_row) {
                    return Err(AssertionFailure::new(
                        Value::Array(expected_rows.clone()),
                        actual_rows_value.clone(),
                        format!("rows[{index}] (ordered): {message}"),
                    ));
                }
            }
        } else if !rows_match_unordered(expected_rows, actual_rows) {
            return Err(AssertionFailure::new(
                Value::Array(expected_rows.clone()),
                actual_rows_value,
                "rows: expected rows did not match as a set",
            ));
        }
    }

    if let Some(expected_row) = &then.row {
        let actual_row = actual.get("row").cloned().unwrap_or(Value::Null);
        if let Err(message) = value_matches(expected_row, &actual_row) {
            return Err(AssertionFailure::new(
                expected_row.clone(),
                actual_row,
                format!("row: {message}"),
            ));
        }
    }

    if let Some(expected_count) = then.count {
        let actual_count = actual.get("count").cloned().unwrap_or(Value::Null);
        if actual_count.as_i64() != Some(expected_count) {
            let message = format!(
                "count: expected {expected_count}, got {}",
                short(&actual_count)
            );
            return Err(AssertionFailure::new(
                Value::from(expected_count),
                actual_count,
                message,
            ));
        }
    }

    let optional_assertions = [
        ("errors", then.errors.as_ref()),
        ("mail", then.mail.as_ref()),
        ("jobs", then.jobs.as_ref()),
        ("trace", then.trace.as_ref()),
        ("audit", then.audit.as_ref()),
        ("flags", then.flags.as_ref()),
        ("cookies", then.cookies.as_ref()),
    ];
    for (key, expected) in optional_assertions {
        if let Some(expected) = expected {
            let actual_value = actual.get(key).cloned().unwrap_or(Value::Null);
            if let Err(message) = value_matches(expected, &actual_value) {
                return Err(AssertionFailure::new(
                    expected.clone(),
                    actual_value,
                    format!("{key}: {message}"),
                ));
            }
        }
    }

    Ok(())
}

fn actual_text(actual: &Value) -> Option<String> {
    match actual.get("body")? {
        Value::String(text) => Some(text.clone()),
        Value::Object(body) => match body.get("text") {
            Some(Value::String(text)) => Some(text.clone()),
            _ => body
                .get("json")
                .and_then(|json| serde_json::to_string(json).ok()),
        },
        _ => None,
    }
}

fn actual_json(actual: &Value) -> Option<Value> {
    match actual.get("body")? {
        Value::String(text) => serde_json::from_str::<Value>(text).ok(),
        Value::Object(body) => {
            if let Some(json) = body.get("json") {
                return Some(json.clone());
            }
            if let Some(Value::String(text)) = body.get("text") {
                return serde_json::from_str::<Value>(text).ok();
            }
            Some(Value::Object(body.clone()))
        }
        other => Some(other.clone()),
    }
}

fn rows_match_unordered(expected: &[Value], actual: &[Value]) -> bool {
    if expected.len() != actual.len() {
        return false;
    }
    let mut used = vec![false; actual.len()];
    fn match_from(index: usize, expected: &[Value], actual: &[Value], used: &mut [bool]) -> bool {
        if index == expected.len() {
            return true;
        }
        for candidate in 0..actual.len() {
            if used[candidate] {
                continue;
            }
            if value_matches(&expected[index], &actual[candidate]).is_ok() {
                used[candidate] = true;
                if match_from(index + 1, expected, actual, used) {
                    return true;
                }
                used[candidate] = false;
            }
        }
        false
    }
    match_from(0, expected, actual, &mut used)
}

fn normalize_html_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn short(value: &Value) -> String {
    let text = serde_json::to_string(value).unwrap_or_else(|_| "<unprintable>".to_string());
    if text.chars().count() > 120 {
        let prefix: String = text.chars().take(117).collect();
        format!("{prefix}...")
    } else {
        text
    }
}

fn substitute_when(when: &When, variables: &BTreeMap<String, String>) -> Result<When, String> {
    match when {
        When::Http(request) => {
            let mut output = request.clone();
            output.path = substitute_string(&request.path, variables)?;
            output.headers = substitute_map(&request.headers, variables)?;
            output.form = substitute_map(&request.form, variables)?;
            output.json = match &request.json {
                Some(value) => Some(substitute_value(value, variables)?),
                None => None,
            };
            output.body = match &request.body {
                Some(body) => Some(substitute_string(body, variables)?),
                None => None,
            };
            Ok(When::Http(output))
        }
        When::Model(model) => {
            let mut output = model.clone();
            output.id = match &model.id {
                Some(id) => Some(substitute_value(id, variables)?),
                None => None,
            };
            output.attributes = match &model.attributes {
                Some(attributes) => {
                    let mut mapped = Map::new();
                    for (key, value) in attributes {
                        mapped.insert(key.clone(), substitute_value(value, variables)?);
                    }
                    Some(mapped)
                }
                None => None,
            };
            output.r#where = match &model.r#where {
                Some(condition) => Some(substitute_where(condition, variables)?),
                None => None,
            };
            output.binds = match &model.binds {
                Some(binds) => Some(
                    binds
                        .iter()
                        .map(|value| substitute_value(value, variables))
                        .collect::<Result<Vec<_>, _>>()?,
                ),
                None => None,
            };
            Ok(When::Model(output))
        }
    }
}

fn substitute_where(
    condition: &Where,
    variables: &BTreeMap<String, String>,
) -> Result<Where, String> {
    match condition {
        Where::Field { name, value } => Ok(Where::Field {
            name: name.clone(),
            value: substitute_value(value, variables)?,
        }),
        Where::And(items) => Ok(Where::And(
            items
                .iter()
                .map(|item| substitute_where(item, variables))
                .collect::<Result<Vec<_>, _>>()?,
        )),
        Where::Or(items) => Ok(Where::Or(
            items
                .iter()
                .map(|item| substitute_where(item, variables))
                .collect::<Result<Vec<_>, _>>()?,
        )),
        Where::Not(item) => Ok(Where::Not(Box::new(substitute_where(item, variables)?))),
    }
}

fn substitute_map(
    map: &BTreeMap<String, String>,
    variables: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut output = BTreeMap::new();
    for (key, value) in map {
        output.insert(key.clone(), substitute_string(value, variables)?);
    }
    Ok(output)
}

fn substitute_value(value: &Value, variables: &BTreeMap<String, String>) -> Result<Value, String> {
    match value {
        Value::String(text) => Ok(Value::String(substitute_string(text, variables)?)),
        Value::Array(items) => Ok(Value::Array(
            items
                .iter()
                .map(|item| substitute_value(item, variables))
                .collect::<Result<Vec<_>, _>>()?,
        )),
        Value::Object(object) => {
            let mut output = Map::new();
            for (key, item) in object {
                output.insert(key.clone(), substitute_value(item, variables)?);
            }
            Ok(Value::Object(output))
        }
        other => Ok(other.clone()),
    }
}

fn substitute_string(input: &str, variables: &BTreeMap<String, String>) -> Result<String, String> {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        output.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            return Err(format!("unterminated placeholder in {input:?}"));
        };
        let name = &after[..end];
        if !valid_capture_name(name) {
            return Err(format!("invalid placeholder `${{{name}}}`"));
        }
        let Some(value) = variables.get(name) else {
            return Err(format!("placeholder `${{{name}}}` has no captured value"));
        };
        output.push_str(value);
        rest = &after[end + 1..];
    }
    output.push_str(rest);
    Ok(output)
}

fn apply_captures(
    captures: &BTreeMap<String, CaptureSpec>,
    actual: &Value,
    variables: &mut BTreeMap<String, String>,
) -> Result<(), AssertionFailure> {
    for (name, spec) in captures {
        let Some(found) = lookup_result_path(actual, &spec.from) else {
            return Err(AssertionFailure::new(
                Value::String(format!("field `{}`", spec.from)),
                Value::Null,
                format!(
                    "capture `{name}`: field `{}` is missing from the step result",
                    spec.from
                ),
            ));
        };
        let source = match found {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Bool(boolean) => boolean.to_string(),
            other => {
                return Err(AssertionFailure::new(
                    Value::String(format!("string value at `{}`", spec.from)),
                    other.clone(),
                    format!(
                        "capture `{name}`: field `{}` must be a string, number or boolean",
                        spec.from
                    ),
                ));
            }
        };
        let regex = match Regex::new(&spec.match_pattern) {
            Ok(regex) => regex,
            Err(error) => {
                return Err(AssertionFailure::new(
                    Value::String(spec.match_pattern.clone()),
                    Value::String(source),
                    format!("capture `{name}`: invalid regex: {error}"),
                ));
            }
        };
        let matches: Vec<_> = regex.captures_iter(&source).collect();
        if matches.len() != 1 {
            return Err(AssertionFailure::new(
                Value::String(format!("one match of /{}/", spec.match_pattern)),
                Value::String(source.clone()),
                format!(
                    "capture `{name}`: /{}/ matched {} times (must match exactly once)",
                    spec.match_pattern,
                    matches.len()
                ),
            ));
        }
        let Some(captured) = matches[0].get(1).map(|group| group.as_str().to_string()) else {
            return Err(AssertionFailure::new(
                Value::String(format!("capture group 1 of /{}/", spec.match_pattern)),
                Value::String(source.clone()),
                format!("capture `{name}`: capture group 1 did not match"),
            ));
        };
        variables.insert(name.clone(), captured);
    }
    Ok(())
}

/// Resolve a capture path against a step result. A `body.json` prefix uses
/// the same parsed JSON as `then.body.json`, so raw and text-only bodies work.
fn lookup_result_path(actual: &Value, path: &str) -> Option<Value> {
    if let Some(rest) = path.strip_prefix("body.json") {
        if rest.is_empty() {
            return actual_json(actual);
        }
        if let Some(rest) = rest.strip_prefix('.') {
            let json = actual_json(actual)?;
            return lookup_path(&json, rest).cloned();
        }
    }
    if path == "body.text" {
        return actual_text(actual).map(Value::String);
    }
    lookup_path(actual, path).cloned()
}

fn lookup_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = root;
    for segment in path.split('.') {
        if segment.is_empty() {
            return None;
        }
        current = match current {
            Value::Object(map) => map.get(segment)?,
            Value::Array(items) => {
                let index: usize = segment.parse().ok()?;
                items.get(index)?
            }
            _ => return None,
        };
    }
    Some(current)
}

#[cfg(test)]
mod tests {
    use super::state_needs;
    use crate::case::parse_case;
    use crate::StateNeeds;
    use serde_json::json;

    #[test]
    fn state_needs_follow_then_blocks_and_capture_roots() {
        let case = parse_case(json!({
            "schema": 1,
            "id": "test.state_needs",
            "feature": "runner",
            "level": "core",
            "steps": [
                {
                    "when": {"kind": "http", "method": "GET", "path": "/x"},
                    "then": {"status": 200, "mail": []}
                },
                {
                    "when": {"kind": "http", "method": "GET", "path": "/x"},
                    "then": {"status": 200, "jobs": {}, "trace": [], "audit": [], "flags": []}
                },
                {
                    "when": {"kind": "http", "method": "GET", "path": "/x"},
                    "then": {"status": 200},
                    "capture": {
                        "a": {"from": "mail.0.subject", "match": "(.+)"},
                        "b": {"from": "jobs.performed.0.id", "match": "(.+)"},
                        "c": {"from": "trace.0.id", "match": "(.+)"},
                        "d": {"from": "audit.0.id", "match": "(.+)"},
                        "e": {"from": "flags.0.key", "match": "(.+)"}
                    }
                },
                {
                    "when": {"kind": "http", "method": "GET", "path": "/x"},
                    "then": {"status": 200},
                    "capture": {"body": {"from": "body.text", "match": "(.+)"}}
                }
            ]
        }))
        .expect("valid case");
        assert_eq!(state_needs(&case.steps[0]), StateNeeds::MAIL);
        assert_eq!(
            state_needs(&case.steps[1]),
            StateNeeds::JOBS
                .union(StateNeeds::TRACE)
                .union(StateNeeds::AUDIT)
                .union(StateNeeds::FLAGS)
        );
        assert_eq!(state_needs(&case.steps[2]), StateNeeds::ALL);
        assert_eq!(state_needs(&case.steps[3]), StateNeeds::NONE);
    }
}
