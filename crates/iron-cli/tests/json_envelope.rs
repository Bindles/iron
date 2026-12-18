//! End-to-end checks for the `--json` CLI error envelope (card A2-02).

use std::path::PathBuf;
use std::process::{Command, Output};

fn iron() -> Command {
    Command::new(env!("CARGO_BIN_EXE_iron"))
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "iron-cli-json-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// stdout must be exactly one non-empty line holding one JSON object.
fn json_stdout(output: &Output) -> serde_json::Value {
    let text = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(
        lines.len(),
        1,
        "stdout must be one JSON line, got: {text:?}"
    );
    serde_json::from_str(lines[0]).expect("stdout is a JSON object")
}

#[test]
fn an_unknown_command_is_one_json_object_with_exit_code_2() {
    let output = iron().args(["bogus", "--json"]).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    let document = json_stdout(&output);
    assert_eq!(document["schemaVersion"], 1);
    assert_eq!(document["ok"], false);
    assert_eq!(document["exitCode"], 2);
    assert_eq!(document["error"]["code"], "unknown_command");
    assert_eq!(document["error"]["where"], "command");
}

#[test]
fn a_delegated_command_exit_code_is_a_json_failure() {
    let dir = temp_dir("delegated");
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"fakeapp\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src/main.rs"),
        "fn main() {\n    let arg = std::env::args().nth(1).unwrap_or_default();\n    if arg == \"status\" {\n        eprintln!(\"migration state is broken\");\n        std::process::exit(3);\n    }\n    println!(\"ok {arg}\");\n}\n",
    )
    .unwrap();

    let output = iron()
        .args(["db:status", "--json"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let document = json_stdout(&output);
    assert_eq!(document["schemaVersion"], 1);
    assert_eq!(document["ok"], false);
    assert_eq!(document["exitCode"], 3);
    assert_eq!(document["error"]["code"], "command_failed");
    assert_eq!(document["error"]["where"], "iron db:status");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("Running `cargo run"),
        "the progress line must be suppressed in JSON mode: {stderr}"
    );
    assert!(
        stderr.contains("migration state is broken"),
        "child output must be forwarded to stderr: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_doctor_report_is_a_json_failure() {
    let dir = temp_dir("doctor");
    let output = iron()
        .args(["doctor", "--json"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let document = json_stdout(&output);
    assert_eq!(document["schemaVersion"], 1);
    assert_eq!(document["ok"], false);
    assert_eq!(document["exitCode"], 1);
    assert_eq!(document["error"]["code"], "failed");
    assert_eq!(document["error"]["where"], "iron doctor");
    assert!(
        document["error"]["summary"]
            .as_str()
            .unwrap()
            .contains("failed check"),
        "{document}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
