//! Cron schedules, time zones, one leader and missed-run policy for iron.
//!
//! `iron-schedule` is a standalone, framework-neutral scheduling battery. It
//! has no dependency on a runtime, an ORM, a queue or a time-zone database. An
//! application registers jobs and calls [`Scheduler::tick`] from its own loop
//! (or a background worker); the scheduler computes due cron occurrences,
//! applies an explicit missed-run policy, calls a hook and persists the cursor
//! so a restart continues where the last leader stopped.
//!
//! | Piece | Type | Responsibility |
//! |---|---|---|
//! | Cron expression | [`Schedule`] | parse 5-field syntax and macros, find next occurrences |
//! | Time zone | [`TimeZone`] | fixed offsets and caller-supplied DST rules, gap/fold policy |
//! | Leader lease | [`LeaderLease`] | file lock, expiry, renewal, fencing token |
//! | Scheduler | [`Scheduler`] | cursors, [`MissedRun`] policy, hooks, saved state |
//! | Job hook | [`JobHook`] | trigger work or enqueue a durable job |
//!
//! The scheduler is the trigger, not the queue. To make a scheduled run
//! survive a crash and retry safely, the hook should enqueue a durable
//! `iron-jobs` job (or call the application's own durable queue).
//!
//! ## Cron syntax
//!
//! ```text
//! minute hour day-of-month month day-of-week
//! ```
//!
//! * `*` matches every value in a field; `*` is the only unrestricted day
//!   field.
//! * `5`, `5,10,15` are single values and lists.
//! * `8-18`, `MON-FRI`, `JAN-MAR` are inclusive ranges.
//! * `*/15`, `5-55/10` are steps; `5/20` runs from 5 to the field's maximum.
//! * Months accept `JAN`-`DEC`; weekdays accept `SUN`-`SAT` and `0`-`7`
//!   (`0` and `7` are both Sunday), case-insensitively.
//! * Macros: `@yearly`, `@annually`, `@monthly`, `@weekly`, `@daily`,
//!   `@midnight`, `@hourly`.
//! * Minutes are `0..=59`, hours `0..=23`, days of month `1..=31`, months
//!   `1..=12`, weekdays `0..=7` before Sunday normalisation.
//!
//! When **both** day-of-month and day-of-week are restricted (not exactly
//! `*`), a day matches if either matches (the classic Vixie cron union). When
//! one is `*`, only the other restricts the day. There are no seconds in the
//! expression: every occurrence fires at second `0` of its minute.
//!
//! ```
//! use iron_schedule::{CivilDateTime, Schedule, TimeZone};
//!
//! let schedule = Schedule::parse("30 2 * * MON-FRI").unwrap();
//! let after = CivilDateTime::new(2026, 1, 2, 12, 0, 0).unwrap().to_epoch_seconds();
//! let next = schedule.next_after(after, &TimeZone::utc()).unwrap().unwrap();
//! // 2026-01-02 is a Friday; the next weekday 02:30 is Monday 2026-01-05.
//! assert_eq!(next, CivilDateTime::new(2026, 1, 5, 2, 30, 0).unwrap().to_epoch_seconds());
//! ```
//!
//! ## Time zones
//!
//! `iron-schedule` does not bundle the IANA time-zone database. A zone is
//! either a fixed offset ([`TimeZone::fixed`]) or a standard offset, daylight
//! offset and two annual [`TransitionRule`]s ([`TimeZone::with_dst`]). DST
//! rules describe "last Sunday in March at 02:00" and "first Sunday in
//! November at 02:00", including southern-hemisphere rules where daylight
//! time spans the new year. The zone name is a label used in reports and
//! state.
//!
//! **Gaps (spring forward).** A local time that does not exist resolves to the
//! instant shifted forward by the size of the gap. A `02:30` schedule in a
//! zone that jumps from 02:00 to 03:00 fires at the instant whose local time
//! is 03:30.
//!
//! **Folds (fall back).** A local time that happens twice resolves to *both*
//! instants. [`TimeZone::local_to_utc`] chooses the earlier (daylight)
//! instant; [`Schedule::next_after`] and [`Schedule::next_n`] see both, so a
//! cron job named for a folded time fires twice that day. If a shifted gap
//! time and a later wall time land on the same UTC second, the scheduler
//! reports that instant once.
//!
//! Supported civil timestamps are years 1 through 9999. Epoch seconds are UTC
//! seconds since 1970-01-01T00:00:00Z and ignore leap seconds.
//!
//! ```
//! use iron_schedule::{CivilDateTime, LocalResolution, TimeZone, TransitionRule, WeekOfMonth};
//!
//! let warsaw = TimeZone::with_dst(
//!     "Europe/Warsaw",
//!     3600,
//!     7200,
//!     TransitionRule::new(3, WeekOfMonth::Last, 0, 2, 0).unwrap(),
//!     TransitionRule::new(10, WeekOfMonth::Last, 0, 3, 0).unwrap(),
//! )
//! .unwrap();
//!
//! let gap = CivilDateTime::new(2026, 3, 29, 2, 30, 0).unwrap();
//! let LocalResolution::Gap { shifted } = warsaw.resolve_local(gap).unwrap() else {
//!     panic!("02:30 is skipped on the spring-forward day");
//! };
//! assert_eq!(warsaw.to_local(shifted).unwrap(), CivilDateTime::new(2026, 3, 29, 3, 30, 0).unwrap());
//!
//! let fold = CivilDateTime::new(2026, 10, 25, 2, 30, 0).unwrap();
//! assert!(matches!(warsaw.resolve_local(fold).unwrap(), LocalResolution::Ambiguous { .. }));
//! ```
//!
//! ## Missed-run policy
//!
//! A job's policy is explicit on every job and applies when a tick finds due
//! occurrences from the persisted cursor. An occurrence whose timestamp equals
//! `now` is on time and runs under every policy. Only occurrences strictly
//! before `now` are affected by the policy.
//!
//! | Policy | Hook calls for a batch of due occurrences | Report |
//! |---|---|---|
//! | [`MissedRun::Skip`] | None for past occurrences; one call only for an occurrence exactly at `now` | Past occurrences are listed in `skipped` |
//! | [`MissedRun::RunOnce`] | One call, with `scheduled_for` set to the latest due occurrence | Older occurrences are listed in `coalesced` and passed to the hook |
//! | [`MissedRun::RunAll`] | One call per due occurrence, oldest first | Every call is listed in `runs`; a failure stops the batch and leaves later occurrences due |
//!
//! Nothing is silently dropped: [`JobTickReport::due`] lists every occurrence
//! considered in the tick, and each one appears in `runs`, `skipped` or
//! `coalesced`. A batch larger than [`MAX_DUE_PER_TICK`] returns an error
//! before any hook runs.
//!
//! ## One leader and durability
//!
//! [`LeaderLease`] is a single-host JSON lease file protected by an advisory
//! lock on a sidecar `.guard` file and replaced with an atomic rename. Each
//! acquisition gets a new fencing token that increases across releases, expiry
//! takeovers and restarts. A holder renews with a TTL; an expired lease can be
//! taken over, and the old guard can no longer renew or release. The lease
//! relies on the host clock and on filesystem lock/rename semantics; do not
//! put it on an unreliable network share.
//!
//! [`Scheduler::with_leader`] uses that lease on every tick. A non-leader tick
//! calls no hook and writes no state. A new leader reloads the state file
//! before planning, so it continues from the previous leader's cursor instead
//! of replaying already handled occurrences. The scheduler renews and checks
//! the lease before every hook call and before saving state; a lost lease
//! returns an error and the tick does not save. The scheduler's lease TTL must
//! be longer than the interval between ticks. By default lease time is the
//! `now` passed to `tick`; use [`Scheduler::with_lease_clock`] when hooks can
//! run longer than the TTL or when `tick` receives a simulated time.
//!
//! State is stored as JSON ([`STATE_VERSION`]) in one file per scheduler and
//! replaced atomically. It records the next occurrence, last hook invocation,
//! and counters per job. A missing file starts empty; corrupt JSON, unknown
//! fields, invalid counters or a wrong version is an error. The first tick of
//! a job seeds its cursor from the next occurrence at or after `now`; earlier
//! history is not backfilled. If a job's schedule, time-zone label or
//! time-zone rules change, its cursor is seeded again from the next tick.
//!
//! Hooks are triggers, not a durable queue. A failed hook is reported and
//! counted, and its occurrence stays at the cursor for the next tick; a
//! `RunAll` batch stops at the first failure and leaves later due occurrences
//! due. A hook that keeps failing keeps its occurrence due until it succeeds
//! or an operator changes the state. If the process crashes after a hook ran
//! but before the state file was replaced, that occurrence can run again;
//! triggers are at-least-once across a crash. Use an `iron-jobs` durable queue
//! inside the hook when retry limits and exactly-once bookkeeping are needed.
//!
//! ```no_run
//! use std::time::{SystemTime, UNIX_EPOCH};
//!
//! use iron_schedule::{LeaderLease, MissedRun, Scheduler, TimeZone};
//!
//! # fn main() -> Result<(), iron_schedule::ScheduleError> {
//! let lease = LeaderLease::open("storage/scheduler-leader.json", "scheduler")?;
//! let mut scheduler = Scheduler::open("storage/scheduler-state.json")?
//!     .with_leader(lease, "worker-1", 30)?;
//!
//! scheduler.add_job(
//!     "nightly-report",
//!     "0 2 * * *",
//!     TimeZone::utc(),
//!     MissedRun::RunOnce,
//!     move |run| {
//!         // Enqueue a durable job in the application's queue here.
//!         println!("triggered {} for {}", run.job, run.scheduled_for);
//!         Ok(())
//!     },
//! )?;
//!
//! let now = SystemTime::now()
//!     .duration_since(UNIX_EPOCH)
//!     .unwrap()
//!     .as_secs() as i64;
//! let report = scheduler.tick(now)?;
//! for job in report.jobs {
//!     println!("{}: {} runs, {} skipped, {} coalesced", job.job, job.runs.len(), job.skipped.len(), job.coalesced.len());
//! }
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod civil;
mod cron;
mod error;
mod lease;
mod scheduler;
mod state;
mod timezone;
mod util;

pub use civil::CivilDateTime;
pub use cron::Schedule;
pub use error::ScheduleError;
pub use lease::{LeaderLease, LeaseGuard, LeaseInfo};
pub use scheduler::{
    HookError, HookResult, JobHook, JobRun, JobTickReport, Leadership, MissedRun, RunOutcome,
    ScheduledRun, Scheduler, TickReport, MAX_DUE_PER_TICK,
};
pub use state::{JobState, STATE_VERSION};
pub use timezone::{LocalResolution, TimeZone, TransitionRule, WeekOfMonth};
