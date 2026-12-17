//! Linker, import-library and host-export helpers for the thin plugin.

#[cfg(windows)]
use std::collections::BTreeSet;
#[cfg(windows)]
use std::ffi::{OsStr, OsString};
#[cfg(windows)]
use std::path::Path;
use std::path::PathBuf;
#[cfg(windows)]
use std::process::{Command, Output, Stdio};
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use super::super::replay;
#[cfg(windows)]
use super::args;
#[cfg(windows)]
use super::Host;

/// System libraries the MinGW GNU runtime needs for a plugin DLL. The list
/// matches a gcc `-v` link of a Rust cdylib on x86_64-pc-windows-gnu.
#[cfg(windows)]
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

/// Paths for one import library and its module-definition file.
#[derive(Clone)]
pub(super) struct ImportLibrary {
    pub(super) def: PathBuf,
    pub(super) lib: PathBuf,
}

impl ImportLibrary {
    pub(super) fn new(def: PathBuf, lib: PathBuf) -> Self {
        Self { def, lib }
    }
}

#[cfg(windows)]
fn host_import_names(
    unresolved: &BTreeSet<String>,
    exports: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for symbol in unresolved {
        let base = symbol.strip_prefix("__imp_").unwrap_or(symbol);
        if exports.contains(base) {
            names.insert(base.to_string());
        }
    }
    names
}

#[cfg(windows)]
fn host_import_definition(names: &BTreeSet<String>) -> String {
    let mut text = String::from("LIBRARY iron_dev_host.exe\nEXPORTS\n");
    for name in names {
        text.push_str("    ");
        text.push_str(name);
        text.push('\n');
    }
    text
}

#[cfg(windows)]
fn extra_export_definition(names: &BTreeSet<String>) -> String {
    let mut text = String::from("EXPORTS\n");
    for name in names {
        text.push_str("    ");
        text.push_str(name);
        text.push('\n');
    }
    text
}

#[cfg(windows)]
impl ImportLibrary {
    /// Write the import archive with bundled `rust-lld`: its COFF driver turns
    /// a `.def` file into a GNU archive far faster than `dlltool` (tens of ms
    /// instead of roughly 6 ms per exported symbol on Windows).
    pub(super) fn write(
        &self,
        lld: &Path,
        unresolved: &BTreeSet<String>,
        exports: &BTreeSet<String>,
        env: &[(OsString, OsString)],
        cwd: &Path,
    ) -> Result<(), String> {
        let names = host_import_names(unresolved, exports);
        if names.is_empty() {
            return Err("no host symbols match the plugin imports".to_string());
        }
        let text = host_import_definition(&names);
        std::fs::write(&self.def, text).map_err(|error| error.to_string())?;
        let _ = std::fs::remove_file(&self.lib);
        let stub_dll = self.def.with_extension("stub.dll");
        let _ = std::fs::remove_file(&stub_dll);
        let path_arg = |prefix: &str, path: &Path| {
            let mut argument = OsString::from(prefix);
            argument.push(path.as_os_str());
            argument
        };
        let args = vec![
            OsString::from("-flavor"),
            OsString::from("link"),
            OsString::from("/dll"),
            OsString::from("/noentry"),
            OsString::from("/machine:x64"),
            OsString::from("/nologo"),
            path_arg("/def:", &self.def),
            path_arg("/out:", &stub_dll),
            path_arg("/implib:", &self.lib),
        ];
        let result = run_tool(lld, &args, env, cwd);
        let _ = std::fs::remove_file(&stub_dll);
        result?;
        if self.lib.is_file() {
            Ok(())
        } else {
            Err("rust-lld produced no import library".to_string())
        }
    }
}

#[cfg(windows)]
pub(super) fn build_host(
    bin: &replay::Invocation,
    source: &Path,
    out_dir: &Path,
    extra_link: Option<&Path>,
    _env: &[(OsString, OsString)],
    _cwd: &Path,
) -> Result<(), String> {
    let mut args = bin.args.clone();
    let source_index =
        args::find_source_arg(&args).ok_or_else(|| "no binary source argument".to_string())?;
    args[source_index] = source.as_os_str().to_os_string();
    args::replace_flag_value(&mut args, "--crate-name", OsStr::new("iron_dev_host"));
    args::replace_flag_value(&mut args, "--out-dir", out_dir.as_os_str());
    args::remove_incremental(&mut args);
    args.push(OsString::from("-C"));
    args.push(OsString::from("link-arg=--export-all-symbols"));
    if let Some(extra) = extra_link {
        args.push(OsString::from("-C"));
        args.push(OsString::from(format!(
            "link-arg={}",
            extra.to_string_lossy()
        )));
    }
    let invocation = args::copy_invocation(bin, args);
    match replay::run_invocation(&invocation)
        .map_err(|error| format!("could not run rustc for the host: {error}"))?
    {
        replay::InvocationResult::Success { .. } => Ok(()),
        replay::InvocationResult::Failed { message } => Err(message),
    }
}

#[cfg(windows)]
fn run_tool(
    program: impl AsRef<OsStr>,
    args: &[OsString],
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<Output, String> {
    let program = program.as_ref();
    let label = program.to_string_lossy();
    let output = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("could not run {label}: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(12).collect();
        let tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
        return Err(format!("{label} failed ({}): {tail}", output.status));
    }
    Ok(output)
}

#[cfg(windows)]
pub(super) fn read_host_exports(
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
    files: &[PathBuf],
    undefined: bool,
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<BTreeSet<String>, String> {
    let flag = if undefined { "-u" } else { "--defined-only" };
    let mut names = BTreeSet::new();
    for chunk in files.chunks(64) {
        let mut args = vec![OsString::from(flag)];
        args.extend(chunk.iter().map(|path| path.as_os_str().to_os_string()));
        let output = run_tool("nm", &args, env, cwd)?;
        let text = String::from_utf8_lossy(&output.stdout);
        names.extend(parse_nm_names(&text));
    }
    Ok(names)
}

#[cfg(windows)]
fn parse_nm_names(text: &str) -> BTreeSet<String> {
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
    names
}

#[cfg(windows)]
pub(super) fn unresolved_symbols(
    files: &[PathBuf],
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<BTreeSet<String>, String> {
    let undefined = nm_names(files, true, env, cwd)?;
    let defined = nm_names(files, false, env, cwd)?;
    Ok(undefined.difference(&defined).cloned().collect())
}

#[cfg(windows)]
pub(super) fn extra_exports(
    unresolved: &BTreeSet<String>,
    exports: &BTreeSet<String>,
) -> BTreeSet<String> {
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
pub(super) fn write_extra_def(path: &Path, names: &BTreeSet<String>) -> Result<(), String> {
    let text = extra_export_definition(names);
    std::fs::write(path, text).map_err(|error| error.to_string())
}

#[cfg(windows)]
pub(super) fn gcc_file(
    name: &str,
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<OsString, String> {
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
pub(super) fn gcc_crt_objects(
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<Vec<OsString>, String> {
    Ok(vec![
        gcc_file("dllcrt2.o", env, cwd)?,
        gcc_file("crtbegin.o", env, cwd)?,
    ])
}

#[cfg(windows)]
pub(super) fn gcc_lib_dirs(
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<Vec<OsString>, String> {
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
pub(super) fn find_lld(rustc: &Path) -> Option<PathBuf> {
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
pub(super) fn find_rlib(out_dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(out_dir).ok()?;
    entries
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().and_then(|value| value.to_str()) == Some("rlib"))
}

#[cfg(windows)]
pub(super) fn find_objects(out_dir: &Path) -> Vec<PathBuf> {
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
struct LldArgsInput<'a> {
    inputs: &'a [PathBuf],
    base_rlib: Option<&'a Path>,
    output: &'a OsStr,
    export_def: &'a Path,
    import_lib: &'a Path,
    crt_objects: &'a [OsString],
    lib_dirs: &'a [OsString],
    crtend: &'a OsStr,
}

#[cfg(windows)]
fn build_lld_args(input: &LldArgsInput<'_>) -> Vec<OsString> {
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
    args.push(input.output.to_os_string());
    args.extend(input.crt_objects.iter().cloned());
    args.extend(input.lib_dirs.iter().cloned());
    if input.base_rlib.is_some() {
        args.push(OsString::from("--allow-multiple-definition"));
    }
    for path in input.inputs {
        args.push(path.as_os_str().to_os_string());
    }
    if let Some(base) = input.base_rlib {
        args.push(OsString::from("--whole-archive"));
        args.push(base.as_os_str().to_os_string());
        args.push(OsString::from("--no-whole-archive"));
    }
    args.push(input.import_lib.as_os_str().to_os_string());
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
    args.push(input.export_def.as_os_str().to_os_string());
    args.extend(SYSTEM_LIBS.iter().map(OsString::from));
    args.push(input.crtend.to_os_string());
    args
}

#[cfg(windows)]
impl Host {
    pub(super) fn link_initial(
        &mut self,
        inputs: &[PathBuf],
        export_def: &Path,
        dll: &Path,
    ) -> Result<(), String> {
        let imports = self.imports.clone();
        let mut refreshed = false;
        loop {
            match self.run_lld_file(inputs, None, export_def, dll, &imports) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    let undefined = error.contains("undefined") || error.contains("unresolved");
                    if !refreshed && undefined {
                        refreshed = true;
                        if self.refresh_import_lib(inputs, None, &imports).is_ok() {
                            continue;
                        }
                    }
                    return Err(error);
                }
            }
        }
    }

    pub(super) fn link_with_retry(
        &mut self,
        inputs: &[PathBuf],
        base_rlib: Option<&Path>,
        export_def: &Path,
        dll: &Path,
        imports: &ImportLibrary,
    ) -> Result<Option<Vec<u8>>, String> {
        if !imports.lib.is_file() {
            self.refresh_import_lib(inputs, base_rlib, imports)?;
        }
        let mut refreshed = false;
        let mut last_error = String::new();
        for pipe_mode in [true, false] {
            loop {
                let result = if pipe_mode {
                    self.run_lld_pipe(inputs, base_rlib, export_def, imports)
                } else {
                    let _ = std::fs::remove_file(dll);
                    self.run_lld_file(inputs, base_rlib, export_def, dll, imports)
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
                            if self.refresh_import_lib(inputs, base_rlib, imports).is_ok() {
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
        &self,
        inputs: &[PathBuf],
        base_rlib: Option<&Path>,
        imports: &ImportLibrary,
    ) -> Result<(), String> {
        let mut files = inputs.to_vec();
        if let Some(base) = base_rlib {
            files.push(base.to_path_buf());
        }
        let unresolved = unresolved_symbols(&files, &self.bin_env, &self.cwd)?;
        imports.write(
            &self.lld,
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
        imports: &ImportLibrary,
    ) -> Vec<OsString> {
        build_lld_args(&LldArgsInput {
            inputs,
            base_rlib,
            output,
            export_def,
            import_lib: &imports.lib,
            crt_objects: &self.crt_objects,
            lib_dirs: &self.lib_dirs,
            crtend: &self.crtend,
        })
    }

    fn run_lld_file(
        &self,
        inputs: &[PathBuf],
        base_rlib: Option<&Path>,
        export_def: &Path,
        dll: &Path,
        imports: &ImportLibrary,
    ) -> Result<(), String> {
        let args = self.lld_args(inputs, base_rlib, dll.as_os_str(), export_def, imports);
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
        imports: &ImportLibrary,
    ) -> Result<Vec<u8>, String> {
        let path = super::pipe::next_path();
        let mut server = super::pipe::PipeServer::create(&path)?;
        let raw = server.raw();
        let args = self.lld_args(inputs, base_rlib, OsStr::new(&path), export_def, imports);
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
            let _ = tid_tx.send(unsafe { super::pipe::current_thread_id() });
            let result = super::pipe::read_all(raw);
            let _ = result_tx.send(result);
        });
        let thread_id = tid_rx.recv_timeout(Duration::from_secs(2)).ok();
        let output = child
            .wait_with_output()
            .map_err(|error| format!("could not wait for rust-lld: {error}"))?;
        if !output.status.success() {
            if let Some(tid) = thread_id {
                super::pipe::cancel_thread(tid);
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
                    super::pipe::cancel_thread(tid);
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
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn nm_names_skip_file_and_archive_headings() {
        let output = "\r\nC:\\tmp\\plugin.o:\r\n                 U _alpha\r\n0000000000000000 T _beta\r\narchive.a(member.o):\r\n                 U __imp__gamma\r\n";
        assert_eq!(
            parse_nm_names(output).into_iter().collect::<Vec<_>>(),
            vec!["__imp__gamma", "_alpha", "_beta"]
        );
    }

    #[test]
    fn import_definitions_strip_the_import_prefix_and_keep_exported_names() {
        let unresolved: BTreeSet<String> = [
            "__imp_iron_build",
            "plain_symbol",
            "__imp_missing_export",
            "__imp_Rfoo",
        ]
        .iter()
        .map(|name| name.to_string())
        .collect();
        let exports: BTreeSet<String> = ["iron_build", "Rfoo"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        let names = host_import_names(&unresolved, &exports);
        assert_eq!(
            names.iter().map(String::as_str).collect::<Vec<_>>(),
            vec!["Rfoo", "iron_build"]
        );
        assert_eq!(
            host_import_definition(&names),
            "LIBRARY iron_dev_host.exe\nEXPORTS\n    Rfoo\n    iron_build\n"
        );
        assert!(host_import_names(&BTreeSet::new(), &exports).is_empty());
    }

    #[test]
    fn extra_exports_only_add_missing_rust_runtime_symbols() {
        let unresolved: BTreeSet<String> = [
            "__imp__Rfoo",
            "__imp___Rbar",
            "__imp__Ralready",
            "__imp_plain",
            "__imp_iron_symbol",
        ]
        .iter()
        .map(|name| name.to_string())
        .collect();
        let exports: BTreeSet<String> = ["_Ralready", "iron_symbol"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        assert_eq!(
            extra_exports(&unresolved, &exports)
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["_Rfoo", "__Rbar"]
        );
        assert_eq!(
            extra_export_definition(&BTreeSet::from(["_Rfoo".to_string()])),
            "EXPORTS\n    _Rfoo\n"
        );
    }

    #[test]
    fn lld_args_keep_the_plugin_link_order() {
        let inputs = vec![PathBuf::from("hot.o")];
        let base = Path::new("base.rlib");
        let output = OsStr::new("plugin.dll");
        let def = Path::new("plugin.def");
        let import = Path::new("host-import.dll.a");
        let crt = vec![OsString::from("dllcrt2.o"), OsString::from("crtbegin.o")];
        let dirs = vec![OsString::from("-L/gcc")];
        let crtend = OsStr::new("crtend.o");
        let args = build_lld_args(&LldArgsInput {
            inputs: &inputs,
            base_rlib: Some(base),
            output,
            export_def: def,
            import_lib: import,
            crt_objects: &crt,
            lib_dirs: &dirs,
            crtend,
        });
        let mut expected: Vec<OsString> = [
            "-m",
            "i386pep",
            "--shared",
            "-Bdynamic",
            "-e",
            "DllMainCRTStartup",
            "--enable-auto-image-base",
            "-o",
            "plugin.dll",
            "dllcrt2.o",
            "crtbegin.o",
            "-L/gcc",
            "--allow-multiple-definition",
            "hot.o",
            "--whole-archive",
            "base.rlib",
            "--no-whole-archive",
            "host-import.dll.a",
            "--enable-auto-import",
            "--gc-sections",
            "--strip-all",
            "--icf=all",
            "--file-alignment=512",
            "--section-alignment=4096",
            "--no-insert-timestamp",
            "plugin.def",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        expected.extend(SYSTEM_LIBS.iter().map(OsString::from));
        expected.push(OsString::from("crtend.o"));
        assert_eq!(args, expected);
        let full = build_lld_args(&LldArgsInput {
            inputs: &inputs,
            base_rlib: None,
            output,
            export_def: def,
            import_lib: import,
            crt_objects: &crt,
            lib_dirs: &dirs,
            crtend,
        });
        let full_text: Vec<String> = full
            .iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        assert!(!full_text.contains(&"--allow-multiple-definition".to_string()));
        assert!(!full_text.contains(&"--whole-archive".to_string()));
    }
}
