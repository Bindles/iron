//! Named-pipe sink for `rust-lld` plugin output on Windows.
//!
//! The linker writes the new plugin DLL straight into a private inbound pipe,
//! so the host receives bytes without paying the Windows fresh-file scan.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};

type Handle = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn CreateNamedPipeW(
        name: *const u16,
        open_mode: u32,
        pipe_mode: u32,
        max_instances: u32,
        out_buffer_size: u32,
        in_buffer_size: u32,
        default_timeout: u32,
        security: *mut c_void,
    ) -> Handle;
    fn ConnectNamedPipe(handle: Handle, overlapped: *mut c_void) -> i32;
    fn GetLastError() -> u32;
    fn GetCurrentThreadId() -> u32;
    fn OpenThread(access: u32, inherit: i32, thread_id: u32) -> Handle;
    fn CancelSynchronousIo(thread: Handle) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn ReadFile(
        handle: Handle,
        buffer: *mut u8,
        to_read: u32,
        read: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
}

const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
const PIPE_ACCESS_INBOUND: u32 = 0x0000_0001;
const PIPE_TYPE_BYTE: u32 = 0x0000_0004;
const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
const ERROR_PIPE_CONNECTED: u32 = 535;
const ERROR_NO_DATA: u32 = 232;
const ERROR_BROKEN_PIPE: u32 = 109;
const ERROR_PIPE_NOT_CONNECTED: u32 = 233;
const THREAD_TERMINATE: u32 = 0x0001;
static PIPE_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) unsafe fn current_thread_id() -> u32 {
    GetCurrentThreadId()
}

pub(super) fn cancel_thread(thread_id: u32) {
    let handle = unsafe { OpenThread(THREAD_TERMINATE, 0, thread_id) };
    if !handle.is_null() {
        unsafe {
            CancelSynchronousIo(handle);
            CloseHandle(handle);
        }
    }
}

pub(super) fn next_path() -> String {
    format!(
        r"\\.\pipe\iron_dev_{}_{}",
        std::process::id(),
        PIPE_SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

pub(super) struct PipeServer {
    handle: Handle,
    closed: bool,
}

impl PipeServer {
    pub(super) fn create(path: &str) -> Result<PipeServer, String> {
        let wide: Vec<u16> = std::ffi::OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_INBOUND,
                PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                65_536,
                0,
                ptr::null_mut(),
            )
        };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(format!(
                "CreateNamedPipeW failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(PipeServer {
            handle,
            closed: false,
        })
    }

    pub(super) fn raw(&self) -> usize {
        self.handle as usize
    }

    pub(super) fn close(&mut self) {
        if !self.closed && !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
            self.closed = true;
        }
    }
}

impl Drop for PipeServer {
    fn drop(&mut self) {
        self.close();
    }
}

pub(super) fn read_all(raw: usize) -> Result<Vec<u8>, String> {
    let handle = raw as Handle;
    let connected = unsafe { ConnectNamedPipe(handle, ptr::null_mut()) };
    if connected == 0 {
        let error = unsafe { GetLastError() };
        // A client that wrote and closed before ConnectNamedPipe ran leaves the
        // bytes in the pipe; ERROR_NO_DATA means connected-and-closed, not lost.
        if error != ERROR_PIPE_CONNECTED && error != ERROR_NO_DATA {
            return Err(format!("ConnectNamedPipe failed ({error})"));
        }
    }
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 65_536];
    loop {
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                handle,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                &mut read,
                ptr::null_mut(),
            )
        };
        if ok != 0 {
            if read > 0 {
                bytes.extend_from_slice(&buffer[..read as usize]);
            } else {
                break;
            }
        } else {
            let error = unsafe { GetLastError() };
            if error == ERROR_BROKEN_PIPE || error == ERROR_PIPE_NOT_CONNECTED {
                break;
            }
            return Err(format!("ReadFile from plugin pipe failed ({error})"));
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::io::Write as _;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn pipe_paths_are_private_and_unique() {
        let first = next_path();
        let second = next_path();
        assert!(first.starts_with(&format!(r"\\.\pipe\iron_dev_{}_", std::process::id())));
        assert_ne!(first, second);
    }

    #[test]
    fn reads_plugin_bytes_from_a_named_pipe() {
        let path = next_path();
        let mut server = PipeServer::create(&path).expect("create named pipe");
        let raw = server.raw();
        let (done_tx, done_rx) = mpsc::channel();
        let client = thread::spawn(move || {
            let result = (|| -> std::io::Result<()> {
                let mut file = OpenOptions::new().write(true).open(&path)?;
                file.write_all(b"plugin-bytes")?;
                file.flush()?;
                Ok(())
            })();
            let _ = done_tx.send(result);
        });
        let bytes = read_all(raw).expect("read plugin bytes");
        server.close();
        let client_result = done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("pipe client finished");
        let _ = client.join();
        client_result.expect("pipe client write");
        assert_eq!(bytes, b"plugin-bytes");
    }

    #[test]
    fn reads_bytes_when_the_client_closed_before_connect() {
        let path = next_path();
        let mut server = PipeServer::create(&path).expect("create named pipe");
        let raw = server.raw();
        {
            let mut file = OpenOptions::new()
                .write(true)
                .open(&path)
                .expect("open pipe");
            file.write_all(b"early-bytes").expect("write pipe");
        }
        let bytes = read_all(raw).expect("read plugin bytes");
        server.close();
        assert_eq!(bytes, b"early-bytes");
    }
}
