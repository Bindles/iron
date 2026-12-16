//! Thin-plugin rebuilds for `iron dev --refresh` on Windows GNU toolchains.
//!
//! When the application is a library plus binary with the standard `build`,
//! `routes::draw` and `migrations::all` shape, `iron dev` can keep one host
//! process alive. The host is compiled once from the captured binary rustc
//! invocation, with its symbols exported. Simple controller-only edits use a
//! guarded hot slice: an expanded controller compiles to object files against
//! a prebuilt scaffold DLL, a watcher thread reads those objects while rustc
//! finishes, and the host maps them directly into executable memory and
//! patches the scaffold's dispatch slots. Other source edits compile a fresh
//! full plugin and link it against a reduced import library; `rust-lld` writes
//! the DLL to a named pipe and the host maps the PE image by hand (with a
//! `LoadLibraryW` fallback). Both swap the router without restarting. Old
//! images stay mapped until the host exits, so requests still using a previous
//! generation never point at unloaded code. Setup and link failures, and
//! non-Windows hosts, fall back to the normal replay and process-swap path;
//! rustc diagnostics from the plugin compile keep the old generation serving.
//! Later generations reuse the host's `AppServices` and run `routes::draw` plus
//! `migrations::all`; setup done directly in the app's `build()` (beyond the
//! services) is not re-run, so apps that rely on that need the fallback path.

use std::collections::BTreeSet;
#[cfg(windows)]
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::Arc;
use std::time::Duration;

use super::hot_object;
use super::hot_slice::{self, HotPlan};
use super::replay;

const HOST_SOURCE: &str = include_str!("thin_host.rs");
const HOT_OBJECT_SOURCE: &str = include_str!("hot_object.rs");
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
    hot: Option<HotRuntime>,
    pending_bytes: Option<Vec<u8>>,
    pending_hot: Option<Vec<u8>>,
    hot_activation: bool,
    last_activation_hot: bool,
}

struct HotRuntime {
    plan: HotPlan,
    generated_home: PathBuf,
    hot_src: PathBuf,
    hot_out: PathBuf,
    hot_inc: PathBuf,
    scaffold_bytes: Vec<u8>,
}

enum HotAttempt {
    Done(BuildOutcome),
    Fallback,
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
            if self.hot.is_some() {
                match self.try_hot_rebuild() {
                    HotAttempt::Done(outcome) => return outcome,
                    HotAttempt::Fallback => {
                        self.hot = None;
                    }
                }
            }
            self.rebuild_full()
        }
    }

    /// Whether the previous activation POST used the hot-slice route.
    pub(super) fn last_activation_was_hot(&self) -> bool {
        self.last_activation_hot
    }

    /// Retry a failed hot activation through the full plugin path once and
    /// disable the hot path for the rest of the session.
    pub(super) fn rebuild_full_after_hot_failure(&mut self) -> BuildOutcome {
        #[cfg(not(windows))]
        {
            BuildOutcome::Unavailable
        }
        #[cfg(windows)]
        {
            self.hot = None;
            self.pending_hot = None;
            self.pending_bytes = None;
            self.rebuild_full()
        }
    }
}

#[cfg(windows)]
pub(super) fn activate(host: &mut Host, dll: &Path) -> Result<(), String> {
    let hot = host.hot_activation;
    host.hot_activation = false;
    host.last_activation_hot = hot;
    let address = SocketAddr::from(([127, 0, 0, 1], host.port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(5))
        .map_err(|error| format!("could not reach the thin host: {error}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let label = format!("plugin-{}.dll", host.next_generation);
    let (route, content_type, header_label, body): (&str, &str, String, Vec<u8>) =
        if let Some(bytes) = host.pending_hot.take() {
            let label = if hot {
                format!("skip-prepare|{label}")
            } else {
                label
            };
            (
                "/__iron_dev/activate_hot",
                "application/octet-stream",
                label,
                bytes,
            )
        } else if let Some(bytes) = host.pending_bytes.take() {
            let label = if hot {
                format!("skip-prepare|{label}")
            } else {
                label
            };
            (
                "/__iron_dev/activate_bytes",
                "application/octet-stream",
                label,
                bytes,
            )
        } else {
            let path = dll.to_string_lossy().replace('\\', "/");
            let body = if hot {
                format!("skip-prepare|{path}")
            } else {
                path
            };
            (
                "/__iron_dev/activate",
                "text/plain",
                String::new(),
                body.into_bytes(),
            )
        };
    let mut request = format!(
        "POST {route} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: {content_type}\r\nx-iron-plugin-name: {header_label}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(&body);
    stream
        .write_all(&request)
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
    let objects = find_objects(&plugin_out);
    if objects.is_empty() {
        return Err("plugin rustc produced no object files".to_string());
    }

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
        "#[tokio::main]\nasync fn main() {{\n{coverage}    iron_dev_host_main().await;\n}}\nmod hot_object {{\n{HOT_OBJECT_SOURCE}\n}}\n{HOST_SOURCE}"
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
    let unresolved = unresolved_symbols(&objects, &tool_env, &tool_cwd)?;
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
        hot: None,
        pending_bytes: None,
        pending_hot: None,
        hot_activation: false,
        last_activation_hot: false,
    };
    let initial_def = host.export_def.clone();
    host.link_initial(&objects, &initial_def, &initial_dll)?;
    if let Err(error) = host.prepare_hot_slice() {
        if super::timing_enabled() {
            eprintln!("[iron dev timing] hot slice unavailable: {error}");
        }
    }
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
/// with the same opt-level; the full plugin emits object files directly.
#[cfg(windows)]
fn tune_plugin_args(args: &mut Vec<OsString>) {
    set_codegen_option(args, "debug-assertions", "off");
    set_codegen_option(args, "codegen-units", "11");
    replace_emit(args, "obj");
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
    files: &[PathBuf],
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<BTreeSet<String>, String> {
    let mut undefined = BTreeSet::new();
    let mut defined = BTreeSet::new();
    for file in files {
        undefined.extend(nm_names(file, true, env, cwd)?);
        defined.extend(nm_names(file, false, env, cwd)?);
    }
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
fn find_objects(out_dir: &Path) -> Vec<PathBuf> {
    let mut objects: Vec<PathBuf> = std::fs::read_dir(out_dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("o"))
                .collect()
        })
        .unwrap_or_default();
    objects.sort();
    objects
}

#[cfg(windows)]
impl Host {
    fn link_initial(
        &mut self,
        inputs: &[PathBuf],
        export_def: &Path,
        dll: &Path,
    ) -> Result<(), String> {
        let mut refreshed = false;
        loop {
            match self.run_lld_file(inputs, None, export_def, dll) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    let undefined = error.contains("undefined") || error.contains("unresolved");
                    if !refreshed && undefined {
                        refreshed = true;
                        if self.refresh_import_lib(inputs, None).is_ok() {
                            continue;
                        }
                    }
                    return Err(error);
                }
            }
        }
    }

    fn link_with_retry(
        &mut self,
        inputs: &[PathBuf],
        base_rlib: Option<&Path>,
        export_def: &Path,
        dll: &Path,
    ) -> Result<Option<Vec<u8>>, String> {
        let mut refreshed = false;
        let mut last_error = String::new();
        for pipe_mode in [true, false] {
            loop {
                let result = if pipe_mode {
                    self.run_lld_pipe(inputs, base_rlib, export_def)
                } else {
                    let _ = std::fs::remove_file(dll);
                    self.run_lld_file(inputs, base_rlib, export_def, dll)
                        .map(|()| Vec::new())
                };
                match result {
                    Ok(bytes) => {
                        return Ok(if pipe_mode { Some(bytes) } else { None });
                    }
                    Err(error) => {
                        let undefined = error.contains("undefined") || error.contains("unresolved");
                        last_error = error;
                        if !refreshed && undefined {
                            refreshed = true;
                            if self.refresh_import_lib(inputs, base_rlib).is_ok() {
                                continue;
                            }
                        }
                        break;
                    }
                }
            }
        }
        Err(last_error)
    }

    fn refresh_import_lib(
        &mut self,
        inputs: &[PathBuf],
        base_rlib: Option<&Path>,
    ) -> Result<(), String> {
        let mut files = inputs.to_vec();
        if let Some(base) = base_rlib {
            files.push(base.to_path_buf());
        }
        let unresolved = unresolved_symbols(&files, &self.bin_env, &self.cwd)?;
        write_import_lib(
            &self.work_dir.join("host-import.def"),
            &self.import_lib,
            &unresolved,
            &self.host_exports,
            &self.bin_env,
            &self.cwd,
        )
    }

    fn lld_args(
        &self,
        inputs: &[PathBuf],
        base_rlib: Option<&Path>,
        output: &OsStr,
        export_def: &Path,
    ) -> Vec<OsString> {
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
        args.push(output.to_os_string());
        args.extend(self.crt_objects.iter().cloned());
        args.extend(self.lib_dirs.iter().cloned());
        if base_rlib.is_some() {
            args.push(OsString::from("--allow-multiple-definition"));
        }
        for input in inputs {
            args.push(input.as_os_str().to_os_string());
        }
        if let Some(base) = base_rlib {
            args.push(OsString::from("--whole-archive"));
            args.push(base.as_os_str().to_os_string());
            args.push(OsString::from("--no-whole-archive"));
        }
        args.push(self.import_lib.as_os_str().to_os_string());
        args.push(OsString::from("--enable-auto-import"));
        for value in [
            "--gc-sections",
            "--strip-all",
            "--icf=all",
            "--file-alignment=512",
            "--section-alignment=4096",
            "--no-insert-timestamp",
        ] {
            args.push(OsString::from(value));
        }
        args.push(export_def.as_os_str().to_os_string());
        args.extend(SYSTEM_LIBS.iter().map(OsString::from));
        args.push(self.crtend.clone());
        args
    }

    fn run_lld_file(
        &self,
        inputs: &[PathBuf],
        base_rlib: Option<&Path>,
        export_def: &Path,
        dll: &Path,
    ) -> Result<(), String> {
        let args = self.lld_args(inputs, base_rlib, dll.as_os_str(), export_def);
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

    fn run_lld_pipe(
        &self,
        inputs: &[PathBuf],
        base_rlib: Option<&Path>,
        export_def: &Path,
    ) -> Result<Vec<u8>, String> {
        let path = pipe::next_path();
        let mut server = pipe::PipeServer::create(&path)?;
        let raw = server.raw();
        let args = self.lld_args(inputs, base_rlib, OsStr::new(&path), export_def);
        let child = Command::new(&self.lld)
            .arg("-flavor")
            .arg("gnu")
            .args(&args)
            .current_dir(&self.cwd)
            .env_clear()
            .envs(self.bin_env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("could not run rust-lld: {error}"))?;
        let (tid_tx, tid_rx) = std::sync::mpsc::channel::<u32>();
        let (result_tx, result_rx) = std::sync::mpsc::channel::<Result<Vec<u8>, String>>();
        let reader = std::thread::spawn(move || {
            let _ = tid_tx.send(unsafe { pipe::current_thread_id() });
            let result = pipe::read_all(raw);
            let _ = result_tx.send(result);
        });
        let thread_id = tid_rx.recv_timeout(Duration::from_secs(2)).ok();
        let output = child
            .wait_with_output()
            .map_err(|error| format!("could not wait for rust-lld: {error}"))?;
        if !output.status.success() {
            if let Some(tid) = thread_id {
                pipe::cancel_thread(tid);
            }
            server.close();
            let _ = reader.join();
            let stderr = String::from_utf8_lossy(&output.stderr);
            let tail: Vec<&str> = stderr.lines().rev().take(8).collect();
            let tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
            return Err(format!("rust-lld failed ({}): {tail}", output.status));
        }
        let read_result = match result_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(result) => result,
            Err(_) => {
                if let Some(tid) = thread_id {
                    pipe::cancel_thread(tid);
                }
                server.close();
                return Err("plugin pipe read timed out".to_string());
            }
        };
        server.close();
        let _ = reader.join();
        let bytes = read_result?;
        if bytes.is_empty() {
            Err("rust-lld produced no plugin bytes".to_string())
        } else {
            Ok(bytes)
        }
    }

    fn rebuild_full(&mut self) -> BuildOutcome {
        if write_plugin_source(&self.app_root, &self.work_dir, self.has_prepare).is_err() {
            return BuildOutcome::Unavailable;
        }
        let out_dir = self.work_dir.join("plugin_out");
        let _ = std::fs::remove_dir_all(&out_dir);
        if std::fs::create_dir_all(&out_dir).is_err() {
            return BuildOutcome::Unavailable;
        }
        let mut args = self.lib_invocation.args.clone();
        let Some(source_index) = find_source_arg(&args) else {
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
        let objects = find_objects(&out_dir);
        if objects.is_empty() {
            return BuildOutcome::Unavailable;
        }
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
        let export_def = self.export_def.clone();
        match self.link_with_retry(&objects, None, &export_def, &dll) {
            Ok(bytes) => {
                self.pending_bytes = bytes;
                self.pending_hot = None;
                self.hot_activation = false;
                BuildOutcome::Built(dll)
            }
            Err(error) => {
                if super::timing_enabled() {
                    eprintln!("[iron dev timing] thin link unavailable: {error}");
                }
                BuildOutcome::Unavailable
            }
        }
    }

    fn try_hot_rebuild(&mut self) -> HotAttempt {
        let rebuild_started = std::time::Instant::now();
        let Some(mut runtime) = self.hot.take() else {
            return HotAttempt::Fallback;
        };
        let guard_started = std::time::Instant::now();
        let snapshot = match runtime
            .plan
            .guard_and_generate(&self.app_root, &runtime.generated_home)
        {
            Ok(snapshot) => snapshot,
            Err(reason) => {
                if super::timing_enabled() {
                    eprintln!("[iron dev timing] hot slice fallback: {reason}");
                }
                self.hot = None;
                return HotAttempt::Fallback;
            }
        };
        let guard_ms = guard_started.elapsed().as_secs_f64() * 1000.0;
        let compile_started = std::time::Instant::now();
        let out_dir = runtime.hot_out.clone();
        if std::fs::remove_dir_all(&out_dir).is_err() && out_dir.exists() {
            self.hot = Some(runtime);
            return HotAttempt::Fallback;
        }
        if std::fs::create_dir_all(&out_dir).is_err()
            || std::fs::read_dir(&out_dir).map_or(true, |mut entries| entries.next().is_some())
        {
            self.hot = Some(runtime);
            return HotAttempt::Fallback;
        }
        let parsed = LibArgs::parse(&self.lib_invocation.args);
        let rmeta = match find_app_rmeta(&self.lib_invocation.args, &self.crate_name) {
            Ok(rmeta) => rmeta,
            Err(_) => {
                self.hot = Some(runtime);
                return HotAttempt::Fallback;
            }
        };
        let args = parsed.hot_args(
            &self.crate_name,
            &rmeta,
            &runtime.hot_src,
            &runtime.hot_out,
            &runtime.hot_inc,
        );
        let invocation = replay::Invocation {
            rustc: self.lib_invocation.rustc.clone(),
            cwd: self.lib_invocation.cwd.clone(),
            args,
            env: self.lib_invocation.env.clone(),
        };
        let reader = start_object_reader(&runtime.hot_out);
        let compile_result = replay::run_invocation(&invocation);
        let pre_read = reader.finish();
        match compile_result {
            Ok(replay::InvocationResult::Success { .. }) => {}
            Ok(replay::InvocationResult::Failed { message }) => {
                // A controller may use a crate-root item the generated hot
                // scaffold does not alias. Retry through the full plugin so
                // only real compiler errors become build failures; keep the
                // hot plan (with the current snapshot) so a later ordinary
                // controller edit can use it again.
                if super::timing_enabled() {
                    eprintln!(
                        "[iron dev timing] hot slice compile failed, retrying full plugin: {}",
                        message.lines().next().unwrap_or("build failed")
                    );
                }
                runtime.plan.baseline = snapshot;
                self.hot = Some(runtime);
                return HotAttempt::Done(self.rebuild_full());
            }
            Err(error) => {
                if super::timing_enabled() {
                    eprintln!("[iron dev timing] hot slice rustc unavailable: {error}");
                }
                self.hot = Some(runtime);
                return HotAttempt::Fallback;
            }
        }
        let compile_ms = compile_started.elapsed().as_secs_f64() * 1000.0;
        let objects = find_objects(&runtime.hot_out);
        if objects.is_empty() {
            self.hot = Some(runtime);
            return HotAttempt::Fallback;
        }
        let read_started = std::time::Instant::now();
        let object_bytes = match objects
            .iter()
            .map(|path| {
                pre_read
                    .get(path)
                    .cloned()
                    .map_or_else(|| read_file_mapped(path), Ok)
            })
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(bytes) => bytes,
            Err(reason) => {
                if super::timing_enabled() {
                    eprintln!("[iron dev timing] hot objects fell back to full plugin: {reason}");
                }
                runtime.plan.baseline = snapshot;
                self.hot = Some(runtime);
                return HotAttempt::Done(self.rebuild_full());
            }
        };
        let read_ms = read_started.elapsed().as_secs_f64() * 1000.0;
        let preflight_started = std::time::Instant::now();
        let parsed_objects = match object_bytes
            .iter()
            .map(|bytes| hot_object::parse(bytes))
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(parsed) => parsed,
            Err(reason) => {
                if super::timing_enabled() {
                    eprintln!("[iron dev timing] hot objects fell back to full plugin: {reason}");
                }
                runtime.plan.baseline = snapshot;
                self.hot = Some(runtime);
                return HotAttempt::Done(self.rebuild_full());
            }
        };
        if let Err(reason) = hot_object::preflight(&parsed_objects, &self.host_exports) {
            if super::timing_enabled() {
                eprintln!("[iron dev timing] hot objects fell back to full plugin: {reason}");
            }
            runtime.plan.baseline = snapshot;
            self.hot = Some(runtime);
            return HotAttempt::Done(self.rebuild_full());
        }
        let preflight_ms = preflight_started.elapsed().as_secs_f64() * 1000.0;
        let pack_started = std::time::Instant::now();
        let payload = pack_hot_payload(
            &runtime.scaffold_bytes,
            runtime.plan.action_count(),
            &object_bytes,
        );
        let pack_ms = pack_started.elapsed().as_secs_f64() * 1000.0;
        self.next_generation = self.next_generation.wrapping_add(1);
        let dll = self
            .work_dir
            .join("plugins")
            .join(format!("plugin-{}.dll", self.next_generation));
        runtime.plan.baseline = snapshot;
        self.hot = Some(runtime);
        self.pending_bytes = None;
        self.pending_hot = Some(payload);
        self.hot_activation = true;
        if super::timing_enabled() {
            let total_ms = rebuild_started.elapsed().as_secs_f64() * 1000.0;
            let bytes_total: usize = object_bytes.iter().map(|bytes| bytes.len()).sum();
            eprintln!(
                "[iron dev timing] hot rebuild: guard {guard_ms:.1} ms, compile {compile_ms:.1} ms, read {read_ms:.1} ms ({} objects, {bytes_total} bytes), preflight {preflight_ms:.1} ms, pack {pack_ms:.1} ms, total {total_ms:.1} ms",
                object_bytes.len()
            );
        }
        HotAttempt::Done(BuildOutcome::Built(dll))
    }

    fn prepare_hot_slice(&mut self) -> Result<(), String> {
        let plan = hot_slice::discover(&self.app_root)?;
        let parsed = LibArgs::parse(&self.lib_invocation.args);
        let app_crate = self.crate_name.clone();
        let app_rmeta = find_app_rmeta(&self.lib_invocation.args, &app_crate)?;
        let hot_root = self.work_dir.join("hot");
        let _ = std::fs::remove_dir_all(&hot_root);
        let base_out = hot_root.join("base_out");
        let hot_out = hot_root.join("hot_out");
        std::fs::create_dir_all(&base_out).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&hot_out).map_err(|error| error.to_string())?;
        let stub_home = hot_root.join("stub_home.rs");
        std::fs::write(&stub_home, plan.stub_source()).map_err(|error| error.to_string())?;
        let scaffold_src = hot_root.join("scaffold_lib.rs");
        let routes_path = self.app_root.join("src").join("routes.rs");
        std::fs::write(
            &scaffold_src,
            plan.scaffold_lib_source(&app_crate, &stub_home, &routes_path),
        )
        .map_err(|error| error.to_string())?;
        let base_args = parsed.scaffold_args(&app_crate, &app_rmeta, &scaffold_src, &base_out);
        self.run_lib_command(&base_args)?;
        let base_rlib = find_rlib(&base_out)
            .ok_or_else(|| "hot scaffold rustc produced no rlib".to_string())?;
        let export_def = hot_root.join("scaffold-export.def");
        let mut definition = String::from("EXPORTS\n    iron_thin_build\n");
        for index in 0..plan.action_count() {
            definition.push_str(&format!("    __iron_hot_slot_{index} DATA\n"));
        }
        std::fs::write(&export_def, definition).map_err(|error| error.to_string())?;
        let scaffold_dll = hot_root.join("scaffold.dll");
        let _ = std::fs::remove_file(&scaffold_dll);
        let scaffold_bytes =
            match self.link_with_retry(&[], Some(&base_rlib), &export_def, &scaffold_dll) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => std::fs::read(&scaffold_dll).map_err(|error| error.to_string())?,
                Err(error) => return Err(format!("hot scaffold link failed: {error}")),
            };
        if scaffold_bytes.is_empty() {
            return Err("hot scaffold link produced no bytes".to_string());
        }
        let generated_home = hot_root.join("generated_controller.rs");
        let source =
            std::fs::read_to_string(&plan.controller_abs).map_err(|error| error.to_string())?;
        let expanded = plan.expanded_controller(&source)?;
        std::fs::write(&generated_home, expanded).map_err(|error| error.to_string())?;
        let hot_src = hot_root.join("hot_lib.rs");
        std::fs::write(&hot_src, plan.hot_lib_source(&app_crate, &generated_home))
            .map_err(|error| error.to_string())?;
        let hot_inc = hot_root.join("hot_inc");
        let warm_args = parsed.hot_args(&app_crate, &app_rmeta, &hot_src, &hot_out, &hot_inc);
        self.run_lib_command(&warm_args)?;
        if find_objects(&hot_out).is_empty() {
            return Err("hot warm compile produced no objects".to_string());
        }
        self.hot = Some(HotRuntime {
            plan,
            generated_home,
            hot_src,
            hot_out,
            hot_inc,
            scaffold_bytes,
        });
        Ok(())
    }

    fn run_lib_command(&self, args: &[OsString]) -> Result<(), String> {
        let output = Command::new(&self.lib_invocation.rustc)
            .args(args)
            .current_dir(&self.lib_invocation.cwd)
            .env_clear()
            .envs(
                self.lib_invocation
                    .env
                    .iter()
                    .map(|(key, value)| (key, value)),
            )
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("could not run rustc: {error}"))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(12).collect();
        let tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
        Err(format!("rustc failed ({}): {tail}", output.status))
    }
}

#[cfg(windows)]
struct ObjectReader {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<HashMap<PathBuf, Vec<u8>>>>,
}

#[cfg(windows)]
impl ObjectReader {
    fn finish(mut self) -> HashMap<PathBuf, Vec<u8>> {
        self.stop.store(true, Ordering::Relaxed);
        self.handle
            .take()
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default()
    }
}

#[cfg(windows)]
fn start_object_reader(out_dir: &Path) -> ObjectReader {
    let directory = out_dir.to_path_buf();
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let handle = std::thread::spawn(move || {
        let mut collected: HashMap<PathBuf, Vec<u8>> = HashMap::new();
        loop {
            if let Ok(entries) = std::fs::read_dir(&directory) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|value| value.to_str()) != Some("o")
                        || collected.contains_key(&path)
                    {
                        continue;
                    }
                    if let Some(bytes) = read_file_closed(&path) {
                        collected.insert(path, bytes);
                    }
                }
            }
            if thread_stop.load(Ordering::Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        collected
    });
    ObjectReader {
        stop,
        handle: Some(handle),
    }
}

#[cfg(windows)]
fn read_file_closed(path: &Path) -> Option<Vec<u8>> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *const std::ffi::c_void,
            disposition: u32,
            flags: u32,
            template: *const std::ffi::c_void,
        ) -> *mut std::ffi::c_void;
        fn GetFileSizeEx(handle: *mut std::ffi::c_void, size: *mut i64) -> i32;
        fn ReadFile(
            handle: *mut std::ffi::c_void,
            buffer: *mut u8,
            to_read: u32,
            read: *mut u32,
            overlapped: *mut std::ffi::c_void,
        ) -> i32;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        // Share mode 0 only succeeds after rustc closed the file, so a partial
        // object can never be read while the compiler still writes it.
        let handle = CreateFileW(
            wide.as_ptr(),
            0x8000_0000,
            0,
            std::ptr::null(),
            3,
            0x80,
            std::ptr::null(),
        );
        if handle as isize == -1 {
            return None;
        }
        let mut size = 0i64;
        if GetFileSizeEx(handle, &mut size) == 0 || size <= 0 || size > 64 * 1024 * 1024 {
            CloseHandle(handle);
            return None;
        }
        let mut bytes = vec![0u8; size as usize];
        let mut filled = 0usize;
        while filled < bytes.len() {
            let mut read = 0u32;
            let want = (bytes.len() - filled).min(u32::MAX as usize) as u32;
            if ReadFile(
                handle,
                bytes[filled..].as_mut_ptr(),
                want,
                &mut read,
                std::ptr::null_mut(),
            ) == 0
                || read == 0
            {
                CloseHandle(handle);
                return None;
            }
            filled += read as usize;
        }
        CloseHandle(handle);
        Some(bytes)
    }
}

#[cfg(windows)]
fn read_file_mapped(path: &Path) -> Result<Vec<u8>, String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *const std::ffi::c_void,
            disposition: u32,
            flags: u32,
            template: *const std::ffi::c_void,
        ) -> *mut std::ffi::c_void;
        fn CreateFileMappingW(
            file: *mut std::ffi::c_void,
            security: *const std::ffi::c_void,
            protect: u32,
            high: u32,
            low: u32,
            name: *const u16,
        ) -> *mut std::ffi::c_void;
        fn MapViewOfFile(
            mapping: *mut std::ffi::c_void,
            access: u32,
            high: u32,
            low: u32,
            bytes: usize,
        ) -> *mut std::ffi::c_void;
        fn UnmapViewOfFile(address: *const std::ffi::c_void) -> i32;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }
    let fallback = || std::fs::read(path).map_err(|error| format!("hot object read: {error}"));
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            0x8000_0000,
            7,
            std::ptr::null(),
            3,
            0x80,
            std::ptr::null(),
        );
        if handle as isize == -1 {
            return fallback();
        }
        let len = match std::fs::metadata(path) {
            Ok(metadata) => metadata.len() as usize,
            Err(error) => {
                CloseHandle(handle);
                return Err(format!("hot object read: {error}"));
            }
        };
        if len == 0 {
            CloseHandle(handle);
            return Ok(Vec::new());
        }
        let mapping = CreateFileMappingW(handle, std::ptr::null(), 2, 0, 0, std::ptr::null());
        if mapping.is_null() {
            CloseHandle(handle);
            return fallback();
        }
        let view = MapViewOfFile(mapping, 4, 0, 0, 0);
        if view.is_null() {
            CloseHandle(mapping);
            CloseHandle(handle);
            return fallback();
        }
        let bytes = std::slice::from_raw_parts(view as *const u8, len).to_vec();
        UnmapViewOfFile(view);
        CloseHandle(mapping);
        CloseHandle(handle);
        Ok(bytes)
    }
}

#[cfg(windows)]
fn pack_hot_payload(scaffold_bytes: &[u8], action_count: usize, objects: &[Vec<u8>]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(b"IRONHOT1");
    payload.extend_from_slice(&(action_count as u32).to_le_bytes());
    payload.extend_from_slice(&(scaffold_bytes.len() as u32).to_le_bytes());
    payload.extend_from_slice(scaffold_bytes);
    payload.extend_from_slice(&(objects.len() as u32).to_le_bytes());
    for bytes in objects {
        payload.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        payload.extend_from_slice(bytes);
    }
    payload
}

#[cfg(windows)]
struct LibArgs {
    externs: Vec<(String, String)>,
    lib_dirs: Vec<OsString>,
    edition: String,
}

#[cfg(windows)]
impl LibArgs {
    fn parse(args: &[OsString]) -> LibArgs {
        let mut externs = Vec::new();
        let mut lib_dirs = Vec::new();
        let mut edition = "--edition=2021".to_string();
        let mut index = 0usize;
        while index < args.len() {
            let arg = args[index].to_string_lossy();
            if arg == "--extern" {
                if let Some(value) = args.get(index + 1) {
                    let value = value.to_string_lossy();
                    if let Some((name, path)) = value.split_once('=') {
                        externs.push((name.to_string(), path.to_string()));
                    }
                }
                index += 2;
                continue;
            }
            if arg == "-L" {
                if let Some(value) = args.get(index + 1) {
                    lib_dirs.push(value.clone());
                }
                index += 2;
                continue;
            }
            if arg == "--edition" {
                if let Some(value) = args.get(index + 1) {
                    edition = format!("--edition={}", value.to_string_lossy());
                }
                index += 2;
                continue;
            }
            if arg.starts_with("--edition=") {
                edition = arg.to_string();
            }
            index += 1;
        }
        LibArgs {
            externs,
            lib_dirs,
            edition,
        }
    }

    fn push_externs(&self, args: &mut Vec<OsString>, app_crate: &str, app_rmeta: &Path) {
        for (name, path) in &self.externs {
            if name == app_crate {
                continue;
            }
            args.push(OsString::from("--extern"));
            args.push(OsString::from(format!("{name}={path}")));
        }
        args.push(OsString::from("--extern"));
        args.push(OsString::from(format!(
            "{app_crate}={}",
            app_rmeta.to_string_lossy()
        )));
    }

    fn scaffold_args(
        &self,
        app_crate: &str,
        app_rmeta: &Path,
        source: &Path,
        out_dir: &Path,
    ) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        for value in [
            "--crate-name".to_string(),
            format!("{app_crate}_hot_slice"),
            self.edition.clone(),
        ] {
            args.push(OsString::from(value));
        }
        args.push(source.as_os_str().to_os_string());
        for value in [
            "--crate-type",
            "lib",
            "--emit=link",
            "-C",
            "opt-level=z",
            "-C",
            "codegen-units=4",
            "-C",
            "lto=off",
            "-C",
            "embed-bitcode=no",
            "-C",
            "debuginfo=0",
            "-C",
            "debug-assertions=off",
            "-C",
            "overflow-checks=off",
        ] {
            args.push(OsString::from(value));
        }
        args.push(OsString::from("--out-dir"));
        args.push(out_dir.as_os_str().to_os_string());
        self.push_externs(&mut args, app_crate, app_rmeta);
        for directory in &self.lib_dirs {
            args.push(OsString::from("-L"));
            args.push(directory.clone());
        }
        args
    }

    fn hot_args(
        &self,
        app_crate: &str,
        app_rmeta: &Path,
        source: &Path,
        out_dir: &Path,
        incremental: &Path,
    ) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        for value in [
            "--crate-name".to_string(),
            format!("{app_crate}_hot_slice"),
            self.edition.clone(),
        ] {
            args.push(OsString::from(value));
        }
        args.push(source.as_os_str().to_os_string());
        for value in [
            "--crate-type",
            "lib",
            "--emit=obj",
            "-C",
            "opt-level=0",
            "-C",
            "codegen-units=5",
            "-C",
            "lto=off",
            "-C",
            "embed-bitcode=no",
            "-C",
            "debuginfo=0",
            "-C",
            "debug-assertions=off",
            "-C",
            "overflow-checks=off",
        ] {
            args.push(OsString::from(value));
        }
        args.push(OsString::from("--out-dir"));
        args.push(out_dir.as_os_str().to_os_string());
        args.push(OsString::from("-C"));
        args.push(OsString::from(format!(
            "incremental={}",
            incremental.to_string_lossy()
        )));
        self.push_externs(&mut args, app_crate, app_rmeta);
        for directory in &self.lib_dirs {
            args.push(OsString::from("-L"));
            args.push(directory.clone());
        }
        args
    }
}

#[cfg(windows)]
fn find_app_rmeta(args: &[OsString], crate_name: &str) -> Result<PathBuf, String> {
    let mut out_dir: Option<PathBuf> = None;
    let mut extra = String::new();
    let mut index = 0usize;
    while index < args.len() {
        let arg = args[index].to_string_lossy();
        if arg == "--out-dir" {
            if let Some(value) = args.get(index + 1) {
                out_dir = Some(PathBuf::from(value));
            }
            index += 2;
            continue;
        }
        if arg == "-C" {
            if let Some(value) = args.get(index + 1) {
                let value = value.to_string_lossy();
                if let Some(rest) = value.strip_prefix("extra-filename=") {
                    extra = rest.to_string();
                }
            }
            index += 2;
            continue;
        }
        if let Some(rest) = arg.strip_prefix("-Cextra-filename=") {
            extra = rest.to_string();
        }
        index += 1;
    }
    let out_dir = out_dir.ok_or_else(|| "captured library args have no --out-dir".to_string())?;
    let direct = out_dir.join(format!("lib{crate_name}{extra}.rmeta"));
    if direct.is_file() {
        return Ok(direct);
    }
    let prefix = format!("lib{crate_name}");
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&out_dir)
        .map_err(|error| error.to_string())?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with(&prefix) || !name.ends_with(".rmeta") {
                return None;
            }
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .collect();
    candidates.sort_by(|left, right| right.0.cmp(&left.0));
    candidates
        .into_iter()
        .map(|(_, path)| path)
        .next()
        .ok_or_else(|| {
            format!(
                "no app rmeta found for {crate_name} in {}",
                out_dir.display()
            )
        })
}

#[cfg(windows)]
mod pipe {
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use std::sync::atomic::{AtomicU64, Ordering};

    type Handle = *mut c_void;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    const PIPE_ACCESS_INBOUND: u32 = 0x0000_0001;
    const PIPE_TYPE_BYTE: u32 = 0x0000_0004;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
    const ERROR_PIPE_CONNECTED: u32 = 535;
    const ERROR_BROKEN_PIPE: u32 = 109;
    const ERROR_PIPE_NOT_CONNECTED: u32 = 233;
    static PIPE_SEQ: AtomicU64 = AtomicU64::new(1);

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
        fn ReadFile(
            handle: Handle,
            buffer: *mut u8,
            to_read: u32,
            read: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        fn GetLastError() -> u32;
        fn GetCurrentThreadId() -> u32;
        fn OpenThread(access: u32, inherit: i32, thread_id: u32) -> Handle;
        fn CancelSynchronousIo(thread: Handle) -> i32;
    }

    const THREAD_TERMINATE: u32 = 0x0001;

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
            let wide: Vec<u16> = OsStr::new(path)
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
            if error != ERROR_PIPE_CONNECTED {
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
}
