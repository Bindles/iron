//! Stable machine-readable CLI error envelope for `--json`.
//!
//! When `--json` is set, every failure prints one JSON object to stdout:
//!
//! ```json
//! {
//!   "schemaVersion": 1,
//!   "ok": false,
//!   "exitCode": 1,
//!   "error": {
//!     "code": "failed",
//!     "summary": "could not read src/routes.rs ...",
//!     "where": "iron routes",
//!     "nextActions": ["Fix the cause named in the summary and run the command again."]
//!   }
//! }
//! ```
//!
//! Human output is unchanged: without `--json` the same failures print
//! `error: <message>` to stderr. The shape is schema version 1; new keys are
//! additive and existing keys keep their meaning.

use serde_json::{json, Value};
use std::io::Write;

/// The error-envelope schema version.
pub const SCHEMA_VERSION: u32 = 1;

/// One CLI failure, with the fields the envelope needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Process exit code: 1 for a runtime failure, 2 for a usage error or a
    /// malformed response.
    pub exit_code: u8,
    /// Stable machine code for the kind of failure.
    pub code: &'static str,
    /// The human error message. Without `--json` it is printed as
    /// `error: <summary>`.
    pub summary: String,
    /// Where the failure happened: `arguments`, `command` or `iron <command>`.
    pub where_: String,
    /// What the caller can do next, in order.
    pub next_actions: Vec<String>,
}

impl Failure {
    /// A command-line usage error: exit code 2.
    pub fn usage(summary: impl Into<String>) -> Self {
        Self {
            exit_code: 2,
            code: "usage",
            summary: summary.into(),
            where_: "arguments".to_string(),
            next_actions: vec!["Run `iron --help` for usage.".to_string()],
        }
    }

    /// An unknown command: exit code 2.
    pub fn unknown_command(summary: impl Into<String>) -> Self {
        Self {
            exit_code: 2,
            code: "unknown_command",
            summary: summary.into(),
            where_: "command".to_string(),
            next_actions: vec!["Run `iron --help` to list the commands.".to_string()],
        }
    }

    /// A command that parsed but failed while running: exit code 1.
    pub fn failed(summary: impl Into<String>, where_: impl Into<String>) -> Self {
        Self {
            exit_code: 1,
            code: "failed",
            summary: summary.into(),
            where_: where_.into(),
            next_actions: vec![
                "Fix the cause named in the summary and run the command again.".to_string(),
            ],
        }
    }

    /// A delegated application command that exited non-zero: keeps the child
    /// exit code.
    pub fn command_failed(
        exit_code: u8,
        summary: impl Into<String>,
        where_: impl Into<String>,
    ) -> Self {
        Self {
            exit_code,
            code: "command_failed",
            summary: summary.into(),
            where_: where_.into(),
            next_actions: vec![
                "Read the diagnostic output on stderr, fix the cause, then run the command again."
                    .to_string(),
            ],
        }
    }

    /// A trace failure with its own exit code, code and next actions.
    pub fn trace(
        exit_code: u8,
        code: &'static str,
        summary: impl Into<String>,
        next_actions: Vec<String>,
    ) -> Self {
        Self {
            exit_code,
            code,
            summary: summary.into(),
            where_: "iron trace".to_string(),
            next_actions,
        }
    }

    /// The JSON document for this failure.
    pub fn document(&self) -> Value {
        json!({
            "schemaVersion": SCHEMA_VERSION,
            "ok": false,
            "exitCode": self.exit_code,
            "error": {
                "code": self.code,
                "summary": self.summary,
                "where": self.where_,
                "nextActions": self.next_actions,
            },
        })
    }

    /// One compact JSON line, as printed to stdout with `--json`.
    pub fn envelope(&self) -> String {
        self.document().to_string()
    }

    /// Print this failure and return the exit code: one JSON line to stdout
    /// with `--json`, or `error: <summary>` to stderr without it.
    pub fn report(&self, json: bool) -> u8 {
        if json {
            println!("{}", self.envelope());
            let _ = std::io::stdout().flush();
        } else {
            eprintln!("error: {}", self.summary);
        }
        self.exit_code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_has_the_schema_one_keys_and_no_others() {
        let failure = Failure::failed("could not read src/routes.rs", "iron routes");
        let document = failure.document();
        let object = document.as_object().unwrap();
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["error", "exitCode", "ok", "schemaVersion"]);
        assert_eq!(document["schemaVersion"], SCHEMA_VERSION);
        assert_eq!(document["ok"], false);
        assert_eq!(document["exitCode"], 1);
        let error = document["error"].as_object().unwrap();
        let mut error_keys: Vec<&str> = error.keys().map(String::as_str).collect();
        error_keys.sort_unstable();
        assert_eq!(error_keys, ["code", "nextActions", "summary", "where"]);
        assert_eq!(document["error"]["code"], "failed");
        assert_eq!(document["error"]["summary"], "could not read src/routes.rs");
        assert_eq!(document["error"]["where"], "iron routes");
        assert_eq!(
            document["error"]["nextActions"][0],
            "Fix the cause named in the summary and run the command again."
        );
    }

    #[test]
    fn envelope_serializes_to_one_line() {
        let text = Failure::usage("unknown flag `--nope`").envelope();
        assert!(!text.contains('\n'), "{text}");
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed["exitCode"], 2);
        assert_eq!(parsed["error"]["code"], "usage");
        assert_eq!(parsed["error"]["where"], "arguments");
    }

    #[test]
    fn constructors_set_codes_and_exit_codes() {
        let unknown = Failure::unknown_command("unknown command `deploy`");
        assert_eq!(unknown.exit_code, 2);
        assert_eq!(unknown.code, "unknown_command");

        let failed = Failure::failed("boom", "iron doctor");
        assert_eq!(failed.exit_code, 1);
        assert_eq!(failed.code, "failed");

        let trace = Failure::trace(
            1,
            "not_found",
            "no trace found",
            vec!["run a request".to_string()],
        );
        assert_eq!(trace.where_, "iron trace");
        assert_eq!(trace.document()["error"]["nextActions"][0], "run a request");

        let child = Failure::command_failed(
            3,
            "the application command exited with code 3",
            "iron db:status",
        );
        assert_eq!(child.exit_code, 3);
        assert_eq!(child.code, "command_failed");
        assert_eq!(child.document()["exitCode"], 3);
        assert_eq!(child.document()["error"]["where"], "iron db:status");
    }
}
