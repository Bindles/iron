//! The scheduler: registered jobs, a deterministic `tick`, missed-run policy,
//! persistent cursors and optional one-leader gating.
//!
//! ## Lifecycle
//!
//! 1. Open a scheduler with [`Scheduler::open`]. The state file is read if it
//!    exists; a missing file starts empty.
//! 2. Register jobs with [`Scheduler::add_job`] or
//!    [`Scheduler::add_job_hook`]. Each job has a cron schedule, a time zone,
//!    a [`MissedRun`] policy and a [`JobHook`].
//! 3. Call [`Scheduler::tick`] with the current epoch second. The scheduler
//!    finds due occurrences, applies the policy, calls hooks, updates cursors
//!    and saves the state file when anything changed.
//!
//! The first tick for a job seeds its cursor from the next occurrence at or
//! after `now`; history before a job was first registered is not treated as
//! missed. Later ticks use the persisted cursor, so a restart does not repeat
//! an occurrence that was already handled.
//!
//! ## Hook contract and failure semantics
//!
//! A hook is a synchronous trigger. It should enqueue a durable job (for
//! example on an `iron-jobs` queue) when the work must survive a crash. A hook
//! returns `Ok(())` or an error. A returned error is recorded as
//! [`RunOutcome::Failed`] in the tick report and increments the job's
//! `failures` and `runs` counters. The failed occurrence stays at the cursor
//! and is retried on the next tick; a `RunAll` batch stops at the first
//! failure, so later due occurrences remain due for the next tick. Other jobs
//! in the same tick still run. A hook that keeps failing therefore keeps its
//! occurrence due until it succeeds or an operator changes the state; durable
//! retry limits belong to the job queue or to the hook itself. A hook should
//! not panic: a panic unwinds through the tick before state is saved, so that
//! occurrence may run again later.
//!
//! The scheduler triggers work; it is not itself a durable job queue. If the
//! process crashes after a hook ran but before the state file was replaced, the
//! next leader or restart can run that occurrence again: triggers are
//! at-least-once across a crash. Saving state uses a temporary file and an
//! atomic rename.
//!
//! ## Leader gating
//!
//! Without a leader lease, [`Scheduler::tick`] runs jobs directly; use that for
//! a single scheduler instance. With [`Scheduler::with_leader`], each tick
//! acquires or renews a [`LeaderLease`](crate::LeaderLease):
//!
//! * The leader renews its lease, reloads the state file when it has just
//!   acquired leadership (picking up the previous leader's cursors), and runs
//!   due jobs.
//! * A non-leader returns a report with [`Leadership::NotLeader`] and an empty
//!   job list. It does not call hooks or write state.
//! * A renewal error propagates; no hooks run on that tick.
//! * The scheduler renews and checks the lease before every hook call and
//!   again before saving state. If the lease expired or was taken over during
//!   a hook, the tick returns [`ScheduleError::Lease`] and does not save.
//!
//! The scheduler's `with_leader` TTL must be longer than the interval between
//! ticks, or the lease expires between ticks and another scheduler can take
//! over. By default the lease uses the `now` passed to [`Scheduler::tick`].
//! Configure [`Scheduler::with_lease_clock`] when hooks can run longer than
//! the TTL or when `tick` receives a simulated time. A non-leader's in-memory
//! cursor can be stale until it acquires leadership, at which point it reloads
//! the file before planning.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::cron::Schedule;
use crate::error::ScheduleError;
use crate::lease::{LeaderLease, LeaseGuard};
use crate::state::{self, JobState, StateFile};
use crate::timezone::TimeZone;

/// Maximum number of due occurrences one job may accumulate in a single tick.
///
/// The cap protects the scheduler from an unbounded catch-up loop if the
/// clock jumps far ahead or a state file is stale. When a job has more due
/// occurrences than this, [`Scheduler::tick`] returns
/// [`ScheduleError::State`] before running any hook in that tick.
pub const MAX_DUE_PER_TICK: usize = 100_000;

/// The boxed error type a [`JobHook`] returns.
pub type HookError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// The result type of a [`JobHook`].
pub type HookResult = Result<(), HookError>;

/// The context passed to a job hook for one invocation.
///
/// `scheduled_for` is the occurrence timestamp the run is for (for `RunOnce`,
/// the latest due occurrence), `ran_at` is the tick's `now`, and `coalesced`
/// lists older occurrences folded into this call by the `RunOnce` policy.
///
/// ```
/// use iron_schedule::ScheduledRun;
///
/// let run = ScheduledRun {
///     job: "report".to_string(),
///     schedule: "0 2 * * *".to_string(),
///     timezone: "UTC".to_string(),
///     scheduled_for: 1_000,
///     ran_at: 1_005,
///     coalesced: vec![500],
/// };
/// assert_eq!(run.job, "report");
/// assert_eq!(run.coalesced, vec![500]);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledRun {
    /// The registered job name.
    pub job: String,
    /// The cron expression of the job.
    pub schedule: String,
    /// The time-zone label of the job.
    pub timezone: String,
    /// The scheduled occurrence timestamp this call is for, in epoch seconds.
    pub scheduled_for: i64,
    /// The tick time at which the hook was called, in epoch seconds.
    pub ran_at: i64,
    /// Older due occurrences folded into this call, oldest first.
    pub coalesced: Vec<i64>,
}

/// The function a scheduler calls to trigger a job.
///
/// Implement it for a struct, or pass a closure `Fn(ScheduledRun) -> HookResult`
/// to [`Scheduler::add_job`]. Hooks are `Send + Sync` because the scheduler may
/// be shared or moved across threads; `run` takes `&self`, so mutable state
/// inside a hook needs a mutex, atomic or channel.
///
/// A hook should not panic. A panic unwinds through [`Scheduler::tick`]
/// before state is saved, so that occurrence can run again later.
///
/// ```
/// use std::sync::atomic::{AtomicUsize, Ordering};
/// use std::sync::Arc;
///
/// use iron_schedule::{HookResult, JobHook, ScheduledRun};
///
/// struct Count(Arc<AtomicUsize>);
///
/// impl JobHook for Count {
///     fn run(&self, run: ScheduledRun) -> HookResult {
///         assert!(!run.job.is_empty());
///         self.0.fetch_add(1, Ordering::SeqCst);
///         Ok(())
///     }
/// }
///
/// let count = Arc::new(AtomicUsize::new(0));
/// let hook = Count(count.clone());
/// hook.run(ScheduledRun {
///     job: "report".to_string(),
///     schedule: "@hourly".to_string(),
///     timezone: "UTC".to_string(),
///     scheduled_for: 0,
///     ran_at: 0,
///     coalesced: vec![],
/// })
/// .unwrap();
/// assert_eq!(count.load(Ordering::SeqCst), 1);
/// ```
pub trait JobHook: Send + Sync {
    /// Trigger the job for one occurrence or coalesced batch.
    ///
    /// An error is reported in the tick report and counted as a failure. The
    /// failed occurrence stays at the cursor and is retried on the next tick;
    /// a `RunAll` batch stops at the first failure, but other jobs still run.
    fn run(&self, run: ScheduledRun) -> HookResult;
}

impl<F> JobHook for F
where
    F: Fn(ScheduledRun) -> HookResult + Send + Sync,
{
    fn run(&self, run: ScheduledRun) -> HookResult {
        self(run)
    }
}

/// What to do when a tick finds scheduled occurrences in the past.
///
/// A due occurrence whose timestamp equals `now` is on time and always runs,
/// even under `Skip`. The policy acts on occurrences strictly before `now`.
/// The default is `RunOnce`.
///
/// ```
/// use iron_schedule::MissedRun;
///
/// assert_eq!(MissedRun::default(), MissedRun::RunOnce);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissedRun {
    /// Skip every occurrence strictly before `now` and wait for the next
    /// scheduled time. An occurrence exactly at `now` still runs.
    Skip,
    /// Call the hook once for the whole due batch, using the latest due
    /// occurrence as `scheduled_for`. Older occurrences are listed in
    /// `coalesced` and counted, never silently dropped.
    #[default]
    RunOnce,
    /// Call the hook once per due occurrence, oldest first. A failed call
    /// stops the batch; the failed occurrence stays at the cursor and later
    /// due occurrences remain due for the next tick.
    RunAll,
}

/// Whether a leader-gated tick held leadership, and who held it otherwise.
///
/// Present in [`TickReport::leadership`] only when the scheduler was built with
/// [`Scheduler::with_leader`].
///
/// ```
/// use iron_schedule::Leadership;
///
/// let leader = Leadership::Leader {
///     owner: "worker-a".to_string(),
///     fencing_token: 1,
///     expires_at: 1_030,
/// };
/// assert!(matches!(leader, Leadership::Leader { fencing_token: 1, .. }));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Leadership {
    /// This scheduler is the leader for this tick.
    Leader {
        /// The configured owner string.
        owner: String,
        /// The fencing token of the current lease acquisition.
        fencing_token: u64,
        /// The lease expiry after this tick's acquisition or renewal.
        expires_at: i64,
    },
    /// Another scheduler holds an unexpired lease. No job ran.
    NotLeader {
        /// The active holder's owner, if it could be read.
        holder: Option<String>,
        /// The active holder's expiry, if it could be read.
        expires_at: Option<i64>,
    },
}

/// The outcome of one hook invocation.
///
/// ```
/// use iron_schedule::RunOutcome;
///
/// assert!(RunOutcome::Succeeded.is_success());
/// let failed = RunOutcome::Failed { message: "queue is down".to_string() };
/// assert!(!failed.is_success());
/// assert_eq!(failed.message(), Some("queue is down"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunOutcome {
    /// The hook returned `Ok(())`.
    Succeeded,
    /// The hook returned an error; the text is kept for the report.
    Failed {
        /// The hook error's display text.
        message: String,
    },
}

impl RunOutcome {
    /// True for [`RunOutcome::Succeeded`].
    pub fn is_success(&self) -> bool {
        matches!(self, RunOutcome::Succeeded)
    }

    /// The error message for a failed run, or `None` for a success.
    pub fn message(&self) -> Option<&str> {
        match self {
            RunOutcome::Succeeded => None,
            RunOutcome::Failed { message } => Some(message),
        }
    }
}

/// One hook invocation recorded in a [`JobTickReport`].
///
/// ```
/// use iron_schedule::{JobRun, RunOutcome};
///
/// let run = JobRun {
///     scheduled_for: 3_600,
///     ran_at: 3_605,
///     outcome: RunOutcome::Succeeded,
/// };
/// assert!(run.is_success());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRun {
    /// The scheduled occurrence this call is for.
    pub scheduled_for: i64,
    /// The tick time at which the call was made.
    pub ran_at: i64,
    /// Whether the hook succeeded or failed.
    pub outcome: RunOutcome,
}

impl JobRun {
    /// True when the hook returned `Ok(())`.
    pub fn is_success(&self) -> bool {
        self.outcome.is_success()
    }
}

/// What happened to one job during a tick.
///
/// `due` lists every occurrence considered in this tick, oldest first. Every
/// entry in `due` appears in exactly one of: `runs` (its `scheduled_for` or a
/// coalesced batch), `skipped`, or `coalesced`. Under `RunAll`, a failed hook
/// stops the batch: `due` ends at the failed occurrence and later due
/// occurrences are left for the next tick.
///
/// ```
/// use iron_schedule::{JobTickReport, MissedRun};
///
/// let report = JobTickReport {
///     job: "report".to_string(),
///     policy: MissedRun::RunOnce,
///     due: vec![3_600, 7_200],
///     runs: vec![],
///     skipped: vec![],
///     coalesced: vec![3_600],
///     next_run: Some(10_800),
/// };
/// assert_eq!(report.due.len(), 2);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobTickReport {
    /// The job name.
    pub job: String,
    /// The policy that was applied to this batch.
    pub policy: MissedRun,
    /// Due occurrences considered for this job, oldest first.
    pub due: Vec<i64>,
    /// Hook invocations, in call order.
    pub runs: Vec<JobRun>,
    /// Occurrences that were not passed to the hook (the `Skip` policy).
    pub skipped: Vec<i64>,
    /// Older occurrences folded into a single hook call (the `RunOnce` policy).
    pub coalesced: Vec<i64>,
    /// The cursor after handling this batch, or `None` if the schedule is
    /// exhausted.
    pub next_run: Option<i64>,
}

/// The result of one [`Scheduler::tick`] call.
///
/// `jobs` contains one entry for each registered job that had at least one due
/// occurrence in this tick. A tick with no due work has an empty `jobs` list.
/// A non-leader tick also has an empty `jobs` list, with
/// [`Leadership::NotLeader`] in `leadership`.
///
/// ```
/// use iron_schedule::TickReport;
///
/// let report = TickReport { now: 1_000, leadership: None, jobs: vec![] };
/// assert!(report.is_empty());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickReport {
    /// The tick time, in epoch seconds.
    pub now: i64,
    /// Leadership state when leader gating is configured; `None` otherwise.
    pub leadership: Option<Leadership>,
    /// Per-job reports for jobs that had due occurrences.
    pub jobs: Vec<JobTickReport>,
}

impl TickReport {
    /// True when no job had due work in this tick.
    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }
}

struct RegisteredJob {
    schedule: Schedule,
    timezone: TimeZone,
    missed: MissedRun,
    hook: Arc<dyn JobHook>,
}

struct LeaderConfig {
    lease: LeaderLease,
    owner: String,
    ttl_secs: i64,
    held: Option<LeaseGuard>,
}

struct LeadershipCheck {
    report: Option<Leadership>,
    newly_acquired: bool,
}

struct PlannedJob {
    name: String,
    schedule_source: String,
    timezone_name: String,
    timezone_fingerprint: String,
    policy: MissedRun,
    due: Vec<i64>,
    next_run: Option<i64>,
    seeded: bool,
}

/// A scheduler for registered jobs, backed by one JSON state file.
///
/// The scheduler does not spawn threads or timers. An application (or a
/// caller's async loop) calls [`Scheduler::tick`] at the chosen cadence with
/// the current epoch second. That makes ticks deterministic in tests and keeps
/// the runtime policy explicit.
///
/// ```
/// use std::fs;
/// use std::sync::atomic::{AtomicUsize, Ordering};
/// use std::sync::Arc;
///
/// use iron_schedule::{CivilDateTime, MissedRun, Scheduler, TimeZone};
///
/// # fn main() -> Result<(), iron_schedule::ScheduleError> {
/// let dir = std::env::temp_dir().join(format!(
///     "iron-schedule-scheduler-doc-{}-basic",
///     std::process::id()
/// ));
/// let _ = fs::remove_dir_all(&dir);
/// let scheduler = Scheduler::open(dir.join("schedule.json"))?;
/// let mut scheduler = scheduler;
/// let runs = Arc::new(AtomicUsize::new(0));
/// let hook_runs = runs.clone();
/// scheduler.add_job(
///     "hourly-report",
///     "0 * * * *",
///     TimeZone::utc(),
///     MissedRun::RunOnce,
///     move |run| {
///         assert_eq!(run.job, "hourly-report");
///         hook_runs.fetch_add(1, Ordering::SeqCst);
///         Ok(())
///     },
/// )?;
///
/// let start = CivilDateTime::new(2026, 1, 1, 0, 0, 0).unwrap().to_epoch_seconds();
/// let report = scheduler.tick(start)?;
/// assert_eq!(report.jobs.len(), 1);
/// assert_eq!(report.jobs[0].runs.len(), 1);
/// assert!(report.jobs[0].runs[0].is_success());
/// assert_eq!(runs.load(Ordering::SeqCst), 1);
///
/// // A second tick at the same instant has nothing due and does not repeat.
/// assert!(scheduler.tick(start)?.is_empty());
/// assert_eq!(runs.load(Ordering::SeqCst), 1);
///
/// // One hour later the next occurrence fires.
/// scheduler.tick(start + 3_600)?;
/// assert_eq!(runs.load(Ordering::SeqCst), 2);
///
/// // After a restart with the same state, the handled occurrence is not
/// // repeated.
/// drop(scheduler);
/// let mut reopened = Scheduler::open(dir.join("schedule.json"))?;
/// reopened.add_job(
///     "hourly-report",
///     "0 * * * *",
///     TimeZone::utc(),
///     MissedRun::RunOnce,
///     |_| Ok(()),
/// )?;
/// assert!(reopened.tick(start + 3_600)?.is_empty());
/// let _ = fs::remove_dir_all(dir);
/// # Ok(())
/// # }
/// ```
pub struct Scheduler {
    state_path: PathBuf,
    jobs: BTreeMap<String, RegisteredJob>,
    state: StateFile,
    leader: Option<LeaderConfig>,
    lease_clock: Option<Arc<dyn Fn() -> i64 + Send + Sync>>,
}

impl fmt::Debug for Scheduler {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Scheduler")
            .field("state_path", &self.state_path)
            .field("jobs", &self.jobs.keys().collect::<Vec<_>>())
            .field("has_leader", &self.leader.is_some())
            .field("has_lease_clock", &self.lease_clock.is_some())
            .field(
                "holding_leadership",
                &self.leader.as_ref().is_some_and(|c| c.held.is_some()),
            )
            .finish()
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        if let Some(config) = &mut self.leader {
            if let Some(guard) = config.held.take() {
                // A best-effort release on graceful drop makes the lease
                // available immediately; the expiry covers a crash.
                let _ = guard.release();
            }
        }
    }
}

impl Scheduler {
    /// Open a scheduler using `state_path` for its persisted cursors.
    ///
    /// A missing state file starts with empty state. An existing file is
    /// validated: corrupt JSON, unknown fields, invalid counters or an
    /// unsupported format version return [`ScheduleError::State`]. The
    /// directory and file are not created until a tick needs to save state.
    ///
    /// ```
    /// use iron_schedule::Scheduler;
    ///
    /// # fn main() -> Result<(), iron_schedule::ScheduleError> {
    /// let dir = std::env::temp_dir().join(format!(
    ///     "iron-schedule-scheduler-doc-{}-open",
    ///     std::process::id()
    /// ));
    /// let _ = std::fs::remove_dir_all(&dir);
    /// let scheduler = Scheduler::open(dir.join("schedule.json"))?;
    /// assert!(!dir.join("schedule.json").exists());
    /// drop(scheduler);
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn open(state_path: impl Into<PathBuf>) -> Result<Scheduler, ScheduleError> {
        let state_path = state_path.into();
        if state_path.as_os_str().is_empty() {
            return Err(ScheduleError::State(
                "state file path must not be empty".to_string(),
            ));
        }
        let state = state::load(&state_path)?;
        Ok(Scheduler {
            state_path,
            jobs: BTreeMap::new(),
            state,
            leader: None,
            lease_clock: None,
        })
    }

    /// Use `clock` as the time source for leader lease renewal and checks.
    ///
    /// By default the lease uses the `now` passed to [`Scheduler::tick`]. Set a
    /// clock that reads the current epoch second when hooks can run longer
    /// than the leader TTL, so the scheduler renews before each hook and
    /// detects a lost lease before saving state. The clock is also useful in
    /// tests that simulate a slow hook.
    ///
    /// ```
    /// use std::sync::atomic::{AtomicI64, Ordering};
    /// use std::sync::Arc;
    ///
    /// use iron_schedule::{LeaderLease, Scheduler};
    ///
    /// # fn main() -> Result<(), iron_schedule::ScheduleError> {
    /// let dir = std::env::temp_dir().join(format!(
    ///     "iron-schedule-scheduler-doc-{}-lease-clock",
    ///     std::process::id()
    /// ));
    /// let _ = std::fs::remove_dir_all(&dir);
    /// let lease = LeaderLease::open(dir.join("leader.json"), "scheduler")?;
    /// let clock = Arc::new(AtomicI64::new(1_000));
    /// let clock_handle = clock.clone();
    /// let scheduler = Scheduler::open(dir.join("schedule.json"))?
    ///     .with_leader(lease, "worker-a", 30)?
    ///     .with_lease_clock(move || clock_handle.load(Ordering::SeqCst));
    /// drop(scheduler);
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn with_lease_clock<F>(mut self, clock: F) -> Scheduler
    where
        F: Fn() -> i64 + Send + Sync + 'static,
    {
        self.lease_clock = Some(Arc::new(clock));
        self
    }

    fn lease_now(&self, fallback: i64) -> i64 {
        self.lease_clock.as_ref().map_or(fallback, |clock| clock())
    }

    /// Configure one-leader gating for this scheduler.
    ///
    /// The scheduler uses `lease` for a lease named by the lease handle. Each
    /// tick tries to acquire it for `owner` with `ttl_secs`, or renews it while
    /// held. A non-leader tick runs no hooks and writes no state. Make
    /// `ttl_secs` longer than the interval between ticks.
    ///
    /// This consumes and returns the scheduler so it can be chained after
    /// [`Scheduler::open`]. Calling it when a leader is already configured is
    /// an error.
    ///
    /// ```
    /// use iron_schedule::{LeaderLease, Scheduler};
    ///
    /// # fn main() -> Result<(), iron_schedule::ScheduleError> {
    /// let dir = std::env::temp_dir().join(format!(
    ///     "iron-schedule-scheduler-doc-{}-leader",
    ///     std::process::id()
    /// ));
    /// let _ = std::fs::remove_dir_all(&dir);
    /// let lease = LeaderLease::open(dir.join("leader.json"), "scheduler")?;
    /// let scheduler = Scheduler::open(dir.join("schedule.json"))?
    ///     .with_leader(lease, "worker-a", 30)?;
    /// drop(scheduler);
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn with_leader(
        mut self,
        lease: LeaderLease,
        owner: impl Into<String>,
        ttl_secs: i64,
    ) -> Result<Scheduler, ScheduleError> {
        if self.leader.is_some() {
            return Err(ScheduleError::State(
                "scheduler already has a leader lease configured".to_string(),
            ));
        }
        let owner = owner.into();
        if owner.trim().is_empty() {
            return Err(ScheduleError::Lease(
                "leader owner must not be empty".to_string(),
            ));
        }
        if ttl_secs <= 0 {
            return Err(ScheduleError::Lease(format!(
                "leader TTL must be positive, got {ttl_secs}"
            )));
        }
        self.leader = Some(LeaderConfig {
            lease,
            owner,
            ttl_secs,
            held: None,
        });
        Ok(self)
    }

    /// The state file path.
    pub fn state_path(&self) -> &Path {
        &self.state_path
    }

    /// The registered job names in sorted order.
    pub fn job_names(&self) -> impl Iterator<Item = &str> {
        self.jobs.keys().map(String::as_str)
    }

    /// A snapshot of a job's persisted cursor and counters.
    ///
    /// Returns `None` before the job has been seeded by its first tick, or for
    /// a name that has never been registered.
    pub fn job_state(&self, name: &str) -> Option<&JobState> {
        self.state.jobs.get(name)
    }

    /// Register a job with a closure hook.
    ///
    /// The name must be non-empty and not already registered. The expression is
    /// parsed now; a malformed cron expression is a [`ScheduleError::Cron`].
    /// Registration does not write the state file; the first tick seeds the
    /// cursor and saves.
    ///
    /// ```
    /// use iron_schedule::{MissedRun, Scheduler, TimeZone};
    ///
    /// # fn main() -> Result<(), iron_schedule::ScheduleError> {
    /// let dir = std::env::temp_dir().join(format!(
    ///     "iron-schedule-scheduler-doc-{}-add",
    ///     std::process::id()
    /// ));
    /// let _ = std::fs::remove_dir_all(&dir);
    /// let mut scheduler = Scheduler::open(dir.join("schedule.json"))?;
    /// scheduler.add_job(
    ///     "nightly",
    ///     "0 2 * * *",
    ///     TimeZone::utc(),
    ///     MissedRun::RunOnce,
    ///     |_run| Ok(()),
    /// )?;
    /// assert!(scheduler.add_job("nightly", "@daily", TimeZone::utc(), MissedRun::Skip, |_| Ok(())).is_err());
    /// assert!(scheduler.add_job("bad", "not cron", TimeZone::utc(), MissedRun::Skip, |_| Ok(())).is_err());
    /// drop(scheduler);
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn add_job<F>(
        &mut self,
        name: impl Into<String>,
        expression: impl AsRef<str>,
        timezone: TimeZone,
        missed: MissedRun,
        hook: F,
    ) -> Result<(), ScheduleError>
    where
        F: Fn(ScheduledRun) -> HookResult + Send + Sync + 'static,
    {
        self.add_job_hook(name, expression, timezone, missed, Arc::new(hook))
    }

    /// Register a job with a shared [`JobHook`] trait object.
    ///
    /// This is the same as [`Scheduler::add_job`] for a hook that is already a
    /// trait object, such as one shared by several jobs.
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use iron_schedule::{HookResult, JobHook, MissedRun, ScheduledRun, Scheduler, TimeZone};
    ///
    /// struct Ignore;
    /// impl JobHook for Ignore {
    ///     fn run(&self, _run: ScheduledRun) -> HookResult { Ok(()) }
    /// }
    ///
    /// # fn main() -> Result<(), iron_schedule::ScheduleError> {
    /// let dir = std::env::temp_dir().join(format!(
    ///     "iron-schedule-scheduler-doc-{}-add-hook",
    ///     std::process::id()
    /// ));
    /// let _ = std::fs::remove_dir_all(&dir);
    /// let mut scheduler = Scheduler::open(dir.join("schedule.json"))?;
    /// let hook: Arc<dyn JobHook> = Arc::new(Ignore);
    /// scheduler.add_job_hook("nightly", "@daily", TimeZone::utc(), MissedRun::Skip, hook)?;
    /// assert!(scheduler.job_state("nightly").is_none(), "not seeded before the first tick");
    /// drop(scheduler);
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn add_job_hook(
        &mut self,
        name: impl Into<String>,
        expression: impl AsRef<str>,
        timezone: TimeZone,
        missed: MissedRun,
        hook: Arc<dyn JobHook>,
    ) -> Result<(), ScheduleError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(ScheduleError::State(
                "job name must not be empty".to_string(),
            ));
        }
        if self.jobs.contains_key(&name) {
            return Err(ScheduleError::State(format!(
                "job `{name}` is already registered"
            )));
        }
        let schedule = Schedule::parse(expression.as_ref())?;
        self.jobs.insert(
            name,
            RegisteredJob {
                schedule,
                timezone,
                missed,
                hook,
            },
        );
        Ok(())
    }

    /// Release held leadership immediately, if any.
    ///
    /// Returns an error if the lease was already lost and could not be
    /// released. Dropping the scheduler also attempts a best-effort release.
    pub fn release_leadership(&mut self) -> Result<(), ScheduleError> {
        if let Some(config) = &mut self.leader {
            if let Some(guard) = config.held.take() {
                guard.release()?;
            }
        }
        Ok(())
    }

    /// Run one deterministic tick at `now` (epoch seconds).
    ///
    /// See the module documentation for cursor seeding, missed-run policy,
    /// hook failure semantics and leader gating. The method is synchronous;
    /// hooks should enqueue work rather than block for a long time. A hook
    /// that panics unwinds before state is saved, so the occurrence may run
    /// again later.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use std::sync::Mutex;
    ///
    /// use iron_schedule::{CivilDateTime, MissedRun, Scheduler, TimeZone};
    ///
    /// # fn main() -> Result<(), iron_schedule::ScheduleError> {
    /// let dir = std::env::temp_dir().join(format!(
    ///     "iron-schedule-scheduler-doc-{}-runonce",
    ///     std::process::id()
    /// ));
    /// let _ = std::fs::remove_dir_all(&dir);
    /// let scheduler = Scheduler::open(dir.join("schedule.json"))?;
    /// let calls = Arc::new(Mutex::new(Vec::new()));
    /// let hook_calls = calls.clone();
    /// let mut scheduler = scheduler;
    /// scheduler.add_job(
    ///     "hourly",
    ///     "0 * * * *",
    ///     TimeZone::utc(),
    ///     MissedRun::RunOnce,
    ///     move |run| {
    ///         hook_calls.lock().unwrap().push(run);
    ///         Ok(())
    ///     },
    /// )?;
    ///
    /// let zero = CivilDateTime::new(2026, 1, 1, 0, 0, 0).unwrap().to_epoch_seconds();
    /// scheduler.tick(zero)?;
    /// // Advance to 03:10 without ticking in between: three occurrences
    /// // (01:00, 02:00, 03:00) are due. RunOnce calls the hook once for the
    /// // latest and reports the two older ones as coalesced.
    /// let report = scheduler.tick(zero + 3 * 3600 + 600)?;
    /// let job = &report.jobs[0];
    /// assert_eq!(job.due.len(), 3);
    /// assert_eq!(job.runs.len(), 1);
    /// assert_eq!(job.coalesced, vec![zero + 3_600, zero + 7_200]);
    /// assert_eq!(job.runs[0].scheduled_for, zero + 10_800);
    /// assert_eq!(calls.lock().unwrap().len(), 2);
    /// drop(scheduler);
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn tick(&mut self, now: i64) -> Result<TickReport, ScheduleError> {
        let lease_now = self.lease_now(now);
        let check = self.check_leadership(lease_now)?;
        if check.newly_acquired {
            if let Err(error) = self.reload_state() {
                if let Some(config) = &mut self.leader {
                    if let Some(guard) = config.held.take() {
                        let _ = guard.release();
                    }
                }
                return Err(error);
            }
        }
        let leadership = check.report;
        if matches!(leadership, Some(Leadership::NotLeader { .. })) {
            return Ok(TickReport {
                now,
                leadership,
                jobs: Vec::new(),
            });
        }

        // Plan every job before running any hook so a malformed state or a
        // backlog error cannot leave half a tick executed.
        let plans = self.plan_tick(now)?;
        let mut reports = Vec::new();
        let mut changed = false;

        for plan in plans {
            let hook = Arc::clone(
                &self
                    .jobs
                    .get(&plan.name)
                    .expect("planned jobs come from the job registry")
                    .hook,
            );
            let job_name = plan.name;
            let policy = plan.policy;
            let mut due = plan.due;
            let schedule_source = plan.schedule_source;
            let timezone_name = plan.timezone_name;
            let timezone_fingerprint = plan.timezone_fingerprint;
            let mut effective_next_run = plan.next_run;

            let mut runs = Vec::new();
            let mut skipped = Vec::new();
            let mut coalesced = Vec::new();
            let mut last_run = None;
            let mut run_count = 0_u64;
            let mut failure_count = 0_u64;
            let mut skipped_count = 0_u64;
            let mut coalesced_count = 0_u64;

            if !due.is_empty() {
                match policy {
                    MissedRun::Skip => {
                        let on_time = if due.last().copied() == Some(now) {
                            due.last().copied()
                        } else {
                            None
                        };
                        let skip_until = if on_time.is_some() {
                            due.len().saturating_sub(1)
                        } else {
                            due.len()
                        };
                        skipped.extend_from_slice(&due[..skip_until]);
                        skipped_count = skipped.len() as u64;
                        if let Some(scheduled_for) = on_time {
                            self.ensure_leadership(self.lease_now(now))?;
                            let outcome = invoke_hook(
                                &hook,
                                &job_name,
                                &schedule_source,
                                &timezone_name,
                                scheduled_for,
                                now,
                                Vec::new(),
                            );
                            if !outcome.is_success() {
                                failure_count += 1;
                                effective_next_run = Some(scheduled_for);
                            }
                            run_count += 1;
                            last_run = Some(scheduled_for);
                            runs.push(JobRun {
                                scheduled_for,
                                ran_at: now,
                                outcome,
                            });
                        }
                    }
                    MissedRun::RunOnce => {
                        let (last, older) = due.split_last().expect("due is non-empty");
                        coalesced.extend_from_slice(older);
                        coalesced_count = coalesced.len() as u64;
                        let scheduled_for = *last;
                        self.ensure_leadership(self.lease_now(now))?;
                        let outcome = invoke_hook(
                            &hook,
                            &job_name,
                            &schedule_source,
                            &timezone_name,
                            scheduled_for,
                            now,
                            older.to_vec(),
                        );
                        if !outcome.is_success() {
                            failure_count += 1;
                            effective_next_run = due.first().copied();
                        }
                        run_count += 1;
                        last_run = Some(scheduled_for);
                        runs.push(JobRun {
                            scheduled_for,
                            ran_at: now,
                            outcome,
                        });
                    }
                    MissedRun::RunAll => {
                        let mut processed = Vec::with_capacity(due.len());
                        for scheduled_for in due.iter().copied() {
                            self.ensure_leadership(self.lease_now(now))?;
                            let outcome = invoke_hook(
                                &hook,
                                &job_name,
                                &schedule_source,
                                &timezone_name,
                                scheduled_for,
                                now,
                                Vec::new(),
                            );
                            let success = outcome.is_success();
                            if !success {
                                failure_count += 1;
                            }
                            run_count += 1;
                            last_run = Some(scheduled_for);
                            runs.push(JobRun {
                                scheduled_for,
                                ran_at: now,
                                outcome,
                            });
                            processed.push(scheduled_for);
                            if !success {
                                effective_next_run = Some(scheduled_for);
                                break;
                            }
                        }
                        due = processed;
                    }
                }
            }

            let is_new = !self.state.jobs.contains_key(&job_name);
            let entry = self.state.jobs.entry(job_name.clone()).or_insert_with(|| {
                JobState::empty(
                    schedule_source.clone(),
                    timezone_name.clone(),
                    timezone_fingerprint.clone(),
                )
            });
            let mut state_changed = is_new;
            if plan.seeded || !due.is_empty() {
                if entry.schedule != schedule_source {
                    entry.schedule = schedule_source.clone();
                    state_changed = true;
                }
                if entry.timezone != timezone_name {
                    entry.timezone = timezone_name.clone();
                    state_changed = true;
                }
                if entry.timezone_fingerprint != timezone_fingerprint {
                    entry.timezone_fingerprint = timezone_fingerprint.clone();
                    state_changed = true;
                }
                if entry.next_run != effective_next_run {
                    entry.next_run = effective_next_run;
                    state_changed = true;
                }
            }
            if run_count > 0 {
                entry.runs = entry.runs.saturating_add(run_count);
                entry.failures = entry.failures.saturating_add(failure_count);
                entry.last_run = last_run;
                state_changed = true;
            }
            if skipped_count > 0 {
                entry.skipped = entry.skipped.saturating_add(skipped_count);
                state_changed = true;
            }
            if coalesced_count > 0 {
                entry.coalesced = entry.coalesced.saturating_add(coalesced_count);
                state_changed = true;
            }
            if state_changed {
                changed = true;
            }

            if !due.is_empty() {
                reports.push(JobTickReport {
                    job: job_name,
                    policy,
                    due,
                    runs,
                    skipped,
                    coalesced,
                    next_run: effective_next_run,
                });
            }
        }

        if changed {
            self.ensure_leadership(self.lease_now(now))?;
            state::save(&self.state_path, &self.state)?;
        }
        Ok(TickReport {
            now,
            leadership,
            jobs: reports,
        })
    }

    /// Renew and validate held leadership before a hook or a state save.
    fn ensure_leadership(&mut self, lease_now: i64) -> Result<(), ScheduleError> {
        let Some(config) = self.leader.as_mut() else {
            return Ok(());
        };
        let Some(mut guard) = config.held.take() else {
            return Err(ScheduleError::Lease(
                "leadership is not held for this tick".to_string(),
            ));
        };
        if !guard.is_valid_at(lease_now) {
            return Err(ScheduleError::Lease(format!(
                "leadership lease expired at {lease_now} before the tick completed"
            )));
        }
        guard.renew(config.ttl_secs, lease_now)?;
        config.held = Some(guard);
        Ok(())
    }

    /// Acquire or renew leadership and report the state for this tick.
    fn check_leadership(&mut self, now: i64) -> Result<LeadershipCheck, ScheduleError> {
        let Some(config) = self.leader.as_mut() else {
            return Ok(LeadershipCheck {
                report: None,
                newly_acquired: false,
            });
        };

        if let Some(mut guard) = config.held.take() {
            if guard.is_valid_at(now) {
                guard.renew(config.ttl_secs, now)?;
                let report = Leadership::Leader {
                    owner: guard.owner().to_string(),
                    fencing_token: guard.fencing_token(),
                    expires_at: guard.expires_at(),
                };
                config.held = Some(guard);
                return Ok(LeadershipCheck {
                    report: Some(report),
                    newly_acquired: false,
                });
            }
            // Expired guard: drop it and try to acquire a fresh lease below.
        }

        match config
            .lease
            .try_acquire(&config.owner, config.ttl_secs, now)?
        {
            Some(guard) => {
                let report = Leadership::Leader {
                    owner: guard.owner().to_string(),
                    fencing_token: guard.fencing_token(),
                    expires_at: guard.expires_at(),
                };
                config.held = Some(guard);
                Ok(LeadershipCheck {
                    report: Some(report),
                    newly_acquired: true,
                })
            }
            None => {
                let holder = config.lease.current(now)?;
                Ok(LeadershipCheck {
                    report: Some(Leadership::NotLeader {
                        holder: holder.as_ref().map(|info| info.owner.clone()),
                        expires_at: holder.as_ref().map(|info| info.expires_at),
                    }),
                    newly_acquired: false,
                })
            }
        }
    }

    /// Reload the state file after a fresh leadership acquisition so a new
    /// leader sees the previous leader's cursors.
    fn reload_state(&mut self) -> Result<(), ScheduleError> {
        self.state = state::load(&self.state_path)?;
        Ok(())
    }

    /// Compute what every job would do at `now` without changing state.
    fn plan_tick(&self, now: i64) -> Result<Vec<PlannedJob>, ScheduleError> {
        let mut plans = Vec::new();
        for (name, job) in &self.jobs {
            let schedule_source = job.schedule.expression().to_string();
            let timezone_name = job.timezone.name().to_string();
            let timezone_fingerprint = job.timezone.fingerprint();
            let existing = self.state.jobs.get(name);
            let needs_seed = match existing {
                None => true,
                Some(state) => {
                    state.schedule != schedule_source
                        || state.timezone != timezone_name
                        || state.timezone_fingerprint != timezone_fingerprint
                }
            };

            let (due, next_run, seeded) = if needs_seed {
                let seed_after = now.checked_sub(1).ok_or_else(|| {
                    ScheduleError::State(format!(
                        "tick time {now} underflows when computing the seed boundary"
                    ))
                })?;
                let first = job.schedule.next_after(seed_after, &job.timezone)?;
                match first {
                    Some(at) if at == now => {
                        let next = job.schedule.next_after(at, &job.timezone)?;
                        (vec![at], next, true)
                    }
                    Some(at) => (Vec::new(), Some(at), true),
                    None => (Vec::new(), None, true),
                }
            } else {
                let mut due = Vec::new();
                let mut next_run = None;
                if let Some(mut at) = existing.and_then(|state| state.next_run) {
                    loop {
                        if at > now {
                            next_run = Some(at);
                            break;
                        }
                        due.push(at);
                        if due.len() > MAX_DUE_PER_TICK {
                            return Err(ScheduleError::State(format!(
                                "job `{name}` has more than {MAX_DUE_PER_TICK} due occurrences at {now}; advance its state or use a coarser schedule"
                            )));
                        }
                        match job.schedule.next_after(at, &job.timezone)? {
                            Some(next) if next > at => at = next,
                            Some(next) => {
                                return Err(ScheduleError::State(format!(
                                    "schedule for job `{name}` did not advance: {next} followed {at}"
                                )));
                            }
                            None => {
                                next_run = None;
                                break;
                            }
                        }
                    }
                }
                (due, next_run, false)
            };

            if seeded || !due.is_empty() {
                plans.push(PlannedJob {
                    name: name.clone(),
                    schedule_source,
                    timezone_name,
                    timezone_fingerprint,
                    policy: job.missed,
                    due,
                    next_run,
                    seeded,
                });
            }
        }
        Ok(plans)
    }
}

fn invoke_hook(
    hook: &Arc<dyn JobHook>,
    job: &str,
    schedule: &str,
    timezone: &str,
    scheduled_for: i64,
    ran_at: i64,
    coalesced: Vec<i64>,
) -> RunOutcome {
    let run = ScheduledRun {
        job: job.to_string(),
        schedule: schedule.to_string(),
        timezone: timezone.to_string(),
        scheduled_for,
        ran_at,
        coalesced,
    };
    match hook.run(run) {
        Ok(()) => RunOutcome::Succeeded,
        Err(error) => RunOutcome::Failed {
            message: error.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::civil::CivilDateTime;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::timezone::{TransitionRule, WeekOfMonth};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "iron-schedule-scheduler-{tag}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }

        fn state_path(&self) -> PathBuf {
            self.0.join("schedule.json")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn epoch(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
        CivilDateTime::new(year, month, day, hour, minute, 0)
            .unwrap()
            .to_epoch_seconds()
    }

    fn warsaw() -> TimeZone {
        TimeZone::with_dst(
            "Europe/Warsaw",
            3600,
            7200,
            TransitionRule::new(3, WeekOfMonth::Last, 0, 2, 0).unwrap(),
            TransitionRule::new(10, WeekOfMonth::Last, 0, 3, 0).unwrap(),
        )
        .unwrap()
    }

    type Calls = Arc<Mutex<Vec<ScheduledRun>>>;

    fn recording_hook(
        calls: &Calls,
    ) -> impl Fn(ScheduledRun) -> HookResult + Send + Sync + 'static {
        let calls = Arc::clone(calls);
        move |run| {
            calls.lock().unwrap().push(run);
            Ok(())
        }
    }

    #[test]
    fn first_tick_seeds_without_historical_backlog_and_runs_exact_now() {
        let dir = TempDir::new("seed");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "hourly",
                "0 * * * *",
                TimeZone::utc(),
                MissedRun::RunAll,
                recording_hook(&calls),
            )
            .unwrap();
        assert!(scheduler.job_state("hourly").is_none());

        // Tick at 12:34: a new job must not run the previous 12 hourly slots.
        let start = epoch(2026, 1, 1, 12, 34);
        let report = scheduler.tick(start).unwrap();
        assert!(report.is_empty());
        assert!(calls.lock().unwrap().is_empty());
        let state = scheduler.job_state("hourly").unwrap();
        assert_eq!(state.next_run, Some(epoch(2026, 1, 1, 13, 0)));
        assert_eq!(state.runs, 0);
        assert!(dir.state_path().exists(), "first seed saves state");

        // A tick exactly on an occurrence runs it.
        let report = scheduler.tick(epoch(2026, 1, 1, 13, 0)).unwrap();
        assert_eq!(report.jobs.len(), 1);
        assert_eq!(report.jobs[0].due, vec![epoch(2026, 1, 1, 13, 0)]);
        assert_eq!(report.jobs[0].runs.len(), 1);
        assert!(report.jobs[0].runs[0].is_success());
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(
            scheduler.job_state("hourly").unwrap().last_run,
            Some(epoch(2026, 1, 1, 13, 0))
        );
    }

    #[test]
    fn skip_drops_missed_occurrences_but_runs_on_time_occurrence() {
        let dir = TempDir::new("skip");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "hourly",
                "0 * * * *",
                TimeZone::utc(),
                MissedRun::Skip,
                recording_hook(&calls),
            )
            .unwrap();

        let zero = epoch(2026, 1, 1, 0, 0);
        scheduler.tick(zero).unwrap();
        calls.lock().unwrap().clear();

        // 01:00, 02:00, 03:00 are strictly before 03:10: all skipped.
        let report = scheduler.tick(zero + 3 * 3600 + 600).unwrap();
        let job = &report.jobs[0];
        assert_eq!(job.due.len(), 3);
        assert!(job.runs.is_empty());
        assert_eq!(job.skipped, job.due);
        assert!(job.coalesced.is_empty());
        assert_eq!(job.next_run, Some(zero + 4 * 3600));
        assert!(calls.lock().unwrap().is_empty());
        let state = scheduler.job_state("hourly").unwrap();
        assert_eq!(state.skipped, 3);
        assert_eq!(state.runs, 1, "the earlier seed run is still counted");
        assert_eq!(state.next_run, Some(zero + 4 * 3600));

        // At exactly 04:00 the occurrence is on time even under Skip.
        let report = scheduler.tick(zero + 4 * 3600).unwrap();
        let job = &report.jobs[0];
        assert_eq!(job.due, vec![zero + 4 * 3600]);
        assert_eq!(job.runs.len(), 1);
        assert!(job.skipped.is_empty());
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn skip_with_missed_plus_on_time_runs_only_the_on_time_one() {
        let dir = TempDir::new("skip-on-time");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "minute",
                "* * * * *",
                TimeZone::utc(),
                MissedRun::Skip,
                recording_hook(&calls),
            )
            .unwrap();

        let start = epoch(2026, 1, 1, 0, 0);
        scheduler.tick(start).unwrap();
        calls.lock().unwrap().clear();

        // 00:01 and 00:02 were missed; 00:03 is exactly now.
        let now = start + 180;
        let report = scheduler.tick(now).unwrap();
        let job = &report.jobs[0];
        assert_eq!(job.due, vec![start + 60, start + 120, now]);
        assert_eq!(job.skipped, vec![start + 60, start + 120]);
        assert_eq!(job.runs.len(), 1);
        assert_eq!(job.runs[0].scheduled_for, now);
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn run_once_coalesces_older_occurrences_and_reports_them() {
        let dir = TempDir::new("run-once");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "hourly",
                "0 * * * *",
                TimeZone::utc(),
                MissedRun::RunOnce,
                recording_hook(&calls),
            )
            .unwrap();

        let zero = epoch(2026, 1, 1, 0, 0);
        scheduler.tick(zero).unwrap();
        calls.lock().unwrap().clear();

        let now = zero + 3 * 3600 + 600;
        let report = scheduler.tick(now).unwrap();
        let job = &report.jobs[0];
        assert_eq!(job.due, vec![zero + 3600, zero + 7200, zero + 10800]);
        assert_eq!(job.runs.len(), 1);
        assert_eq!(job.runs[0].scheduled_for, zero + 10800);
        assert_eq!(job.runs[0].ran_at, now);
        assert_eq!(job.runs[0].outcome, RunOutcome::Succeeded);
        assert_eq!(job.coalesced, vec![zero + 3600, zero + 7200]);
        assert!(job.skipped.is_empty());
        assert_eq!(job.next_run, Some(zero + 4 * 3600));

        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].scheduled_for, zero + 10800);
        assert_eq!(recorded[0].ran_at, now);
        assert_eq!(recorded[0].coalesced, vec![zero + 3600, zero + 7200]);
        assert_eq!(recorded[0].job, "hourly");
        drop(recorded);
        let state = scheduler.job_state("hourly").unwrap();
        assert_eq!(state.coalesced, 2);
        assert_eq!(state.runs, 2);
        assert_eq!(state.last_run, Some(zero + 10800));
    }

    #[test]
    fn run_once_with_one_late_occurrence_runs_it_once() {
        let dir = TempDir::new("run-once-single");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "hourly",
                "0 * * * *",
                TimeZone::utc(),
                MissedRun::RunOnce,
                recording_hook(&calls),
            )
            .unwrap();
        let zero = epoch(2026, 1, 1, 0, 0);
        scheduler.tick(zero).unwrap();
        calls.lock().unwrap().clear();

        let report = scheduler.tick(zero + 3600 + 5).unwrap();
        let job = &report.jobs[0];
        assert_eq!(job.due, vec![zero + 3600]);
        assert!(job.coalesced.is_empty());
        assert_eq!(job.runs.len(), 1);
        assert_eq!(job.runs[0].scheduled_for, zero + 3600);
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn run_all_stops_at_first_failure_and_retries_from_the_failed_occurrence() {
        let dir = TempDir::new("run-all");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let hook_calls = calls.clone();
        let failed_once = Arc::new(AtomicBool::new(false));
        let hook_failed_once = failed_once.clone();
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "hourly",
                "0 * * * *",
                TimeZone::utc(),
                MissedRun::RunAll,
                move |run| {
                    let fail = run.scheduled_for == epoch(2026, 1, 1, 2, 0)
                        && !hook_failed_once.swap(true, Ordering::SeqCst);
                    hook_calls.lock().unwrap().push(run);
                    if fail {
                        Err("queue unavailable".into())
                    } else {
                        Ok(())
                    }
                },
            )
            .unwrap();
        let zero = epoch(2026, 1, 1, 0, 0);
        scheduler.tick(zero).unwrap();
        calls.lock().unwrap().clear();

        let now = zero + 3 * 3600 + 600;
        let report = scheduler.tick(now).unwrap();
        let job = &report.jobs[0];
        assert_eq!(job.due, vec![zero + 3600, zero + 7200]);
        assert!(job.coalesced.is_empty());
        assert!(job.skipped.is_empty());
        assert_eq!(job.runs.len(), 2);
        assert!(job.runs[0].is_success());
        assert!(
            job.runs[1].outcome
                == RunOutcome::Failed {
                    message: "queue unavailable".to_string(),
                }
        );
        assert_eq!(calls.lock().unwrap().len(), 2);
        assert_eq!(job.next_run, Some(zero + 7200));
        let state = scheduler.job_state("hourly").unwrap();
        assert_eq!(state.runs, 3, "seed + two attempted runs");
        assert_eq!(state.failures, 1);
        assert_eq!(state.last_run, Some(zero + 7200));
        assert_eq!(state.next_run, Some(zero + 7200));

        // The next tick retries the failed occurrence and then runs the one
        // that was left due after it.
        let report = scheduler.tick(now).unwrap();
        let job = &report.jobs[0];
        assert_eq!(job.due, vec![zero + 7200, zero + 3 * 3600]);
        assert_eq!(job.runs.len(), 2);
        assert!(job.runs.iter().all(JobRun::is_success));
        assert_eq!(job.next_run, Some(zero + 4 * 3600));
        assert_eq!(calls.lock().unwrap().len(), 4);
        let state = scheduler.job_state("hourly").unwrap();
        assert_eq!(state.runs, 5);
        assert_eq!(state.failures, 1);
        assert_eq!(state.last_run, Some(zero + 3 * 3600));
    }

    #[test]
    fn hook_failure_is_recorded_and_retried() {
        let dir = TempDir::new("failure");
        let failed_once = Arc::new(AtomicBool::new(false));
        let hook_failed_once = failed_once.clone();
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "failing",
                "0 * * * *",
                TimeZone::utc(),
                MissedRun::RunOnce,
                move |_run| {
                    if hook_failed_once.swap(true, Ordering::SeqCst) {
                        Ok(())
                    } else {
                        Err("boom".into())
                    }
                },
            )
            .unwrap();
        let zero = epoch(2026, 1, 1, 0, 0);
        let report = scheduler.tick(zero + 3600).unwrap();
        // First tick at 01:00 seeds exact 01:00 and fails.
        let job = &report.jobs[0];
        assert_eq!(job.runs.len(), 1);
        assert_eq!(
            job.runs[0].outcome,
            RunOutcome::Failed {
                message: "boom".to_string()
            }
        );
        let state = scheduler.job_state("failing").unwrap();
        assert_eq!(state.runs, 1);
        assert_eq!(state.failures, 1);
        assert_eq!(state.next_run, Some(zero + 3600));
        assert_eq!(state.last_run, Some(zero + 3600));

        // The next tick retries the failed occurrence; RunOnce coalesces the
        // older 01:00 into the latest 02:00 call, which now succeeds.
        let report = scheduler.tick(zero + 2 * 3600).unwrap();
        let job = &report.jobs[0];
        assert_eq!(job.due, vec![zero + 3600, zero + 7200]);
        assert_eq!(job.coalesced, vec![zero + 3600]);
        assert_eq!(job.runs.len(), 1);
        assert_eq!(job.runs[0].scheduled_for, zero + 7200);
        assert!(job.runs[0].is_success());
        let state = scheduler.job_state("failing").unwrap();
        assert_eq!(state.runs, 2);
        assert_eq!(state.failures, 1);
        assert_eq!(state.next_run, Some(zero + 3 * 3600));
        assert_eq!(state.last_run, Some(zero + 2 * 3600));
    }

    #[test]
    fn restart_does_not_repeat_handled_occurrences_and_preserves_counters() {
        let dir = TempDir::new("restart");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let zero = epoch(2026, 1, 1, 0, 0);
        {
            let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
            scheduler
                .add_job(
                    "hourly",
                    "0 * * * *",
                    TimeZone::utc(),
                    MissedRun::RunOnce,
                    recording_hook(&calls),
                )
                .unwrap();
            scheduler.tick(zero).unwrap();
            scheduler.tick(zero + 3600 + 30).unwrap();
            assert_eq!(calls.lock().unwrap().len(), 2);
            let state = scheduler.job_state("hourly").unwrap();
            assert_eq!(state.runs, 2);
            assert_eq!(state.next_run, Some(zero + 7200));
        }
        calls.lock().unwrap().clear();

        {
            let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
            scheduler
                .add_job(
                    "hourly",
                    "0 * * * *",
                    TimeZone::utc(),
                    MissedRun::RunOnce,
                    recording_hook(&calls),
                )
                .unwrap();
            assert_eq!(scheduler.job_state("hourly").unwrap().runs, 2);
            // Same time as the last handled occurrence: no repeat.
            assert!(scheduler.tick(zero + 3600 + 30).unwrap().is_empty());
            assert!(calls.lock().unwrap().is_empty());
            // Next occurrence fires, counters continue.
            scheduler.tick(zero + 7200).unwrap();
            assert_eq!(calls.lock().unwrap().len(), 1);
            assert_eq!(scheduler.job_state("hourly").unwrap().runs, 3);
        }
    }

    #[test]
    fn schedule_change_reseeds_instead_of_catching_up_old_history() {
        let dir = TempDir::new("reschedule");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let zero = epoch(2026, 1, 1, 0, 0);
        {
            let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
            scheduler
                .add_job(
                    "job",
                    "0 * * * *",
                    TimeZone::utc(),
                    MissedRun::RunAll,
                    recording_hook(&calls),
                )
                .unwrap();
            scheduler.tick(zero).unwrap();
            scheduler.tick(zero + 7200).unwrap();
        }
        calls.lock().unwrap().clear();

        // Change the schedule to daily at 03:00. At noon on Jan 1, seeding
        // from now gives Jan 2 03:00, not a catch-up of the old hourly slots.
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "job",
                "0 3 * * *",
                TimeZone::utc(),
                MissedRun::RunAll,
                recording_hook(&calls),
            )
            .unwrap();
        let noon = epoch(2026, 1, 1, 12, 0);
        let report = scheduler.tick(noon).unwrap();
        assert!(report.is_empty());
        let state = scheduler.job_state("job").unwrap();
        assert_eq!(state.schedule, "0 3 * * *");
        assert_eq!(state.next_run, Some(epoch(2026, 1, 2, 3, 0)));
        assert_eq!(state.runs, 3, "counters survive the schedule change");
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn time_zone_changes_are_detected_and_dst_gap_runs_shifted() {
        let dir = TempDir::new("zone");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "warsaw",
                "30 2 * * *",
                warsaw(),
                MissedRun::RunAll,
                recording_hook(&calls),
            )
            .unwrap();

        // 2026-03-29 02:30 does not exist in Warsaw; it runs at 01:30 UTC.
        let after = epoch(2026, 3, 28, 12, 0);
        let report = scheduler.tick(after).unwrap();
        assert!(report.is_empty());
        let next = scheduler.job_state("warsaw").unwrap().next_run.unwrap();
        assert_eq!(next, epoch(2026, 3, 29, 1, 30));

        let report = scheduler.tick(next).unwrap();
        assert_eq!(report.jobs[0].runs.len(), 1);
        assert_eq!(
            report.jobs[0].runs[0].scheduled_for,
            epoch(2026, 3, 29, 1, 30)
        );
        let recorded = calls.lock().unwrap();
        assert_eq!(recorded[0].timezone, "Europe/Warsaw");
        assert_eq!(recorded[0].schedule, "30 2 * * *");
    }

    #[test]
    fn timezone_rule_change_reseeds_cursor_even_with_the_same_label() {
        let dir = TempDir::new("zone-rules");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let zero = epoch(2026, 1, 1, 0, 0);
        let zone_a = TimeZone::fixed("Test/Zone", 3600).unwrap();
        let zone_b = TimeZone::fixed("Test/Zone", 7200).unwrap();
        let fingerprint_b = zone_b.fingerprint();
        {
            let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
            scheduler
                .add_job(
                    "daily",
                    "0 9 * * *",
                    zone_a,
                    MissedRun::RunAll,
                    recording_hook(&calls),
                )
                .unwrap();
            scheduler.tick(zero).unwrap();
            let state = scheduler.job_state("daily").unwrap();
            assert_eq!(state.next_run, Some(epoch(2026, 1, 1, 8, 0)));
            assert_eq!(state.timezone_fingerprint, "fixed:3600");
        }
        calls.lock().unwrap().clear();

        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "daily",
                "0 9 * * *",
                zone_b,
                MissedRun::RunAll,
                recording_hook(&calls),
            )
            .unwrap();
        let report = scheduler.tick(zero + 1).unwrap();
        assert!(report.is_empty());
        let state = scheduler.job_state("daily").unwrap();
        assert_eq!(state.timezone, "Test/Zone");
        assert_eq!(state.timezone_fingerprint, fingerprint_b);
        assert_eq!(state.next_run, Some(epoch(2026, 1, 1, 7, 0)));
        assert_eq!(state.runs, 0, "reseeding does not run old history");
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn multiple_jobs_are_processed_in_name_order() {
        let dir = TempDir::new("multi");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "zeta",
                "* * * * *",
                TimeZone::utc(),
                MissedRun::RunOnce,
                recording_hook(&calls),
            )
            .unwrap();
        scheduler
            .add_job(
                "alpha",
                "* * * * *",
                TimeZone::utc(),
                MissedRun::RunOnce,
                recording_hook(&calls),
            )
            .unwrap();
        let zero = epoch(2026, 1, 1, 0, 0);
        let report = scheduler.tick(zero).unwrap();
        let names: Vec<&str> = report.jobs.iter().map(|job| job.job.as_str()).collect();
        assert_eq!(names, vec!["alpha", "zeta"]);
        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].job, "alpha");
        assert_eq!(recorded[1].job, "zeta");
    }

    #[test]
    fn malformed_state_blocks_tick_before_any_hook_runs() {
        let dir = TempDir::new("corrupt");
        fs::write(dir.state_path(), "{not json").unwrap();
        let error = Scheduler::open(dir.state_path()).unwrap_err();
        assert!(matches!(error, ScheduleError::State(_)));
    }

    #[test]
    fn backlog_cap_reports_an_error_without_partial_execution() {
        let dir = TempDir::new("backlog");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        // Seed a cursor manually with a per-minute job and a huge gap.
        scheduler
            .add_job(
                "a-good",
                "0 * * * *",
                TimeZone::utc(),
                MissedRun::RunOnce,
                recording_hook(&calls),
            )
            .unwrap();
        scheduler
            .add_job(
                "b-flood",
                "* * * * *",
                TimeZone::utc(),
                MissedRun::RunAll,
                recording_hook(&calls),
            )
            .unwrap();
        let zero = epoch(2026, 1, 1, 0, 0);
        scheduler.tick(zero).unwrap();
        calls.lock().unwrap().clear();
        // More than MAX_DUE_PER_TICK minutes later (70 days is 100,800).
        let far = zero + 70 * 86_400;
        let error = scheduler.tick(far).unwrap_err();
        assert!(matches!(error, ScheduleError::State(_)));
        assert!(error.to_string().contains("more than"));
        assert!(calls.lock().unwrap().is_empty(), "no earlier job may run");
        let state = scheduler.job_state("a-good").unwrap();
        assert_eq!(state.next_run, Some(zero + 3600), "state unchanged");
    }

    #[test]
    fn unregistered_jobs_keep_their_state_entries() {
        let dir = TempDir::new("preserve");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let zero = epoch(2026, 1, 1, 0, 0);
        {
            let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
            scheduler
                .add_job(
                    "old",
                    "@hourly",
                    TimeZone::utc(),
                    MissedRun::RunOnce,
                    recording_hook(&calls),
                )
                .unwrap();
            scheduler
                .add_job(
                    "keep",
                    "@hourly",
                    TimeZone::utc(),
                    MissedRun::RunOnce,
                    recording_hook(&calls),
                )
                .unwrap();
            scheduler.tick(zero).unwrap();
        }
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "keep",
                "@hourly",
                TimeZone::utc(),
                MissedRun::RunOnce,
                recording_hook(&calls),
            )
            .unwrap();
        scheduler.tick(zero + 3600).unwrap();
        assert!(scheduler.job_state("old").is_some());
        assert_eq!(scheduler.job_state("keep").unwrap().runs, 2);
    }

    #[test]
    fn invalid_registration_and_leader_configuration_are_rejected() {
        let dir = TempDir::new("invalid");
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        assert!(scheduler
            .add_job("", "@hourly", TimeZone::utc(), MissedRun::RunOnce, |_| Ok(
                ()
            ))
            .is_err());
        assert!(scheduler
            .add_job(
                "bad",
                "not a cron",
                TimeZone::utc(),
                MissedRun::RunOnce,
                |_| Ok(())
            )
            .is_err());
        assert!(Scheduler::open("").is_err());

        let lease = LeaderLease::open(dir.0.join("leader.json"), "scheduler").unwrap();
        let with_leader = scheduler.with_leader(lease.clone(), "worker", 30).unwrap();
        assert!(with_leader
            .with_leader(lease.clone(), "worker", 30)
            .is_err());

        let scheduler = Scheduler::open(dir.state_path()).unwrap();
        assert!(scheduler.with_leader(lease.clone(), "  ", 30).is_err());
        let scheduler = Scheduler::open(dir.state_path()).unwrap();
        assert!(scheduler.with_leader(lease, "worker", 0).is_err());
    }

    #[test]
    fn non_leader_does_not_execute_hooks_or_write_state() {
        let dir = TempDir::new("non-leader");
        let lease = LeaderLease::open(dir.0.join("leader.json"), "scheduler").unwrap();
        let calls_a: Calls = Arc::new(Mutex::new(Vec::new()));
        let calls_b: Calls = Arc::new(Mutex::new(Vec::new()));
        let mut leader = Scheduler::open(dir.state_path())
            .unwrap()
            .with_leader(lease.clone(), "worker-a", 30)
            .unwrap();
        leader
            .add_job(
                "hourly",
                "@hourly",
                TimeZone::utc(),
                MissedRun::RunOnce,
                recording_hook(&calls_a),
            )
            .unwrap();

        let zero = epoch(2026, 1, 1, 0, 0);
        let report = leader.tick(zero).unwrap();
        assert_eq!(
            report.leadership,
            Some(Leadership::Leader {
                owner: "worker-a".to_string(),
                fencing_token: 1,
                expires_at: zero + 30,
            })
        );
        assert_eq!(calls_a.lock().unwrap().len(), 1);

        let mut follower = Scheduler::open(dir.state_path())
            .unwrap()
            .with_leader(lease.clone(), "worker-b", 30)
            .unwrap();
        follower
            .add_job(
                "hourly",
                "@hourly",
                TimeZone::utc(),
                MissedRun::RunOnce,
                recording_hook(&calls_b),
            )
            .unwrap();
        let state_before = fs::read(dir.state_path()).unwrap();
        let report = follower.tick(zero + 10).unwrap();
        assert_eq!(
            report.leadership,
            Some(Leadership::NotLeader {
                holder: Some("worker-a".to_string()),
                expires_at: Some(zero + 30),
            })
        );
        assert!(report.is_empty());
        assert!(calls_b.lock().unwrap().is_empty());
        assert_eq!(fs::read(dir.state_path()).unwrap(), state_before);
        assert_eq!(calls_a.lock().unwrap().len(), 1);

        // The leader renews while ticking again.
        let report = leader.tick(zero + 20).unwrap();
        assert_eq!(
            report.leadership,
            Some(Leadership::Leader {
                owner: "worker-a".to_string(),
                fencing_token: 1,
                expires_at: zero + 50,
            })
        );
        assert!(report.is_empty(), "no new occurrence due");
    }

    #[test]
    fn leader_release_and_takeover_reload_latest_state_without_replaying() {
        let dir = TempDir::new("leader-takeover");
        let lease = LeaderLease::open(dir.0.join("leader.json"), "scheduler").unwrap();
        let calls_a: Calls = Arc::new(Mutex::new(Vec::new()));
        let calls_b: Calls = Arc::new(Mutex::new(Vec::new()));
        let zero = epoch(2026, 1, 1, 0, 0);

        let mut leader = Scheduler::open(dir.state_path())
            .unwrap()
            .with_leader(lease.clone(), "worker-a", 30)
            .unwrap();
        leader
            .add_job(
                "hourly",
                "@hourly",
                TimeZone::utc(),
                MissedRun::RunAll,
                recording_hook(&calls_a),
            )
            .unwrap();

        // The follower is opened before the leader writes any state, so its
        // in-memory state is empty. While the lease is held it must not seed,
        // run or write.
        let mut follower = Scheduler::open(dir.state_path())
            .unwrap()
            .with_leader(lease.clone(), "worker-b", 30)
            .unwrap();
        follower
            .add_job(
                "hourly",
                "@hourly",
                TimeZone::utc(),
                MissedRun::RunAll,
                recording_hook(&calls_b),
            )
            .unwrap();

        leader.tick(zero).unwrap();
        assert_eq!(calls_a.lock().unwrap().len(), 1);
        let report = follower.tick(zero + 10).unwrap();
        assert_eq!(
            report.leadership,
            Some(Leadership::NotLeader {
                holder: Some("worker-a".to_string()),
                expires_at: Some(zero + 30),
            })
        );
        assert!(report.is_empty());
        assert!(calls_b.lock().unwrap().is_empty());

        // The leader steps down; the follower acquires token 2, reloads the
        // state file written by worker-a and does not replay 00:00.
        leader.release_leadership().unwrap();
        let report = follower.tick(zero + 40).unwrap();
        assert_eq!(
            report.leadership,
            Some(Leadership::Leader {
                owner: "worker-b".to_string(),
                fencing_token: 2,
                expires_at: zero + 70,
            })
        );
        assert!(report.is_empty(), "00:00 was already handled by worker-a");
        assert!(calls_b.lock().unwrap().is_empty());
        let state = follower.job_state("hourly").unwrap();
        assert_eq!(state.runs, 1);
        assert_eq!(state.next_run, Some(zero + 3600));

        // The next occurrence runs under the new leader.
        let report = follower.tick(zero + 3600).unwrap();
        assert_eq!(report.jobs[0].runs.len(), 1);
        assert_eq!(calls_b.lock().unwrap().len(), 1);
        assert_eq!(follower.job_state("hourly").unwrap().runs, 2);
    }

    #[test]
    fn stale_leader_that_missed_its_ttl_stops_running_jobs() {
        let dir = TempDir::new("leader-expiry");
        let lease = LeaderLease::open(dir.0.join("leader.json"), "scheduler").unwrap();
        let calls_a: Calls = Arc::new(Mutex::new(Vec::new()));
        let calls_b: Calls = Arc::new(Mutex::new(Vec::new()));
        let zero = epoch(2026, 1, 1, 0, 0);

        let mut a = Scheduler::open(dir.state_path())
            .unwrap()
            .with_leader(lease.clone(), "worker-a", 10)
            .unwrap();
        a.add_job(
            "minute",
            "* * * * *",
            TimeZone::utc(),
            MissedRun::RunAll,
            recording_hook(&calls_a),
        )
        .unwrap();
        a.tick(zero).unwrap();
        assert_eq!(calls_a.lock().unwrap().len(), 1);

        // Time passes beyond worker-a's TTL and the 00:01 occurrence is due.
        // worker-b takes over with token 2, reloads state and catches up.
        let mut b = Scheduler::open(dir.state_path())
            .unwrap()
            .with_leader(lease.clone(), "worker-b", 30)
            .unwrap();
        b.add_job(
            "minute",
            "* * * * *",
            TimeZone::utc(),
            MissedRun::RunAll,
            recording_hook(&calls_b),
        )
        .unwrap();
        let report_b = b.tick(zero + 65).unwrap();
        assert_eq!(
            report_b.leadership,
            Some(Leadership::Leader {
                owner: "worker-b".to_string(),
                fencing_token: 2,
                expires_at: zero + 95,
            })
        );
        assert_eq!(report_b.jobs[0].due, vec![zero + 60]);
        assert_eq!(calls_b.lock().unwrap().len(), 1);

        // worker-a's old guard expired; its tick sees worker-b as leader and
        // must not run its own hook.
        let runs_a_before = calls_a.lock().unwrap().len();
        let report_a = a.tick(zero + 66).unwrap();
        assert_eq!(
            report_a.leadership,
            Some(Leadership::NotLeader {
                holder: Some("worker-b".to_string()),
                expires_at: Some(zero + 95),
            })
        );
        assert!(report_a.is_empty());
        assert_eq!(calls_a.lock().unwrap().len(), runs_a_before);
    }

    #[test]
    fn slow_hook_loses_lease_between_hooks_and_does_not_save_state() {
        let dir = TempDir::new("slow-hook-lease");
        let lease = LeaderLease::open(dir.0.join("leader.json"), "scheduler").unwrap();
        let zero = epoch(2026, 1, 1, 0, 0);
        let clock = Arc::new(AtomicI64::new(zero + 7200));
        let calls_a: Calls = Arc::new(Mutex::new(Vec::new()));
        let calls_b: Calls = Arc::new(Mutex::new(Vec::new()));

        let clock_a_lease = clock.clone();
        let clock_a_hook = clock.clone();
        let hook_calls_a = calls_a.clone();
        let mut a = Scheduler::open(dir.state_path())
            .unwrap()
            .with_leader(lease.clone(), "worker-a", 10)
            .unwrap()
            .with_lease_clock(move || clock_a_lease.load(Ordering::SeqCst));
        a.add_job(
            "hourly",
            "0 * * * *",
            TimeZone::utc(),
            MissedRun::RunAll,
            move |run| {
                hook_calls_a.lock().unwrap().push(run);
                // The first hook outlives the 10-second lease.
                clock_a_hook.store(zero + 7200 + 11, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap();

        // Seed at 00:00:01 with the simulated lease clock at 02:00:00. The
        // cursor is saved at 01:00 and the lease is valid until 02:00:10.
        a.tick(zero + 1).unwrap();
        assert_eq!(a.job_state("hourly").unwrap().next_run, Some(zero + 3600));

        // At 02:00:00 seven occurrences are due. The first hook advances the
        // clock past the lease; the scheduler must stop before the second.
        let error = a.tick(zero + 7200).unwrap_err();
        assert!(matches!(error, ScheduleError::Lease(_)), "{error:?}");
        assert_eq!(calls_a.lock().unwrap().len(), 1);
        assert_eq!(
            a.job_state("hourly").unwrap().next_run,
            Some(zero + 3600),
            "the failed tick did not advance the cursor"
        );

        // worker-b takes over the expired lease, reloads the saved cursor and
        // runs the whole due batch without replaying the seed.
        let clock_b = clock.clone();
        let mut b = Scheduler::open(dir.state_path())
            .unwrap()
            .with_leader(lease.clone(), "worker-b", 30)
            .unwrap()
            .with_lease_clock(move || clock_b.load(Ordering::SeqCst));
        b.add_job(
            "hourly",
            "0 * * * *",
            TimeZone::utc(),
            MissedRun::RunAll,
            recording_hook(&calls_b),
        )
        .unwrap();
        let report = b.tick(zero + 7200).unwrap();
        assert_eq!(
            report.leadership,
            Some(Leadership::Leader {
                owner: "worker-b".to_string(),
                fencing_token: 2,
                expires_at: zero + 7200 + 41,
            })
        );
        assert_eq!(report.jobs[0].due, vec![zero + 3600, zero + 7200]);
        assert_eq!(calls_b.lock().unwrap().len(), 2);
        let state = b.job_state("hourly").unwrap();
        assert_eq!(state.runs, 2);
        assert_eq!(state.next_run, Some(zero + 3 * 3600));
    }

    #[test]
    fn dropping_a_leader_releases_the_lease() {
        let dir = TempDir::new("drop-release");
        let lease = LeaderLease::open(dir.0.join("leader.json"), "scheduler").unwrap();
        let zero = epoch(2026, 1, 1, 0, 0);
        {
            let scheduler = Scheduler::open(dir.state_path())
                .unwrap()
                .with_leader(lease.clone(), "worker-a", 300)
                .unwrap();
            let mut scheduler = scheduler;
            scheduler.tick(zero).unwrap();
            assert_eq!(lease.current(zero).unwrap().unwrap().owner, "worker-a");
        }
        assert!(
            lease.current(zero).unwrap().is_none(),
            "drop releases the lease"
        );
        let next = lease
            .try_acquire("worker-b", 30, zero + 1)
            .unwrap()
            .unwrap();
        assert_eq!(next.fencing_token(), 2);
        next.release().unwrap();
    }

    #[test]
    fn multi_job_report_is_serializable() {
        let dir = TempDir::new("serialize");
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "hourly",
                "@hourly",
                TimeZone::utc(),
                MissedRun::RunOnce,
                |_| Ok(()),
            )
            .unwrap();
        let zero = epoch(2026, 1, 1, 0, 0);
        let report = scheduler.tick(zero).unwrap();
        let json = serde_json::to_string(&report).unwrap();
        assert!(json.contains("\"hourly\""));
        let round_trip: TickReport = serde_json::from_str(&json).unwrap();
        assert_eq!(round_trip, report);
    }

    #[test]
    fn seed_exact_now_for_gap_time_runs_at_shifted_instant() {
        // A job registered at the exact shifted instant of a missing local
        // time: only the actual UTC instant matters for seeding.
        let dir = TempDir::new("gap-seed");
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "gap",
                "30 2 * * *",
                warsaw(),
                MissedRun::Skip,
                recording_hook(&calls),
            )
            .unwrap();
        let shifted = epoch(2026, 3, 29, 1, 30);
        let report = scheduler.tick(shifted).unwrap();
        assert_eq!(report.jobs[0].due, vec![shifted]);
        assert_eq!(report.jobs[0].runs.len(), 1);
    }

    #[test]
    fn exhausted_schedule_does_not_reseed_on_every_tick() {
        let dir = TempDir::new("exhausted");
        let mut scheduler = Scheduler::open(dir.state_path()).unwrap();
        scheduler
            .add_job(
                "never",
                "0 0 31 2 *",
                TimeZone::utc(),
                MissedRun::RunOnce,
                |_| Ok(()),
            )
            .unwrap();
        let zero = epoch(2026, 1, 1, 0, 0);
        assert!(scheduler.tick(zero).unwrap().is_empty());
        let state = scheduler.job_state("never").unwrap();
        assert_eq!(state.next_run, None);
        assert!(dir.state_path().exists());
        // A second tick is also empty and leaves the exhausted cursor alone.
        assert!(scheduler.tick(zero + 86_400).unwrap().is_empty());
        assert_eq!(scheduler.job_state("never").unwrap().next_run, None);
    }
}
