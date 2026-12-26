//! Direct `rustc` replay for source-only edits in `iron dev`.
//!
//! A plain `cargo rustc` rebuild spends roughly 450–550 ms in cargo before
//! the app's own two compilation units start. The wrapper records the exact
//! `rustc` invocations for the application's library and binary on the last
//! successful cargo build. When only `src/**/*.rs` changed, the dev loop runs
//! those invocations again with the same arguments, current directory and
//! environment, and deploys the linked binary to `target/debug/<package>`.
//! The incremental cache stays warm because the arguments and environment
//! match what cargo used.
//!
//! The wrapper is this same `iron` executable, started through
//! `RUSTC_WRAPPER` with [`WRAPPER_ENV`] set. It forwards every compiler call
//! unchanged and records only the application package's `lib` and `bin`
//! units after a successful compile. Any manifest, config or `.env` change
//! runs cargo again and replaces the snapshot. A failed replay leaves the old
//! child serving and shows the rendered compiler diagnostics in the overlay.
//! Missing, incomplete or unusual snapshots fall back to cargo.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use super::build::BUILD_TAIL_LINES;

/// Set for the wrapper process cargo starts instead of `rustc`.
pub(super) const WRAPPER_ENV: &str = "IRON_DEV_RUSTC_WRAPPER";
/// Absolute path of the directory that holds the captured invocations.
pub(super) const STATE_ENV: &str = "IRON_DEV_WRAPPER_STATE";
/// The package whose units are recorded and replayed.
pub(super) const PACKAGE_ENV: &str = "IRON_DEV_WRAPPER_PACKAGE";

const SNAPSHOT_MAGIC: &[u8; 8] = b"IRONRPL1";

/// What a replay attempt did.
pub(super) enum Outcome {
    /// The app was rebuilt and deployed without cargo.
    Built,
    /// Rustc rejected the source; the message carries rendered diagnostics.
    Failed(String),
    /// No usable snapshot or the replay could not run; use cargo.
    Unavailable,
}

/// Where this project keeps the captured invocations for `package`.
///
/// The directory sits under the same `target/debug` directory `iron dev`
/// spawns from, so it is ignored by git and cleared by the next capturing
/// cargo build instead of accumulating in the system temp directory.
pub(super) fn state_path(root: &Path, package: &str) -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    target
        .join("debug")
        .join(format!(".iron-dev-replay-{}", sanitize(package)))
}

pub(super) fn sanitize(package: &str) -> String {
    package
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

/// Remove an old snapshot before a cargo build. `false` means the directory
/// could not be cleared, so capture must be skipped to avoid replaying a stale
/// invocation.
pub(super) fn reset_capture(state_dir: &Path) -> bool {
    match std::fs::remove_dir_all(state_dir) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(_) => false,
    }
}

/// Codegen flags appended to the application's own units.
///
/// The dev profile defaults to multiple codegen units and thin local LTO for
/// the binary. For the small edit-compile-link loop in `iron dev`, a single
/// codegen unit makes the binary's link step cheaper and `lto=off` removes the
/// local LTO pass from the library and binary. Neither changes program
/// behaviour. The flags are appended after cargo's own arguments and recorded
/// in the snapshot, so replay compiles with the same arguments and keeps the
/// incremental cache warm.
fn tuning_flags(kind: CrateKind) -> &'static [&'static str] {
    match kind {
        CrateKind::Lib => &["-C", "lto=off"],
        CrateKind::Bin => &["-C", "lto=off", "-C", "codegen-units=1"],
    }
}

/// Whether this wrapper call belongs to the application's own primary unit.
/// A dependency can have the same crate name as the application, so cargo's
/// `CARGO_PRIMARY_PACKAGE` marker is required before touching the arguments.
fn primary_unit(args: &[OsString], package: &str) -> Option<Summary> {
    let primary = std::env::var_os("CARGO_PRIMARY_PACKAGE")
        .is_some_and(|value| !value.is_empty() && value != "0" && value != "false");
    if !primary {
        return None;
    }
    let summary = summarize(args)?;
    (summary.crate_name == package).then_some(summary)
}

/// Append the dev tuning flags for a captured primary unit. Returns the
/// arguments cargo would have used when the unit is not the application.
fn tuned_args(args: &[OsString], summary: Option<&Summary>) -> Vec<OsString> {
    let mut effective = args.to_vec();
    if let Some(summary) = summary {
        effective.extend(tuning_flags(summary.kind).iter().map(OsString::from));
    }
    effective
}

/// Entry point for the process cargo starts as `RUSTC_WRAPPER`.
///
/// The first argument is the real compiler; the rest are cargo's rustc
/// arguments. The wrapper always forwards the call with inherited stdio and
/// the real exit code.
pub(super) fn run_wrapper() -> ! {
    let full: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some((rustc, args)) = full.split_first() else {
        eprintln!("iron dev rustc wrapper: missing rustc path");
        std::process::exit(2);
    };
    let package = std::env::var(PACKAGE_ENV).ok();
    let summary = package
        .as_deref()
        .and_then(|package| primary_unit(args, package));
    let effective = tuned_args(args, summary.as_ref());
    let status = Command::new(rustc).args(&effective).status();
    match status {
        Ok(status) => {
            if status.success() {
                capture(rustc, &effective);
            }
            std::process::exit(status.code().unwrap_or(1));
        }
        Err(error) => {
            eprintln!(
                "iron dev rustc wrapper: could not run {}: {error}",
                rustc.to_string_lossy()
            );
            std::process::exit(1);
        }
    }
}

fn capture(rustc: &OsStr, args: &[OsString]) {
    let Some(state_dir) = std::env::var_os(STATE_ENV).map(PathBuf::from) else {
        return;
    };
    let Ok(package) = std::env::var(PACKAGE_ENV) else {
        return;
    };
    // A dependency can have the same crate name as the application. Cargo
    // marks only the units it was asked to build with this variable.
    let primary = std::env::var_os("CARGO_PRIMARY_PACKAGE")
        .is_some_and(|value| !value.is_empty() && value != "0" && value != "false");
    if !primary {
        return;
    }
    let Some(summary) = summarize(args) else {
        return;
    };
    if summary.crate_name != package {
        return;
    }
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let env: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(key, _)| capture_env_key(key))
        .collect();
    let invocation = Invocation {
        rustc: rustc.to_os_string(),
        cwd,
        args: args.to_vec(),
        env,
    };
    let _ = write_invocation(&state_dir, &invocation, summary.kind);
}

/// The wrapper's own variables and cargo's jobserver pipe are not part of the
/// compiler's inputs, so they are not replayed.
fn capture_env_key(key: &OsStr) -> bool {
    let Some(key) = key.to_str() else {
        return true;
    };
    key != "RUSTC_WRAPPER"
        && key != WRAPPER_ENV
        && key != "CARGO_MAKEFLAGS"
        && !key.starts_with("IRON_DEV_WRAPPER")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Invocation {
    pub(super) rustc: OsString,
    pub(super) cwd: PathBuf,
    pub(super) args: Vec<OsString>,
    pub(super) env: Vec<(OsString, OsString)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CrateKind {
    Lib,
    Bin,
}

impl CrateKind {
    fn file_stem(self) -> &'static str {
        match self {
            CrateKind::Lib => "lib",
            CrateKind::Bin => "bin",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Summary {
    pub(super) crate_name: String,
    pub(super) kind: CrateKind,
    pub(super) out_dir: PathBuf,
}

/// Read `--crate-name`, `--crate-type` and `--out-dir` from rustc arguments.
///
/// The shape is cargo's own: separate flag/value arguments (or `--flag=value`).
/// An unusual crate type such as `cdylib` returns `None`, which disables the
/// replay rather than guessing which artifact the binary needs.
pub(super) fn summarize(args: &[OsString]) -> Option<Summary> {
    let mut crate_name = None;
    let mut crate_type = None;
    let mut out_dir = None;
    let mut index = 0;
    while index < args.len() {
        let argument = args[index].to_str();
        if let Some(value) = flag_value(args, &mut index, "--crate-name") {
            crate_name = value.to_str().map(str::to_string);
        } else if let Some(value) = flag_value(args, &mut index, "--crate-type") {
            crate_type = value.to_str().map(str::to_string);
        } else if let Some(value) = flag_value(args, &mut index, "--out-dir") {
            out_dir = Some(PathBuf::from(value));
        } else if let Some(value) = argument.and_then(|arg| arg.strip_prefix("--crate-name=")) {
            crate_name = Some(value.to_string());
        } else if let Some(value) = argument.and_then(|arg| arg.strip_prefix("--crate-type=")) {
            crate_type = Some(value.to_string());
        } else if let Some(value) = argument.and_then(|arg| arg.strip_prefix("--out-dir=")) {
            out_dir = Some(PathBuf::from(value));
        }
        index += 1;
    }
    let crate_name = crate_name.filter(|name| !name.is_empty())?;
    let kind = match crate_type.as_deref() {
        Some("lib") => CrateKind::Lib,
        Some("bin") => CrateKind::Bin,
        _ => return None,
    };
    let out_dir = out_dir.filter(|path| !path.as_os_str().is_empty())?;
    Some(Summary {
        crate_name,
        kind,
        out_dir,
    })
}

/// Value of a rustc flag in either `--flag value` or `--flag=value` form.
/// `index` advances past a separate value; the caller's loop advances past the
/// flag itself.
fn flag_value<'a>(args: &'a [OsString], index: &mut usize, flag: &str) -> Option<&'a OsStr> {
    let argument = args[*index].to_str()?;
    if argument == flag {
        let value = args.get(*index + 1)?;
        *index += 1;
        Some(value.as_os_str())
    } else if let Some(value) = argument
        .strip_prefix(flag)
        .and_then(|rest| rest.strip_prefix('='))
    {
        Some(OsStr::new(value))
    } else {
        None
    }
}

fn write_invocation(
    state_dir: &Path,
    invocation: &Invocation,
    kind: CrateKind,
) -> std::io::Result<()> {
    create_private_dir(state_dir)?;
    let path = state_dir.join(format!("{}.invocation", kind.file_stem()));
    write_private_file(&path, &encode_invocation(invocation))
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)
}

#[cfg(unix)]
fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true).mode(0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)
}

#[cfg(not(unix))]
fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}

fn load_invocation(path: &Path) -> Result<Invocation, String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    decode_invocation(&bytes)
}

/// Load the captured units for `package`, library first and binary last.
pub(super) fn load_snapshot(state_dir: &Path, package: &str) -> Result<Vec<Invocation>, String> {
    let mut invocations = Vec::new();
    let lib_path = state_dir.join("lib.invocation");
    let lib_present = lib_path.is_file();
    if lib_present {
        let invocation = load_invocation(&lib_path)?;
        validate(&invocation, package, CrateKind::Lib)?;
        invocations.push(invocation);
    }
    let bin_path = state_dir.join("bin.invocation");
    if !bin_path.is_file() {
        return Err("no binary invocation captured".to_string());
    }
    let invocation = load_invocation(&bin_path)?;
    let summary = validate(&invocation, package, CrateKind::Bin)?;
    if !lib_present && binary_links_own_library(&invocation, &summary) {
        return Err(
            "the binary links the package library, but no library invocation was captured"
                .to_string(),
        );
    }
    invocations.push(invocation);
    Ok(invocations)
}

/// Whether a binary's `--extern` list points at an artifact built from the
/// same package (its own library). Replaying only the binary would link the
/// old library, so such a snapshot needs the captured library call too.
fn binary_links_own_library(invocation: &Invocation, summary: &Summary) -> bool {
    let Some(package_build_dir) = summary.out_dir.ancestors().nth(2) else {
        return false;
    };
    let mut index = 0;
    while index < invocation.args.len() {
        let mut value = None;
        if let Some(argument) = invocation.args[index].to_str() {
            if argument == "--extern" {
                if let Some(next) = invocation.args.get(index + 1) {
                    index += 1;
                    value = Some(next.as_os_str());
                }
            } else if let Some(rest) = argument.strip_prefix("--extern=") {
                value = Some(OsStr::new(rest));
            }
        }
        if let Some(value) = value {
            if let Some(path) = extern_path(value) {
                if path.starts_with(package_build_dir) {
                    return true;
                }
            }
        }
        index += 1;
    }
    false
}

fn extern_path(value: &OsStr) -> Option<PathBuf> {
    let text = value.to_str()?;
    let (_, path) = text.split_once('=')?;
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

fn validate(
    invocation: &Invocation,
    package: &str,
    expected: CrateKind,
) -> Result<Summary, String> {
    let summary =
        summarize(&invocation.args).ok_or_else(|| "unrecognized rustc invocation".to_string())?;
    if summary.kind != expected || summary.crate_name != package {
        return Err("captured invocation does not match this application".to_string());
    }
    Ok(summary)
}

/// Rebuild `package` by replaying the captured rustc calls.
pub(super) fn try_replay(root: &Path, package: &str) -> Outcome {
    let state_dir = state_path(root, package);
    let invocations = match load_snapshot(&state_dir, package) {
        Ok(invocations) => invocations,
        Err(_) => return Outcome::Unavailable,
    };
    let Some(bin) = invocations.last() else {
        return Outcome::Unavailable;
    };
    let Some(bin_summary) = summarize(&bin.args) else {
        return Outcome::Unavailable;
    };
    for invocation in &invocations {
        let summary = match summarize(&invocation.args) {
            Some(summary) => summary,
            None => return Outcome::Unavailable,
        };
        let linked = match run_invocation(invocation) {
            Ok(InvocationResult::Success { linked }) => linked,
            Ok(InvocationResult::Failed { message }) => return Outcome::Failed(message),
            Err(_) => return Outcome::Unavailable,
        };
        if summary.kind == CrateKind::Bin {
            let artifact = linked.unwrap_or_else(|| {
                bin_summary.out_dir.join(format!(
                    "{}{}",
                    bin_summary.crate_name,
                    std::env::consts::EXE_SUFFIX
                ))
            });
            let artifact = if artifact.is_absolute() {
                artifact
            } else {
                bin.cwd.join(artifact)
            };
            return match deploy(&artifact, &bin_summary.out_dir, package) {
                Ok(()) => Outcome::Built,
                Err(()) => Outcome::Unavailable,
            };
        }
    }
    Outcome::Unavailable
}

fn deploy(artifact: &Path, out_dir: &Path, package: &str) -> Result<(), ()> {
    let debug_dir = out_dir.ancestors().nth(4).ok_or(())?;
    let destination = debug_dir.join(format!("{package}{}", std::env::consts::EXE_SUFFIX));
    if artifact == destination {
        return Ok(());
    }
    if !artifact.is_file() {
        return Err(());
    }
    let _ = std::fs::remove_file(&destination);
    if std::fs::hard_link(artifact, &destination).is_ok() {
        return Ok(());
    }
    std::fs::copy(artifact, &destination)
        .map(|_| ())
        .map_err(|_| ())
}

pub(super) enum InvocationResult {
    Success { linked: Option<PathBuf> },
    Failed { message: String },
}

#[derive(Default)]
struct StreamState {
    tail: VecDeque<String>,
    link_artifact: Option<PathBuf>,
}

pub(super) fn run_invocation(invocation: &Invocation) -> std::io::Result<InvocationResult> {
    let output = Command::new(&invocation.rustc)
        .args(&invocation.args)
        .current_dir(&invocation.cwd)
        .env_clear()
        .envs(invocation.env.iter().map(|(key, value)| (key, value)))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()?;
    let mut state = StreamState::default();
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        handle_line(line, true, &mut state);
    }
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        handle_line(line, false, &mut state);
    }
    if output.status.success() {
        Ok(InvocationResult::Success {
            linked: state.link_artifact,
        })
    } else {
        Ok(InvocationResult::Failed {
            message: failure_message(output.status, state.tail),
        })
    }
}

fn failure_message(status: ExitStatus, tail: VecDeque<String>) -> String {
    let mut message = format!("build failed ({status}); waiting for a change");
    if !tail.is_empty() {
        message.push('\n');
        message.push_str(&tail.into_iter().collect::<Vec<_>>().join("\n"));
    }
    message
}

enum ParsedLine {
    Artifact { emit: Option<String>, path: PathBuf },
    Rendered(String),
    OtherJson,
    Raw,
}

/// Cargo always asks rustc for JSON compiler messages. Artifact and lint
/// metadata lines are consumed silently; diagnostics carry a ready-rendered
/// block that the terminal and the overlay can show.
fn parse_message(line: &str) -> ParsedLine {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return ParsedLine::Raw;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return ParsedLine::Raw;
    };
    let message_type = value.get("$message_type").and_then(|field| field.as_str());
    if message_type == Some("artifact") {
        let emit = value
            .get("emit")
            .and_then(|field| field.as_str())
            .map(str::to_string);
        if let Some(path) = value.get("artifact").and_then(|field| field.as_str()) {
            return ParsedLine::Artifact {
                emit,
                path: PathBuf::from(path),
            };
        }
        return ParsedLine::OtherJson;
    }
    if let Some(rendered) = value.get("rendered").and_then(|field| field.as_str()) {
        return ParsedLine::Rendered(rendered.to_string());
    }
    if let (Some(level), Some(message)) = (
        value.get("level").and_then(|field| field.as_str()),
        value.get("message").and_then(|field| field.as_str()),
    ) {
        return ParsedLine::Rendered(format!("{level}: {message}\n"));
    }
    ParsedLine::OtherJson
}

fn handle_line(line: &str, is_stderr: bool, state: &mut StreamState) {
    match parse_message(line) {
        ParsedLine::Artifact { emit, path } => {
            if emit.as_deref() == Some("link") {
                state.link_artifact = Some(path);
            }
        }
        ParsedLine::Rendered(rendered) => {
            let _ = std::io::stderr().write_all(rendered.as_bytes());
            if !rendered.ends_with('\n') {
                eprintln!();
            }
            for rendered_line in rendered.lines() {
                push_tail(&mut state.tail, &strip_ansi(rendered_line));
            }
        }
        ParsedLine::OtherJson => {}
        ParsedLine::Raw => {
            if is_stderr {
                eprintln!("{line}");
                push_tail(&mut state.tail, &strip_ansi(line));
            } else {
                println!("{line}");
            }
        }
    }
}

fn push_tail(tail: &mut VecDeque<String>, line: &str) {
    if tail.len() == BUILD_TAIL_LINES {
        tail.pop_front();
    }
    tail.push_back(line.to_string());
}

/// Remove ANSI CSI escape sequences so overlay text stays readable.
fn strip_ansi(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut characters = input.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\u{1b}' {
            if characters.peek() == Some(&'[') {
                characters.next();
                for next in characters.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            continue;
        }
        output.push(character);
    }
    output
}

fn encode_invocation(invocation: &Invocation) -> Vec<u8> {
    let mut out = SNAPSHOT_MAGIC.to_vec();
    put_os(&mut out, &invocation.rustc);
    put_os(&mut out, invocation.cwd.as_os_str());
    put_u32(&mut out, invocation.args.len());
    for argument in &invocation.args {
        put_os(&mut out, argument);
    }
    put_u32(&mut out, invocation.env.len());
    for (key, value) in &invocation.env {
        put_os(&mut out, key);
        put_os(&mut out, value);
    }
    out
}

fn put_u32(out: &mut Vec<u8>, value: usize) {
    out.extend_from_slice(&(value as u32).to_le_bytes());
}

fn put_os(out: &mut Vec<u8>, value: &OsStr) {
    let bytes = os_bytes(value);
    put_u32(out, bytes.len());
    out.extend_from_slice(&bytes);
}

fn decode_invocation(bytes: &[u8]) -> Result<Invocation, String> {
    let mut reader = Reader { bytes, pos: 0 };
    if reader.take(SNAPSHOT_MAGIC.len())? != SNAPSHOT_MAGIC {
        return Err("snapshot has the wrong magic".to_string());
    }
    let rustc = reader.os()?;
    let cwd = PathBuf::from(reader.os()?);
    let arg_count = reader.u32()?;
    if arg_count > 10_000 {
        return Err("snapshot has too many arguments".to_string());
    }
    let mut args = Vec::new();
    for _ in 0..arg_count {
        args.push(reader.os()?);
    }
    let env_count = reader.u32()?;
    if env_count > 10_000 {
        return Err("snapshot has too many environment variables".to_string());
    }
    let mut env = Vec::new();
    for _ in 0..env_count {
        let key = reader.os()?;
        let value = reader.os()?;
        env.push((key, value));
    }
    if reader.pos != bytes.len() {
        return Err("snapshot has trailing bytes".to_string());
    }
    Ok(Invocation {
        rustc,
        cwd,
        args,
        env,
    })
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(count)
            .ok_or_else(|| "snapshot length overflow".to_string())?;
        if end > self.bytes.len() {
            return Err("snapshot is truncated".to_string());
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u32(&mut self) -> Result<usize, String> {
        let raw = self.take(4)?;
        let mut bytes = [0u8; 4];
        bytes.copy_from_slice(raw);
        Ok(u32::from_le_bytes(bytes) as usize)
    }

    fn os(&mut self) -> Result<OsString, String> {
        let length = self.u32()?;
        let bytes = self.take(length)?.to_vec();
        os_from_bytes(bytes)
    }
}

#[cfg(unix)]
fn os_bytes(value: &OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    value.as_bytes().to_vec()
}

#[cfg(unix)]
fn os_from_bytes(bytes: Vec<u8>) -> Result<OsString, String> {
    use std::os::unix::ffi::OsStringExt;
    Ok(OsString::from_vec(bytes))
}

#[cfg(windows)]
fn os_bytes(value: &OsStr) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    let mut out = Vec::with_capacity(value.len() * 2);
    for unit in value.encode_wide() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

#[cfg(windows)]
fn os_from_bytes(bytes: Vec<u8>) -> Result<OsString, String> {
    use std::os::windows::ffi::OsStringExt;
    if !bytes.len().is_multiple_of(2) {
        return Err("snapshot string has an odd byte count".to_string());
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    Ok(OsString::from_wide(&units))
}

#[cfg(not(any(unix, windows)))]
fn os_bytes(value: &OsStr) -> Vec<u8> {
    value.to_string_lossy().into_owned().into_bytes()
}

#[cfg(not(any(unix, windows)))]
fn os_from_bytes(bytes: Vec<u8>) -> Result<OsString, String> {
    Ok(String::from_utf8_lossy(&bytes).into_owned().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_state(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "iron-cli-replay-{name}-{}-{nanos:x}",
            std::process::id()
        ))
    }

    fn invocation(kind: &str, out_dir: &Path) -> Invocation {
        Invocation {
            rustc: OsString::from("rustc"),
            cwd: std::env::temp_dir(),
            args: vec![
                OsString::from("--crate-name"),
                OsString::from("demo"),
                OsString::from("--crate-type"),
                OsString::from(kind),
                OsString::from("--out-dir"),
                out_dir.as_os_str().to_os_string(),
            ],
            env: vec![(OsString::from("CARGO_PKG_NAME"), OsString::from("demo"))],
        }
    }

    fn invocation_with_extern(kind: &str, out_dir: &Path, library: Option<&Path>) -> Invocation {
        let mut invocation = invocation(kind, out_dir);
        if let Some(library) = library {
            invocation.args.push(OsString::from("--extern"));
            invocation
                .args
                .push(OsString::from(format!("demo={}", library.display())));
        }
        invocation
    }

    #[test]
    fn a_snapshot_round_trips_library_and_binary_in_order() {
        let state = temp_state("roundtrip");
        let out_dir = state.join("target/debug/build/demo/hash/out");
        let lib = invocation("lib", &out_dir);
        let bin = invocation("bin", &out_dir);
        write_invocation(&state, &lib, CrateKind::Lib).unwrap();
        write_invocation(&state, &bin, CrateKind::Bin).unwrap();

        let loaded = load_snapshot(&state, "demo").unwrap();
        assert_eq!(loaded, vec![lib, bin]);
        std::fs::remove_dir_all(&state).ok();
    }

    #[test]
    fn a_snapshot_without_a_binary_is_not_replayed() {
        let state = temp_state("no-bin");
        let out_dir = state.join("out");
        write_invocation(&state, &invocation("lib", &out_dir), CrateKind::Lib).unwrap();
        assert!(load_snapshot(&state, "demo").is_err());
        std::fs::remove_dir_all(&state).ok();
    }

    #[test]
    fn a_corrupt_snapshot_is_rejected() {
        assert!(decode_invocation(b"not a snapshot").is_err());
        let state = temp_state("corrupt");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("bin.invocation"), b"short").unwrap();
        assert!(load_snapshot(&state, "demo").is_err());
        std::fs::remove_dir_all(&state).ok();
    }

    #[test]
    fn wrapper_variables_are_not_captured_for_replay() {
        assert!(!capture_env_key(OsStr::new("RUSTC_WRAPPER")));
        assert!(!capture_env_key(OsStr::new(WRAPPER_ENV)));
        assert!(!capture_env_key(OsStr::new(STATE_ENV)));
        assert!(!capture_env_key(OsStr::new("CARGO_MAKEFLAGS")));
        assert!(capture_env_key(OsStr::new("CARGO_MANIFEST_DIR")));
        assert!(capture_env_key(OsStr::new("OUT_DIR")));
    }

    #[test]
    fn only_lib_and_bin_units_are_captured() {
        let lib = invocation("lib", Path::new("out"));
        assert_eq!(summarize(&lib.args).unwrap().kind, CrateKind::Lib);
        let bin = invocation("bin", Path::new("out"));
        assert_eq!(summarize(&bin.args).unwrap().kind, CrateKind::Bin);
        let cdylib = invocation("cdylib", Path::new("out"));
        assert!(summarize(&cdylib.args).is_none());
        let mut other = invocation("lib", Path::new("out"));
        other.args[1] = OsString::from("build_script_build");
        assert_eq!(
            summarize(&other.args).unwrap().crate_name,
            "build_script_build"
        );
    }

    #[test]
    fn primary_units_get_the_dev_tuning_flags() {
        let lib = invocation("lib", Path::new("out"));
        let lib_summary = Summary {
            crate_name: "demo".to_string(),
            kind: CrateKind::Lib,
            out_dir: PathBuf::from("out"),
        };
        let tuned = tuned_args(&lib.args, Some(&lib_summary));
        assert_eq!(
            &tuned[tuned.len() - 2..],
            &[OsString::from("-C"), OsString::from("lto=off")]
        );

        let bin = invocation("bin", Path::new("out"));
        let bin_summary = Summary {
            kind: CrateKind::Bin,
            ..lib_summary
        };
        let tuned = tuned_args(&bin.args, Some(&bin_summary));
        assert_eq!(
            &tuned[tuned.len() - 4..],
            &[
                OsString::from("-C"),
                OsString::from("lto=off"),
                OsString::from("-C"),
                OsString::from("codegen-units=1"),
            ]
        );

        let untouched = tuned_args(&lib.args, None);
        assert_eq!(untouched, lib.args);
    }

    #[test]
    fn ansi_codes_are_removed_from_overlay_lines() {
        let styled = "\u{1b}[1m\u{1b}[38mred\u{1b}[0m error\u{1b}[0m";
        assert_eq!(strip_ansi(styled), "red error");
    }

    #[test]
    fn rustc_json_messages_render_diagnostics_and_ignore_metadata() {
        let artifact =
            r#"{"$message_type":"artifact","artifact":"C:\\out\\demo.exe","emit":"link"}"#;
        match parse_message(artifact) {
            ParsedLine::Artifact { emit, path } => {
                assert_eq!(emit.as_deref(), Some("link"));
                assert_eq!(path, PathBuf::from(r"C:\out\demo.exe"));
            }
            _ => panic!("artifact line must parse as an artifact"),
        }
        let diagnostic = r#"{"$message_type":"diagnostic","rendered":"\u001b[1merror[E0308]\u001b[0m: mismatched types\n"}"#;
        match parse_message(diagnostic) {
            ParsedLine::Rendered(rendered) => assert!(rendered.contains("mismatched types")),
            _ => panic!("diagnostic line must render"),
        }
        let control = r#"{"$message_type":"unused_extern","unused_extern_names":["tokio"]}"#;
        assert!(matches!(parse_message(control), ParsedLine::OtherJson));
        assert!(matches!(parse_message("plain output"), ParsedLine::Raw));
    }

    #[test]
    fn a_binary_that_links_the_package_library_requires_a_library_snapshot() {
        let state = temp_state("own-lib");
        let out_dir = state.join("target/debug/build/demo/hash/out");
        let lib_out = state.join("target/debug/build/demo/libhash/out/libdemo-abc.rlib");
        let bin = invocation_with_extern("bin", &out_dir, Some(&lib_out));
        write_invocation(&state, &bin, CrateKind::Bin).unwrap();
        assert!(
            load_snapshot(&state, "demo").is_err(),
            "replaying only the binary would link the old library"
        );
        write_invocation(&state, &invocation("lib", &out_dir), CrateKind::Lib).unwrap();
        assert_eq!(load_snapshot(&state, "demo").unwrap().len(), 2);
        std::fs::remove_dir_all(&state).ok();
    }

    #[test]
    fn a_bin_only_package_replays_without_a_library_snapshot() {
        let state = temp_state("bin-only");
        let out_dir = state.join("target/debug/build/demo/hash/out");
        write_invocation(&state, &invocation("bin", &out_dir), CrateKind::Bin).unwrap();
        let loaded = load_snapshot(&state, "demo").unwrap();
        assert_eq!(loaded.len(), 1);
        std::fs::remove_dir_all(&state).ok();
    }

    #[test]
    fn the_snapshot_path_is_under_the_target_directory() {
        let root = temp_state("root");
        let path = state_path(&root, "my-app");
        if std::env::var_os("CARGO_TARGET_DIR").is_none() {
            assert_eq!(path, root.join("target/debug/.iron-dev-replay-my-app"));
        }
        assert!(path.ends_with(".iron-dev-replay-my-app"));
    }

    #[cfg(unix)]
    #[test]
    fn snapshot_files_are_private_on_unix() {
        use std::os::unix::fs::PermissionsExt;
        let state = temp_state("private");
        let out_dir = state.join("out");
        write_invocation(&state, &invocation("bin", &out_dir), CrateKind::Bin).unwrap();
        let file_mode = std::fs::metadata(state.join("bin.invocation"))
            .unwrap()
            .permissions()
            .mode();
        let dir_mode = std::fs::metadata(&state).unwrap().permissions().mode();
        assert_eq!(file_mode & 0o077, 0);
        assert_eq!(dir_mode & 0o077, 0);
        std::fs::remove_dir_all(&state).ok();
    }

    #[test]
    fn the_linked_binary_is_deployed_to_the_debug_directory() {
        let root = temp_state("deploy");
        let out_dir = root.join("target/debug/build/demo/hash/out");
        std::fs::create_dir_all(&out_dir).unwrap();
        let artifact = out_dir.join("demo.exe");
        std::fs::write(&artifact, b"new binary").unwrap();
        deploy(&artifact, &out_dir, "demo").unwrap();
        let destination = root
            .join("target/debug")
            .join(format!("demo{}", std::env::consts::EXE_SUFFIX));
        assert_eq!(std::fs::read(destination).unwrap(), b"new binary");
        std::fs::remove_dir_all(&root).ok();
    }
}
