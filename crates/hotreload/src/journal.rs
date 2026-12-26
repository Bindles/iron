//! Versioned reload journal and status schema for the generic host.
//!
//! The same JSON shape is returned by `/__hotreload/status` (merged with the
//! live-refresh fields), `/__hotreload/journal`, and `hotreload status`.
//! Fields are additive within a schema version; consumers should ignore
//! fields they do not know.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Version of the journal JSON schema.
pub const JOURNAL_SCHEMA_VERSION: u32 = 1;

/// Maximum number of recent events kept in the journal ring.
pub const JOURNAL_HISTORY_LIMIT: usize = 32;

/// One state transition recorded by the reload journal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadEvent {
    /// Monotonic event sequence within this host process.
    pub sequence: u64,
    /// Wall-clock time of the event in Unix milliseconds.
    pub unix_ms: u64,
    /// Short event kind such as `startup`, `reload`, `canary`, `promote`,
    /// `rollback`, `test_window_passed`, `quarantined`, `failure`, or
    /// `restart_required`.
    pub kind: String,
    /// Published generation when the event was recorded.
    pub generation: u64,
    /// Host state when the event was recorded.
    pub state: String,
    /// Failure reason, when the event records one.
    pub failure_reason: Option<String>,
    /// Health result of the last probe, when one ran.
    pub health_ok: Option<bool>,
    /// Route fingerprint of the primary generation.
    pub route_fingerprint: Option<String>,
    /// Fixed artifact identity of the primary generation at this event, when
    /// known (see [`ReloadJournal::artifact_identity`]).
    pub artifact_identity: Option<String>,
    /// Whether the primary route table changed in this event.
    pub route_changed: bool,
    /// Routes added in this event.
    pub routes_added: Vec<String>,
    /// Routes removed in this event.
    pub routes_removed: Vec<String>,
}

/// Versioned reload journal exposed through status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadJournal {
    /// Schema version; see [`JOURNAL_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Host process id.
    pub pid: u32,
    /// Published generation. A canary or quarantined load does not advance it.
    pub generation: u64,
    /// Host state: `serving`, `building`, `loading`, `testing`,
    /// `canary_ready`, `quarantined`, `failed`, or `restart_required`.
    pub state: String,
    /// Last failure or quarantine reason, when present.
    pub failure_reason: Option<String>,
    /// Alias of `failure_reason` matching the hotspike status field.
    pub last_error: Option<String>,
    /// Successful reload or canary loads.
    pub reloads: u64,
    /// Failed builds, loads, health gates, promotions and drain timeouts.
    pub failures: u64,
    /// Canary and test-window rollbacks.
    pub rollbacks: u64,
    /// Automatic rollbacks caused by a failed post-swap test window.
    pub test_window_rollbacks: u64,
    /// Health probes attempted across reloads and promotions.
    pub health_checks: u64,
    /// Failed health probe attempts.
    pub health_failures: u64,
    /// Configured read-only health path, when health gating is enabled.
    pub health_path: Option<String>,
    /// Configured health method (`GET` or `HEAD`), when enabled.
    pub health_method: Option<String>,
    /// Result of the most recent health probe, when one ran.
    pub last_health_ok: Option<bool>,
    /// Duration of the most recent health probe in milliseconds.
    pub last_health_ms: Option<u64>,
    /// Routes reported by the primary generation as sorted `METHOD /path`
    /// lines, when a manifest or legacy route listing is present.
    pub routes: Vec<String>,
    /// Unique route paths for browser route scoping.
    pub route_paths: Vec<String>,
    /// Whether the primary generation exported a worker manifest.
    pub manifest_present: bool,
    /// Schema version of the primary worker manifest, when present.
    pub manifest_schema_version: Option<u32>,
    /// Capability flags from the primary worker manifest (all false when no
    /// manifest is exported).
    pub capabilities: BTreeMap<String, bool>,
    /// Number of routes reported by the primary generation.
    pub route_count: u64,
    /// Stable fingerprint of the primary route listing, when reported.
    pub route_fingerprint: Option<String>,
    /// Algorithm that produced `artifact_identity` and
    /// `canary_artifact_identity`.
    pub artifact_hash_algorithm: String,
    /// Fixed content identity of the primary artifact as `<hash>:<length>`
    /// (sixteen hex digits, a colon and decimal bytes), when known. It is
    /// stable for the same bytes across Rust versions and platforms.
    pub artifact_identity: Option<String>,
    /// Fixed content identity of the ready canary artifact, when one is ready.
    pub canary_artifact_identity: Option<String>,
    /// Whether the last successful swap changed the primary route table.
    pub route_changed: bool,
    /// Routes added by the last successful primary swap.
    pub routes_added: Vec<String>,
    /// Routes removed by the last successful primary swap.
    pub routes_removed: Vec<String>,
    /// Whether the host is in canary mode.
    pub canary_mode: bool,
    /// Whether a canary generation is loaded and ready to promote.
    pub canary_ready: bool,
    /// Generation number the ready canary would become on promotion.
    pub canary_generation: Option<u64>,
    /// Route count of the ready canary.
    pub canary_route_count: Option<u64>,
    /// Route fingerprint of the ready canary.
    pub canary_route_fingerprint: Option<String>,
    /// Generations loaded in this process, including startup, canaries,
    /// quarantined candidates and failed load attempts that reached the loader.
    pub loaded_generations: u64,
    /// Live generation images, including the primary, a ready canary and
    /// generations pinned by in-flight requests.
    pub live_generations: u64,
    /// Live images beyond the primary and any ready canary.
    pub pinned_generations: u64,
    /// Requests or stream dispatches currently in flight.
    pub in_flight: u64,
    /// Configured generation cap; zero means unlimited.
    pub max_generations: u64,
    /// Drain warning bound in milliseconds; zero disables the warning.
    pub drain_warn_ms: u64,
    /// Drain kill bound in milliseconds; zero disables the bound.
    pub drain_kill_ms: u64,
    /// Number of drain warnings recorded while old generations were pinned.
    pub drain_warnings: u64,
    /// Drain state: `clear`, `draining`, `warning`, or `restart_required`.
    pub drain_state: String,
    /// Unix milliseconds when the current pinned interval began.
    pub pinned_since_unix_ms: Option<u64>,
    /// Duration of the most recent build/load attempt in milliseconds.
    pub last_reload_ms: Option<u64>,
    /// Unix milliseconds of the most recent successful swap or rollback.
    pub last_success_unix_ms: Option<u64>,
    /// Whether a post-swap test window is active.
    pub test_window_active: bool,
    /// Test window state: `idle`, `testing`, `passed`, or `rolled_back`.
    pub test_window_state: String,
    /// Candidate is healthy inside the current or last window (no failures).
    pub test_window_healthy: bool,
    /// Configured test window duration in milliseconds; zero means no time
    /// limit.
    pub test_window_ms: u64,
    /// Configured request limit; zero means no request limit.
    pub test_window_max_requests: u64,
    /// Configured failure count that triggers automatic rollback.
    pub test_window_failure_threshold: u32,
    /// Requests routed to the candidate in the current or last window.
    pub test_window_requests: u64,
    /// Panics and worker errors in the current or last window.
    pub test_window_failures: u32,
    /// Caught worker panics in the current or last window.
    pub test_window_panics: u32,
    /// HTTP 5xx responses in the current or last window.
    pub test_window_5xx: u64,
    /// Unix milliseconds when the active test window ends, if time-bounded.
    pub test_window_deadline_unix_ms: Option<u64>,
    /// Migration count declared by the primary worker manifest. The generic
    /// host does not run a database migration layer; an adapter can use the
    /// names for its own ledger.
    pub migrations_applied: u64,
    /// Migration names declared by the primary worker manifest.
    pub migrations: Vec<String>,
    /// Recent bounded journal events, oldest first.
    pub events: Vec<ReloadEvent>,
}

impl ReloadJournal {
    /// Render the journal as simple `key: value` lines for terminals.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut push = |key: &str, value: String| {
            out.push_str(key);
            out.push_str(": ");
            out.push_str(&value);
            out.push('\n');
        };
        push("schema_version", self.schema_version.to_string());
        push("pid", self.pid.to_string());
        push("generation", self.generation.to_string());
        push("state", self.state.clone());
        push(
            "artifact_hash_algorithm",
            self.artifact_hash_algorithm.clone(),
        );
        push(
            "artifact_identity",
            self.artifact_identity.clone().unwrap_or_else(|| "-".into()),
        );
        push(
            "canary_artifact_identity",
            self.canary_artifact_identity
                .clone()
                .unwrap_or_else(|| "-".into()),
        );
        push(
            "failure_reason",
            self.failure_reason.clone().unwrap_or_else(|| "-".into()),
        );
        push("reloads", self.reloads.to_string());
        push("failures", self.failures.to_string());
        push("rollbacks", self.rollbacks.to_string());
        push(
            "test_window_rollbacks",
            self.test_window_rollbacks.to_string(),
        );
        push("test_window_active", self.test_window_active.to_string());
        push("test_window_state", self.test_window_state.clone());
        push("test_window_healthy", self.test_window_healthy.to_string());
        push("test_window_ms", self.test_window_ms.to_string());
        push(
            "test_window_max_requests",
            self.test_window_max_requests.to_string(),
        );
        push(
            "test_window_failure_threshold",
            self.test_window_failure_threshold.to_string(),
        );
        push(
            "test_window_requests",
            self.test_window_requests.to_string(),
        );
        push(
            "test_window_failures",
            self.test_window_failures.to_string(),
        );
        push("test_window_panics", self.test_window_panics.to_string());
        push("test_window_5xx", self.test_window_5xx.to_string());
        push(
            "test_window_deadline_unix_ms",
            self.test_window_deadline_unix_ms
                .map(|ms| ms.to_string())
                .unwrap_or_else(|| "-".into()),
        );
        push(
            "health_path",
            self.health_path.clone().unwrap_or_else(|| "-".into()),
        );
        push(
            "health_method",
            self.health_method.clone().unwrap_or_else(|| "-".into()),
        );
        push(
            "last_health_ok",
            self.last_health_ok
                .map(|ok| ok.to_string())
                .unwrap_or_else(|| "-".into()),
        );
        push("health_checks", self.health_checks.to_string());
        push("health_failures", self.health_failures.to_string());
        push("route_count", self.route_count.to_string());
        push("manifest_present", self.manifest_present.to_string());
        push(
            "manifest_schema_version",
            self.manifest_schema_version
                .map(|version| version.to_string())
                .unwrap_or_else(|| "-".into()),
        );
        push("route_paths", self.route_paths.join(", "));
        push(
            "capabilities",
            self.capabilities
                .iter()
                .filter(|(_, enabled)| **enabled)
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        );
        push("migrations_applied", self.migrations_applied.to_string());
        push("migrations", self.migrations.join(", "));
        push(
            "route_fingerprint",
            self.route_fingerprint.clone().unwrap_or_else(|| "-".into()),
        );
        push("route_changed", self.route_changed.to_string());
        push("routes_added", self.routes_added.join(", "));
        push("routes_removed", self.routes_removed.join(", "));
        push("canary_mode", self.canary_mode.to_string());
        push("canary_ready", self.canary_ready.to_string());
        push(
            "canary_generation",
            self.canary_generation
                .map(|g| g.to_string())
                .unwrap_or_else(|| "-".into()),
        );
        push("loaded_generations", self.loaded_generations.to_string());
        push("live_generations", self.live_generations.to_string());
        push("pinned_generations", self.pinned_generations.to_string());
        push("in_flight", self.in_flight.to_string());
        push("max_generations", self.max_generations.to_string());
        push("drain_warn_ms", self.drain_warn_ms.to_string());
        push("drain_kill_ms", self.drain_kill_ms.to_string());
        push("drain_warnings", self.drain_warnings.to_string());
        push("drain_state", self.drain_state.clone());
        push(
            "pinned_since_unix_ms",
            self.pinned_since_unix_ms
                .map(|ms| ms.to_string())
                .unwrap_or_else(|| "-".into()),
        );
        push("events", self.events.len().to_string());
        out
    }
}
