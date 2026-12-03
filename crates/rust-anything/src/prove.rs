//! The staged proof of a crate.
//!
//! The stages run in the order they appear in `--stages`, and by default the
//! proof stops claiming once a claim has failed: a failing `build` makes `lint`
//! and `test` repeat the same error, so they are reported as `skipped` with
//! that reason. `--no-fail-fast` runs them anyway.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::process::{self, Outcome};
use crate::sources::{self, SourceFile};
use crate::stage::{Stage, StageReport, Verdict};

/// How long a stage may take before it is reported as failed.
///
/// A cold workspace build is minutes; anything past this is a hang, not a
/// build, and a proof that waits forever proves nothing.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(900);

/// What to prove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub target: PathBuf,
    /// The stages to run, in order.
    pub stages: Vec<Stage>,
    pub timeout: Duration,
    /// Stop attempting stages once one has failed.
    pub fail_fast: bool,
}

impl Options {
    pub fn new(target: impl Into<PathBuf>) -> Options {
        Options {
            target: target.into(),
            stages: Stage::ALL.to_vec(),
            timeout: DEFAULT_TIMEOUT,
            fail_fast: true,
        }
    }
}

/// The result: the claims, and what they are about.
#[derive(Debug, Clone)]
pub struct Proof {
    /// The crate directory the proof covers.
    pub target: PathBuf,
    /// Its `Cargo.toml`.
    pub manifest: PathBuf,
    pub digest: String,
    pub toolchain: String,
    /// How many `.rs` files the digest covers.
    pub sources: usize,
    pub reports: Vec<StageReport>,
}

impl Proof {
    pub fn count(&self, verdict: Verdict) -> usize {
        self.reports
            .iter()
            .filter(|report| report.verdict == verdict)
            .count()
    }

    /// True when at least one stage actually proved its claim.
    pub fn any_proved(&self) -> bool {
        self.reports.iter().any(|report| report.verdict.is_proved())
    }

    pub fn any_failed(&self) -> bool {
        self.reports.iter().any(|report| report.verdict.is_failed())
    }

    /// A proof holds when no stage failed and something was actually proved.
    /// A run in which every stage was skipped proves nothing, and says so.
    pub fn is_success(&self) -> bool {
        !self.any_failed() && self.any_proved()
    }

    pub fn exit_code(&self) -> u8 {
        if self.is_success() {
            0
        } else {
            1
        }
    }
}

/// Prove the crate described by `options`.
pub fn run(options: &Options) -> Result<Proof, String> {
    let directory = sources::manifest_dir(&options.target)?;
    let files = sources::discover(&directory)?;
    let toolchain = toolchain();
    let digest = sources::digest(&files);
    let cargo = cargo();

    let mut reports: Vec<StageReport> = Vec::new();
    let mut failed = false;
    for stage in &options.stages {
        if failed && options.fail_fast {
            reports.push(StageReport::skipped(
                *stage,
                "an earlier stage failed; `--no-fail-fast` runs it anyway",
            ));
            continue;
        }
        let report = run_stage(
            *stage,
            &directory,
            &files,
            cargo.as_deref(),
            options.timeout,
        );
        failed |= report.verdict.is_failed();
        reports.push(report);
    }

    Ok(Proof {
        manifest: directory.join("Cargo.toml"),
        target: directory,
        digest,
        toolchain,
        sources: files.len(),
        reports,
    })
}

fn run_stage(
    stage: Stage,
    directory: &Path,
    files: &[SourceFile],
    cargo: Option<&str>,
    timeout: Duration,
) -> StageReport {
    match stage {
        Stage::Parse => {
            let started = Instant::now();
            let failures = sources::parse_failures(files);
            let seconds = started.elapsed().as_secs_f64();
            if failures.is_empty() {
                StageReport::proved(
                    Stage::Parse,
                    format!("{} files parse as Rust", files.len()),
                    seconds,
                )
            } else {
                let detail = failures
                    .iter()
                    .take(20)
                    .map(|(path, error)| format!("{path}: {error}"))
                    .collect::<Vec<String>>()
                    .join("\n");
                StageReport::failed(
                    Stage::Parse,
                    format!("{} of {} files do not parse", failures.len(), files.len()),
                    detail,
                    seconds,
                )
            }
        }
        Stage::Build => so_far(
            Stage::Build,
            directory,
            cargo,
            &["check", "--all-targets", "--quiet"],
            timeout,
        ),
        Stage::Lint => lint(directory, cargo, timeout),
        Stage::Test => test(directory, cargo, timeout),
    }
}

/// A stage that is exactly one `cargo` invocation.
fn so_far(
    stage: Stage,
    directory: &Path,
    cargo: Option<&str>,
    arguments: &[&str],
    timeout: Duration,
) -> StageReport {
    let Some(cargo) = cargo else {
        return StageReport::skipped(stage, "`cargo` is not on PATH");
    };
    let started = Instant::now();
    let mut command = command(cargo, directory, arguments);
    let outcome = process::run(&mut command, timeout);
    let seconds = started.elapsed().as_secs_f64();

    if outcome.success() {
        return StageReport::proved(
            stage,
            format!("`cargo {}` finished cleanly", arguments[0]),
            seconds,
        );
    }
    StageReport::failed(
        stage,
        summary_of(&outcome, arguments[0]),
        process::last_lines(outcome.output(), 30),
        seconds,
    )
}

fn lint(directory: &Path, cargo: Option<&str>, timeout: Duration) -> StageReport {
    let Some(cargo) = cargo else {
        return StageReport::skipped(Stage::Lint, "`cargo` is not on PATH");
    };
    let started = Instant::now();
    let mut command = command(
        cargo,
        directory,
        &["clippy", "--all-targets", "--quiet", "--", "-D", "warnings"],
    );
    let outcome = process::run(&mut command, timeout);
    let seconds = started.elapsed().as_secs_f64();

    if outcome.success() {
        return StageReport::proved(Stage::Lint, "no denied lint", seconds);
    }
    if clippy_missing(&outcome) {
        // A missing clippy is not a lint failure, and must never be reported
        // as one: `proved` would be a lie and `failed` would blame the code.
        return StageReport::skipped(Stage::Lint, "clippy is not installed for this toolchain");
    }
    StageReport::failed(
        Stage::Lint,
        "at least one denied lint fired",
        process::last_lines(outcome.output(), 30),
        seconds,
    )
}

fn test(directory: &Path, cargo: Option<&str>, timeout: Duration) -> StageReport {
    let Some(cargo) = cargo else {
        return StageReport::skipped(Stage::Test, "`cargo` is not on PATH");
    };
    let started = Instant::now();
    let mut command = command(cargo, directory, &["test", "--quiet"]);
    let outcome = process::run(&mut command, timeout);
    let seconds = started.elapsed().as_secs_f64();

    let mut output = outcome.stdout.clone();
    output.push('\n');
    output.push_str(&outcome.stderr);

    match test_totals(&output) {
        Some((passed, failed)) if outcome.success() && failed == 0 => {
            StageReport::proved(Stage::Test, format!("{passed} passed, 0 failed"), seconds)
        }
        Some((passed, failed)) => StageReport::failed(
            Stage::Test,
            format!("{passed} passed, {failed} failed"),
            process::last_lines(&output, 40),
            seconds,
        ),
        None if outcome.success() => {
            StageReport::proved(Stage::Test, "the harness finished cleanly", seconds)
        }
        None => StageReport::failed(
            Stage::Test,
            summary_of(&outcome, "test"),
            process::last_lines(&output, 40),
            seconds,
        ),
    }
}

/// A `cargo` invocation for one stage.
///
/// `cargo` takes its subcommand first — `cargo check --manifest-path X` — so
/// the subcommand is split off before the flag is inserted. Getting that order
/// wrong makes every stage fail with `unexpected argument '--manifest-path'`,
/// which is a proof that fails for a reason that has nothing to do with the
/// code; `the_subcommand_comes_before_the_manifest_flag` is the regression
/// test for it.
fn command(cargo: &str, directory: &Path, arguments: &[&str]) -> Command {
    let mut command = Command::new(cargo);
    command.current_dir(directory);
    let (subcommand, rest) = arguments
        .split_first()
        .map(|(subcommand, rest)| (*subcommand, rest))
        .unwrap_or(("check", &[]));
    command.arg(subcommand);
    command
        .arg("--manifest-path")
        .arg(directory.join("Cargo.toml"));
    command.args(rest.iter().copied());
    command
}

fn summary_of(outcome: &Outcome, step: &str) -> String {
    if outcome.timed_out {
        return "timed out".to_string();
    }
    if !outcome.started {
        return format!("could not run `cargo {step}`: {}", outcome.stderr);
    }
    match outcome.code {
        Some(code) => format!("`cargo {step}` exited {code}"),
        None => format!("`cargo {step}` was killed"),
    }
}

/// Whether a failed `cargo clippy` failed because clippy is not installed,
/// rather than because the code has a lint problem.
pub fn clippy_missing(outcome: &Outcome) -> bool {
    let text = outcome.output().to_ascii_lowercase();
    if text.contains("no such command") && text.contains("clippy") {
        return true;
    }
    text.contains("clippy") && text.contains("not installed")
}

/// The pass and fail counts in `cargo test` output, summed over every suite
/// (unit tests, integration tests and doc tests each print their own line).
///
/// `--quiet` still prints `test result:` lines; `None` means the harness
/// never reported a result, which is a failure to run, not a pass.
pub fn test_totals(output: &str) -> Option<(u64, u64)> {
    let mut passed = 0u64;
    let mut failed = 0u64;
    let mut found = false;

    for line in output.lines() {
        let Some(index) = line.find("test result:") else {
            continue;
        };
        found = true;
        let rest = &line[index + "test result:".len()..];
        for segment in rest.split(';') {
            let words: Vec<&str> = segment.split_whitespace().collect();
            for window in words.windows(2) {
                let Ok(count) = window[0].parse::<u64>() else {
                    continue;
                };
                match window[1] {
                    "passed" => passed += count,
                    "failed" => failed += count,
                    _ => {}
                }
            }
        }
    }

    if found {
        Some((passed, failed))
    } else {
        None
    }
}

/// The compiler's version, or `unavailable` when there is no `rustc`.
pub fn toolchain() -> String {
    let mut command = Command::new("rustc");
    command.arg("--version");
    let outcome = process::run(&mut command, Duration::from_secs(30));
    if outcome.success() {
        outcome.stdout.trim().to_string()
    } else {
        "unavailable".to_string()
    }
}

/// The `cargo` to run, preferring the one that started this process.
pub fn cargo() -> Option<String> {
    if let Ok(cargo) = std::env::var("CARGO") {
        if !cargo.trim().is_empty() {
            return Some(cargo);
        }
    }
    let mut command = Command::new("cargo");
    command.arg("--version");
    if process::run(&mut command, Duration::from_secs(60)).success() {
        Some("cargo".to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_subcommand_comes_before_the_manifest_flag() {
        let built = command(
            "cargo",
            Path::new("crates/ironrails"),
            &["check", "--all-targets"],
        );
        let arguments: Vec<String> = built
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        assert_eq!(arguments[0], "check");
        assert_eq!(arguments[1], "--manifest-path");
        assert!(arguments[2].ends_with("Cargo.toml"));
        assert_eq!(arguments[3], "--all-targets");

        // An empty argument list still names a subcommand.
        let bare = command("cargo", Path::new("."), &[]);
        let first = bare
            .get_args()
            .next()
            .map(|argument| argument.to_string_lossy().into_owned());
        assert_eq!(first.as_deref(), Some("check"));
    }

    #[test]
    fn counts_every_suite_in_cargo_test_output() {
        let output = "\
running 173 tests
test result: ok. 173 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s

running 14 tests
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.04s
";
        assert_eq!(test_totals(output), Some((187, 0)));
    }

    #[test]
    fn reports_failing_counts_and_no_harness() {
        let output =
            "test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out";
        assert_eq!(test_totals(output), Some((1, 2)));
        assert_eq!(test_totals("error: could not compile `x`"), None);
        assert_eq!(test_totals(""), None);
    }

    #[test]
    fn a_skipped_stage_never_counts_as_proved() {
        let proof = Proof {
            target: PathBuf::from("."),
            manifest: PathBuf::from("Cargo.toml"),
            digest: "sha256:00".to_string(),
            toolchain: "test".to_string(),
            sources: 0,
            reports: vec![StageReport::skipped(Stage::Lint, "no clippy")],
        };
        assert!(!proof.is_success());
        assert_eq!(proof.exit_code(), 1);
        assert_eq!(proof.count(Verdict::Skipped), 1);
    }

    #[test]
    fn a_failure_fails_the_whole_proof() {
        let proof = Proof {
            target: PathBuf::from("."),
            manifest: PathBuf::from("Cargo.toml"),
            digest: "sha256:00".to_string(),
            toolchain: "test".to_string(),
            sources: 0,
            reports: vec![
                StageReport::proved(Stage::Parse, "ok", 0.1),
                StageReport::failed(Stage::Build, "broken", "error[E0425]", 0.2),
            ],
        };
        assert!(proof.any_failed());
        assert!(proof.any_proved());
        assert!(!proof.is_success());
        assert_eq!(proof.exit_code(), 1);
    }

    #[test]
    fn every_stage_proved_is_a_success() {
        let proof = Proof {
            target: PathBuf::from("."),
            manifest: PathBuf::from("Cargo.toml"),
            digest: "sha256:00".to_string(),
            toolchain: "test".to_string(),
            sources: 3,
            reports: Stage::ALL
                .iter()
                .map(|stage| StageReport::proved(*stage, "ok", 0.1))
                .collect(),
        };
        assert!(proof.is_success());
        assert_eq!(proof.exit_code(), 0);
        assert_eq!(proof.count(Verdict::Proved), 4);
    }

    #[test]
    fn a_missing_clippy_is_detected_and_not_blamed_on_the_code() {
        let outcome = Outcome {
            started: true,
            code: Some(101),
            timed_out: false,
            stdout: String::new(),
            stderr: "error: no such command: `clippy`".to_string(),
        };
        assert!(clippy_missing(&outcome));

        let outcome = Outcome {
            started: true,
            code: Some(1),
            timed_out: false,
            stdout: String::new(),
            stderr: "error: unused variable: `x`\nerror: could not compile `probe`".to_string(),
        };
        assert!(!clippy_missing(&outcome));
    }

    #[test]
    fn a_timed_out_stage_is_a_failure_with_its_reason() {
        let outcome = Outcome {
            started: true,
            code: None,
            timed_out: true,
            stdout: String::new(),
            stderr: String::new(),
        };
        assert_eq!(summary_of(&outcome, "check"), "timed out");

        let outcome = Outcome {
            started: false,
            code: None,
            timed_out: false,
            stdout: String::new(),
            stderr: "could not run `cargo --version`".to_string(),
        };
        assert_eq!(
            summary_of(&outcome, "check"),
            "could not run `cargo check`: could not run `cargo --version`"
        );
    }

    #[test]
    fn default_options_run_every_stage_and_stop_at_the_first_failure() {
        let options = Options::new(".");
        assert_eq!(options.stages, Stage::ALL.to_vec());
        assert!(options.fail_fast);
        assert_eq!(options.timeout, DEFAULT_TIMEOUT);
    }
}
