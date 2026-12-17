//! The host adapter seam.
//!
//! I-21 implements [`Host`] for iron. The trait covers the fixture lifecycle
//! from CONFORMANCE.md section 5.2: handshake, reset, clock, seed and step
//! execution. Everything specific to a fixture process or HTTP protocol stays
//! in the adapter.

use std::fmt;

use serde_json::Value;

use crate::case::{Case, Given, When, FIXTURE_SPEC_VERSION};

/// The kind of failure a host adapter reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostErrorKind {
    /// The fixture itself is broken or rejected the setup action. The run
    /// stops with a setup error (exit code 2).
    Setup,
    /// A step exceeded its time limit. The case fails with status `timeout`.
    Timeout,
    /// Any other step execution failure. The case fails with status `fail`.
    Other,
}

/// A failure reported by a host adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostError {
    pub kind: HostErrorKind,
    pub message: String,
}

impl HostError {
    pub fn setup(message: impl Into<String>) -> Self {
        Self {
            kind: HostErrorKind::Setup,
            message: message.into(),
        }
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self {
            kind: HostErrorKind::Timeout,
            message: message.into(),
        }
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self {
            kind: HostErrorKind::Other,
            message: message.into(),
        }
    }
}

impl fmt::Display for HostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self.kind {
            HostErrorKind::Setup => "setup",
            HostErrorKind::Timeout => "timeout",
            HostErrorKind::Other => "error",
        };
        write!(formatter, "{label}: {}", self.message)
    }
}

impl std::error::Error for HostError {}

/// The fixture handshake from CONFORMANCE.md sections 5.2 and 6.5.
#[derive(Debug, Clone, PartialEq)]
pub struct Handshake {
    pub fixture_spec: u32,
    pub host: String,
    pub host_version: String,
    /// Protocol version (`protocol_version` in the fixture's ready JSON).
    pub protocol_version: u32,
    pub capabilities: Vec<String>,
    pub seed: Option<Value>,
}

impl Handshake {
    /// A handshake with the current spec version and protocol 1.
    pub fn new(host: impl Into<String>, host_version: impl Into<String>) -> Self {
        Self {
            fixture_spec: FIXTURE_SPEC_VERSION,
            host: host.into(),
            host_version: host_version.into(),
            protocol_version: 1,
            capabilities: Vec::new(),
            seed: None,
        }
    }
}

/// Host state stores that one step may read through `then` or a capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StateNeeds(u8);

impl StateNeeds {
    pub const NONE: Self = Self(0);
    pub const MAIL: Self = Self(1 << 0);
    pub const JOBS: Self = Self(1 << 1);
    pub const TRACE: Self = Self(1 << 2);
    pub const AUDIT: Self = Self(1 << 3);
    pub const FLAGS: Self = Self(1 << 4);
    pub const ALL: Self = Self(0x1f);

    /// Add another set of state needs.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether every store in `flag` is needed.
    pub const fn contains(self, flag: Self) -> bool {
        self.0 & flag.0 == flag.0
    }
}

/// The contract between the runner and one host adapter.
///
/// The runner calls methods in this order:
///
/// 1. [`Host::handshake`] once.
/// 2. For each selected case: [`Host::skip_reason`], then [`Host::reset`],
///    [`Host::set_clock`] and, when the case has `given`, [`Host::apply_given`].
/// 3. For each step, after an optional [`Host::advance_clock`],
///    [`Host::execute_with_state`] with all `${capture}` placeholders resolved
///    and the state stores named by the step's assertions and captures.
///
/// `reset` reapplies the fixture's default seed. `apply_given` adds the case
/// records and clears any table named in `given.replace` first.
pub trait Host {
    fn handshake(&mut self) -> Result<Handshake, HostError>;

    fn reset(&mut self) -> Result<(), HostError>;

    fn set_clock(&mut self, at: &str) -> Result<(), HostError>;

    fn advance_clock(&mut self, seconds: u64) -> Result<(), HostError>;

    fn apply_given(&mut self, given: &Given) -> Result<(), HostError>;

    /// Run one step and return the actual result tree described in the crate
    /// documentation.
    fn execute(&mut self, when: &When) -> Result<Value, HostError>;

    /// Run one step and attach only the state stores named by `needs`.
    /// The default calls [`Host::execute`] so existing host adapters stay
    /// compatible.
    fn execute_with_state(&mut self, when: &When, _needs: StateNeeds) -> Result<Value, HostError> {
        self.execute(when)
    }

    /// Optional per-case skip. The default runs every selected case.
    fn skip_reason(&mut self, _case: &Case) -> Option<String> {
        None
    }
}
