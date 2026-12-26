//! Public-API integration tests for `iron-schedule`.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use iron_schedule::{
    CivilDateTime, JobState, LeaderLease, Leadership, LeaseInfo, LocalResolution, MissedRun,
    RunOutcome, Schedule, ScheduleError, ScheduledRun, Scheduler, TickReport, TimeZone,
    TransitionRule, WeekOfMonth,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let sequence = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "iron-schedule-integration-{tag}-{}-{sequence}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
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

#[test]
fn cron_parse_and_next_occurrences_public_api() {
    let schedule = Schedule::parse("30 9 * * MON-FRI").unwrap();
    assert_eq!(schedule.expression(), "30 9 * * MON-FRI");
    assert_eq!(schedule.to_string(), "30 9 * * MON-FRI");

    // Friday 2026-03-27 10:00 UTC -> Monday 2026-03-30 09:30 UTC.
    let after = epoch(2026, 3, 27, 10, 0);
    let next = schedule
        .next_after(after, &TimeZone::utc())
        .unwrap()
        .unwrap();
    assert_eq!(next, epoch(2026, 3, 30, 9, 30));

    let upcoming = schedule.next_n(after, 2, &TimeZone::utc()).unwrap();
    assert_eq!(
        upcoming,
        vec![epoch(2026, 3, 30, 9, 30), epoch(2026, 3, 31, 9, 30)]
    );
    assert!(schedule
        .next_n(after, 0, &TimeZone::utc())
        .unwrap()
        .is_empty());

    // DOM/DOW union: the 13th OR a Friday.
    let union = Schedule::parse("0 0 13 * FRI").unwrap();
    assert!(union.matches(&CivilDateTime::new(2026, 4, 13, 0, 0, 0).unwrap()));
    assert!(union.matches(&CivilDateTime::new(2026, 4, 17, 0, 0, 0).unwrap()));
    assert!(!union.matches(&CivilDateTime::new(2026, 4, 16, 0, 0, 0).unwrap()));

    // Macros and an impossible date.
    let daily = Schedule::parse("@daily").unwrap();
    let macro_after = epoch(2026, 1, 1, 12, 34);
    assert_eq!(
        daily.next_after(macro_after, &TimeZone::utc()).unwrap(),
        Some(epoch(2026, 1, 2, 0, 0))
    );
    let impossible = Schedule::parse("0 0 31 2 *").unwrap();
    assert_eq!(impossible.next_after(0, &TimeZone::utc()).unwrap(), None);

    for bad in ["", "* * * *", "61 * * * *", "*/0 * * * *", "nope"] {
        assert!(
            matches!(Schedule::parse(bad), Err(ScheduleError::Cron(_))),
            "{bad:?} should be rejected"
        );
    }
}

#[test]
fn timezone_gap_fold_and_southern_hemisphere_public_api() {
    let zone = warsaw();
    assert_eq!(zone.name(), "Europe/Warsaw");
    assert_eq!(zone.standard_offset(), 3600);
    assert_eq!(zone.daylight_offset(), Some(7200));
    assert_eq!(zone.dst_start().unwrap().month(), 3);
    assert_eq!(zone.dst_end().unwrap().month(), 10);

    let gap = CivilDateTime::new(2026, 3, 29, 2, 30, 0).unwrap();
    let LocalResolution::Gap { shifted } = zone.resolve_local(gap).unwrap() else {
        panic!("02:30 must be a gap");
    };
    assert_eq!(
        zone.to_local(shifted).unwrap(),
        CivilDateTime::new(2026, 3, 29, 3, 30, 0).unwrap()
    );
    assert_eq!(zone.local_to_utc(gap).unwrap(), shifted);

    let fold = CivilDateTime::new(2026, 10, 25, 2, 30, 0).unwrap();
    let LocalResolution::Ambiguous { earlier, later } = zone.resolve_local(fold).unwrap() else {
        panic!("02:30 must be a fold");
    };
    assert_eq!(zone.local_to_utc(fold).unwrap(), earlier);
    assert_eq!(zone.to_local(earlier).unwrap(), fold);
    assert_eq!(zone.to_local(later).unwrap(), fold);

    // A cron job at a folded wall time fires at both instants.
    let schedule = Schedule::parse("30 2 * * *").unwrap();
    let after = epoch(2026, 10, 24, 12, 0);
    assert_eq!(
        schedule.next_n(after, 2, &zone).unwrap(),
        vec![epoch(2026, 10, 25, 0, 30), epoch(2026, 10, 25, 1, 30)]
    );

    // Southern hemisphere: daylight time spans the new year.
    let sydney = TimeZone::with_dst(
        "Australia/Sydney",
        10 * 3600,
        11 * 3600,
        TransitionRule::new(10, WeekOfMonth::First, 0, 2, 0).unwrap(),
        TransitionRule::new(4, WeekOfMonth::First, 0, 3, 0).unwrap(),
    )
    .unwrap();
    assert_eq!(sydney.offset_at(epoch(2026, 1, 15, 0, 0)), 11 * 3600);
    assert_eq!(sydney.offset_at(epoch(2026, 7, 15, 0, 0)), 10 * 3600);
    assert_eq!(sydney.offset_at(epoch(2026, 12, 15, 0, 0)), 11 * 3600);

    // Fixed offsets and invalid rules.
    let india = TimeZone::fixed("Asia/Kolkata", 5 * 3600 + 1800).unwrap();
    assert_eq!(
        india.to_local(epoch(2026, 6, 1, 12, 0)).unwrap(),
        CivilDateTime::new(2026, 6, 1, 17, 30, 0).unwrap()
    );
    assert!(TimeZone::fixed("bad", 19 * 3600).is_err());
    // The gap policy belongs to the DST zone, not to UTC.
    assert_eq!(
        TimeZone::utc().local_to_utc(gap).unwrap(),
        gap.to_epoch_seconds()
    );
}

#[test]
fn lease_one_leader_and_fencing_tokens_public_api() {
    let dir = TempDir::new("lease");
    let lease = LeaderLease::open(dir.path("leader.json"), "scheduler").unwrap();
    assert_eq!(lease.name(), "scheduler");
    assert_eq!(lease.path(), dir.path("leader.json").as_path());
    assert!(lease.current(1_000).unwrap().is_none());

    let mut first = lease.try_acquire("worker-a", 30, 1_000).unwrap().unwrap();
    assert_eq!(first.owner(), "worker-a");
    assert_eq!(first.fencing_token(), 1);
    assert_eq!(first.acquired_at(), 1_000);
    assert_eq!(first.expires_at(), 1_030);
    assert!(first.is_valid_at(1_029));
    assert!(!first.is_valid_at(1_030));
    assert!(lease.try_acquire("worker-b", 30, 1_000).unwrap().is_none());
    assert!(lease.try_acquire("worker-a", 30, 1_020).unwrap().is_none());

    let info: LeaseInfo = lease.current(1_029).unwrap().unwrap();
    assert_eq!(info.owner, "worker-a");
    assert_eq!(info.fencing_token, 1);
    assert_eq!(info.expires_at, 1_030);

    // Renewal keeps the token and moves expiry forward.
    first.renew(20, 1_020).unwrap();
    assert_eq!(first.expires_at(), 1_040);
    assert!(lease.try_acquire("worker-b", 20, 1_039).unwrap().is_none());

    // Expiry takeover increments the fencing token, and the old guard cannot
    // renew or release the new leader's record.
    let second = lease.try_acquire("worker-b", 40, 1_040).unwrap().unwrap();
    assert_eq!(second.fencing_token(), 2);
    assert!(first.renew(10, 1_041).is_err());
    assert!(first.release().is_err());
    assert_eq!(lease.current(1_041).unwrap().unwrap().owner, "worker-b");
    assert_eq!(lease.current(1_041).unwrap().unwrap().fencing_token, 2);

    // Release makes the lease available immediately; the token still grows.
    second.release().unwrap();
    assert!(lease.current(1_041).unwrap().is_none());
    let third = lease.try_acquire("worker-c", 10, 1_042).unwrap().unwrap();
    assert_eq!(third.fencing_token(), 3);
    third.release().unwrap();

    // Release does not make a stale guard's release succeed later: acquire,
    // take over after expiry, then try to release with a fresh old guard.
    let stale = lease.try_acquire("worker-a", 5, 2_000).unwrap().unwrap();
    let fresh = lease.try_acquire("worker-b", 5, 2_010).unwrap().unwrap();
    assert_eq!(fresh.fencing_token(), 5);
    assert!(stale.release().is_err());
    fresh.release().unwrap();

    for bad in ["", "   "] {
        assert!(lease.try_acquire(bad, 10, 3_000).is_err());
    }
    assert!(lease.try_acquire("worker", 0, 3_000).is_err());
    assert!(LeaderLease::open("", "scheduler").is_err());
    assert!(LeaderLease::open(dir.path("leader.json"), "").is_err());
}

#[test]
fn scheduler_policies_end_to_end() {
    let dir = TempDir::new("policies");
    let calls: Arc<Mutex<Vec<ScheduledRun>>> = Arc::new(Mutex::new(Vec::new()));
    let hook_calls = calls.clone();
    let mut scheduler = Scheduler::open(dir.path("schedule.json")).unwrap();
    assert_eq!(scheduler.state_path(), dir.path("schedule.json").as_path());
    assert_eq!(
        scheduler.job_names().collect::<Vec<_>>(),
        Vec::<&str>::new()
    );

    scheduler
        .add_job(
            "hourly",
            "0 * * * *",
            TimeZone::utc(),
            MissedRun::RunOnce,
            move |run| {
                hook_calls.lock().unwrap().push(run);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(scheduler.job_names().collect::<Vec<_>>(), vec!["hourly"]);
    assert!(scheduler.job_state("hourly").is_none());

    let zero = epoch(2026, 1, 1, 0, 0);
    let report: TickReport = scheduler.tick(zero).unwrap();
    assert_eq!(report.now, zero);
    assert_eq!(report.leadership, None);
    assert_eq!(report.jobs.len(), 1);
    let job = &report.jobs[0];
    assert_eq!(job.job, "hourly");
    assert_eq!(job.policy, MissedRun::RunOnce);
    assert_eq!(job.due, vec![zero]);
    assert_eq!(job.runs.len(), 1);
    assert_eq!(job.runs[0].scheduled_for, zero);
    assert_eq!(job.runs[0].ran_at, zero);
    assert_eq!(job.runs[0].outcome, RunOutcome::Succeeded);
    assert!(job.runs[0].is_success());

    // Three more hours pass; RunOnce coalesces 01:00 and 02:00 into 03:00.
    let now = zero + 3 * 3600 + 120;
    let report = scheduler.tick(now).unwrap();
    let job = &report.jobs[0];
    assert_eq!(job.due, vec![zero + 3600, zero + 7200, zero + 10_800]);
    assert_eq!(job.coalesced, vec![zero + 3600, zero + 7200]);
    assert!(job.skipped.is_empty());
    assert_eq!(job.runs.len(), 1);
    assert_eq!(job.runs[0].scheduled_for, zero + 10_800);
    assert_eq!(job.next_run, Some(zero + 4 * 3600));

    let state: &JobState = scheduler.job_state("hourly").unwrap();
    assert_eq!(state.schedule, "0 * * * *");
    assert_eq!(state.timezone, "UTC");
    assert_eq!(state.next_run, Some(zero + 4 * 3600));
    assert_eq!(state.last_run, Some(zero + 10_800));
    assert_eq!(state.runs, 2);
    assert_eq!(state.failures, 0);
    assert_eq!(state.skipped, 0);
    assert_eq!(state.coalesced, 2);

    let recorded = calls.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[1].scheduled_for, zero + 10_800);
    assert_eq!(recorded[1].ran_at, now);
    assert_eq!(recorded[1].coalesced, vec![zero + 3600, zero + 7200]);
    assert_eq!(recorded[1].timezone, "UTC");
    drop(recorded);

    let saved = fs::read_to_string(dir.path("schedule.json")).unwrap();
    assert!(saved.contains("\"version\": 1"));
    assert!(saved.contains("\"coalesced\": 2"));
}

#[test]
fn scheduler_skip_run_all_and_failures_end_to_end() {
    let dir = TempDir::new("skip-runall");
    let runs = Arc::new(AtomicUsize::new(0));
    let mut scheduler = Scheduler::open(dir.path("schedule.json")).unwrap();
    let hook_runs = runs.clone();
    scheduler
        .add_job(
            "skip",
            "* * * * *",
            TimeZone::utc(),
            MissedRun::Skip,
            move |_run| {
                hook_runs.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap();
    let failed_once = Arc::new(AtomicBool::new(false));
    let hook_failed_once = failed_once.clone();
    scheduler
        .add_job(
            "all",
            "* * * * *",
            TimeZone::utc(),
            MissedRun::RunAll,
            move |run| {
                if run.scheduled_for == epoch(2026, 1, 1, 0, 2)
                    && !hook_failed_once.swap(true, Ordering::SeqCst)
                {
                    Err("trigger failed".into())
                } else {
                    Ok(())
                }
            },
        )
        .unwrap();

    let zero = epoch(2026, 1, 1, 0, 0);
    scheduler.tick(zero).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    let report = scheduler.tick(zero + 180).unwrap();
    let skip_report = report.jobs.iter().find(|job| job.job == "skip").unwrap();
    assert_eq!(skip_report.due, vec![zero + 60, zero + 120, zero + 180]);
    assert_eq!(skip_report.skipped, vec![zero + 60, zero + 120]);
    assert_eq!(skip_report.runs.len(), 1, "on-time occurrence still runs");
    assert_eq!(skip_report.runs[0].scheduled_for, zero + 180);
    assert_eq!(runs.load(Ordering::SeqCst), 2);

    let all_report = report.jobs.iter().find(|job| job.job == "all").unwrap();
    assert_eq!(all_report.due, vec![zero + 60, zero + 120]);
    assert_eq!(all_report.runs.len(), 2, "the batch stops at the failure");
    assert!(all_report.runs[0].is_success());
    assert_eq!(
        all_report.runs[1].outcome,
        RunOutcome::Failed {
            message: "trigger failed".to_string()
        }
    );
    assert_eq!(all_report.runs[1].outcome.message(), Some("trigger failed"));
    assert_eq!(all_report.next_run, Some(zero + 120));

    let all_state = scheduler.job_state("all").unwrap();
    assert_eq!(all_state.runs, 3, "initial seed + two attempted calls");
    assert_eq!(all_state.failures, 1);
    assert_eq!(all_state.last_run, Some(zero + 120));
    assert_eq!(all_state.next_run, Some(zero + 120));

    // The next tick retries the failed 00:02 occurrence and then runs the
    // 00:03 occurrence that the failed batch left due.
    let report = scheduler.tick(zero + 180).unwrap();
    let all_report = report.jobs.iter().find(|job| job.job == "all").unwrap();
    assert_eq!(all_report.due, vec![zero + 120, zero + 180]);
    assert!(all_report.runs.iter().all(|run| run.is_success()));
    assert_eq!(all_report.next_run, Some(zero + 240));
    let all_state = scheduler.job_state("all").unwrap();
    assert_eq!(all_state.runs, 5);
    assert_eq!(all_state.failures, 1);
    assert_eq!(all_state.last_run, Some(zero + 180));
    let skip_state = scheduler.job_state("skip").unwrap();
    assert_eq!(skip_state.skipped, 2);
    assert_eq!(skip_state.runs, 2);
}

#[test]
fn scheduler_restart_and_schedule_change_end_to_end() {
    let dir = TempDir::new("restart");
    let state_path = dir.path("schedule.json");
    let calls = Arc::new(AtomicUsize::new(0));
    let zero = epoch(2026, 1, 1, 0, 0);

    {
        let hook_calls = calls.clone();
        let mut scheduler = Scheduler::open(&state_path).unwrap();
        scheduler
            .add_job(
                "report",
                "@hourly",
                TimeZone::utc(),
                MissedRun::RunAll,
                move |_run| {
                    hook_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .unwrap();
        scheduler.tick(zero).unwrap();
        scheduler.tick(zero + 3600).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(scheduler.job_state("report").unwrap().runs, 2);
    }

    // Restart with the same schedule: no repeat of the two handled slots.
    {
        let hook_calls = calls.clone();
        let mut scheduler = Scheduler::open(&state_path).unwrap();
        scheduler
            .add_job(
                "report",
                "@hourly",
                TimeZone::utc(),
                MissedRun::RunAll,
                move |_run| {
                    hook_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .unwrap();
        assert!(scheduler.tick(zero + 3600).unwrap().is_empty());
        scheduler.tick(zero + 7200).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert_eq!(scheduler.job_state("report").unwrap().runs, 3);
    }

    // Change the schedule: the cursor is reseeded from now and old hourly
    // history is not treated as a daily backlog. Counters are preserved.
    {
        let hook_calls = calls.clone();
        let mut scheduler = Scheduler::open(&state_path).unwrap();
        scheduler
            .add_job(
                "report",
                "0 3 * * *",
                TimeZone::utc(),
                MissedRun::RunAll,
                move |_run| {
                    hook_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .unwrap();
        let noon = epoch(2026, 1, 1, 12, 0);
        assert!(scheduler.tick(noon).unwrap().is_empty());
        let state = scheduler.job_state("report").unwrap();
        assert_eq!(state.schedule, "0 3 * * *");
        assert_eq!(state.next_run, Some(epoch(2026, 1, 2, 3, 0)));
        assert_eq!(state.runs, 3);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }
}

#[test]
fn leader_gated_scheduler_blocks_follower_and_resumes_after_release() {
    let dir = TempDir::new("leader-gate");
    let lease = LeaderLease::open(dir.path("leader.json"), "scheduler").unwrap();
    let zero = epoch(2026, 1, 1, 0, 0);
    let calls_a = Arc::new(AtomicUsize::new(0));
    let calls_b = Arc::new(AtomicUsize::new(0));

    let mut leader = Scheduler::open(dir.path("schedule.json"))
        .unwrap()
        .with_leader(lease.clone(), "worker-a", 30)
        .unwrap();
    let hook_a = calls_a.clone();
    leader
        .add_job(
            "hourly",
            "@hourly",
            TimeZone::utc(),
            MissedRun::RunAll,
            move |_run| {
                hook_a.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap();

    // Follower opens before the leader writes state, so its in-memory state
    // is empty. It must not seed, run or write while worker-a is leader.
    let mut follower = Scheduler::open(dir.path("schedule.json"))
        .unwrap()
        .with_leader(lease.clone(), "worker-b", 30)
        .unwrap();
    let hook_b = calls_b.clone();
    follower
        .add_job(
            "hourly",
            "@hourly",
            TimeZone::utc(),
            MissedRun::RunAll,
            move |_run| {
                hook_b.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap();

    let report = leader.tick(zero).unwrap();
    assert_eq!(
        report.leadership,
        Some(Leadership::Leader {
            owner: "worker-a".to_string(),
            fencing_token: 1,
            expires_at: zero + 30,
        })
    );
    assert_eq!(calls_a.load(Ordering::SeqCst), 1);
    let state_after_leader = fs::read(dir.path("schedule.json")).unwrap();

    let report = follower.tick(zero + 10).unwrap();
    assert_eq!(
        report.leadership,
        Some(Leadership::NotLeader {
            holder: Some("worker-a".to_string()),
            expires_at: Some(zero + 30),
        })
    );
    assert!(report.is_empty());
    assert_eq!(calls_b.load(Ordering::SeqCst), 0);
    assert_eq!(
        fs::read(dir.path("schedule.json")).unwrap(),
        state_after_leader
    );

    // Renewal on the next leader tick extends the lease.
    let report = leader.tick(zero + 20).unwrap();
    assert_eq!(
        report.leadership,
        Some(Leadership::Leader {
            owner: "worker-a".to_string(),
            fencing_token: 1,
            expires_at: zero + 50,
        })
    );
    assert!(report.is_empty(), "hourly slot not due yet");

    // Graceful release lets the follower acquire token 2 and reload state.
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
    assert!(report.is_empty(), "worker-a already handled 00:00");
    assert_eq!(calls_b.load(Ordering::SeqCst), 0);
    assert_eq!(follower.job_state("hourly").unwrap().runs, 1);

    // The next hourly slot runs under the new leader without replaying 00:00.
    let report = follower.tick(zero + 3600).unwrap();
    assert_eq!(report.jobs[0].runs.len(), 1);
    assert_eq!(calls_b.load(Ordering::SeqCst), 1);
    assert_eq!(calls_a.load(Ordering::SeqCst), 1);
    assert_eq!(follower.job_state("hourly").unwrap().runs, 2);
}

#[test]
fn state_and_configuration_errors_are_reporting_cleanly() {
    let dir = TempDir::new("errors");
    fs::write(dir.path("bad.json"), "{ not json").unwrap();
    assert!(matches!(
        Scheduler::open(dir.path("bad.json")),
        Err(ScheduleError::State(_))
    ));
    assert!(matches!(Scheduler::open(""), Err(ScheduleError::State(_))));

    fs::write(dir.path("version.json"), r#"{"version":9,"jobs":{}}"#).unwrap();
    let error = Scheduler::open(dir.path("version.json")).unwrap_err();
    assert!(error.to_string().contains("format version 9"));

    let mut scheduler = Scheduler::open(dir.path("schedule.json")).unwrap();
    assert!(scheduler
        .add_job(
            "dup",
            "@hourly",
            TimeZone::utc(),
            MissedRun::RunOnce,
            |_| Ok(())
        )
        .is_ok());
    assert!(scheduler
        .add_job(
            "dup",
            "@hourly",
            TimeZone::utc(),
            MissedRun::RunOnce,
            |_| Ok(())
        )
        .is_err());
}

#[test]
fn public_types_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Schedule>();
    assert_send_sync::<TimeZone>();
    assert_send_sync::<TransitionRule>();
    assert_send_sync::<LeaderLease>();
    assert_send_sync::<LeaseInfo>();
    assert_send_sync::<Scheduler>();
    assert_send_sync::<JobState>();
    assert_send_sync::<TickReport>();
    assert_send_sync::<ScheduledRun>();
    assert_send_sync::<ScheduleError>();
}
