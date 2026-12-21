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
//!   and names the line when the parser knows it. A refusal before the write
//!   step writes nothing; if the disk fails part-way through writing, files
//!   written earlier in that sync stay changed and the refusal names the file
//!   that failed.
//! * While `iron dev` runs, an edit to `core/app.up` wins over a view edit in
//!   the same scan. An edit to one view is used as the input. Two changed
//!   views are refused. Unknown files under `core/` are refused.
//! * At startup, a view that differs from the tree in `core/app.up` is refused
//!   with the two ways to resolve it: `iron core sync --from <view>` accepts
//!   the view, `iron core sync` restores it from `core/app.up`.
//! * A view is regenerated only when its bytes differ, and the runtime is
//!   rebuilt only when `src/generated_core.rs` or the `src/routes.rs` block
//!   changes.

pub mod state;
#[cfg(test)]
mod tests;

pub use state::CoreState;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use iron_up::iron::{emit_iron, emit_routes_block, ROUTES_BEGIN_MARKER, ROUTES_END_MARKER};
use iron_up::{ActionKind, Language, Literal, ParseError, Program};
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

/// A refused core edit. `message` starts with `Rust-only: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub message: String,
    pub file: String,
    pub line: Option<usize>,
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
        }
    }

    fn from_parse(error: &ParseError, file: &str) -> Self {
        Self {
            message: error.message().to_string(),
            file: file.to_string(),
            line: error.line(),
        }
    }

    /// The one-line refusal for `get_errors` and terminal output.
    pub fn display(&self) -> String {
        match self.line {
            Some(line) => format!("{} ({}:{line})", self.message, self.file),
            None => format!("{} ({})", self.message, self.file),
        }
    }
}

/// What one sync did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncReport {
    /// First 12 hex characters of the SHA-256 of the canonical UP bytes.
    pub revision: String,
    /// The full SHA-256 of the canonical UP bytes.
    pub sha256: String,
    /// The input file that produced this tree.
    pub source: String,
    /// The view files that were compared or written, with their language.
    pub views: Vec<(String, String)>,
    /// True when the generated Rust or the `iron:core` block changed.
    pub runtime_changed: bool,
    /// Files whose bytes changed on disk during this sync.
    pub files_written: Vec<String>,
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
        return Some(Refusal::new(
            format!(
                "{path} is not a core file; core/ holds core/app.up and views directly under core/views/ (.rb, .py or .rs)"
            ),
            path.clone(),
            None,
        ));
    }
    if let Some(path) = snapshot.unreadable.first() {
        return Some(Refusal::new(
            format!("{path} is not UTF-8 text"),
            path.clone(),
            None,
        ));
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

fn build_plan(root: &Path, snapshot: &Snapshot, input: &InputKind) -> Result<Plan, Refusal> {
    if let Some(problem) = other_problem(snapshot) {
        return Err(problem);
    }
    let (source, language, text) = match input {
        InputKind::AppUp => {
            let text = snapshot.app_up.clone().ok_or_else(|| {
                Refusal::new(
                    "core/app.up is missing; write the canonical app or run `iron core sync --from <view>`",
                    CANONICAL_REL,
                    None,
                )
            })?;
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
            })?;
            let text = snapshot.views.get(path).cloned().ok_or_else(|| {
                Refusal::new(
                    format!(
                        "{path} is missing; restore it, or run `iron core sync` to use core/app.up"
                    ),
                    path.clone(),
                    None,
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
    let routes_current = std::fs::read_to_string(root.join(ROUTES_REL)).map_err(|_| {
        Refusal::new(
            "src/routes.rs is missing; add a `// iron:core begin` / `// iron:core end` block and run `iron core sync`",
            ROUTES_REL,
            None,
        )
    })?;
    let routes_text = replace_routes_block(&routes_current, &block)
        .map_err(|detail| Refusal::new(detail, ROUTES_REL, None))?;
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
fn write_plan(root: &Path, snapshot: &Snapshot, plan: Plan) -> Result<SyncReport, Refusal> {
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
        source: plan.source,
        views: plan_views(snapshot),
        runtime_changed: generated_written || routes_written,
        files_written,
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

/// Check a plan against the files on disk without writing anything.
fn check_plan(root: &Path, snapshot: &Snapshot, plan: &Plan) -> Result<SyncReport, Refusal> {
    let disk = |relative: &str| std::fs::read_to_string(root.join(relative)).ok();
    if disk(CANONICAL_REL).as_deref() != Some(plan.app_up_text.as_str()) {
        return Err(Refusal::new(
            "core/app.up is out of date with the core tree; run `iron core sync`",
            CANONICAL_REL,
            None,
        ));
    }
    for (relative, text) in &plan.view_texts {
        if disk(relative).as_deref() != Some(text.as_str()) {
            return Err(Refusal::new(
                format!(
                    "{relative} does not match core/app.up; run `iron core sync --from {relative}` to accept it, or `iron core sync` to restore it"
                ),
                relative,
                None,
            ));
        }
    }
    if disk(GENERATED_REL).as_deref() != Some(plan.generated_text.as_str()) {
        return Err(Refusal::new(
            "src/generated_core.rs is out of date with core/app.up; run `iron core sync`",
            GENERATED_REL,
            None,
        ));
    }
    if disk(ROUTES_REL).as_deref() != Some(plan.routes_text.as_str()) {
        return Err(Refusal::new(
            "the `iron:core` block in src/routes.rs is out of date with core/app.up; run `iron core sync`",
            ROUTES_REL,
            None,
        ));
    }
    let sha256 = sha256_hex(&plan.app_up_text);
    Ok(SyncReport {
        revision: revision_of(&plan.app_up_text),
        sha256,
        source: plan.source.clone(),
        views: plan_views(snapshot),
        runtime_changed: false,
        files_written: Vec::new(),
        program: plan.program.clone(),
    })
}

/// Sync from `core/app.up` and write views and generated files.
pub fn sync(root: &Path) -> Result<SyncReport, Refusal> {
    sync_with(root, InputKind::AppUp, true)
}

/// Accept one input (`core/app.up` or a view path relative to the app root)
/// as the source and write canonical UP, views and generated files.
pub fn sync_from(root: &Path, input: &str) -> Result<SyncReport, Refusal> {
    let relative = normalize_input(input)?;
    let kind = if relative == CANONICAL_REL {
        InputKind::AppUp
    } else if view_language(&relative).is_some() {
        InputKind::View(relative)
    } else {
        return Err(Refusal::new(
            format!(
                "{relative} is not a core input; use core/app.up or a .rb/.py/.rs view under core/views/"
            ),
            relative,
            None,
        ));
    };
    sync_with(root, kind, true)
}

/// Check that `core/app.up`, every view, `src/generated_core.rs` and the
/// `iron:core` block in `src/routes.rs` match the canonical tree. Writes
/// nothing.
pub fn check(root: &Path) -> Result<SyncReport, Refusal> {
    sync_with(root, InputKind::AppUp, false)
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
        ))
    }
}

fn sync_with(root: &Path, input: InputKind, write: bool) -> Result<SyncReport, Refusal> {
    let snapshot = snapshot(root);
    if !snapshot.present {
        return Err(Refusal::new(
            "no core/ folder here; run this inside an app that uses Iron core",
            "core",
            None,
        ));
    }
    let plan = build_plan(root, &snapshot, &input)?;
    if write {
        write_plan(root, &snapshot, plan)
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
    let snapshot = snapshot(root);
    if !snapshot.present {
        return None;
    }
    let result = (|| {
        if let Some(problem) = other_problem(&snapshot) {
            return Err(problem);
        }
        let Some(app_up) = snapshot.app_up.as_deref() else {
            return Err(Refusal::new(
                "core/app.up is missing; write the canonical app or run `iron core sync --from <view>`",
                CANONICAL_REL,
                None,
            ));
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
                ));
            }
        }
        let plan = build_plan(root, &snapshot, &InputKind::AppUp)?;
        write_plan(root, &snapshot, plan)
    })();
    Some(result)
}

/// Apply one `core/` change in `iron dev` using the old and new snapshots.
///
/// The rules are in the module documentation. The caller keeps the snapshot
/// returned by [`snapshot`] after this call.
pub fn apply_change(root: &Path, old: &Snapshot, new: &Snapshot) -> CoreChange {
    if !new.present {
        return CoreChange::Refused(Refusal::new(
            "the core/ folder is missing; restore it to keep the app serving",
            "core",
            None,
        ));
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
    let input = if app_up_changed {
        InputKind::AppUp
    } else {
        let removed: Vec<&String> = views_changed
            .iter()
            .filter(|path| !new.views.contains_key(*path))
            .collect();
        if let Some(path) = removed.first() {
            return CoreChange::Refused(Refusal::new(
                format!("{path} is missing; restore the view, or edit core/app.up to carry on without it"),
                (*path).clone(),
                None,
            ));
        }
        if views_changed.len() > 1 {
            return CoreChange::Refused(Refusal::new(
                format!(
                    "more than one core view changed in one scan ({}); edit one file at a time",
                    views_changed.join(", ")
                ),
                views_changed[0].clone(),
                None,
            ));
        }
        match views_changed.first() {
            Some(path) => InputKind::View(path.clone()),
            None => return CoreChange::Noop,
        }
    };
    match build_plan(root, new, &input) {
        Ok(plan) => match write_plan(root, new, plan) {
            Ok(report) => CoreChange::Synced(Box::new(report)),
            Err(refusal) => CoreChange::Refused(refusal),
        },
        Err(refusal) => CoreChange::Refused(refusal),
    }
}

/// The concept tree that `get_core_state` returns. The ids are stable:
/// `field.<Model>.<field>`, `validation.<Model>.<field>.presence`,
/// `route.<segment>`, and `condition.<Controller>.destroy`.
pub fn concepts_json(program: &Program) -> Value {
    let model = &program.model;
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
    let validation = json!({
        "id": format!("validation.{}.{}.presence", model.name, model.validation.field),
        "field": model.validation.field,
        "rule": "presence",
    });
    let resource = json!({
        "id": format!("route.{}", program.resource.segment),
        "segment": program.resource.segment,
        "path": format!("/{}", program.resource.segment),
    });
    let condition = program
        .controller
        .actions
        .iter()
        .find_map(|action| match &action.kind {
            ActionKind::Destroy(condition) => Some(condition),
            _ => None,
        })
        .map(|condition| {
            let value = match &condition.value {
                Literal::Integer(number) => json!(number),
                Literal::String(text) => json!(text),
                Literal::Bool(flag) => json!(flag),
            };
            json!({
                "id": format!("condition.{}.destroy", program.controller.name),
                "field": condition.field,
                "op": "==",
                "value": value,
                "reject": {
                    "status": condition.reject_status,
                    "message": condition.reject_message,
                },
            })
        });
    json!({
        "model": model.name,
        "fields": fields,
        "validation": validation,
        "resource": resource,
        "controller": program.controller.name,
        "actions": ["index", "show", "create", "update", "destroy"],
        "condition": condition,
    })
}

/// `iron core sync [--from VIEW] [--check]` in `root`.
pub fn run_cli(root: &Path, from: Option<&str>, check_only: bool) -> Result<u8, String> {
    let result = if check_only {
        check(root)
    } else if let Some(view) = from {
        sync_from(root, view)
    } else {
        sync(root)
    };
    match result {
        Ok(report) => {
            println!(
                "ok: model {}, resource /{}, 5 actions; revision {}",
                report.program.model.name, report.program.resource.segment, report.revision
            );
            Ok(0)
        }
        Err(refusal) => Err(refusal.display()),
    }
}
