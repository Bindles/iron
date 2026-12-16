//! Thin-plugin rebuilds for `iron dev --refresh` on Windows GNU toolchains.
//!
//! When the application is a library plus binary with the standard `build`,
//! `routes::draw` and `migrations::all` shape, `iron dev` can keep one host
//! process alive. The host is compiled once from the captured binary rustc
//! invocation, with its symbols exported. A source edit compiles a fresh
//! plugin rlib with the captured library invocation and links it against a
//! reduced import library for the host. The plugin is loaded into the running
//! host and its router replaces the old one without restarting the process.
//! Old libraries stay mapped until the host exits, so requests still using a
//! previous generation never point at unloaded code. Setup and link failures,
//! and non-Windows hosts, fall back to the normal replay and process-swap path;
//! rustc diagnostics from the plugin compile keep the old generation serving.
//! Later generations reuse the host's `AppServices` and run `routes::draw` plus
//! `migrations::all`; setup done directly in the app's `build()` (beyond the
//! services) is not re-run, so apps that rely on that need the fallback path.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use super::replay;

const HOST_SOURCE: &str = include_str!("thin_host.rs");
const PLUGIN_PLUGIN_CRATE_SUFFIX: &str = "_thin_plugin";

/// System libraries the MinGW GNU runtime needs for a plugin DLL. The list
/// matches a gcc `-v` link of a Rust cdylib on x86_64-pc-windows-gnu.
const SYSTEM_LIBS: &[&str] = &[
    "-lws2_32",
    "-luserenv",
    "-lbcrypt",
    "-lntdll",
    "-ldbghelp",
    "-lsynchronization",
    "-ladvapi32",
    "-lole32",
    "-lshell32",
    "-lpsapi",
    "-lwsock32",
    "-liphlpapi",
    "-lmingw32",
    "-lgcc_s",
    "-lgcc",
    "-lmingwex",
    "-lmsvcrt",
    "-lkernel32",
    "-lpthread",
    "-ladvapi32",
    "-lshell32",
    "-luser32",
    "-lkernel32",
    "-lmingw32",
    "-lgcc_s",
    "-lgcc",
    "-lmingwex",
    "-lmsvcrt",
    "-lkernel32",
];

/// A persistent thin host process owned by `iron dev`.
pub(super) struct Host {
    /// Private loopback port the host serves on.
    pub(super) port: u16,
    /// Built host executable.
    pub(super) host_exe: PathBuf,
    initial_dll: PathBuf,
    work_dir: PathBuf,
    app_root: PathBuf,
    crate_name: String,
    lib_invocation: replay::Invocation,
    bin_env: Vec<(OsString, OsString)>,
    cwd: PathBuf,
    has_prepare: bool,
    host_exports: BTreeSet<String>,
    import_lib: PathBuf,
    export_def: PathBuf,
    lld: PathBuf,
    crt_objects: Vec<OsString>,
    lib_dirs: Vec<OsString>,
    crtend: OsString,
    next_generation: u32,
}

/// What a plugin rebuild did.
pub(super) enum BuildOutcome {
    /// A new plugin DLL is ready to activate.
    Built(PathBuf),
    /// The compiler or linker rejected the edit; the message is overlay text.
    Failed(String),
    /// The thin path is not usable for this edit; use the normal path.
    Unavailable,
}

/// Prepare the thin host and its first plugin from the captured snapshot.
///
/// Returns `None` when the project does not have the library shape the thin
/// path understands or the Windows GNU helper tools are unavailable.
pub(super) fn setup(root: &Path, package: &str) -> Result<Option<Host>, String> {
    #[cfg(not(windows))]
    {
        let _ = (root, package);
        Ok(None)
    }
    #[cfg(windows)]
    {
        match setup_windows(root, package) {
            Ok(host) => Ok(Some(host)),
            Err(error) => {
                if super::timing_enabled() {
                    eprintln!("[iron dev timing] thin setup unavailable: {error}");
                }
                Ok(None)
            }
        }
    }
}

#[cfg(not(windows))]
pub(super) fn activate(_host: &Host, _dll: &Path) -> Result<(), String> {
    Err("thin plugin mode needs Windows GNU".to_string())
}

impl Host {
    /// Path of the first plugin DLL, passed to the host when it starts.
    pub(super) fn initial_plugin(&self) -> &Path {
        &self.initial_dll
    }

    /// Compile and link a new plugin for the current source tree.
    pub(super) fn rebuild(&mut self) -> BuildOutcome {
        #[cfg(not(windows))]
        {
            BuildOutcome::Unavailable
        }
        #[cfg(windows)]
        {
            if write_plugin_source(&self.app_root, &self.work_dir, self.has_prepare).is_err() {
                return BuildOutcome::Unavailable;
            }
            let out_dir = self.work_dir.join("plugin_out");
            let _ = std::fs::remove_dir_all(&out_dir);
            if std::fs::create_dir_all(&out_dir).is_err() {
                return BuildOutcome::Unavailable;
            }
            let mut args = self.lib_invocation.args.clone();
            let source = find_source_arg(&args);
            let Some(source_index) = source else {
                return BuildOutcome::Unavailable;
            };
            let copied_lib = self.work_dir.join("src").join("lib.rs");
            args[source_index] = copied_lib.into_os_string();
            replace_flag_value(
                &mut args,
                "--crate-name",
                OsStr::new(&format!(
                    "{}{}",
                    self.crate_name, PLUGIN_PLUGIN_CRATE_SUFFIX
                )),
            );
            replace_flag_value(&mut args, "--out-dir", out_dir.as_os_str());
            set_incremental(&mut args, &self.work_dir.join("plugin_inc"));
            tune_plugin_args(&mut args);
            let invocation = replay::Invocation {
                rustc: self.lib_invocation.rustc.clone(),
                cwd: self.lib_invocation.cwd.clone(),
                args,
                env: self.lib_invocation.env.clone(),
            };
            match replay::run_invocation(&invocation) {
                Ok(replay::InvocationResult::Success { .. }) => {}
                Ok(replay::InvocationResult::Failed { message }) => {
                    return BuildOutcome::Failed(message);
                }
                Err(_) => return BuildOutcome::Unavailable,
            }
            let Some(rlib) = find_rlib(&out_dir) else {
                return BuildOutcome::Unavailable;
            };
            self.next_generation = self.next_generation.wrapping_add(1);
            let dll = self
                .work_dir
                .join("plugins")
                .join(format!("plugin-{}.dll", self.next_generation));
            if let Err(error) = std::fs::create_dir_all(dll.parent().unwrap_or(&self.work_dir)) {
                if super::timing_enabled() {
                    eprintln!("[iron dev timing] thin link unavailable: {error}");
                }
                return BuildOutcome::Unavailable;
            }
            let _ = std::fs::remove_file(&dll);
            match self.link_plugin(&rlib, &dll) {
                Ok(()) => BuildOutcome::Built(dll),
                Err(error) => {
                    if super::timing_enabled() {
                        eprintln!("[iron dev timing] thin link unavailable: {error}");
                    }
                    BuildOutcome::Unavailable
                }
            }
        }
    }
}

#[cfg(windows)]
pub(super) fn activate(host: &Host, dll: &Path) -> Result<(), String> {
    let address = SocketAddr::from(([127, 0, 0, 1], host.port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(5))
        .map_err(|error| format!("could not reach the thin host: {error}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let body = dll.to_string_lossy().replace('\\', "/");
    let request = format!(
        "POST /__iron_dev/activate HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("could not send activation: {error}"))?;
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|error| format!("could not read activation reply: {error}"))?;
    let text = String::from_utf8_lossy(&response);
    let first_line = text.lines().next().unwrap_or("");
    if first_line.contains(" 200 ") {
        Ok(())
    } else {
        let body = text
            .split_once("\r\n\r\n")
            .map(|(_, body)| body)
            .unwrap_or("");
        Err(format!(
            "thin activation failed: {}",
            if body.trim().is_empty() {
                first_line
            } else {
                body.trim()
            }
        ))
    }
}

#[cfg(windows)]
fn setup_windows(root: &Path, package: &str) -> Result<Host, String> {
    let app_root = std::path::absolute(root).map_err(|error| error.to_string())?;
    let lib_source = app_root.join("src").join("lib.rs");
    let lib_text = std::fs::read_to_string(&lib_source)
        .map_err(|error| format!("no readable src/lib.rs: {error}"))?;
    if !lib_text.contains("pub fn build(")
        || !lib_text.contains("pub mod routes")
        || !lib_text.contains("pub mod migrations")
    {
        return Err(
            "application does not expose the standard build/routes/migrations library shape"
                .to_string(),
        );
    }
    let has_prepare = lib_text.contains("pub async fn prepare(");

    let state_dir = std::path::absolute(replay::state_path(&app_root, package))
        .map_err(|error| error.to_string())?;
    let invocations = replay::load_snapshot(&state_dir, package)?;
    let lib_invocation = invocations
        .iter()
        .find(|invocation| {
            replay::summarize(&invocation.args)
                .is_some_and(|summary| summary.kind == replay::CrateKind::Lib)
        })
        .cloned()
        .ok_or_else(|| "no library invocation captured".to_string())?;
    let bin_invocation = invocations
        .iter()
        .find(|invocation| {
            replay::summarize(&invocation.args)
                .is_some_and(|summary| summary.kind == replay::CrateKind::Bin)
        })
        .cloned()
        .ok_or_else(|| "no binary invocation captured".to_string())?;
    let lib_summary = replay::summarize(&lib_invocation.args)
        .ok_or_else(|| "unrecognized library invocation".to_string())?;
    let crate_name = lib_summary.crate_name.clone();

    let debug_dir = state_dir
        .parent()
        .ok_or_else(|| "snapshot has no debug directory".to_string())?;
    let work_dir = debug_dir.join(format!(".iron-dev-thin-{}", replay::sanitize(package)));
    if work_dir.exists() {
        std::fs::remove_dir_all(&work_dir)
            .map_err(|error| format!("could not clear old thin folder: {error}"))?;
    }
    std::fs::create_dir_all(work_dir.join("plugins")).map_err(|error| error.to_string())?;

    write_plugin_source(&app_root, &work_dir, has_prepare)?;

    let rustc = PathBuf::from(&lib_invocation.rustc);
    let lld = find_lld(&rustc).ok_or_else(|| "rust-lld was not found next to rustc".to_string())?;
    let tool_env = bin_invocation.env.clone();
    let tool_cwd = bin_invocation.cwd.clone();
    let lld = lld;
    let crt_objects = gcc_crt_objects(&tool_env, &tool_cwd)?;
    let lib_dirs = gcc_lib_dirs(&tool_env, &tool_cwd)?;
    let crtend = gcc_file("crtend.o", &tool_env, &tool_cwd)?;

    let plugin_out = work_dir.join("plugin_out");
    std::fs::create_dir_all(&plugin_out).map_err(|error| error.to_string())?;
    let mut plugin_args = lib_invocation.args.clone();
    let source_index =
        find_source_arg(&plugin_args).ok_or_else(|| "no library source argument".to_string())?;
    plugin_args[source_index] = work_dir.join("src").join("lib.rs").into_os_string();
    replace_flag_value(
        &mut plugin_args,
        "--crate-name",
        OsStr::new(&format!("{}{}", crate_name, PLUGIN_PLUGIN_CRATE_SUFFIX)),
    );
    replace_flag_value(&mut plugin_args, "--out-dir", plugin_out.as_os_str());
    set_incremental(&mut plugin_args, &work_dir.join("plugin_inc"));
    tune_plugin_args(&mut plugin_args);
    let plugin_invocation = replay::Invocation {
        rustc: lib_invocation.rustc.clone(),
        cwd: lib_invocation.cwd.clone(),
        args: plugin_args,
        env: lib_invocation.env.clone(),
    };
    match replay::run_invocation(&plugin_invocation)
        .map_err(|error| format!("could not run rustc for the plugin: {error}"))?
    {
        replay::InvocationResult::Success { .. } => {}
        replay::InvocationResult::Failed { message } => return Err(message),
    }
    let rlib = find_rlib(&plugin_out).ok_or_else(|| "plugin rustc produced no rlib".to_string())?;

    let host_dir = work_dir.join("host_out");
    std::fs::create_dir_all(&host_dir).map_err(|error| error.to_string())?;
    let host_source = work_dir.join("host.rs");
    // Keep the application's whole call graph in the host export table so
    // every framework symbol a plugin can import is present. The branch is
    // unreachable unless the variable is set at runtime, so the optimizer
    // keeps `build`, `prepare`, the seed and their framework call graph but
    // the host never runs them just to export symbols.
    let coverage = if has_prepare {
        format!(
            "    if std::env::var_os(\"IRON_THIN_COVERAGE\").is_some() {{\n        if let Ok(__app) = {crate_name}::build() {{\n            let _ = {crate_name}::prepare(&__app).await;\n        }}\n    }}\n"
        )
    } else {
        format!(
            "    if std::env::var_os(\"IRON_THIN_COVERAGE\").is_some() {{\n        if let Ok(__app) = {crate_name}::build() {{\n            let _ = &__app;\n        }}\n    }}\n"
        )
    };
    let host_text = format!(
        "#[tokio::main]\nasync fn main() {{\n{coverage}    iron_dev_host_main().await;\n}}\n{HOST_SOURCE}"
    );
    std::fs::write(&host_source, host_text).map_err(|error| error.to_string())?;
    let host_exe = host_dir.join(format!("iron_dev_host{}", std::env::consts::EXE_SUFFIX));
    let extra_def = work_dir.join("host-extra.def");
    let _ = std::fs::remove_file(&extra_def);
    build_host(
        &bin_invocation,
        &host_source,
        &host_dir,
        None,
        &tool_env,
        &tool_cwd,
    )?;
    let mut host_exports = read_host_exports(&host_exe, &tool_env, &tool_cwd)?;
    let unresolved = unresolved_symbols(&rlib, &tool_env, &tool_cwd)?;
    let extra = extra_exports(&unresolved, &host_exports);
    if !extra.is_empty() {
        write_extra_def(&extra_def, &extra)?;
        build_host(
            &bin_invocation,
            &host_source,
            &host_dir,
            Some(&extra_def),
            &tool_env,
            &tool_cwd,
        )?;
        host_exports.extend(extra);
    }
    let export_def = work_dir.join("plugin-export.def");
    let mut definition = String::from("EXPORTS\n    iron_thin_build\n");
    if has_prepare {
        definition.push_str("    iron_thin_prepare\n");
    }
    std::fs::write(&export_def, definition).map_err(|error| error.to_string())?;
    let import_lib = work_dir.join("host-import.dll.a");
    write_import_lib(
        &work_dir.join("host-import.def"),
        &import_lib,
        &unresolved,
        &host_exports,
        &tool_env,
        &tool_cwd,
    )?;

    let initial_dll = work_dir.join("plugins").join("plugin-1.dll");
    let mut host = Host {
        port: 0,
        host_exe,
        initial_dll: initial_dll.clone(),
        work_dir,
        app_root,
        crate_name,
        lib_invocation,
        bin_env: tool_env,
        cwd: tool_cwd,
        has_prepare,
        host_exports,
        import_lib,
        export_def,
        lld,
        crt_objects,
        lib_dirs,
        crtend,
        next_generation: 1,
    };
    host.link_plugin(&rlib, &initial_dll)?;
    Ok(host)
}

#[cfg(windows)]
fn write_plugin_source(root: &Path, work_dir: &Path, has_prepare: bool) -> Result<(), String> {
    let source_root = root.join("src");
    let destination_root = work_dir.join("src");
    copy_tree_changed(&source_root, &destination_root)?;
    let mut lib_text =
        std::fs::read_to_string(source_root.join("lib.rs")).map_err(|error| error.to_string())?;
    lib_text.push_str(&plugin_entry(has_prepare));
    std::fs::write(destination_root.join("lib.rs"), lib_text).map_err(|error| error.to_string())
}

#[cfg(windows)]
fn plugin_entry(has_prepare: bool) -> String {
    let mut entry = String::from(
        r#"
// ---- iron dev thin plugin entrypoint ----
use iron::application::AppServices as __IronThinServices;

#[no_mangle]
pub extern "C" fn iron_thin_build(__services: *const __IronThinServices) -> *mut Application {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if __services.is_null() {
            match build() {
                Ok(app) => Box::into_raw(Box::new(app)),
                Err(error) => {
                    eprintln!("thin plugin build error: {error}");
                    std::ptr::null_mut()
                }
            }
        } else {
            let services = unsafe { (*__services).clone() };
            let mut app = Application::from_services(services);
            routes::draw(&mut app);
            app.add_migrations(migrations::all());
            Box::into_raw(Box::new(app))
        }
    }));
    result.unwrap_or(std::ptr::null_mut())
}
"#,
    );
    if has_prepare {
        entry.push_str(
            r#"
#[no_mangle]
pub extern "C" fn iron_thin_prepare(__app: *const Application) -> i32 {
    let __app = unsafe { &*__app };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match ::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => match runtime.block_on(prepare(__app)) {
                Ok(_) => 0,
                Err(error) => {
                    eprintln!("thin plugin prepare error: {error}");
                    1
                }
            },
            Err(error) => {
                eprintln!("thin plugin runtime error: {error}");
                1
            }
        }
    }));
    outcome.unwrap_or(1)
}
"#,
        );
    }
    entry
}

#[cfg(windows)]
fn copy_tree_changed(source: &Path, destination: &Path) -> Result<(), String> {
    let entries = std::fs::read_dir(source).map_err(|error| error.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        let target = destination.join(entry.file_name());
        if file_type.is_dir() {
            copy_tree_changed(&path, &target)?;
        } else if file_type.is_file() {
            let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
            let unchanged = std::fs::read(&target)
                .map(|existing| existing == bytes)
                .unwrap_or(false);
            if !unchanged {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                std::fs::write(&target, bytes).map_err(|error| error.to_string())?;
            }
        }
    }
    if let Ok(existing) = std::fs::read_dir(destination) {
        for entry in existing.flatten() {
            if source.join(entry.file_name()).exists() {
                continue;
            }
            let target = entry.path();
            if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                let _ = std::fs::remove_dir_all(&target);
            } else {
                let _ = std::fs::remove_file(&target);
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn find_source_arg(args: &[OsString]) -> Option<usize> {
    args.iter()
        .enumerate()
        .rev()
        .find(|(_, argument)| {
            argument
                .to_str()
                .is_some_and(|text| !text.starts_with('-') && text.ends_with(".rs"))
        })
        .map(|(index, _)| index)
}

#[cfg(windows)]
fn replace_flag_value(args: &mut [OsString], flag: &str, value: &OsStr) {
    let equals = format!("{flag}=");
    for index in 0..args.len() {
        let Some(text) = args[index].to_str() else {
            continue;
        };
        if text == flag {
            if index + 1 < args.len() {
                args[index + 1] = value.to_os_string();
            }
            return;
        }
        if text.starts_with(&equals) {
            args[index] = OsString::from(format!("{flag}={}", value.to_string_lossy()));
            return;
        }
    }
}

#[cfg(windows)]
fn set_incremental(args: &mut Vec<OsString>, dir: &Path) {
    let value = format!("incremental={}", dir.display());
    let mut index = 0;
    while index < args.len() {
        if args[index] == "-C" && index + 1 < args.len() {
            if args[index + 1]
                .to_string_lossy()
                .starts_with("incremental=")
            {
                args[index + 1] = OsString::from(value);
                return;
            }
            index += 2;
            continue;
        }
        if args[index]
            .to_str()
            .is_some_and(|text| text.starts_with("-Cincremental="))
        {
            args[index] = OsString::from(format!("-C{}", value));
            return;
        }
        index += 1;
    }
    args.push(OsString::from("-C"));
    args.push(OsString::from(value));
}

#[cfg(windows)]
fn remove_incremental(args: &mut Vec<OsString>) {
    let mut index = 0;
    while index < args.len() {
        let mut remove = false;
        if args[index] == "-C" && index + 1 < args.len() {
            if args[index + 1]
                .to_string_lossy()
                .starts_with("incremental=")
            {
                remove = true;
            }
        }
        if args[index]
            .to_str()
            .is_some_and(|text| text.starts_with("-Cincremental="))
        {
            args.remove(index);
            continue;
        }
        if remove {
            args.remove(index + 1);
            args.remove(index);
            continue;
        }
        index += 1;
    }
}

#[cfg(windows)]
fn set_codegen_option(args: &mut Vec<OsString>, key: &str, value: &str) {
    let mut index = 0;
    while index < args.len() {
        if args[index] == "-C" && index + 1 < args.len() {
            let text = args[index + 1].to_string_lossy();
            if text.starts_with(&format!("{key}=")) {
                args[index + 1] = OsString::from(format!("{key}={value}"));
                return;
            }
            index += 2;
            continue;
        }
        if args[index]
            .to_str()
            .is_some_and(|text| text.starts_with(&format!("-C{key}=")))
        {
            args[index] = OsString::from(format!("-C{key}={value}"));
            return;
        }
        index += 1;
    }
    args.push(OsString::from("-C"));
    args.push(OsString::from(format!("{key}={value}")));
}

#[cfg(windows)]
fn replace_emit(args: &mut Vec<OsString>, emit: &str) {
    let mut index = 0;
    while index < args.len() {
        let Some(text) = args[index].to_str() else {
            index += 1;
            continue;
        };
        if text.starts_with("--emit=") {
            args[index] = OsString::from(format!("--emit={emit}"));
            return;
        }
        if text == "--emit" && index + 1 < args.len() {
            args[index + 1] = OsString::from(emit);
            return;
        }
        index += 1;
    }
    args.push(OsString::from(format!("--emit={emit}")));
}

/// Compile flags chosen by the thin-plugin tournament: faster code generation
/// with the same opt-level, and no dep-info file on the reload path.
#[cfg(windows)]
fn tune_plugin_args(args: &mut Vec<OsString>) {
    set_codegen_option(args, "debug-assertions", "off");
    set_codegen_option(args, "codegen-units", "16");
    replace_emit(args, "metadata,link");
    args.push(OsString::from("-C"));
    args.push(OsString::from("llvm-args=-fast-isel"));
}

#[cfg(windows)]
fn copy_invocation(invocation: &replay::Invocation, args: Vec<OsString>) -> replay::Invocation {
    replay::Invocation {
        rustc: invocation.rustc.clone(),
        cwd: invocation.cwd.clone(),
        args,
        env: invocation.env.clone(),
    }
}

#[cfg(windows)]
fn build_host(
    bin: &replay::Invocation,
    source: &Path,
    out_dir: &Path,
    extra_link: Option<&Path>,
    _env: &[(OsString, OsString)],
    _cwd: &Path,
) -> Result<(), String> {
    let mut args = bin.args.clone();
    let source_index =
        find_source_arg(&args).ok_or_else(|| "no binary source argument".to_string())?;
    args[source_index] = source.as_os_str().to_os_string();
    replace_flag_value(&mut args, "--crate-name", OsStr::new("iron_dev_host"));
    replace_flag_value(&mut args, "--out-dir", out_dir.as_os_str());
    remove_incremental(&mut args);
    args.push(OsString::from("-C"));
    args.push(OsString::from("link-arg=--export-all-symbols"));
    if let Some(extra) = extra_link {
        args.push(OsString::from("-C"));
        args.push(OsString::from(format!(
            "link-arg={}",
            extra.to_string_lossy()
        )));
    }
    let invocation = copy_invocation(bin, args);
    match replay::run_invocation(&invocation)
        .map_err(|error| format!("could not run rustc for the host: {error}"))?
    {
        replay::InvocationResult::Success { .. } => Ok(()),
        replay::InvocationResult::Failed { message } => Err(message),
    }
}

#[cfg(windows)]
fn run_tool(
    program: &str,
    args: &[OsString],
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<Output, String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("could not run {program}: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(12).collect();
        let tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
        return Err(format!("{program} failed ({}): {tail}", output.status));
    }
    Ok(output)
}

#[cfg(windows)]
fn read_host_exports(
    host_exe: &Path,
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<BTreeSet<String>, String> {
    let output = run_tool(
        "objdump",
        &[OsString::from("-p"), host_exe.as_os_str().to_os_string()],
        env,
        cwd,
    )?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut names = BTreeSet::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('[')
            || !trimmed.contains("+base[")
            || trimmed.contains("Export RVA")
        {
            continue;
        }
        if let Some(name) = trimmed.split_whitespace().last() {
            if !name.is_empty() {
                names.insert(name.to_string());
            }
        }
    }
    if names.is_empty() {
        return Err("host export table is empty".to_string());
    }
    Ok(names)
}

#[cfg(windows)]
fn nm_names(
    rlib: &Path,
    undefined: bool,
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<BTreeSet<String>, String> {
    let flag = if undefined { "-u" } else { "--defined-only" };
    let output = run_tool(
        "nm",
        &[OsString::from(flag), rlib.as_os_str().to_os_string()],
        env,
        cwd,
    )?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut names = BTreeSet::new();
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 2 {
            continue;
        }
        let name = tokens[tokens.len() - 1];
        if name.is_empty() || name.ends_with(':') {
            continue;
        }
        names.insert(name.to_string());
    }
    Ok(names)
}

#[cfg(windows)]
fn unresolved_symbols(
    rlib: &Path,
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<BTreeSet<String>, String> {
    let undefined = nm_names(rlib, true, env, cwd)?;
    let defined = nm_names(rlib, false, env, cwd)?;
    Ok(undefined.difference(&defined).cloned().collect())
}

#[cfg(windows)]
fn extra_exports(unresolved: &BTreeSet<String>, exports: &BTreeSet<String>) -> BTreeSet<String> {
    let mut extra = BTreeSet::new();
    for symbol in unresolved {
        let Some(base) = symbol.strip_prefix("__imp_") else {
            continue;
        };
        if exports.contains(base) {
            continue;
        }
        if base.starts_with("_R") || base.starts_with("__R") {
            extra.insert(base.to_string());
        }
    }
    extra
}

#[cfg(windows)]
fn write_extra_def(path: &Path, names: &BTreeSet<String>) -> Result<(), String> {
    let mut text = String::from("EXPORTS\n");
    for name in names {
        text.push_str("    ");
        text.push_str(name);
        text.push('\n');
    }
    std::fs::write(path, text).map_err(|error| error.to_string())
}

#[cfg(windows)]
fn write_import_lib(
    def_path: &Path,
    import_lib: &Path,
    unresolved: &BTreeSet<String>,
    exports: &BTreeSet<String>,
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<(), String> {
    let mut names = BTreeSet::new();
    for symbol in unresolved {
        let base = symbol.strip_prefix("__imp_").unwrap_or(symbol);
        if exports.contains(base) {
            names.insert(base.to_string());
        }
    }
    if names.is_empty() {
        return Err("no host symbols match the plugin imports".to_string());
    }
    let mut text = String::from("LIBRARY iron_dev_host.exe\nEXPORTS\n");
    for name in &names {
        text.push_str("    ");
        text.push_str(name);
        text.push('\n');
    }
    std::fs::write(def_path, text).map_err(|error| error.to_string())?;
    let _ = std::fs::remove_file(import_lib);
    run_tool(
        "dlltool",
        &[
            OsString::from("-d"),
            def_path.as_os_str().to_os_string(),
            OsString::from("-l"),
            import_lib.as_os_str().to_os_string(),
        ],
        env,
        cwd,
    )?;
    if import_lib.is_file() {
        Ok(())
    } else {
        Err("dlltool produced no import library".to_string())
    }
}

#[cfg(windows)]
fn gcc_file(name: &str, env: &[(OsString, OsString)], cwd: &Path) -> Result<OsString, String> {
    let output = run_tool(
        "gcc",
        &[OsString::from(format!("-print-file-name={name}"))],
        env,
        cwd,
    )?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() || !Path::new(&text).is_file() {
        return Err(format!("gcc could not find {name}"));
    }
    Ok(OsString::from(text))
}

#[cfg(windows)]
fn gcc_crt_objects(env: &[(OsString, OsString)], cwd: &Path) -> Result<Vec<OsString>, String> {
    Ok(vec![
        gcc_file("dllcrt2.o", env, cwd)?,
        gcc_file("crtbegin.o", env, cwd)?,
    ])
}

#[cfg(windows)]
fn gcc_lib_dirs(env: &[(OsString, OsString)], cwd: &Path) -> Result<Vec<OsString>, String> {
    let output = run_tool("gcc", &[OsString::from("-print-search-dirs")], env, cwd)?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text
        .lines()
        .find(|line| line.trim_start().starts_with("libraries:"))
        .ok_or_else(|| "gcc printed no library search dirs".to_string())?;
    let value = line
        .split_once('=')
        .map(|(_, value)| value.trim())
        .unwrap_or("");
    let mut dirs = Vec::new();
    for directory in value.split(';') {
        let directory = directory.trim().trim_end_matches(['/', '\\']);
        if !directory.is_empty() && Path::new(directory).is_dir() {
            let argument = format!("-L{directory}");
            if !dirs.contains(&OsString::from(&argument)) {
                dirs.push(OsString::from(argument));
            }
        }
    }
    if dirs.is_empty() {
        return Err("gcc printed no usable library directories".to_string());
    }
    Ok(dirs)
}

#[cfg(windows)]
fn find_lld(rustc: &Path) -> Option<PathBuf> {
    let bin = rustc.parent()?;
    let toolchain = bin.parent()?;
    let rustlib = toolchain.join("lib").join("rustlib");
    let preferred = rustlib
        .join("x86_64-pc-windows-gnu")
        .join("bin")
        .join("rust-lld.exe");
    if preferred.is_file() {
        return Some(preferred);
    }
    for entry in std::fs::read_dir(&rustlib).ok()?.flatten() {
        let candidate = entry.path().join("bin").join("rust-lld.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(windows)]
fn find_rlib(out_dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(out_dir).ok()?;
    entries
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().and_then(|value| value.to_str()) == Some("rlib"))
}

#[cfg(windows)]
impl Host {
    fn link_plugin(&mut self, rlib: &Path, dll: &Path) -> Result<(), String> {
        match self.run_lld(rlib, dll) {
            Ok(()) => Ok(()),
            Err(first_error) => {
                if self.refresh_import_lib(rlib).is_ok() {
                    self.run_lld(rlib, dll)
                        .map_err(|second| format!("{first_error}; retry: {second}"))
                } else {
                    Err(first_error)
                }
            }
        }
    }

    fn refresh_import_lib(&mut self, rlib: &Path) -> Result<(), String> {
        let unresolved = unresolved_symbols(rlib, &self.bin_env, &self.cwd)?;
        write_import_lib(
            &self.work_dir.join("host-import.def"),
            &self.import_lib,
            &unresolved,
            &self.host_exports,
            &self.bin_env,
            &self.cwd,
        )
    }

    fn run_lld(&self, rlib: &Path, dll: &Path) -> Result<(), String> {
        let mut args: Vec<OsString> = Vec::new();
        for value in [
            "-m",
            "i386pep",
            "--shared",
            "-Bdynamic",
            "-e",
            "DllMainCRTStartup",
            "--enable-auto-image-base",
        ] {
            args.push(OsString::from(value));
        }
        args.push(OsString::from("-o"));
        args.push(dll.as_os_str().to_os_string());
        args.extend(self.crt_objects.iter().cloned());
        args.extend(self.lib_dirs.iter().cloned());
        args.push(OsString::from("--whole-archive"));
        args.push(rlib.as_os_str().to_os_string());
        args.push(OsString::from("--no-whole-archive"));
        args.push(self.import_lib.as_os_str().to_os_string());
        args.push(OsString::from("--enable-auto-import"));
        for value in [
            "--gc-sections",
            "--strip-all",
            "--icf=all",
            "--file-alignment=512",
            "--section-alignment=4096",
        ] {
            args.push(OsString::from(value));
        }
        args.push(self.export_def.as_os_str().to_os_string());
        args.extend(SYSTEM_LIBS.iter().map(OsString::from));
        args.push(self.crtend.clone());
        let output = Command::new(&self.lld)
            .arg("-flavor")
            .arg("gnu")
            .args(&args)
            .current_dir(&self.cwd)
            .env_clear()
            .envs(self.bin_env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("could not run rust-lld: {error}"))?;
        if output.status.success() && dll.is_file() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let tail: Vec<&str> = stderr.lines().rev().take(8).collect();
            let tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
            Err(format!("rust-lld failed ({}): {tail}", output.status))
        }
    }
}
