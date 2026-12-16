//! The cargo build step for `iron dev`.
//!
//! Cargo writes progress and errors to stderr. The lines are echoed as they
//! arrive, so the terminal still shows a live build, and the last
//! [`BUILD_TAIL_LINES`] are kept for the browser overlay. Without the captured
//! text the overlay could only say that the build failed, which is the part a
//! person already knows.
//!
//! The development build asks for a faster linker when one is available.
//! Nothing is written to the application's manifest or to a
//! `.cargo/config.toml` file. On Windows GNU and Unix the choice goes through
//! `cargo rustc --bin <package> -- …`: flags after `--` reach only the final
//! binary, so dependency artifacts are not re-fingerprinted and stay shared
//! with plain `cargo build` and `cargo test`. (A `target.<triple>.linker`
//! config key is fingerprinted for every crate, so switching between it and a
//! plain build would recompile the whole dependency graph.) The same final
//! unit is stripped of debug information: a fresh 136 MB debug binary costs
//! more to link and write than a 10 MB one, and the development loop only
//! needs the panic location, not DWARF. A `--config
//! profile.dev.package.<package>.debug=0` override also drops debug info for
//! the application's own library, without touching dependencies. The MSVC
//! toolchain keeps the per-invocation `--config target.<triple>.linker` key.
//!
//! On the Windows GNU and Unix fast path, `build_capturing` also sets this
//! executable as cargo's `RUSTC_WRAPPER` for the build. The wrapper forwards
//! every call and records the application's own `rustc` invocations; the dev
//! loop replays them for later source-only edits (see `dev::replay`).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::apply_environment;
use super::replay;

/// How many trailing compiler lines a failed build keeps for the overlay.
pub(super) const BUILD_TAIL_LINES: usize = 60;

/// Set this variable to any value other than `0` or `false` to keep the
/// system linker. It is an escape hatch for a toolchain that rejects the
/// selected linker.
const NO_FAST_LINKER_ENV: &str = "IRON_DEV_NO_FAST_LINKER";

/// Build the application, returning the compiler's failure as a message.
///
/// Cargo writes progress and errors to stderr. The lines are echoed as they
/// arrive, so the terminal still shows a live build, and the last
/// [`BUILD_TAIL_LINES`] are kept for the browser overlay. Without the captured
/// text the overlay could only say that the build failed, which is the part a
/// person already knows.
#[cfg(test)]
pub(super) fn build(root: &Path) -> Result<(), String> {
    run_build(root, None)
}

/// Build with cargo and, when the fast path applies, record the application's
/// `rustc` calls so later source-only edits can replay them without cargo.
///
/// An old snapshot is always cleared first, even when this build falls back
/// to plain cargo, so a stale invocation can never be replayed.
pub(super) fn build_capturing(root: &Path, package: &str) -> Result<(), String> {
    run_build(root, Some(package))
}

fn run_build(root: &Path, capture_package: Option<&str>) -> Result<(), String> {
    use std::io::{BufRead as _, BufReader};

    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    let arguments = build_arguments(&manifest);
    let mut command = Command::new("cargo");
    for argument in &arguments {
        command.arg(argument);
    }
    command.current_dir(root).stderr(Stdio::piped());
    // stdout stays inherited: a manifest warning still reaches the terminal.
    apply_environment(&mut command, root);
    if let Some(package) = capture_package {
        let state_dir = replay::state_path(root, package);
        let cleared = replay::reset_capture(&state_dir);
        let wrappers_free = !wrappers_configured(root);
        if cleared && wrappers_free && capture_enabled(&arguments, package) {
            if let Ok(executable) = std::env::current_exe() {
                // Set after apply_environment so `.env` cannot replace these.
                command
                    .env(replay::WRAPPER_ENV, "1")
                    .env(replay::STATE_ENV, &state_dir)
                    .env(replay::PACKAGE_ENV, package)
                    .env("RUSTC_WRAPPER", executable);
            }
        }
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not run cargo: {error}"))?;
    let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    if let Some(stderr) = child.stderr.take() {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            eprintln!("{line}");
            if tail.len() == BUILD_TAIL_LINES {
                tail.pop_front();
            }
            tail.push_back(line);
        }
    }
    let status = child
        .wait()
        .map_err(|error| format!("could not wait for cargo: {error}"))?;
    if status.success() {
        return Ok(());
    }
    let mut message = format!("cargo build failed ({status}); waiting for a change");
    if !tail.is_empty() {
        message.push('\n');
        message.push_str(&tail.into_iter().collect::<Vec<_>>().join("\n"));
    }
    Err(message)
}

/// Whether these cargo arguments compile the app's own binary unit through a
/// `cargo rustc --bin <package>` invocation that the wrapper can record.
fn capture_enabled(arguments: &[String], package: &str) -> bool {
    arguments.first().map(String::as_str) == Some("rustc")
        && arguments
            .windows(2)
            .any(|pair| pair[0] == "--bin" && pair[1] == package)
}

/// Environment variables through which cargo selects a compiler wrapper.
const WRAPPER_ENV_KEYS: [&str; 4] = [
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
];

/// Whether the developer or project configured a compiler wrapper.
///
/// `iron dev` replaces `RUSTC_WRAPPER` for capture, so a configured wrapper
/// (sccache and friends) disables capture instead of being silently
/// overridden. This covers environment variables, the app's `.env`, and
/// cargo config files in the app tree or `CARGO_HOME`.
fn wrappers_configured(root: &Path) -> bool {
    if WRAPPER_ENV_KEYS
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()))
    {
        return true;
    }
    if let Ok(contents) = std::fs::read_to_string(root.join(".env")) {
        if env_file_sets_wrapper(&contents) {
            return true;
        }
    }
    let search_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    for directory in search_root.ancestors() {
        for name in [".cargo/config.toml", ".cargo/config"] {
            if config_declares_wrapper(&directory.join(name)) {
                return true;
            }
        }
    }
    if let Some(home) = cargo_home() {
        for name in ["config.toml", "config"] {
            if config_declares_wrapper(&home.join(name)) {
                return true;
            }
        }
    }
    false
}

fn env_file_sets_wrapper(contents: &str) -> bool {
    contents.lines().any(|line| {
        let line = line.trim().trim_start_matches("export ").trim_start();
        if line.starts_with('#') {
            return false;
        }
        let Some((key, _)) = line.split_once('=') else {
            return false;
        };
        WRAPPER_ENV_KEYS.contains(&key.trim())
    })
}

fn config_declares_wrapper(path: &Path) -> bool {
    let Ok(contents) = std::fs::read_to_string(path) else {
        return false;
    };
    config_text_declares_wrapper(&contents)
}

fn config_text_declares_wrapper(contents: &str) -> bool {
    contents.lines().any(|line| {
        let line = line.split('#').next().unwrap_or("").trim();
        line.split_once('=').is_some_and(|(key, _)| {
            let key = key.trim().trim_matches('"');
            key.ends_with("rustc-wrapper") || key.ends_with("rustc-workspace-wrapper")
        })
    })
}

fn cargo_home() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("CARGO_HOME").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(home));
    }
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE");
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME");
    home.filter(|value| !value.is_empty())
        .map(|home| PathBuf::from(home).join(".cargo"))
}

/// Which linker configuration shape the host toolchain uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TargetFlavor {
    /// Windows with the MSVC toolchain: `target.<triple>.linker` names the
    /// linker executable.
    WindowsMsvc,
    /// Windows with the GNU toolchain: rustc starts `gcc` by default, and
    /// `cargo rustc --bin … -- -C linker=<rust-lld>` replaces it for the
    /// final binary only.
    WindowsGnu,
    /// Unix: rustc reaches the system linker through the C compiler, so the
    /// final binary gets `-C link-arg=-fuse-ld=<name>`.
    Unix,
}

/// The per-build cargo arguments for the fast development linker.
///
/// The probe runs at most once per process: every rebuild would otherwise
/// spawn `rustc` and test candidate linkers before cargo starts.
fn build_arguments(manifest: &str) -> Vec<String> {
    let disabled = opt_out(
        std::env::var_os(NO_FAST_LINKER_ENV)
            .as_deref()
            .and_then(|value| value.to_str()),
    );
    if disabled {
        return plain_build();
    }
    let host = host_triple();
    let flavor = target_flavor(host.as_deref());
    let linker = probe_linker(flavor, host.as_deref());
    let user_flags = rustflags_set();
    cargo_arguments(
        manifest,
        flavor,
        host.as_deref(),
        linker.as_deref(),
        user_flags,
    )
}

/// The cargo arguments for a plain build with no linker choice.
fn plain_build() -> Vec<String> {
    vec!["build".to_string()]
}

/// Whether the environment turns off the fast linker.
///
/// A set value such as `1` or `yes` disables it; `0`, `false` and an empty
/// value leave it enabled.
fn opt_out(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        let value = value.trim();
        !value.is_empty()
            && !value.eq_ignore_ascii_case("0")
            && !value.eq_ignore_ascii_case("false")
    })
}

/// Pick the flavor from a `rustc -vV` host triple.
///
/// The host triple is preferred because it describes the toolchain that is
/// about to link the binary. Without one, the compiled-in target is the
/// best guess.
fn target_flavor(host: Option<&str>) -> TargetFlavor {
    match host {
        Some(host) if host.contains("msvc") => TargetFlavor::WindowsMsvc,
        Some(host) if host.contains("windows") => TargetFlavor::WindowsGnu,
        Some(_) => TargetFlavor::Unix,
        None if cfg!(target_env = "msvc") => TargetFlavor::WindowsMsvc,
        None if cfg!(windows) => TargetFlavor::WindowsGnu,
        None => TargetFlavor::Unix,
    }
}

/// The cargo arguments for one linker choice. Nothing is written to a file.
///
/// `manifest` is the application's `Cargo.toml`. On the fast path the config
/// override drops debug info for the application's own library as well as the
/// final binary; dependency profiles are unchanged. `cargo rustc --bin <name>`
/// needs a binary target with the package's own name; a missing package name
/// or a custom `[[bin]]` section falls back to a plain `cargo build` (the dev
/// loop's binary lookup already assumes the default target name).
///
/// `user_flags` says whether the developer already set `RUSTFLAGS` or
/// `CARGO_ENCODED_RUSTFLAGS`. A Unix linker change is skipped in that case,
/// because adding `-fuse-ld` next to an unknown choice of linker is not safe.
/// On Windows the extra argument is independent of those variables.
fn cargo_arguments(
    manifest: &str,
    flavor: TargetFlavor,
    host: Option<&str>,
    linker: Option<&str>,
    user_flags: bool,
) -> Vec<String> {
    let Some(linker) = linker else {
        return plain_build();
    };
    match flavor {
        TargetFlavor::WindowsGnu => {
            let Some(package) = final_binary_package(manifest) else {
                return plain_build();
            };
            let profile = format!("profile.dev.package.{package}.debug=0");
            vec![
                "rustc".to_string(),
                "--config".to_string(),
                profile,
                "--bin".to_string(),
                package,
                "--".to_string(),
                "-C".to_string(),
                format!("linker={}", toml_linker(linker)),
                "-C".to_string(),
                "strip=symbols".to_string(),
                "-C".to_string(),
                "debuginfo=0".to_string(),
            ]
        }
        TargetFlavor::WindowsMsvc => {
            // Without a triple there is no `target.<triple>.linker` key to set.
            let Some(triple) = host else {
                return plain_build();
            };
            vec![
                "build".to_string(),
                "--config".to_string(),
                format!("target.{triple}.linker=\"{}\"", toml_linker(linker)),
            ]
        }
        TargetFlavor::Unix => {
            if user_flags {
                return plain_build();
            }
            let Some(package) = final_binary_package(manifest) else {
                return plain_build();
            };
            let profile = format!("profile.dev.package.{package}.debug=0");
            vec![
                "rustc".to_string(),
                "--config".to_string(),
                profile,
                "--bin".to_string(),
                package,
                "--".to_string(),
                "-C".to_string(),
                format!("link-arg=-fuse-ld={}", toml_linker(linker)),
                "-C".to_string(),
                "strip=symbols".to_string(),
                "-C".to_string(),
                "debuginfo=0".to_string(),
            ]
        }
    }
}

/// The package name when the default binary target can be built with
/// `cargo rustc --bin <name>`, or `None` for a plain `cargo build`.
///
/// A manifest with `[[bin]]` may rename or add binary targets, so the default
/// name is not guaranteed; those applications keep the system linker.
fn final_binary_package(manifest: &str) -> Option<String> {
    let custom_bin = manifest.lines().any(|line| {
        let line = line.split('#').next().unwrap_or("").trim();
        line == "[[bin]]"
    });
    if custom_bin {
        return None;
    }
    super::package_name(manifest)
}

/// Put a linker path or name inside a TOML basic string, or pass it as a
/// plain argv value.
///
/// Windows paths use backslashes, which are escapes in a TOML string and
/// break `--config` parsing. Forward slashes work for every Windows API and
/// keep the argument readable.
fn toml_linker(linker: &str) -> String {
    linker.replace('\\', "/").replace('"', "\\\"")
}

/// Whether the developer set rustc flags themselves.
fn rustflags_set() -> bool {
    ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"]
        .into_iter()
        .any(|name| std::env::var_os(name).is_some())
}

/// The fastest linker that can be found, cached for this process.
///
/// The probe is best effort: a missing linker is not an error, and cargo keeps
/// the system default.
fn probe_linker(flavor: TargetFlavor, host: Option<&str>) -> Option<String> {
    static LINKER: OnceLock<Option<String>> = OnceLock::new();
    LINKER
        .get_or_init(|| match flavor {
            TargetFlavor::Unix => ["mold", "lld"]
                .into_iter()
                .find(|name| linker_present(name))
                .map(str::to_string),
            TargetFlavor::WindowsMsvc | TargetFlavor::WindowsGnu => {
                // rustup ships `rust-lld` inside the toolchain, not on PATH.
                if let Some(path) = sysroot_rust_lld(host) {
                    return Some(path);
                }
                let candidates: &[&str] = if flavor == TargetFlavor::WindowsMsvc {
                    &["lld-link", "rust-lld"]
                } else {
                    &["rust-lld", "lld"]
                };
                candidates
                    .iter()
                    .copied()
                    .find(|name| linker_present(name))
                    .map(str::to_string)
            }
        })
        .clone()
}

/// The `rust-lld` executable inside the active toolchain, if it exists.
///
/// `rust-lld.exe` lives at
/// `<sysroot>/lib/rustlib/<host>/bin/rust-lld.exe` and is not added to
/// `PATH`, so the sysroot is the reliable place to look.
fn sysroot_rust_lld(host: Option<&str>) -> Option<String> {
    let host = host?;
    let output = Command::new(rustc_binary())
        .args(["--print", "sysroot"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let sysroot = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if sysroot.is_empty() {
        return None;
    }
    let candidate = Path::new(&sysroot)
        .join("lib")
        .join("rustlib")
        .join(host)
        .join("bin")
        .join(format!("rust-lld{}", std::env::consts::EXE_SUFFIX));
    if candidate.is_file() {
        Some(toml_linker(&candidate.to_string_lossy()))
    } else {
        None
    }
}

fn linker_present(name: &str) -> bool {
    Command::new(name)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn rustc_binary() -> std::ffi::OsString {
    std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into())
}

/// The host triple, for a cargo `--config target.<triple>.…` key.
fn host_triple() -> Option<String> {
    static HOST: OnceLock<Option<String>> = OnceLock::new();
    HOST.get_or_init(|| {
        let output = Command::new(rustc_binary()).arg("-vV").output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines().find_map(|line| {
            line.strip_prefix("host: ")
                .map(|host| host.trim().to_string())
        })
    })
    .clone()
}

#[cfg(test)]
mod build_tests {
    use super::*;

    const BLOG: &str = "[package]\nname = \"blog\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

    #[test]
    fn the_host_triple_picks_the_linker_flavor() {
        assert_eq!(
            target_flavor(Some("x86_64-pc-windows-gnu")),
            TargetFlavor::WindowsGnu
        );
        assert_eq!(
            target_flavor(Some("x86_64-pc-windows-msvc")),
            TargetFlavor::WindowsMsvc
        );
        assert_eq!(
            target_flavor(Some("x86_64-unknown-linux-gnu")),
            TargetFlavor::Unix
        );
        assert_eq!(
            target_flavor(Some("aarch64-apple-darwin")),
            TargetFlavor::Unix
        );
    }

    #[test]
    fn windows_gnu_links_only_the_final_binary() {
        let arguments = cargo_arguments(
            BLOG,
            TargetFlavor::WindowsGnu,
            Some("x86_64-pc-windows-gnu"),
            Some("C:/toolchain/rust-lld.exe"),
            false,
        );
        assert_eq!(
            arguments,
            vec![
                "rustc".to_string(),
                "--config".to_string(),
                "profile.dev.package.blog.debug=0".to_string(),
                "--bin".to_string(),
                "blog".to_string(),
                "--".to_string(),
                "-C".to_string(),
                "linker=C:/toolchain/rust-lld.exe".to_string(),
                "-C".to_string(),
                "strip=symbols".to_string(),
                "-C".to_string(),
                "debuginfo=0".to_string(),
            ]
        );
    }

    #[test]
    fn windows_gnu_paths_are_written_with_forward_slashes() {
        let arguments = cargo_arguments(
            BLOG,
            TargetFlavor::WindowsGnu,
            Some("x86_64-pc-windows-gnu"),
            Some(r"C:\Users\dev\.rustup\toolchains\stable\bin\rust-lld.exe"),
            false,
        );
        assert_eq!(
            arguments,
            vec![
                "rustc".to_string(),
                "--config".to_string(),
                "profile.dev.package.blog.debug=0".to_string(),
                "--bin".to_string(),
                "blog".to_string(),
                "--".to_string(),
                "-C".to_string(),
                "linker=C:/Users/dev/.rustup/toolchains/stable/bin/rust-lld.exe".to_string(),
                "-C".to_string(),
                "strip=symbols".to_string(),
                "-C".to_string(),
                "debuginfo=0".to_string(),
            ]
        );
    }

    #[test]
    fn windows_msvc_keeps_the_target_linker_key() {
        let arguments = cargo_arguments(
            BLOG,
            TargetFlavor::WindowsMsvc,
            Some("x86_64-pc-windows-msvc"),
            Some("lld-link"),
            true,
        );
        assert_eq!(
            arguments,
            vec![
                "build".to_string(),
                "--config".to_string(),
                "target.x86_64-pc-windows-msvc.linker=\"lld-link\"".to_string(),
            ],
            "a target linker key is not a rustc flag and stays valid with RUSTFLAGS"
        );
    }

    #[test]
    fn windows_msvc_without_a_host_triple_keeps_cargo_plain() {
        assert_eq!(
            cargo_arguments(
                BLOG,
                TargetFlavor::WindowsMsvc,
                None,
                Some("lld-link"),
                false,
            ),
            plain_build()
        );
    }

    #[test]
    fn unix_links_only_the_final_binary_with_fuse_ld() {
        for linker in ["mold", "lld"] {
            let arguments = cargo_arguments(
                BLOG,
                TargetFlavor::Unix,
                Some("x86_64-unknown-linux-gnu"),
                Some(linker),
                false,
            );
            assert_eq!(
                arguments,
                vec![
                    "rustc".to_string(),
                    "--config".to_string(),
                    "profile.dev.package.blog.debug=0".to_string(),
                    "--bin".to_string(),
                    "blog".to_string(),
                    "--".to_string(),
                    "-C".to_string(),
                    format!("link-arg=-fuse-ld={linker}"),
                    "-C".to_string(),
                    "strip=symbols".to_string(),
                    "-C".to_string(),
                    "debuginfo=0".to_string(),
                ]
            );
        }
    }

    #[test]
    fn unix_keeps_user_rustflags() {
        assert_eq!(
            cargo_arguments(
                BLOG,
                TargetFlavor::Unix,
                Some("x86_64-unknown-linux-gnu"),
                Some("mold"),
                true,
            ),
            plain_build()
        );
    }

    #[test]
    fn a_missing_linker_leaves_cargo_plain() {
        for flavor in [
            TargetFlavor::WindowsGnu,
            TargetFlavor::WindowsMsvc,
            TargetFlavor::Unix,
        ] {
            assert_eq!(
                cargo_arguments(BLOG, flavor, Some("x86_64-pc-windows-gnu"), None, false),
                plain_build(),
                "no linker must leave cargo as it was for {flavor:?}"
            );
        }
    }

    #[test]
    fn a_manifest_without_a_package_name_falls_back_to_plain_build() {
        let workspace = "[workspace]\nmembers = [\"blog\"]\n";
        for flavor in [TargetFlavor::WindowsGnu, TargetFlavor::Unix] {
            assert_eq!(
                cargo_arguments(
                    workspace,
                    flavor,
                    Some("x86_64-pc-windows-gnu"),
                    Some("C:/toolchain/rust-lld.exe"),
                    false,
                ),
                plain_build(),
                "no default binary name for {flavor:?}"
            );
        }
    }

    #[test]
    fn a_custom_bin_section_falls_back_to_plain_build() {
        let custom =
            "[package]\nname = \"blog\"\n\n[[bin]]\nname = \"server\"\npath = \"src/main.rs\"\n";
        for flavor in [TargetFlavor::WindowsGnu, TargetFlavor::Unix] {
            assert_eq!(
                cargo_arguments(
                    custom,
                    flavor,
                    Some("x86_64-pc-windows-gnu"),
                    Some("C:/toolchain/rust-lld.exe"),
                    false,
                ),
                plain_build(),
                "a renamed binary target cannot use --bin <package> for {flavor:?}"
            );
        }
    }

    #[test]
    fn the_env_opt_out_disables_the_fast_linker() {
        assert!(opt_out(Some("1")));
        assert!(opt_out(Some("yes")));
        assert!(!opt_out(Some("0")));
        assert!(!opt_out(Some("false")));
        assert!(!opt_out(Some("")));
        assert!(!opt_out(None));
    }

    #[test]
    fn a_configured_compiler_wrapper_disables_capture() {
        assert!(env_file_sets_wrapper("RUSTC_WRAPPER=sccache\n"));
        assert!(env_file_sets_wrapper(
            "export RUSTC_WORKSPACE_WRAPPER=\"x\"\n"
        ));
        assert!(env_file_sets_wrapper("CARGO_BUILD_RUSTC_WRAPPER=1\n"));
        assert!(!env_file_sets_wrapper("# RUSTC_WRAPPER=x\nPORT=3000\n"));
        assert!(!env_file_sets_wrapper("RUSTC_WRAPPER_EXTRA=x\n"));
    }

    #[test]
    fn cargo_config_can_declare_a_compiler_wrapper() {
        assert!(config_text_declares_wrapper(
            "[build]\nrustc-wrapper = \"sccache\"\n"
        ));
        assert!(config_text_declares_wrapper(
            "build.rustc-workspace-wrapper = \"x\"\n"
        ));
        assert!(!config_text_declares_wrapper(
            "[build]\njobs = 4\n# rustc-wrapper = \"x\"\n"
        ));
        assert!(!config_text_declares_wrapper("[profile.dev]\ndebug = 0\n"));
    }

    /// A wrong type is a stable way to make rustc print a diagnostic. The test
    /// runs a real cargo build, because the property under test is that the
    /// captured stderr reaches the caller, not that a formatter joins strings.
    #[test]
    fn a_failed_build_reports_the_compiler_error() {
        let root = std::env::temp_dir().join(format!(
            "iron-cli-build-error-{}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"broken-build\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/main.rs"),
            "fn main() { let _: u8 = \"text\"; }\n",
        )
        .unwrap();

        let error = build(&root).expect_err("a type error must fail the build");

        assert!(
            error.contains("cargo build failed"),
            "the message keeps the summary: {error}"
        );
        assert!(
            error.contains("mismatched types") || error.contains("error[E0308]"),
            "the overlay gets the compiler diagnostic, not only a status: {error}"
        );
        std::fs::remove_dir_all(&root).ok();
    }
}
