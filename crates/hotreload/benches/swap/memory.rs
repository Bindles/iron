//! Resident-memory readers for the swap benchmark.
//!
//! Windows uses `GetProcessMemoryInfo`, Linux reads `/proc/self/status`, and
//! other Unix systems ask `ps`. A reader that the OS refuses returns `None` and
//! the benchmark prints `not available`.

pub(super) fn resident_memory() -> Option<(u64, Option<u64>)> {
    #[cfg(windows)]
    {
        windows_memory()
    }
    #[cfg(target_os = "linux")]
    {
        linux_memory()
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        unix_memory()
    }
    #[cfg(not(any(windows, unix)))]
    {
        None
    }
}

#[cfg(windows)]
fn windows_memory() -> Option<(u64, Option<u64>)> {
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
    // SAFETY: the handle is the current process and `counters` points at a
    // correctly sized, writable PROCESS_MEMORY_COUNTERS.
    let ok = unsafe { get_process_memory_info(get_current_process(), &mut counters, counters.cb) };
    (ok != 0).then_some((
        counters.working_set_size as u64,
        Some(counters.pagefile_usage as u64),
    ))
}

#[cfg(target_os = "linux")]
fn linux_memory() -> Option<(u64, Option<u64>)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kilobytes = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?;
    Some((kilobytes * 1024, None))
}

#[cfg(all(unix, not(target_os = "linux")))]
fn unix_memory() -> Option<(u64, Option<u64>)> {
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
    Some((kilobytes * 1024, None))
}
