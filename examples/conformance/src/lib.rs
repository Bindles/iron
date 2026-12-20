//! The hand-written conformance fixture for iron.
//!
//! This is the deterministic fixture from `CONFORMANCE.md` section 6 and
//! `conformance/fixture/spec.json` (fixture spec v11). It binds loopback only,
//! refuses to run unless `CONFORMANCE=1`, and implements the eight spec tables,
//! the default seed, model and HTTP routes, files storage, the local disk
//! storage adapter, media, webhooks, jobs, mail, trace, the audit, flags and
//! tenancy adapters and the full auth router.
//!
//! `cargo run -p conformance-fixture -- --port 0` (with `CONFORMANCE=1`)
//! prints one startup line:
//!
//! ```text
//! conformance-fixture listening on http://127.0.0.1:<port> fixture_spec=11
//! ```

mod audit;
mod fixture;
mod flags;
mod jobs;
mod media;
mod spec;
mod storage;
mod tenancy;
mod time;
mod webhooks;

use std::sync::Arc;

use iron::config::Environment;
use iron::{Application, Config};
use serde::Serialize;

use crate::fixture::{build_router, validate_spec, AppState, Fixture};

/// Version of the fixture contract this app implements (`conformance/fixture/spec.json`).
pub const SPEC_VERSION: u32 = 11;
/// Name this host reports in the handshake and in reports.
pub const HOST_NAME: &str = "iron";
/// Host crate version reported in the handshake.
pub const HOST_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Version of the runner/fixture protocol.
pub const PROTOCOL_VERSION: u32 = 1;
/// Fixed random seed reported in the handshake. No case may depend on real randomness.
pub const SEED: u64 = 1;
/// Fixture capabilities implemented for fixture spec v11.
pub const CAPABILITIES: &[&str] = &[
    "http", "model", "clock", "mail", "jobs", "trace", "audit", "flags", "tenancy", "webhooks",
    "media", "storage",
];

/// The handshake returned by `GET /__conformance/ready`.
///
/// Field names match the report vocabulary in `CONFORMANCE.md` section 5:
/// `fixture_spec`, `host`, `host_version`, plus the protocol version,
/// capabilities and fixed seed section 6.5 requires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Handshake {
    pub fixture_spec: u32,
    pub host: &'static str,
    pub host_version: &'static str,
    pub protocol_version: u32,
    pub capabilities: Vec<&'static str>,
    pub seed: u64,
}

impl Handshake {
    /// The current handshake for the iron fixture.
    pub fn new() -> Self {
        Handshake {
            fixture_spec: SPEC_VERSION,
            host: HOST_NAME,
            host_version: HOST_VERSION,
            protocol_version: PROTOCOL_VERSION,
            capabilities: CAPABILITIES.to_vec(),
            seed: SEED,
        }
    }
}

impl Default for Handshake {
    fn default() -> Self {
        Handshake::new()
    }
}

/// True only when `CONFORMANCE=1` is set in the process environment.
pub fn conformance_enabled() -> bool {
    std::env::var("CONFORMANCE").as_deref() == Ok("1")
}

/// The deterministic fixture configuration.
///
/// `Environment::Test` keeps request logging off and prevents any production
/// default (secure cookies, eager views, exception pages) from leaking into a
/// conformance run. The fixture's spec tables live in an in-memory SQLite
/// database; auth mirrors the fixture users into iron's auth database so seed
/// and `given` accounts sign in with the fixture password hashes.
pub fn fixture_config() -> Config {
    Config::new("conformance-fixture")
        .with_environment(Environment::Test)
        .with_bind("127.0.0.1", 0)
}

/// Build the fixture app.
///
/// `enabled` is the conformance mode captured at startup. The test-only
/// routes are guarded by it as defense in depth: when it is false every
/// `/__conformance/*` route answers 404 even though the binary refuses to
/// start without `CONFORMANCE=1`.
pub fn build_app(enabled: bool) -> iron::Result<Application> {
    build_app_with_base_url(enabled, "http://127.0.0.1")
}

/// Build the fixture app with the absolute base URL used in auth mail links.
pub fn build_app_with_base_url(enabled: bool, base_url: &str) -> iron::Result<Application> {
    validate_spec().map_err(iron::Error::internal)?;
    let mut app = Application::with_config(fixture_config())?;
    let audit = app.audit().clone();
    let flags = app.flags().clone();
    let fixture = Arc::new(Fixture::new(base_url, audit, flags).map_err(iron::Error::internal)?);
    let state = Arc::new(AppState { enabled, fixture });
    app.mount_with_fallback(build_router(state));
    Ok(app)
}

/// Build the fixture app from the current `CONFORMANCE` environment.
pub fn build() -> iron::Result<Application> {
    build_app(conformance_enabled())
}

/// The one startup line printed by the binary. The URL token is the base URL
/// with the actual bound port; `fixture_spec=<n>` carries the spec version.
pub fn startup_line(base_url: &str) -> String {
    format!("conformance-fixture listening on {base_url} fixture_spec={SPEC_VERSION}")
}

/// Parsed command-line options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub port: u16,
}

/// Result of parsing the fixture command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parsed {
    Run(Options),
    Help,
}

/// Command usage. The fixture takes no environment credentials.
pub const USAGE: &str = "\
conformance-fixture — the iron conformance fixture app

USAGE:
    CONFORMANCE=1 conformance-fixture [--port <port>]

OPTIONS:
    --port <port>    Port on 127.0.0.1 to listen on. Default: 0 (an ephemeral port).
    -h, --help       Print this help.

The process refuses to start unless CONFORMANCE=1. It always binds 127.0.0.1.
On start it prints one line: the base URL with the actual port and fixture_spec=<n>.
";

/// Parse fixture arguments. `--port` accepts 0 for an ephemeral port.
pub fn parse_args(args: &[String]) -> std::result::Result<Parsed, String> {
    let mut port: u16 = 0;
    let mut index = 0;
    while index < args.len() {
        let argument = args[index].as_str();
        match argument {
            "-h" | "--help" => return Ok(Parsed::Help),
            "--port" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "--port needs a value between 0 and 65535".to_string())?;
                port = parse_port(value)?;
            }
            _ => {
                if let Some(value) = argument.strip_prefix("--port=") {
                    port = parse_port(value)?;
                } else {
                    return Err(format!("unknown argument: {argument}"));
                }
            }
        }
        index += 1;
    }
    Ok(Parsed::Run(Options { port }))
}

fn parse_port(value: &str) -> std::result::Result<u16, String> {
    value
        .parse::<u16>()
        .map_err(|_| format!("invalid port '{value}': expected a number between 0 and 65535"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron::{Request, Status};

    #[test]
    fn handshake_reports_spec_host_version_protocol_capabilities_and_seed() {
        let value = serde_json::to_value(Handshake::new()).unwrap();
        assert_eq!(value["fixture_spec"], 11);
        assert_eq!(value["host"], "iron");
        assert_eq!(value["host_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(value["protocol_version"], 1);
        assert_eq!(
            value["capabilities"],
            serde_json::json!([
                "http", "model", "clock", "mail", "jobs", "trace", "audit", "flags", "tenancy",
                "webhooks", "media", "storage"
            ])
        );
        assert_eq!(value["seed"], 1);
    }

    #[tokio::test]
    async fn ready_returns_the_handshake_when_conformance_mode_is_enabled() {
        let app = build_app(true).unwrap();
        let response = app.call(Request::get("/__conformance/ready")).await;
        assert_eq!(response.status, Status::OK);
        assert!(response
            .headers
            .get("content-type")
            .is_some_and(|value| value.starts_with("application/json")));
        let body: serde_json::Value =
            serde_json::from_str(&response.body_string()).expect("ready body must be JSON");
        assert_eq!(body["fixture_spec"], 11);
        assert_eq!(body["host"], "iron");
        assert_eq!(body["host_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(body["protocol_version"], 1);
        assert_eq!(body["seed"], 1);
        assert_eq!(
            body["capabilities"],
            serde_json::json!([
                "http", "model", "clock", "mail", "jobs", "trace", "audit", "flags", "tenancy",
                "webhooks", "media", "storage"
            ])
        );
    }

    #[tokio::test]
    async fn test_routes_return_404_when_conformance_mode_is_not_active() {
        let app = build_app(false).unwrap();
        for path in [
            "/__conformance/ready",
            "/__conformance/reset",
            "/__conformance/clock",
            "/__conformance/given",
            "/__conformance/model",
            "/__conformance/mail",
            "/__conformance/jobs",
            "/__conformance/trace",
            "/__conformance/audit",
            "/__conformance/audit/clear",
            "/__conformance/flags",
            "/__conformance/flags/clear",
        ] {
            let response = if matches!(
                path,
                "/__conformance/ready"
                    | "/__conformance/mail"
                    | "/__conformance/jobs"
                    | "/__conformance/trace"
                    | "/__conformance/audit"
                    | "/__conformance/flags"
            ) {
                app.call(Request::get(path)).await
            } else {
                app.call(Request::post(path)).await
            };
            assert_eq!(response.status, Status::NOT_FOUND, "{path}");
        }
    }

    #[test]
    fn parse_args_accepts_default_zero_and_explicit_ports() {
        assert_eq!(parse_args(&[]).unwrap(), Parsed::Run(Options { port: 0 }));
        let args = vec!["--port".to_string(), "0".to_string()];
        assert_eq!(parse_args(&args).unwrap(), Parsed::Run(Options { port: 0 }));
        let args = vec!["--port=4123".to_string()];
        assert_eq!(
            parse_args(&args).unwrap(),
            Parsed::Run(Options { port: 4123 })
        );
        let args = vec!["--help".to_string()];
        assert_eq!(parse_args(&args).unwrap(), Parsed::Help);
    }

    #[test]
    fn parse_args_rejects_missing_invalid_and_unknown_arguments() {
        let args = vec!["--port".to_string()];
        assert!(parse_args(&args).unwrap_err().contains("--port"));
        let args = vec!["--port".to_string(), "not-a-port".to_string()];
        assert!(parse_args(&args).unwrap_err().contains("invalid port"));
        let args = vec!["--port".to_string(), "70000".to_string()];
        assert!(parse_args(&args).unwrap_err().contains("invalid port"));
        let args = vec!["--host".to_string(), "0.0.0.0".to_string()];
        assert!(parse_args(&args).unwrap_err().contains("unknown argument"));
        let args = vec!["positional".to_string()];
        assert!(parse_args(&args).unwrap_err().contains("unknown argument"));
    }

    #[test]
    fn startup_line_has_the_base_url_and_spec_version() {
        let line = startup_line("http://127.0.0.1:43210");
        let tokens: Vec<&str> = line.split_whitespace().collect();
        assert!(tokens.contains(&"http://127.0.0.1:43210"));
        assert!(tokens.contains(&"fixture_spec=11"));
    }

    #[test]
    fn conformance_enabled_requires_exactly_one() {
        let value = std::env::var("CONFORMANCE").ok();
        assert_eq!(conformance_enabled(), value.as_deref() == Some("1"));
    }
}
