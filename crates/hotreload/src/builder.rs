//! Building a worker `cdylib` with cargo.
//!
//! This is deliberately a development tool: it spawns cargo, asks for JSON
//! artifacts and returns the dynamic library cargo produced. It does not run
//! a watcher loop; [`Watcher`](crate::Watcher) supplies change detection and
//! the host decides when to call [`CargoBuilder::build`].

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

/// Whether cargo builds the development or release profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    /// `cargo build`'s `dev` profile.
    #[default]
    Dev,
    /// `cargo build --release`.
    Release,
}

/// A cargo build failed, or produced no loadable cdylib.
#[derive(Debug)]
pub struct BuildError {
    message: String,
}

impl BuildError {
    fn new(message: impl Into<String>) -> BuildError {
        BuildError {
            message: message.into(),
        }
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for BuildError {}

/// Pull the human-readable compiler diagnostics out of cargo's JSON stream.
///
/// `--message-format=json` puts diagnostics on stdout; stderr has only the
/// summary. The overlay needs the rendered error, not the summary.
fn render_diagnostics(stdout: &[u8]) -> Option<String> {
    let mut errors = String::new();
    let mut all = String::new();
    for line in stdout.split(|byte| *byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else {
            continue;
        };
        if value.get("reason").and_then(|reason| reason.as_str()) != Some("compiler-message") {
            continue;
        }
        let Some(message) = value.get("message") else {
            continue;
        };
        let Some(text) = message
            .get("rendered")
            .and_then(|rendered| rendered.as_str())
        else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        all.push_str(text);
        if message.get("level").and_then(|level| level.as_str()) == Some("error") {
            errors.push_str(text);
        }
    }
    let rendered = if errors.trim().is_empty() {
        all.trim()
    } else {
        errors.trim()
    };
    if rendered.is_empty() {
        None
    } else {
        Some(rendered.to_string())
    }
}

/// What the fast development profile changes for one build.
///
/// It is computed, not stored, so a test can exercise the policy without a
/// manifest or a linker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DevTuning {
    /// Pass `profile.dev.debug=1` for this invocation only.
    reduced_debug: bool,
    /// Pass `profile.dev.split-debuginfo="unpacked"` for this invocation only,
    /// unless the manifest already chooses a value or turns debug info off.
    split_debug: bool,
    /// A linker found on `PATH`, used as `-fuse-ld=<name>` (Unix) or as the
    /// linker driver (MSVC).
    linker: Option<&'static str>,
}

/// Build one workspace package as a `cdylib`.
#[derive(Clone, Debug)]
pub struct CargoBuilder {
    manifest_path: PathBuf,
    package: String,
    profile: Profile,
    features: Vec<String>,
    fast_dev: bool,
}

impl CargoBuilder {
    /// Build `package` from `manifest_path`.
    ///
    /// `manifest_path` should point at the worker's `Cargo.toml`. The package
    /// must declare `[lib] crate-type = ["cdylib"]`; the error message says so
    /// when cargo produces no dynamic library.
    pub fn new(manifest_path: impl Into<PathBuf>, package: impl Into<String>) -> CargoBuilder {
        CargoBuilder {
            manifest_path: manifest_path.into(),
            package: package.into(),
            profile: Profile::Dev,
            features: Vec::new(),
            fast_dev: true,
        }
    }

    /// Turn the fast development profile on or off for this builder.
    ///
    /// It is on by default for the dev profile and never applies to a release
    /// build. The only effects are per-invocation cargo flags: the worker
    /// manifest is never edited.
    pub fn fast_dev(mut self, enabled: bool) -> Self {
        self.fast_dev = enabled;
        self
    }

    /// Select the release profile.
    pub fn profile(mut self, profile: Profile) -> Self {
        self.profile = profile;
        self
    }

    /// Enable Cargo features on the worker build.
    pub fn features(mut self, features: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.features = features.into_iter().map(Into::into).collect();
        self
    }

    /// The manifest this builder uses.
    pub fn manifest_path(&self) -> &Path {
        &self.manifest_path
    }

    /// The package this builder uses.
    pub fn package(&self) -> &str {
        &self.package
    }

    /// Run cargo and return the built dynamic library.
    ///
    /// The library path is the one cargo reported, not a guessed
    /// `target/debug/lib…` path. That keeps custom target directories and
    /// platform naming working without duplicating cargo's rules.
    pub fn build(&self) -> Result<PathBuf, BuildError> {
        if !self.manifest_path.is_file() {
            return Err(BuildError::new(format!(
                "worker manifest {} does not exist",
                self.manifest_path.display()
            )));
        }
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut command = Command::new(cargo);
        command
            .arg("build")
            .arg("--manifest-path")
            .arg(&self.manifest_path)
            .arg("--package")
            .arg(&self.package)
            .arg("--lib")
            .arg("--message-format=json")
            .arg("--color=never");
        if self.profile == Profile::Release {
            command.arg("--release");
        }
        if !self.features.is_empty() {
            command.arg("--features").arg(self.features.join(","));
        }
        if self.profile == Profile::Dev && self.fast_dev {
            let manifest = std::fs::read_to_string(&self.manifest_path).unwrap_or_default();
            let mut tuning = dev_tuning(&manifest, probe_linker);
            // An explicit target linker from the environment already names the
            // linker. Do not replace it with a `target.<triple>.linker` config.
            let user_linker =
                target_linker_env().is_some_and(|key| std::env::var_os(key).is_some());
            let sets_linker_config = tuning.linker.is_some_and(|linker| {
                crate::platform::target_uses_msvc_linker()
                    || linker.contains('/')
                    || linker.contains('\\')
            });
            if user_linker && sets_linker_config {
                tuning.linker = None;
            }
            let user_flags = std::env::var_os("RUSTFLAGS").is_some()
                || std::env::var_os("CARGO_ENCODED_RUSTFLAGS").is_some();
            for argument in dev_arguments(tuning, host_triple().as_deref(), user_flags) {
                command.arg(argument);
            }
            // A fixed timestamp makes repeated fast-dev builds of the same
            // source byte-identical (comments and formatting do not change
            // the artifact), so the loader can skip an unchanged artifact.
            // Respect a SOURCE_DATE_EPOCH the caller already set.
            if std::env::var_os("SOURCE_DATE_EPOCH").is_none() {
                command.env("SOURCE_DATE_EPOCH", "0");
            }
            println!(
                "fast dev: debuginfo {}, split debuginfo {}, linker {}",
                if tuning.reduced_debug {
                    "1 (faster link)"
                } else {
                    "kept (the manifest sets [profile.dev])"
                },
                if tuning.split_debug {
                    crate::platform::split_debuginfo_mode()
                } else {
                    "kept (the manifest or debug level decides)"
                },
                if user_linker && sets_linker_config {
                    "kept (CARGO_TARGET_<triple>_LINKER is set)"
                } else {
                    tuning
                        .linker
                        .unwrap_or("system default (no fast linker found on PATH)")
                }
            );
        }

        let output = command.output().map_err(|error| {
            BuildError::new(format!("could not run cargo for {}: {error}", self.package))
        })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let diagnostics = render_diagnostics(&output.stdout);
            let detail = diagnostics.as_deref().unwrap_or_else(|| stderr.trim());
            return Err(BuildError::new(if detail.is_empty() {
                format!("cargo build failed ({})", output.status)
            } else {
                format!("cargo build failed ({}):\n{detail}", output.status)
            }));
        }

        let artifact = find_artifact(&output.stdout, &self.package).ok_or_else(|| {
            // A build that succeeds but reports no cdylib is a manifest problem.
            BuildError::new(format!(
                "cargo built {}, but reported no cdylib; add \
                 [lib] crate-type = [\"cdylib\"] to {}",
                self.package,
                self.manifest_path.display()
            ))
        })?;
        if !artifact.is_file() {
            return Err(BuildError::new(format!(
                "cargo reported {} but it is not a file",
                artifact.display()
            )));
        }
        Ok(artifact)
    }
}

/// The development-profile keys this builder reads from a manifest.
///
/// The manifest is only scanned. A key outside `[profile.dev]`, a subsection
/// such as `[profile.dev.package]`, and an inline table are ignored.
#[derive(Clone, Copy, Debug, Default)]
struct DevProfile<'a> {
    /// A `[profile.dev]` section or a dotted `[profile] dev.*` key exists.
    present: bool,
    debug: Option<&'a str>,
    split_debuginfo: Option<&'a str>,
}

fn dev_profile(manifest: &str) -> DevProfile<'_> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Other,
        Dev,
        Profile,
    }

    let mut profile = DevProfile::default();
    let mut section = Section::Other;
    for line in manifest.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            section = match line {
                "[profile.dev]" => {
                    profile.present = true;
                    Section::Dev
                }
                "[profile]" => Section::Profile,
                _ => Section::Other,
            };
            continue;
        }
        if line.is_empty() || section == Section::Other {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let key = if section == Section::Profile {
            let Some(key) = key.strip_prefix("dev.") else {
                continue;
            };
            profile.present = true;
            key
        } else {
            key
        };
        match key {
            "debug" if profile.debug.is_none() => profile.debug = Some(value.trim()),
            "split-debuginfo" if profile.split_debuginfo.is_none() => {
                profile.split_debuginfo = Some(value.trim());
            }
            _ => {}
        }
    }
    profile
}

/// Whether a manifest value explicitly turns debug information off.
fn debug_off(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        let value = value.trim_matches('"');
        value == "0" || value.eq_ignore_ascii_case("false") || value == "none"
    })
}

/// Decide the per-invocation tuning for a development build.
///
/// The caller has already checked that the build is a dev build with fast
/// development enabled. This function only decides what to add.
fn dev_tuning(manifest: &str, probe: impl FnOnce() -> Option<&'static str>) -> DevTuning {
    let profile = dev_profile(manifest);
    DevTuning {
        reduced_debug: !profile.present,
        // Set split DWARF when the developer did not choose a value and debug
        // info is on. Cargo rejects split debug info when debug is off, so an
        // explicit `debug = 0` also leaves this alone.
        split_debug: profile.split_debuginfo.is_none() && !debug_off(profile.debug),
        linker: probe(),
    }
}

/// The cargo arguments for one tuning choice. Nothing is written to a manifest.
///
/// `user_flags` says whether the developer already set `RUSTFLAGS` or
/// `CARGO_ENCODED_RUSTFLAGS`. In that case a Unix linker change is skipped,
/// because cargo has no additive way to add one flag to those variables.
fn dev_arguments(tuning: DevTuning, host_triple: Option<&str>, user_flags: bool) -> Vec<String> {
    let mut arguments = Vec::new();
    if tuning.reduced_debug {
        arguments.push("--config".to_string());
        arguments.push("profile.dev.debug=1".to_string());
    }
    if tuning.split_debug {
        arguments.push("--config".to_string());
        arguments.push(format!(
            "profile.dev.split-debuginfo=\"{}\"",
            crate::platform::split_debuginfo_mode()
        ));
    }
    if let Some(linker) = tuning.linker {
        // A full path (the toolchain's rust-lld on Windows GNU) and the MSVC
        // linker name both go through `target.<triple>.linker`; Unix compiler
        // drivers take `-fuse-ld=<name>` instead.
        let is_path = linker.contains('/') || linker.contains('\\');
        if crate::platform::target_uses_msvc_linker() || is_path {
            if let Some(triple) = host_triple {
                arguments.push("--config".to_string());
                arguments.push(format!("target.{triple}.linker=\"{linker}\""));
            }
        } else if !user_flags {
            arguments.push("--config".to_string());
            arguments.push(format!(
                "build.rustflags=[\"-C\",\"link-arg=-fuse-ld={linker}\"]"
            ));
        }
    }
    arguments
}

/// The fastest linker that is on `PATH`, if any.
///
/// The probe is one process per candidate, cached by the caller's build. A
/// missing candidate is not an error: the system default stays in use.
fn probe_linker() -> Option<&'static str> {
    static LINKER: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
    *LINKER.get_or_init(probe_linker_once)
}

/// Probe once per process: every rebuild would otherwise spawn one process
/// per candidate linker before cargo starts.
fn probe_linker_once() -> Option<&'static str> {
    if let Some(name) = crate::platform::linker_candidates()
        .iter()
        .copied()
        .find(|name| linker_present(name))
    {
        return Some(name);
    }
    // Windows GNU: the toolchain ships rust-lld beside the target std, so it
    // is present even when no lld or mold is on PATH. `iron dev` already
    // uses it the same way.
    if cfg!(all(windows, not(target_env = "msvc"))) {
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let sysroot = Command::new(rustc)
            .arg("--print")
            .arg("sysroot")
            .output()
            .ok()
            .filter(|output| output.status.success())?;
        let sysroot = String::from_utf8_lossy(&sysroot.stdout).trim().to_string();
        let host = host_triple()?;
        let candidate = Path::new(&sysroot)
            .join("lib")
            .join("rustlib")
            .join(&host)
            .join("bin")
            .join(format!("rust-lld{}", std::env::consts::EXE_SUFFIX));
        if candidate.is_file() {
            let path = candidate.to_string_lossy().replace('\\', "/");
            return Some(Box::leak(path.into_boxed_str()));
        }
    }
    None
}

fn linker_present(name: &str) -> bool {
    Command::new(name)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

/// Cargo's environment key for the host target linker, if the triple is known.
fn target_linker_env() -> Option<String> {
    let triple = host_triple()?;
    Some(format!(
        "CARGO_TARGET_{}_LINKER",
        triple.to_uppercase().replace(['-', '.'], "_")
    ))
}

/// The host triple, for a cargo `--config target.<triple>.…` key.
fn host_triple() -> Option<String> {
    static HOST: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    HOST.get_or_init(|| {
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let output = Command::new(rustc).arg("-vV").output().ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines()
            .find_map(|line| line.strip_prefix("host: ").map(str::to_string))
    })
    .clone()
}

#[derive(Debug, Deserialize)]
struct ArtifactMessage {
    reason: String,
    #[serde(default)]
    package_id: String,
    #[serde(default)]
    target: Option<ArtifactTarget>,
    #[serde(default)]
    filenames: Vec<PathBuf>,
}

#[derive(Debug, Deserialize)]
struct ArtifactTarget {
    #[serde(default)]
    kind: Vec<String>,
    #[serde(default)]
    name: String,
}

fn find_artifact(stdout: &[u8], package: &str) -> Option<PathBuf> {
    for line in stdout.split(|byte| *byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_slice::<ArtifactMessage>(line) else {
            continue;
        };
        if message.reason != "compiler-artifact" {
            continue;
        }
        let Some(target) = &message.target else {
            continue;
        };
        if !target.kind.iter().any(|kind| kind == "cdylib") {
            continue;
        }
        // Cargo's package id has two path forms: `...#name@version` and
        // `...#version`. In the second form the target name is the only
        // package identity in the message; normalize Cargo's hyphen/underscore
        // convention so a `my-worker` package's `my_worker` lib matches.
        let target_matches = target.name.replace('-', "_") == package.replace('-', "_");
        if !package_matches(&message.package_id, package) && !target_matches {
            continue;
        }
        if let Some(path) = message.filenames.into_iter().find(|path| {
            path.extension()
                .is_some_and(|extension| extension == std::env::consts::DLL_EXTENSION)
        }) {
            return Some(path);
        }
    }
    None
}

/// Cargo's package id is either `source#name@version`, `source#version`, or
/// `name version (source)` (older). This helper extracts the name when it is
/// present; `find_artifact` also compares the normalized target name for the
/// version-only form. A dependency can produce a cdylib too, so neither check
/// may be omitted.
fn package_matches(package_id: &str, package: &str) -> bool {
    let name = package_id
        .rsplit_once('#')
        .map(|(_, fragment)| fragment.split('@').next().unwrap_or(fragment))
        .or_else(|| package_id.split_whitespace().next())
        .unwrap_or_default();
    name == package
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_are_rendered_from_cargo_json() {
        let message = serde_json::json!({
            "reason": "compiler-message",
            "message": {"level": "error", "rendered": "error[E0425]: cannot find value `x`\n"}
        });
        let warning = serde_json::json!({
            "reason": "compiler-message",
            "message": {"level": "warning", "rendered": "warning: unused variable `y`\n"}
        });
        let other = serde_json::json!({"reason": "build-finished", "success": false});
        let stdout = format!("{warning}\n{message}\n{other}\n");
        assert_eq!(
            render_diagnostics(stdout.as_bytes()).as_deref(),
            Some("error[E0425]: cannot find value `x`")
        );
        assert_eq!(render_diagnostics(b"not json\n"), None);
    }

    #[test]
    fn a_cdylib_artifact_is_found_among_diagnostics() {
        let extension = std::env::consts::DLL_EXTENSION;
        let artifact = format!("/tmp/libguest.{extension}");
        let stdout = format!(
            "\n{{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///tmp/guest#guest@0.1.0\",\"target\":{{\"kind\":[\"cdylib\"],\"name\":\"guest\"}},\"filenames\":[\"{artifact}\"]}}\n{{\"reason\":\"build-finished\",\"success\":true}}\n"
        );
        assert_eq!(
            find_artifact(stdout.as_bytes(), "guest"),
            Some(PathBuf::from(artifact))
        );
    }

    #[test]
    fn a_dependency_cdylib_is_not_selected() {
        let extension = std::env::consts::DLL_EXTENSION;
        let wrong = format!("/tmp/libdependency.{extension}");
        let right = format!("/tmp/libguest.{extension}");
        let stdout = format!(
            "{{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///tmp/dependency#dependency@1.0.0\",\"target\":{{\"kind\":[\"cdylib\"],\"name\":\"dependency\"}},\"filenames\":[\"{wrong}\"]}}\n\
             {{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///tmp/guest#guest@0.1.0\",\"target\":{{\"kind\":[\"cdylib\"],\"name\":\"guest\"}},\"filenames\":[\"{right}\"]}}"
        );
        assert_eq!(
            find_artifact(stdout.as_bytes(), "guest"),
            Some(PathBuf::from(right))
        );
    }

    #[test]
    fn a_version_only_package_id_uses_the_target_name() {
        let extension = std::env::consts::DLL_EXTENSION;
        let artifact = format!("/tmp/libguest.{extension}");
        let stdout = format!(
            "{{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///tmp/guest#0.1.0\",\"target\":{{\"kind\":[\"cdylib\"],\"name\":\"guest\"}},\"filenames\":[\"{artifact}\"]}}"
        );
        assert_eq!(
            find_artifact(stdout.as_bytes(), "guest"),
            Some(PathBuf::from(artifact))
        );
    }

    #[test]
    fn a_binary_artifact_is_not_mistaken_for_a_cdylib() {
        let stdout = br#"{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"guest"},"filenames":["/tmp/guest"]}"#;
        assert_eq!(find_artifact(stdout, "guest"), None);
    }

    #[test]
    fn malformed_cargo_lines_are_ignored() {
        assert_eq!(find_artifact(b"not json\n\n", "guest"), None);
    }

    #[test]
    fn a_manifest_with_a_dev_profile_is_not_overridden() {
        let manifest = "[package]\nname = \"guest\"\n\n[profile.dev]\ndebug = true\n";
        let tuning = dev_tuning(manifest, || Some("lld"));
        assert!(!tuning.reduced_debug, "the developer's debug choice wins");
        assert!(tuning.split_debug, "split debug info is still set");
        assert_eq!(tuning.linker, Some("lld"));
        let arguments = dev_arguments(tuning, Some("x86_64-unknown-linux-gnu"), false);
        assert!(
            !arguments
                .iter()
                .any(|argument| argument.contains("profile.dev.debug")),
            "no debug-level override: {arguments:?}"
        );
        assert!(
            arguments
                .iter()
                .any(|argument| argument.contains("profile.dev.split-debuginfo")),
            "split debug info is set: {arguments:?}"
        );
        if !crate::platform::target_uses_msvc_linker() {
            assert!(
                arguments
                    .iter()
                    .any(|argument| argument.contains("fuse-ld=lld")),
                "the fast linker is kept: {arguments:?}"
            );
        }
    }

    #[test]
    fn a_manifest_without_a_dev_profile_gets_reduced_debug_info() {
        let tuning = dev_tuning("[package]\nname = \"guest\"\n", || None);
        assert!(tuning.reduced_debug);
        assert!(tuning.split_debug);
        let arguments = dev_arguments(tuning, None, false);
        let split = format!(
            "profile.dev.split-debuginfo=\"{}\"",
            crate::platform::split_debuginfo_mode()
        );
        assert_eq!(
            arguments,
            [
                "--config",
                "profile.dev.debug=1",
                "--config",
                split.as_str()
            ]
        );
    }

    #[test]
    fn an_explicit_split_debuginfo_choice_is_kept() {
        let manifest =
            "[package]\nname = \"guest\"\n\n[profile.dev]\nsplit-debuginfo = \"packed\"\n";
        let tuning = dev_tuning(manifest, || None);
        assert!(!tuning.split_debug, "the manifest's choice wins");
        let arguments = dev_arguments(tuning, None, false);
        assert!(
            !arguments
                .iter()
                .any(|argument| argument.contains("split-debuginfo")),
            "{arguments:?}"
        );
    }

    #[test]
    fn split_debuginfo_is_not_added_when_debug_info_is_off() {
        for value in ["0", "false", "\"none\""] {
            let manifest =
                format!("[package]\nname = \"guest\"\n\n[profile.dev]\ndebug = {value}\n");
            let tuning = dev_tuning(&manifest, || None);
            assert!(
                !tuning.split_debug,
                "Cargo rejects split info with debug = {value}"
            );
        }
    }

    #[test]
    fn a_dotted_profile_dev_debug_is_kept() {
        let manifest = "[profile]\ndev.debug = 0\n";
        let tuning = dev_tuning(manifest, || None);
        assert!(!tuning.reduced_debug, "the dotted profile is present");
        assert!(!tuning.split_debug, "debug is off in the dotted key");
    }

    #[test]
    fn default_tuning_adds_no_argument() {
        let tuning = DevTuning::default();
        assert_eq!(tuning, DevTuning::default());
        assert!(dev_arguments(tuning, Some("x86_64-unknown-linux-gnu"), false).is_empty());
    }

    #[test]
    fn a_found_linker_becomes_a_per_invocation_flag() {
        let tuning = DevTuning {
            reduced_debug: false,
            split_debug: false,
            linker: Some("lld"),
        };
        let arguments = dev_arguments(tuning, Some("x86_64-unknown-linux-gnu"), false);
        if crate::platform::target_uses_msvc_linker() {
            assert!(
                arguments
                    .iter()
                    .any(|argument| argument.contains("linker=\"lld\"")),
                "{arguments:?}"
            );
        } else {
            assert!(
                arguments
                    .iter()
                    .any(|argument| argument.contains("fuse-ld=lld")),
                "{arguments:?}"
            );
        }
        // The developer's own flags are never replaced.
        let kept = dev_arguments(tuning, Some("x86_64-unknown-linux-gnu"), true);
        if !crate::platform::target_uses_msvc_linker() {
            assert!(kept.is_empty(), "{kept:?}");
        }
    }

    #[test]
    fn a_linker_path_becomes_a_target_linker_config() {
        let tuning = DevTuning {
            reduced_debug: false,
            split_debug: false,
            linker: Some("C:/toolchain/rust-lld.exe"),
        };
        let arguments = dev_arguments(tuning, Some("x86_64-pc-windows-gnu"), false);
        assert!(
            arguments.iter().any(|argument| argument
                == "target.x86_64-pc-windows-gnu.linker=\"C:/toolchain/rust-lld.exe\""),
            "{arguments:?}"
        );
        assert!(
            !arguments
                .iter()
                .any(|argument| argument.contains("fuse-ld")),
            "{arguments:?}"
        );
    }

    #[test]
    fn the_target_linker_env_key_uses_cargo_spelling() {
        let Some(key) = target_linker_env() else {
            return;
        };
        let triple = host_triple().expect("triple when the key exists");
        assert_eq!(
            key,
            format!(
                "CARGO_TARGET_{}_LINKER",
                triple.replace(['-', '.'], "_").to_uppercase()
            )
        );
        assert!(!key.contains('-'));
        assert!(!key.contains('.'));
    }

    #[test]
    fn a_missing_manifest_fails_before_spawning_cargo() {
        let builder = CargoBuilder::new("/definitely/missing/Cargo.toml", "guest");
        let error = builder.build().unwrap_err().to_string();
        assert!(error.contains("does not exist"));
    }
}
