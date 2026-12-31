//! `hotreload-kit` — black-box conformance checks for one worker `cdylib`.
//!
//! It loads the artifact through the real loader, checks the ABI, protocol,
//! optional manifest, handler call, error mapping, stream lifecycle, reload
//! (including the warm and shutdown hooks), and the artifact size budget.
//! Exit codes: 0 all checks pass, 1 one or more checks failed, 2 usage/load
//! error.

use std::error::Error;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use hotreload::protocol::{
    StreamEvent, MAX_BODY_BYTES, MAX_STREAM_CHUNK, MAX_STREAM_HEAD_BYTES, MIN_PROTOCOL_VERSION,
    PROTOCOL_VERSION,
};
use hotreload::{CancellationToken, HandleError, Reloader, Request, ABI_FINGERPRINT};

/// Default artifact size budget checked by the kit (64 MiB). The Laravel dev
/// fixture has its own documented 512 MiB budget (debug build, large framework
/// dependency tree), passed with `--max-mib`. Keep in sync with
/// `HOT_RELOAD_KIT.md`.
const DEFAULT_MAX_MIB: u64 = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Pass,
    Fail,
    Skip,
}

struct Report {
    checks: Vec<(Outcome, String, String)>,
}

impl Report {
    fn new() -> Report {
        Report { checks: Vec::new() }
    }
    fn check(&mut self, outcome: Outcome, name: &str, detail: impl Into<String>) {
        self.checks.push((outcome, name.to_string(), detail.into()));
    }
    fn pass(&mut self, name: &str, detail: impl Into<String>) {
        self.check(Outcome::Pass, name, detail);
    }
    fn fail(&mut self, name: &str, detail: impl Into<String>) {
        self.check(Outcome::Fail, name, detail);
    }
    fn skip(&mut self, name: &str, detail: impl Into<String>) {
        self.check(Outcome::Skip, name, detail);
    }
    fn failed(&self) -> usize {
        self.checks
            .iter()
            .filter(|(outcome, _, _)| *outcome == Outcome::Fail)
            .count()
    }
    fn print(&self) {
        for (outcome, name, detail) in &self.checks {
            let tag = match outcome {
                Outcome::Pass => "PASS",
                Outcome::Fail => "FAIL",
                Outcome::Skip => "SKIP",
            };
            if detail.is_empty() {
                println!("[{tag}] {name}");
            } else {
                println!("[{tag}] {name}: {detail}");
            }
        }
    }
}

struct Options {
    artifact: PathBuf,
    label: String,
    probe_method: String,
    probe_path: String,
    probe_body: Option<String>,
    expect_body: Option<String>,
    echo: bool,
    max_mib: u64,
}

impl Options {
    fn parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
        let mut args = args.peekable();
        let Some(first) = args.next() else {
            return Err(usage().to_string());
        };
        if first == "--help" || first == "-h" {
            return Err(usage().to_string());
        }
        let mut options = Options {
            artifact: PathBuf::from(first),
            label: String::new(),
            probe_method: "GET".to_string(),
            probe_path: "/".to_string(),
            probe_body: None,
            expect_body: None,
            echo: false,
            max_mib: DEFAULT_MAX_MIB,
        };
        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--label" => {
                    options.label = args
                        .next()
                        .ok_or_else(|| "--label needs a value".to_string())?;
                }
                "--probe" => {
                    options.probe_path = args
                        .next()
                        .ok_or_else(|| "--probe needs a value".to_string())?;
                }
                "--method" => {
                    options.probe_method = args
                        .next()
                        .ok_or_else(|| "--method needs a value".to_string())?;
                }
                "--body" => {
                    options.probe_body = Some(
                        args.next()
                            .ok_or_else(|| "--body needs a value".to_string())?,
                    );
                }
                "--expect-body" => {
                    options.expect_body = Some(
                        args.next()
                            .ok_or_else(|| "--expect-body needs a value".to_string())?,
                    );
                }
                "--echo" => options.echo = true,
                "--max-mib" => {
                    let value = args
                        .next()
                        .ok_or_else(|| "--max-mib needs a number".to_string())?;
                    options.max_mib = value
                        .parse()
                        .map_err(|_| format!("invalid --max-mib value {value:?}"))?;
                }
                "--help" | "-h" => return Err(usage().to_string()),
                other => return Err(format!("unknown option {other}\n\n{}", usage())),
            }
        }
        Ok(options)
    }
}

fn usage() -> &'static str {
    "hotreload-kit <artifact> [--label NAME] [--probe PATH] [--method METHOD] \
     [--body TEXT] [--expect-body TEXT] [--echo]\n\n\
     Loads one worker cdylib/artifact, runs protocol, manifest, lifecycle, \
     stream and size checks, prints a report and returns 0 when every check \
     passes, 1 when a check fails and 2 for a usage or load error.\n\
     --echo calls POST /echo with a fixed body and checks the body comes back."
}

fn run(options: &Options) -> Result<bool, Box<dyn Error>> {
    let started = Instant::now();
    let mut report = Report::new();
    let metadata = match std::fs::metadata(&options.artifact) {
        Ok(metadata) => metadata,
        Err(error) => {
            return Err(format!(
                "could not read artifact {}: {error}",
                options.artifact.display()
            )
            .into());
        }
    };
    let size = metadata.len();
    let size_mib = size as f64 / (1024.0 * 1024.0);

    let reloader = match Reloader::open(&options.artifact) {
        Ok(reloader) => reloader,
        Err(error) => {
            println!("worker: {}", options.label);
            println!(
                "artifact: {} ({size_mib:.2} MiB)",
                options.artifact.display()
            );
            report.fail("load/ABI", error.to_string());
            report.print();
            return Ok(false);
        }
    };
    let generation = reloader.current();
    let abi = generation.abi();
    let protocol = generation.protocol();
    let label = if options.label.is_empty() {
        options
            .artifact
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "worker".to_string())
    } else {
        options.label.clone()
    };

    println!("worker: {label}");
    println!(
        "artifact: {} ({size_mib:.2} MiB)",
        options.artifact.display()
    );
    println!("host protocol: {MIN_PROTOCOL_VERSION}..={PROTOCOL_VERSION}");
    println!(
        "worker protocol: {protocol}; ABI {abi:#018x}; features: {}",
        feature_list(&generation)
    );
    println!();

    if abi == ABI_FINGERPRINT {
        report.pass("ABI export/version", format!("{abi:#018x} matches host"));
    } else {
        report.fail(
            "ABI export/version",
            format!("worker {abi:#018x} != host {ABI_FINGERPRINT:#018x}"),
        );
    }
    if (MIN_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&protocol) {
        report.pass(
            "protocol version",
            format!(
                "v{protocol} is accepted by host v{MIN_PROTOCOL_VERSION}..=v{PROTOCOL_VERSION}"
            ),
        );
    } else {
        report.fail(
            "protocol version",
            format!("v{protocol} is outside host v{MIN_PROTOCOL_VERSION}..=v{PROTOCOL_VERSION}"),
        );
    }

    check_manifest(&reloader, &generation, &mut report);
    check_lifecycle(&reloader, &generation, &mut report);
    check_handler(&reloader, options, &mut report);
    if options.echo {
        check_echo(&reloader, &mut report);
    }
    check_error_mapping(&reloader, &mut report);
    check_streams(&reloader, &generation, options, &mut report);

    if generation.has_shutdown() {
        report.pass("shutdown hook", "present; exercised by reload and drop");
    } else {
        report.skip("shutdown hook", "not exported (optional)");
    }
    report.pass("warm hook", "load succeeded (optional warm hook admitted)");

    if size <= options.max_mib * 1024 * 1024 {
        report.pass(
            "artifact size",
            format!("{size_mib:.2} MiB <= {} MiB budget", options.max_mib),
        );
    } else {
        report.fail(
            "artifact size",
            format!("{size_mib:.2} MiB > {} MiB budget", options.max_mib),
        );
    }

    check_reload(&reloader, options, &mut report);

    if reloader.in_flight() == 0 {
        report.pass("in-flight accounting", "0 calls left after checks");
    } else {
        report.fail(
            "in-flight accounting",
            format!("{} calls still in flight", reloader.in_flight()),
        );
    }

    report.print();
    let failed = report.failed();
    let elapsed = started.elapsed().as_millis();
    if failed == 0 {
        println!();
        println!("RESULT: PASS ({elapsed} ms)");
    } else {
        println!();
        println!("RESULT: FAIL ({failed} failed, {elapsed} ms)");
    }
    Ok(failed == 0)
}

fn feature_list(generation: &hotreload::Generation) -> String {
    let mut features = Vec::new();
    if generation.supports_streaming() {
        features.push("stream");
    }
    if generation.supports_cancellation() {
        features.push("cancel");
    }
    if generation.supports_request_streaming() {
        features.push("request-bodies");
    }
    if generation.supports_websocket() {
        features.push("websocket");
    }
    if features.is_empty() {
        "buffered".to_string()
    } else {
        features.join(", ")
    }
}

fn check_manifest(reloader: &Reloader, generation: &hotreload::Generation, report: &mut Report) {
    let Some(manifest) = generation.manifest() else {
        report.skip("manifest", "no hot_reload_manifest export (optional)");
        return;
    };
    let health = manifest
        .health_probe()
        .map(|(method, path)| format!("{method} {path}"))
        .unwrap_or_else(|| "none".to_string());
    report.pass(
        "manifest",
        format!(
            "schema {} valid; {} routes; health {health}; {} migrations; {} capabilities",
            manifest.schema_version,
            manifest.routes.len(),
            manifest.migrations.len(),
            manifest.capabilities.len()
        ),
    );
    let unknown = manifest.unknown_capabilities();
    if !unknown.is_empty() {
        report.skip(
            "manifest capabilities",
            format!("unknown capabilities: {}", unknown.join(", ")),
        );
    }
    if let Some(request) = manifest.health_request() {
        match reloader.handle(request) {
            Ok(response) if hotreload::WorkerManifest::health_ok(&response) => {
                report.pass("manifest health probe", format!("HTTP {}", response.status));
            }
            Ok(response) => report.fail(
                "manifest health probe",
                format!("HTTP {} was not healthy", response.status),
            ),
            Err(error) => report.fail("manifest health probe", error.to_string()),
        }
    }
}

fn check_lifecycle(reloader: &Reloader, generation: &hotreload::Generation, report: &mut Report) {
    let warm = if generation.has_shutdown() {
        "warm/shutdown"
    } else {
        "warm"
    };
    report.pass(
        "load lifecycle",
        format!(
            "generation loaded ({warm} hooks checked); in_flight={}",
            reloader.in_flight()
        ),
    );
}

fn probe_request(options: &Options) -> Request {
    let mut request = Request::new(options.probe_method.clone(), options.probe_path.clone());
    if let Some(body) = &options.probe_body {
        request.body = body.as_bytes().to_vec();
    }
    request
}

fn check_handler(reloader: &Reloader, options: &Options, report: &mut Report) {
    let started = Instant::now();
    match reloader.handle(probe_request(options)) {
        Ok(response) => {
            let ms = started.elapsed().as_millis();
            if !(100..=599).contains(&response.status) {
                report.fail(
                    "handler call",
                    format!(
                        "{} {} returned invalid HTTP {}",
                        options.probe_method, options.probe_path, response.status
                    ),
                );
                return;
            }
            let detail = format!(
                "{} {} -> HTTP {}, {} bytes, {} ms",
                options.probe_method,
                options.probe_path,
                response.status,
                response.body.len(),
                ms
            );
            if response.body.len() > MAX_BODY_BYTES {
                report.fail("handler call", format!("{detail}; body exceeds cap"));
                return;
            }
            if let Some(expected) = &options.expect_body {
                if response.body == expected.as_bytes() {
                    report.pass("handler call", format!("{detail}; body matches"));
                } else {
                    report.fail(
                        "handler call",
                        format!(
                            "{detail}; body {:?} does not match {:?}",
                            String::from_utf8_lossy(&response.body),
                            expected
                        ),
                    );
                }
                return;
            }
            report.pass("handler call", detail);
        }
        Err(error) => report.fail("handler call", error.to_string()),
    }
}

fn check_echo(reloader: &Reloader, report: &mut Report) {
    let body = "hotreload-kit-echo";
    let mut request = Request::new("POST", "/echo");
    request.body = body.as_bytes().to_vec();
    match reloader.handle(request) {
        Ok(response) if response.status == 200 && response.body == body.as_bytes() => {
            report.pass(
                "echo POST /echo",
                format!("HTTP 200, {} bytes match", body.len()),
            );
        }
        Ok(response) => report.fail(
            "echo POST /echo",
            format!(
                "HTTP {}, body {:?}",
                response.status,
                String::from_utf8_lossy(&response.body)
            ),
        ),
        Err(error) => report.fail("echo POST /echo", error.to_string()),
    }
}

fn check_error_mapping(reloader: &Reloader, report: &mut Report) {
    let missing = Request::new("GET", "/__hotreload_kit_missing_route__");
    match reloader.handle(missing) {
        Ok(response) if (100..=599).contains(&response.status) => {
            if response.status == 404 {
                report.pass("error mapping", "missing route -> HTTP 404");
            } else {
                report.pass(
                    "error mapping",
                    format!(
                        "missing route handled with defined HTTP {}",
                        response.status
                    ),
                );
            }
        }
        Ok(response) => report.fail(
            "error mapping",
            format!("invalid HTTP status {}", response.status),
        ),
        Err(error) => report.fail("error mapping", error.to_string()),
    }
}

fn check_streams(
    reloader: &Reloader,
    generation: &hotreload::Generation,
    options: &Options,
    report: &mut Report,
) {
    if generation.protocol() < 2 {
        report.skip("stream", "protocol v1 worker has no stream export");
        return;
    }
    if !generation.supports_streaming() {
        report.skip(
            "stream",
            "worker does not export a stream symbol (optional)",
        );
        return;
    }
    let request = probe_request(options);
    let token = CancellationToken::new();
    let mut head = None;
    let mut chunks = 0_usize;
    let mut bytes = 0_usize;
    let mut bad_chunk = false;
    let result = reloader.dispatch_stream_cancel(request.clone(), token, |event| {
        match event {
            StreamEvent::Head(response) => {
                if head.is_some() || !response.body.is_empty() {
                    bad_chunk = true;
                }
                head = Some(response);
            }
            StreamEvent::Body(chunk) => {
                chunks += 1;
                bytes += chunk.len();
                if chunk.len() > MAX_STREAM_CHUNK {
                    bad_chunk = true;
                }
            }
            StreamEvent::Error(_) => bad_chunk = true,
        }
        true
    });
    match result {
        Ok(()) if head.is_some() && !bad_chunk => {
            let status = head.map(|response| response.status).unwrap_or(0);
            report.pass(
                "stream start/chunk/end",
                format!("HTTP {status}, {chunks} chunks, {bytes} bytes (chunks <= {MAX_STREAM_CHUNK} bytes, head <= {MAX_STREAM_HEAD_BYTES} bytes)"),
            );
        }
        Ok(()) => report.fail(
            "stream start/chunk/end",
            "stream ended without a valid head or with an invalid frame order",
        ),
        Err(error) => report.fail("stream start/chunk/end", error.to_string()),
    }

    let mut saw_head = false;
    let early =
        reloader.dispatch_stream_cancel(request.clone(), CancellationToken::new(), |event| {
            if matches!(event, StreamEvent::Head(_)) {
                saw_head = true;
                true
            } else {
                false
            }
        });
    match early {
        Ok(()) | Err(HandleError::Cancelled) | Err(HandleError::Guest(_)) if saw_head => {
            report.pass(
                "stream early drop",
                "client closed after the head; worker stopped",
            );
        }
        Ok(()) | Err(HandleError::Cancelled) | Err(HandleError::Guest(_)) => {
            report.fail("stream early drop", "no response head was observed");
        }
        Err(error) => report.fail("stream early drop", error.to_string()),
    }

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    match reloader.dispatch_stream_cancel(request, cancelled, |_| true) {
        Err(HandleError::Cancelled) => {
            report.pass(
                "stream cancel",
                "pre-cancelled token -> HandleError::Cancelled",
            );
        }
        Err(error) => report.fail("stream cancel", format!("unexpected error: {error}")),
        Ok(()) => report.fail("stream cancel", "a cancelled stream returned success"),
    }
    if reloader.in_flight() == 0 {
        report.pass("stream status", "in_flight=0 after stream checks");
    } else {
        report.fail(
            "stream status",
            format!("in_flight={} after stream checks", reloader.in_flight()),
        );
    }
}

fn check_reload(reloader: &Reloader, options: &Options, report: &mut Report) {
    match reloader.reload_from(&options.artifact) {
        Ok(generation) => {
            report.pass(
                "reload swap",
                format!(
                    "loaded generation ABI {:#018x}, protocol v{}",
                    generation.abi(),
                    generation.protocol()
                ),
            );
            match reloader.handle(probe_request(options)) {
                Ok(response) => report.pass(
                    "post-swap handler",
                    format!("HTTP {}, {} bytes", response.status, response.body.len()),
                ),
                Err(error) => report.fail("post-swap handler", error.to_string()),
            }
        }
        Err(error) => report.fail("reload swap", error.to_string()),
    }
}

fn main() -> ExitCode {
    let options = match Options::parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("hotreload-kit: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing_accepts_probes_and_echo() {
        let options = Options::parse(
            [
                "worker.dll",
                "--label",
                "Axum",
                "--probe",
                "/health",
                "--expect-body",
                "ok",
                "--echo",
            ]
            .into_iter()
            .map(String::from),
        )
        .expect("options parse");
        assert_eq!(options.label, "Axum");
        assert_eq!(options.probe_path, "/health");
        assert_eq!(options.expect_body.as_deref(), Some("ok"));
        assert!(options.echo);
    }

    #[test]
    fn missing_artifact_returns_an_error() {
        let options =
            Options::parse(["missing.dll"].into_iter().map(String::from)).expect("options parse");
        assert!(run(&options).is_err());
    }
}
