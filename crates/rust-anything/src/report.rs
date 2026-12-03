//! Rendering proofs: for a human, and for `--json`.
//!
//! Both renderings come from the same values, so a certificate and the screen
//! cannot disagree about a verdict.

use crate::prove;
use crate::prove_fn;
use crate::stage::Verdict;

/// A crate proof, for a terminal.
pub fn human_prove(proof: &prove::Proof) -> String {
    let mut out = String::new();
    out.push_str(&format!("target     {}\n", proof.target.display()));
    out.push_str(&format!("manifest   {}\n", proof.manifest.display()));
    out.push_str(&format!(
        "digest     {} ({} files)\n",
        proof.digest, proof.sources
    ));
    out.push_str(&format!("toolchain  {}\n\n", proof.toolchain));

    out.push_str(&format!(
        "{:<7} {:<8} {:<9} {}\n",
        "stage", "verdict", "time", "claim"
    ));
    for report in &proof.reports {
        out.push_str(&format!(
            "{:<7} {:<8} {:<9} {}\n",
            report.stage.name(),
            report.verdict.as_str(),
            format!("{:.3}s", report.seconds),
            report.summary
        ));
    }

    let details: Vec<&crate::stage::StageReport> = proof
        .reports
        .iter()
        .filter(|report| report.verdict.is_failed() && !report.detail.trim().is_empty())
        .collect();
    if !details.is_empty() {
        out.push_str("\ndetails\n");
        for report in details {
            out.push_str(&format!(
                "\n{}  failed\n{}\n",
                report.stage.name(),
                indent(&report.detail, "  ")
            ));
        }
    }

    out.push('\n');
    if proof.is_success() {
        out.push_str(&format!(
            "proved: {} of {} stages.\n",
            proof.count(Verdict::Proved),
            proof.reports.len()
        ));
    } else {
        out.push_str(&format!(
            "not proved: {} of {} stages ({} failed, {} skipped).\n",
            proof.count(Verdict::Proved),
            proof.reports.len(),
            proof.count(Verdict::Failed),
            proof.count(Verdict::Skipped)
        ));
    }
    out
}

/// A crate proof, as a machine document.
pub fn json_prove(proof: &prove::Proof) -> serde_json::Value {
    let stages: Vec<serde_json::Value> = proof
        .reports
        .iter()
        .map(|report| {
            serde_json::json!({
                "stage": report.stage.name(),
                "verdict": report.verdict.as_str(),
                "summary": report.summary,
                "detail": report.detail,
                "seconds": report.seconds,
            })
        })
        .collect();

    serde_json::json!({
        "tool": "rust-anything",
        "version": crate::version(),
        "command": "prove",
        "target": proof.target.display().to_string(),
        "manifest": proof.manifest.display().to_string(),
        "digest": proof.digest,
        "sources": proof.sources,
        "toolchain": proof.toolchain,
        "stages": stages,
        "counts": {
            "proved": proof.count(Verdict::Proved),
            "failed": proof.count(Verdict::Failed),
            "skipped": proof.count(Verdict::Skipped),
        },
        "proved": proof.is_success(),
        "exit": proof.exit_code(),
    })
}

/// A function proof, for a terminal.
pub fn human_prove_fn(proof: &prove_fn::Proof) -> String {
    let mut out = String::new();
    out.push_str(&format!("file       {}\n", proof.file.display()));
    out.push_str(&format!("function   {}\n", proof.function));
    out.push_str(&format!(
        "domain     {}..={} ({} inputs)\n",
        proof.domain.0,
        proof.domain.1,
        prove_fn::domain_len(proof.domain)
    ));
    out.push_str(&format!(
        "invariants {}\n",
        describe_invariants(&proof.invariants)
    ));
    out.push_str(&format!("verdict    {}\n", proof.verdict.as_str()));
    if proof.verdict.is_proved() {
        out.push_str(&format!("checked    {} inputs\n", proof.inputs));
    }
    out.push_str(&format!("summary    {}\n", proof.summary));
    if let Some(path) = &proof.kept_at {
        out.push_str(&format!("harness    kept at {}\n", path.display()));
    }
    if !proof.detail.trim().is_empty() {
        out.push_str(&format!("\ndetail\n{}\n", indent(&proof.detail, "  ")));
    }
    out
}

/// A function proof, as a machine document.
pub fn json_prove_fn(proof: &prove_fn::Proof) -> serde_json::Value {
    serde_json::json!({
        "tool": "rust-anything",
        "version": crate::version(),
        "command": "prove-fn",
        "file": proof.file.display().to_string(),
        "function": proof.function,
        "domain": {
            "start": proof.domain.0,
            "end": proof.domain.1,
            "inputs": prove_fn::domain_len(proof.domain),
        },
        "invariants": proof.invariants,
        "verdict": proof.verdict.as_str(),
        "inputs": proof.inputs,
        "summary": proof.summary,
        "detail": proof.detail,
        "kept_at": proof.kept_at.as_ref().map(|path| path.display().to_string()),
        "proved": proof.is_success(),
        "exit": proof.exit_code(),
    })
}

fn describe_invariants(invariants: &[String]) -> String {
    if invariants.is_empty() {
        "none (determinism only)".to_string()
    } else {
        invariants.join("; ")
    }
}

/// Prefix every line, so quoted compiler output reads as a block.
fn indent(text: &str, prefix: &str) -> String {
    text.lines()
        .map(|line| format!("{prefix}{line}"))
        .collect::<Vec<String>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::{Stage, StageReport};
    use std::path::PathBuf;

    fn proof() -> prove::Proof {
        prove::Proof {
            target: PathBuf::from("crates/demo"),
            manifest: PathBuf::from("crates/demo/Cargo.toml"),
            digest: "sha256:abc".to_string(),
            toolchain: "rustc 1.100.1".to_string(),
            sources: 3,
            reports: vec![
                StageReport::proved(Stage::Parse, "3 files parse as Rust", 0.001),
                StageReport::failed(Stage::Build, "broken", "error[E0425]\nsecond line", 0.2),
                StageReport::skipped(Stage::Test, "an earlier stage failed"),
            ],
        }
    }

    #[test]
    fn a_terminal_report_shows_every_verdict_and_the_details() {
        let text = human_prove(&proof());
        assert!(text.contains("stage   verdict"));
        assert!(text.contains("parse   proved"));
        assert!(text.contains("build   failed"));
        assert!(text.contains("test    skipped"));
        assert!(text.contains("details"));
        assert!(text.contains("  error[E0425]"));
        assert!(text.contains("not proved: 1 of 3 stages (1 failed, 1 skipped)."));
        assert!(text.contains("sha256:abc (3 files)"));
    }

    #[test]
    fn the_json_matches_the_terminal_report() {
        let json = json_prove(&proof());
        assert_eq!(json["proved"], false);
        assert_eq!(json["exit"], 1);
        assert_eq!(json["counts"]["failed"], 1);
        let stages = json["stages"].as_array().unwrap();
        assert_eq!(stages.len(), 3);
        assert_eq!(stages[1]["verdict"], "failed");
        assert_eq!(stages[1]["stage"], "build");
    }

    #[test]
    fn a_function_proof_reports_inputs_and_the_kept_harness() {
        let proof = prove_fn::Proof {
            file: PathBuf::from("src/math.rs"),
            function: "abs".to_string(),
            domain: (-2, 2),
            inputs: 5,
            invariants: vec!["result >= x".to_string()],
            harness: String::new(),
            verdict: Verdict::Proved,
            summary: "5 inputs, 1 invariants, no panic, deterministic".to_string(),
            detail: String::new(),
            kept_at: Some(PathBuf::from("C:/temp/harness")),
        };
        let text = human_prove_fn(&proof);
        assert!(text.contains("domain     -2..=2 (5 inputs)"));
        assert!(text.contains("invariants result >= x"));
        assert!(text.contains("checked    5 inputs"));
        assert!(text.contains("kept at C:/temp/harness") || text.contains("kept at C:\\temp"));

        let json = json_prove_fn(&proof);
        assert_eq!(json["domain"]["inputs"], 5);
        assert_eq!(json["verdict"], "proved");
        assert_eq!(json["proved"], true);
        assert_eq!(json["exit"], 0);
    }

    #[test]
    fn a_proof_without_invariants_says_so() {
        let proof = prove_fn::Proof {
            file: PathBuf::from("src/math.rs"),
            function: "abs".to_string(),
            domain: (0, 0),
            inputs: 1,
            invariants: Vec::new(),
            harness: String::new(),
            verdict: Verdict::Proved,
            summary: "1 inputs, 0 invariants".to_string(),
            detail: String::new(),
            kept_at: None,
        };
        assert!(human_prove_fn(&proof).contains("none (determinism only)"));
    }
}
