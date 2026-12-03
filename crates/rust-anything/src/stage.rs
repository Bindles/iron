//! Stages, verdicts and the shape of a proof report.
//!
//! A proof is not a boolean. Every stage makes exactly one claim — "this
//! parses", "this type-checks", "this breaks no denied lint", "these tests
//! pass" — and reports whether that claim was *proved*, *failed*, or *skipped*
//! with the reason it could not be attempted. A stage that did not run is never
//! reported as `proved`: the difference between "not checked" and "checked and
//! fine" is the whole point of the tool.

/// One proof stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    /// Every `.rs` file parses (`syn::parse_file`).
    Parse,
    /// Every target type-checks (`cargo check --all-targets`).
    Build,
    /// Nothing trips a denied lint (`cargo clippy -- -D warnings`).
    Lint,
    /// The declared behaviour holds (`cargo test`).
    Test,
}

impl Stage {
    /// Every stage, in the order they run.
    pub const ALL: [Stage; 4] = [Stage::Parse, Stage::Build, Stage::Lint, Stage::Test];

    pub fn name(self) -> &'static str {
        match self {
            Stage::Parse => "parse",
            Stage::Build => "build",
            Stage::Lint => "lint",
            Stage::Test => "test",
        }
    }

    /// Parse a stage name, as it appears in `--stages parse,build`.
    ///
    /// The unix aliases (`check`, `clippy`, `tests`) are accepted because
    /// those are the commands people reach for; the canonical name is what
    /// reports and `--json` use.
    pub fn parse(raw: &str) -> Option<Stage> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "parse" | "syntax" => Stage::Parse,
            "build" | "check" | "typecheck" => Stage::Build,
            "lint" | "clippy" => Stage::Lint,
            "test" | "tests" => Stage::Test,
            _ => return None,
        })
    }

    /// The exact claim this stage makes when it is proved.
    pub fn proves(self) -> &'static str {
        match self {
            Stage::Parse => "every source file is syntactically valid Rust",
            Stage::Build => "every target type-checks (`cargo check --all-targets`)",
            Stage::Lint => "nothing trips a denied lint (`cargo clippy -- -D warnings`)",
            Stage::Test => "the behaviour the crate's tests assert holds (`cargo test`)",
        }
    }

    /// What this stage still does **not** prove, even when it is proved.
    pub fn does_not_prove(self) -> &'static str {
        match self {
            Stage::Parse => "that any name resolves or any type checks; syntax is not semantics",
            Stage::Build => "that the program is correct, terminates, or cannot panic",
            Stage::Lint => "that the code is good, only that it breaks no denied lint",
            Stage::Test => {
                "anything the tests do not assert; running tests is not a proof of correctness"
            }
        }
    }
}

/// Parse a `--stages` list such as `parse,build`.
///
/// An empty list means every stage. Duplicates are dropped, and the caller's
/// order is kept, so `--stages test,parse` runs the test harness before the
/// syntax scan rather than silently reordering it.
pub fn parse_stages(spec: &str) -> Result<Vec<Stage>, String> {
    if spec.trim().is_empty() {
        return Ok(Stage::ALL.to_vec());
    }

    let mut stages: Vec<Stage> = Vec::new();
    for raw in spec.split(',') {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let stage = Stage::parse(raw).ok_or_else(|| {
            format!("unknown stage `{raw}`; expected one of: parse, build, lint, test")
        })?;
        if !stages.contains(&stage) {
            stages.push(stage);
        }
    }

    if stages.is_empty() {
        return Err("`--stages` names no stage".to_string());
    }
    Ok(stages)
}

/// The verdict on one claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The stage ran and the claim held.
    Proved,
    /// The stage ran and the claim did not hold.
    Failed,
    /// The stage did not run; the reason is in the report's summary.
    Skipped,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Proved => "proved",
            Verdict::Failed => "failed",
            Verdict::Skipped => "skipped",
        }
    }

    pub fn is_proved(self) -> bool {
        self == Verdict::Proved
    }

    pub fn is_failed(self) -> bool {
        self == Verdict::Failed
    }
}

/// One stage's result.
#[derive(Debug, Clone, PartialEq)]
pub struct StageReport {
    pub stage: Stage,
    pub verdict: Verdict,
    /// One line: what was checked, or why it could not be.
    pub summary: String,
    /// The evidence. For a failure this is the tail of the command's output,
    /// which is where a compiler puts the error it wants read.
    pub detail: String,
    pub seconds: f64,
}

impl StageReport {
    pub fn proved(stage: Stage, summary: impl Into<String>, seconds: f64) -> StageReport {
        StageReport {
            stage,
            verdict: Verdict::Proved,
            summary: summary.into(),
            detail: String::new(),
            seconds,
        }
    }

    pub fn failed(
        stage: Stage,
        summary: impl Into<String>,
        detail: impl Into<String>,
        seconds: f64,
    ) -> StageReport {
        StageReport {
            stage,
            verdict: Verdict::Failed,
            summary: summary.into(),
            detail: detail.into(),
            seconds,
        }
    }

    /// A stage that could not be attempted, and why.
    pub fn skipped(stage: Stage, reason: impl Into<String>) -> StageReport {
        StageReport {
            stage,
            verdict: Verdict::Skipped,
            summary: reason.into(),
            detail: String::new(),
            seconds: 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stage_lists_in_the_given_order() {
        assert_eq!(
            parse_stages("parse,build").unwrap(),
            vec![Stage::Parse, Stage::Build]
        );
        assert_eq!(
            parse_stages("test, parse").unwrap(),
            vec![Stage::Test, Stage::Parse]
        );
        assert_eq!(parse_stages("").unwrap(), Stage::ALL.to_vec());
        assert_eq!(parse_stages(" build ").unwrap(), vec![Stage::Build]);
    }

    #[test]
    fn aliases_name_the_command_they_wrap() {
        assert_eq!(Stage::parse("check"), Some(Stage::Build));
        assert_eq!(Stage::parse("clippy"), Some(Stage::Lint));
        assert_eq!(Stage::parse("tests"), Some(Stage::Test));
        assert_eq!(Stage::parse("deploy"), None);
    }

    #[test]
    fn drops_duplicates() {
        assert_eq!(
            parse_stages("lint,build,lint").unwrap(),
            vec![Stage::Lint, Stage::Build]
        );
    }

    #[test]
    fn rejects_unknown_stages_with_a_helpful_message() {
        let error = parse_stages("parse,deploy").unwrap_err();
        assert!(error.contains("unknown stage `deploy`"));
        assert!(error.contains("parse, build, lint, test"));
        assert!(parse_stages(",").is_err());
    }

    #[test]
    fn verdicts_are_not_interchangeable() {
        let proved = StageReport::proved(Stage::Parse, "ok", 0.5);
        let skipped = StageReport::skipped(Stage::Lint, "clippy is not installed");
        assert!(proved.verdict.is_proved());
        assert!(!skipped.verdict.is_proved());
        assert!(!skipped.verdict.is_failed());
        assert_eq!(skipped.summary, "clippy is not installed");
        assert_eq!(skipped.seconds, 0.0);
    }

    #[test]
    fn every_stage_says_what_it_does_not_prove() {
        for stage in Stage::ALL {
            assert!(!stage.proves().is_empty());
            assert!(!stage.does_not_prove().is_empty());
            assert_ne!(stage.proves(), stage.does_not_prove());
        }
    }
}
