//! Native Windows directory wakeup for the `iron dev` watcher loop.
//!
//! Polling every 40 ms is the fallback. On Windows change handles on the
//! watched folders wake the loop as soon as a file changes; the loop still
//! runs the normal content scan after every wake, so a missed notification
//! cannot lose an edit. Only the watched folders are registered, so build
//! output under `target/` does not wake the loop.

use std::path::Path;
use std::time::Duration;

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::path::Path;
    use std::time::Duration;

    type Handle = *mut c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn FindFirstChangeNotificationW(
            path: *const u16,
            watch_subtree: i32,
            filter: u32,
        ) -> Handle;
        fn FindNextChangeNotification(handle: Handle) -> i32;
        fn FindCloseChangeNotification(handle: Handle) -> i32;
        fn WaitForMultipleObjects(
            count: u32,
            handles: *const Handle,
            wait_all: i32,
            milliseconds: u32,
        ) -> u32;
    }

    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_FAILED: u32 = 0xFFFF_FFFF;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    const FILE_NOTIFY_CHANGE_FILE_NAME: u32 = 0x01;
    const FILE_NOTIFY_CHANGE_DIR_NAME: u32 = 0x02;
    const FILE_NOTIFY_CHANGE_SIZE: u32 = 0x08;
    const FILE_NOTIFY_CHANGE_LAST_WRITE: u32 = 0x10;
    const FILE_NOTIFY_CHANGE_CREATION: u32 = 0x40;

    pub(super) struct Watch {
        handles: Vec<Handle>,
    }

    fn open(path: &Path, recursive: bool) -> Option<Handle> {
        use std::os::windows::ffi::OsStrExt;
        let absolute = std::path::absolute(path).ok()?;
        let wide: Vec<u16> = absolute
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_CREATION;
        let handle =
            unsafe { FindFirstChangeNotificationW(wide.as_ptr(), i32::from(recursive), filter) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(handle)
        }
    }

    impl Watch {
        pub(super) fn new(root: &Path) -> Option<Watch> {
            // The root is non-recursive so `target/` writes do not signal.
            // Each watched folder gets its own recursive handle.
            let mut handles = Vec::new();
            if let Some(handle) = open(root, false) {
                handles.push(handle);
            }
            for folder in ["src", "config", "views", "public", "core"] {
                let path = root.join(folder);
                if path.is_dir() {
                    if let Some(handle) = open(&path, true) {
                        handles.push(handle);
                    }
                }
            }
            if handles.is_empty() {
                None
            } else {
                Some(Watch { handles })
            }
        }

        /// Wait up to `timeout` for a change, then re-arm the signaled handle.
        /// Returns false if the wait or re-arm failed; the caller drops the
        /// watch and falls back to the normal sleep-and-scan loop.
        pub(super) fn wait(&mut self, timeout: Duration) -> bool {
            let milliseconds = timeout.as_millis().min(u32::MAX as u128) as u32;
            let count = self.handles.len().min(u32::MAX as usize) as u32;
            let result =
                unsafe { WaitForMultipleObjects(count, self.handles.as_ptr(), 0, milliseconds) };
            if result == WAIT_FAILED {
                return false;
            }
            if let Some(index) = signaled_index(result, count) {
                let Some(handle) = self.handles.get(index) else {
                    return false;
                };
                if unsafe { FindNextChangeNotification(*handle) } == 0 {
                    return false;
                }
            }
            true
        }
    }

    /// The watched handle index a `WaitForMultipleObjects` result names, when
    /// it names one of the `count` handles. `WAIT_OBJECT_0` is 0, so the lower
    /// bound is always satisfied.
    fn signaled_index(result: u32, count: u32) -> Option<usize> {
        if result < WAIT_OBJECT_0 + count {
            Some((result - WAIT_OBJECT_0) as usize)
        } else {
            None
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            for handle in &self.handles {
                unsafe {
                    FindCloseChangeNotification(*handle);
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn signaled_index_accepts_only_the_watched_handles() {
            assert_eq!(signaled_index(WAIT_OBJECT_0, 3), Some(0));
            assert_eq!(signaled_index(WAIT_OBJECT_0 + 2, 3), Some(2));
            assert_eq!(signaled_index(WAIT_OBJECT_0 + 3, 3), None);
            assert_eq!(signaled_index(WAIT_FAILED, 3), None);
            assert_eq!(signaled_index(WAIT_OBJECT_0, 0), None);
        }

        #[test]
        fn the_native_watch_signals_a_changed_file_and_rearms() {
            let root = std::env::temp_dir().join(format!(
                "iron-dev-watch-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_nanos())
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(root.join("src")).unwrap();
            let mut watch = Watch::new(&root).expect("native watch handles");
            let file = root.join("src/main.rs");

            std::fs::write(&file, "one").unwrap();
            let started = std::time::Instant::now();
            assert!(watch.wait(Duration::from_secs(5)));
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "a file write must signal the native watch, took {:?}",
                started.elapsed()
            );

            std::fs::write(&file, "two").unwrap();
            let started = std::time::Instant::now();
            assert!(watch.wait(Duration::from_secs(5)));
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "a second write must signal the re-armed watch, took {:?}",
                started.elapsed()
            );

            drop(watch);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;
    use std::time::Duration;

    pub(super) struct Watch;

    impl Watch {
        pub(super) fn new(_root: &Path) -> Option<Watch> {
            None
        }

        pub(super) fn wait(&mut self, _timeout: Duration) -> bool {
            true
        }
    }
}

pub(super) struct WindowsWatch(imp::Watch);

impl WindowsWatch {
    /// Watch the app folders recursively, or return `None` to use the sleep.
    pub(super) fn new(root: &Path) -> Option<WindowsWatch> {
        imp::Watch::new(root).map(WindowsWatch)
    }

    /// Wait up to `timeout` for a filesystem change. Returns false when the
    /// native watch failed and the caller must fall back to sleeping.
    pub(super) fn wait(&mut self, timeout: Duration) -> bool {
        self.0.wait(timeout)
    }
}
