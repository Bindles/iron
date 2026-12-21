//! Iron core sync: turn a core edit into canonical UP, views and Iron Rust.
//!
//! `core/app.up` is the canonical app. Files directly under `core/views/`
//! with a `.rb`, `.py` or `.rs` extension are editable views. Sync parses the
//! chosen input into the core tree, prints every form back, writes
//! `src/generated_core.rs`, and replaces the block between the `iron:core`
//! markers in `src/routes.rs`.
//!
//! Rules:
//!
//! * Exact or refuse. Every failure starts with `Rust-only: `, names the file,
//!   names the line when the parser knows it, and carries a hint that names
//!   the next step. A refusal before the write step writes nothing; if the
//!   disk fails part-way through writing, files written earlier in that sync
//!   stay changed and the refusal names the file that failed.
//! * While `iron dev` runs, an edit to `core/app.up` wins over a view edit in
//!   the same scan; the report lists the views that were superseded. An edit
//!   to one view is used as the input. Two changed views are refused. Unknown
//!   files under `core/` are refused.
//! * At startup, a view that differs from the tree in `core/app.up` is refused
//!   with the two ways to resolve it: `iron core sync --from <view>` accepts
//!   the view, `iron core sync` restores it from `core/app.up`.
//! * `iron core sync --dry-run [--from VIEW]` and `preview_core_edit` report
//!   the files a sync would write and the revision, and write nothing.
//! * A view is regenerated only when its bytes differ, and the runtime is
//!   rebuilt only when `src/generated_core.rs` or the `src/routes.rs` block
//!   changes.

pub mod state;
#[cfg(test)]
mod tests;
pub mod verify;

pub use state::CoreState;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use iron_up::iron::{emit_iron, emit_routes_block, ROUTES_BEGIN_MARKER, ROUTES_END_MARKER};
use iron_up::{ActionKind, Condition, Language, Literal, ParseError, Program};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// The canonical app file, relative to the application root.
pub const CANONICAL_REL: &str = "core/app.up";
/// The folder that holds editable views.
pub const VIEWS_REL: &str = "core/views";
/// The generated controller file, relative to the application root.
pub const GENERATED_REL: &str = "src/generated_core.rs";
/// The routes file whose `iron:core` block is generated.
pub const ROUTES_REL: &str = "src/routes.rs";
/// What `get_core_state` lists as generated outputs.
pub const GENERATED_LIST: [&str; 2] = [GENERATED_REL, "src/routes.rs#iron:core"];
/// Folder, relative to the app root, that keeps one canonical UP snapshot per
/// synced revision. It sits outside `core/` so the core scan never sees it.
pub const HISTORY_REL: &str = ".iron/core-history";
/// The ownership manifest written by `iron core graduate`. Its presence turns
/// `src/generated_core.rs` and `src/routes.rs` into hand-written files and
/// stops sync and restore from writing them.
pub const GRADUATED_REL: &str = ".iron/core-graduated.json";
/// First line of a graduated controller file.
pub const GRADUATED_HEADER: &str = "// Hand-written Iron controllers, graduated from Iron core.";

/// The ownership handoff recorded by `iron core graduate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Graduation {
    pub revision: String,
    pub sha256: String,
    pub resources: Vec<String>,
    pub controller_file: String,
    pub routes_file: String,
}

impl Graduation {
    pub fn to_json(&self) -> Value {
        json!({
            "owner": "hand-written",
            "revision": self.revision,
            "sha256": self.sha256,
            "resources": self.resources,
            "controller_file": self.controller_file,
            "routes_file": self.routes_file,
            "manifest": GRADUATED_REL,
        })
    }
}

/// Read the graduation manifest under `root`, when the app has graduated.
pub fn graduated(root: &Path) -> Option<Graduation> {
    let text = std::fs::read_to_string(root.join(GRADUATED_REL)).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let revision = value.get("revision")?.as_str()?.to_string();
    let sha256 = value
        .get("sha256")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let resources = value
        .get("resources")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let controller_file = value
        .get("controller_file")
        .and_then(Value::as_str)
        .unwrap_or(GENERATED_REL)
        .to_string();
    let routes_file = value
        .get("routes_file")
        .and_then(Value::as_str)
        .unwrap_or(ROUTES_REL)
        .to_string();
    Some(Graduation {
        revision,
        sha256,
        resources,
        controller_file,
        routes_file,
    })
}

fn graduated_refusal(info: &Graduation) -> Refusal {
    Refusal::new(
        format!(
            "this app graduated from Iron core at revision {}; {} and {} are hand-written now",
            info.revision, info.controller_file, info.routes_file
        ),
        GRADUATED_REL,
        None,
    )
    .with_hint("Edit src/generated_core.rs and src/routes.rs directly; core/app.up is archived.")
}

/// Graduate the app under `root` from generated core files to hand-written
/// Rust. Requires the current generated files to match the emitter. Writes
/// the hand-written header, routes ownership markers and the manifest; all
/// checks run before the first write.
pub fn graduate(root: &Path) -> Result<Graduation, Refusal> {
    if let Some(existing) = graduated(root) {
        return Err(Refusal::new(
            format!(
                "this app already graduated at revision {}; {} is hand-written",
                existing.revision, existing.controller_file
            ),
            GRADUATED_REL,
            None,
        )
        .with_hint("Edit src/generated_core.rs and src/routes.rs directly."));
    }
    let snapshot = snapshot(root);
    if !snapshot.present {
        return Err(missing_core_refusal());
    }
    if let Some(problem) = other_problem(&snapshot) {
        return Err(problem);
    }
    let Some(app_up) = snapshot.app_up.as_deref() else {
        return Err(missing_app_up_refusal());
    };
    let program = iron_up::parse(Language::Up, app_up)
        .map_err(|error| Refusal::from_parse(&error, CANONICAL_REL))?;
    let generated =
        emit_iron(&program).map_err(|error| Refusal::from_parse(&error, CANONICAL_REL))?;
    let routes_block =
        emit_routes_block(&program).map_err(|error| Refusal::from_parse(&error, CANONICAL_REL))?;
    let generated_path = root.join(GENERATED_REL);
    let routes_path = root.join(ROUTES_REL);
    let checked = std::fs::read_to_string(&generated_path).map_err(|error| {
        Refusal::new(
            format!("cannot read {GENERATED_REL}: {error}"),
            GENERATED_REL,
            None,
        )
        .with_hint("Run `iron core sync`, then `iron core graduate`.")
    })?;
    if checked != generated {
        return Err(Refusal::new(
            "generated files are out of date; run `iron core sync` before graduating",
            GENERATED_REL,
            None,
        )
        .with_hint("Run `iron core sync`, then `iron core graduate`."));
    }
    let routes = std::fs::read_to_string(&routes_path).map_err(|error| {
        Refusal::new(
            format!("cannot read {ROUTES_REL}: {error}"),
            ROUTES_REL,
            None,
        )
        .with_hint("Run `iron core sync`, then `iron core graduate`.")
    })?;
    if !routes.contains(routes_block.trim_end())
        || !routes.contains(ROUTES_BEGIN_MARKER)
        || !routes.contains(ROUTES_END_MARKER)
    {
        return Err(Refusal::new(
            "the iron:core routes block is out of date; run `iron core sync` before graduating",
            ROUTES_REL,
            None,
        )
        .with_hint("Run `iron core sync`, then `iron core graduate`."));
    }
    let app_up_text =
        iron_up::up::print(&program).map_err(|error| Refusal::from_parse(&error, CANONICAL_REL))?;
    let revision = revision_of(&app_up_text);
    let sha256 = sha256_hex(&app_up_text);
    let generated_header = format!(
        "// Generated by `iron core sync` from core/app.up. Do not edit.\n// Edit core/app.up or a view under core/views/, then run `iron core sync`.\n"
    );
    let rest = generated
        .strip_prefix(&generated_header)
        .unwrap_or(&generated);
    let graduated_generated = format!(
        "{GRADUATED_HEADER}\n// Owned by the application: edit this file directly; `iron core sync` no longer writes it.\n// Graduated from revision {revision} ({sha256}).\n{rest}"
    );
    let graduated_routes = routes
        .replacen(
            ROUTES_BEGIN_MARKER,
            "// iron:core graduated begin (hand-written)",
            1,
        )
        .replacen(
            ROUTES_END_MARKER,
            "// iron:core graduated end (hand-written)",
            1,
        );
    let graduation = Graduation {
        revision,
        sha256,
        resources: program
            .units
            .iter()
            .map(|unit| unit.resource.segment.clone())
            .collect(),
        controller_file: GENERATED_REL.to_string(),
        routes_file: ROUTES_REL.to_string(),
    };
    let manifest = match serde_json::to_string_pretty(&graduation.to_json()) {
        Ok(mut text) => {
            text.push('\n');
            text
        }
        Err(error) => {
            return Err(Refusal::new(
                format!("cannot encode the graduation manifest: {error}"),
                GRADUATED_REL,
                None,
            ))
        }
    };
    if let Err(error) = std::fs::create_dir_all(root.join(".iron")) {
        return Err(Refusal::new(
            format!("cannot create the .iron folder: {error}"),
            GRADUATED_REL,
            None,
        ));
    }
    if let Err(error) = std::fs::write(&generated_path, graduated_generated) {
        return Err(Refusal::new(
            format!("cannot write {GENERATED_REL}: {error}"),
            GENERATED_REL,
            None,
        ));
    }
    if let Err(error) = std::fs::write(&routes_path, graduated_routes) {
        return Err(Refusal::new(
            format!("cannot write {ROUTES_REL}: {error}"),
            ROUTES_REL,
            None,
        ));
    }
    if let Err(error) = std::fs::write(root.join(GRADUATED_REL), manifest) {
        return Err(Refusal::new(
            format!("cannot write {GRADUATED_REL}: {error}"),
            GRADUATED_REL,
            None,
        ));
    }
    Ok(graduation)
}

/// The snapshot file for `revision` under `root`.
pub fn history_file(root: &Path, revision: &str) -> PathBuf {
    root.join(HISTORY_REL).join(format!("{revision}.up"))
}

const HINT_CREATE: &str =
    "Run this inside an app that has core/app.up, or create a core app with `iron new --core <name>`.";
const HINT_SYNC: &str = "Run `iron core sync` to regenerate the files from core/app.up.";
const HINT_VIEW_EDIT: &str =
    "Edit core/app.up or one view under core/views/, then run `iron core sync`.";
const HINT_ROUTES: &str = "Add `// iron:core begin` and `// iron:core end` lines to src/routes.rs.";

/// A refused core edit. `message` starts with `Rust-only: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub message: String,
    pub file: String,
    pub line: Option<usize>,
    /// The next step the user can take. Present for sync and layout refusals;
    /// a parse error names the line instead.
    pub hint: Option<String>,
}

impl Refusal {
    fn new(message: impl Into<String>, file: impl Into<String>, line: Option<usize>) -> Self {
        let mut message = message.into();
        if !message.starts_with("Rust-only: ") {
            message = format!("Rust-only: {message}");
        }
        Self {
            message,
            file: file.into(),
            line,
            hint: None,
        }
    }

    fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn from_parse(error: &ParseError, file: &str) -> Self {
        Self {
            message: error.message().to_string(),
            file: file.to_string(),
            line: error.line(),
            hint: None,
        }
    }

    /// The one-line refusal for `get_errors` and terminal output.
    pub fn display(&self) -> String {
        match self.line {
            Some(line) => format!("{} ({}:{line})", self.message, self.file),
            None => format!("{} ({})", self.message, self.file),
        }
    }

    /// The refusal as a JSON object with `message`, `file`, `line` and `hint`.
    pub fn to_json(&self) -> Value {
        json!({
            "kind": "core",
            "message": self.message,
            "file": self.file,
            "line": self.line,
            "hint": self.hint,
        })
    }
}

/// What one sync did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncReport {
    /// First 12 hex characters of the SHA-256 of the canonical UP bytes.
    pub revision: String,
    /// The full SHA-256 of the canonical UP bytes.
    pub sha256: String,
    /// The canonical UP bytes that were hashed for `revision`. They are the
    /// snapshot written to `.iron/core-history/<revision>.up`.
    pub app_up: String,
    /// The input file that produced this tree.
    pub source: String,
    /// The view files that were compared or written, with their language.
    pub views: Vec<(String, String)>,
    /// True when the generated Rust or the `iron:core` block changed.
    pub runtime_changed: bool,
    /// Files whose bytes changed on disk during this sync.
    pub files_written: Vec<String>,
    /// Changed view files whose edits lost to a `core/app.up` edit in the
    /// same scan. They were rebuilt from `core/app.up`.
    pub superseded_views: Vec<String>,
    pub program: Program,
}

/// The result of applying a change in `iron dev`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreChange {
    Noop,
    Synced(Box<SyncReport>),
    Refused(Refusal),
}

/// A read of every file under `core/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// True when the `core/` folder exists.
    pub present: bool,
    pub app_up: Option<String>,
    pub views: BTreeMap<String, String>,
    pub other: BTreeMap<String, String>,
    pub unreadable: Vec<String>,
}

/// The language of a view path, or `None` when the path is not a view.
pub fn view_language(relative: &str) -> Option<Language> {
    let rest = relative.strip_prefix(VIEWS_REL)?.strip_prefix('/')?;
    if rest.is_empty() || rest.contains('/') {
        return None;
    }
    let (stem, extension) = rest.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    match extension {
        "rb" => Some(Language::Ruby),
        "py" => Some(Language::Python),
        "rs" => Some(Language::Rust),
        _ => None,
    }
}

fn language_name(language: Language) -> &'static str {
    match language {
        Language::Up => "up",
        Language::Ruby => "ruby",
        Language::Python => "python",
        Language::Rust => "rust",
    }
}

/// Read `core/` under `root`.
pub fn snapshot(root: &Path) -> Snapshot {
    let core_dir = root.join("core");
    if !core_dir.is_dir() {
        return Snapshot::default();
    }
    let mut snapshot = Snapshot {
        present: true,
        ..Snapshot::default()
    };
    let mut files = Vec::new();
    collect_files(&core_dir, root, &mut files);
    files.sort();
    for relative in files {
        let path = root.join(&relative);
        let text = std::fs::read(&path)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok());
        let Some(text) = text else {
            snapshot.unreadable.push(relative);
            continue;
        };
        if relative == CANONICAL_REL {
            snapshot.app_up = Some(text);
        } else if view_language(&relative).is_some() {
            snapshot.views.insert(relative, text);
        } else {
            snapshot.other.insert(relative, text);
        }
    }
    snapshot
}

fn collect_files(directory: &Path, root: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_files(&path, root, out);
        } else if path.is_file() {
            if let Ok(relative) = path.strip_prefix(root) {
                out.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}

/// The view paths whose bytes differ between two snapshots, including added
/// and removed views.
pub fn changed_views(old: &Snapshot, new: &Snapshot) -> Vec<String> {
    let mut paths: BTreeSet<String> = BTreeSet::new();
    for (path, text) in &new.views {
        if old.views.get(path) != Some(text) {
            paths.insert(path.clone());
        }
    }
    for path in old.views.keys() {
        if !new.views.contains_key(path) {
            paths.insert(path.clone());
        }
    }
    paths.into_iter().collect()
}

fn other_problem(snapshot: &Snapshot) -> Option<Refusal> {
    if let Some(path) = snapshot.other.keys().next() {
        return Some(
            Refusal::new(
                format!(
                    "{path} is not a core file; core/ holds core/app.up and views directly under core/views/ (.rb, .py or .rs)"
                ),
                path.clone(),
                None,
            )
            .with_hint("Keep only core/app.up and views directly under core/views/ (.rb, .py or .rs)."),
        );
    }
    if let Some(path) = snapshot.unreadable.first() {
        return Some(
            Refusal::new(format!("{path} is not UTF-8 text"), path.clone(), None)
                .with_hint("Save the file as UTF-8 text."),
        );
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InputKind {
    AppUp,
    View(String),
}

struct Plan {
    program: Program,
    source: String,
    app_up_text: String,
    view_texts: BTreeMap<String, String>,
    generated_text: String,
    routes_text: String,
}

fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The revision id of canonical UP text: the first 12 hex digits of its SHA-256.
pub fn revision_of(app_up_text: &str) -> String {
    sha256_hex(app_up_text)[..12].to_string()
}

/// Replace the lines between the `iron:core` markers in `routes` with `block`.
fn replace_routes_block(routes: &str, block: &str) -> Result<String, String> {
    let lines: Vec<&str> = routes.lines().collect();
    let begins: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.trim() == ROUTES_BEGIN_MARKER)
        .map(|(index, _)| index)
        .collect();
    let ends: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.trim() == ROUTES_END_MARKER)
        .map(|(index, _)| index)
        .collect();
    if begins.len() != 1 || ends.len() != 1 || begins[0] >= ends[0] {
        return Err(format!(
            "src/routes.rs needs exactly one `{ROUTES_BEGIN_MARKER}` line and one `{ROUTES_END_MARKER}` line after it"
        ));
    }
    let (begin, end) = (begins[0], ends[0]);
    let mut out = String::new();
    for line in &lines[..=begin] {
        out.push_str(line);
        out.push('\n');
    }
    for line in block.lines() {
        out.push_str(line);
        out.push('\n');
    }
    for line in &lines[end..] {
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

fn missing_core_refusal() -> Refusal {
    Refusal::new(
        "no core/ folder here; run this inside an app that uses Iron core",
        "core",
        None,
    )
    .with_hint(HINT_CREATE)
}

fn missing_app_up_refusal() -> Refusal {
    Refusal::new(
        "core/app.up is missing; write the canonical app or run `iron core sync --from <view>`",
        CANONICAL_REL,
        None,
    )
    .with_hint(
        "Write core/app.up, or run `iron core sync --from core/views/<name>.rb` to adopt a view.",
    )
}

fn missing_routes_refusal() -> Refusal {
    Refusal::new(
        "src/routes.rs is missing; add a `// iron:core begin` / `// iron:core end` block and run `iron core sync`",
        ROUTES_REL,
        None,
    )
    .with_hint(HINT_ROUTES)
}

fn build_plan(root: &Path, snapshot: &Snapshot, input: &InputKind) -> Result<Plan, Refusal> {
    if let Some(problem) = other_problem(snapshot) {
        return Err(problem);
    }
    let (source, language, text) = match input {
        InputKind::AppUp => {
            let text = snapshot.app_up.clone().ok_or_else(missing_app_up_refusal)?;
            (CANONICAL_REL.to_string(), Language::Up, text)
        }
        InputKind::View(path) => {
            let language = view_language(path).ok_or_else(|| {
                Refusal::new(
                    format!(
                        "{path} is not a supported view; use .rb, .py or .rs directly under core/views/"
                    ),
                    path.clone(),
                    None,
                )
                .with_hint("Move the file directly under core/views/ with a .rb, .py or .rs extension.")
            })?;
            let text = snapshot.views.get(path).cloned().ok_or_else(|| {
                Refusal::new(
                    format!(
                        "{path} is missing; restore it, or run `iron core sync` to use core/app.up"
                    ),
                    path.clone(),
                    None,
                )
                .with_hint(
                    "Restore the view, or run `iron core sync` to regenerate it from core/app.up.",
                )
            })?;
            (path.clone(), language, text)
        }
    };
    let program =
        iron_up::parse(language, &text).map_err(|error| Refusal::from_parse(&error, &source))?;
    program
        .validate()
        .map_err(|error| Refusal::from_parse(&error, &source))?;
    let app_up_text =
        iron_up::up::print(&program).map_err(|error| Refusal::from_parse(&error, &source))?;
    plan_from_program(root, snapshot, program, app_up_text, source)
}

/// Print every file for `program` from the view paths in `snapshot` and build
/// the plan. Nothing is written here.
fn plan_from_program(
    root: &Path,
    snapshot: &Snapshot,
    program: Program,
    app_up_text: String,
    source: String,
) -> Result<Plan, Refusal> {
    // Every planner path refuses unknown or non-UTF-8 files under `core/`
    // before anything else, so sync, preview and restore always agree.
    if let Some(problem) = other_problem(snapshot) {
        return Err(problem);
    }
    let mut view_texts = BTreeMap::new();
    for path in snapshot.views.keys() {
        let Some(view_lang) = view_language(path) else {
            continue;
        };
        let text = iron_up::print(&program, view_lang)
            .map_err(|error| Refusal::from_parse(&error, path))?;
        view_texts.insert(path.clone(), text);
    }
    let generated_text =
        emit_iron(&program).map_err(|error| Refusal::from_parse(&error, &source))?;
    let block =
        emit_routes_block(&program).map_err(|error| Refusal::from_parse(&error, &source))?;
    let routes_current =
        std::fs::read_to_string(root.join(ROUTES_REL)).map_err(|_| missing_routes_refusal())?;
    let routes_text = replace_routes_block(&routes_current, &block)
        .map_err(|detail| Refusal::new(detail, ROUTES_REL, None).with_hint(HINT_ROUTES))?;
    Ok(Plan {
        program,
        source,
        app_up_text,
        view_texts,
        generated_text,
        routes_text,
    })
}

fn plan_views(snapshot: &Snapshot) -> Vec<(String, String)> {
    snapshot
        .views
        .keys()
        .map(|path| {
            let language = view_language(path)
                .map(language_name)
                .unwrap_or("unknown")
                .to_string();
            (path.clone(), language)
        })
        .collect()
}

/// Write the plan's files when their bytes differ and build the report.
fn write_plan(
    root: &Path,
    snapshot: &Snapshot,
    plan: Plan,
    superseded_views: Vec<String>,
) -> Result<SyncReport, Refusal> {
    let mut files_written = Vec::new();
    write_if_changed(root, CANONICAL_REL, &plan.app_up_text, &mut files_written)?;
    for (relative, text) in &plan.view_texts {
        write_if_changed(root, relative, text, &mut files_written)?;
    }
    let generated_written = write_if_changed(
        root,
        GENERATED_REL,
        &plan.generated_text,
        &mut files_written,
    )?;
    let routes_written = write_if_changed(root, ROUTES_REL, &plan.routes_text, &mut files_written)?;
    let sha256 = sha256_hex(&plan.app_up_text);
    Ok(SyncReport {
        revision: revision_of(&plan.app_up_text),
        sha256,
        app_up: plan.app_up_text,
        source: plan.source,
        views: plan_views(snapshot),
        runtime_changed: generated_written || routes_written,
        files_written,
        superseded_views,
        program: plan.program,
    })
}

fn write_if_changed(
    root: &Path,
    relative: &str,
    text: &str,
    files_written: &mut Vec<String>,
) -> Result<bool, Refusal> {
    let path = root.join(relative);
    if std::fs::read_to_string(&path).ok().as_deref() == Some(text) {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            Refusal::new(
                format!("could not create the folder for {relative}: {error}"),
                relative,
                None,
            )
        })?;
    }
    std::fs::write(&path, text).map_err(|error| {
        Refusal::new(
            format!("could not write {relative}: {error}"),
            relative,
            None,
        )
    })?;
    files_written.push(relative.to_string());
    Ok(true)
}

/// Compare planned file bytes with what is on disk, in sync write order. Used
/// by sync's dry run, `--check` and the MCP preview so they always agree on
/// which files a sync would change.
fn changed_files(
    app_up_text: &str,
    views: &[(String, String)],
    generated_text: &str,
    routes_text: &str,
    disk: impl Fn(&str) -> Option<String>,
) -> (Vec<String>, bool) {
    let mut files_changed = Vec::new();
    if disk(CANONICAL_REL).as_deref() != Some(app_up_text) {
        files_changed.push(CANONICAL_REL.to_string());
    }
    for (relative, text) in views {
        if disk(relative).as_deref() != Some(text.as_str()) {
            files_changed.push(relative.clone());
        }
    }
    let generated_changed = disk(GENERATED_REL).as_deref() != Some(generated_text);
    if generated_changed {
        files_changed.push(GENERATED_REL.to_string());
    }
    let routes_changed = disk(ROUTES_REL).as_deref() != Some(routes_text);
    if routes_changed {
        files_changed.push(ROUTES_REL.to_string());
    }
    (files_changed, generated_changed || routes_changed)
}

/// The files a sync of `plan` would change on disk, and whether the runtime
/// would change.
fn plan_changes(root: &Path, plan: &Plan) -> (Vec<String>, bool) {
    let views: Vec<(String, String)> = plan
        .view_texts
        .iter()
        .map(|(relative, text)| (relative.clone(), text.clone()))
        .collect();
    changed_files(
        &plan.app_up_text,
        &views,
        &plan.generated_text,
        &plan.routes_text,
        |relative| std::fs::read_to_string(root.join(relative)).ok(),
    )
}

/// The refusal `iron core sync --check` gives for the first stale file.
fn stale_refusal(relative: &str) -> Refusal {
    match relative {
        CANONICAL_REL => Refusal::new(
            "core/app.up is out of date with the core tree; run `iron core sync`",
            CANONICAL_REL,
            None,
        )
        .with_hint(HINT_SYNC),
        GENERATED_REL => Refusal::new(
            "src/generated_core.rs is out of date with core/app.up; run `iron core sync`",
            GENERATED_REL,
            None,
        )
        .with_hint(HINT_SYNC),
        ROUTES_REL => Refusal::new(
            "the `iron:core` block in src/routes.rs is out of date with core/app.up; run `iron core sync`",
            ROUTES_REL,
            None,
        )
        .with_hint(HINT_SYNC),
        view => Refusal::new(
            format!(
                "{view} does not match core/app.up; run `iron core sync --from {view}` to accept it, or `iron core sync` to restore it"
            ),
            view,
            None,
        )
        .with_hint(format!(
            "Run `iron core sync --from {view}` to accept the view, or `iron core sync` to restore it."
        )),
    }
}

/// Check a plan against the files on disk without writing anything. Uses the
/// same comparison as the dry run, so the first stale file is always the
/// first file the dry run lists.
fn check_plan(root: &Path, snapshot: &Snapshot, plan: &Plan) -> Result<SyncReport, Refusal> {
    let (files_changed, _) = plan_changes(root, plan);
    if let Some(relative) = files_changed.first() {
        return Err(stale_refusal(relative));
    }
    let sha256 = sha256_hex(&plan.app_up_text);
    Ok(SyncReport {
        revision: revision_of(&plan.app_up_text),
        sha256,
        app_up: plan.app_up_text.clone(),
        source: plan.source.clone(),
        views: plan_views(snapshot),
        runtime_changed: false,
        files_written: Vec::new(),
        superseded_views: Vec::new(),
        program: plan.program.clone(),
    })
}

/// Sync from `core/app.up` and write views and generated files.
pub fn sync(root: &Path) -> Result<SyncReport, Refusal> {
    sync_with(root, InputKind::AppUp, true)
}

/// The input kind for a `--from` path, refused when it is outside the app.
fn input_kind(input: &str) -> Result<InputKind, Refusal> {
    let relative = normalize_input(input)?;
    if relative == CANONICAL_REL {
        Ok(InputKind::AppUp)
    } else if view_language(&relative).is_some() {
        Ok(InputKind::View(relative))
    } else {
        Err(Refusal::new(
            format!(
                "{relative} is not a core input; use core/app.up or a .rb/.py/.rs view under core/views/"
            ),
            relative,
            None,
        )
        .with_hint("Use core/app.up or a .rb/.py/.rs view directly under core/views/."))
    }
}

/// Accept one input (`core/app.up` or a view path relative to the app root)
/// as the source and write canonical UP, views and generated files.
pub fn sync_from(root: &Path, input: &str) -> Result<SyncReport, Refusal> {
    let kind = input_kind(input)?;
    sync_with(root, kind, true)
}

/// Check that `core/app.up`, every view, `src/generated_core.rs` and the
/// `iron:core` block in `src/routes.rs` match the canonical tree. Writes
/// nothing.
pub fn check(root: &Path) -> Result<SyncReport, Refusal> {
    sync_with(root, InputKind::AppUp, false)
}

enum SnapshotError {
    HashMismatch(String),
    Invalid(ParseError),
    NotCanonical,
}

/// Check that `text` is a canonical, valid UP snapshot for `revision`.
/// Hash, parse, validation and canonical-print checks live here so history
/// listing, restore and state loading agree on what a usable snapshot is.
fn check_snapshot(text: &str, revision: &str) -> Result<Program, SnapshotError> {
    let actual = revision_of(text);
    if actual != revision {
        return Err(SnapshotError::HashMismatch(actual));
    }
    let program = iron_up::parse(Language::Up, text).map_err(SnapshotError::Invalid)?;
    program.validate().map_err(SnapshotError::Invalid)?;
    let printed = iron_up::up::print(&program).map_err(SnapshotError::Invalid)?;
    if printed != text {
        return Err(SnapshotError::NotCanonical);
    }
    Ok(program)
}

fn snapshot_is_valid(text: &str, revision: &str) -> bool {
    check_snapshot(text, revision).is_ok()
}

/// The revision ids whose snapshot files are kept under `.iron/core-history/`.
fn kept_revisions(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root.join(HISTORY_REL)) else {
        return Vec::new();
    };
    let mut revisions = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(revision) = name.strip_suffix(".up") else {
            continue;
        };
        let matches = std::fs::read_to_string(&path)
            .map(|text| snapshot_is_valid(&text, revision))
            .unwrap_or(false);
        if matches {
            revisions.push(revision.to_string());
        }
    }
    revisions.sort();
    revisions
}

/// Put an earlier synced tree back on disk from its snapshot under
/// `.iron/core-history/<revision>.up`. Reuses the sync plan and write path;
/// store records are never touched, and nothing is written when the disk
/// already matches the snapshot.
///
/// The snapshot bytes must hash to the requested revision and be canonical
/// UP. A missing snapshot, a mismatched hash or a snapshot that does not
/// parse is refused before any file is written.
pub fn restore(root: &Path, revision: &str) -> Result<SyncReport, Refusal> {
    if let Some(info) = graduated(root) {
        return Err(graduated_refusal(&info));
    }
    let history_rel = format!("{HISTORY_REL}/{revision}.up");
    let well_formed = revision.len() == 12
        && revision
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
    if !well_formed {
        return Err(Refusal::new(
            format!("`{revision}` is not a 12-hex core revision"),
            history_rel,
            None,
        )
        .with_hint(
            "Pass a revision listed by `get_core_state` history, for example 13a449ecf83c.",
        ));
    }
    let snapshot = snapshot(root);
    if !snapshot.present {
        return Err(missing_core_refusal());
    }
    let text = match std::fs::read_to_string(history_file(root, revision)) {
        Ok(text) => text,
        Err(_) => {
            let kept = kept_revisions(root);
            let (message, hint) = if kept.is_empty() {
                (
                    format!("unknown core revision {revision}; no core revisions are kept yet"),
                    "Run `iron dev` and accept a core edit to record a revision.".to_string(),
                )
            } else {
                (
                    format!(
                        "unknown core revision {revision}; kept revisions: {}",
                        kept.join(", ")
                    ),
                    format!(
                        "Run `iron core restore <revision>` with one of the kept revisions: {}.",
                        kept.join(", ")
                    ),
                )
            };
            return Err(Refusal::new(message, history_rel, None).with_hint(hint));
        }
    };
    const CORRUPT_HINT: &str = "Delete the corrupt snapshot or pick another kept revision.";
    let program = match check_snapshot(&text, revision) {
        Ok(program) => program,
        Err(SnapshotError::HashMismatch(actual)) => {
            return Err(Refusal::new(
                format!("snapshot for {revision} hashes to {actual}; refusing to restore"),
                history_rel,
                None,
            )
            .with_hint(CORRUPT_HINT));
        }
        Err(SnapshotError::Invalid(error)) => {
            return Err(
                Refusal::new(error.message(), &history_rel, error.line()).with_hint(CORRUPT_HINT)
            );
        }
        Err(SnapshotError::NotCanonical) => {
            return Err(Refusal::new(
                format!("snapshot for {revision} is not canonical UP; refusing to restore"),
                history_rel,
                None,
            )
            .with_hint(CORRUPT_HINT));
        }
    };
    let plan = plan_from_program(root, &snapshot, program, text, history_rel)?;
    write_plan(root, &snapshot, plan, Vec::new())
}

/// What a dry run would change. Writes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DryRunReport {
    pub revision: String,
    pub sha256: String,
    pub source: String,
    pub runtime_changed: bool,
    /// Files whose bytes a sync would change, in sync write order.
    pub files_changed: Vec<String>,
    pub program: Program,
}

/// Report the files a sync would write and the revision, without writing.
pub fn dry_run(root: &Path, from: Option<&str>) -> Result<DryRunReport, Refusal> {
    if let Some(info) = graduated(root) {
        return Err(graduated_refusal(&info));
    }
    let kind = match from {
        Some(input) => input_kind(input)?,
        None => InputKind::AppUp,
    };
    let snapshot = snapshot(root);
    if !snapshot.present {
        return Err(missing_core_refusal());
    }
    let plan = build_plan(root, &snapshot, &kind)?;
    let (files_changed, runtime_changed) = plan_changes(root, &plan);
    Ok(DryRunReport {
        revision: revision_of(&plan.app_up_text),
        sha256: sha256_hex(&plan.app_up_text),
        source: plan.source,
        runtime_changed,
        files_changed,
        program: plan.program,
    })
}

/// The result of previewing one candidate source. Writes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewReport {
    pub program: Program,
    pub revision: String,
    pub sha256: String,
    pub runtime_changed: bool,
    pub files_changed: Vec<String>,
}

/// Preview a candidate edit in any of the four forms against the app under
/// `root`, without writing anything. Parse and validation errors come back as
/// refusals with the candidate file label (`candidate.<ext>`).
pub fn preview_source(
    root: &Path,
    language: Language,
    source: &str,
) -> Result<PreviewReport, Refusal> {
    if let Some(info) = graduated(root) {
        return Err(graduated_refusal(&info));
    }
    let label = format!("candidate.{}", language.extension());
    let snapshot = snapshot(root);
    if !snapshot.present {
        return Err(missing_core_refusal());
    }
    if let Some(problem) = other_problem(&snapshot) {
        return Err(problem);
    }
    let program =
        iron_up::parse(language, source).map_err(|error| Refusal::from_parse(&error, &label))?;
    program
        .validate()
        .map_err(|error| Refusal::from_parse(&error, &label))?;
    let app_up_text =
        iron_up::up::print(&program).map_err(|error| Refusal::from_parse(&error, &label))?;
    // The same plan builder, comparison and ordering as sync, so a preview
    // lists exactly the files `iron core sync --dry-run` lists.
    let plan = plan_from_program(root, &snapshot, program, app_up_text, label)?;
    let (files_changed, runtime_changed) = plan_changes(root, &plan);
    Ok(PreviewReport {
        revision: revision_of(&plan.app_up_text),
        sha256: sha256_hex(&plan.app_up_text),
        runtime_changed,
        files_changed,
        program: plan.program,
    })
}

fn normalize_input(input: &str) -> Result<String, Refusal> {
    let raw = input.replace('\\', "/");
    let raw = raw.trim();
    let raw = raw.strip_prefix("./").unwrap_or(raw);
    if raw == CANONICAL_REL || raw.starts_with("core/views/") {
        Ok(raw.to_string())
    } else {
        Err(Refusal::new(
            format!(
                "`{input}` is not a path inside the app; use core/app.up or core/views/<name>.rb (and so on)"
            ),
            input,
            None,
        )
        .with_hint("Use core/app.up or a view path like core/views/blog.rb."))
    }
}

fn sync_with(root: &Path, input: InputKind, write: bool) -> Result<SyncReport, Refusal> {
    if let Some(info) = graduated(root) {
        return Err(graduated_refusal(&info));
    }
    let snapshot = snapshot(root);
    if !snapshot.present {
        return Err(missing_core_refusal());
    }
    let plan = build_plan(root, &snapshot, &input)?;
    if write {
        write_plan(root, &snapshot, plan, Vec::new())
    } else {
        check_plan(root, &snapshot, &plan)
    }
}

/// The startup sync for `iron dev`.
///
/// Returns `None` when the app has no `core/` folder. A view that differs
/// from the tree in `core/app.up` is refused; generated files that are stale
/// are rewritten from `core/app.up`.
pub fn startup(root: &Path) -> Option<Result<SyncReport, Refusal>> {
    if graduated(root).is_some() {
        return None;
    }
    let snapshot = snapshot(root);
    if !snapshot.present {
        return None;
    }
    let result = (|| {
        if let Some(problem) = other_problem(&snapshot) {
            return Err(problem);
        }
        let Some(app_up) = snapshot.app_up.as_deref() else {
            return Err(missing_app_up_refusal());
        };
        let program = iron_up::parse(Language::Up, app_up)
            .map_err(|error| Refusal::from_parse(&error, CANONICAL_REL))?;
        for (path, text) in &snapshot.views {
            let Some(language) = view_language(path) else {
                continue;
            };
            let printed = iron_up::print(&program, language)
                .map_err(|error| Refusal::from_parse(&error, path))?;
            if &printed != text {
                return Err(Refusal::new(
                    format!(
                        "{path} does not match core/app.up; run `iron core sync --from {path}` to accept it, or `iron core sync` to restore it"
                    ),
                    path.clone(),
                    None,
                )
                .with_hint(format!(
                    "Run `iron core sync --from {path}` to accept the view, or `iron core sync` to restore it."
                )));
            }
        }
        let plan = build_plan(root, &snapshot, &InputKind::AppUp)?;
        write_plan(root, &snapshot, plan, Vec::new())
    })();
    Some(result)
}

/// Apply one `core/` change in `iron dev` using the old and new snapshots.
///
/// The rules are in the module documentation. The caller keeps the snapshot
/// returned by [`snapshot`] after this call.
pub fn apply_change(root: &Path, old: &Snapshot, new: &Snapshot) -> CoreChange {
    if graduated(root).is_some() {
        return CoreChange::Noop;
    }
    if !new.present {
        return CoreChange::Refused(
            Refusal::new(
                "the core/ folder is missing; restore it to keep the app serving",
                "core",
                None,
            )
            .with_hint("Restore core/, or run `iron new --core <name>` in a new folder for a fresh core app."),
        );
    }
    if let Some(problem) = other_problem(new) {
        return CoreChange::Refused(problem);
    }
    let app_up_changed = old.app_up != new.app_up;
    let views_changed = changed_views(old, new);
    let unreadable_changed = old.unreadable != new.unreadable;
    if !app_up_changed && views_changed.is_empty() && !unreadable_changed {
        return CoreChange::Noop;
    }
    let mut superseded_views = Vec::new();
    let input = if app_up_changed {
        // core/app.up wins over view edits in the same scan; the changed
        // views are rebuilt from it and named in the report.
        superseded_views = views_changed.clone();
        InputKind::AppUp
    } else {
        let removed: Vec<&String> = views_changed
            .iter()
            .filter(|path| !new.views.contains_key(*path))
            .collect();
        if let Some(path) = removed.first() {
            return CoreChange::Refused(
                Refusal::new(
                    format!("{path} is missing; restore the view, or edit core/app.up to carry on without it"),
                    (*path).clone(),
                    None,
                )
                .with_hint("Restore the view, or edit core/app.up to carry on without it."),
            );
        }
        if views_changed.len() > 1 {
            return CoreChange::Refused(
                Refusal::new(
                    format!(
                        "more than one core view changed in one scan ({}); edit one file at a time",
                        views_changed.join(", ")
                    ),
                    views_changed[0].clone(),
                    None,
                )
                .with_hint(format!("Edit one file at a time. {HINT_VIEW_EDIT}")),
            );
        }
        match views_changed.first() {
            Some(path) => InputKind::View(path.clone()),
            None => return CoreChange::Noop,
        }
    };
    match build_plan(root, new, &input) {
        Ok(plan) => match write_plan(root, new, plan, superseded_views) {
            Ok(report) => CoreChange::Synced(Box::new(report)),
            Err(refusal) => CoreChange::Refused(refusal),
        },
        Err(refusal) => CoreChange::Refused(refusal),
    }
}

fn condition_json(controller: &str, action: &str, condition: &Condition) -> Value {
    let value = match &condition.value {
        Literal::Integer(number) => json!(number),
        Literal::String(text) => json!(text),
        Literal::Bool(flag) => json!(flag),
    };
    json!({
        "id": format!("condition.{controller}.{action}"),
        "field": condition.field,
        "op": "==",
        "value": value,
        "reject": {
            "status": condition.reject_status,
            "message": condition.reject_message,
        },
    })
}

/// The concept tree that `get_core_state` returns. The ids are stable:
/// `field.<Model>.<field>`, `validation.<Model>.<field>.<rule>` in declared
/// order, `route.<segment>`, `condition.<Controller>.destroy` and
/// `condition.<Controller>.update`.
pub fn concepts_json(program: &Program) -> Value {
    let mut models = Vec::new();
    let mut resources = Vec::new();
    let mut controllers = Vec::new();
    for unit in &program.units {
        let model = &unit.model;
        let fields: Vec<Value> = model
            .fields
            .iter()
            .map(|field| {
                json!({
                    "id": format!("field.{}.{}", model.name, field.name),
                    "name": field.name,
                    "type": field.ty.up_name(),
                })
            })
            .collect();
        let validation: Vec<Value> = model
            .validation
            .iter()
            .map(|validation| match &validation.rule {
                iron_up::ValidationRule::Presence => json!({
                    "id": format!("validation.{}.{}.presence", model.name, validation.field),
                    "field": validation.field,
                    "rule": "presence",
                    "message": validation.message,
                }),
                iron_up::ValidationRule::Length { min, max } => json!({
                    "id": format!("validation.{}.{}.length", model.name, validation.field),
                    "field": validation.field,
                    "rule": "length",
                    "min": min,
                    "max": max,
                    "message": validation.message,
                }),
                iron_up::ValidationRule::Unique => json!({
                    "id": format!("validation.{}.{}.unique", model.name, validation.field),
                    "field": validation.field,
                    "rule": "unique",
                    "message": validation.message,
                }),
                iron_up::ValidationRule::Range { min, max } => json!({
                    "id": format!("validation.{}.{}.range", model.name, validation.field),
                    "field": validation.field,
                    "rule": "range",
                    "min": min,
                    "max": max,
                    "message": validation.message,
                }),
            })
            .collect();
        let belongs_to = model.belongs_to.as_ref().map(|relation| {
            json!({
                "model": relation.model,
                "field": relation.field,
                "on_delete": match relation.on_delete {
                    iron_up::DeleteRule::Cascade => "cascade",
                    iron_up::DeleteRule::Restrict => "restrict",
                },
            })
        });
        models.push(json!({
            "model": model.name,
            "fields": fields,
            "validation": validation,
            "filters": model.filters,
            "sorts": model.sorts,
            "has_many": model.has_many,
            "belongs_to": belongs_to,
        }));
        let mut actions = vec!["index", "show", "create", "update", "destroy"];
        if unit.controller.html {
            actions.push("new");
            actions.push("edit");
        }
        resources.push(json!({
            "id": format!("route.{}", unit.resource.segment),
            "segment": unit.resource.segment,
            "path": format!("/{}", unit.resource.segment),
            "controller": unit.controller.name,
            "model": model.name,
            "actions": actions,
        }));
        let mut conditions = Vec::new();
        for action in &unit.controller.actions {
            match &action.kind {
                ActionKind::Update(Some(condition)) => {
                    conditions.push(condition_json(&unit.controller.name, "update", condition));
                }
                ActionKind::Destroy(condition) => {
                    conditions.push(condition_json(&unit.controller.name, "destroy", condition));
                }
                _ => {}
            }
        }
        controllers.push(json!({
            "controller": unit.controller.name,
            "model": model.name,
            "actions": actions,
            "respond_html": unit.controller.html,
            "conditions": conditions,
        }));
    }
    json!({
        "models": models,
        "resources": resources,
        "controllers": controllers,
    })
}

/// The model names and resource paths listed on sync and restore lines.
fn unit_summary(program: &Program) -> (String, String) {
    let models: Vec<&str> = program
        .units
        .iter()
        .map(|unit| unit.model.name.as_str())
        .collect();
    let resources: Vec<String> = program
        .units
        .iter()
        .map(|unit| format!("/{}", unit.resource.segment))
        .collect();
    (models.join(", "), resources.join(", "))
}

fn sync_line(report: &SyncReport) -> String {
    let (models, resources) = unit_summary(&report.program);
    format!(
        "ok: models {}; resources {}; five actions each; revision {}",
        models, resources, report.revision
    )
}

/// `iron core sync [--from VIEW] [--check] [--dry-run]` in `root`.
pub fn run_cli(root: &Path, from: Option<&str>, check_only: bool, dry: bool) -> Result<u8, String> {
    if dry {
        return match dry_run(root, from) {
            Ok(report) => {
                if report.files_changed.is_empty() {
                    println!("ok: dry run, up to date; revision {}", report.revision);
                } else {
                    println!(
                        "ok: dry run, {} file(s) would change: {}; revision {}",
                        report.files_changed.len(),
                        report.files_changed.join(", "),
                        report.revision
                    );
                }
                Ok(0)
            }
            Err(refusal) => Err(refusal.display()),
        };
    }
    let result = if check_only {
        check(root)
    } else if let Some(view) = from {
        sync_from(root, view)
    } else {
        sync(root)
    };
    match result {
        Ok(report) => {
            println!("{}", sync_line(&report));
            Ok(0)
        }
        Err(refusal) => Err(refusal.display()),
    }
}

/// `iron core restore <revision>` in `root`.
pub fn run_restore_cli(root: &Path, revision: &str) -> Result<u8, String> {
    match restore(root, revision) {
        Ok(report) => {
            if report.files_written.is_empty() {
                println!("ok: already at revision {}", report.revision);
            } else {
                let (models, resources) = unit_summary(&report.program);
                println!(
                    "ok: restored {}; models {}; resources {}; five actions each",
                    report.revision, models, resources
                );
            }
            Ok(0)
        }
        Err(refusal) => Err(refusal.display()),
    }
}

/// `iron core graduate` in `root`.
pub fn run_graduate_cli(root: &Path) -> Result<u8, String> {
    match graduate(root) {
        Ok(info) => {
            println!(
                "ok: graduated {}; {} is hand-written; core/app.up is archived (revision {})",
                info.resources.join(", "),
                info.controller_file,
                info.revision
            );
            Ok(0)
        }
        Err(refusal) => Err(refusal.display()),
    }
}

/// Read and validate `core/app.up` for read-only commands.
pub fn load_canonical(root: &Path) -> Result<Program, Refusal> {
    let snapshot = snapshot(root);
    if !snapshot.present {
        return Err(missing_core_refusal());
    }
    if let Some(problem) = other_problem(&snapshot) {
        return Err(problem);
    }
    let text = snapshot.app_up.ok_or_else(missing_app_up_refusal)?;
    iron_up::parse(Language::Up, &text).map_err(|error| Refusal::from_parse(&error, CANONICAL_REL))
}

/// `iron core openapi` in `root`: print the OpenAPI 3.1 document.
pub fn run_openapi_cli(root: &Path) -> Result<u8, String> {
    let program = load_canonical(root).map_err(|refusal| refusal.display())?;
    let text = iron_up::openapi::to_string_pretty(&program).map_err(|error| error.to_string())?;
    print!("{text}");
    Ok(0)
}

/// `iron core script` in `root`: print the behavior script as JSON steps.
pub fn run_script_cli(root: &Path) -> Result<u8, String> {
    let program = load_canonical(root).map_err(|refusal| refusal.display())?;
    let text = iron_up::compiled::behavior_json(&program).map_err(|error| error.to_string())?;
    println!("{text}");
    Ok(0)
}
