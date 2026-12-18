//! Thin-plugin rebuilds for `iron dev --refresh` on Windows GNU toolchains.
//!
//! When the application is a library plus binary with the standard `build`,
//! `routes::draw` and `migrations::all` shape, `iron dev` can keep one host
//! process alive. The host is compiled once from the captured binary rustc
//! invocation, with its symbols exported. Controller-only and `routes.rs`-only
//! edits use a guarded hot slice: an expanded controller or route wrapper
//! compiles to object files against a prebuilt scaffold DLL, a watcher thread
//! reads those objects while rustc finishes, and the host maps them directly
//! into executable memory and patches its own dispatch slots. Other source
//! edits compile a fresh full plugin and link it against a reduced import
//! library; `rust-lld` writes
//! the DLL to a named pipe and the host maps the PE image by hand (with a
//! `LoadLibraryW` fallback). Both swap the router without restarting. Old
//! images stay mapped until the host exits, so requests still using a previous
//! generation never point at unloaded code. Setup and link failures, and
//! non-Windows hosts, fall back to the normal replay and process-swap path;
//! rustc diagnostics from the plugin compile keep the old generation serving.
//! Later generations reuse the host's `AppServices` and run `routes::draw` plus
//! `migrations::all`; setup done directly in the app's `build()` (beyond the
//! services) is not re-run, so apps that rely on that need the fallback path.

#[cfg(windows)]
mod args;
#[cfg(windows)]
mod file_read;
mod link;
#[cfg(windows)]
mod pipe;

use std::collections::BTreeSet;
#[cfg(windows)]
use std::collections::HashMap;
use std::ffi::OsString;
#[cfg(windows)]
use std::io::{Read as _, Write as _};
#[cfg(windows)]
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use super::hot_object;
#[cfg(windows)]
use super::hot_preflight;
use super::hot_slice::{self, HotPlan};
use super::replay;

const HOST_SOURCE: &str = include_str!("thin_host.rs");
const PE_LOADER_SOURCE: &str = include_str!("pe_loader.rs");
const HOT_OBJECT_SOURCE: &str = include_str!("hot_object.rs");
const HOT_MAPPER_SOURCE: &str = include_str!("hot_mapper.rs");
const PLUGIN_PLUGIN_CRATE_SUFFIX: &str = "_thin_plugin";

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
    imports: link::ImportLibrary,
    export_def: PathBuf,
    lld: PathBuf,
    crt_objects: Vec<OsString>,
    lib_dirs: Vec<OsString>,
    crtend: OsString,
    next_generation: u32,
    hot: Option<HotRuntime>,
    pending_bytes: Option<Vec<u8>>,
    pending_hot: Option<Vec<u8>>,
    pending_hot_installs_actions: bool,
    hot_activation: bool,
    last_activation_hot: bool,
}

struct HotRuntime {
    plan: HotPlan,
    generated_home: PathBuf,
    hot_src: PathBuf,
    hot_out: PathBuf,
    hot_inc: PathBuf,
    routes_src: PathBuf,
    routes_out: PathBuf,
    routes_inc: PathBuf,
    hot_dirs: Vec<OsString>,
    action_objects: Vec<Vec<u8>>,
    action_slots_current: bool,
    scaffold_bytes: Vec<u8>,
    worker: Option<super::rustc_worker::Worker>,
    worker_unavailable: bool,
    route_worker: Option<super::rustc_worker::Worker>,
    route_worker_unavailable: bool,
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
            self.pending_hot_installs_actions = false;
            self.rebuild_full()
        }
    }
}

/// Track whether the host's action slots hold the current action image. The
/// flag changes only after the activation POST reply is known, so a rejected
/// or lost activation never lets a later route payload omit the action objects
/// while the host still has older slots.
fn action_slots_after_activation(
    current: bool,
    hot: bool,
    installs_actions: bool,
    ok: bool,
) -> bool {
    if !hot {
        current
    } else if ok {
        current || installs_actions
    } else {
        false
    }
}

#[cfg(windows)]
pub(super) fn activate(host: &mut Host, dll: &Path) -> Result<(), String> {
    let hot = host.hot_activation;
    host.hot_activation = false;
    host.last_activation_hot = hot;
    let installs_actions = std::mem::take(&mut host.pending_hot_installs_actions);
    let result = activate_request(host, dll, hot);
    if let Some(runtime) = host.hot.as_mut() {
        runtime.action_slots_current = action_slots_after_activation(
            runtime.action_slots_current,
            hot,
            installs_actions,
            result.is_ok(),
        );
    }
    result
}

#[cfg(windows)]
fn activate_request(host: &mut Host, dll: &Path, hot: bool) -> Result<(), String> {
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
    let lld =
        link::find_lld(&rustc).ok_or_else(|| "rust-lld was not found next to rustc".to_string())?;
    let tool_env = bin_invocation.env.clone();
    let tool_cwd = bin_invocation.cwd.clone();
    let crt_objects = link::gcc_crt_objects(&tool_env, &tool_cwd)?;
    let lib_dirs = link::gcc_lib_dirs(&tool_env, &tool_cwd)?;
    let crtend = link::gcc_file("crtend.o", &tool_env, &tool_cwd)?;

    let plugin_out = work_dir.join("plugin_out");
    std::fs::create_dir_all(&plugin_out).map_err(|error| error.to_string())?;
    let mut plugin_args = lib_invocation.args.clone();
    let source_index = args::find_source_arg(&plugin_args)
        .ok_or_else(|| "no library source argument".to_string())?;
    plugin_args[source_index] = work_dir.join("src").join("lib.rs").into_os_string();
    args::replace_flag_value(
        &mut plugin_args,
        "--crate-name",
        std::ffi::OsStr::new(&format!("{}{}", crate_name, PLUGIN_PLUGIN_CRATE_SUFFIX)),
    );
    args::replace_flag_value(&mut plugin_args, "--out-dir", plugin_out.as_os_str());
    args::set_incremental(&mut plugin_args, &work_dir.join("plugin_inc"));
    args::tune_plugin_args(&mut plugin_args);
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
    let objects = link::find_objects(&plugin_out);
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
    std::fs::write(work_dir.join("hot_object.rs"), HOT_OBJECT_SOURCE)
        .map_err(|error| error.to_string())?;
    std::fs::write(work_dir.join("hot_mapper.rs"), HOT_MAPPER_SOURCE)
        .map_err(|error| error.to_string())?;
    std::fs::write(work_dir.join("pe_loader.rs"), PE_LOADER_SOURCE)
        .map_err(|error| error.to_string())?;
    std::fs::write(work_dir.join("thin_host.rs"), HOST_SOURCE)
        .map_err(|error| error.to_string())?;
    let host_text = format!(
        "#[tokio::main]\nasync fn main() {{\n{coverage}    thin_host::iron_dev_host_main().await;\n}}\nmod hot_object;\nmod hot_mapper;\nmod pe_loader;\nmod thin_host;\n"
    );
    std::fs::write(&host_source, host_text).map_err(|error| error.to_string())?;
    let host_exe = host_dir.join(format!("iron_dev_host{}", std::env::consts::EXE_SUFFIX));
    let extra_def = work_dir.join("host-extra.def");
    let _ = std::fs::remove_file(&extra_def);
    // The host owns the hot dispatch slots. Export the two reader functions so
    // the scaffold stub, route-table slices and mapped objects resolve them.
    let slot_exports: BTreeSet<String> = ["__iron_hot_slot", "__iron_hot_routes_slot"]
        .into_iter()
        .map(str::to_string)
        .collect();
    link::write_extra_def(&extra_def, &slot_exports)?;
    link::build_host(
        &bin_invocation,
        &host_source,
        &host_dir,
        Some(&extra_def),
        &tool_env,
        &tool_cwd,
    )?;
    let mut host_exports = link::read_host_exports(&host_exe, &tool_env, &tool_cwd)?;
    for name in &slot_exports {
        host_exports.insert(name.clone());
    }
    let unresolved = link::unresolved_symbols(&objects, &tool_env, &tool_cwd)?;
    let extra = link::extra_exports(&unresolved, &host_exports);
    if !extra.is_empty() {
        let mut all = slot_exports;
        all.extend(extra.iter().cloned());
        link::write_extra_def(&extra_def, &all)?;
        link::build_host(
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
    let imports = link::ImportLibrary::new(
        work_dir.join("host-import.def"),
        work_dir.join("host-import.dll.a"),
    );
    imports.write(&lld, &unresolved, &host_exports, &tool_env, &tool_cwd)?;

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
        imports,
        export_def,
        lld,
        crt_objects,
        lib_dirs,
        crtend,
        next_generation: 1,
        hot: None,
        pending_bytes: None,
        pending_hot: None,
        pending_hot_installs_actions: false,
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
impl Host {
    fn rebuild_full(&mut self) -> BuildOutcome {
        let rebuild_started = std::time::Instant::now();
        let source_started = std::time::Instant::now();
        if write_plugin_source(&self.app_root, &self.work_dir, self.has_prepare).is_err() {
            return BuildOutcome::Unavailable;
        }
        let source_ms = source_started.elapsed().as_secs_f64() * 1000.0;
        let out_dir = self.work_dir.join("plugin_out");
        let _ = std::fs::remove_dir_all(&out_dir);
        if std::fs::create_dir_all(&out_dir).is_err() {
            return BuildOutcome::Unavailable;
        }
        let mut args = self.lib_invocation.args.clone();
        let Some(source_index) = args::find_source_arg(&args) else {
            return BuildOutcome::Unavailable;
        };
        let copied_lib = self.work_dir.join("src").join("lib.rs");
        args[source_index] = copied_lib.into_os_string();
        args::replace_flag_value(
            &mut args,
            "--crate-name",
            std::ffi::OsStr::new(&format!(
                "{}{}",
                self.crate_name, PLUGIN_PLUGIN_CRATE_SUFFIX
            )),
        );
        args::replace_flag_value(&mut args, "--out-dir", out_dir.as_os_str());
        args::set_incremental(&mut args, &self.work_dir.join("plugin_inc"));
        args::tune_plugin_args(&mut args);
        let invocation = replay::Invocation {
            rustc: self.lib_invocation.rustc.clone(),
            cwd: self.lib_invocation.cwd.clone(),
            args,
            env: self.lib_invocation.env.clone(),
        };
        let compile_started = std::time::Instant::now();
        match replay::run_invocation(&invocation) {
            Ok(replay::InvocationResult::Success { .. }) => {}
            Ok(replay::InvocationResult::Failed { message }) => {
                return BuildOutcome::Failed(message);
            }
            Err(_) => return BuildOutcome::Unavailable,
        }
        let compile_ms = compile_started.elapsed().as_secs_f64() * 1000.0;
        let objects = link::find_objects(&out_dir);
        if objects.is_empty() {
            return BuildOutcome::Unavailable;
        }
        let object_bytes: usize = objects
            .iter()
            .filter_map(|path| std::fs::metadata(path).ok())
            .map(|metadata| metadata.len() as usize)
            .sum();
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
        let imports = self.imports.clone();
        let link_started = std::time::Instant::now();
        let link_result = self.link_with_retry(&objects, None, &export_def, &dll, &imports);
        let link_ms = link_started.elapsed().as_secs_f64() * 1000.0;
        if super::timing_enabled() {
            let total_ms = rebuild_started.elapsed().as_secs_f64() * 1000.0;
            eprintln!(
                "[iron dev timing] full rebuild: source {source_ms:.1} ms, compile {compile_ms:.1} ms ({} objects, {object_bytes} bytes), link {link_ms:.1} ms, total {total_ms:.1} ms",
                objects.len()
            );
        }
        match link_result {
            Ok(bytes) => {
                self.pending_bytes = bytes;
                self.pending_hot = None;
                self.pending_hot_installs_actions = false;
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

    fn fallback_hot_to_full(
        &mut self,
        routes: bool,
        mut runtime: HotRuntime,
        snapshot: std::collections::BTreeMap<String, Vec<u8>>,
    ) -> HotAttempt {
        self.pending_hot_installs_actions = false;
        if routes {
            self.hot = None;
        } else {
            runtime.plan.baseline = snapshot;
            runtime.action_objects.clear();
            runtime.action_slots_current = false;
            self.hot = Some(runtime);
        }
        HotAttempt::Done(self.rebuild_full())
    }

    fn try_hot_rebuild(&mut self) -> HotAttempt {
        let rebuild_started = std::time::Instant::now();
        let Some(mut runtime) = self.hot.take() else {
            return HotAttempt::Fallback;
        };
        let guard_started = std::time::Instant::now();
        let change = match runtime
            .plan
            .guard_change(&self.app_root, &runtime.generated_home)
        {
            Ok(change) => change,
            Err(reason) => {
                if super::timing_enabled() {
                    eprintln!("[iron dev timing] hot slice fallback: {reason}");
                }
                self.hot = None;
                return HotAttempt::Fallback;
            }
        };
        let guard_ms = guard_started.elapsed().as_secs_f64() * 1000.0;
        let (snapshot, routes) = match change {
            hot_slice::HotChange::Controller(snapshot) => (snapshot, false),
            hot_slice::HotChange::Routes(snapshot) => (snapshot, true),
        };
        if routes && runtime.action_objects.is_empty() {
            if super::timing_enabled() {
                eprintln!(
                    "[iron dev timing] routes hot slice has no cached action objects, falling back to full plugin"
                );
            }
            return self.fallback_hot_to_full(true, runtime, snapshot);
        }
        let literal_started = std::time::Instant::now();
        let mut patched_objects: Option<Vec<Vec<u8>>> = None;
        if !routes {
            let old_source = runtime
                .plan
                .baseline
                .get(&runtime.plan.controller_rel)
                .and_then(|bytes| std::str::from_utf8(bytes).ok());
            let new_source = snapshot
                .get(&runtime.plan.controller_rel)
                .and_then(|bytes| std::str::from_utf8(bytes).ok());
            if let (Some(old_source), Some(new_source)) = (old_source, new_source) {
                if let Some(patches) = hot_slice::literal_only_changes(old_source, new_source) {
                    match patch_action_objects(&runtime.action_objects, &patches) {
                        Ok(objects) => patched_objects = Some(objects),
                        Err(reason) => {
                            if super::timing_enabled() {
                                eprintln!("[iron dev timing] literal patch unavailable: {reason}");
                            }
                        }
                    }
                }
            }
        }
        let literal_patch_ms = if patched_objects.is_some() {
            literal_started.elapsed().as_secs_f64() * 1000.0
        } else {
            0.0
        };
        let (object_bytes, compile_ms, read_ms) = if let Some(objects) = patched_objects {
            (objects, 0.0, 0.0)
        } else {
            let (source, out_dir, inc_dir, role) = if routes {
                (
                    runtime.routes_src.clone(),
                    runtime.routes_out.clone(),
                    runtime.routes_inc.clone(),
                    "routes",
                )
            } else {
                (
                    runtime.hot_src.clone(),
                    runtime.hot_out.clone(),
                    runtime.hot_inc.clone(),
                    "slice",
                )
            };
            let compile_started = std::time::Instant::now();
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
            let parsed = args::LibArgs::parse(&self.lib_invocation.args);
            let rmeta = match args::find_app_rmeta(&self.lib_invocation.args, &self.crate_name) {
                Ok(rmeta) => rmeta,
                Err(_) => {
                    self.hot = Some(runtime);
                    return HotAttempt::Fallback;
                }
            };
            let args = parsed.hot_args(
                &self.crate_name,
                &rmeta,
                &source,
                &out_dir,
                &inc_dir,
                Some(&runtime.hot_dirs),
                role,
            );
            let invocation = replay::Invocation {
                rustc: self.lib_invocation.rustc.clone(),
                cwd: self.lib_invocation.cwd.clone(),
                args,
                env: self.lib_invocation.env.clone(),
            };
            let reader = start_object_reader(&out_dir);
            let (worker, worker_unavailable) = if routes {
                (
                    &mut runtime.route_worker,
                    &mut runtime.route_worker_unavailable,
                )
            } else {
                (&mut runtime.worker, &mut runtime.worker_unavailable)
            };
            let compile_result =
                compile_hot_slice(&invocation, worker, worker_unavailable, !routes);
            let pre_read = reader.finish();
            match compile_result {
                Ok(replay::InvocationResult::Success { .. }) => {}
                Ok(replay::InvocationResult::Failed { message }) => {
                    if routes {
                        // The full plugin compiles the new route table from the
                        // source copy. The setup scaffold still points at the old
                        // routes, so retire the hot plan for this session.
                        if super::timing_enabled() {
                            eprintln!(
                                "[iron dev timing] routes hot slice compile failed, retrying full plugin: {}",
                                message.lines().next().unwrap_or("build failed")
                            );
                        }
                        return self.fallback_hot_to_full(true, runtime, snapshot);
                    }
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
                    return self.fallback_hot_to_full(false, runtime, snapshot);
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
            let objects = link::find_objects(&out_dir);
            if objects.is_empty() {
                if routes {
                    return self.fallback_hot_to_full(true, runtime, snapshot);
                }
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
                        .map_or_else(|| file_read::mapped(path), Ok)
                })
                .collect::<Result<Vec<_>, _>>()
            {
                Ok(bytes) => bytes,
                Err(reason) => {
                    if super::timing_enabled() {
                        eprintln!(
                            "[iron dev timing] hot objects fell back to full plugin: {reason}"
                        );
                    }
                    return self.fallback_hot_to_full(routes, runtime, snapshot);
                }
            };
            let read_ms = read_started.elapsed().as_secs_f64() * 1000.0;
            (object_bytes, compile_ms, read_ms)
        };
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
                return self.fallback_hot_to_full(routes, runtime, snapshot);
            }
        };
        if let Err(reason) = hot_preflight::preflight(&parsed_objects, &self.host_exports) {
            if super::timing_enabled() {
                eprintln!("[iron dev timing] hot objects fell back to full plugin: {reason}");
            }
            if routes {
                self.hot = None;
                return HotAttempt::Done(self.rebuild_full());
            }
            runtime.plan.baseline = snapshot;
            runtime.action_objects.clear();
            runtime.action_slots_current = false;
            self.hot = Some(runtime);
            return HotAttempt::Done(self.rebuild_full());
        }
        let preflight_ms = preflight_started.elapsed().as_secs_f64() * 1000.0;
        let pack_started = std::time::Instant::now();
        let installs_actions = !routes || !runtime.action_slots_current;
        let payload = if routes {
            // After a controller payload the host already holds an action
            // image for the current controller, so a route-only payload sends
            // no action objects and the host keeps the active action slots.
            let action_objects: &[Vec<u8>] = if runtime.action_slots_current {
                &[]
            } else {
                &runtime.action_objects
            };
            pack_routes_payload(
                &runtime.scaffold_bytes,
                runtime.plan.action_count(),
                action_objects,
                &object_bytes,
            )
        } else {
            pack_hot_payload(
                &runtime.scaffold_bytes,
                runtime.plan.action_count(),
                &object_bytes,
            )
        };
        let pack_ms = pack_started.elapsed().as_secs_f64() * 1000.0;
        self.next_generation = self.next_generation.wrapping_add(1);
        let dll = self
            .work_dir
            .join("plugins")
            .join(format!("plugin-{}.dll", self.next_generation));
        runtime.plan.baseline = snapshot;
        if !routes {
            runtime.action_objects = object_bytes.clone();
        }
        self.hot = Some(runtime);
        self.pending_bytes = None;
        self.pending_hot = Some(payload);
        self.pending_hot_installs_actions = installs_actions;
        self.hot_activation = true;
        if super::timing_enabled() {
            let total_ms = rebuild_started.elapsed().as_secs_f64() * 1000.0;
            let bytes_total: usize = object_bytes.iter().map(|bytes| bytes.len()).sum();
            let label = if routes {
                "routes hot rebuild"
            } else {
                "hot rebuild"
            };
            eprintln!(
                "[iron dev timing] {label}: guard {guard_ms:.1} ms, compile {compile_ms:.1} ms, literal patch {literal_patch_ms:.1} ms, read {read_ms:.1} ms ({} objects, {bytes_total} bytes), preflight {preflight_ms:.1} ms, pack {pack_ms:.1} ms, total {total_ms:.1} ms",
                object_bytes.len()
            );
        }
        HotAttempt::Done(BuildOutcome::Built(dll))
    }

    fn prepare_hot_slice(&mut self) -> Result<(), String> {
        let plan = hot_slice::discover(&self.app_root)?;
        let parsed = args::LibArgs::parse(&self.lib_invocation.args);
        let app_crate = self.crate_name.clone();
        let app_rmeta = args::find_app_rmeta(&self.lib_invocation.args, &app_crate)?;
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
        let base_rlib = link::find_rlib(&base_out)
            .ok_or_else(|| "hot scaffold rustc produced no rlib".to_string())?;
        let export_def = hot_root.join("scaffold-export.def");
        std::fs::write(&export_def, "EXPORTS\n    iron_thin_build\n")
            .map_err(|error| error.to_string())?;
        let scaffold_dll = hot_root.join("scaffold.dll");
        let _ = std::fs::remove_file(&scaffold_dll);
        // Keep scaffold imports separate so this refresh cannot shrink the
        // plugin import library that full rebuilds use.
        let scaffold_imports = link::ImportLibrary::new(
            hot_root.join("scaffold-import.def"),
            hot_root.join("scaffold-import.dll.a"),
        );
        let scaffold_bytes = match self.link_with_retry(
            &[],
            Some(&base_rlib),
            &export_def,
            &scaffold_dll,
            &scaffold_imports,
        ) {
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
        let routes_src = hot_root.join("routes_lib.rs");
        std::fs::write(
            &routes_src,
            plan.routes_lib_source(&app_crate, &stub_home, &routes_path),
        )
        .map_err(|error| error.to_string())?;
        let routes_out = hot_root.join("routes_out");
        let routes_inc = hot_root.join("routes_inc");
        std::fs::create_dir_all(&routes_out).map_err(|error| error.to_string())?;
        let hot_dirs = parsed.hot_search_dirs(&app_rmeta, &hot_root.join("hot_deps"));
        let warm_args = parsed.hot_args(
            &app_crate,
            &app_rmeta,
            &hot_src,
            &hot_out,
            &hot_inc,
            Some(&hot_dirs),
            "slice",
        );
        let warm_invocation = replay::Invocation {
            rustc: self.lib_invocation.rustc.clone(),
            cwd: self.lib_invocation.cwd.clone(),
            args: warm_args.clone(),
            env: self.lib_invocation.env.clone(),
        };
        let (controller_worker, worker_unavailable) =
            warm_slice_worker(&warm_invocation, &hot_out, &hot_inc, "controller");
        if controller_worker.is_none() {
            self.run_lib_command(&warm_args)?;
        }
        let warm_objects = link::find_objects(&hot_out);
        if warm_objects.is_empty() {
            return Err("hot warm compile produced no objects".to_string());
        }
        let action_objects = warm_objects
            .iter()
            .filter_map(|path| file_read::mapped(path).ok())
            .collect::<Vec<_>>();
        // Warm the routes slice too. When an app's route table cannot be a
        // slice, setup still keeps the controller hot slice and route edits
        // fall back to the full plugin.
        let warm_routes = parsed.hot_args(
            &app_crate,
            &app_rmeta,
            &routes_src,
            &routes_out,
            &routes_inc,
            Some(&hot_dirs),
            "routes",
        );
        let warm_route_invocation = replay::Invocation {
            rustc: self.lib_invocation.rustc.clone(),
            cwd: self.lib_invocation.cwd.clone(),
            args: warm_routes.clone(),
            env: self.lib_invocation.env.clone(),
        };
        let (route_worker, route_worker_unavailable) =
            warm_slice_worker(&warm_route_invocation, &routes_out, &routes_inc, "routes");
        if route_worker.is_none() {
            let _ = self.run_lib_command(&warm_routes);
        }
        self.hot = Some(HotRuntime {
            plan,
            generated_home,
            hot_src,
            hot_out,
            hot_inc,
            routes_src,
            routes_out,
            routes_inc,
            hot_dirs,
            action_objects,
            action_slots_current: false,
            scaffold_bytes,
            worker: controller_worker,
            worker_unavailable,
            route_worker,
            route_worker_unavailable,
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
fn warm_slice_worker(
    invocation: &replay::Invocation,
    out_dir: &Path,
    inc_dir: &Path,
    label: &str,
) -> (Option<super::rustc_worker::Worker>, bool) {
    match super::rustc_worker::Worker::start(invocation) {
        Ok(mut worker) => match worker.compile(invocation) {
            Ok(()) if !link::find_objects(out_dir).is_empty() => (Some(worker), false),
            result => {
                if super::timing_enabled() {
                    let reason = match result {
                        Err(reason) => reason,
                        Ok(()) => "warm compile produced no objects".to_string(),
                    };
                    eprintln!("[iron dev timing] hot slice {label} rustc worker failed: {reason}");
                }
                let _ = std::fs::remove_dir_all(out_dir);
                let _ = std::fs::remove_dir_all(inc_dir);
                let _ = std::fs::create_dir_all(out_dir);
                (None, true)
            }
        },
        Err(reason) => {
            if super::timing_enabled() {
                eprintln!("[iron dev timing] hot slice {label} rustc worker unavailable: {reason}");
            }
            (None, true)
        }
    }
}

#[cfg(windows)]
fn compile_hot_slice(
    invocation: &replay::Invocation,
    worker: &mut Option<super::rustc_worker::Worker>,
    unavailable: &mut bool,
    keep_replacement: bool,
) -> std::io::Result<replay::InvocationResult> {
    if worker.is_none() && !*unavailable {
        match super::rustc_worker::Worker::start(invocation) {
            Ok(started) => *worker = Some(started),
            Err(reason) => {
                if super::timing_enabled() {
                    eprintln!("[iron dev timing] hot slice rustc worker unavailable: {reason}");
                }
                *unavailable = true;
            }
        }
    }
    if let Some(active) = worker.as_mut() {
        match active.compile(invocation) {
            Ok(()) => return Ok(replay::InvocationResult::Success { linked: None }),
            Err(reason) => {
                if super::timing_enabled() {
                    eprintln!("[iron dev timing] hot slice rustc worker stopped: {reason}");
                }
                *worker = None;
                // Start a replacement now so its DLL page-in overlaps the
                // normal rustc fallback. Keep it only if the edit failed to
                // build; then the next edit can use the warm worker again.
                // Route compile failures retire the hot plan, so they skip
                // this spawn.
                let replacement = if *unavailable || !keep_replacement {
                    None
                } else {
                    match super::rustc_worker::Worker::start(invocation) {
                        Ok(started) => Some(started),
                        Err(reason) => {
                            if super::timing_enabled() {
                                eprintln!(
                                    "[iron dev timing] hot slice rustc worker unavailable: {reason}"
                                );
                            }
                            *unavailable = true;
                            None
                        }
                    }
                };
                let fallback = replay::run_invocation(invocation)?;
                if matches!(fallback, replay::InvocationResult::Success { .. }) {
                    *unavailable = true;
                } else {
                    *worker = replacement;
                }
                return Ok(fallback);
            }
        }
    }
    replay::run_invocation(invocation)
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
                    if let Some(bytes) = file_read::closed(&path) {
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
fn raw_section_spans(data: &[u8]) -> Result<Vec<(usize, usize, usize)>, String> {
    if data.len() < 20 {
        return Err("COFF object is too small".to_string());
    }
    let section_count = u16::from_le_bytes([data[2], data[3]]) as usize;
    let optional_size = u16::from_le_bytes([data[16], data[17]]) as usize;
    let table = 20usize
        .checked_add(optional_size)
        .ok_or_else(|| "COFF section table overflow".to_string())?;
    let mut spans = Vec::with_capacity(section_count);
    for index in 0..section_count {
        let base = table
            .checked_add(index * 40)
            .ok_or_else(|| "COFF section header overflow".to_string())?;
        if base + 40 > data.len() {
            return Err("truncated COFF section header".to_string());
        }
        let raw_size = u32::from_le_bytes([
            data[base + 16],
            data[base + 17],
            data[base + 18],
            data[base + 19],
        ]) as usize;
        let raw_ptr = u32::from_le_bytes([
            data[base + 20],
            data[base + 21],
            data[base + 22],
            data[base + 23],
        ]) as usize;
        if raw_size > 0
            && raw_ptr
                .checked_add(raw_size)
                .is_none_or(|end| end > data.len())
        {
            return Err("COFF section raw data outside object".to_string());
        }
        spans.push((index + 1, raw_ptr, raw_size));
    }
    Ok(spans)
}

/// Patch same-length string literals into cached hot objects. The caller only
/// passes changes found by `hot_slice::literal_only_changes`, and every patch
/// must hit one `.rdata` byte run that a fat-pointer descriptor (an `ADDR64`
/// relocation to the section plus the matching length) points at. Any
/// ambiguity, overlap or missing descriptor returns an error so the caller
/// falls back to rustc.
#[cfg(windows)]
fn patch_action_objects(
    objects: &[Vec<u8>],
    patches: &[hot_slice::LiteralPatch],
) -> Result<Vec<Vec<u8>>, String> {
    if objects.is_empty() || patches.is_empty() {
        return Err("no cached objects or patches".to_string());
    }
    let mut parsed_objects = Vec::with_capacity(objects.len());
    let mut spans_per_object = Vec::with_capacity(objects.len());
    for bytes in objects {
        parsed_objects.push(hot_object::parse(bytes)?);
        spans_per_object.push(raw_section_spans(bytes)?);
    }
    let mut found: Vec<Option<(usize, usize, usize)>> = vec![None; patches.len()];
    let mut counts = vec![0usize; patches.len()];
    for (object_index, object) in parsed_objects.iter().enumerate() {
        let spans: HashMap<usize, (usize, usize)> = spans_per_object[object_index]
            .iter()
            .map(|&(number, raw_ptr, raw_size)| (number, (raw_ptr, raw_size)))
            .collect();
        for (section_index, section) in object.sections.iter().enumerate() {
            let Some(&(raw_ptr, raw_size)) = spans.get(&section.number) else {
                continue;
            };
            if raw_size == 0 {
                continue;
            }
            let raw = &objects[object_index][raw_ptr..raw_ptr + raw_size];
            for (patch_index, patch) in patches.iter().enumerate() {
                if patch.old.is_empty() || patch.old.len() > raw.len() {
                    continue;
                }
                let mut cursor = 0usize;
                while cursor + patch.old.len() <= raw.len() {
                    let Some(offset) = raw[cursor..]
                        .windows(patch.old.len())
                        .position(|window| window == patch.old.as_slice())
                    else {
                        break;
                    };
                    let hit = cursor + offset;
                    counts[patch_index] += 1;
                    found[patch_index] = Some((object_index, section_index, hit));
                    cursor = hit + 1;
                }
            }
        }
    }
    let mut sites: Vec<(usize, usize, usize, Vec<u8>)> = Vec::with_capacity(patches.len());
    let mut descriptor_spans: Vec<(usize, usize, usize)> = Vec::with_capacity(patches.len());
    for (patch_index, patch) in patches.iter().enumerate() {
        if counts[patch_index] != 1 {
            return Err(format!(
                "literal {:?} matched {} object locations",
                String::from_utf8_lossy(&patch.old),
                counts[patch_index]
            ));
        }
        let Some((object_index, section_index, hit)) = found[patch_index] else {
            return Err("literal was not found in cached objects".to_string());
        };
        let object = &parsed_objects[object_index];
        let section = &object.sections[section_index];
        if section.kind != hot_object::SectionKind::Rdata {
            return Err("literal bytes are not in .rdata".to_string());
        }
        let data = &section.data;
        let mut descriptor_count = 0usize;
        let mut descriptor_span: Option<(usize, usize)> = None;
        for relocation in &section.relocations {
            if relocation.kind != hot_object::REL_AMD64_ADDR64 {
                continue;
            }
            let Some(end) = relocation.offset.checked_add(16) else {
                return Err("COFF relocation offset overflow".to_string());
            };
            if end > data.len() {
                return Err("literal descriptor outside .rdata".to_string());
            }
            if relocation.offset < hit + patch.old.len() && end > hit {
                return Err("literal descriptor overlaps its payload".to_string());
            }
            let addend = u64::from_le_bytes(
                data[relocation.offset..relocation.offset + 8]
                    .try_into()
                    .unwrap_or([0; 8]),
            ) as usize;
            let length = u64::from_le_bytes(
                data[relocation.offset + 8..relocation.offset + 16]
                    .try_into()
                    .unwrap_or([0; 8]),
            ) as usize;
            if addend != hit || length != patch.old.len() {
                continue;
            }
            let Some(symbol) = object
                .symbols
                .get(relocation.symbol)
                .and_then(|symbol| symbol.as_ref())
            else {
                return Err("literal descriptor has no section symbol".to_string());
            };
            if symbol.value != 0
                || symbol.storage != 3
                || symbol.section <= 0
                || symbol.section as usize != section.number
            {
                return Err("literal descriptor symbol is not the section base".to_string());
            }
            descriptor_count += 1;
            descriptor_span = Some((relocation.offset, end));
        }
        if descriptor_count != 1 {
            return Err(format!(
                "literal has {descriptor_count} matching .rdata pointer descriptors"
            ));
        }
        let Some((descriptor_offset, descriptor_end)) = descriptor_span else {
            return Err("literal has no matching .rdata pointer descriptor".to_string());
        };
        let raw_ptr = spans_per_object[object_index]
            .iter()
            .find(|&&(number, _, _)| number == section.number)
            .map(|&(_, raw_ptr, _)| raw_ptr)
            .ok_or_else(|| "literal section raw span is missing".to_string())?;
        if raw_ptr + descriptor_end > objects[object_index].len() {
            return Err("literal descriptor raw span is outside the object".to_string());
        }
        if patch.old.len() != patch.new.len() {
            return Err("literal patch changes the byte length".to_string());
        }
        descriptor_spans.push((
            object_index,
            raw_ptr + descriptor_offset,
            descriptor_end - descriptor_offset,
        ));
        sites.push((
            object_index,
            raw_ptr + hit,
            patch.old.len(),
            patch.new.clone(),
        ));
    }
    let mut protected: Vec<(usize, usize, usize, bool)> =
        Vec::with_capacity(sites.len() + descriptor_spans.len());
    for &(object_index, offset, len, _) in &sites {
        protected.push((object_index, offset, offset + len, false));
    }
    for &(object_index, offset, len) in &descriptor_spans {
        protected.push((object_index, offset, offset + len, true));
    }
    protected.sort_by_key(|&(object_index, start, end, _)| (object_index, start, end));
    for pair in protected.windows(2) {
        let (left_object, _, left_end, left_is_descriptor) = pair[0];
        let (right_object, right_start, _, right_is_descriptor) = pair[1];
        if left_object == right_object && left_end > right_start {
            return Err(if left_is_descriptor || right_is_descriptor {
                "literal patch overlaps a .rdata pointer descriptor"
            } else {
                "literal patches overlap in one object"
            }
            .to_string());
        }
    }
    let mut patched = objects.to_vec();
    for (object_index, offset, _, replacement) in sites {
        patched[object_index][offset..offset + replacement.len()].copy_from_slice(&replacement);
    }
    Ok(patched)
}

#[cfg(windows)]
fn pack_routes_payload(
    scaffold_bytes: &[u8],
    action_count: usize,
    action_objects: &[Vec<u8>],
    route_objects: &[Vec<u8>],
) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(b"IRONRT01");
    payload.extend_from_slice(&(action_count as u32).to_le_bytes());
    payload.extend_from_slice(&(scaffold_bytes.len() as u32).to_le_bytes());
    payload.extend_from_slice(scaffold_bytes);
    for objects in [action_objects, route_objects] {
        payload.extend_from_slice(&(objects.len() as u32).to_le_bytes());
        for bytes in objects {
            payload.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            payload.extend_from_slice(bytes);
        }
    }
    payload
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn pack_hot_payload_uses_the_ironhot1_layout() {
        let payload = pack_hot_payload(b"scaffold", 2, &[b"object-one".to_vec(), b"two".to_vec()]);
        assert_eq!(&payload[..8], b"IRONHOT1");
        let mut cursor = 8;
        let read_u32 = |cursor: &mut usize| {
            let value = u32::from_le_bytes(payload[*cursor..*cursor + 4].try_into().unwrap());
            *cursor += 4;
            value as usize
        };
        assert_eq!(read_u32(&mut cursor), 2);
        let scaffold_len = read_u32(&mut cursor);
        assert_eq!(&payload[cursor..cursor + scaffold_len], b"scaffold");
        cursor += scaffold_len;
        assert_eq!(read_u32(&mut cursor), 2);
        for expected in [&b"object-one"[..], &b"two"[..]] {
            let len = read_u32(&mut cursor);
            assert_eq!(&payload[cursor..cursor + len], expected);
            cursor += len;
        }
        assert_eq!(cursor, payload.len());
    }

    #[cfg(windows)]
    fn literal_object_layout(
        data: &[u8],
        relocations: &[u32],
        symbol_value: u32,
        symbol_section: i16,
    ) -> Vec<u8> {
        let raw_ptr = 64usize;
        let reloc_ptr = (raw_ptr + data.len() + 3) & !3;
        let symbol_table = (reloc_ptr + relocations.len() * 10 + 3) & !3;
        let string_table = symbol_table + 18;
        let mut object = vec![0u8; string_table + 4];
        object[0..2].copy_from_slice(&0x8664u16.to_le_bytes());
        object[2..4].copy_from_slice(&1u16.to_le_bytes());
        object[8..12].copy_from_slice(&(symbol_table as u32).to_le_bytes());
        object[12..16].copy_from_slice(&1u32.to_le_bytes());
        object[20..26].copy_from_slice(b".rdata");
        object[28..32].copy_from_slice(&(data.len() as u32).to_le_bytes());
        object[36..40].copy_from_slice(&(data.len() as u32).to_le_bytes());
        object[40..44].copy_from_slice(&(raw_ptr as u32).to_le_bytes());
        object[44..48].copy_from_slice(&(reloc_ptr as u32).to_le_bytes());
        object[52..54].copy_from_slice(&(relocations.len() as u16).to_le_bytes());
        object[56..60].copy_from_slice(&0x4000_0000u32.to_le_bytes());
        object[raw_ptr..raw_ptr + data.len()].copy_from_slice(data);
        for (index, &offset) in relocations.iter().enumerate() {
            let base = reloc_ptr + index * 10;
            object[base..base + 4].copy_from_slice(&offset.to_le_bytes());
            object[base + 4..base + 8].copy_from_slice(&0u32.to_le_bytes());
            object[base + 8..base + 10]
                .copy_from_slice(&hot_object::REL_AMD64_ADDR64.to_le_bytes());
        }
        object[symbol_table..symbol_table + 6].copy_from_slice(b".rdata");
        object[symbol_table + 8..symbol_table + 12].copy_from_slice(&symbol_value.to_le_bytes());
        object[symbol_table + 12..symbol_table + 14].copy_from_slice(&symbol_section.to_le_bytes());
        object[symbol_table + 16] = 3;
        object
    }

    #[cfg(windows)]
    fn literal_object(old: &[u8], descriptor: bool) -> Vec<u8> {
        let data_len = 0x30.max(0x20 + old.len().max(16));
        let mut data = vec![0u8; data_len];
        data[8..8 + old.len()].copy_from_slice(old);
        if descriptor {
            data[0x20..0x28].copy_from_slice(&8u64.to_le_bytes());
            data[0x28..0x30].copy_from_slice(&(old.len() as u64).to_le_bytes());
        }
        literal_object_layout(&data, if descriptor { &[0x20] } else { &[] }, 0, 1)
    }

    #[cfg(windows)]
    #[test]
    fn patches_a_unique_literal_descriptor_in_cached_objects() {
        let object = literal_object(b"old-tag", true);
        let patches = [hot_slice::LiteralPatch {
            old: b"old-tag".to_vec(),
            new: b"new-tag".to_vec(),
        }];
        let patched = patch_action_objects(&[object.clone()], &patches).expect("patch");
        assert!(patched[0].windows(7).any(|window| window == b"new-tag"));
        assert!(!patched[0].windows(7).any(|window| window == b"old-tag"));
        assert!(hot_object::parse(&patched[0]).is_ok());
        let missing = [hot_slice::LiteralPatch {
            old: b"absent!".to_vec(),
            new: b"absent?".to_vec(),
        }];
        assert!(patch_action_objects(&[object], &missing).is_err());
        let no_descriptor = literal_object(b"old-tag", false);
        assert!(patch_action_objects(&[no_descriptor], &patches).is_err());
        let duplicate = literal_object(b"old-tag", true);
        assert!(patch_action_objects(&[duplicate.clone(), duplicate], &patches).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn rejects_malformed_literal_descriptors_and_descriptor_overlap() {
        let old = b"old-tag";
        let patches = [hot_slice::LiteralPatch {
            old: old.to_vec(),
            new: b"new-tag".to_vec(),
        }];
        let mut data = vec![0u8; 0x30];
        data[8..8 + old.len()].copy_from_slice(old);
        data[0x20..0x28].copy_from_slice(&8u64.to_le_bytes());
        data[0x28..0x30].copy_from_slice(&(old.len() as u64).to_le_bytes());

        let bad_symbol_value = literal_object_layout(&data, &[0x20], 1, 1);
        assert!(patch_action_objects(&[bad_symbol_value], &patches).is_err());
        let bad_symbol_section = literal_object_layout(&data, &[0x20], 0, 2);
        assert!(patch_action_objects(&[bad_symbol_section], &patches).is_err());
        let zero_symbol_section = literal_object_layout(&data, &[0x20], 0, 0);
        assert!(patch_action_objects(&[zero_symbol_section], &patches).is_err());

        let mut wrong_addend = data.clone();
        wrong_addend[0x20..0x28].copy_from_slice(&9u64.to_le_bytes());
        let wrong_addend = literal_object_layout(&wrong_addend, &[0x20], 0, 1);
        assert!(patch_action_objects(&[wrong_addend], &patches).is_err());

        let mut wrong_length = data.clone();
        wrong_length[0x28..0x30].copy_from_slice(&6u64.to_le_bytes());
        let wrong_length = literal_object_layout(&wrong_length, &[0x20], 0, 1);
        assert!(patch_action_objects(&[wrong_length], &patches).is_err());

        let mut duplicate_descriptor = vec![0u8; 0x40];
        duplicate_descriptor[..data.len()].copy_from_slice(&data);
        duplicate_descriptor[0x30..0x38].copy_from_slice(&8u64.to_le_bytes());
        duplicate_descriptor[0x38..0x40].copy_from_slice(&(old.len() as u64).to_le_bytes());
        let duplicate_descriptor =
            literal_object_layout(&duplicate_descriptor, &[0x20, 0x30], 0, 1);
        assert!(patch_action_objects(&[duplicate_descriptor], &patches).is_err());

        let mut overlap = vec![0u8; 0x50];
        overlap[8..8 + old.len()].copy_from_slice(old);
        overlap[0x20..0x28].copy_from_slice(&8u64.to_le_bytes());
        overlap[0x28..0x30].copy_from_slice(&(old.len() as u64).to_le_bytes());
        overlap[0x38..0x40].copy_from_slice(&0x28u64.to_le_bytes());
        overlap[0x40..0x48].copy_from_slice(&8u64.to_le_bytes());
        let overlap_object = literal_object_layout(&overlap, &[0x20, 0x38], 0, 1);
        let overlap_patches = [
            patches[0].clone(),
            hot_slice::LiteralPatch {
                old: vec![7, 0, 0, 0, 0, 0, 0, 0],
                new: vec![8, 0, 0, 0, 0, 0, 0, 0],
            },
        ];
        let error = patch_action_objects(&[overlap_object], &overlap_patches)
            .expect_err("descriptor overlap should fail");
        assert!(error.contains("overlap") || error.contains("descriptor"));
    }

    #[test]
    fn pack_routes_payload_uses_the_ironrt01_layout() {
        let payload = pack_routes_payload(
            b"scaffold",
            1,
            &[b"action-one".to_vec()],
            &[b"route-one".to_vec(), b"route-two".to_vec()],
        );
        assert_eq!(&payload[..8], b"IRONRT01");
        let mut cursor = 8;
        let read_u32 = |cursor: &mut usize| {
            let value = u32::from_le_bytes(payload[*cursor..*cursor + 4].try_into().unwrap());
            *cursor += 4;
            value as usize
        };
        assert_eq!(read_u32(&mut cursor), 1);
        let scaffold_len = read_u32(&mut cursor);
        assert_eq!(&payload[cursor..cursor + scaffold_len], b"scaffold");
        cursor += scaffold_len;
        assert_eq!(read_u32(&mut cursor), 1);
        let len = read_u32(&mut cursor);
        assert_eq!(&payload[cursor..cursor + len], b"action-one");
        cursor += len;
        assert_eq!(read_u32(&mut cursor), 2);
        for expected in [&b"route-one"[..], &b"route-two"[..]] {
            let len = read_u32(&mut cursor);
            assert_eq!(&payload[cursor..cursor + len], expected);
            cursor += len;
        }
        assert_eq!(cursor, payload.len());

        let no_actions = pack_routes_payload(b"scaffold", 1, &[], &[b"route-one".to_vec()]);
        assert_eq!(&no_actions[..8], b"IRONRT01");
        assert_eq!(u32::from_le_bytes(no_actions[8..12].try_into().unwrap()), 1);
        let scaffold_len = u32::from_le_bytes(no_actions[12..16].try_into().unwrap()) as usize;
        let after_scaffold = 16 + scaffold_len;
        assert_eq!(
            u32::from_le_bytes(
                no_actions[after_scaffold..after_scaffold + 4]
                    .try_into()
                    .unwrap()
            ),
            0
        );
        assert_eq!(
            u32::from_le_bytes(
                no_actions[after_scaffold + 4..after_scaffold + 8]
                    .try_into()
                    .unwrap()
            ),
            1
        );
    }

    #[test]
    fn action_slots_flag_changes_only_after_confirmed_hot_activation() {
        assert!(action_slots_after_activation(false, true, true, true));
        assert!(action_slots_after_activation(true, true, false, true));
        assert!(!action_slots_after_activation(false, true, false, true));
        assert!(!action_slots_after_activation(true, true, false, false));
        assert!(!action_slots_after_activation(false, true, true, false));
        assert!(action_slots_after_activation(true, false, false, false));
    }
}
