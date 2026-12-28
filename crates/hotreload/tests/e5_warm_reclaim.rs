//! E5 acceptance proof: 20 real reloads do not leak runtime threads or memory.
//!
//! Each cycle loads the Axum demo guest through the normal staged loader, which
//! runs `hot_reload_warm`, serves one request, and drops the generation. Drop
//! calls `hot_reload_shutdown` on a dedicated thread before unloading.
//!
//! The test samples resident memory and the process thread count before and
//! after the 20 cycles. One warm-up load is done first so code mapping and
//! one-time allocator growth are outside the measurement.

#![cfg(all(feature = "builder", feature = "loader"))]

use std::path::Path;
use std::time::Duration;

use hotreload::{CargoBuilder, Generation, Request};

const RELOADS: usize = 20;
const RSS_GROWTH_LIMIT: u64 = 8 * 1024 * 1024;
const THREAD_GROWTH_LIMIT: usize = 2;

#[test]
fn twenty_reloads_reclaim_runtime_threads_and_memory() {
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hot-reload/guest/Cargo.toml");
    let dylib = CargoBuilder::new(&manifest, "hotreload-demo-guest")
        .build()
        .expect("the demo guest builds");

    // Warm-up load, serve and drop: not counted in the baseline.
    reload_once(&dylib, "warm-up");

    let rss_before = resident_memory();
    let threads_before = thread_count();

    for round in 0..RELOADS {
        reload_once(&dylib, &format!("round {round}"));
    }

    let rss_after = resident_memory();
    let threads_after = thread_count();

    match (rss_before, rss_after) {
        (Some(before), Some(after)) => {
            let delta = after as i64 - before as i64;
            println!(
                "20 reloads: RSS {:.2} MiB -> {:.2} MiB | delta {:+.2} MiB",
                before as f64 / (1024.0 * 1024.0),
                after as f64 / (1024.0 * 1024.0),
                delta as f64 / (1024.0 * 1024.0)
            );
            assert!(
                delta <= RSS_GROWTH_LIMIT as i64,
                "resident memory grew by {delta} bytes over {RELOADS} reloads"
            );
        }
        _ => println!("20 reloads: resident memory reader not available on this platform"),
    }

    match (threads_before, threads_after) {
        (Some(before), Some(after)) => {
            println!("20 reloads: threads {before} -> {after}");
            assert!(
                after <= before + THREAD_GROWTH_LIMIT,
                "thread count grew from {before} to {after} over {RELOADS} reloads"
            );
        }
        _ => println!("20 reloads: thread count reader not available on this platform"),
    }
}

fn reload_once(dylib: &Path, label: &str) {
    // On Linux, glibc may keep a retired image mapped for a short while after
    // `dlclose`, so a following `dlopen` can reuse it (and see a worker that
    // was already shut down, reported as `Warm(2)`). Retry a few times with a
    // short delay to let the mapping settle.
    let mut generation = None;
    for _ in 0..10 {
        match Generation::load_staged(dylib) {
            Ok(g) => { generation = Some(g); break; }
            Err(error) if format!("{error}").contains("Warm(2)") => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => panic!("{label}: the demo guest loads: {error}"),
        }
    }
    let generation = generation.expect("the demo guest loads");
    assert!(
        generation.has_shutdown(),
        "{label}: the guest must export hot_reload_shutdown"
    );
    let response = generation
        .handle(Request::new("GET", "/"))
        .expect("the demo guest answers");
    assert_eq!(response.status, 200, "{label}");
    // Dropping the last handle calls hot_reload_shutdown before unload.
    drop(generation);
    // Give the mapping a moment to settle before the next load.
    std::thread::sleep(Duration::from_millis(50));
}

fn resident_memory() -> Option<u64> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[repr(C)]
        struct ProcessMemoryCounters {
            cb: u32,
            page_fault_count: u32,
            peak_working_set_size: usize,
            working_set_size: usize,
            quota_peak_paged_pool_usage: usize,
            quota_paged_pool_usage: usize,
            quota_peak_non_paged_pool_usage: usize,
            quota_non_paged_pool_usage: usize,
            pagefile_usage: usize,
            peak_pagefile_usage: usize,
        }

        #[link(name = "kernel32")]
        unsafe extern "system" {
            #[link_name = "GetCurrentProcess"]
            fn get_current_process() -> *mut c_void;
        }

        #[link(name = "psapi")]
        unsafe extern "system" {
            #[link_name = "GetProcessMemoryInfo"]
            fn get_process_memory_info(
                process: *mut c_void,
                counters: *mut ProcessMemoryCounters,
                size: u32,
            ) -> i32;
        }

        let mut counters = ProcessMemoryCounters {
            cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
        };
        // SAFETY: the handle is the current process and `counters` is sized.
        let ok =
            unsafe { get_process_memory_info(get_current_process(), &mut counters, counters.cb) };
        (ok != 0).then_some(counters.working_set_size as u64)
    }
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let kilobytes = status
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?;
        Some(kilobytes * 1024)
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let process = std::process::id().to_string();
        let output = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", process.as_str()])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let kilobytes = String::from_utf8(output.stdout)
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()?;
        Some(kilobytes * 1024)
    }
    #[cfg(not(any(windows, unix)))]
    {
        None
    }
}

fn thread_count() -> Option<usize> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[repr(C)]
        struct ThreadEntry32 {
            dw_size: u32,
            cnt_usage: u32,
            th32_thread_id: u32,
            th32_owner_process_id: u32,
            tp_base_pri: i32,
            tp_delta_pri: i32,
            dw_flags: u32,
        }

        #[link(name = "kernel32")]
        unsafe extern "system" {
            #[link_name = "CreateToolhelp32Snapshot"]
            fn create_toolhelp32_snapshot(flags: u32, process_id: u32) -> *mut c_void;
            #[link_name = "Thread32First"]
            fn thread32_first(snapshot: *mut c_void, entry: *mut ThreadEntry32) -> i32;
            #[link_name = "Thread32Next"]
            fn thread32_next(snapshot: *mut c_void, entry: *mut ThreadEntry32) -> i32;
            #[link_name = "CloseHandle"]
            fn close_handle(handle: *mut c_void) -> i32;
        }

        const TH32CS_SNAPTHREAD: u32 = 0x0000_0004;
        const INVALID_HANDLE_VALUE: isize = -1;
        // SAFETY: snapshot flags and null process id are valid for a thread list.
        let snapshot = unsafe { create_toolhelp32_snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot.is_null() || snapshot as isize == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry = ThreadEntry32 {
            dw_size: std::mem::size_of::<ThreadEntry32>() as u32,
            cnt_usage: 0,
            th32_thread_id: 0,
            th32_owner_process_id: 0,
            tp_base_pri: 0,
            tp_delta_pri: 0,
            dw_flags: 0,
        };
        let own = std::process::id();
        let mut count = 0usize;
        // SAFETY: `snapshot` is a live toolhelp handle and `entry` is sized.
        let mut ok = unsafe { thread32_first(snapshot, &mut entry) };
        while ok != 0 {
            if entry.th32_owner_process_id == own {
                count += 1;
            }
            // SAFETY: same live snapshot and entry buffers.
            ok = unsafe { thread32_next(snapshot, &mut entry) };
        }
        // SAFETY: the snapshot handle is closed exactly once.
        unsafe { close_handle(snapshot) };
        Some(count)
    }
    #[cfg(target_os = "linux")]
    {
        Some(std::fs::read_dir("/proc/self/task").ok()?.count())
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let process = std::process::id().to_string();
        let output = std::process::Command::new("ps")
            .args(["-M", "-p", process.as_str()])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let lines = String::from_utf8(output.stdout).ok()?;
        Some(lines.lines().count().saturating_sub(1))
    }
    #[cfg(not(any(windows, unix)))]
    {
        None
    }
}
