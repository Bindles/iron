//! Serializable jobs for the SaaS proof app.
//!
//! Both jobs are `JobCodec` values because they travel through a
//! `FileAdapter`: the queue file stores the kind and payload, and a worker
//! after a restart decodes and performs them. Each job's effect is one JSON
//! line in a log under the app's data directory, so a test can inspect the
//! work that actually happened after a restart.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use iron::Error;
use iron_jobs::{Job, JobCodec};
use serde_json::{json, Value};

fn append_line(path: &Path, value: &Value) -> iron::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|error| Error::internal(format!("create job log dir: {error}")))?;
        }
    }
    let line = serde_json::to_string(value)
        .map_err(|error| Error::internal(format!("encode job log line: {error}")))?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| Error::internal(format!("open job log {}: {error}", path.display())))?;
    writeln!(file, "{line}")
        .map_err(|error| Error::internal(format!("write job log {}: {error}", path.display())))
}

/// Read a JSON-lines log. A missing file is an empty log; a malformed line is
/// an error rather than a silent gap.
pub fn read_jsonl(path: &Path) -> iron::Result<Vec<Value>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(path)
        .map_err(|error| Error::internal(format!("read {}: {error}", path.display())))?;
    let mut values = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line).map_err(|error| {
            Error::internal(format!(
                "{} line {} is not valid JSON: {error}",
                path.display(),
                index + 1
            ))
        })?;
        values.push(value);
    }
    Ok(values)
}

fn required_str<'a>(payload: &'a Value, field: &str) -> iron::Result<&'a str> {
    payload[field]
        .as_str()
        .ok_or_else(|| Error::internal(format!("job payload is missing string `{field}`")))
}

/// Provisioning work for a newly created project.
///
/// The job carries everything a worker needs after a restart: tenant, project
/// id, name and the output log path. It does not need the in-memory app state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionProjectJob {
    /// Tenant that owns the project.
    pub tenant: String,
    /// Project id.
    pub project_id: i64,
    /// Project name at creation time.
    pub name: String,
    /// Path to the JSON-lines job log.
    pub log_path: String,
}

impl Job for ProvisionProjectJob {
    fn queue(&self) -> &'static str {
        "default"
    }

    fn max_attempts(&self) -> u32 {
        2
    }

    fn perform(&mut self) -> iron::Result<()> {
        append_line(
            Path::new(&self.log_path),
            &json!({
                "kind": "provision_project",
                "tenant": self.tenant,
                "project_id": self.project_id,
                "name": self.name,
            }),
        )
    }
}

impl JobCodec for ProvisionProjectJob {
    fn kind() -> &'static str {
        "provision_project"
    }

    fn encode(&self) -> Value {
        json!({
            "tenant": self.tenant,
            "project_id": self.project_id,
            "name": self.name,
            "log_path": self.log_path,
        })
    }

    fn decode(payload: &Value) -> iron::Result<Self> {
        let project_id = payload["project_id"].as_i64().ok_or_else(|| {
            Error::internal("provision job payload is missing integer `project_id`")
        })?;
        Ok(ProvisionProjectJob {
            tenant: required_str(payload, "tenant")?.to_string(),
            project_id,
            name: required_str(payload, "name")?.to_string(),
            log_path: required_str(payload, "log_path")?.to_string(),
        })
    }
}

/// Recurring maintenance work triggered by `iron_schedule`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledCleanupJob {
    /// Scheduler job name, such as `cleanup:acme`.
    pub job: String,
    /// Tenant the task belongs to.
    pub tenant: String,
    /// Scheduled occurrence timestamp in epoch seconds.
    pub scheduled_for: i64,
    /// Tick time that triggered the hook, in epoch seconds.
    pub ran_at: i64,
    /// Older missed occurrences folded into this run.
    pub coalesced: Vec<i64>,
    /// Path to the JSON-lines schedule log.
    pub log_path: String,
}

impl Job for ScheduledCleanupJob {
    fn queue(&self) -> &'static str {
        "maintenance"
    }

    fn max_attempts(&self) -> u32 {
        2
    }

    fn perform(&mut self) -> iron::Result<()> {
        append_line(
            Path::new(&self.log_path),
            &json!({
                "kind": "scheduled_cleanup",
                "job": self.job,
                "tenant": self.tenant,
                "scheduled_for": self.scheduled_for,
                "ran_at": self.ran_at,
                "coalesced": self.coalesced,
            }),
        )
    }
}

impl JobCodec for ScheduledCleanupJob {
    fn kind() -> &'static str {
        "scheduled_cleanup"
    }

    fn encode(&self) -> Value {
        json!({
            "job": self.job,
            "tenant": self.tenant,
            "scheduled_for": self.scheduled_for,
            "ran_at": self.ran_at,
            "coalesced": self.coalesced,
            "log_path": self.log_path,
        })
    }

    fn decode(payload: &Value) -> iron::Result<Self> {
        let scheduled_for = payload["scheduled_for"]
            .as_i64()
            .ok_or_else(|| Error::internal("cleanup job payload is missing `scheduled_for`"))?;
        let ran_at = payload["ran_at"]
            .as_i64()
            .ok_or_else(|| Error::internal("cleanup job payload is missing `ran_at`"))?;
        let coalesced = payload["coalesced"]
            .as_array()
            .ok_or_else(|| Error::internal("cleanup job payload is missing `coalesced`"))?
            .iter()
            .map(|value| {
                value.as_i64().ok_or_else(|| {
                    Error::internal("cleanup job `coalesced` entries must be integers")
                })
            })
            .collect::<iron::Result<Vec<_>>>()?;
        Ok(ScheduledCleanupJob {
            job: required_str(payload, "job")?.to_string(),
            tenant: required_str(payload, "tenant")?.to_string(),
            scheduled_for,
            ran_at,
            coalesced,
            log_path: required_str(payload, "log_path")?.to_string(),
        })
    }
}
