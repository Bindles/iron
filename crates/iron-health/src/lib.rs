//! Liveness, readiness and named dependency checks.
//!
//! A [`Health`] registry holds named checks. A check is a synchronous closure
//! that returns a [`CheckResult`]; the registry runs checks only when asked, so
//! a slow dependency cannot block every request. The report maps to HTTP 200
//! when every check is healthy and 503 when one is degraded or unhealthy.
//!
//! Liveness and readiness are separate registries behind one name space. Use a
//! liveness check for "the process can answer" and a readiness check for
//! dependencies such as a database or a queue. An empty registry is healthy:
//! a new process with no configured checks is alive and ready.
//!
//! ```rust
//! use iron_health::{CheckResult, Health};
//!
//! let health = Health::new();
//! health.register("database", || CheckResult::healthy()).unwrap();
//!
//! let report = health.readiness();
//! assert_eq!(report.http_status(), 200);
//! assert!(report.to_json().contains("\"database\""));
//! ```
//!
//! The registry is cloneable and thread-safe. Clones share one name space.
//!
//! ## Limits
//!
//! - A check is synchronous. An async check must be adapted by the host, with
//!   its own timeout; this crate has no runtime and no timeout policy.
//! - Checks run in name order, one after another. A slow check delays the
//!   report; the host should put a deadline around it.
//! - A check panic is not caught. A panic in a dependency check is a bug in
//!   the check, not a health result.
//! - The JSON renderer is for a status endpoint, not for a general JSON API.
//!   It has one fixed shape and escapes strings, but it does not pretty-print.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

/// The state of one check or of a whole report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    /// The check passed.
    Healthy,
    /// The service can answer, but a dependency is impaired.
    Degraded,
    /// The check failed; the service is not ready.
    Unhealthy,
}

impl Status {
    /// The lowercase label used in JSON.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::Status;
    ///
    /// assert_eq!(Status::Healthy.as_str(), "healthy");
    /// assert_eq!(Status::Degraded.as_str(), "degraded");
    /// assert_eq!(Status::Unhealthy.as_str(), "unhealthy");
    /// ```
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Healthy => "healthy",
            Status::Degraded => "degraded",
            Status::Unhealthy => "unhealthy",
        }
    }

    /// The HTTP status for this state.
    ///
    /// Healthy is 200. Degraded and unhealthy are 503, because a load
    /// balancer should not send new traffic to a service that reports either.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::Status;
    ///
    /// assert_eq!(Status::Healthy.http_status(), 200);
    /// assert_eq!(Status::Degraded.http_status(), 503);
    /// assert_eq!(Status::Unhealthy.http_status(), 503);
    /// ```
    pub fn http_status(self) -> u16 {
        if self == Status::Healthy {
            200
        } else {
            503
        }
    }
}

/// The result of one check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    status: Status,
    message: Option<String>,
}

impl CheckResult {
    /// A passing check with no message.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{CheckResult, Status};
    ///
    /// assert_eq!(CheckResult::healthy().status(), Status::Healthy);
    /// ```
    pub fn healthy() -> Self {
        CheckResult {
            status: Status::Healthy,
            message: None,
        }
    }

    /// A degraded check with a human-readable reason.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{CheckResult, Status};
    ///
    /// let result = CheckResult::degraded("replica lag is 4s");
    /// assert_eq!(result.status(), Status::Degraded);
    /// assert_eq!(result.message(), Some("replica lag is 4s"));
    /// ```
    pub fn degraded(message: impl Into<String>) -> Self {
        CheckResult {
            status: Status::Degraded,
            message: Some(message.into()),
        }
    }

    /// A failed check with a human-readable reason.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{CheckResult, Status};
    ///
    /// let result = CheckResult::unhealthy("database refused the connection");
    /// assert_eq!(result.status(), Status::Unhealthy);
    /// ```
    pub fn unhealthy(message: impl Into<String>) -> Self {
        CheckResult {
            status: Status::Unhealthy,
            message: Some(message.into()),
        }
    }

    /// The state of this result.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_health::CheckResult::healthy().status(), iron_health::Status::Healthy);
    /// ```
    pub fn status(&self) -> Status {
        self.status
    }

    /// The reason, when the check supplied one.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_health::CheckResult::healthy().message(), None);
    /// ```
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }
}

/// One named result inside a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    name: String,
    status: Status,
    message: Option<String>,
}

impl Check {
    /// The registered name.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::Health;
    ///
    /// let health = Health::new();
    /// health.register("cache", iron_health::CheckResult::healthy).unwrap();
    /// assert_eq!(health.readiness().checks()[0].name(), "cache");
    /// ```
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The state of this check.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::Health;
    ///
    /// let health = Health::new();
    /// health.register("cache", iron_health::CheckResult::healthy).unwrap();
    /// assert_eq!(health.readiness().checks()[0].status(), iron_health::Status::Healthy);
    /// ```
    pub fn status(&self) -> Status {
        self.status
    }

    /// The reason, when the check supplied one.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::Health;
    ///
    /// let health = Health::new();
    /// health.register("cache", || iron_health::CheckResult::degraded("slow")).unwrap();
    /// assert_eq!(health.readiness().checks()[0].message(), Some("slow"));
    /// ```
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }
}

/// The result of running one kind of check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    status: Status,
    checks: Vec<Check>,
}

impl Report {
    /// The combined state. A report with no checks is healthy.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{Health, Status};
    ///
    /// assert_eq!(Health::new().readiness().status(), Status::Healthy);
    /// ```
    pub fn status(&self) -> Status {
        self.status
    }

    /// Whether every check passed.
    ///
    /// # Examples
    ///
    /// ```
    /// assert!(iron_health::Health::new().readiness().is_ready());
    /// ```
    pub fn is_ready(&self) -> bool {
        self.status == Status::Healthy
    }

    /// The HTTP status a host should send for this report.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_health::Health::new().readiness().http_status(), 200);
    /// ```
    pub fn http_status(&self) -> u16 {
        self.status.http_status()
    }

    /// The checks in name order. The slice is empty when no check is
    /// registered for this kind.
    ///
    /// # Examples
    ///
    /// ```
    /// assert!(iron_health::Health::new().readiness().checks().is_empty());
    /// ```
    pub fn checks(&self) -> &[Check] {
        &self.checks
    }

    /// Return a copy with one extra named result, keeping the checks in name
    /// order. The combined status is the worst of the existing status and the
    /// new result. This lets a host layer an ad hoc condition (for example a
    /// server drain) onto a report without mutating the registry.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{CheckResult, Health};
    /// let report = Health::new().readiness();
    /// let drained = report.with_check("draining", CheckResult::degraded("server is draining"));
    /// assert_eq!(drained.http_status(), 503);
    /// assert_eq!(drained.checks()[0].name(), "draining");
    /// ```
    pub fn with_check(mut self, name: &str, result: CheckResult) -> Report {
        self.status = self.status.max(result.status());
        self.checks.push(Check {
            name: name.to_string(),
            status: result.status(),
            message: result.message,
        });
        self.checks
            .sort_by(|left, right| left.name.cmp(&right.name));
        self
    }

    /// Render the fixed status JSON shape.
    ///
    /// The object has `status`, `http_status` and `checks`. Each check has
    /// `name`, `status` and, when present, `message`. Names and messages are
    /// escaped, including quotes, backslashes and control characters.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{CheckResult, Health};
    ///
    /// let health = Health::new();
    /// health.register("db", || CheckResult::degraded("slow\nreplica")).unwrap();
    /// let json = health.readiness().to_json();
    /// assert!(json.contains("\"http_status\":503"));
    /// assert!(json.contains("slow\\nreplica"));
    /// ```
    pub fn to_json(&self) -> String {
        let mut json = String::with_capacity(64 + self.checks.len().saturating_mul(48));
        json.push_str("{\"status\":\"");
        json.push_str(self.status.as_str());
        json.push_str("\",\"http_status\":");
        let _ = write!(json, "{}", self.http_status());
        json.push_str(",\"checks\":[");
        for (index, check) in self.checks.iter().enumerate() {
            if index > 0 {
                json.push(',');
            }
            json.push_str("{\"name\":\"");
            escape_json(&mut json, &check.name);
            json.push_str("\",\"status\":\"");
            json.push_str(check.status.as_str());
            json.push('"');
            if let Some(message) = &check.message {
                json.push_str(",\"message\":\"");
                escape_json(&mut json, message);
                json.push('"');
            }
            json.push('}');
        }
        json.push_str("]}");
        json
    }
}

/// A health registry.
///
/// Clones share the same checks. The registry is safe to use from several
/// threads; registration and reports take a short lock around the name table,
/// not around the checks themselves.
///
/// # Examples
///
/// ```
/// use iron_health::{CheckResult, Health};
///
/// let health = Health::new();
/// health.register("queue", || CheckResult::healthy()).unwrap();
/// assert_eq!(health.readiness().http_status(), 200);
/// ```
#[derive(Clone, Default)]
pub struct Health {
    entries: Arc<Mutex<BTreeMap<String, Entry>>>,
}

#[derive(Clone)]
struct Entry {
    kind: Kind,
    check: Arc<dyn Fn() -> CheckResult + Send + Sync + 'static>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Liveness,
    Readiness,
}

/// A registry error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The name was empty or only whitespace.
    EmptyName,
    /// Another check already uses this name.
    DuplicateName(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EmptyName => formatter.write_str("a health check name cannot be empty"),
            Error::DuplicateName(name) => {
                write!(formatter, "a health check named `{name}` already exists")
            }
        }
    }
}

impl std::error::Error for Error {}

impl Health {
    /// Build an empty registry.
    ///
    /// # Examples
    ///
    /// ```
    /// let health = iron_health::Health::new();
    /// assert!(health.names().is_empty());
    /// ```
    pub fn new() -> Self {
        Health::default()
    }

    /// Register a readiness check.
    ///
    /// A check registers once. The name must not be empty and must not already
    /// exist in either the liveness or readiness set. The closure runs on each
    /// readiness report, in name order.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyName`] for an empty or whitespace-only name, and
    /// [`Error::DuplicateName`] when the name is already registered.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{CheckResult, Health};
    ///
    /// let health = Health::new();
    /// health.register("database", || CheckResult::healthy()).unwrap();
    /// assert!(health.register("database", CheckResult::healthy).is_err());
    /// ```
    pub fn register<F>(&self, name: impl Into<String>, check: F) -> Result<(), Error>
    where
        F: Fn() -> CheckResult + Send + Sync + 'static,
    {
        self.insert(name.into(), Kind::Readiness, check)
    }

    /// Register a liveness check.
    ///
    /// Liveness checks should answer one question: can the process still make
    /// progress? Do not put a database or network check here; use
    /// [`Health::register`] for those.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyName`] for an empty or whitespace-only name, and
    /// [`Error::DuplicateName`] when the name is already registered.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{CheckResult, Health};
    ///
    /// let health = Health::new();
    /// health.register_live("worker", || CheckResult::healthy()).unwrap();
    /// assert_eq!(health.liveness().http_status(), 200);
    /// ```
    pub fn register_live<F>(&self, name: impl Into<String>, check: F) -> Result<(), Error>
    where
        F: Fn() -> CheckResult + Send + Sync + 'static,
    {
        self.insert(name.into(), Kind::Liveness, check)
    }

    fn insert<F>(&self, name: String, kind: Kind, check: F) -> Result<(), Error>
    where
        F: Fn() -> CheckResult + Send + Sync + 'static,
    {
        if name.trim().is_empty() {
            return Err(Error::EmptyName);
        }
        let mut entries = self.lock();
        if entries.contains_key(&name) {
            return Err(Error::DuplicateName(name));
        }
        entries.insert(
            name,
            Entry {
                kind,
                check: Arc::new(check),
            },
        );
        Ok(())
    }

    /// Remove a check by name.
    ///
    /// Returns `true` when a check was present.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{CheckResult, Health};
    ///
    /// let health = Health::new();
    /// health.register("cache", CheckResult::healthy).unwrap();
    /// assert!(health.remove("cache"));
    /// assert!(!health.remove("cache"));
    /// ```
    pub fn remove(&self, name: &str) -> bool {
        self.lock().remove(name).is_some()
    }

    /// The registered names in sorted order.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{CheckResult, Health};
    ///
    /// let health = Health::new();
    /// health.register("z", CheckResult::healthy).unwrap();
    /// health.register("a", CheckResult::healthy).unwrap();
    /// assert_eq!(health.names(), vec!["a", "z"]);
    /// ```
    pub fn names(&self) -> Vec<String> {
        self.lock().keys().cloned().collect()
    }

    /// Run every readiness check and combine the results.
    ///
    /// The checks run in name order. An empty registry is healthy. The lock on
    /// the name table is released before a check runs, so a slow check does
    /// not block registration or another report.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{CheckResult, Health};
    ///
    /// let health = Health::new();
    /// health.register("database", || CheckResult::unhealthy("down")).unwrap();
    /// let report = health.readiness();
    /// assert_eq!(report.http_status(), 503);
    /// ```
    pub fn readiness(&self) -> Report {
        self.run(Kind::Readiness)
    }

    /// Run every liveness check and combine the results.
    ///
    /// An empty liveness set is healthy.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_health::{CheckResult, Health};
    ///
    /// let health = Health::new();
    /// health.register_live("process", || CheckResult::healthy()).unwrap();
    /// assert_eq!(health.liveness().status(), iron_health::Status::Healthy);
    /// ```
    pub fn liveness(&self) -> Report {
        self.run(Kind::Liveness)
    }

    fn run(&self, kind: Kind) -> Report {
        let selected: Vec<(String, Arc<dyn Fn() -> CheckResult + Send + Sync>)> = self
            .lock()
            .iter()
            .filter(|(_, entry)| entry.kind == kind)
            .map(|(name, entry)| (name.clone(), Arc::clone(&entry.check)))
            .collect();

        let mut status = Status::Healthy;
        let mut checks = Vec::with_capacity(selected.len());
        for (name, check) in selected {
            let result = check();
            status = status.max(result.status);
            checks.push(Check {
                name,
                status: result.status,
                message: result.message,
            });
        }
        Report { status, checks }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Entry>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn escape_json(output: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '\u{08}' => output.push_str("\\b"),
            '\u{0c}' => output.push_str("\\f"),
            '\u{2028}' => output.push_str("\\u2028"),
            '\u{2029}' => output.push_str("\\u2029"),
            character if character.is_control() => {
                let _ = write!(output, "\\u{:04x}", character as u32);
            }
            character => output.push(character),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn an_empty_readiness_report_is_healthy() {
        let report = Health::new().readiness();
        assert_eq!(report.status(), Status::Healthy);
        assert!(report.is_ready());
        assert_eq!(report.http_status(), 200);
        assert!(report.checks().is_empty());
        assert_eq!(
            report.to_json(),
            "{\"status\":\"healthy\",\"http_status\":200,\"checks\":[]}"
        );
    }

    #[test]
    fn an_empty_liveness_report_is_healthy() {
        let report = Health::new().liveness();
        assert_eq!(report.status(), Status::Healthy);
        assert_eq!(report.http_status(), 200);
    }

    #[test]
    fn a_healthy_check_maps_to_200() {
        let health = Health::new();
        health.register("database", CheckResult::healthy).unwrap();
        let report = health.readiness();
        assert_eq!(report.status(), Status::Healthy);
        assert_eq!(report.http_status(), 200);
        assert_eq!(report.checks()[0].name(), "database");
    }

    #[test]
    fn degraded_and_unhealthy_map_to_503() {
        let health = Health::new();
        health
            .register("replica", || CheckResult::degraded("lag"))
            .unwrap();
        assert_eq!(health.readiness().http_status(), 503);

        let health = Health::new();
        health
            .register("database", || CheckResult::unhealthy("down"))
            .unwrap();
        assert_eq!(health.readiness().http_status(), 503);
        assert_eq!(Status::Degraded.http_status(), 503);
        assert_eq!(Status::Unhealthy.http_status(), 503);
    }

    #[test]
    fn the_worst_check_wins_and_names_are_sorted() {
        let health = Health::new();
        health.register("z-cache", CheckResult::healthy).unwrap();
        health
            .register("a-database", || CheckResult::unhealthy("down"))
            .unwrap();
        health
            .register("m-queue", || CheckResult::degraded("slow"))
            .unwrap();

        let report = health.readiness();
        assert_eq!(report.status(), Status::Unhealthy);
        let names: Vec<&str> = report.checks().iter().map(Check::name).collect();
        assert_eq!(names, vec!["a-database", "m-queue", "z-cache"]);
    }

    #[test]
    fn an_extra_check_keeps_name_order_and_uses_the_worst_status() {
        let health = Health::new();
        health.register("database", CheckResult::healthy).unwrap();
        let drained = health
            .readiness()
            .with_check("draining", CheckResult::degraded("server is draining"));
        assert_eq!(drained.status(), Status::Degraded);
        assert_eq!(drained.http_status(), 503);
        let names: Vec<&str> = drained.checks().iter().map(Check::name).collect();
        assert_eq!(names, vec!["database", "draining"]);
        assert!(drained.to_json().contains("\"draining\""));
    }

    #[test]
    fn liveness_and_readiness_are_separate() {
        let health = Health::new();
        health
            .register_live("process", CheckResult::healthy)
            .unwrap();
        health
            .register("database", || CheckResult::unhealthy("down"))
            .unwrap();

        assert_eq!(health.liveness().status(), Status::Healthy);
        assert_eq!(health.readiness().status(), Status::Unhealthy);
        assert_eq!(health.names(), vec!["database", "process"]);
    }

    #[test]
    fn duplicate_names_are_rejected_across_kinds() {
        let health = Health::new();
        health.register("database", CheckResult::healthy).unwrap();

        assert_eq!(
            health.register("database", CheckResult::healthy),
            Err(Error::DuplicateName("database".into()))
        );
        assert_eq!(
            health.register_live("database", CheckResult::healthy),
            Err(Error::DuplicateName("database".into()))
        );
        assert_eq!(health.names(), vec!["database"]);
    }

    #[test]
    fn empty_names_are_rejected() {
        let health = Health::new();
        assert_eq!(
            health.register("", CheckResult::healthy),
            Err(Error::EmptyName)
        );
        assert_eq!(
            health.register("   ", CheckResult::healthy),
            Err(Error::EmptyName)
        );
        assert_eq!(
            health.register_live("\t", CheckResult::healthy),
            Err(Error::EmptyName)
        );
    }

    #[test]
    fn remove_clears_a_check() {
        let health = Health::new();
        health.register("cache", CheckResult::healthy).unwrap();
        assert!(health.remove("cache"));
        assert!(!health.remove("cache"));
        assert!(health.readiness().is_ready());
    }

    #[test]
    fn json_escapes_every_string() {
        let health = Health::new();
        health
            .register("a\"b\\c", || {
                CheckResult::unhealthy("line\nquote\"slash\\tab\tcontrol\u{01}\u{2028}")
            })
            .unwrap();

        let json = health.readiness().to_json();
        assert!(json.contains("\"name\":\"a\\\"b\\\\c\""));
        assert!(json.contains("line\\nquote\\\"slash\\\\tab\\tcontrol\\u0001\\u2028"));
        assert!(!json.contains('\n'));
        assert!(!json.contains('\u{01}'));
        assert!(json.contains("\"http_status\":503"));
    }

    #[test]
    fn liveness_and_readiness_run_concurrently() {
        let health = Health::new();
        health
            .register("database", || {
                thread::yield_now();
                CheckResult::healthy()
            })
            .unwrap();
        health
            .register_live("process", || {
                thread::yield_now();
                CheckResult::healthy()
            })
            .unwrap();

        let cloned = health.clone();
        let reader = thread::spawn(move || {
            for _ in 0..20 {
                assert!(cloned.readiness().is_ready());
                assert!(cloned.liveness().is_ready());
            }
        });
        for index in 0..20 {
            health
                .register(format!("check-{index}"), CheckResult::healthy)
                .unwrap();
        }
        reader.join().unwrap();
        assert_eq!(health.readiness().checks().len(), 21);
    }

    #[test]
    fn a_poisoned_registry_recovers() {
        let health = Health::new();
        let entries = Arc::clone(&health.entries);
        let handle = thread::spawn(move || {
            let _guard = entries.lock().unwrap();
            panic!("intentional panic while holding the registry lock");
        });
        assert!(handle.join().is_err());

        health
            .register("still-works", CheckResult::healthy)
            .unwrap();
        assert!(health.readiness().is_ready());
    }
}
