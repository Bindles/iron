//! The shared conformance runner and case loader for iron hosts.
//!
//! The case format, runner lifecycle, report shape and exit codes are defined
//! in `CONFORMANCE.md` in the repository root. This crate implements them for
//! every host:
//!
//! * [`case`] parses and validates schema 1 cases, with strict unknown-field
//!   rejection (except `x-` extensions) and a canonical SHA-256 case hash.
//! * [`matcher`] implements the three shared matchers (`$any`, `$not_null`,
//!   `$contains:text`) plus exact and JSON-subset matching.
//! * [`host`] is the small trait a host adapter (I-21) implements. The fixture
//!   protocol, HTTP and process handling stay in the adapter, not here.
//! * [`runner`] resets the fixture for each case, runs the steps, records a
//!   report and computes the exit code.
//!
//! # Host result contract
//!
//! [`Host::execute`] returns a JSON value with the observable result of the
//! step. The runner reads these keys, matching the `then` assertion names:
//!
//! * `status`: integer HTTP status.
//! * `headers`: object of header name to string value.
//! * `body`: either a string, or an object with `text` (raw string) and/or
//!   `json` (parsed JSON). A raw string or `text` is parsed as JSON for
//!   `body.json` assertions and for captures whose path starts with `body.json`.
//! * `rows`: array, `row`: object or null, `count`: integer, `errors`: object.
//! * `mail`, `jobs`, `trace`, `audit`, `flags`, `cookies`: any JSON value.
//! * Any extra keys are allowed and are addressable by capture `from` paths
//!   such as `mail.0.body`.
//!
//! # Skip policy
//!
//! CONFORMANCE.md has no `skip` or `only` field in a case file. A host reports
//! a skip with [`Host::skip_reason`]. A skipped core case makes the run exit
//! with code 3. `--fail-on-skip` makes a skip of any level exit with code 3.
//!
//! # Report extension
//!
//! Reports add one top-level field, `cases_hash`: the SHA-256 of the canonical
//! JSON of all loaded cases, sorted by case id. Canonical JSON is compact JSON
//! with object keys in sorted order (serde_json's default map). Whitespace and
//! key order in source files therefore do not change the hash; content does.

pub mod case;
pub mod host;
pub mod iron_host;
pub mod matcher;
pub mod route_check;
pub mod runner;
pub mod time;

pub use case::{
    canonical_json, hash_case, hash_cases, load_cases_dir, load_cases_from_values, parse_case,
    CaptureSpec, Case, CaseError, Clock, Given, HttpWhen, Level, LoadError, ModelOp, ModelWhen,
    Step, Then, ThenBody, When, Where, CASE_SCHEMA_VERSION, DEFAULT_CLOCK, FIXTURE_SPEC_VERSION,
};
pub use host::{Handshake, Host, HostError, HostErrorKind};
pub use iron_host::{IronHost, DEFAULT_TIMEOUT};
pub use matcher::{subset_matches, value_matches};
pub use runner::{
    run_cases, run_cases_at, CaseStatus, LevelFilter, Report, ReportCase, RunOptions, RunResult,
    SetupError, Summary, EXIT_FAILURE, EXIT_PASS, EXIT_SETUP, EXIT_SKIP, REPORT_SCHEMA_VERSION,
};
pub use time::{format_unix_utc, utc_now};
