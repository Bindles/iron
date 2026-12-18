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
        fn VirtualQuery(
            address: *const c_void,
            buffer: *mut MemoryBasicInformation,
            length: usize,
        ) -> usize;
    }

    fn read_u16(image: &[u8], offset: usize) -> Result<u16, String> {
        let end = offset
            .checked_add(2)
            .ok_or_else(|| "rustc driver PE header is malformed".to_string())?;
        let bytes = image
            .get(offset..end)
            .ok_or_else(|| "rustc driver PE header is truncated".to_string())?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn read_u32(image: &[u8], offset: usize) -> Result<u32, String> {
        let end = offset
            .checked_add(4)
            .ok_or_else(|| "rustc driver PE header is malformed".to_string())?;
        let bytes = image
            .get(offset..end)
            .ok_or_else(|| "rustc driver PE header is truncated".to_string())?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn is_run_compiler_name(name: &str) -> bool {
        name.contains("rustc_driver_impl")
            && (name.ends_with("17rustc_driver_impl12run_compiler")
                || name.contains("17rustc_driver_impl12run_compilerE"))
    }

    /// Return the name bytes of the exported `rustc_driver_impl::run_compiler`
    /// symbol from a mapped PE image. Every offset comes from the file, so all
    /// reads are bounds-checked against the mapped image size. The crate hash
    /// in the v0 symbol changes between toolchains, so the name is matched by
    /// shape rather than exactly.
    fn find_run_compiler_name(image: &[u8]) -> Result<Vec<u8>, String> {
        let pe = read_u32(image, 0x3c)? as usize;
        let signature_end = pe
            .checked_add(4)
            .ok_or_else(|| "rustc driver has no PE header".to_string())?;
        if image.get(pe..signature_end) != Some(b"PE\0\0".as_slice()) {
            return Err("rustc driver has no PE header".to_string());
        }
        let coff = signature_end;
        let sections = read_u16(image, coff + 2)? as usize;
        let optional_size = read_u16(image, coff + 16)? as usize;
        let optional = coff
            .checked_add(20)
            .ok_or_else(|| "rustc driver PE header is malformed".to_string())?;
        let magic = read_u16(image, optional)?;
        let directory_offset = match magic {
            0x20b => 112,
            0x10b => 96,
            _ => return Err("rustc driver has an unknown PE format".to_string()),
        };
        if sections == 0 || optional_size < directory_offset + 8 {
            return Err("rustc driver exports no run_compiler symbol".to_string());
        }
        let directories = optional
            .checked_add(directory_offset)
            .ok_or_else(|| "rustc driver PE header is malformed".to_string())?;
        let export_rva = read_u32(image, directories)? as usize;
        if export_rva == 0 {
            return Err("rustc driver exports no run_compiler symbol".to_string());
        }
        let names_count_offset = export_rva
            .checked_add(24)
            .ok_or_else(|| "rustc driver export table is malformed".to_string())?;
        let names_rva_offset = export_rva
            .checked_add(32)
            .ok_or_else(|| "rustc driver export table is malformed".to_string())?;
        let names_count = read_u32(image, names_count_offset)? as usize;
        let names_rva = read_u32(image, names_rva_offset)? as usize;
        if names_rva == 0 || names_count == 0 || names_count > 200_000 {
            return Err("rustc driver export table is empty".to_string());
        }
        for index in 0..names_count {
            let entry_offset = names_rva
                .checked_add(index * 4)
                .ok_or_else(|| "rustc driver export table is malformed".to_string())?;
            let name_rva = read_u32(image, entry_offset)? as usize;
            if name_rva == 0 || name_rva >= image.len() {
                continue;
            }
            let tail = &image[name_rva..];
            let scan = &tail[..tail.len().min(512)];
            let Some(length) = scan.iter().position(|&byte| byte == 0) else {
                continue;
            };
            let bytes = &scan[..length];
            let Ok(name) = std::str::from_utf8(bytes) else {
                continue;
            };
            if is_run_compiler_name(name) {
                return Ok(bytes.to_vec());
            }
        }
        Err("rustc driver exports no run_compiler symbol".to_string())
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

        fn synthetic_pe(export_name: &str) -> Vec<u8> {
            let mut image = vec![0u8; 0x400];
            image[0..2].copy_from_slice(b"MZ");
            image[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
            image[0x80..0x84].copy_from_slice(b"PE\0\0");
            let coff = 0x84;
            image[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
            image[coff + 16..coff + 18].copy_from_slice(&240u16.to_le_bytes());
            let optional = coff + 20;
            image[optional..optional + 2].copy_from_slice(&0x20bu16.to_le_bytes());
            image[optional + 56..optional + 60].copy_from_slice(&0x400u32.to_le_bytes());
            image[optional + 112..optional + 116].copy_from_slice(&0x180u32.to_le_bytes());
            let export = 0x180usize;
            image[export + 24..export + 28].copy_from_slice(&1u32.to_le_bytes());
            image[export + 32..export + 36].copy_from_slice(&0x1c0u32.to_le_bytes());
            image[0x1c0..0x1c4].copy_from_slice(&0x1e0u32.to_le_bytes());
            image[0x1e0..0x1e0 + export_name.len()].copy_from_slice(export_name.as_bytes());
            image
        }

        #[test]
        fn pe_export_parser_finds_run_compiler_and_checks_bounds() {
            let name = "_RNvCscjY8YunJP0m_17rustc_driver_impl12run_compiler";
            let image = synthetic_pe(name);
            assert_eq!(find_run_compiler_name(&image).unwrap(), name.as_bytes());
            assert!(find_run_compiler_name(&image[..0x80]).is_err());
            let mut no_signature = image.clone();
            no_signature[0x80..0x84].copy_from_slice(b"XX\0\0");
            assert!(find_run_compiler_name(&no_signature).is_err());
            let mut empty_names = image.clone();
            empty_names[0x180 + 24..0x180 + 28].copy_from_slice(&0u32.to_le_bytes());
            assert!(find_run_compiler_name(&empty_names).is_err());
            let mut huge_names = image.clone();
            huge_names[0x180 + 24..0x180 + 28].copy_from_slice(&200_001u32.to_le_bytes());
            assert!(find_run_compiler_name(&huge_names).is_err());
            let mut bad_name_rva = image.clone();
            bad_name_rva[0x180 + 32..0x180 + 36].copy_from_slice(&0xffff_fff0u32.to_le_bytes());
            assert!(find_run_compiler_name(&bad_name_rva).is_err());
            let mut no_name = image;
            no_name[0x1c0..0x1c4].copy_from_slice(&0x3ffu32.to_le_bytes());
            assert!(find_run_compiler_name(&no_name).is_err());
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
