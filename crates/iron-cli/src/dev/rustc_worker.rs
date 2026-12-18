//! A persistent rustc worker for hot slices (controller and route).
//!
//! On Windows x86_64 the `rustc` launcher is a small executable that loads
//! `rustc_driver-<hash>.dll` once and calls its `run_compiler` entry. A fresh
//! process pays that startup cost (and the first-call page-in of the compiler
//! DLL) on every hot edit. Each worker keeps one child process alive, loads the
//! driver DLL once, and calls the exported `run_compiler` symbol again for
//! each edit; the hot-slice arguments, source path, output directory and
//! incremental directory stay fixed for the whole session. Controller edits and
//! route edits use separate workers with separate fixed arguments.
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
const PRIORITY_ENV: &str = "IRON_DEV_WORKER_PRIORITY";

/// Default Windows priority class for hot-slice workers. Under 16 concurrent
/// GET workers, above-normal soak runs held the loaded/unloaded compile ratio
/// near 1.36-1.41, versus 1.44-1.61 at normal; below-normal was worse and high
/// was similar. Set `IRON_DEV_WORKER_PRIORITY` (`idle`, `below`, `normal`,
/// `above`, `high`) to override it.
pub(super) const DEFAULT_WORKER_PRIORITY: &str = "above";

/// Default idle time before a resident worker child is stopped to release
/// its loaded compiler DLL memory. A later edit starts a new worker.
pub(super) const DEFAULT_IDLE_TIMEOUT_MS: u64 = 300_000;

/// Parse `IRON_DEV_WORKER_IDLE_MS`. Missing, zero, negative, or malformed
/// values use the five-minute default.
pub(super) fn parse_idle_timeout_ms(value: Option<&str>) -> u64 {
    value
        .and_then(|text| text.trim().parse::<u64>().ok())
        .filter(|millis| *millis > 0)
        .unwrap_or(DEFAULT_IDLE_TIMEOUT_MS)
}

pub(super) fn idle_timeout_from_env() -> std::time::Duration {
    let value = std::env::var("IRON_DEV_WORKER_IDLE_MS").ok();
    std::time::Duration::from_millis(parse_idle_timeout_ms(value.as_deref()))
}

/// Map `IRON_DEV_WORKER_PRIORITY` to a Windows `SetPriorityClass` constant.
/// An unknown value leaves the worker at normal priority.
pub(super) fn worker_priority_class(value: &str) -> Option<u32> {
    match value.trim().to_ascii_lowercase().as_str() {
        "idle" => Some(0x40),
        "below" | "below-normal" => Some(0x4000),
        "normal" => Some(0x20),
        "above" | "above-normal" => Some(0x8000),
        "high" => Some(0x80),
        _ => None,
    }
}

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
    use super::super::rustc_worker_pe::{find_run_compiler_name, read_u16, read_u32};
    use super::{
        worker_priority_class, DEFAULT_WORKER_PRIORITY, DLL_ENV, PRIORITY_ENV, TOKEN_ENV,
        WORKER_ENV,
    };
    use crate::dev::replay;
    use std::ffi::{c_void, CString, OsString};
    use std::io::{Read as _, Write as _};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    const COMPILE_TIMEOUT: Duration = Duration::from_secs(30);

    #[repr(C)]
    struct MemoryBasicInformation {
        base_address: *mut c_void,
        allocation_base: *mut c_void,
        allocation_protect: u32,
        _padding0: u32,
        region_size: usize,
        state: u32,
        protect: u32,
        kind: u32,
        _padding1: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn GetCurrentProcess() -> *mut c_void;
        fn SetPriorityClass(process: *mut c_void, class: u32) -> i32;
        fn VirtualQuery(
            address: *const c_void,
            buffer: *mut MemoryBasicInformation,
            length: usize,
        ) -> usize;
    }

    fn module_image(module: *mut c_void) -> Result<&'static [u8], String> {
        let mut info = std::mem::MaybeUninit::<MemoryBasicInformation>::zeroed();
        let size = std::mem::size_of::<MemoryBasicInformation>();
        let written = unsafe { VirtualQuery(module.cast(), info.as_mut_ptr(), size) };
        if written < size {
            return Err("rustc driver module has no memory information".to_string());
        }
        let info = unsafe { info.assume_init() };
        let base = module.cast::<u8>();
        if base.is_null() || info.region_size < 0x40 {
            return Err("rustc driver module is empty".to_string());
        }
        // Read only the first mapped page for headers, then bound the image
        // slice by the PE SizeOfImage field so export offsets cannot reach
        // beyond the image. VirtualQuery reports one protection region, not
        // the whole image, so confirm the last image page belongs to the same
        // allocation instead of comparing with the first region size.
        let header_len = info.region_size.min(0x1000);
        let header = unsafe { std::slice::from_raw_parts(base, header_len) };
        let pe = read_u32(header, 0x3c)? as usize;
        let coff = pe
            .checked_add(4)
            .ok_or_else(|| "rustc driver PE header is malformed".to_string())?;
        let optional = coff
            .checked_add(20)
            .ok_or_else(|| "rustc driver PE header is malformed".to_string())?;
        let size_field = coff
            .checked_add(16)
            .ok_or_else(|| "rustc driver PE header is malformed".to_string())?;
        let optional_size = read_u16(header, size_field)? as usize;
        if optional_size < 60 {
            return Err("rustc driver PE header is truncated".to_string());
        }
        let magic = read_u16(header, optional)?;
        if magic != 0x20b && magic != 0x10b {
            return Err("rustc driver has an unknown PE format".to_string());
        }
        let image_size = read_u32(header, optional + 56)? as usize;
        if image_size < 0x40 {
            return Err("rustc driver PE image size is invalid".to_string());
        }
        let mut tail = std::mem::MaybeUninit::<MemoryBasicInformation>::zeroed();
        let last = unsafe { base.add(image_size - 1) };
        let written = unsafe { VirtualQuery(last.cast(), tail.as_mut_ptr(), size) };
        if written < size {
            return Err("rustc driver PE image is not mapped".to_string());
        }
        let tail = unsafe { tail.assume_init() };
        if tail.allocation_base != info.allocation_base {
            return Err("rustc driver PE image size is invalid".to_string());
        }
        Ok(unsafe { std::slice::from_raw_parts(base, image_size) })
    }

    /// Find the exported `rustc_driver_impl::run_compiler` symbol in a loaded
    /// driver DLL and resolve its address with `GetProcAddress`.
    unsafe fn find_run_compiler(module: *mut c_void) -> Result<*mut c_void, String> {
        let image = module_image(module)?;
        let bytes = find_run_compiler_name(image)?;
        let c_name = CString::new(bytes)
            .map_err(|_| "rustc driver export name has a NUL byte".to_string())?;
        let entry = unsafe { GetProcAddress(module, c_name.as_ptr().cast::<u8>()) };
        if entry.is_null() {
            Err("rustc driver exports no run_compiler symbol".to_string())
        } else {
            Ok(entry)
        }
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
        let priority = std::env::var(PRIORITY_ENV).ok();
        // The worker control variables must not be visible to rustc, so its
        // environment matches a normal replay invocation exactly.
        std::env::remove_var(WORKER_ENV);
        std::env::remove_var(DLL_ENV);
        std::env::remove_var(TOKEN_ENV);
        std::env::remove_var(PRIORITY_ENV);
        let Some(dll) = dll else {
            eprintln!("iron dev rustc worker: missing driver DLL");
            std::process::exit(2);
        };
        let Some(token) = token else {
            eprintln!("iron dev rustc worker: missing token");
            std::process::exit(2);
        };
        if let Some(value) = priority {
            match worker_priority_class(&value) {
                Some(class) => {
                    unsafe {
                        SetPriorityClass(GetCurrentProcess(), class);
                    }
                }
                None => eprintln!("iron dev rustc worker: unknown priority {value}"),
            }
        }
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
        pub(in crate::dev) fn start(
            invocation: &replay::Invocation,
            executable: Option<&Path>,
        ) -> Result<Worker, String> {
            if invocation
                .args
                .iter()
                .any(|argument| argument.to_str().is_none())
            {
                return Err("hot slice arguments are not Unicode".to_string());
            }
            let rustc = Path::new(&invocation.rustc);
            let dll = find_driver_dll(rustc)?;
            let executable = match executable {
                Some(path) => path.to_path_buf(),
                None => std::env::current_exe()
                    .map_err(|error| format!("could not find iron executable: {error}"))?,
            };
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
            let priority = std::env::var_os(PRIORITY_ENV)
                .unwrap_or_else(|| OsString::from(DEFAULT_WORKER_PRIORITY));
            command.env(PRIORITY_ENV, priority);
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

        #[cfg(test)]
        fn pid(&self) -> u32 {
            self.child.id()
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

    /// Owns one resident rustc worker and its fallback policy. Setup and
    /// compile paths both use this owner, so worker startup, failure fallback,
    /// prestarted replacement, session disablement and idle expiry live here.
    pub(in crate::dev) struct WorkerSession {
        invocation: replay::Invocation,
        worker: Option<Worker>,
        unavailable: bool,
        keep_replacement_on_failure: bool,
        idle_timeout: Duration,
        last_used: Instant,
        executable: Option<PathBuf>,
    }

    impl WorkerSession {
        pub(in crate::dev) fn new(
            invocation: replay::Invocation,
            keep_replacement_on_failure: bool,
            idle_timeout: Duration,
        ) -> WorkerSession {
            WorkerSession::with_executable(
                invocation,
                keep_replacement_on_failure,
                idle_timeout,
                None,
            )
        }

        pub(in crate::dev) fn with_executable(
            invocation: replay::Invocation,
            keep_replacement_on_failure: bool,
            idle_timeout: Duration,
            executable: Option<PathBuf>,
        ) -> WorkerSession {
            WorkerSession {
                invocation,
                worker: None,
                unavailable: false,
                keep_replacement_on_failure,
                idle_timeout,
                last_used: Instant::now(),
                executable,
            }
        }

        fn start_worker(&mut self) -> Result<(), String> {
            if self.unavailable {
                return Err("rustc worker is disabled for this session".to_string());
            }
            match Worker::start(&self.invocation, self.executable.as_deref()) {
                Ok(started) => {
                    self.worker = Some(started);
                    self.last_used = Instant::now();
                    Ok(())
                }
                Err(reason) => {
                    self.unavailable = true;
                    Err(reason)
                }
            }
        }

        /// Start the worker and run the warm compile. A failed warm compile
        /// disables the worker for the session so setup uses normal rustc.
        pub(in crate::dev) fn warm(
            &mut self,
            label: &str,
            valid: impl FnOnce() -> bool,
        ) -> Result<(), String> {
            if let Err(reason) = self.start_worker() {
                if crate::dev::timing_enabled() {
                    eprintln!(
                        "[iron dev timing] hot slice {label} rustc worker unavailable: {reason}"
                    );
                }
                return Err(reason);
            }
            let compiled = self
                .worker
                .as_mut()
                .expect("worker was started")
                .compile(&self.invocation);
            match compiled {
                Ok(()) if valid() => {
                    self.last_used = Instant::now();
                    Ok(())
                }
                Ok(()) => {
                    self.worker = None;
                    self.unavailable = true;
                    let reason = "warm compile produced no objects".to_string();
                    if crate::dev::timing_enabled() {
                        eprintln!(
                            "[iron dev timing] hot slice {label} rustc worker failed: {reason}"
                        );
                    }
                    Err(reason)
                }
                Err(reason) => {
                    self.worker = None;
                    self.unavailable = true;
                    if crate::dev::timing_enabled() {
                        eprintln!(
                            "[iron dev timing] hot slice {label} rustc worker failed: {reason}"
                        );
                    }
                    Err(reason)
                }
            }
        }

        pub(in crate::dev) fn compile(
            &mut self,
        ) -> std::io::Result<replay::InvocationResult> {
            if self.worker.is_none() && !self.unavailable {
                if let Err(reason) = self.start_worker() {
                    if crate::dev::timing_enabled() {
                        eprintln!(
                            "[iron dev timing] hot slice rustc worker unavailable: {reason}"
                        );
                    }
                }
            }
            if let Some(active) = self.worker.as_mut() {
                match active.compile(&self.invocation) {
                    Ok(()) => {
                        self.last_used = Instant::now();
                        return Ok(replay::InvocationResult::Success { linked: None });
                    }
                    Err(reason) => {
                        if crate::dev::timing_enabled() {
                            eprintln!(
                                "[iron dev timing] hot slice rustc worker stopped: {reason}"
                            );
                        }
                        self.worker = None;
                        // Start a replacement now so its DLL page-in overlaps
                        // the normal rustc fallback. Keep it only if the edit
                        // failed to build; then the next edit can use the warm
                        // worker again. Route failures retire the hot plan, so
                        // they skip this spawn.
                        let replacement = if self.unavailable
                            || !self.keep_replacement_on_failure
                        {
                            None
                        } else {
                            match Worker::start(
                                &self.invocation,
                                self.executable.as_deref(),
                            ) {
                                Ok(started) => Some(started),
                                Err(reason) => {
                                    if crate::dev::timing_enabled() {
                                        eprintln!(
                                            "[iron dev timing] hot slice rustc worker unavailable: {reason}"
                                        );
                                    }
                                    self.unavailable = true;
                                    None
                                }
                            }
                        };
                        let fallback = replay::run_invocation(&self.invocation)?;
                        if matches!(fallback, replay::InvocationResult::Success { .. }) {
                            self.unavailable = true;
                        } else {
                            self.worker = replacement;
                            if self.worker.is_some() {
                                self.last_used = Instant::now();
                            }
                        }
                        return Ok(fallback);
                    }
                }
            }
            self.last_used = Instant::now();
            replay::run_invocation(&self.invocation)
        }

        /// Stop a resident worker after the idle timeout. Returns true when a
        /// worker process was stopped; a later compile starts a new one.
        pub(in crate::dev) fn expire_idle(&mut self, now: Instant) -> bool {
            if self.worker.is_some()
                && now.saturating_duration_since(self.last_used) >= self.idle_timeout
            {
                self.worker = None;
                if crate::dev::timing_enabled() {
                    eprintln!(
                        "[iron dev timing] hot slice rustc worker stopped after idle timeout"
                    );
                }
                true
            } else {
                false
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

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

        fn test_iron_exe() -> PathBuf {
            if let Some(path) = std::env::var_os("IRON_DEV_WORKER_TEST_EXE") {
                return PathBuf::from(path);
            }
            let exe = std::env::current_exe().expect("current test executable");
            let name = format!("iron{}", std::env::consts::EXE_SUFFIX);
            if exe.file_stem().and_then(|stem| stem.to_str()) == Some("iron") {
                return exe;
            }
            for ancestor in exe.ancestors().skip(1).take(8) {
                let candidate = ancestor.join(&name);
                if candidate.is_file() {
                    return candidate;
                }
            }
            panic!(
                "iron binary is missing in the target debug directory; run cargo build -p iron-cli --bin iron first"
            );
        }

        fn rustc_from_sysroot() -> PathBuf {
            let output = Command::new("rustc")
                .args(["--print", "sysroot"])
                .output()
                .expect("rustc --print sysroot");
            assert!(output.status.success(), "rustc --print sysroot failed");
            let sysroot = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let rustc = Path::new(&sysroot)
                .join("bin")
                .join(format!("rustc{}", std::env::consts::EXE_SUFFIX));
            assert!(
                rustc.is_file(),
                "toolchain rustc is missing at {}",
                rustc.display()
            );
            rustc
        }

        fn write_probe(path: &Path, message: &str) {
            std::fs::write(
                path,
                format!("fn main() {{ println!(\"{message}\"); }}\n"),
            )
            .expect("write probe source");
        }

        fn run_probe(out_dir: &Path) -> String {
            let exe = out_dir.join(format!("worker_probe{}", std::env::consts::EXE_SUFFIX));
            let output = Command::new(&exe).output().expect("run compiled probe");
            assert!(output.status.success(), "probe exited with {}", output.status);
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }

        #[test]
        fn worker_session_lifecycle_uses_real_compiles_and_missing_dll_fallback() {
            let iron = test_iron_exe();
            let rustc = rustc_from_sysroot();
            let root = std::env::temp_dir().join(format!(
                "iron-worker-session-test-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            let out_dir = root.join("out");
            let missing_dir = root.join("missing");
            std::fs::create_dir_all(&out_dir).expect("create out dir");
            std::fs::create_dir_all(&missing_dir).expect("create missing dir");
            let source = root.join("probe.rs");
            let invocation = replay::Invocation {
                rustc: rustc.into_os_string(),
                cwd: root.clone(),
                args: vec![
                    OsString::from("--crate-name"),
                    OsString::from("worker_probe"),
                    OsString::from("--edition=2021"),
                    source.clone().into_os_string(),
                    OsString::from("--crate-type"),
                    OsString::from("bin"),
                    OsString::from("--emit=link"),
                    OsString::from("-C"),
                    OsString::from("opt-level=0"),
                    OsString::from("-C"),
                    OsString::from("debuginfo=0"),
                    OsString::from("--out-dir"),
                    out_dir.clone().into_os_string(),
                ],
                env: std::env::vars_os().collect(),
            };
            let probe = out_dir.join(format!("worker_probe{}", std::env::consts::EXE_SUFFIX));
            let mut session = WorkerSession::with_executable(
                invocation.clone(),
                true,
                Duration::from_secs(60),
                Some(iron.clone()),
            );

            write_probe(&source, "worker-one");
            session
                .warm("test", || probe.is_file())
                .expect("first real compile through the worker");
            let first_pid = session.worker.as_ref().expect("worker").pid();
            assert_eq!(run_probe(&out_dir), "worker-one");

            write_probe(&source, "worker-two-longer");
            match session.compile().expect("second compile") {
                replay::InvocationResult::Success { .. } => {}
                replay::InvocationResult::Failed { message } => {
                    panic!("second real compile failed: {message}")
                }
            }
            let second_pid = session
                .worker
                .as_ref()
                .expect("worker must stay alive after a successful compile")
                .pid();
            assert_eq!(first_pid, second_pid, "worker process must be reused");
            assert_eq!(run_probe(&out_dir), "worker-two-longer");

            std::fs::write(
                &source,
                "fn main() { compile_error!(\"worker-session-error\"); }\n",
            )
            .expect("write broken source");
            match session.compile().expect("compile error fallback") {
                replay::InvocationResult::Failed { message } => {
                    assert!(
                        message.contains("worker-session-error"),
                        "fallback diagnostic lost the real compiler error: {message}"
                    );
                }
                replay::InvocationResult::Success { .. } => {
                    panic!("compile_error source must fail via the rustc fallback")
                }
            }
            let replacement_pid = session
                .worker
                .as_ref()
                .expect("a prestarted replacement worker must be kept after a failed edit")
                .pid();
            assert_ne!(
                replacement_pid, first_pid,
                "the aborted worker must be replaced"
            );
            assert!(!session.unavailable);

            write_probe(&source, "worker-recovered");
            match session.compile().expect("recovery compile") {
                replay::InvocationResult::Success { .. } => {}
                replay::InvocationResult::Failed { message } => {
                    panic!("recovery compile failed: {message}")
                }
            }
            assert_eq!(
                session
                    .worker
                    .as_ref()
                    .expect("recovered worker")
                    .pid(),
                replacement_pid,
                "recovery must use the prestarted replacement worker"
            );
            assert_eq!(run_probe(&out_dir), "worker-recovered");

            let missing_rustc = missing_dir.join(format!("rustc{}", std::env::consts::EXE_SUFFIX));
            let missing_invocation = replay::Invocation {
                rustc: missing_rustc.into_os_string(),
                ..invocation.clone()
            };
            let mut missing_session = WorkerSession::with_executable(
                missing_invocation,
                true,
                Duration::from_secs(60),
                Some(iron.clone()),
            );
            let missing_error = missing_session
                .warm("missing-dll", || true)
                .expect_err("a missing rustc_driver DLL must fail worker setup");
            assert!(
                missing_error.contains("no rustc_driver DLL next to rustc"),
                "unexpected missing-driver error: {missing_error}"
            );
            assert!(missing_session.unavailable);
            assert!(missing_session.worker.is_none());

            // A corrupt driver DLL next to rustc passes discovery, so the
            // worker process spawns and then exits 2 on LoadLibraryW. The
            // session must fall back to normal rustc and disable the worker.
            let bad_toolchain = root.join("bad-toolchain");
            std::fs::create_dir_all(&bad_toolchain).expect("create bad toolchain dir");
            let real_rustc = Path::new(&invocation.rustc).to_path_buf();
            let fake_rustc = bad_toolchain.join(format!("rustc{}", std::env::consts::EXE_SUFFIX));
            if std::fs::hard_link(&real_rustc, &fake_rustc).is_err() {
                std::fs::copy(&real_rustc, &fake_rustc).expect("copy rustc for DLL test");
            }
            std::fs::write(
                bad_toolchain.join("rustc_driver-corrupt.dll"),
                b"not a PE image",
            )
            .expect("write corrupt driver DLL");
            let sysroot = real_rustc
                .parent()
                .and_then(Path::parent)
                .expect("toolchain sysroot")
                .to_path_buf();
            let mut bad_args = invocation.args.clone();
            bad_args.push(OsString::from("--sysroot"));
            bad_args.push(sysroot.into_os_string());
            let bad_invocation = replay::Invocation {
                rustc: fake_rustc.into_os_string(),
                args: bad_args,
                ..invocation.clone()
            };
            let mut dll_session = WorkerSession::with_executable(
                bad_invocation,
                true,
                Duration::from_secs(60),
                Some(iron.clone()),
            );
            write_probe(&source, "worker-dll-fallback");
            match dll_session
                .compile()
                .expect("corrupt-DLL worker fallback compile")
            {
                replay::InvocationResult::Success { .. } => {}
                replay::InvocationResult::Failed { message } => {
                    panic!("corrupt-DLL fallback compile failed: {message}")
                }
            }
            assert!(dll_session.unavailable);
            assert!(dll_session.worker.is_none());
            assert_eq!(run_probe(&out_dir), "worker-dll-fallback");

            let output = Command::new(&iron)
                .arg("--version")
                .env(WORKER_ENV, "1")
                .env(DLL_ENV, missing_dir.join("absent-rustc_driver.dll"))
                .env(TOKEN_ENV, "TESTTOKEN")
                .stdin(Stdio::null())
                .output()
                .expect("spawn worker with missing driver DLL");
            assert_eq!(output.status.code(), Some(2));
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("could not load driver DLL"),
                "missing DLL worker diagnostic: {stderr}"
            );

            drop(session);
            drop(missing_session);
            for _ in 0..20 {
                if std::fs::remove_dir_all(&root).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use imp::WorkerSession;

#[cfg(not(all(windows, target_arch = "x86_64")))]
pub(super) struct WorkerSession {
    invocation: replay::Invocation,
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
impl WorkerSession {
    pub(in crate::dev) fn new(
        invocation: replay::Invocation,
        _keep_replacement_on_failure: bool,
        _idle_timeout: std::time::Duration,
    ) -> WorkerSession {
        WorkerSession { invocation }
    }

    pub(in crate::dev) fn warm(
        &mut self,
        _label: &str,
        _valid: impl FnOnce() -> bool,
    ) -> Result<(), String> {
        Err("persistent rustc worker needs Windows x86_64".to_string())
    }

    pub(in crate::dev) fn compile(
        &mut self,
    ) -> std::io::Result<replay::InvocationResult> {
        replay::run_invocation(&self.invocation)
    }

    pub(in crate::dev) fn expire_idle(&mut self, _now: std::time::Instant) -> bool {
        false
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;

    #[test]
    fn idle_timeout_uses_default_for_missing_and_malformed_values() {
        assert_eq!(parse_idle_timeout_ms(None), DEFAULT_IDLE_TIMEOUT_MS);
        assert_eq!(parse_idle_timeout_ms(Some("")), DEFAULT_IDLE_TIMEOUT_MS);
        assert_eq!(parse_idle_timeout_ms(Some("0")), DEFAULT_IDLE_TIMEOUT_MS);
        assert_eq!(parse_idle_timeout_ms(Some("-5")), DEFAULT_IDLE_TIMEOUT_MS);
        assert_eq!(parse_idle_timeout_ms(Some("fast")), DEFAULT_IDLE_TIMEOUT_MS);
        assert_eq!(parse_idle_timeout_ms(Some(" 1500 ")), 1500);
    }

    #[test]
    fn worker_priority_names_map_to_windows_priority_classes() {
        assert_eq!(worker_priority_class("idle"), Some(0x40));
        assert_eq!(worker_priority_class("Below-Normal"), Some(0x4000));
        assert_eq!(worker_priority_class("normal"), Some(0x20));
        assert_eq!(worker_priority_class("above"), Some(0x8000));
        assert_eq!(worker_priority_class(DEFAULT_WORKER_PRIORITY), Some(0x8000));
        assert_eq!(worker_priority_class("high"), Some(0x80));
        assert_eq!(worker_priority_class("urgent"), None);
    }
}
