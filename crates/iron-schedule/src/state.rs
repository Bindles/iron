//! Versioned JSON state for registered jobs.
//!
//! The scheduler persists one cursor per job name: the next scheduled
//! occurrence, the last occurrence handed to a hook, and counters for runs,
//! failures, skipped occurrences and coalesced occurrences. The job's own
//! schedule and time-zone name are stored beside the cursor so a changed
//! definition can be detected on restart.
//!
//! The file is replaced with an atomic temporary-write and rename. A missing
//! file is an empty state; a corrupt file, an unknown field or an unsupported
//! version is an error rather than a silent reset.
//!
//! ## Format
//!
//! ```json
//! {
//!   "version": 1,
//!   "jobs": {
//!     "nightly-report": {
//!       "schedule": "0 2 * * *",
//!       "timezone": "Europe/Warsaw",
//!       "timezone_fingerprint": "dst:3600:7200:3:5:0:2:0:10:5:0:3:0",
//!       "next_run": 1769744400,
//!       "last_run": 1769744400,
//!       "runs": 1,
//!       "failures": 0,
//!       "skipped": 0,
//!       "coalesced": 0
//!     }
//!   }
//! }
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::ScheduleError;
use crate::util::atomic_write;

/// Format version written to and required from the scheduler state file.
pub const STATE_VERSION: u32 = 1;

/// Persisted scheduling state for one registered job.
///
/// A snapshot is available from
/// [`Scheduler::job_state`](crate::Scheduler::job_state). Fields are public so
/// callers can log or assert on the cursor without depending on the file
/// format directly.
///
/// * `next_run` is the first occurrence the scheduler has not handled yet, or
///   `None` when the schedule has no further occurrence in the supported civil
///   range.
/// * `last_run` is the `scheduled_for` epoch second of the most recent hook
///   call, whether it succeeded or failed. It is `None` if no hook has been
///   called yet, including when only skipped occurrences were handled.
/// * `runs` counts hook invocations, including failed invocations.
/// * `failures` counts hook invocations that returned an error.
/// * `skipped` counts occurrences deliberately not passed to the hook by the
///   [`MissedRun::Skip`](crate::MissedRun::Skip) policy.
/// * `coalesced` counts older occurrences folded into a single hook call by
///   the [`MissedRun::RunOnce`](crate::MissedRun::RunOnce) policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobState {
    /// The cron expression the cursor was written for.
    pub schedule: String,
    /// The time-zone label the cursor was written for.
    pub timezone: String,
    /// A fingerprint of the zone's offsets and DST rules when the cursor was
    /// written. An empty value marks a legacy state file and forces a reseed.
    #[serde(default)]
    pub timezone_fingerprint: String,
    /// The next occurrence to handle, or `None` when the schedule is exhausted.
    pub next_run: Option<i64>,
    /// The scheduled occurrence of the last hook invocation.
    pub last_run: Option<i64>,
    /// Total hook invocations, including failures.
    pub runs: u64,
    /// Hook invocations that returned an error.
    pub failures: u64,
    /// Occurrences skipped by the `Skip` policy.
    pub skipped: u64,
    /// Occurrences coalesced into another run by the `RunOnce` policy.
    pub coalesced: u64,
}

impl JobState {
    pub(crate) fn empty(
        schedule: impl Into<String>,
        timezone: impl Into<String>,
        timezone_fingerprint: impl Into<String>,
    ) -> JobState {
        JobState {
            schedule: schedule.into(),
            timezone: timezone.into(),
            timezone_fingerprint: timezone_fingerprint.into(),
            next_run: None,
            last_run: None,
            runs: 0,
            failures: 0,
            skipped: 0,
            coalesced: 0,
        }
    }

    fn validate(&self, name: &str) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("job name is empty".to_string());
        }
        if self.schedule.trim().is_empty() {
            return Err(format!("job `{name}` has an empty schedule"));
        }
        if self.timezone.trim().is_empty() {
            return Err(format!("job `{name}` has an empty time zone"));
        }
        if self.failures > self.runs {
            return Err(format!(
                "job `{name}` has {} failures but only {} runs",
                self.failures, self.runs
            ));
        }
        for (label, value) in [("next_run", self.next_run), ("last_run", self.last_run)] {
            if let Some(timestamp) = value {
                if crate::civil::CivilDateTime::from_epoch_seconds(timestamp).is_err() {
                    return Err(format!(
                        "job `{name}` has {label} {timestamp} outside the supported civil range"
                    ));
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StateFile {
    pub version: u32,
    pub jobs: BTreeMap<String, JobState>,
}

impl StateFile {
    pub(crate) fn empty() -> StateFile {
        StateFile {
            version: STATE_VERSION,
            jobs: BTreeMap::new(),
        }
    }
}

/// Load state from `path`. A missing file is an empty state.
pub(crate) fn load(path: &Path) -> Result<StateFile, ScheduleError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(StateFile::empty()),
        Err(error) => {
            return Err(ScheduleError::State(format!(
                "could not read state file {}: {error}",
                path.display()
            )));
        }
    };
    let state: StateFile = serde_json::from_str(&text).map_err(|error| {
        ScheduleError::State(format!(
            "state file {} is not valid JSON state: {error}",
            path.display()
        ))
    })?;
    if state.version != STATE_VERSION {
        return Err(ScheduleError::State(format!(
            "state file {} has format version {} but this crate reads version {STATE_VERSION}",
            path.display(),
            state.version
        )));
    }
    for (name, job) in &state.jobs {
        job.validate(name).map_err(|message| {
            ScheduleError::State(format!(
                "state file {} is invalid: {message}",
                path.display()
            ))
        })?;
    }
    Ok(state)
}

/// Save `state` to `path` through an atomic temporary-write and rename.
pub(crate) fn save(path: &Path, state: &StateFile) -> Result<(), ScheduleError> {
    let mut bytes = serde_json::to_vec_pretty(state).map_err(|error| {
        ScheduleError::State(format!(
            "could not encode state for {}: {error}",
            path.display()
        ))
    })?;
    bytes.push(b'\n');
    atomic_write(path, &bytes).map_err(|error| {
        ScheduleError::State(format!(
            "could not write state file {}: {error}",
            path.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "iron-schedule-state-{tag}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_file_is_empty_state() {
        let dir = TempDir::new("missing");
        let state = load(&dir.0.join("state.json")).unwrap();
        assert_eq!(state.version, STATE_VERSION);
        assert!(state.jobs.is_empty());
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = TempDir::new("roundtrip");
        let path = dir.0.join("nested").join("state.json");
        let mut state = StateFile::empty();
        let mut job = JobState::empty(
            "0 2 * * *",
            "Europe/Warsaw",
            "dst:3600:7200:3:5:0:2:0:10:5:0:3:0",
        );
        job.next_run = Some(1_000);
        job.last_run = Some(500);
        job.runs = 4;
        job.failures = 1;
        job.skipped = 2;
        job.coalesced = 3;
        state.jobs.insert("report".to_string(), job.clone());

        save(&path, &state).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.version, STATE_VERSION);
        assert_eq!(loaded.jobs.get("report"), Some(&job));

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"version\": 1"));
        assert!(text.contains("\"schedule\": \"0 2 * * *\""));
        assert!(text.contains("\"timezone_fingerprint\": \"dst:3600:7200:3:5:0:2:0:10:5:0:3:0\""));
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn invalid_json_and_unknown_fields_are_errors() {
        let dir = TempDir::new("invalid");
        let path = dir.0.join("state.json");

        fs::write(&path, "{ broken").unwrap();
        let error = load(&path).unwrap_err();
        assert!(matches!(error, ScheduleError::State(_)));
        assert!(error.to_string().contains("not valid JSON state"));

        fs::write(&path, r#"{"version":1,"jobs":{},"extra":true}"#).unwrap();
        assert!(load(&path).is_err());

        fs::write(
            &path,
            r#"{"version":1,"jobs":{"a":{"schedule":"* * * * *","timezone":"UTC","next_run":1,"last_run":null,"runs":0,"failures":0,"skipped":0,"coalesced":0,"extra":1}}}"#,
        )
        .unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    fn unsupported_version_is_reported() {
        let dir = TempDir::new("version");
        let path = dir.0.join("state.json");
        fs::write(&path, r#"{"version":2,"jobs":{}}"#).unwrap();
        let error = load(&path).unwrap_err();
        assert!(matches!(error, ScheduleError::State(_)));
        assert!(error.to_string().contains("format version 2"));
    }

    #[test]
    fn semantically_invalid_entries_are_rejected() {
        let dir = TempDir::new("semantic");
        let path = dir.0.join("state.json");
        fs::write(
            &path,
            r#"{"version":1,"jobs":{"job":{"schedule":"* * * * *","timezone":"UTC","next_run":null,"last_run":null,"runs":1,"failures":2,"skipped":0,"coalesced":0}}}"#,
        )
        .unwrap();
        let error = load(&path).unwrap_err();
        assert!(error.to_string().contains("failures"));

        fs::write(
            &path,
            r#"{"version":1,"jobs":{"job":{"schedule":"","timezone":"UTC","next_run":null,"last_run":null,"runs":0,"failures":0,"skipped":0,"coalesced":0}}}"#,
        )
        .unwrap();
        let error = load(&path).unwrap_err();
        assert!(error.to_string().contains("empty schedule"));
    }
}
