//! Rustc argument rewriting and captured-invocation helpers for the thin
//! plugin build.

#[cfg(windows)]
use std::ffi::{OsStr, OsString};
#[cfg(windows)]
use std::path::{Path, PathBuf};

#[cfg(windows)]
use super::super::replay;

pub(super) struct HotArgs<'a> {
    pub(super) app_crate: &'a str,
    pub(super) app_rmeta: &'a Path,
    pub(super) source: &'a Path,
    pub(super) out_dir: &'a Path,
    pub(super) incremental: &'a Path,
    pub(super) search_dirs: Option<&'a [OsString]>,
    pub(super) role: &'a str,
}

#[cfg(windows)]
pub(super) fn find_source_arg(args: &[OsString]) -> Option<usize> {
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
pub(super) fn replace_flag_value(args: &mut [OsString], flag: &str, value: &OsStr) {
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
pub(super) fn set_incremental(args: &mut Vec<OsString>, dir: &Path) {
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
pub(super) fn remove_incremental(args: &mut Vec<OsString>) {
    let mut index = 0;
    while index < args.len() {
        let mut remove = false;
        if args[index] == "-C"
            && index + 1 < args.len()
            && args[index + 1]
                .to_string_lossy()
                .starts_with("incremental=")
        {
            remove = true;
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

/// Full plugin compile flags: cheap codegen with object files emitted
/// directly. The fallback link strips symbols, so debug info is skipped.
#[cfg(windows)]
pub(super) fn tune_plugin_args(args: &mut Vec<OsString>) {
    set_codegen_option(args, "opt-level", "0");
    set_codegen_option(args, "debuginfo", "0");
    set_codegen_option(args, "debug-assertions", "off");
    set_codegen_option(args, "codegen-units", "11");
    replace_emit(args, "obj");
    args.push(OsString::from("-C"));
    args.push(OsString::from("llvm-args=-fast-isel"));
}

#[cfg(windows)]
pub(super) fn copy_invocation(
    invocation: &replay::Invocation,
    args: Vec<OsString>,
) -> replay::Invocation {
    replay::Invocation {
        rustc: invocation.rustc.clone(),
        cwd: invocation.cwd.clone(),
        args,
        env: invocation.env.clone(),
    }
}

#[cfg(windows)]
pub(super) struct LibArgs {
    externs: Vec<(String, String)>,
    lib_dirs: Vec<OsString>,
    edition: String,
}

#[cfg(windows)]
impl LibArgs {
    pub(super) fn parse(args: &[OsString]) -> LibArgs {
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

    pub(super) fn scaffold_args(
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

    /// Build one flat directory with hard links to every dependency `.rmeta`
    /// and return a short `-L` list for hot compiles: the flat directory, the
    /// direct extern directories, the proc-macro directories that hold no
    /// `.rmeta`, and native library directories. With 100+ per-crate Cargo
    /// directories, rustc's crate lookup costs about 30 ms more than this
    /// list. Returns the original `-L` list when the flat directory cannot be
    /// created, a dependency directory cannot be read, or a metadata link
    /// cannot be created.
    pub(super) fn hot_search_dirs(&self, app_rmeta: &Path, flat_dir: &Path) -> Vec<OsString> {
        let original = || self.lib_dirs.clone();
        if std::fs::create_dir_all(flat_dir).is_err() {
            return original();
        }
        let mut kept: Vec<OsString> = Vec::new();
        for entry in &self.lib_dirs {
            let text = entry.to_string_lossy();
            let Some(dir) = text.strip_prefix("dependency=") else {
                kept.push(entry.clone());
                continue;
            };
            let Ok(items) = std::fs::read_dir(dir) else {
                return original();
            };
            let mut has_rmeta = false;
            for item in items.flatten() {
                let path = item.path();
                if path.extension().and_then(|value| value.to_str()) != Some("rmeta") {
                    continue;
                }
                has_rmeta = true;
                let Some(name) = path.file_name() else {
                    return original();
                };
                let dest = flat_dir.join(name);
                if dest.exists() {
                    continue;
                }
                if std::fs::hard_link(&path, &dest).is_err() && std::fs::copy(&path, &dest).is_err()
                {
                    return original();
                }
            }
            if !has_rmeta {
                kept.push(entry.clone());
            }
        }
        let mut dirs: Vec<OsString> = vec![OsString::from(format!(
            "dependency={}",
            flat_dir.to_string_lossy()
        ))];
        let mut direct: Vec<PathBuf> = Vec::new();
        for (_, path) in &self.externs {
            if let Some(parent) = Path::new(path).parent() {
                if !direct.iter().any(|existing| existing == parent) {
                    direct.push(parent.to_path_buf());
                }
            }
        }
        if let Some(parent) = app_rmeta.parent() {
            if !direct.iter().any(|existing| existing == parent) {
                direct.push(parent.to_path_buf());
            }
        }
        for dir in direct {
            let entry = OsString::from(format!("dependency={}", dir.to_string_lossy()));
            if !dirs.contains(&entry) {
                dirs.push(entry);
            }
        }
        for entry in kept {
            if !dirs.contains(&entry) {
                dirs.push(entry);
            }
        }
        dirs
    }

    pub(super) fn hot_args(&self, spec: HotArgs<'_>) -> Vec<OsString> {
        let HotArgs {
            app_crate,
            app_rmeta,
            source,
            out_dir,
            incremental,
            search_dirs,
            role,
        } = spec;
        let mut args: Vec<OsString> = Vec::new();
        for value in [
            "--crate-name".to_string(),
            format!("{app_crate}_hot_{role}"),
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
        for directory in search_dirs.unwrap_or(&self.lib_dirs) {
            args.push(OsString::from("-L"));
            args.push(directory.clone());
        }
        args
    }
}

#[cfg(windows)]
pub(super) fn find_app_rmeta(args: &[OsString], crate_name: &str) -> Result<PathBuf, String> {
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
    candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.0));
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn full_plugin_tuning_uses_cheap_codegen() {
        let mut args: Vec<OsString> = [
            "--emit=link",
            "-C",
            "opt-level=1",
            "-C",
            "debug-assertions=on",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        tune_plugin_args(&mut args);
        let values: Vec<String> = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        for expected in [
            "opt-level=0",
            "debuginfo=0",
            "debug-assertions=off",
            "codegen-units=11",
        ] {
            let position = values
                .iter()
                .position(|value| value == expected)
                .unwrap_or_else(|| panic!("missing {expected}"));
            assert_eq!(
                position.checked_sub(1).map(|index| values[index].as_str()),
                Some("-C")
            );
        }
        assert!(values.contains(&"--emit=obj".to_string()));
        assert!(values.contains(&"llvm-args=-fast-isel".to_string()));
    }

    #[test]
    fn source_and_flag_rewriting_keeps_one_value() {
        let args: Vec<OsString> = [
            "rustc",
            "--crate-name",
            "app",
            "src/main.rs",
            "src/lib.rs",
            "--out-dir=old",
            "-C",
            "incremental=old",
            "-Cdebug-assertions=on",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        assert_eq!(find_source_arg(&args), Some(4));

        let mut args = args;
        replace_flag_value(&mut args, "--crate-name", OsStr::new("plugin"));
        replace_flag_value(&mut args, "--out-dir", OsStr::new("new"));
        assert_eq!(args[2], "plugin");
        assert_eq!(args[5], "--out-dir=new");
        let incremental = Path::new("fresh-inc");
        set_incremental(&mut args, incremental);
        assert!(args.iter().any(|arg| arg == "incremental=fresh-inc"));
        assert!(!args.iter().any(|arg| arg == "incremental=old"));
        remove_incremental(&mut args);
        assert!(!args
            .iter()
            .any(|arg| arg.to_string_lossy().contains("incremental=")));
    }

    #[test]
    fn hot_and_scaffold_args_use_the_captured_externs_and_slice_flags() {
        let args: Vec<OsString> = [
            "--extern",
            "iron=/deps/iron.rlib",
            "--extern",
            "reference=/deps/reference.rmeta",
            "-L",
            "/deps",
            "--edition=2024",
            "-C",
            "debuginfo=0",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        let parsed = LibArgs::parse(&args);
        assert_eq!(parsed.edition, "--edition=2024");
        assert_eq!(parsed.lib_dirs.len(), 1);
        let scaffold = parsed.scaffold_args(
            "reference",
            Path::new("/deps/reference.rmeta"),
            Path::new("scaffold.rs"),
            Path::new("out"),
        );
        let hot = parsed.hot_args(HotArgs {
            app_crate: "reference",
            app_rmeta: Path::new("/deps/reference.rmeta"),
            source: Path::new("hot.rs"),
            out_dir: Path::new("hot-out"),
            incremental: Path::new("hot-inc"),
            search_dirs: None,
            role: "slice",
        });
        let routes = parsed.hot_args(HotArgs {
            app_crate: "reference",
            app_rmeta: Path::new("/deps/reference.rmeta"),
            source: Path::new("routes.rs"),
            out_dir: Path::new("routes-out"),
            incremental: Path::new("routes-inc"),
            search_dirs: None,
            role: "routes",
        });
        let routes_text: Vec<String> = routes
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(routes_text.contains(&"reference_hot_routes".to_string()));
        assert!(routes_text.contains(&"incremental=routes-inc".to_string()));
        let scaffold_text: Vec<String> = scaffold
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let hot_text: Vec<String> = hot
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        for values in [&scaffold_text, &hot_text] {
            assert!(values.contains(&"--crate-name".to_string()));
            assert!(values.contains(&"reference_hot_slice".to_string()));
            assert!(values.contains(&"--edition=2024".to_string()));
            assert!(values.contains(&"iron=/deps/iron.rlib".to_string()));
            assert!(values.contains(&"reference=/deps/reference.rmeta".to_string()));
            assert!(values.contains(&"-L".to_string()));
            assert!(values.contains(&"/deps".to_string()));
        }
        assert!(scaffold_text.contains(&"--emit=link".to_string()));
        assert!(scaffold_text.contains(&"opt-level=z".to_string()));
        assert!(hot_text.contains(&"--emit=obj".to_string()));
        assert!(hot_text.contains(&"opt-level=0".to_string()));
        assert!(hot_text.contains(&"incremental=hot-inc".to_string()));
    }

    #[test]
    fn hot_search_dirs_flattens_metadata_and_keeps_only_needed_dirs() {
        let unique = format!(
            "iron-hot-dirs-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        );
        let root = std::env::temp_dir().join(unique);
        let lib_a = root.join("dep_a");
        let proc_b = root.join("proc_b");
        let extern_dir = root.join("extern_dir");
        let app_dir = root.join("app_dir");
        let flat = root.join("flat");
        for dir in [&lib_a, &proc_b, &extern_dir, &app_dir] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(lib_a.join("liba-1.rmeta"), b"meta-a").unwrap();
        std::fs::write(lib_a.join("liba-1.rlib"), b"rlib-a").unwrap();
        std::fs::write(proc_b.join("proc_b-1.dll"), b"dll").unwrap();
        let iron = extern_dir.join("libiron-1.rmeta");
        std::fs::write(&iron, b"meta-iron").unwrap();
        let app_rmeta = app_dir.join("libreference-1.rmeta");
        std::fs::write(&app_rmeta, b"meta-app").unwrap();
        let mut args: Vec<OsString> = Vec::new();
        for value in [
            "--extern".to_string(),
            format!("iron={}", iron.to_string_lossy()),
            "-L".to_string(),
            format!("dependency={}", lib_a.to_string_lossy()),
            "-L".to_string(),
            format!("dependency={}", proc_b.to_string_lossy()),
            "-L".to_string(),
            format!("native={}", app_dir.to_string_lossy()),
        ] {
            args.push(OsString::from(value));
        }
        let parsed = LibArgs::parse(&args);
        let dirs = parsed.hot_search_dirs(&app_rmeta, &flat);
        let text: Vec<String> = dirs
            .iter()
            .map(|dir| dir.to_string_lossy().into_owned())
            .collect();
        assert_eq!(text[0], format!("dependency={}", flat.to_string_lossy()));
        assert!(text.contains(&format!("dependency={}", extern_dir.to_string_lossy())));
        assert!(text.contains(&format!("dependency={}", app_dir.to_string_lossy())));
        assert!(text.contains(&format!("dependency={}", proc_b.to_string_lossy())));
        assert!(text.contains(&format!("native={}", app_dir.to_string_lossy())));
        assert!(!text.contains(&format!("dependency={}", lib_a.to_string_lossy())));
        assert_eq!(std::fs::read(flat.join("liba-1.rmeta")).unwrap(), b"meta-a");
        assert!(!flat.join("liba-1.rlib").exists());
        let blocked = root.join("blocked");
        std::fs::write(&blocked, b"file").unwrap();
        let fallback = parsed.hot_search_dirs(&app_rmeta, &blocked);
        assert_eq!(fallback, parsed.lib_dirs);
        let missing = root.join("missing_dir");
        let mut missing_args = args.clone();
        missing_args.push(OsString::from("-L"));
        missing_args.push(OsString::from(format!(
            "dependency={}",
            missing.to_string_lossy()
        )));
        let parsed_missing = LibArgs::parse(&missing_args);
        let fallback = parsed_missing.hot_search_dirs(&app_rmeta, &root.join("flat2"));
        assert_eq!(fallback, parsed_missing.lib_dirs);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn app_rmeta_uses_the_exact_extra_filename_when_present() {
        let unique = format!(
            "iron-rmeta-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        let expected = dir.join("libreference-abc.rmeta");
        std::fs::write(&expected, b"rmeta").unwrap();
        let args: Vec<OsString> = [
            OsString::from("--out-dir"),
            dir.as_os_str().to_os_string(),
            OsString::from("-C"),
            OsString::from("extra-filename=-abc"),
        ]
        .to_vec();
        assert_eq!(find_app_rmeta(&args, "reference").unwrap(), expected);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
