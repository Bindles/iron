//! `iron describe` — describe the current application as deterministic data.
//!
//! The command is a static scan of the application source: `Cargo.toml`,
//! `src/routes.rs`, `src/models/`, `src/migrations/` and the auth install
//! calls. It reads files and writes nothing. The JSON document is schema
//! version 1 (`conformance/schema/describe.schema.json`); keys inside objects
//! and list entries are sorted, so the same tree always prints the same bytes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// The describe-document schema version.
pub const SCHEMA_VERSION: u32 = 1;

/// Run `iron describe` in the current directory.
pub fn run(json: bool) -> Result<u8, String> {
    let document = describe_app(Path::new("."))?;
    if json {
        let text = serde_json::to_string_pretty(&document)
            .map_err(|error| format!("could not encode describe output: {error}"))?;
        println!("{text}");
    } else {
        print!("{}", render_text(&document));
    }
    Ok(0)
}

/// Describe the application rooted at `root`.
pub fn describe_app(root: &Path) -> Result<Value, String> {
    let missing = || "no Cargo.toml here; run `iron describe` inside an application".to_string();
    let root = root.canonicalize().map_err(|_| missing())?;
    let root = root.as_path();
    let manifest_path = root.join("Cargo.toml");
    let manifest = std::fs::read_to_string(&manifest_path).map_err(|_| missing())?;
    let (name, version) = package_identity(&manifest)?;
    let features = iron_features(&manifest);

    let routes = routes(root);
    let models = models(root);
    let tables = tables(root);
    let scopes = auth_scopes(root);
    let files = source_files(root);

    let capabilities = json!({
        "auth": !scopes.is_empty(),
        "models": !models.is_empty(),
        "migrations": !tables.is_empty(),
        "features": features,
    });

    Ok(json!({
        "schemaVersion": SCHEMA_VERSION,
        "version": env!("CARGO_PKG_VERSION"),
        "app": { "name": name, "version": version },
        "routes": routes,
        "models": models,
        "tables": tables,
        "auth": { "scopes": scopes },
        "capabilities": capabilities,
        "files": files,
    }))
}

/// A short human summary for `iron describe` without `--json`.
fn render_text(document: &Value) -> String {
    let mut out = String::new();
    let app = &document["app"];
    out.push_str(&format!(
        "{} {}\n",
        app["name"].as_str().unwrap_or(""),
        app["version"].as_str().unwrap_or("")
    ));
    let routes = document["routes"].as_array().map(Vec::len).unwrap_or(0);
    out.push_str(&format!("routes: {routes}\n"));
    for route in document["routes"].as_array().into_iter().flatten() {
        let controller = route["controller"].as_str().unwrap_or("");
        if controller.is_empty() {
            out.push_str(&format!(
                "  {} {}\n",
                route["method"].as_str().unwrap_or(""),
                route["path"].as_str().unwrap_or("")
            ));
        } else {
            out.push_str(&format!(
                "  {} {}  {}\n",
                route["method"].as_str().unwrap_or(""),
                route["path"].as_str().unwrap_or(""),
                controller
            ));
        }
    }
    let models: Vec<&str> = document["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| model["name"].as_str())
        .collect();
    out.push_str(&format!("models: {}\n", models.join(", ")));
    let tables: Vec<String> = document["tables"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|table| table["name"].as_str().map(str::to_string))
        .collect();
    out.push_str(&format!("tables: {}\n", tables.join(", ")));
    let scopes: Vec<String> = document["auth"]["scopes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|scope| {
            Some(format!(
                "{} {}",
                scope["scope"].as_str()?,
                scope["prefix"].as_str()?
            ))
        })
        .collect();
    out.push_str(&format!("auth scopes: {}\n", scopes.join(", ")));
    let files = document["files"].as_array().map(Vec::len).unwrap_or(0);
    out.push_str(&format!("files: {files}\n"));
    out
}

/// `[package]` name and version from `Cargo.toml`.
fn package_identity(manifest: &str) -> Result<(String, String), String> {
    let mut in_package = false;
    let mut name: Option<String> = None;
    let mut version: Option<String> = None;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        if let Some(value) = toml_string_value(line, "name") {
            name = Some(value);
        } else if let Some(value) = toml_string_value(line, "version") {
            version = Some(value);
        }
    }
    let name = name.ok_or_else(|| "Cargo.toml has no `name` under [package]".to_string())?;
    Ok((name, version.unwrap_or_else(|| "0.0.0".to_string())))
}

/// The quoted string on `key = "value"`.
fn toml_string_value(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// The sorted `features = [...]` list of the `iron` dependency entry in
/// `[dependencies]`. Only that entry is read: an iron entry without a
/// `features` key returns an empty list, and later dependency lines are not
/// part of the entry.
fn iron_features(manifest: &str) -> Vec<String> {
    let mut section = String::new();
    let mut lines = manifest.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix('[') {
            section = rest.split(']').next().unwrap_or("").trim().to_string();
            continue;
        }
        if section != "dependencies" {
            continue;
        }
        let is_iron = trimmed.starts_with("iron =") || trimmed.starts_with("iron-framework =");
        if !is_iron {
            continue;
        }
        let mut entry = trimmed.to_string();
        if entry.contains('{') {
            while !braces_balanced(&entry) {
                let Some(next) = lines.next() else { break };
                entry.push(' ');
                entry.push_str(next.trim());
            }
        }
        let Some(start) = entry.find("features") else {
            return Vec::new();
        };
        let after = &entry[start..];
        let Some(open) = after.find('[') else {
            return Vec::new();
        };
        let Some(close) = after[open..].find(']') else {
            return Vec::new();
        };
        let inside = &after[open + 1..open + close];
        let mut features: Vec<String> = inside
            .split(',')
            .filter_map(|item| {
                let item = item.trim();
                let item = item.strip_prefix('"')?.strip_suffix('"')?;
                Some(item.to_string())
            })
            .collect();
        features.sort();
        features.dedup();
        return features;
    }
    Vec::new()
}

/// Whether every `{` in a dependency entry has a matching `}`.
fn braces_balanced(entry: &str) -> bool {
    let mut depth = 0i32;
    for ch in entry.chars() {
        match ch {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
    }
    depth <= 0
}

/// Remove `//` line comments outside string literals, keeping line breaks.
fn strip_line_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        let mut in_string = false;
        let mut escaped = false;
        let mut cut = line.len();
        for (index, ch) in line.char_indices() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_string = false;
                }
                continue;
            }
            match ch {
                '"' => in_string = true,
                '/' if line[index..].starts_with("//") => {
                    cut = index;
                    break;
                }
                _ => {}
            }
        }
        out.push_str(&line[..cut]);
        out.push('\n');
    }
    out
}

/// Route calls in `src/routes.rs`, with method, path, helper and controller.
fn routes(root: &Path) -> Vec<Value> {
    let source = std::fs::read_to_string(root.join("src/routes.rs")).unwrap_or_default();
    let all_rows = crate::project::scan(&source);
    let mut entries: Vec<Value> = Vec::new();
    let mut cursor = 0usize;
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        let line_rows = crate::project::scan(trimmed);
        if line_rows.is_empty() {
            continue;
        }
        let controllers = controller_generics(trimmed);
        for index in 0..line_rows.len() {
            let Some(row) = all_rows.get(cursor) else {
                break;
            };
            cursor += 1;
            let controller = if controllers.len() == line_rows.len() {
                controllers.get(index).cloned()
            } else {
                controllers.first().cloned()
            };
            entries.push(json!({
                "method": row.method,
                "path": row.path,
                "helper": row.helper,
                "controller": controller,
            }));
        }
    }
    for row in all_rows.iter().skip(cursor) {
        entries.push(json!({
            "method": row.method,
            "path": row.path,
            "helper": row.helper,
            "controller": Value::Null,
        }));
    }
    entries
}

/// The controller types named by `::<Type>` calls on one route line.
fn controller_generics(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("::<") {
        let after = &rest[start + 3..];
        let Some(end) = after.find('>') else {
            break;
        };
        let raw = &after[..end];
        let raw = raw.split('<').next().unwrap_or(raw).trim();
        let valid = !raw.is_empty()
            && raw
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == ':');
        if valid && after[end + 1..].trim_start().starts_with('(') {
            let name = raw.rsplit("::").next().unwrap_or(raw);
            if !name.is_empty() {
                found.push(name.to_string());
            }
        }
        rest = &after[end + 1..];
    }
    found
}

/// Model structs derived with `iron::Model` under `src/models/`.
fn models(root: &Path) -> Vec<Value> {
    let mut files = Vec::new();
    walk_rs(&root.join("src/models"), root, &mut files);
    files.sort();
    let mut entries: BTreeMap<(String, String), Value> = BTreeMap::new();
    for (relative, path) in files {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for name in model_structs(&text) {
            let table = iron::inflect::table_name_for_type(&name);
            entries.insert(
                (name.clone(), relative.clone()),
                json!({ "name": name, "table": table, "file": relative }),
            );
        }
    }
    entries.into_values().collect()
}

/// Every `#[derive(... Model ...)] pub struct Name` in one file.
fn model_structs(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut derived_model = false;
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") || trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("#[derive(") {
            if trimmed.contains("Model") {
                derived_model = true;
            }
            continue;
        }
        if trimmed.starts_with("#[") {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("pub struct ") {
            if derived_model {
                let name: String = rest
                    .chars()
                    .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                    .collect();
                if !name.is_empty() {
                    found.push(name);
                }
            }
            derived_model = false;
            continue;
        }
        derived_model = false;
    }
    found
}

/// Tables created by migrations under `src/migrations/` and `src/migrations.rs`.
fn tables(root: &Path) -> Vec<Value> {
    let mut files = Vec::new();
    if root.join("src/migrations.rs").is_file() {
        files.push((
            "src/migrations.rs".to_string(),
            root.join("src/migrations.rs"),
        ));
    }
    walk_rs(&root.join("src/migrations"), root, &mut files);
    files.sort();
    let mut sources: Vec<(PathBuf, String)> = Vec::new();
    let mut module_names: BTreeMap<String, String> = BTreeMap::new();
    for (_, path) in &files {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let text = strip_line_comments(&text);
        for (_, _, name, module) in migration_declarations(&text) {
            if let Some(module) = module {
                module_names.insert(module, name.clone());
            }
        }
        sources.push((path.clone(), text));
    }
    let mut entries: BTreeMap<(String, String), Value> = BTreeMap::new();
    for (path, text) in &sources {
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("")
            .to_string();
        let declarations = migration_declarations(text);
        for (offset, table) in create_tables(text) {
            let before = declarations
                .iter()
                .rev()
                .find(|(at, _, _, _)| *at < offset)
                .map(|(_, _, name, _)| name.clone());
            let migration = before
                .or_else(|| module_names.get(&stem).cloned())
                .unwrap_or_else(|| stem.clone());
            entries.insert(
                (table.clone(), migration.clone()),
                json!({ "name": table, "migration": migration }),
            );
        }
    }
    entries.into_values().collect()
}

/// `Migration::new(...)` / `Migration::reversible(...)` declarations in a file:
/// `(offset, version, name, optional module)`.
fn migration_declarations(source: &str) -> Vec<(usize, String, String, Option<String>)> {
    let mut found = Vec::new();
    for marker in ["Migration::new(", "Migration::reversible("] {
        for (offset, _) in source.match_indices(marker) {
            let after = &source[offset + marker.len()..];
            let Some((first, rest)) = quoted(after) else {
                continue;
            };
            let rest = rest.trim_start();
            let rest = rest.strip_prefix(',').unwrap_or(rest);
            let Some((second, rest)) = quoted(rest) else {
                continue;
            };
            let module = if marker == "Migration::reversible(" {
                rest.trim_start()
                    .strip_prefix(',')
                    .map(str::trim_start)
                    .and_then(|trimmed| {
                        let end = trimmed
                            .find(|ch: char| {
                                ch == ':' || ch == ',' || ch == ')' || ch.is_whitespace()
                            })
                            .unwrap_or(trimmed.len());
                        let name = trimmed[..end].trim();
                        if name.is_empty() {
                            None
                        } else {
                            Some(name.to_string())
                        }
                    })
            } else {
                None
            };
            found.push((offset, first, second, module));
        }
    }
    found.sort_by_key(|(offset, _, _, _)| *offset);
    found
}

/// `create_table("name"` offsets and table names in a file.
fn create_tables(source: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for (offset, _) in source.match_indices("create_table(") {
        let after = &source[offset + "create_table(".len()..];
        if let Some((table, _)) = quoted(after.trim_start()) {
            found.push((offset, table));
        }
    }
    found
}

/// A leading or comma-separated quoted string: returns the string and the
/// remainder after its closing quote.
fn quoted(input: &str) -> Option<(String, &str)> {
    let trimmed = input.trim_start();
    let rest = trimmed.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some((rest[..end].to_string(), &rest[end + 1..]))
}

/// Auth scopes installed by `install_auth*` calls under `src/`.
fn auth_scopes(root: &Path) -> Vec<Value> {
    let mut files = Vec::new();
    walk_rs(&root.join("src"), root, &mut files);
    files.sort();
    let mut scopes: BTreeMap<String, Value> = BTreeMap::new();
    for (relative, path) in files {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let text = strip_line_comments(&text);
        // Named installs first: install_auth_in("scope", ...).
        for (offset, _) in text.match_indices("install_auth_in(") {
            let after = &text[offset + "install_auth_in(".len()..];
            let Some((scope, _)) = quoted(after) else {
                continue;
            };
            insert_scope(&mut scopes, &scope, &relative);
        }
        // Default installs: install_auth( or install_auth_with_mailer(.
        let default_count = text.matches("install_auth(").count()
            + text.matches("install_auth_with_mailer(").count();
        if default_count > 0 {
            insert_scope(&mut scopes, "user", &relative);
        }
    }
    scopes.into_values().collect()
}

fn insert_scope(scopes: &mut BTreeMap<String, Value>, scope: &str, file: &str) {
    let (prefix, cookie) = if scope == "user" {
        ("/auth".to_string(), "_iron_session".to_string())
    } else {
        (
            format!("/{scope}/auth"),
            format!("_iron_auth_{scope}_session"),
        )
    };
    scopes.entry(scope.to_string()).or_insert_with(
        || json!({ "scope": scope, "prefix": prefix, "cookie": cookie, "file": file }),
    );
}

/// Sorted relative paths of every file under `src/`, with `/` separators.
fn source_files(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                walk(&path, root, out);
            } else if path.is_file() {
                if let Ok(relative) = path.strip_prefix(root) {
                    out.push(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(&root.join("src"), root, &mut out);
    out.sort();
    out
}

/// Rust files under `dir`, recorded relative to the application `root`.
fn walk_rs(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            walk_rs(&path, root, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            if let Ok(relative) = path.strip_prefix(root) {
                out.push((relative.to_string_lossy().replace('\\', "/"), path));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_app(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "iron-describe-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(root.join("src/models")).unwrap();
        std::fs::create_dir_all(root.join("src/migrations")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.2.0\"\nedition = \"2021\"\n\n[dependencies]\niron = { package = \"iron-framework\", path = \"../iron\", features = [\"sqlite\", \"auth\"] }\n",
        )
        .unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(
            root.join("src/routes.rs"),
            "use iron::prelude::*;\nuse crate::controllers::{HomeController, PostsController};\n\npub fn draw(app: &mut Application) {\n    app.root::<HomeController>(\"index\");\n    app.resources::<PostsController>(\"posts\");\n    app.post::<PostsController>(\"/posts/:id/publish\", \"publish\");\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/auth.rs"),
            "use iron::prelude::*;\npub fn install(app: &mut Application) -> iron::Result<()> {\n    app.install_auth(AuthConfig::default())\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/auth_admin.rs"),
            "use iron::prelude::*;\npub fn install(app: &mut Application) -> iron::Result<()> {\n    app.install_auth_in(\"admin\", AuthConfig::for_scope(\"admin\")?, mailer)\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/models/post.rs"),
            "use serde::{Deserialize, Serialize};\n\n#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]\npub struct Post {\n    pub id: Option<i64>,\n    pub title: String,\n}\n",
        )
        .unwrap();
        std::fs::write(root.join("src/models/mod.rs"), "pub mod post;\n").unwrap();
        std::fs::write(
            root.join("src/migrations/mod.rs"),
            "use iron::prelude::*;\nmod m20260101000001_create_posts;\npub fn all() -> Vec<Migration> {\n    vec![\n        Migration::reversible(\"20260101000001\", \"create_posts\", m20260101000001_create_posts::up, m20260101000001_create_posts::down),\n    ]\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/migrations/m20260101000001_create_posts.rs"),
            "use iron::prelude::*;\npub fn up(schema: &mut Schema) {\n    schema.create_table(\"posts\", |t| {\n        t.timestamps();\n        t.string(\"title\", 255);\n    });\n}\npub fn down(schema: &mut Schema) { schema.drop_table(\"posts\"); }\n",
        )
        .unwrap();
        root
    }

    #[test]
    fn describes_routes_models_tables_auth_features_and_files() {
        let root = temp_app("full");
        let document = describe_app(&root).unwrap();
        assert_eq!(document["schemaVersion"], 1);
        assert_eq!(document["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(document["app"]["name"], "demo");
        assert_eq!(document["app"]["version"], "0.2.0");

        let routes = document["routes"].as_array().unwrap();
        assert_eq!(routes.len(), 10);
        assert_eq!(routes[0]["method"], "GET");
        assert_eq!(routes[0]["path"], "/");
        assert_eq!(routes[0]["controller"], "HomeController");
        assert_eq!(routes[1]["path"], "/posts");
        assert_eq!(routes[1]["helper"], "posts");
        assert_eq!(routes[1]["controller"], "PostsController");
        assert_eq!(routes[8]["method"], "DELETE");
        assert_eq!(routes[8]["path"], "/posts/:id");
        assert_eq!(routes[9]["method"], "POST");
        assert_eq!(routes[9]["path"], "/posts/:id/publish");
        assert_eq!(routes[9]["controller"], "PostsController");

        assert_eq!(
            document["models"],
            json!([{ "name": "Post", "table": "posts", "file": "src/models/post.rs" }])
        );
        assert_eq!(
            document["tables"],
            json!([{ "name": "posts", "migration": "create_posts" }])
        );
        assert_eq!(
            document["auth"]["scopes"],
            json!([
                { "scope": "admin", "prefix": "/admin/auth", "cookie": "_iron_auth_admin_session", "file": "src/auth_admin.rs" },
                { "scope": "user", "prefix": "/auth", "cookie": "_iron_session", "file": "src/auth.rs" }
            ])
        );
        assert_eq!(document["capabilities"]["auth"], true);
        assert_eq!(document["capabilities"]["models"], true);
        assert_eq!(document["capabilities"]["migrations"], true);
        assert_eq!(
            document["capabilities"]["features"],
            json!(["auth", "sqlite"])
        );
        let files: Vec<&str> = document["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect();
        let mut sorted = files.clone();
        sorted.sort_unstable();
        assert_eq!(files, sorted);
        assert!(files.contains(&"src/auth.rs"));
        assert!(files.contains(&"src/models/post.rs"));
        assert!(files.contains(&"src/migrations/m20260101000001_create_posts.rs"));

        // Read-only and deterministic: a second call prints the same document.
        assert_eq!(describe_app(&root).unwrap(), document);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn describes_a_migrations_rs_file_with_migration_new() {
        let root = temp_app("reference-style");
        std::fs::remove_dir_all(root.join("src/migrations")).unwrap();
        std::fs::write(
            root.join("src/migrations.rs"),
            "use iron::prelude::*;\npub fn all() -> Vec<Migration> {\n    vec![Migration::new(\"20261215000001\", \"create_notes\", create_notes)]\n}\nfn create_notes(schema: &mut Schema) {\n    schema.create_table(\"notes\", |table| { table.text(\"body\"); });\n    schema.add_index(\"notes\", &[\"body\"]);\n}\n",
        )
        .unwrap();
        let document = describe_app(&root).unwrap();
        assert_eq!(
            document["tables"],
            json!([{ "name": "notes", "migration": "create_notes" }])
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn outside_an_app_is_a_clear_error() {
        let root = std::env::temp_dir().join(format!("iron-describe-empty-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let error = describe_app(&root).unwrap_err();
        assert!(error.contains("no Cargo.toml"), "{error}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_app_without_routes_models_or_auth_is_valid() {
        let root = temp_app("bare");
        std::fs::remove_file(root.join("src/routes.rs")).unwrap();
        std::fs::remove_file(root.join("src/auth.rs")).unwrap();
        std::fs::remove_file(root.join("src/auth_admin.rs")).unwrap();
        std::fs::remove_dir_all(root.join("src/models")).unwrap();
        std::fs::remove_dir_all(root.join("src/migrations")).unwrap();
        let document = describe_app(&root).unwrap();
        assert_eq!(document["routes"], json!([]));
        assert_eq!(document["models"], json!([]));
        assert_eq!(document["tables"], json!([]));
        assert_eq!(document["auth"]["scopes"], json!([]));
        assert_eq!(document["capabilities"]["auth"], false);
        let text = render_text(&document);
        assert!(text.contains("demo 0.2.0"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn iron_features_are_read_from_the_dependency_line() {
        let manifest = "[package]\nname = \"a\"\n\n[dependencies]\niron = { package = \"iron-framework\", path = \"../iron\", default-features = false, features = [\"sqlite\", \"auth\"] }\n";
        assert_eq!(iron_features(manifest), vec!["auth", "sqlite"]);
        assert!(iron_features("[dependencies]\niron = { path = \"../iron\" }\n").is_empty());
        // An iron entry without features must not swallow the next dependency.
        let generated = "[package]\nname = \"a\"\n\n[dependencies]\niron = { package = \"iron-framework\", path = \"../iron\" }\nserde = { version = \"1\", features = [\"derive\"] }\n";
        assert!(iron_features(generated).is_empty());
    }

    #[test]
    fn comments_do_not_create_auth_scopes_or_tables() {
        let root = temp_app("comments");
        std::fs::write(
            root.join("src/auth.rs"),
            "// app.install_auth(AuthConfig::default())\n// app.install_auth_in(\"user\", x, y)\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/auth_admin.rs"),
            "// app.install_auth_in(\"staff\", x, y)\n",
        )
        .unwrap();
        let document = describe_app(&root).unwrap();
        assert_eq!(document["auth"]["scopes"], json!([]));
        assert_eq!(document["capabilities"]["auth"], false);

        std::fs::write(
            root.join("src/migrations/m20260101000001_create_posts.rs"),
            "use iron::prelude::*;\npub fn up(schema: &mut Schema) {\n    // schema.create_table(\"ghost\", |t| {});\n    schema.create_table(\"posts\", |t| {});\n}\n",
        )
        .unwrap();
        let document = describe_app(&root).unwrap();
        assert_eq!(
            document["tables"],
            json!([{ "name": "posts", "migration": "create_posts" }])
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
