//! The scheduler hook end to end: a missed cron run is explicit, the queued
//! job survives a restart, and adapter errors surface in the tick report.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use iron_jobs::{FileAdapter, Job, JobCodec, MemoryAdapter, Queue, ScheduledJob, ScheduledJobHook};
use iron_schedule::{
    CivilDateTime, HookError, HookResult, JobHook, MissedRun, ScheduledRun, Scheduler, TimeZone,
};
use serde_json::{json, Value};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let path = std::env::temp_dir().join(format!(
            "iron-jobs-schedule-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        TempDir { path }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> i64 {
    CivilDateTime::new(year, month, day, hour, minute, second)
        .unwrap()
        .to_epoch_seconds()
}

/// A serializable digest job that appends its occurrence metadata to a file.
struct DigestJob {
    scheduled_for: i64,
    coalesced: usize,
    output: String,
}

impl Job for DigestJob {
    fn queue(&self) -> &'static str {
        "digests"
    }

    fn perform(&mut self) -> iron::Result<()> {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.output)
            .map_err(|error| iron::Error::internal(format!("open output: {error}")))?;
        writeln!(file, "{}:{}", self.scheduled_for, self.coalesced)
            .map_err(|error| iron::Error::internal(format!("write output: {error}")))?;
        Ok(())
    }
}

impl JobCodec for DigestJob {
    fn kind() -> &'static str {
        "digest"
    }

    fn encode(&self) -> Value {
        json!({
            "scheduled_for": self.scheduled_for,
            "coalesced": self.coalesced,
            "output": self.output,
        })
    }

    fn decode(payload: &Value) -> iron::Result<Self> {
        let output = payload["output"]
            .as_str()
            .ok_or_else(|| iron::Error::internal("digest payload has no output path"))?;
        Ok(DigestJob {
            scheduled_for: payload["scheduled_for"].as_i64().unwrap_or(0),
            coalesced: payload["coalesced"].as_u64().unwrap_or(0) as usize,
            output: output.to_string(),
        })
    }
}

impl ScheduledJob for DigestJob {
    fn from_scheduled_run(run: &ScheduledRun) -> Self {
        DigestJob {
            scheduled_for: run.scheduled_for,
            coalesced: run.coalesced.len(),
            output: String::new(),
        }
    }
}

/// Like `DigestJob` but writes to a path fixed at hook construction time, so
/// the hook can be shared without environment variables.
struct FixedDigestJob {
    scheduled_for: i64,
    coalesced: usize,
    output: String,
}

impl Job for FixedDigestJob {
    fn queue(&self) -> &'static str {
        "digests"
    }

    fn perform(&mut self) -> iron::Result<()> {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.output)
            .map_err(|error| iron::Error::internal(format!("open output: {error}")))?;
        writeln!(file, "{}:{}", self.scheduled_for, self.coalesced)
            .map_err(|error| iron::Error::internal(format!("write output: {error}")))?;
        Ok(())
    }
}

impl JobCodec for FixedDigestJob {
    fn kind() -> &'static str {
        "fixed_digest"
    }

    fn encode(&self) -> Value {
        json!({
            "scheduled_for": self.scheduled_for,
            "coalesced": self.coalesced,
            "output": self.output,
        })
    }

    fn decode(payload: &Value) -> iron::Result<Self> {
        let output = payload["output"]
            .as_str()
            .ok_or_else(|| iron::Error::internal("digest payload has no output path"))?;
        Ok(FixedDigestJob {
            scheduled_for: payload["scheduled_for"].as_i64().unwrap_or(0),
            coalesced: payload["coalesced"].as_u64().unwrap_or(0) as usize,
            output: output.to_string(),
        })
    }
}

impl ScheduledJob for FixedDigestJob {
    fn from_scheduled_run(run: &ScheduledRun) -> Self {
        // The hook builds this without external state; the output path is a
        // placeholder only used by the direct hook test, which reads queue len.
        FixedDigestJob {
            scheduled_for: run.scheduled_for,
            coalesced: run.coalesced.len(),
            output: String::new(),
        }
    }
}

fn run(scheduled_for: i64) -> ScheduledRun {
    ScheduledRun {
        job: "digest".to_string(),
        schedule: "@daily".to_string(),
        timezone: "UTC".to_string(),
        scheduled_for,
        ran_at: scheduled_for,
        coalesced: vec![],
    }
}

#[test]
fn scheduler_hook_enqueues_and_the_job_survives_a_restart() {
    let dir = TempDir::new("restart");
    let queue_path = dir.file("queue.json");
    let state_path = dir.file("schedule.json");
    let output = dir.file("digest.txt");
    let output_text = output.display().to_string();

    // The hook captures the output path in the job so the reopened worker
    // performs the exact job the first process enqueued.
    struct PathHook {
        queue: Queue,
        output: String,
    }
    impl JobHook for PathHook {
        fn run(&self, run: ScheduledRun) -> HookResult {
            let job = FixedDigestJob {
                scheduled_for: run.scheduled_for,
                coalesced: run.coalesced.len(),
                output: self.output.clone(),
            };
            self.queue
                .enqueue_serialized(job)
                .map_err(|error| Box::new(error) as iron_schedule::HookError)
        }
    }

    let t0 = at(2026, 1, 1, 0, 0, 1);
    let t1 = at(2026, 1, 2, 0, 0, 0);

    {
        let adapter = FileAdapter::open(&queue_path).unwrap();
        adapter.register::<FixedDigestJob>();
        let queue = Queue::new(adapter);
        let mut scheduler = Scheduler::open(&state_path).unwrap();
        scheduler
            .add_job_hook(
                "digest",
                "@daily",
                TimeZone::utc(),
                MissedRun::RunOnce,
                Arc::new(PathHook {
                    queue: queue.clone(),
                    output: output_text.clone(),
                }),
            )
            .unwrap();

        let seed = scheduler.tick(t0).unwrap();
        assert!(seed.is_empty());
        assert_eq!(scheduler.job_state("digest").unwrap().next_run, Some(t1));

        let report = scheduler.tick(t1).unwrap();
        assert_eq!(report.jobs[0].runs.len(), 1);
        assert!(report.jobs[0].runs[0].is_success());
        assert_eq!(queue.len("digests"), 1);
        assert_eq!(queue.len("default"), 0);
    }

    // A new process opens the same files with no scheduler: the saved job is
    // still there and runs once.
    {
        let adapter = FileAdapter::open(&queue_path).unwrap();
        adapter.register::<FixedDigestJob>();
        let queue = Queue::new(adapter);
        assert_eq!(queue.len("digests"), 1, "job survived the restart");

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let outcome = runtime
            .block_on(queue.perform_one("digests"))
            .expect("one stored job");
        assert!(outcome.is_success());
        assert_eq!(outcome.attempts(), 1);
        assert!(queue.is_empty("digests"));
    }

    assert_eq!(fs::read_to_string(&output).unwrap(), format!("{t1}:0\n"));
}

#[test]
fn a_missed_cron_run_is_explicit_and_skip_enqueues_nothing() {
    let dir = TempDir::new("skip");
    let queue_path = dir.file("queue.json");
    let state_path = dir.file("schedule.json");

    let adapter = FileAdapter::open(&queue_path).unwrap();
    adapter.register::<DigestJob>();
    let queue = Queue::new(adapter);
    let mut scheduler = Scheduler::open(&state_path).unwrap();
    scheduler
        .add_job_hook(
            "digest",
            "@daily",
            TimeZone::utc(),
            MissedRun::Skip,
            Arc::new(ScheduledJobHook::<DigestJob>::new(queue.clone())),
        )
        .unwrap();

    let t0 = at(2026, 1, 1, 0, 0, 1);
    let seed = scheduler.tick(t0).unwrap();
    assert!(seed.is_empty());
    assert_eq!(
        scheduler.job_state("digest").unwrap().next_run,
        Some(at(2026, 1, 2, 0, 0, 0))
    );

    // Three days later: the 2 Jan and 3 Jan midnight runs were missed.
    let t3 = at(2026, 1, 3, 12, 0, 0);
    let report = scheduler.tick(t3).unwrap();
    let job = &report.jobs[0];
    assert_eq!(job.policy, MissedRun::Skip);
    assert_eq!(
        job.due,
        vec![at(2026, 1, 2, 0, 0, 0), at(2026, 1, 3, 0, 0, 0)]
    );
    assert_eq!(job.skipped, job.due);
    assert!(job.runs.is_empty());
    assert!(job.coalesced.is_empty());
    assert_eq!(job.next_run, Some(at(2026, 1, 4, 0, 0, 0)));
    assert_eq!(queue.len("digests"), 0, "skip enqueues no job");
}

#[test]
fn run_once_coalesces_missed_runs_into_one_queued_job() {
    let dir = TempDir::new("run-once");
    let queue_path = dir.file("queue.json");
    let state_path = dir.file("schedule.json");
    let output = dir.file("digest.txt");
    let output_text = output.display().to_string();

    struct OutputHook {
        queue: Queue,
        output: String,
    }
    impl JobHook for OutputHook {
        fn run(&self, run: ScheduledRun) -> HookResult {
            let job = FixedDigestJob {
                scheduled_for: run.scheduled_for,
                coalesced: run.coalesced.len(),
                output: self.output.clone(),
            };
            self.queue
                .enqueue_serialized(job)
                .map_err(|error| Box::new(error) as HookError)
        }
    }

    let adapter = FileAdapter::open(&queue_path).unwrap();
    adapter.register::<FixedDigestJob>();
    let queue = Queue::new(adapter);
    let mut scheduler = Scheduler::open(&state_path).unwrap();
    scheduler
        .add_job_hook(
            "digest",
            "@daily",
            TimeZone::utc(),
            MissedRun::RunOnce,
            Arc::new(OutputHook {
                queue: queue.clone(),
                output: output_text.clone(),
            }),
        )
        .unwrap();

    let seed = scheduler.tick(at(2026, 1, 1, 0, 0, 1)).unwrap();
    assert!(seed.is_empty());
    assert_eq!(
        scheduler.job_state("digest").unwrap().next_run,
        Some(at(2026, 1, 2, 0, 0, 0))
    );
    let t3 = at(2026, 1, 3, 12, 0, 0);
    let report = scheduler.tick(t3).unwrap();
    let job = &report.jobs[0];
    assert_eq!(job.due.len(), 2);
    assert_eq!(job.coalesced, vec![at(2026, 1, 2, 0, 0, 0)]);
    assert_eq!(job.runs.len(), 1);
    assert_eq!(job.runs[0].scheduled_for, at(2026, 1, 3, 0, 0, 0));
    assert_eq!(job.skipped.len(), 0);
    assert!(report.jobs[0].runs[0].is_success());
    assert_eq!(queue.len("digests"), 1);

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    assert!(runtime
        .block_on(queue.perform_one("digests"))
        .unwrap()
        .is_success());
    assert_eq!(
        fs::read_to_string(&output).unwrap(),
        format!("{}:1\n", at(2026, 1, 3, 0, 0, 0))
    );
}

#[test]
fn a_non_persistent_adapter_is_reported_as_a_hook_failure() {
    let hook = ScheduledJobHook::<DigestJob>::new(Queue::new(MemoryAdapter::new()));
    let error = hook.run(run(3_600)).unwrap_err();
    assert!(
        error.to_string().contains("does not persist"),
        "unexpected error: {error}"
    );
}

#[test]
fn scheduler_reports_hook_failure_and_keeps_the_occurrence_due_for_retry() {
    let dir = TempDir::new("failure");
    let state_path = dir.file("schedule.json");
    let queue = Queue::new(MemoryAdapter::new());
    let mut scheduler = Scheduler::open(&state_path).unwrap();
    scheduler
        .add_job_hook(
            "digest",
            "@daily",
            TimeZone::utc(),
            MissedRun::RunAll,
            Arc::new(ScheduledJobHook::<FixedDigestJob>::new(queue)),
        )
        .unwrap();

    // Seed and then land on the exact next occurrence so the hook runs.
    let t1 = at(2026, 1, 2, 0, 0, 0);
    let report = scheduler.tick(t1).unwrap();
    let job = &report.jobs[0];
    assert_eq!(job.runs.len(), 1);
    assert!(!job.runs[0].is_success());
    assert!(job.runs[0]
        .outcome
        .message()
        .unwrap()
        .contains("does not persist"));
    assert_eq!(job.next_run, Some(t1));
    let state = scheduler.job_state("digest").unwrap();
    assert_eq!(state.next_run, Some(t1));
    assert_eq!(state.runs, 1);
    assert_eq!(state.failures, 1);

    // The next tick retries the same occurrence instead of dropping it.
    let report = scheduler.tick(t1).unwrap();
    let job = &report.jobs[0];
    assert_eq!(job.due, vec![t1]);
    assert_eq!(job.runs.len(), 1);
    assert!(!job.runs[0].is_success());
    assert_eq!(job.next_run, Some(t1));
    let state = scheduler.job_state("digest").unwrap();
    assert_eq!(state.runs, 2);
    assert_eq!(state.failures, 2);
}

#[test]
fn a_plain_scheduled_job_hook_enqueues_the_encoded_run() {
    let dir = TempDir::new("hook-clone");
    let queue_path = dir.file("queue.json");
    let adapter = FileAdapter::open(&queue_path).unwrap();
    adapter.register::<DigestJob>();
    let hook = ScheduledJobHook::<DigestJob>::new(Queue::new(adapter));
    let clone = hook.clone();
    assert_eq!(clone.queue().len("digests"), 0);

    // The direct trait method works without a scheduler and writes the
    // scheduled occurrence and coalesced count into the stored payload.
    let mut run = run(60);
    run.coalesced = vec![30];
    hook.run(run).unwrap();
    assert_eq!(clone.queue().len("digests"), 1);

    let stored: Value = serde_json::from_str(&fs::read_to_string(&queue_path).unwrap()).unwrap();
    let job = &stored["jobs"][0];
    assert_eq!(job["kind"], json!("digest"));
    assert_eq!(job["queue"], json!("digests"));
    assert_eq!(job["payload"]["scheduled_for"], json!(60));
    assert_eq!(job["payload"]["coalesced"], json!(1));
}
