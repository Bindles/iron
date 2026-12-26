//! `iron doctor`: report the state of a development application.
//!
//! `rails doctor`-style checks that answer "why is my app not working?" before
//! the first request: the project layout, the port the app would bind, the
//! resolved database, the migrations, the dev reload inputs and the batteries
//! declared in `Cargo.toml`.
//!
//! The checks are read-only. Environment values resolve the same way `iron
//! dev` resolves them: a non-empty parent variable wins over `.env`, and the
//! small dotenv parser matches the one in [`crate::dev`]. Each check prints
//! one plain-ASCII line tagged `[ok]`, `[warn]` or `[fail]`. The command exits
//! non-zero only when a `[fail]` line is printed.

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};

use iron::orm::migrations::MIGRATIONS_TABLE;
use iron::orm::{Database, Query};

/// The tag in front of one check line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    Ok,
    Warn,
    Fail,
}

impl Tag {
    fn label(self) -> &'static str {
        match self {
            Tag::Ok => "ok",
            Tag::Warn => "warn",
            Tag::Fail => "fail",
        }
    }
}

/// The result of one doctor run: ordered check lines and their counts.
#[derive(Debug, Default)]
pub struct Report {
    lines: Vec<(Tag, String)>,
    ok: usize,
    warn: usize,
    fail: usize,
}

impl Report {
    fn push(&mut self, tag: Tag, line: String) {
        match tag {
            Tag::Ok => self.ok += 1,
            Tag::Warn => self.warn += 1,
            Tag::Fail => self.fail += 1,
        }
        self.lines.push((tag, line));
    }

    /// The full checklist, one line per check plus a one-line summary.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for (tag, line) in &self.lines {
            out.push('[');
            out.push_str(tag.label());
            out.push_str("] ");
            out.push_str(line);
            out.push('\n');
        }
        out.push_str(&format!(
            "doctor: {} ok, {} warn, {} fail\n",
            self.ok, self.warn, self.fail
        ));
        out
    }

    /// Zero unless at least one check failed.
    pub fn exit_code(&self) -> u8 {
        if self.fail > 0 {
            1
        } else {
            0
        }
    }
}

/// Run `iron doctor` in the current directory.
///
/// With `json` set and at least one failed check, the human report is replaced
/// by an error so the CLI prints the JSON error envelope on stdout.
pub fn run(json: bool) -> Result<u8, String> {
    let report = inspect(Path::new("."), |key| std::env::var(key).ok());
    if json && report.exit_code() != 0 {
        return Err(format!(
            "doctor found {} failed check(s); run `iron doctor` without --json for the full report",
            report.fail
        ));
    }
    print!("{}", report.render());
    Ok(report.exit_code())
}

/// Where a resolved database value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DbKind {
    Sqlite,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DatabaseSpec {
    kind: DbKind,
    /// The path as configured (relative to the application root, usually).
    path: String,
    /// Where the value came from, for the report line.
    origin: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DbResolution {
    Memory,
    Spec(DatabaseSpec),
    UnsupportedUrl { value: String, origin: String },
}

/// Read one value from the parent environment first, then `.env`.
///
/// A non-empty parent variable wins, matching `iron dev`'s proxy bind and
/// [`crate::dev`]'s child environment. Later `.env` lines win over earlier
/// ones, as they do when a dotenv loader sets variables in order.
fn resolve_value(
    env: &impl Fn(&str) -> Option<String>,
    dotenv: &[(String, String)],
    key: &str,
) -> Option<(String, &'static str)> {
    if let Some(value) = env(key) {
        if !value.is_empty() {
            return Some((value, "environment"));
        }
    }
    dotenv
        .iter()
        .rev()
        .find(|(name, value)| name == key && !value.is_empty())
        .map(|(_, value)| (value.clone(), ".env"))
}

fn database_spec(
    env: &impl Fn(&str) -> Option<String>,
    dotenv: &[(String, String)],
    root: &Path,
) -> DbResolution {
    if let Some((raw, source)) = resolve_value(env, dotenv, "IRON_DATABASE") {
        let trimmed = raw.trim();
        let origin = format!("IRON_DATABASE from {source}");
        if trimmed.contains("://") {
            return DbResolution::UnsupportedUrl {
                value: trimmed.to_string(),
                origin,
            };
        }
        // Match `Config::from_env` / `parse_database` in the framework:
        // `sqlite:<path>` is SQLite, `file:<path>` is JSON, any other
        // non-empty value is a JSON file path.
        if let Some(path) = trimmed.strip_prefix("sqlite:") {
            return DbResolution::Spec(DatabaseSpec {
                kind: DbKind::Sqlite,
                path: path.to_string(),
                origin,
            });
        }
        if let Some(path) = trimmed.strip_prefix("file:") {
            return DbResolution::Spec(DatabaseSpec {
                kind: DbKind::Json,
                path: path.to_string(),
                origin,
            });
        }
        return DbResolution::Spec(DatabaseSpec {
            kind: DbKind::Json,
            path: trimmed.to_string(),
            origin,
        });
    }
    if let Some(spec) = source_database(root) {
        return DbResolution::Spec(spec);
    }
    DbResolution::Memory
}

/// Look in the application source for a file database configured in code.
///
/// Generated applications call `Config::from_env(APP_NAME).with_database(...)`
/// and the reference application calls `with_sqlite_database(root().join(...))`.
/// The first string literal in the call is the path; `main.rs` and `lib.rs`
/// are checked before other files so a test fixture cannot shadow the real
/// configuration.
fn source_database(root: &Path) -> Option<DatabaseSpec> {
    let src = root.join("src");
    let main_rs = src.join("main.rs");
    let lib_rs = src.join("lib.rs");
    let mut candidates = Vec::new();
    for primary in [&main_rs, &lib_rs] {
        if primary.is_file() {
            candidates.push(primary.clone());
        }
    }
    let mut others = Vec::new();
    collect_rust_files(&src, &mut others);
    others.sort();
    for path in others {
        if path != main_rs && path != lib_rs {
            candidates.push(path);
        }
    }
    for path in candidates {
        let Ok(contents) = fs::read_to_string(&path) else {
            continue;
        };
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        for (marker, kind, call) in [
            (
                ".with_sqlite_database(",
                DbKind::Sqlite,
                "with_sqlite_database",
            ),
            (".with_database(", DbKind::Json, "with_database"),
        ] {
            let Some(position) = contents.find(marker) else {
                continue;
            };
            let after = &contents[position + marker.len()..];
            if let Some(literal) = first_string_literal(after) {
                return Some(DatabaseSpec {
                    kind,
                    path: literal,
                    origin: format!("{relative} {call}"),
                });
            }
        }
    }
    None
}

fn first_string_literal(text: &str) -> Option<String> {
    let start = text.find('"')?;
    let mut value = String::new();
    let mut characters = text[start + 1..].chars();
    while let Some(character) = characters.next() {
        match character {
            '"' => return Some(value),
            '\\' => {
                if let Some(next) = characters.next() {
                    value.push(next);
                }
            }
            other => value.push(other),
        }
    }
    None
}

fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(file_type) if file_type.is_dir() => collect_rust_files(&path, out),
            Ok(file_type)
                if file_type.is_file()
                    && path.extension().and_then(|value| value.to_str()) == Some("rs") =>
            {
                out.push(path);
            }
            _ => {}
        }
    }
}

fn resolved_path(root: &Path, configured: &str) -> PathBuf {
    let path = PathBuf::from(configured);
    if path.is_absolute() {
        path
    } else {
        root.join(path)
    }
}

/// Count the rows in `_iron_migrations` for an existing JSON file database.
///
/// SQLite is never opened: the framework adapter sets `journal_mode=WAL` when
/// it opens a database, and a diagnostic command must not change the
/// application's database file. JSON files are only read.
fn applied_migrations(kind: DbKind, resolved: &Path) -> Result<Option<usize>, String> {
    if matches!(kind, DbKind::Sqlite) {
        return Ok(None);
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("could not start runtime: {error}"))?;
    runtime.block_on(async {
        let database = Database::file(resolved).map_err(|error| format!("{error}"))?;
        let tables = database
            .tables()
            .await
            .map_err(|error| format!("{error}"))?;
        if !tables.iter().any(|table| table == MIGRATIONS_TABLE) {
            return Ok(Some(0));
        }
        let rows = database
            .adapter()
            .select(MIGRATIONS_TABLE, &Query::new())
            .await
            .map_err(|error| format!("{error}"))?;
        Ok(Some(rows.len()))
    })
}

/// Describe the source migrations without compiling the application.
fn migration_sources(root: &Path) -> (usize, String, Option<String>) {
    let directory = root.join("src/migrations");
    if directory.is_dir() {
        let mut count = 0usize;
        let mut mod_present = false;
        if let Ok(entries) = fs::read_dir(&directory) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if name == "mod.rs" {
                    mod_present = true;
                } else if name.ends_with(".rs") {
                    count += 1;
                }
            }
        }
        let noun = if count == 1 {
            "migration file"
        } else {
            "migration files"
        };
        let suffix = if mod_present { " (mod.rs present)" } else { "" };
        let issue = if mod_present {
            None
        } else {
            Some("src/migrations/mod.rs is missing".to_string())
        };
        return (
            count,
            format!("{count} {noun} in src/migrations{suffix}"),
            issue,
        );
    }
    let registry = root.join("src/migrations.rs");
    if registry.is_file() {
        return match fs::read_to_string(&registry) {
            Ok(contents) => {
                let count = contents.matches("Migration::new(").count();
                let noun = if count == 1 {
                    "migration"
                } else {
                    "migrations"
                };
                (
                    count,
                    format!("{count} {noun} registered in src/migrations.rs"),
                    None,
                )
            }
            Err(error) => (
                0,
                format!("src/migrations.rs is not readable ({error})"),
                Some("migration registry unreadable".to_string()),
            ),
        };
    }
    (
        0,
        "none (no src/migrations directory or src/migrations.rs)".to_string(),
        None,
    )
}

/// The `[package] name` from a manifest, without a TOML dependency.
///
/// Keep in sync with `package_name` in `dev.rs`.
fn package_name(manifest: &str) -> Option<String> {
    let mut in_package = false;
    for line in manifest.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some(rest) = line.strip_prefix("name") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .unwrap_or(value);
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

/// Parse `[dependencies]` entries into `(key, value-text)` pairs.
///
/// A small scanner rather than a TOML dependency: it understands the shapes a
/// generated manifest uses, including an inline table continued over several
/// lines. Comments are stripped before scanning.
fn dependency_entries(manifest: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let mut in_dependencies = false;
    let mut pending = String::new();
    for raw in manifest.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if pending.is_empty() && line.starts_with('[') && line.ends_with(']') {
            in_dependencies = line == "[dependencies]";
            continue;
        }
        if !in_dependencies {
            continue;
        }
        if !pending.is_empty() {
            pending.push(' ');
        }
        pending.push_str(line);
        if entry_complete(&pending) {
            let entry = std::mem::take(&mut pending);
            if let Some(pair) = split_entry(&entry) {
                entries.push(pair);
            }
        }
    }
    if !pending.is_empty() {
        if let Some(pair) = split_entry(&pending) {
            entries.push(pair);
        }
    }
    entries
}

fn entry_complete(entry: &str) -> bool {
    if !entry.contains('=') {
        return false;
    }
    let braces = entry.matches('{').count() as i32 - entry.matches('}').count() as i32;
    let brackets = entry.matches('[').count() as i32 - entry.matches(']').count() as i32;
    braces <= 0 && brackets <= 0
}

fn split_entry(entry: &str) -> Option<(String, String)> {
    let (key, value) = entry.split_once('=')?;
    let key = key.trim().trim_matches('"');
    // `dep.workspace = true` names the dependency before the dot.
    let key = key
        .split(|character: char| character == '.' || character.is_whitespace())
        .next()
        .unwrap_or("")
        .trim();
    if key.is_empty() {
        return None;
    }
    Some((key.to_string(), value.trim().to_string()))
}

/// `(default features enabled, explicit feature names)` for an `iron` entry.
fn iron_features(value: &str) -> (bool, Vec<String>) {
    let compact: String = value
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let defaults = !compact.contains("default-features=false");
    let mut features = Vec::new();
    if let Some(position) = compact.find("features=[") {
        let rest = &compact[position + "features=[".len()..];
        if let Some(end) = rest.find(']') {
            for part in rest[..end].split(',') {
                let name = part.trim_matches(|character| character == '"' || character == '\'');
                if !name.is_empty() {
                    features.push(name.to_string());
                }
            }
        }
    }
    (defaults, features)
}

/// A one-line description of the batteries declared in `Cargo.toml`.
///
/// Iron's batteries are either features on the `iron` dependency (`auth`,
/// `oauth`) or separate `iron-*` crates (`iron-mail`, `iron-jobs`). Driver
/// features such as `sqlite` are not batteries; they are only shown when no
/// battery is declared, so the line still explains what the manifest enables.
fn battery_summary(manifest: &str) -> String {
    let entries = dependency_entries(manifest);
    let mut parts: Vec<String> = Vec::new();
    let mut cli_crates: Vec<String> = Vec::new();
    let mut iron_seen = false;
    let mut iron_drivers: Vec<String> = Vec::new();
    for (key, value) in &entries {
        if key == "iron" {
            iron_seen = true;
            let (defaults, features) = iron_features(value);
            if (defaults || features.iter().any(|feature| feature == "auth"))
                && !parts.iter().any(|part| part == "auth (iron feature)")
            {
                parts.push("auth (iron feature)".to_string());
            }
            if features.iter().any(|feature| feature == "oauth") {
                parts.push("oauth (iron feature)".to_string());
            }
            iron_drivers = features;
        } else if key.starts_with("iron-") {
            cli_crates.push(key.clone());
        }
    }
    for name in cli_crates {
        parts.push(format!("{name} (crate)"));
    }
    if !parts.is_empty() {
        return parts.join(", ");
    }
    if !iron_seen {
        return "none declared (no iron dependency in Cargo.toml)".to_string();
    }
    let drivers: Vec<String> = iron_drivers
        .into_iter()
        .filter(|feature| feature != "auth" && feature != "oauth")
        .collect();
    if drivers.is_empty() {
        "none declared (no iron battery features enabled)".to_string()
    } else {
        format!("none declared (iron features: {})", drivers.join(", "))
    }
}

fn join_host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn count_files(dir: &Path, extension: &str) -> usize {
    let mut files = Vec::new();
    collect_rust_files(dir, &mut files);
    files
        .iter()
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some(extension))
        .count()
}

fn first_line(message: &str) -> &str {
    message.lines().next().unwrap_or(message)
}

/// Inspect `root` and return the checklist without printing it.
///
/// `env` is the parent-environment lookup; tests pass an explicit map so the
/// result does not depend on the machine running the tests.
pub fn inspect(root: &Path, env: impl Fn(&str) -> Option<String>) -> Report {
    let mut report = Report::default();
    let manifest_path = root.join("Cargo.toml");
    let manifest_text = fs::read_to_string(&manifest_path);
    let manifest_ok = manifest_text.is_ok();
    let package = manifest_text
        .as_ref()
        .ok()
        .and_then(|text| package_name(text));
    let has_main = root.join("src/main.rs").is_file();
    if manifest_ok && package.is_some() && has_main {
        report.push(
            Tag::Ok,
            format!(
                "project: package `{}` (Cargo.toml, src/main.rs)",
                package.as_deref().unwrap_or_default()
            ),
        );
    } else {
        match &manifest_text {
            Err(error) => report.push(
                Tag::Fail,
                format!(
                    "project: cannot read Cargo.toml ({error}); run `iron doctor` inside an iron application"
                ),
            ),
            Ok(_) if package.is_none() => report.push(
                Tag::Fail,
                "project: Cargo.toml has no [package] name; `iron dev` needs a binary package"
                    .to_string(),
            ),
            Ok(_) => {}
        }
        if !has_main {
            report.push(
                Tag::Fail,
                "project: src/main.rs not found; `iron dev` needs an application entry point"
                    .to_string(),
            );
        }
    }

    let dotenv = fs::read_to_string(root.join(".env"))
        .map(|contents| parse_env(&contents))
        .unwrap_or_default();

    // Port: the address the application (or the refresh proxy) would bind.
    let host = resolve_value(&env, &dotenv, "HOST")
        .filter(|(value, _)| !value.trim().is_empty())
        .unwrap_or_else(|| ("127.0.0.1".to_string(), "default"));
    let (port_raw, port_source) =
        resolve_value(&env, &dotenv, "PORT").unwrap_or_else(|| ("3000".to_string(), "default"));
    match port_raw.trim().parse::<u16>() {
        Ok(port) => {
            let bind = join_host_port(host.0.trim(), port);
            match TcpListener::bind(bind.as_str()) {
                Ok(listener) => {
                    drop(listener);
                    report.push(
                        Tag::Ok,
                        format!(
                            "port: {bind} is free (HOST {}, PORT {port_source})",
                            host.1
                        ),
                    );
                }
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => report.push(
                    Tag::Warn,
                    format!(
                        "port: {bind} is already in use (another server may be running) (HOST {}, PORT {port_source})",
                        host.1
                    ),
                ),
                Err(error) => report.push(
                    Tag::Fail,
                    format!(
                        "port: cannot bind {bind} ({error}) (HOST {}, PORT {port_source})",
                        host.1
                    ),
                ),
            }
        }
        Err(_) => report.push(
            Tag::Fail,
            format!(
                "port: PORT `{}` is not a number; set a port such as 3000 (PORT {port_source})",
                port_raw.trim()
            ),
        ),
    }

    // Database: resolve, then check the file without creating anything.
    let resolution = database_spec(&env, &dotenv, root);
    let mut database_file: Option<(DbKind, PathBuf)> = None;
    let mut database_missing = false;
    match &resolution {
        DbResolution::Memory => report.push(
            Tag::Ok,
            "database: in memory (IRON_DATABASE is not set and no file database call found in src/)"
                .to_string(),
        ),
        DbResolution::UnsupportedUrl { value, origin } => report.push(
            Tag::Warn,
            format!(
                "database: `{value}` is a URL with a scheme; {origin} is read only as sqlite:<path>, file:<path> or a JSON path, so it is not opened here"
            ),
        ),
        DbResolution::Spec(spec) => {
            let resolved = resolved_path(root, &spec.path);
            match spec.kind {
                DbKind::Sqlite => {
                    if resolved.is_file() {
                        match fs::metadata(&resolved) {
                            Ok(metadata) => {
                                let writable = fs::OpenOptions::new().write(true).open(&resolved).is_ok();
                                if writable {
                                    report.push(
                                        Tag::Ok,
                                        format!(
                                            "database: sqlite database {} exists ({} bytes) ({})",
                                            spec.path,
                                            metadata.len(),
                                            spec.origin
                                        ),
                                    );
                                } else {
                                    report.push(
                                        Tag::Warn,
                                        format!(
                                            "database: sqlite database {} exists ({} bytes) but is not writable ({})",
                                            spec.path,
                                            metadata.len(),
                                            spec.origin
                                        ),
                                    );
                                }
                            }
                            Err(error) => report.push(
                                Tag::Fail,
                                format!(
                                    "database: cannot read sqlite database {} ({error}) ({})",
                                    spec.path, spec.origin
                                ),
                            ),
                        }
                        database_file = Some((DbKind::Sqlite, resolved));
                    } else {
                        database_missing = true;
                        report.push(
                            Tag::Warn,
                            format!(
                                "database: sqlite database {} does not exist yet (created by `iron db:migrate` or the first run) ({})",
                                spec.path, spec.origin
                            ),
                        );
                    }
                }
                DbKind::Json => {
                    if resolved.is_file() {
                        match fs::read_to_string(&resolved) {
                            Ok(contents) => match serde_json::from_str::<serde_json::Value>(&contents) {
                                Ok(_) => report.push(
                                    Tag::Ok,
                                    format!(
                                        "database: json database {} exists ({} bytes) ({})",
                                        spec.path,
                                        contents.len(),
                                        spec.origin
                                    ),
                                ),
                                Err(error) => report.push(
                                    Tag::Fail,
                                    format!(
                                        "database: {} is not valid JSON ({}) ({})",
                                        spec.path,
                                        first_line(&error.to_string()),
                                        spec.origin
                                    ),
                                ),
                            },
                            Err(error) => report.push(
                                Tag::Fail,
                                format!(
                                    "database: cannot read {} ({error}) ({})",
                                    spec.path, spec.origin
                                ),
                            ),
                        }
                        database_file = Some((DbKind::Json, resolved));
                    } else {
                        database_missing = true;
                        report.push(
                            Tag::Warn,
                            format!(
                                "database: json database {} does not exist yet (created on the first run or by `iron db:migrate`) ({})",
                                spec.path, spec.origin
                            ),
                        );
                    }
                }
            }
        }
    }

    // Migrations: source files plus the applied rows when the file exists.
    let (source_count, source_description, source_issue) = migration_sources(root);
    let mut migration_tag = if source_issue.is_some() {
        Tag::Warn
    } else {
        Tag::Ok
    };
    let mut migration_detail = source_description;
    if let Some(issue) = source_issue {
        migration_detail.push_str("; ");
        migration_detail.push_str(&issue);
    }
    if let Some((kind, resolved)) = &database_file {
        match applied_migrations(*kind, resolved) {
            Ok(Some(applied)) => {
                if applied < source_count {
                    migration_tag = Tag::Warn;
                    migration_detail.push_str(&format!(
                        "; {applied} applied, {} pending; run `iron db:migrate`",
                        source_count - applied
                    ));
                } else if applied > source_count {
                    migration_tag = Tag::Warn;
                    migration_detail.push_str(&format!(
                        "; {applied} applied, {source_count} in source; database has extra applied migrations"
                    ));
                } else {
                    migration_detail.push_str(&format!("; {applied} applied, 0 pending"));
                }
            }
            Ok(None) => {
                migration_detail.push_str(
                    "; applied state not inspected (read-only doctor; run `iron db:status`)",
                );
            }
            Err(error) => {
                migration_tag = Tag::Warn;
                migration_detail.push_str(&format!(
                    "; applied state not read ({}); run `iron db:status`",
                    first_line(&error)
                ));
            }
        }
    } else if database_missing {
        migration_detail.push_str("; database file not created yet, applied state unknown");
    } else if matches!(resolution, DbResolution::Memory) {
        migration_detail.push_str("; in-memory database, nothing applied");
    } else {
        migration_detail.push_str("; applied state not read, run `iron db:status`");
    }
    report.push(migration_tag, format!("migrations: {migration_detail}"));

    // Reload: the paths `iron dev` watches, and the browser-refresh entry point.
    let rust_files = count_files(&root.join("src"), "rs");
    let mut present = Vec::new();
    let mut absent = Vec::new();
    if root.join("src").is_dir() {
        present.push(format!("src/ ({rust_files} Rust files)"));
    } else {
        absent.push("src/".to_string());
    }
    for (name, is_directory) in [
        ("views", true),
        ("public", true),
        ("config", true),
        (".env", false),
        ("Cargo.toml", false),
    ] {
        let exists = if is_directory {
            root.join(name).is_dir()
        } else {
            root.join(name).is_file()
        };
        if exists {
            present.push(if is_directory {
                format!("{name}/")
            } else {
                name.to_string()
            });
        } else {
            absent.push(if is_directory {
                format!("{name}/")
            } else {
                name.to_string()
            });
        }
    }
    let reload_tag = if root.join("src").is_dir() {
        Tag::Ok
    } else {
        Tag::Warn
    };
    report.push(
        reload_tag,
        format!(
            "reload: watcher inputs present: {}; absent: {}; run `iron dev --refresh` for browser reload and the error overlay",
            present.join(", "),
            if absent.is_empty() {
                "none".to_string()
            } else {
                absent.join(", ")
            }
        ),
    );

    // Batteries: what the manifest declares.
    match &manifest_text {
        Ok(text) => report.push(Tag::Ok, format!("batteries: {}", battery_summary(text))),
        Err(_) => report.push(
            Tag::Warn,
            "batteries: Cargo.toml is not readable; state unknown".to_string(),
        ),
    }

    report
}

fn valid_env_key(key: &str) -> bool {
    let mut characters = key.chars();
    match characters.next() {
        Some(first) if first == '_' || first.is_ascii_alphabetic() => {}
        _ => return false,
    }
    characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
}

/// Parse a small dotenv file into `(key, value)` pairs.
///
/// Keep in sync with `parse_env` in `dev.rs`.
fn parse_env(contents: &str) -> Vec<(String, String)> {
    let mut variables = Vec::new();
    for raw in contents.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line
            .strip_prefix("export ")
            .map(str::trim_start)
            .unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !valid_env_key(key) {
            continue;
        }
        variables.push((key.to_string(), parse_env_value(value.trim())));
    }
    variables
}

fn parse_env_value(value: &str) -> String {
    if let Some(rest) = value.strip_prefix('"') {
        let mut value = String::new();
        let mut characters = rest.chars();
        while let Some(character) = characters.next() {
            match character {
                '"' => break,
                '\\' => match characters.next() {
                    Some('n') => value.push('\n'),
                    Some('r') => value.push('\r'),
                    Some('t') => value.push('\t'),
                    Some(other) => {
                        value.push('\\');
                        value.push(other);
                    }
                    None => value.push('\\'),
                },
                other => value.push(other),
            }
        }
        value
    } else if let Some(rest) = value.strip_prefix('\'') {
        rest.split_once('\'')
            .map(|(value, _)| value.to_string())
            .unwrap_or_else(|| rest.to_string())
    } else {
        let mut end = value.len();
        for marker in [" #", "\t#"] {
            if let Some(index) = value.find(marker) {
                end = end.min(index);
            }
        }
        value[..end].trim_end().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Temp(PathBuf);

    impl Temp {
        fn new(label: &str) -> Temp {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "iron-cli-doctor-{}-{label}-{:x}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_nanos() as u64)
                    .unwrap_or(0),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).unwrap();
            Temp(root)
        }

        fn write(&self, relative: &str, contents: &str) {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, contents).unwrap();
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn env_map(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        move |key: &str| map.get(key).cloned()
    }

    const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\niron = { package = \"iron-framework\", path = \"../iron\" }\n";
    const MAIN_JSON: &str = "fn main() {\n    let config = Config::from_env(APP_NAME).with_database(\"db/development.json\");\n}\n";

    fn demo_project(label: &str) -> Temp {
        let temp = Temp::new(label);
        temp.write("Cargo.toml", MANIFEST);
        temp.write("src/main.rs", MAIN_JSON);
        temp.write("src/migrations/mod.rs", "// registry\n");
        temp.write(
            "src/migrations/m20260101000000_create_notes.rs",
            "// notes\n",
        );
        temp
    }

    #[test]
    fn reports_a_healthy_json_project() {
        use iron::orm::{Column, ColumnType, TableSchema};
        let temp = demo_project("healthy");
        let database_path = temp.0.join("db/development.json");
        fs::create_dir_all(database_path.parent().unwrap()).unwrap();
        let database = Database::file(&database_path).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut schema = TableSchema::new(MIGRATIONS_TABLE);
            schema.push(Column {
                name: "id".into(),
                kind: ColumnType::BigInt,
                nullable: false,
                primary_key: true,
                limit: None,
            });
            schema.push(Column {
                name: "version".into(),
                kind: ColumnType::Text,
                nullable: false,
                primary_key: false,
                limit: None,
            });
            database.adapter().ensure_table(&schema).await.unwrap();
            let mut row = serde_json::Map::new();
            row.insert("version".into(), serde_json::json!("20260101000000"));
            database
                .adapter()
                .insert(MIGRATIONS_TABLE, row)
                .await
                .unwrap();
        });
        let report = inspect(&temp.0, env_map(&[("PORT", "0")]));
        let output = report.render();
        assert_eq!(report.exit_code(), 0, "{output}");
        assert!(
            output.contains("[ok] project: package `demo` (Cargo.toml, src/main.rs)"),
            "{output}"
        );
        assert!(
            output.contains("[ok] port: 127.0.0.1:0 is free (HOST default, PORT environment)"),
            "{output}"
        );
        assert!(
            output.contains("[ok] database: json database db/development.json exists"),
            "{output}"
        );
        assert!(output.contains("src/main.rs with_database"), "{output}");
        assert!(
            output.contains("[ok] migrations: 1 migration file in src/migrations (mod.rs present); 1 applied, 0 pending"),
            "{output}"
        );
        assert!(
            output.contains("[ok] batteries: auth (iron feature)"),
            "{output}"
        );
        assert!(
            output.contains("[ok] reload: watcher inputs present: src/ (3 Rust files)"),
            "{output}"
        );
        assert!(output.contains("doctor: 6 ok, 0 warn, 0 fail"), "{output}");
    }

    #[test]
    fn pending_migrations_warn_without_failing() {
        let temp = demo_project("pending");
        temp.write("db/development.json", r#"{"version":1,"tables":{}}"#);
        let report = inspect(&temp.0, env_map(&[("PORT", "0")]));
        let output = report.render();
        assert_eq!(report.exit_code(), 0, "{output}");
        assert!(
            output.contains("[warn] migrations: 1 migration file in src/migrations (mod.rs present); 0 applied, 1 pending; run `iron db:migrate`"),
            "{output}"
        );
    }

    #[test]
    fn missing_project_is_a_failure() {
        let temp = Temp::new("empty");
        let report = inspect(&temp.0, env_map(&[("PORT", "0")]));
        let output = report.render();
        assert_eq!(report.exit_code(), 1, "{output}");
        assert!(
            output.contains("[fail] project: cannot read Cargo.toml"),
            "{output}"
        );
        assert!(
            output.contains("[fail] project: src/main.rs not found"),
            "{output}"
        );
    }

    #[test]
    fn occupied_port_warns() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port().to_string();
        let temp = demo_project("occupied");
        let report = inspect(&temp.0, env_map(&[("PORT", &port), ("HOST", "127.0.0.1")]));
        let output = report.render();
        assert_eq!(report.exit_code(), 0, "{output}");
        assert!(
            output.contains(&format!(
                "[warn] port: 127.0.0.1:{port} is already in use (another server may be running) (HOST environment, PORT environment)"
            )),
            "{output}"
        );
        drop(listener);
    }

    #[test]
    fn invalid_port_is_a_failure() {
        let temp = demo_project("bad-port");
        let report = inspect(&temp.0, env_map(&[("PORT", "not-a-port")]));
        let output = report.render();
        assert_eq!(report.exit_code(), 1, "{output}");
        assert!(
            output.contains("[fail] port: PORT `not-a-port` is not a number"),
            "{output}"
        );
    }

    #[test]
    fn dotenv_supplies_unset_values_and_parent_environment_wins() {
        let temp = demo_project("dotenv");
        temp.write(
            ".env",
            "# local settings\nexport PORT=0\nHOST=127.0.0.1\nIRON_DATABASE=sqlite:db/from_dotenv.sqlite3\n",
        );
        let report = inspect(&temp.0, env_map(&[("PORT", "0")]));
        let output = report.render();
        assert_eq!(report.exit_code(), 0, "{output}");
        assert!(
            output.contains("[ok] port: 127.0.0.1:0 is free (HOST .env, PORT environment)"),
            "{output}"
        );
        assert!(
            output.contains(
                "[warn] database: sqlite database db/from_dotenv.sqlite3 does not exist yet"
            ),
            "{output}"
        );
        assert!(output.contains("(IRON_DATABASE from .env)"), "{output}");
    }

    #[test]
    fn source_scan_finds_the_sqlite_database_call() {
        let temp = Temp::new("source-sqlite");
        temp.write("Cargo.toml", MANIFEST);
        temp.write(
            "src/lib.rs",
            "pub fn config() -> Config {\n    Config::from_env(APP_NAME).with_sqlite_database(root().join(\"db/app.sqlite3\"))\n}\n",
        );
        temp.write("src/main.rs", "fn main() {}\n");
        let report = inspect(&temp.0, env_map(&[("PORT", "0")]));
        let output = report.render();
        assert_eq!(report.exit_code(), 0, "{output}");
        assert!(
            output.contains("[warn] database: sqlite database db/app.sqlite3 does not exist yet"),
            "{output}"
        );
        assert!(
            output.contains("src/lib.rs with_sqlite_database"),
            "{output}"
        );
    }

    #[test]
    fn doctor_never_opens_sqlite_databases() {
        use iron::orm::{Migration, Schema};
        let temp = Temp::new("sqlite");
        temp.write("Cargo.toml", MANIFEST);
        temp.write(
            "src/main.rs",
            "fn main() {\n    let config = Config::from_env(APP_NAME).with_sqlite_database(root().join(\"db/app.sqlite3\"));\n}\n",
        );
        temp.write("src/migrations/mod.rs", "// registry\n");
        temp.write(
            "src/migrations/m20260101000000_create_notes.rs",
            "// notes\n",
        );
        let directory = temp.0.join("db");
        fs::create_dir_all(&directory).unwrap();
        let database_path = directory.join("app.sqlite3");
        let database = Database::sqlite(&database_path).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let migration =
                Migration::new("20260101000000", "create_notes", |schema: &mut Schema| {
                    schema.create_table("notes", |table| {
                        table.timestamps();
                        table.string("title", 160);
                    });
                });
            database.migrate(&[migration]).await.unwrap();
        });
        let report = inspect(&temp.0, env_map(&[("PORT", "0")]));
        let output = report.render();
        assert_eq!(report.exit_code(), 0, "{output}");
        assert!(
            output.contains("[ok] database: sqlite database db/app.sqlite3 exists"),
            "{output}"
        );
        assert!(
            output.contains("[ok] migrations: 1 migration file in src/migrations (mod.rs present); applied state not inspected (read-only doctor; run `iron db:status`)"),
            "{output}"
        );
    }

    #[test]
    fn iron_database_feature_parsing_and_batteries() {
        assert_eq!(
            battery_summary(MANIFEST),
            "auth (iron feature)",
            "default iron features include auth"
        );
        let reference = "[dependencies]\niron = { package = \"iron-framework\", path = \"../../crates/iron\", default-features = false, features = [\"sqlite\"] }\n";
        assert_eq!(
            battery_summary(reference),
            "none declared (iron features: sqlite)"
        );
        let explicit = "[dependencies]\niron = { package = \"iron-framework\", default-features = false, features = [\"sqlite\", \"auth\", \"oauth\"] }\niron-mail = \"0.1\"\niron-jobs = { path = \"../iron-jobs\" }\n";
        assert_eq!(
            battery_summary(explicit),
            "auth (iron feature), oauth (iron feature), iron-mail (crate), iron-jobs (crate)"
        );
        let multiline = "[dependencies]\niron = {\n    package = \"iron-framework\",\n    default-features = false,\n    features = [\n        \"auth\",\n    ],\n}\n";
        assert_eq!(battery_summary(multiline), "auth (iron feature)");
    }

    #[test]
    fn unsupported_database_url_is_reported_without_connecting() {
        let temp = demo_project("url");
        let report = inspect(
            &temp.0,
            env_map(&[("PORT", "0"), ("IRON_DATABASE", "postgres://localhost/app")]),
        );
        let output = report.render();
        assert_eq!(report.exit_code(), 0, "{output}");
        assert!(
            output.contains("[warn] database: `postgres://localhost/app` is a URL with a scheme"),
            "{output}"
        );
        assert!(output.contains("applied state not read"), "{output}");
    }

    #[test]
    fn dotenv_parser_matches_the_dev_rules() {
        let parsed = parse_env(
            "# comment\nexport QUOTED=\"hello world\"\nSINGLE='literal $value'\nPLAIN=value # trailing\nnot a pair\n",
        );
        let map: HashMap<String, String> = parsed.into_iter().collect();
        assert_eq!(map.get("QUOTED").map(String::as_str), Some("hello world"));
        assert_eq!(
            map.get("SINGLE").map(String::as_str),
            Some("literal $value")
        );
        assert_eq!(map.get("PLAIN").map(String::as_str), Some("value"));
    }
}
