//! Command-line parsing for the `rust-anything` binary.
//!
//! Hand-written, like `ironrails-cli`: no dependency, and error messages that
//! name the argument that is wrong rather than a wall of usage text.

use std::path::PathBuf;
use std::time::Duration;

use crate::prove;
use crate::prove_fn;
use crate::stage::{parse_stages, Stage};

/// The longest a single stage may be given.
const MAX_TIMEOUT_SECS: u64 = 86_400;

/// A parsed command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    Prove(ProveRequest),
    ProveFn(ProveFnRequest),
    Explain,
}

/// `rust-anything prove [PATH]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProveRequest {
    pub target: PathBuf,
    pub stages: Vec<Stage>,
    pub json: bool,
    pub timeout: Duration,
    pub fail_fast: bool,
}

impl ProveRequest {
    pub fn options(&self) -> prove::Options {
        prove::Options {
            target: self.target.clone(),
            stages: self.stages.clone(),
            timeout: self.timeout,
            fail_fast: self.fail_fast,
        }
    }
}

/// `rust-anything prove-fn`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProveFnRequest {
    pub file: PathBuf,
    pub function: String,
    pub domain: (i64, i64),
    pub invariants: Vec<String>,
    pub keep: bool,
    pub json: bool,
    pub timeout: Duration,
}

impl ProveFnRequest {
    pub fn options(&self) -> prove_fn::Options {
        prove_fn::Options {
            file: self.file.clone(),
            function: self.function.clone(),
            domain: self.domain,
            invariants: self.invariants.clone(),
            keep: self.keep,
            timeout: self.timeout,
        }
    }
}

pub const HELP: &str = "\
rust-anything — proofs for Rust code

USAGE:
    rust-anything <command> [arguments]

COMMANDS:
    prove [PATH]                        Prove a crate: syntax, types, lints, tests
        --stages LIST                   Which stages: parse,build,lint,test (default: all)
        --timeout SECS                  Per-stage timeout (default: 900)
        --json                          Machine-readable certificate
        --no-fail-fast                  Keep going after a stage fails

    prove-fn --file FILE --fn NAME      Exhaustively prove one plain function
        --domain A..=B                  Inclusive integer domain, e.g. -10..=10
        --invariant EXPR                A claim for every input; `x` and `result` are
                                        in scope, e.g. \"result >= x\". Repeatable.
        --timeout SECS                  Build and run timeout (default: 120)
        --keep                          Keep the generated harness crate
        --json                          Machine-readable certificate

    explain                             What each stage proves, and what it does not

OPTIONS:
    -h, --help                          Show this help
    -V, --version                       Show the version

EXIT CODES:
    0                                   Proved: no stage failed and at least one ran
    1                                   Not proved: a stage failed, or nothing ran
    2                                   The arguments or the target are unusable

NOTES:
    A stage that could not run is reported as `skipped` with its reason, never
    as `proved`. A certificate carries a SHA-256 digest of the exact sources
    it is about, so it cannot be mistaken for a claim about other code.

EXAMPLES:
    rust-anything prove
    rust-anything prove crates/ironrails --stages parse,build
    rust-anything prove-fn src/math.rs --fn abs --domain -10..=10 --invariant \"result >= x\"
    rust-anything explain
";

/// Parse the arguments after the program name.
pub fn parse(args: &[String]) -> Result<Command, String> {
    if args.is_empty() {
        return Ok(Command::Help);
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(Command::Help);
    }
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        return Ok(Command::Version);
    }

    match args[0].as_str() {
        "prove" => parse_prove(&args[1..]),
        "prove-fn" => parse_prove_fn(&args[1..]),
        "explain" => match args.len() {
            1 => Ok(Command::Explain),
            _ => Err(format!("`explain` takes no arguments, got `{}`", args[1])),
        },
        other => Err(format!(
            "unknown command `{other}`\n\nRun `rust-anything --help` for usage."
        )),
    }
}

fn parse_prove(args: &[String]) -> Result<Command, String> {
    let mut target: Option<PathBuf> = None;
    let mut stages = Stage::ALL.to_vec();
    let mut json = false;
    let mut fail_fast = true;
    let mut timeout = prove::DEFAULT_TIMEOUT;
    let mut index = 0;

    while index < args.len() {
        let arg = &args[index];
        if arg == "--json" {
            json = true;
        } else if arg == "--no-fail-fast" {
            fail_fast = false;
        } else if arg == "--stages" {
            index += 1;
            stages = parse_stages(value(args, index, "--stages")?)?;
        } else if let Some(raw) = arg.strip_prefix("--stages=") {
            stages = parse_stages(raw)?;
        } else if arg == "--timeout" {
            index += 1;
            timeout = parse_timeout(value(args, index, "--timeout")?)?;
        } else if let Some(raw) = arg.strip_prefix("--timeout=") {
            timeout = parse_timeout(raw)?;
        } else if arg.starts_with('-') {
            return Err(format!("unknown flag `{arg}`"));
        } else if target.is_none() {
            target = Some(PathBuf::from(arg));
        } else {
            return Err(format!(
                "unexpected argument `{arg}`; `prove` takes at most one PATH"
            ));
        }
        index += 1;
    }

    Ok(Command::Prove(ProveRequest {
        target: target.unwrap_or_else(|| PathBuf::from(".")),
        stages,
        json,
        timeout,
        fail_fast,
    }))
}

fn parse_prove_fn(args: &[String]) -> Result<Command, String> {
    let mut file: Option<PathBuf> = None;
    let mut function: Option<String> = None;
    let mut domain: Option<(i64, i64)> = None;
    let mut invariants: Vec<String> = Vec::new();
    let mut keep = false;
    let mut json = false;
    let mut timeout = prove_fn::DEFAULT_TIMEOUT;
    let mut index = 0;

    while index < args.len() {
        let arg = &args[index];
        if arg == "--keep" {
            keep = true;
        } else if arg == "--json" {
            json = true;
        } else if arg == "--file" {
            index += 1;
            file = Some(PathBuf::from(value(args, index, "--file")?));
        } else if let Some(raw) = arg.strip_prefix("--file=") {
            file = Some(PathBuf::from(raw));
        } else if arg == "--fn" {
            index += 1;
            function = Some(parse_function(value(args, index, "--fn")?)?);
        } else if let Some(raw) = arg.strip_prefix("--fn=") {
            function = Some(parse_function(raw)?);
        } else if arg == "--domain" {
            index += 1;
            domain = Some(parse_domain(value(args, index, "--domain")?)?);
        } else if let Some(raw) = arg.strip_prefix("--domain=") {
            domain = Some(parse_domain(raw)?);
        } else if arg == "--invariant" {
            index += 1;
            invariants.push(parse_invariant(value(args, index, "--invariant")?)?);
        } else if let Some(raw) = arg.strip_prefix("--invariant=") {
            invariants.push(parse_invariant(raw)?);
        } else if arg == "--timeout" {
            index += 1;
            timeout = parse_timeout(value(args, index, "--timeout")?)?;
        } else if let Some(raw) = arg.strip_prefix("--timeout=") {
            timeout = parse_timeout(raw)?;
        } else if arg.starts_with('-') {
            return Err(format!("unknown flag `{arg}`"));
        } else if file.is_none() {
            file = Some(PathBuf::from(arg));
        } else {
            return Err(format!(
                "unexpected argument `{arg}`; `prove-fn` takes one FILE"
            ));
        }
        index += 1;
    }

    let file = file.ok_or_else(|| {
        "`prove-fn` needs a file: `--file src/math.rs --fn abs --domain -10..=10`".to_string()
    })?;
    if !file.is_file() {
        return Err(format!("`{}` is not a file", file.display()));
    }
    let function = function.ok_or_else(|| "`prove-fn` needs `--fn NAME`".to_string())?;
    let domain = domain
        .ok_or_else(|| "`prove-fn` needs `--domain A..=B`, e.g. --domain -10..=10".to_string())?;

    Ok(Command::ProveFn(ProveFnRequest {
        file,
        function,
        domain,
        invariants,
        keep,
        json,
        timeout,
    }))
}

fn value<'a>(args: &'a [String], index: usize, flag: &str) -> Result<&'a str, String> {
    args.get(index)
        .map(|value| value.as_str())
        .ok_or_else(|| format!("`{flag}` needs a value"))
}

fn parse_timeout(raw: &str) -> Result<Duration, String> {
    let seconds = raw
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("`{raw}` is not a number of seconds"))?;
    if seconds == 0 {
        return Err("`--timeout` must be at least 1 second".to_string());
    }
    if seconds > MAX_TIMEOUT_SECS {
        return Err(format!(
            "`--timeout` must be at most {MAX_TIMEOUT_SECS} seconds"
        ));
    }
    Ok(Duration::from_secs(seconds))
}

/// Parse `A..=B`, refusing an empty domain: an empty domain would otherwise
/// "prove" every invariant by never checking one.
pub fn parse_domain(raw: &str) -> Result<(i64, i64), String> {
    let (start, end) = raw
        .split_once("..=")
        .ok_or_else(|| format!("`{raw}` is not a domain; write A..=B, e.g. -10..=10"))?;
    let start = parse_integer(start, raw)?;
    let end = parse_integer(end, raw)?;
    if start > end {
        return Err(format!("the domain `{raw}` is empty; A must not exceed B"));
    }
    Ok((start, end))
}

fn parse_integer(raw: &str, domain: &str) -> Result<i64, String> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| format!("`{domain}` has no integer on one side of `..=`"))
}

fn parse_function(raw: &str) -> Result<String, String> {
    if !crate::cli::is_identifier(raw.trim()) {
        return Err(format!(
            "`{raw}` is not a function name; use letters, digits and underscores"
        ));
    }
    Ok(raw.trim().to_string())
}

fn parse_invariant(raw: &str) -> Result<String, String> {
    if raw.trim().is_empty() {
        return Err("`--invariant` needs an expression, e.g. \"result >= x\"".to_string());
    }
    Ok(raw.trim().to_string())
}

/// A Rust identifier in snake_case.
pub fn is_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(raw: &[&str]) -> Vec<String> {
        raw.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn no_arguments_and_help_show_the_help() {
        assert_eq!(parse(&[]).unwrap(), Command::Help);
        assert_eq!(parse(&args(&["--help"])).unwrap(), Command::Help);
        assert_eq!(parse(&args(&["prove", "-h"])).unwrap(), Command::Help);
        assert_eq!(parse(&args(&["-V"])).unwrap(), Command::Version);
    }

    #[test]
    fn prove_defaults_to_the_current_directory() {
        let Command::Prove(request) = parse(&args(&["prove"])).unwrap() else {
            panic!("expected prove");
        };
        assert_eq!(request.target, PathBuf::from("."));
        assert_eq!(request.stages, Stage::ALL.to_vec());
        assert_eq!(request.timeout, prove::DEFAULT_TIMEOUT);
        assert!(request.fail_fast);
        assert!(!request.json);
    }

    #[test]
    fn prove_takes_flags_in_both_forms() {
        let Command::Prove(request) = parse(&args(&[
            "prove",
            "crates/demo",
            "--stages=parse,build",
            "--timeout",
            "30",
            "--json",
            "--no-fail-fast",
        ]))
        .unwrap() else {
            panic!("expected prove");
        };
        assert_eq!(request.target, PathBuf::from("crates/demo"));
        assert_eq!(request.stages, vec![Stage::Parse, Stage::Build]);
        assert_eq!(request.timeout, Duration::from_secs(30));
        assert!(request.json);
        assert!(!request.fail_fast);
    }

    #[test]
    fn prove_rejects_nonsense() {
        assert!(parse(&args(&["prove", "a", "b"])).is_err());
        assert!(parse(&args(&["prove", "--stages=deploy"])).is_err());
        assert!(parse(&args(&["prove", "--stages"])).is_err());
        assert!(parse(&args(&["prove", "--timeout=0"])).is_err());
        assert!(parse(&args(&["prove", "--timeout=999999"])).is_err());
        assert!(parse(&args(&["prove", "--timeout=soon"])).is_err());
        assert!(parse(&args(&["prove", "--wat"])).is_err());
    }

    #[test]
    fn domains_must_be_inclusive_and_not_empty() {
        assert_eq!(parse_domain("-10..=10").unwrap(), (-10, 10));
        assert_eq!(parse_domain("0..=0").unwrap(), (0, 0));
        assert!(parse_domain("0..10").unwrap_err().contains("A..=B"));
        assert!(parse_domain("2..=1").unwrap_err().contains("empty"));
        assert!(parse_domain("a..=1").unwrap_err().contains("integer"));
    }

    #[test]
    fn prove_fn_parses_every_flag() {
        let file =
            std::env::temp_dir().join(format!("rust-anything-cli-{}.rs", std::process::id()));
        std::fs::write(&file, "fn abs(x: i64) -> i64 { x }\n").unwrap();
        let path = file.display().to_string();

        let Command::ProveFn(request) = parse(&args(&[
            "prove-fn",
            "--file",
            &path,
            "--fn",
            "abs",
            "--domain",
            "-2..=2",
            "--invariant",
            "result >= x",
            "--invariant=result >= 0",
            "--keep",
            "--json",
            "--timeout",
            "5",
        ]))
        .unwrap() else {
            panic!("expected prove-fn");
        };
        assert_eq!(request.file, file);
        assert_eq!(request.function, "abs");
        assert_eq!(request.domain, (-2, 2));
        assert_eq!(request.invariants, vec!["result >= x", "result >= 0"]);
        assert!(request.keep);
        assert!(request.json);
        assert_eq!(request.timeout, Duration::from_secs(5));

        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn prove_fn_accepts_the_file_positionally() {
        let file =
            std::env::temp_dir().join(format!("rust-anything-cli-pos-{}.rs", std::process::id()));
        std::fs::write(&file, "fn one(x: i64) -> i64 { x }\n").unwrap();
        let path = file.display().to_string();
        let parsed = parse(&args(&[
            "prove-fn", &path, "--fn", "one", "--domain", "0..=1",
        ]));
        assert!(parsed.is_ok());
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn prove_fn_reports_what_is_missing() {
        let file = std::env::temp_dir().join(format!(
            "rust-anything-cli-missing-{}.rs",
            std::process::id()
        ));
        std::fs::write(&file, "fn one(x: i64) -> i64 { x }\n").unwrap();
        let path = file.display().to_string();

        let error = parse(&args(&["prove-fn", "--file", &path, "--domain", "0..=1"])).unwrap_err();
        assert!(error.contains("--fn NAME"));

        let error = parse(&args(&["prove-fn", "--file", &path, "--fn", "one"])).unwrap_err();
        assert!(error.contains("--domain"));

        let error = parse(&args(&["prove-fn"])).unwrap_err();
        assert!(error.contains("needs a file"));

        let error = parse(&args(&[
            "prove-fn",
            "--file",
            "no-such-file.rs",
            "--fn",
            "one",
            "--domain",
            "0..=1",
        ]))
        .unwrap_err();
        assert!(error.contains("is not a file"));

        let error = parse(&args(&[
            "prove-fn", "--file", &path, "--fn", "1one", "--domain", "0..=1",
        ]))
        .unwrap_err();
        assert!(error.contains("not a function name"));

        let error = parse(&args(&[
            "prove-fn",
            "--file",
            &path,
            "--fn",
            "one",
            "--domain",
            "0..=1",
            "--invariant",
            "  ",
        ]))
        .unwrap_err();
        assert!(error.contains("needs an expression"));

        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn explain_and_unknown_commands() {
        assert_eq!(parse(&args(&["explain"])).unwrap(), Command::Explain);
        assert!(parse(&args(&["explain", "more"])).is_err());
        assert!(parse(&args(&["deploy"]))
            .unwrap_err()
            .contains("unknown command"));
    }

    #[test]
    fn identifiers_are_strict() {
        assert!(is_identifier("abs"));
        assert!(is_identifier("_inner"));
        assert!(!is_identifier(""));
        assert!(!is_identifier("1abs"));
        assert!(!is_identifier("a-b"));
    }
}
