//! What a proof is, and what it cannot be.
//!
//! The tool's honesty lives here: `explain` is the page to read before
//! trusting a certificate. It is printed by `rust-anything explain` and
//! included in `--json` output.

use crate::stage::Stage;

/// The prose explanation of every claim.
///
/// The paragraphs are `concat!` of whole lines rather than `\` continuations,
/// which strip the indentation the reader sees; nothing here is escaped to
/// fake a two-space indent.
pub fn text() -> String {
    let mut out = String::new();
    out.push_str("rust-anything — what a proof is, and what it is not\n\n");
    out.push_str(concat!(
        "A proof is not a boolean. Each stage makes exactly one claim, and the\n",
        "report says whether that claim was proved, failed, or skipped — with the\n",
        "reason it could not be attempted. \"Not checked\" and \"checked and fine\"\n",
        "are different answers, and this tool never reports one as the other.\n\n",
    ));

    for stage in Stage::ALL {
        out.push_str(stage.name());
        out.push_str("\n  proves          ");
        out.push_str(stage.proves());
        out.push_str("\n  does not prove  ");
        out.push_str(stage.does_not_prove());
        out.push_str("\n\n");
    }

    out.push_str("What no stage proves\n");
    out.push_str(concat!(
        "  That the code is correct. A proof here means the claims this tool\n",
        "  makes about your code are backed by evidence it actually gathered: it\n",
        "  is a certificate for the checks it ran, not a proof of the program.\n\n",
    ));
    out.push_str(concat!(
        "  No stage runs the code under a sanitizer or Miri, proves termination,\n",
        "  proves that a panic cannot happen on inputs the tests do not use, or\n",
        "  proves anything about concurrency or performance. `build` is `cargo\n",
        "  check`, which type-checks without linking; `test` proves only what\n",
        "  the tests assert.\n\n",
    ));
    out.push_str("prove-fn — the stage that reasons about inputs\n");
    out.push_str(concat!(
        "  `prove-fn` is different from the four stages above: it proves one\n",
        "  plain function over an exhaustive integer domain. For every input in\n",
        "  A..=B it calls the function twice, checks that the calls agree\n",
        "  (determinism) and checks every `--invariant` you give. The harness\n",
        "  is ordinary Rust: an invariant is an expression in which `x` and\n",
        "  `result` are in scope. One that is false is a refutation and prints\n",
        "  the first input that broke it; one that does not type-check is an\n",
        "  error — nothing was proved — and never a quiet pass.\n\n",
    ));
    out.push_str(concat!(
        "  It proves nothing outside the domain you declared, nothing about\n",
        "  non-integer inputs, and nothing about a function that reads or\n",
        "  writes shared state — which is why the function must be a plain `fn`\n",
        "  taking one argument.\n",
    ));
    out
}

/// The same explanation, for `--json`.
pub fn json() -> serde_json::Value {
    let stages: Vec<serde_json::Value> = Stage::ALL
        .iter()
        .map(|stage| {
            serde_json::json!({
                "stage": stage.name(),
                "proves": stage.proves(),
                "does_not_prove": stage.does_not_prove(),
            })
        })
        .collect();

    serde_json::json!({
        "command": "explain",
        "stages": stages,
        "no_stage_proves": [
            "that the code is correct",
            "that a panic cannot happen on inputs the tests do not use",
            "that the program terminates",
            "anything about concurrency or performance",
        ],
        "prove_fn": {
            "proves": "one plain function over every input in an inclusive integer domain: no panic, deterministic, and every declared invariant holds",
            "does_not_prove": "anything outside the declared domain, anything about non-integer inputs, or anything about a function that reads or writes shared state",
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_explanation_is_honest_about_every_stage() {
        let text = text();
        for stage in Stage::ALL {
            assert!(text.contains(stage.name()));
            assert!(text.contains(stage.proves()));
            assert!(text.contains(stage.does_not_prove()));
        }
        assert!(text.contains("That the code is correct"));
        assert!(text.contains("determinism"));
    }

    #[test]
    fn the_json_lists_every_stage() {
        let json = json();
        let stages = json["stages"].as_array().unwrap();
        assert_eq!(stages.len(), Stage::ALL.len());
        assert_eq!(stages[0]["stage"], "parse");
        assert!(!stages[0]["does_not_prove"].as_str().unwrap().is_empty());
        assert_eq!(json["command"], "explain");
    }
}
