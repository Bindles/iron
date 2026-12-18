//! A persistent rustc worker for hot controller slices.
//!
//! On Windows x86_64 the `rustc` launcher is a small executable that loads
//! `rustc_driver-<hash>.dll` once and calls its `run_compiler` entry. A fresh
//! process pays that startup cost (and the first-call page-in of the compiler
//! DLL) on every hot edit. The worker keeps one child process alive, loads the
//! driver DLL once, and calls the exported `run_compiler` symbol again for
//! each edit; the hot-slice arguments, source path, output directory and
//! incremental directory stay fixed for the whole session.
//!
//! The worker is deliberately best effort and isolated in a child process:
//! if the driver DLL or its entry point is missing, the arguments are not
//! Unicode, the worker exits, crashes (rustc aborts when a compile error
//! unwinds out of the driver), or misses the timeout, the caller discards the
//! worker and compiles that edit with the normal `rustc` replay. The driver
//! `Callbacks` trait is unstable, so the worker builds a small vtable with
//! no-op callbacks (the default methods only continue compilation) and never
//! trusts a failed worker for a build result.

#[cfg(not(all(windows, target_arch = "x86_64")))]
use super::replay;

const WORKER_ENV: &str = "IRON_DEV_RUSTC_WORKER";
const DLL_ENV: &str = "IRON_DEV_WORKER_DLL";
const TOKEN_ENV: &str = "IRON_DEV_WORKER_TOKEN";

/// Whether this process was started as the persistent rustc worker.
pub(super) fn is_requested() -> bool {
    std::env::var_os(WORKER_ENV).is_some()
}

/// Run the persistent worker loop. Called before normal CLI parsing in
/// `main` when [`is_requested`] is true.
pub(super) fn run_worker() -> ! {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        imp::run_worker()
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("iron dev rustc worker: unsupported platform");
        std::process::exit(2);
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod imp {
    use super::{DLL_ENV, TOKEN_ENV, WORKER_ENV};
    use crate::dev::replay;
    use std::ffi::{c_void, CString, OsString};
    use std::io::{Read as _, Write as _};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    const COMPILE_TIMEOUT: Duration = Duration::from_secs(30);

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }

    unsafe fn read_u16(base: *const u8, offset: usize) -> u16 {
        unsafe { u16::from_le_bytes([*base.add(offset), *base.add(offset + 1)]) }
    }

    unsafe fn read_u32(base: *const u8, offset: usize) -> u32 {
        unsafe {
            u32::from_le_bytes([
                *base.add(offset),
                *base.add(offset + 1),
                *base.add(offset + 2),
                *base.add(offset + 3),
            ])
        }
    }

    fn is_run_compiler_name(name: &str) -> bool {
        name.contains("rustc_driver_impl")
            && (name.ends_with("17rustc_driver_impl12run_compiler")
                || name.contains("17rustc_driver_impl12run_compilerE"))
    }

    /// Find the exported `rustc_driver_impl::run_compiler` symbol in a loaded
    /// driver DLL by walking its PE export name table. The crate hash in the
    /// v0 symbol changes between toolchains, so the name is matched by shape.
    unsafe fn find_run_compiler(module: *mut c_void) -> Result<*mut c_void, String> {
        let base = module.cast::<u8>();
        let pe = unsafe { read_u32(base, 0x3c) } as usize;
        if pe == 0 || unsafe { std::slice::from_raw_parts(base.add(pe), 4) } != b"PE\0\0" {
            return Err("rustc driver has no PE header".to_string());
        }
        let coff = pe + 4;
        let sections = unsafe { read_u16(base, coff + 2) } as usize;
        let optional_size = unsafe { read_u16(base, coff + 16) } as usize;
        let optional = coff + 20;
        let magic = unsafe { read_u16(base, optional) };
        let directories = match magic {
            0x20b => optional + 112,
            0x10b => optional + 96,
            _ => return Err("rustc driver has an unknown PE format".to_string()),
        };
        let export_rva = unsafe { read_u32(base, directories) } as usize;
        if export_rva == 0 || sections == 0 || optional_size < 2 {
            return Err("rustc driver exports no run_compiler symbol".to_string());
        }
        let export = base.wrapping_add(export_rva);
        let names_count = unsafe { read_u32(export, 24) } as usize;
        let names_rva = unsafe { read_u32(export, 32) } as usize;
        if names_rva == 0 || names_count == 0 || names_count > 200_000 {
            return Err("rustc driver export table is empty".to_string());
        }
        let names = base.wrapping_add(names_rva);
        for index in 0..names_count {
            let name_rva = unsafe { read_u32(names, index * 4) } as usize;
            if name_rva == 0 {
                continue;
            }
            let pointer = base.wrapping_add(name_rva);
            let mut length = 0usize;
            while length < 512 && unsafe { *pointer.add(length) } != 0 {
                length += 1;
            }
            if length == 512 {
                continue;
            }
            let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
            let Ok(name) = std::str::from_utf8(bytes) else {
                continue;
            };
            if !is_run_compiler_name(name) {
                continue;
            }
            let Ok(c_name) = CString::new(bytes.to_vec()) else {
                continue;
            };
            let entry = unsafe { GetProcAddress(module, c_name.as_ptr().cast::<u8>()) };
            if !entry.is_null() {
                return Ok(entry);
            }
        }
        Err("rustc driver exports no run_compiler symbol".to_string())
    }

    unsafe extern "C" fn drop_noop(_: *mut u8) {}
    extern "C" fn config_noop(_: *mut u8, _: *mut u8) {}
    extern "C" fn continue_root(_: *mut u8, _: *mut u8, _: *mut u8) -> u8 {
        1
    }
    extern "C" fn continue_expand(_: *mut u8, _: *mut u8, _: *mut u8) -> u8 {
        1
    }
    extern "C" fn continue_analysis(_: *mut u8, _: *mut u8, _: *mut u8) -> u8 {
        1
    }

    /// The callback vtable layout rustc uses for `dyn Callbacks + Send`:
    /// drop, size, align, then the trait methods in declaration order
    /// (`config`, `after_crate_root_parsing`, `after_expansion`,
    /// `after_analysis`). `Compilation::Continue` is the second unit variant
    /// (discriminant 1). The call is checked by running the real self-test
    /// warm compile first; a layout change makes the isolated worker fail or
    /// time out, and the parent falls back to normal rustc.
    fn callback_vtable() -> [usize; 7] {
        [
            drop_noop as *const () as usize,
            16,
            8,
            config_noop as *const () as usize,
            continue_root as *const () as usize,
            continue_expand as *const () as usize,
            continue_analysis as *const () as usize,
        ]
    }

    type RunCompiler = unsafe extern "system" fn(*const String, usize, *mut u8, *const usize);

    unsafe fn call_run_compiler(entry: *mut c_void, args: &[String], vtable: &[usize; 7]) {
        let mut callbacks = [0u8; 16];
        let call: RunCompiler = unsafe { std::mem::transmute(entry) };
        unsafe {
            call(
                args.as_ptr(),
                args.len(),
                callbacks.as_mut_ptr(),
                vtable.as_ptr(),
            );
        }
    }

    pub(super) fn run_worker() -> ! {
        let dll = std::env::var_os(DLL_ENV);
        let token = std::env::var(TOKEN_ENV).ok();
        // The worker control variables must not be visible to rustc, so its
        // environment matches a normal replay invocation exactly.
        std::env::remove_var(WORKER_ENV);
        std::env::remove_var(DLL_ENV);
        std::env::remove_var(TOKEN_ENV);
        let Some(dll) = dll else {
            eprintln!("iron dev rustc worker: missing driver DLL");
            std::process::exit(2);
        };
        let Some(token) = token else {
            eprintln!("iron dev rustc worker: missing token");
            std::process::exit(2);
        };
        let args: Vec<String> = match std::env::args_os()
            .map(OsString::into_string)
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(args) => args,
            Err(_) => {
                eprintln!("iron dev rustc worker: arguments are not Unicode");
                std::process::exit(2);
            }
        };
        let wide: Vec<u16> = dll.encode_wide().chain(std::iter::once(0)).collect();
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            eprintln!("iron dev rustc worker: could not load driver DLL");
            std::process::exit(2);
        }
        let entry = match unsafe { find_run_compiler(module) } {
            Ok(entry) => entry,
            Err(error) => {
                eprintln!("iron dev rustc worker: {error}");
                std::process::exit(2);
            }
        };
        let vtable = callback_vtable();
        let mut stdin = std::io::stdin();
        let mut command = [0u8; 1];
        loop {
            match stdin.read(&mut command) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            unsafe { call_run_compiler(entry, &args, &vtable) };
            let marker = format!("\n__{token}DONE__\n");
            let _ = std::io::stderr().write_all(marker.as_bytes());
            let _ = std::io::stderr().flush();
        }
        std::process::exit(0);
    }

    fn find_driver_dll(rustc: &Path) -> Result<PathBuf, String> {
        let rustc = std::fs::canonicalize(rustc).unwrap_or_else(|_| rustc.to_path_buf());
        let directory = rustc
            .parent()
            .ok_or_else(|| "rustc path has no parent directory".to_string())?;
        let entries = std::fs::read_dir(directory)
            .map_err(|error| format!("could not read rustc directory: {error}"))?;
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    return false;
                };
                name.starts_with("rustc_driver-")
                    && path
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("dll"))
            })
            .collect();
        candidates.sort();
        if candidates.len() == 1 {
            Ok(candidates.remove(0))
        } else if candidates.is_empty() {
            Err("no rustc_driver DLL next to rustc".to_string())
        } else {
            Err("multiple rustc_driver DLLs next to rustc".to_string())
        }
    }

    fn worker_token() -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        format!("IRONWORKER-{}-{nanos}", std::process::id())
    }

    fn marker_bytes(token: &str) -> Vec<u8> {
        format!("__{token}DONE__").into_bytes()
    }

    fn contains_marker(buffer: &[u8], marker: &[u8]) -> bool {
        buffer.len() >= marker.len() && buffer.windows(marker.len()).any(|window| window == marker)
    }

    pub(in crate::dev) struct Worker {
        child: Child,
        stdin: Option<ChildStdin>,
        receiver: Receiver<Vec<u8>>,
        reader: Option<std::thread::JoinHandle<()>>,
        token: String,
        args: Vec<OsString>,
        cwd: PathBuf,
        env: Vec<(OsString, OsString)>,
        alive: bool,
    }

    impl Worker {
        pub(in crate::dev) fn start(invocation: &replay::Invocation) -> Result<Worker, String> {
            if invocation
                .args
                .iter()
                .any(|argument| argument.to_str().is_none())
            {
                return Err("hot slice arguments are not Unicode".to_string());
            }
            let rustc = Path::new(&invocation.rustc);
            let dll = find_driver_dll(rustc)?;
            let executable = std::env::current_exe()
                .map_err(|error| format!("could not find iron executable: {error}"))?;
            let token = worker_token();
            let mut command = Command::new(executable);
            command
                .args(&invocation.args)
                .current_dir(&invocation.cwd)
                .env_clear()
                .envs(invocation.env.iter().map(|(key, value)| (key, value)))
                .env(WORKER_ENV, "1")
                .env(DLL_ENV, &dll)
                .env(TOKEN_ENV, &token)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            let mut child = command
                .spawn()
                .map_err(|error| format!("could not start rustc worker: {error}"))?;
            let stdin = child.stdin.take();
            let stderr = child
                .stderr
                .take()
                .ok_or_else(|| "rustc worker stderr pipe is missing".to_string())?;
            let (sender, receiver) = mpsc::channel();
            let reader = std::thread::spawn(move || {
                let mut stderr = stderr;
                let mut buffer = [0u8; 4096];
                loop {
                    match stderr.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => {
                            if sender.send(buffer[..count].to_vec()).is_err() {
                                break;
                            }
                        }
                    }
                }
            });
            Ok(Worker {
                child,
                stdin,
                receiver,
                reader: Some(reader),
                token,
                args: invocation.args.clone(),
                cwd: invocation.cwd.clone(),
                env: invocation.env.clone(),
                alive: true,
            })
        }

        pub(in crate::dev) fn compile(
            &mut self,
            invocation: &replay::Invocation,
        ) -> Result<(), String> {
            if !self.alive {
                return Err("rustc worker is not running".to_string());
            }
            if self.args != invocation.args
                || self.cwd != invocation.cwd
                || self.env != invocation.env
            {
                self.stop();
                return Err("rustc worker invocation changed".to_string());
            }
            let marker = marker_bytes(&self.token);
            let Some(stdin) = self.stdin.as_mut() else {
                self.stop();
                return Err("rustc worker stdin is closed".to_string());
            };
            if let Err(error) = stdin.write_all(b"c").and_then(|()| stdin.flush()) {
                self.stop();
                return Err(format!("rustc worker write failed: {error}"));
            }
            let deadline = Instant::now() + COMPILE_TIMEOUT;
            let mut carry: Vec<u8> = Vec::new();
            let outcome = loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break Err("rustc worker timed out".to_string());
                }
                match self.receiver.recv_timeout(remaining) {
                    Ok(chunk) => {
                        carry.extend_from_slice(&chunk);
                        if contains_marker(&carry, &marker) {
                            break Ok(());
                        }
                        if carry.len() >= marker.len() {
                            let keep = marker.len() - 1;
                            let start = carry.len() - keep;
                            carry.drain(..start);
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        break Err("rustc worker timed out".to_string());
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        break Err("rustc worker exited".to_string());
                    }
                }
            };
            if outcome.is_err() {
                self.stop();
            }
            outcome
        }

        fn stop(&mut self) {
            if !self.alive {
                return;
            }
            self.alive = false;
            self.stdin.take();
            let _ = self.child.kill();
            let _ = self.child.wait();
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            self.stop();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn run_compiler_export_matching_accepts_hash_changes_only() {
            assert!(is_run_compiler_name(
                "_RNvCscjY8YunJP0m_17rustc_driver_impl12run_compiler"
            ));
            assert!(is_run_compiler_name(
                "_RNvCsDifferentHash_17rustc_driver_impl12run_compiler"
            ));
            assert!(!is_run_compiler_name(
                "_RINvCsdywZy7Mgswm_10rustc_span24set_session_globals_thenNCNvCscjY8YunJP0m_17rustc_driver_impl12run_compiler0E"
            ));
            assert!(!is_run_compiler_name("main"));
        }

        #[test]
        fn marker_search_handles_split_chunks_and_partial_prefixes() {
            let marker = marker_bytes("TOKEN");
            assert!(contains_marker(b"prefix __TOKEN", &marker) == false);
            assert!(contains_marker(b"prefix __TOKENDONE__ suffix", &marker));
            assert!(contains_marker(b"__TOKENDONE__", &marker));
        }

        #[test]
        fn worker_token_is_nonempty_and_changes() {
            let first = worker_token();
            let second = worker_token();
            assert!(first.contains("IRONWORKER-"));
            assert_ne!(first, second);
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use imp::Worker;

#[cfg(not(all(windows, target_arch = "x86_64")))]
pub(super) struct Worker {
    _private: (),
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
impl Worker {
    pub(super) fn start(_invocation: &replay::Invocation) -> Result<Worker, String> {
        Err("persistent rustc worker needs Windows x86_64".to_string())
    }

    pub(super) fn compile(&mut self, _invocation: &replay::Invocation) -> Result<(), String> {
        Err("persistent rustc worker needs Windows x86_64".to_string())
    }
}
