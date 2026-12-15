//! The `conformance` command-line entry point. See `CONFORMANCE.md`.
//!
//! Loads and validates cases, connects to the fixture through the iron host
//! adapter (I-21), runs the selected cases and writes the JSON report.

use std::path::PathBuf;
use std::process::ExitCode;

use iron_conformance::{
    load_cases_dir, run_cases, IronHost, LevelFilter, RunOptions, EXIT_PASS, EXIT_SETUP,
};

const USAGE: &str = "\
conformance - the shared conformance runner for iron hosts

Usage:
  conformance run --host <name> --cases <directory> --fixture <url or command> --report <path>
                  [--filter <prefix>] [--level core|all] [--fail-on-skip]
  conformance --help

Options:
  --host <name>          Host adapter name (iron)
  --cases <directory>    Directory of shared case JSON files (recursive)
  --fixture <url or cmd> Fixture endpoint or command
  --report <path>        Where to write the JSON report
  --filter <prefix>      Only cases whose id or feature starts with prefix
  --level core|all       core (default) or core + extended + quarantine
  --fail-on-skip         Exit 3 on a skip of any level, not only core
";

struct RunCommand {
    host: String,
    cases: PathBuf,
    fixture: String,
    report: PathBuf,
    filter: Option<String>,
    level: LevelFilter,
    fail_on_skip: bool,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("conformance: {message}");
            ExitCode::from(EXIT_SETUP)
        }
    }
}

fn run(args: &[String]) -> Result<u8, String> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print!("{USAGE}");
        return Ok(EXIT_PASS);
    }
    if args[0] != "run" {
        return Err(format!(
            "unknown command `{}` (try `conformance --help`)",
            args[0]
        ));
    }
    if args[1..]
        .iter()
        .any(|argument| matches!(argument.as_str(), "-h" | "--help"))
    {
        print!("{USAGE}");
        return Ok(EXIT_PASS);
    }

    let command = parse_run(&args[1..])?;
    if command.host != "iron" {
        return Err(format!(
            "unknown host adapter `{}` (available: iron)",
            command.host
        ));
    }
    let cases = load_cases_dir(&command.cases).map_err(|error| error.to_string())?;
    if cases.is_empty() {
        return Err(format!(
            "no cases found under `{}`",
            command.cases.display()
        ));
    }
    let options = RunOptions {
        filter: command.filter,
        level: command.level,
        fail_on_skip: command.fail_on_skip,
        ..RunOptions::default()
    };

    let mut host =
        IronHost::with_default_timeout(&command.fixture).map_err(|error| error.to_string())?;
    let result = run_cases(&mut host, &cases, &options).map_err(|error| error.to_string())?;
    result.report.write(&command.report).map_err(|error| {
        format!(
            "could not write report `{}`: {error}",
            command.report.display()
        )
    })?;

    let summary = &result.report.summary;
    if result.exit_code == EXIT_PASS {
        println!(
            "conformance: {} passed, {} failed, {} skipped ({} total) -> {}",
            summary.pass,
            summary.fail,
            summary.skip,
            summary.total,
            command.report.display()
        );
    } else {
        eprintln!(
            "conformance: {} passed, {} failed, {} skipped ({} total) -> {}",
            summary.pass,
            summary.fail,
            summary.skip,
            summary.total,
            command.report.display()
        );
        for case in &result.report.cases {
            if case.status.is_failure() {
                if let Some(message) = &case.message {
                    eprintln!("  {} [{}]: {message}", case.id, case.status);
                } else {
                    eprintln!("  {} [{}]", case.id, case.status);
                }
            }
        }
    }
    Ok(result.exit_code)
}

fn parse_run(args: &[String]) -> Result<RunCommand, String> {
    let mut host: Option<String> = None;
    let mut cases: Option<PathBuf> = None;
    let mut fixture: Option<String> = None;
    let mut report: Option<PathBuf> = None;
    let mut filter: Option<String> = None;
    let mut level = LevelFilter::Core;
    let mut fail_on_skip = false;

    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        if flag == "--fail-on-skip" {
            fail_on_skip = true;
            index += 1;
            continue;
        }
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("missing value for `{flag}`"))?;
        match flag {
            "--host" => host = Some(value.clone()),
            "--cases" => cases = Some(PathBuf::from(value)),
            "--fixture" => fixture = Some(value.clone()),
            "--report" => report = Some(PathBuf::from(value)),
            "--filter" => filter = Some(value.clone()),
            "--level" => level = value.parse::<LevelFilter>()?,
            other => {
                return Err(format!(
                    "unknown option `{other}` (try `conformance --help`)"
                ))
            }
        }
        index += 2;
    }

    Ok(RunCommand {
        host: host.ok_or_else(|| "missing required option `--host`".to_string())?,
        cases: cases.ok_or_else(|| "missing required option `--cases`".to_string())?,
        fixture: fixture.ok_or_else(|| "missing required option `--fixture`".to_string())?,
        report: report.ok_or_else(|| "missing required option `--report`".to_string())?,
        filter,
        level,
        fail_on_skip,
    })
}
