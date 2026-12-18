//! Guarded hot slices for fast dev reloads.
//!
//! The hot plan discovers one simple controller and `routes.rs`. A controller
//! edit is expanded from `#[iron::controller]` into action wrappers
//! (`__iron_hot_action_N`) that read the host-owned dispatch slots; a routes
//! edit compiles `routes::draw` as `__iron_hot_routes`. Both slices compile to
//! object files against a prebuilt scaffold with the same hot compile flags
//! and are mapped into the host (`thin_host.rs`); the scaffold calls
//! `__iron_hot_routes_slot` when a route image is active. Only a single-file
//! edit to the controller (`controllers/home.rs`) or `routes.rs` is accepted;
//! any other edit, struct layout change, action signature change or
//! unsupported shape falls back to the full plugin path.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub(super) struct Action {
    pub(super) name: String,
    pub(super) params: String,
    pub(super) return_type: String,
    pub(super) body: String,
}

#[derive(Debug, Clone)]
struct ParsedController {
    type_name: String,
    struct_block: String,
    actions: Vec<Action>,
    attr_start: usize,
    close_brace: usize,
}

/// The route table file, relative to `src/`.
pub(super) const ROUTES_REL: &str = "routes.rs";

/// Which single-file edit the guard accepted for a hot slice compile.
#[derive(Debug)]
pub(super) enum HotChange {
    Controller(BTreeMap<String, Vec<u8>>),
    Routes(BTreeMap<String, Vec<u8>>),
}

#[derive(Debug, Clone)]
pub(super) struct HotPlan {
    pub(super) controller_rel: String,
    pub(super) controller_abs: PathBuf,
    pub(super) mod_name: String,
    pub(super) type_name: String,
    pub(super) modules: Vec<String>,
    pub(super) baseline: BTreeMap<String, Vec<u8>>,
    pub(super) struct_block: String,
    pub(super) signatures: Vec<String>,
    pub(super) action_names: Vec<String>,
}

impl HotPlan {
    pub(super) fn stub_source(&self) -> String {
        generate_stub_home(&self.type_name, &self.action_names)
    }

    pub(super) fn action_count(&self) -> usize {
        self.action_names.len()
    }

    pub(super) fn expanded_controller(&self, source: &str) -> Result<String, String> {
        let parsed = parse_controller(source)?;
        if parsed.type_name != self.type_name {
            return Err("controller type renamed".to_string());
        }
        if collapse_ws(&parsed.struct_block) != self.struct_block {
            return Err("controller struct layout changed".to_string());
        }
        if !simple_ctx_struct(&parsed.struct_block) {
            return Err("controller struct shape unsupported".to_string());
        }
        let sigs: Vec<String> = parsed
            .actions
            .iter()
            .map(|action| format!("{}({})->{}", action.name, action.params, action.return_type))
            .collect();
        if sigs != self.signatures {
            return Err("controller action signatures changed".to_string());
        }
        Ok(generate_expanded_controller(source, &parsed))
    }

    /// Check that only the controller or the route table changed. A controller
    /// change is expanded and written to `generated_home`; a routes change
    /// needs no generated file.
    pub(super) fn guard_change(
        &self,
        app_root: &Path,
        generated_home: &Path,
    ) -> Result<HotChange, String> {
        let current = snapshot_tree(&app_root.join("src"))?;
        let keys: BTreeSet<&String> = self.baseline.keys().chain(current.keys()).collect();
        let changed: Vec<&String> = keys
            .into_iter()
            .filter(|rel| self.baseline.get(*rel) != current.get(*rel))
            .collect();
        if changed.len() == 1 && changed[0].as_str() == ROUTES_REL {
            return Ok(HotChange::Routes(current));
        }
        if changed.len() != 1 || changed[0] != &self.controller_rel {
            let names: Vec<&str> = changed.iter().map(|name| name.as_str()).collect();
            return Err(format!(
                "changed files [{}] are not controller-only or routes-only",
                names.join(", ")
            ));
        }
        let source = std::fs::read_to_string(&self.controller_abs)
            .map_err(|error| format!("controller read: {error}"))?;
        let expanded = self.expanded_controller(&source)?;
        if let Some(parent) = generated_home.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(generated_home, expanded).map_err(|error| error.to_string())?;
        Ok(HotChange::Controller(current))
    }

    pub(super) fn hot_lib_source(&self, app_crate: &str, generated_home: &Path) -> String {
        let path = forward_path(generated_home);
        let aliases = aliases_source(&self.modules, app_crate);
        format!(
            "#![allow(warnings)]\nuse iron::prelude::*;\npub mod controllers {{\n    #[path = \"{path}\"]\n    pub mod {};\n    pub use {}::{};\n}}\n{aliases}",
            self.mod_name, self.mod_name, self.type_name
        )
    }

    pub(super) fn scaffold_lib_source(
        &self,
        app_crate: &str,
        stub_home: &Path,
        routes_path: &Path,
    ) -> String {
        let stub = forward_path(stub_home);
        let routes = forward_path(routes_path);
        let aliases = aliases_source(&self.modules, app_crate);
        let mut out =
            String::from("#![allow(warnings)]\nuse iron::prelude::*;\npub mod controllers {\n");
        out.push_str(&format!(
            "    #[path = \"{stub}\"]\n    pub mod {};\n    pub use {}::{};\n}}\n",
            self.mod_name, self.mod_name, self.type_name
        ));
        out.push_str(&aliases);
        out.push_str(&format!(
            "#[path = \"{routes}\"]\npub mod routes;\nuse iron::application::AppServices as __IronThinServices;\nextern \"C\" {{ fn __iron_hot_routes_slot() -> usize; }}\n"
        ));
        out.push_str(
            r#"#[no_mangle]
pub extern "C" fn iron_thin_build(__services: *const __IronThinServices) -> *mut Application {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if __services.is_null() { return std::ptr::null_mut(); }
        let services = unsafe { (*__services).clone() };
        let mut app = Application::from_services(services);
        let __routes = unsafe { __iron_hot_routes_slot() };
        if __routes != 0 {
            let __draw: fn(&mut Application) = unsafe { ::core::mem::transmute(__routes as *const ()) };
            __draw(&mut app);
        } else {
            routes::draw(&mut app);
        }
        app.add_migrations(migrations::all());
        Box::into_raw(Box::new(app))
    }));
    result.unwrap_or(std::ptr::null_mut())
}
"#,
        );
        out
    }

    /// Source for the route-table hot slice: the stub controller (so route
    /// entries dispatch through the host action slots), the module aliases and
    /// `routes.rs` itself as an exported `__iron_hot_routes` wrapper.
    pub(super) fn routes_lib_source(
        &self,
        app_crate: &str,
        stub_home: &Path,
        routes_path: &Path,
    ) -> String {
        let stub = forward_path(stub_home);
        let routes = forward_path(routes_path);
        let aliases = aliases_source(&self.modules, app_crate);
        format!(
            "#![allow(warnings)]\nuse iron::prelude::*;\npub mod controllers {{\n    #[path = \"{stub}\"]\n    pub mod {};\n    pub use {}::{};\n}}\n{aliases}#[path = \"{routes}\"]\npub mod routes;\n#[no_mangle]\npub extern \"Rust\" fn __iron_hot_routes(__app: &mut Application) {{\n    routes::draw(__app);\n}}\n",
            self.mod_name, self.mod_name, self.type_name
        )
    }
}

/// One plain string-literal byte change that can be patched in compiled
/// objects without running rustc. Both values have the same byte length, so
/// every code pointer and length immediate stays valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LiteralPatch {
    pub(super) old: Vec<u8>,
    pub(super) new: Vec<u8>,
}

enum SourceToken<'a> {
    Code(&'a [u8]),
    Plain {
        raw: &'a [u8],
        inner: &'a [u8],
        escaped: bool,
    },
    Other {
        raw: &'a [u8],
        inner: &'a [u8],
    },
}

/// Return same-length literal replacements when `old` and `new` differ only in
/// plain (non-raw, non-byte, non-C) string literal contents without escapes.
/// Every other source byte, including comments and whitespace, must match.
/// Anything else returns `None` so the caller keeps the normal rustc path.
pub(super) fn literal_only_changes(old: &str, new: &str) -> Option<Vec<LiteralPatch>> {
    if old == new {
        return None;
    }
    let old_tokens = tokenize_rust(old)?;
    let new_tokens = tokenize_rust(new)?;
    if old_tokens.len() != new_tokens.len() {
        return None;
    }
    let old_literals: Vec<&[u8]> = old_tokens
        .iter()
        .filter_map(|token| match token {
            SourceToken::Plain { inner, .. } | SourceToken::Other { inner, .. } => Some(*inner),
            SourceToken::Code(_) => None,
        })
        .collect();
    let mut patches = Vec::new();
    for (left, right) in old_tokens.iter().zip(new_tokens.iter()) {
        match (left, right) {
            (SourceToken::Code(a), SourceToken::Code(b)) => {
                if a != b {
                    return None;
                }
            }
            (
                SourceToken::Plain {
                    raw: old_raw,
                    inner: old_inner,
                    escaped: old_escaped,
                },
                SourceToken::Plain {
                    raw: new_raw,
                    inner: new_inner,
                    escaped: new_escaped,
                },
            ) => {
                if old_raw == new_raw {
                    continue;
                }
                if *old_escaped || *new_escaped {
                    return None;
                }
                if old_inner.is_empty() || old_inner.len() != new_inner.len() {
                    return None;
                }
                let mut occurrences = 0usize;
                for literal in &old_literals {
                    if *literal == *old_inner {
                        occurrences += 1;
                    } else if literal
                        .windows(old_inner.len())
                        .any(|window| window == *old_inner)
                    {
                        return None;
                    }
                }
                if occurrences != 1 {
                    return None;
                }
                patches.push(LiteralPatch {
                    old: old_inner.to_vec(),
                    new: new_inner.to_vec(),
                });
            }
            (SourceToken::Other { raw: old_raw, .. }, SourceToken::Other { raw: new_raw, .. }) => {
                if old_raw != new_raw {
                    return None;
                }
            }
            _ => return None,
        }
    }
    (!patches.is_empty()).then_some(patches)
}

fn tokenize_rust(source: &str) -> Option<Vec<SourceToken<'_>>> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut code_start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'/') {
            index = match bytes[index + 2..].iter().position(|byte| *byte == b'\n') {
                Some(offset) => index + 2 + offset + 1,
                None => bytes.len(),
            };
            continue;
        }
        if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
            let mut depth = 1usize;
            index += 2;
            while index < bytes.len() && depth > 0 {
                if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
                    depth += 1;
                    index += 2;
                } else if bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/') {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            continue;
        }
        if bytes[index] == b'\'' {
            if let Some(end) = char_literal_end(bytes, index) {
                index = end;
            } else {
                index += 1;
            }
            continue;
        }
        if let Some((end, token)) = string_literal_at(source, index) {
            if code_start < index {
                tokens.push(SourceToken::Code(&bytes[code_start..index]));
            }
            tokens.push(token);
            index = end;
            code_start = end;
            continue;
        }
        index += 1;
    }
    if code_start < bytes.len() {
        tokens.push(SourceToken::Code(&bytes[code_start..]));
    }
    Some(tokens)
}

fn char_literal_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start + 1;
    if index >= bytes.len() {
        return None;
    }
    if bytes[index] == b'\\' {
        index += 1;
        if index >= bytes.len() {
            return None;
        }
        if bytes[index] == b'u' && bytes.get(index + 1) == Some(&b'{') {
            index += 2;
            while index < bytes.len() && bytes[index] != b'}' {
                index += 1;
            }
            if index >= bytes.len() {
                return None;
            }
            index += 1;
        } else if bytes[index] == b'x' {
            index += 3;
        } else {
            index += 1;
        }
        return (bytes.get(index) == Some(&b'\'')).then_some(index + 1);
    }
    let rest = std::str::from_utf8(&bytes[index..]).ok()?;
    let ch = rest.chars().next()?;
    index += ch.len_utf8();
    (bytes.get(index) == Some(&b'\'')).then_some(index + 1)
}

fn scan_quoted_end(bytes: &[u8], quote: usize) -> Option<(usize, bool)> {
    let mut index = quote + 1;
    let mut escaped = false;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => {
                escaped = true;
                index += 2;
            }
            b'"' => return Some((index + 1, escaped)),
            _ => index += 1,
        }
    }
    None
}

fn string_literal_at(source: &str, start: usize) -> Option<(usize, SourceToken<'_>)> {
    let bytes = source.as_bytes();
    if start > 0 && is_ident_continue(bytes[start - 1]) {
        return None;
    }
    if bytes[start] == b'"' {
        let (end, escaped) = scan_quoted_end(bytes, start)?;
        return Some((
            end,
            SourceToken::Plain {
                raw: &bytes[start..end],
                inner: &bytes[start + 1..end - 1],
                escaped,
            },
        ));
    }
    if bytes[start] == b'b' || bytes[start] == b'c' {
        if bytes.get(start + 1) == Some(&b'"') {
            let (end, _) = scan_quoted_end(bytes, start + 1)?;
            return Some((
                end,
                SourceToken::Other {
                    raw: &bytes[start..end],
                    inner: &bytes[start + 2..end - 1],
                },
            ));
        }
    }
    let raw_prefix = if bytes[start] == b'r' {
        Some(start + 1)
    } else if matches!(bytes[start], b'b' | b'c') && bytes.get(start + 1) == Some(&b'r') {
        Some(start + 2)
    } else {
        None
    };
    if let Some(mut cursor) = raw_prefix {
        let mut hashes = 0usize;
        while bytes.get(cursor) == Some(&b'#') {
            hashes += 1;
            cursor += 1;
        }
        if bytes.get(cursor) == Some(&b'"') {
            let inner_start = cursor + 1;
            let mut scan = inner_start;
            while scan < bytes.len() {
                if bytes[scan] == b'"' {
                    let mut matched = 0usize;
                    while matched < hashes && bytes.get(scan + 1 + matched) == Some(&b'#') {
                        matched += 1;
                    }
                    if matched == hashes {
                        let inner_end = scan;
                        let end = scan + 1 + hashes;
                        return Some((
                            end,
                            SourceToken::Other {
                                raw: &bytes[start..end],
                                inner: &bytes[inner_start..inner_end],
                            },
                        ));
                    }
                }
                scan += 1;
            }
            return None;
        }
    }
    None
}

pub(super) fn forward_path(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

pub(super) fn discover(app_root: &Path) -> Result<HotPlan, String> {
    let src_root = app_root.join("src");
    let lib_source =
        std::fs::read_to_string(src_root.join("lib.rs")).map_err(|error| error.to_string())?;
    let modules = public_modules(&lib_source);
    if !modules.iter().any(|name| name == "controllers")
        || !modules.iter().any(|name| name == "routes")
        || !modules.iter().any(|name| name == "migrations")
    {
        return Err("app shape needs controllers, routes and migrations modules".to_string());
    }
    let controllers_dir = src_root.join("controllers");
    let mut files = Vec::new();
    walk_relative(&controllers_dir, &controllers_dir, &mut files)?;
    let mut controller_files: Vec<String> = files
        .into_iter()
        .filter(|rel| rel.ends_with(".rs") && rel.rsplit('/').next() != Some("mod.rs"))
        .collect();
    controller_files.sort();
    if controller_files.len() != 1 {
        return Err(format!(
            "expected one controller file, found {}",
            controller_files.len()
        ));
    }
    let rel = &controller_files[0];
    let mod_name = rel.trim_end_matches(".rs").replace(['/', '\\'], "_");
    if !is_identifier(&mod_name) {
        return Err("unsupported controller module name".to_string());
    }
    let controllers_mod =
        std::fs::read_to_string(controllers_dir.join("mod.rs")).unwrap_or_default();
    if !controllers_mod.contains(&format!("pub mod {mod_name}")) {
        return Err("controllers/mod.rs does not declare the controller module".to_string());
    }
    let controller_abs = controllers_dir.join(rel);
    let controller_source =
        std::fs::read_to_string(&controller_abs).map_err(|error| error.to_string())?;
    let parsed = parse_controller(&controller_source)?;
    if !simple_ctx_struct(&parsed.struct_block) {
        return Err("controller struct is not the simple ctx shape".to_string());
    }
    if parsed.actions.is_empty() || parsed.actions.len() > 256 {
        return Err(format!(
            "controller needs between 1 and 256 actions, found {}",
            parsed.actions.len()
        ));
    }
    let routes = std::fs::read_to_string(src_root.join(ROUTES_REL)).unwrap_or_default();
    if !contains_word(&routes, &parsed.type_name) {
        return Err("routes.rs does not reference the controller type".to_string());
    }
    let signatures: Vec<String> = parsed
        .actions
        .iter()
        .map(|action| format!("{}({})->{}", action.name, action.params, action.return_type))
        .collect();
    let baseline = snapshot_tree(&src_root)?;
    let plan = HotPlan {
        controller_rel: format!("controllers/{}", rel.replace('\\', "/")),
        controller_abs,
        mod_name,
        type_name: parsed.type_name,
        modules,
        baseline,
        struct_block: collapse_ws(&parsed.struct_block),
        signatures,
        action_names: parsed
            .actions
            .iter()
            .map(|action| action.name.clone())
            .collect(),
    };
    Ok(plan)
}

fn aliases_source(modules: &[String], app_crate: &str) -> String {
    let mut out = String::new();
    for module in modules {
        if module == "controllers" || module == "routes" {
            continue;
        }
        out.push_str(&format!(
            "pub mod {module} {{ pub use {app_crate}::{module}::*; }}\n"
        ));
    }
    out
}

fn snapshot_tree(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = Vec::new();
    walk_relative(root, root, &mut files)?;
    let mut map = BTreeMap::new();
    for rel in files {
        let bytes = std::fs::read(root.join(&rel)).map_err(|error| error.to_string())?;
        map.insert(rel, bytes);
    }
    Ok(map)
}

fn walk_relative(root: &Path, base: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let entries = std::fs::read_dir(root).map_err(|error| error.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_dir() {
            walk_relative(&path, base, out)?;
        } else if kind.is_file() {
            let rel = path
                .strip_prefix(base)
                .map_err(|error| error.to_string())?
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push(rel);
        }
    }
    Ok(())
}

// ---------- Small Rust source scanner ----------

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_identifier(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty()
        && is_ident_start(bytes[0])
        && bytes[1..].iter().all(|byte| is_ident_continue(*byte))
}

fn parse_ident(text: &str, start: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if start >= bytes.len() || !is_ident_start(bytes[start]) {
        return None;
    }
    let mut end = start + 1;
    while end < bytes.len() && is_ident_continue(bytes[end]) {
        end += 1;
    }
    Some((text[start..end].to_string(), end))
}

fn skip_non_code(bytes: &[u8], start: usize) -> usize {
    if start >= bytes.len() {
        return start;
    }
    let next = bytes.get(start + 1).copied();
    if bytes[start] == b'/' && next == Some(b'/') {
        return match bytes[start + 2..].iter().position(|byte| *byte == b'\n') {
            Some(offset) => start + 2 + offset + 1,
            None => bytes.len(),
        };
    }
    if bytes[start] == b'/' && next == Some(b'*') {
        let mut depth = 1usize;
        let mut index = start + 2;
        while index < bytes.len() && depth > 0 {
            if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
                depth += 1;
                index += 2;
            } else if bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/') {
                depth -= 1;
                index += 2;
            } else {
                index += 1;
            }
        }
        return index;
    }
    if bytes[start] == b'"' {
        let mut index = start + 1;
        while index < bytes.len() {
            if bytes[index] == b'\\' {
                index += 2;
                continue;
            }
            if bytes[index] == b'"' {
                return index + 1;
            }
            index += 1;
        }
        return bytes.len();
    }
    if bytes[start] == b'\'' {
        if next == Some(b'\\') {
            let end = bytes[start + 2..]
                .iter()
                .take(6)
                .position(|byte| *byte == b'\'');
            if let Some(offset) = end {
                return start + 2 + offset + 1;
            }
            return start + 1;
        }
        if start + 2 < bytes.len() && bytes[start + 2] == b'\'' {
            return start + 3;
        }
        return start + 1;
    }
    start
}

fn find_matching(text: &str, open_index: usize, open: u8, close: u8) -> Result<usize, String> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut index = open_index;
    while index < bytes.len() {
        let skipped = skip_non_code(bytes, index);
        if skipped != index {
            index = skipped;
            continue;
        }
        if bytes[index] == open {
            depth += 1;
        } else if bytes[index] == close {
            depth -= 1;
            if depth == 0 {
                return Ok(index);
            }
        }
        index += 1;
    }
    Err(format!("unbalanced {}", open as char))
}

fn replace_self_tokens(body: &str) -> String {
    let bytes = body.as_bytes();
    let mut out = String::with_capacity(body.len());
    let mut index = 0usize;
    while index < bytes.len() {
        let skipped = skip_non_code(bytes, index);
        if skipped != index {
            out.push_str(&body[index..skipped]);
            index = skipped;
            continue;
        }
        if is_ident_start(bytes[index]) {
            let mut end = index + 1;
            while end < bytes.len() && is_ident_continue(bytes[end]) {
                end += 1;
            }
            if &body[index..end] == "self" {
                out.push_str("__self");
            } else {
                out.push_str(&body[index..end]);
            }
            index = end;
            continue;
        }
        let ch = body[index..].chars().next().unwrap_or('\0');
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

fn skip_ws_and_comments(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut index = start;
    while index < bytes.len() {
        let skipped = skip_non_code(bytes, index);
        if skipped != index {
            index = skipped;
            continue;
        }
        if bytes[index].is_ascii_whitespace() {
            index += 1;
            continue;
        }
        break;
    }
    index
}

fn contains_word(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        let skipped = skip_non_code(bytes, index);
        if skipped != index {
            index = skipped;
            continue;
        }
        if let Some((ident, end)) = parse_ident(text, index) {
            if ident == word {
                return true;
            }
            index = end;
            continue;
        }
        index += 1;
    }
    false
}

fn public_modules(lib_source: &str) -> Vec<String> {
    let bytes = lib_source.as_bytes();
    let mut modules = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let skipped = skip_non_code(bytes, index);
        if skipped != index {
            index = skipped;
            continue;
        }
        if !bytes[index..].starts_with(b"pub") {
            index += 1;
            continue;
        }
        let end_pub = index + 3;
        if end_pub < bytes.len() && is_ident_continue(bytes[end_pub]) {
            index = end_pub;
            continue;
        }
        let mut cursor = skip_ws_and_comments(lib_source, end_pub);
        if !lib_source.as_bytes()[cursor..].starts_with(b"mod") {
            index = end_pub;
            continue;
        }
        cursor = skip_ws_and_comments(lib_source, cursor + 3);
        if let Some((name, end)) = parse_ident(lib_source, cursor) {
            let after = skip_ws_and_comments(lib_source, end);
            if lib_source.as_bytes().get(after) == Some(&b';') {
                modules.push(name);
                index = after + 1;
                continue;
            }
        }
        index = end_pub;
    }
    modules
}

fn extract_struct_block(source: &str, type_name: &str) -> Result<(String, usize, usize), String> {
    let bytes = source.as_bytes();
    let mut search = 0usize;
    while let Some(offset) = source[search..].find("pub") {
        let start = search + offset;
        let after_pub = start + 3;
        if after_pub < bytes.len() && is_ident_continue(bytes[after_pub]) {
            search = after_pub;
            continue;
        }
        let mut cursor = skip_ws_and_comments(source, after_pub);
        if !bytes[cursor..].starts_with(b"struct") {
            search = after_pub;
            continue;
        }
        cursor = skip_ws_and_comments(source, cursor + 6);
        let Some((name, end)) = parse_ident(source, cursor) else {
            search = after_pub;
            continue;
        };
        if name != type_name {
            search = end;
            continue;
        }
        let mut body = end;
        let open = loop {
            if body >= bytes.len() {
                return Err("controller struct has no body".to_string());
            }
            let skipped = skip_non_code(bytes, body);
            if skipped != body {
                body = skipped;
                continue;
            }
            if bytes[body] == b'{' {
                break body;
            }
            if bytes[body] == b';' {
                return Err("controller struct has no body".to_string());
            }
            body += 1;
        };
        let close = find_matching(source, open, b'{', b'}')?;
        return Ok((source[start..=close].to_string(), start, close + 1));
    }
    Err("controller struct not found".to_string())
}

fn strip_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        let skipped = skip_non_code(bytes, index);
        if skipped != index {
            if bytes[index] == b'"' || bytes[index] == b'\'' {
                out.extend_from_slice(&bytes[index..skipped]);
            }
            index = skipped;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn simple_ctx_struct(struct_block: &str) -> bool {
    let Some(open) = struct_block.find('{') else {
        return false;
    };
    let Some(close) = struct_block.rfind('}') else {
        return false;
    };
    let inside = strip_comments(&struct_block[open + 1..close]);
    let fields: Vec<&str> = inside
        .split(',')
        .map(str::trim)
        .filter(|field| !field.is_empty())
        .collect();
    if fields.len() != 1 {
        return false;
    }
    let Some((name, ty)) = fields[0].split_once(':') else {
        return false;
    };
    if name.trim() != "ctx" {
        return false;
    }
    let ty = ty.trim();
    let ty = ty.strip_prefix("::").unwrap_or(ty);
    let segments: Vec<&str> = ty.split("::").map(str::trim).collect();
    !segments.is_empty()
        && segments.iter().all(|segment| is_identifier(segment))
        && segments.last() == Some(&"Context")
}

fn find_controller_attr(source: &str) -> Result<(usize, usize), String> {
    let bytes = source.as_bytes();
    let mut found: Vec<(usize, usize)> = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let skipped = skip_non_code(bytes, index);
        if skipped != index {
            index = skipped;
            continue;
        }
        if bytes[index] == b'#' {
            let mut cursor = skip_ws_and_comments(source, index + 1);
            if bytes.get(cursor) == Some(&b'[') {
                cursor = skip_ws_and_comments(source, cursor + 1);
                if bytes[cursor..].starts_with(b"iron::controller") {
                    let after = skip_ws_and_comments(source, cursor + "iron::controller".len());
                    if bytes.get(after) == Some(&b']') {
                        found.push((index, after + 1));
                    }
                }
            }
        }
        index += 1;
    }
    if found.len() != 1 {
        return Err(format!(
            "expected one #[iron::controller], found {}",
            found.len()
        ));
    }
    Ok(found[0])
}

fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_controller(source: &str) -> Result<ParsedController, String> {
    let bytes = source.as_bytes();
    let mut type_name = None;
    let mut search = 0usize;
    while let Some(offset) = source[search..].find("pub") {
        let start = search + offset;
        let after_pub = start + 3;
        if after_pub < bytes.len() && is_ident_continue(bytes[after_pub]) {
            search = after_pub;
            continue;
        }
        let mut cursor = skip_ws_and_comments(source, after_pub);
        if !bytes[cursor..].starts_with(b"struct") {
            search = after_pub;
            continue;
        }
        cursor = skip_ws_and_comments(source, cursor + 6);
        if let Some((name, _)) = parse_ident(source, cursor) {
            type_name = Some(name);
            break;
        }
        search = after_pub;
    }
    let type_name = type_name.ok_or_else(|| "no public controller struct".to_string())?;
    let (struct_block, _, _) = extract_struct_block(source, &type_name)?;
    let (attr_start, attr_end) = find_controller_attr(source)?;
    let mut cursor = skip_ws_and_comments(source, attr_end);
    if !bytes[cursor..].starts_with(b"impl") {
        return Err("controller attribute is not followed by a simple impl block".to_string());
    }
    cursor = skip_ws_and_comments(source, cursor + 4);
    let Some((impl_type, end)) = parse_ident(source, cursor) else {
        return Err("controller impl has no type".to_string());
    };
    if impl_type != type_name {
        return Err("controller impl type mismatch".to_string());
    }
    cursor = skip_ws_and_comments(source, end);
    if bytes.get(cursor) != Some(&b'{') {
        return Err("controller impl has no body".to_string());
    }
    let open_brace = cursor;
    let close_brace = find_matching(source, open_brace, b'{', b'}')?;
    let block = &source[open_brace + 1..close_brace];
    let block_bytes = block.as_bytes();
    let mut actions = Vec::new();
    let mut pos = 0usize;
    loop {
        pos = skip_ws_and_comments(block, pos);
        if pos >= block_bytes.len() {
            break;
        }
        if !block_bytes[pos..].starts_with(b"async") {
            return Err("unsupported non-method item in controller impl".to_string());
        }
        pos += 5;
        pos = skip_ws_and_comments(block, pos);
        if !block_bytes[pos..].starts_with(b"fn") {
            return Err("unsupported action syntax in controller impl".to_string());
        }
        pos += 2;
        pos = skip_ws_and_comments(block, pos);
        let Some((name, end)) = parse_ident(block, pos) else {
            return Err("unsupported action name in controller impl".to_string());
        };
        pos = skip_ws_and_comments(block, end);
        if block_bytes.get(pos) != Some(&b'(') {
            return Err("unsupported action parameters".to_string());
        }
        let params_start = pos + 1;
        let mut close_paren = None;
        let mut scan = params_start;
        while scan < block_bytes.len() {
            if block_bytes[scan] == b')' {
                close_paren = Some(scan);
                break;
            }
            if block_bytes[scan] == b'(' {
                return Err("unsupported nested action parameters".to_string());
            }
            scan += 1;
        }
        let Some(close_paren) = close_paren else {
            return Err("unbalanced action parameters".to_string());
        };
        let params = collapse_ws(&block[params_start..close_paren]);
        if params != "&mut self" {
            return Err(format!("unsupported action parameters: {params}"));
        }
        pos = skip_ws_and_comments(block, close_paren + 1);
        let return_type = if block_bytes[pos..].starts_with(b"->") {
            pos += 2;
            let start = pos;
            let mut brace = None;
            while pos < block_bytes.len() {
                let skipped = skip_non_code(block_bytes, pos);
                if skipped != pos {
                    pos = skipped;
                    continue;
                }
                if block_bytes[pos] == b'{' {
                    brace = Some(pos);
                    break;
                }
                if block_bytes[pos] == b';' {
                    break;
                }
                pos += 1;
            }
            let Some(brace) = brace else {
                return Err("unsupported action return type".to_string());
            };
            let ty = collapse_ws(&block[start..brace]);
            pos = brace;
            ty
        } else {
            "Result<Response>".to_string()
        };
        if !contains_word(&return_type, "Response") {
            return Err(format!("unsupported action return type: {return_type}"));
        }
        if block_bytes.get(pos) != Some(&b'{') {
            return Err("unsupported action body".to_string());
        }
        let body_open = pos;
        let body_close = find_matching(block, body_open, b'{', b'}')?;
        actions.push(Action {
            name,
            params,
            return_type,
            body: block[body_open + 1..body_close].to_string(),
        });
        pos = body_close + 1;
    }
    if actions.is_empty() {
        return Err("controller impl has no supported async actions".to_string());
    }
    Ok(ParsedController {
        type_name,
        struct_block,
        actions,
        attr_start,
        close_brace,
    })
}

fn generate_expanded_controller(source: &str, parsed: &ParsedController) -> String {
    let result_ty = "::std::result::Result<::iron::Response, ::iron::Error>";
    let type_name = &parsed.type_name;
    let mut implementation = format!("impl {type_name} {{\n");
    for (index, method) in parsed.actions.iter().enumerate() {
        implementation.push_str(&format!(
            "    #[allow(dead_code)]\n    pub fn __iron_hot_impl_{index}<'life>(__this: &'life mut Self)\n        -> ::core::pin::Pin<::std::boxed::Box<dyn ::core::future::Future<Output = {result_ty}> + ::core::marker::Send + 'life>> {{\n        ::std::boxed::Box::pin(async move {{\n            let mut __self = __this;\n            let __ret: {result_ty} = {{\n{}\n            }};\n            __ret\n        }})\n    }}\n",
            replace_self_tokens(&method.body)
        ));
    }
    implementation.push_str("}\n");
    for (index, _) in parsed.actions.iter().enumerate() {
        implementation.push_str(&format!(
            "#[no_mangle]\npub extern \"Rust\" fn __iron_hot_action_{index}<'life>(__this: &'life mut {type_name})\n    -> ::core::pin::Pin<::std::boxed::Box<dyn ::core::future::Future<Output = {result_ty}> + ::core::marker::Send + 'life>> {{\n    {type_name}::__iron_hot_impl_{index}(__this)\n}}\n"
        ));
    }
    let mut out = String::with_capacity(source.len() + implementation.len());
    out.push_str(&source[..parsed.attr_start]);
    out.push_str(&implementation);
    out.push_str(&source[parsed.close_brace + 1..]);
    out
}

fn generate_stub_home(type_name: &str, action_names: &[String]) -> String {
    let result_ty = "::std::result::Result<::iron::Response, ::iron::Error>";
    let mut text = format!(
        "pub struct {type_name} {{ ctx: ::iron::Context }}\nextern \"C\" {{\n    fn __iron_hot_slot(index: usize) -> usize;\n}}\n"
    );
    text.push_str(&format!(
        "impl ::iron::Controller for {type_name} {{\n    fn new(__context: ::iron::Context) -> Self {{ Self {{ ctx: __context }} }}\n    fn context(&self) -> &::iron::Context {{ &self.ctx }}\n    fn context_mut(&mut self) -> &mut ::iron::Context {{ &mut self.ctx }}\n"
    ));
    for (index, name) in action_names.iter().enumerate() {
        text.push_str(&format!(
            "    #[inline(never)]\n    fn {name}<'life0, 'async_trait>(&'life0 mut self)\n        -> ::core::pin::Pin<::std::boxed::Box<dyn ::core::future::Future<Output = {result_ty}> + ::core::marker::Send + 'async_trait>>\n        where 'life0: 'async_trait, Self: 'async_trait {{\n        type __IronHotAction = for<'slot> fn(&'slot mut {type_name})\n            -> ::core::pin::Pin<::std::boxed::Box<dyn ::core::future::Future<Output = {result_ty}> + ::core::marker::Send + 'slot>>;\n        let __slot = unsafe {{ __iron_hot_slot({index}) }};\n        if __slot != 0 {{\n            let __action: __IronHotAction = unsafe {{ ::core::mem::transmute(__slot) }};\n            return __action(self);\n        }}\n        ::std::boxed::Box::pin(async move {{\n            let _ = &mut *self;\n            self.ctx.render()\n        }})\n    }}\n"
        ));
    }
    text.push_str("}\n");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTROLLER: &str = r#"use iron::prelude::*;
use crate::models::Note;
pub const EDITION: &str = "v1";
pub struct HomeController {
    ctx: Context,
}
#[iron::controller]
impl HomeController {
    async fn index(&mut self) -> Result<Response> {
        let _note: Option<Note> = None;
        self.ctx.assign("edition", json!(EDITION));
        self.ctx.render()
    }
}
"#;

    #[test]
    fn expands_a_simple_controller_and_keeps_the_edition() {
        let parsed = parse_controller(CONTROLLER).expect("parse");
        assert_eq!(parsed.type_name, "HomeController");
        assert_eq!(parsed.actions.len(), 1);
        assert_eq!(parsed.actions[0].name, "index");
        assert!(simple_ctx_struct(&parsed.struct_block));
        let expanded = generate_expanded_controller(CONTROLLER, &parsed);
        assert!(expanded.contains("impl HomeController"));
        assert!(expanded.contains("pub const EDITION: &str = \"v1\";"));
        assert!(expanded.contains("let mut __self = __this;"));
        assert!(expanded.contains("__self.ctx.render()"));
        assert!(expanded.contains("pub extern \"Rust\" fn __iron_hot_action_0"));
        assert!(!expanded.contains("#[iron::controller]"));
        let stub = generate_stub_home("HomeController", &["index".to_string()]);
        assert!(stub.contains("fn __iron_hot_slot(index: usize) -> usize"));
        assert!(stub.contains("let __slot = unsafe { __iron_hot_slot(0) }"));
        assert!(!stub.contains("static mut __iron_hot_slot"));
        assert!(stub.contains("let __action: __IronHotAction"));
    }

    #[test]
    fn literal_only_changes_extracts_same_length_string_edits() {
        let edited = CONTROLLER.replace("\"v1\"", "\"v2\"");
        let patches = literal_only_changes(CONTROLLER, &edited).expect("literal edit");
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0].old, b"v1");
        assert_eq!(patches[0].new, b"v2");
        assert!(literal_only_changes(CONTROLLER, CONTROLLER).is_none());
    }

    #[test]
    fn literal_only_changes_rejects_code_length_escape_and_duplicate_edits() {
        let longer = CONTROLLER.replace("\"v1\"", "\"v10\"");
        assert!(literal_only_changes(CONTROLLER, &longer).is_none());
        let code = CONTROLLER.replace("self.ctx.render()", "self.ctx.render()?");
        assert!(literal_only_changes(CONTROLLER, &code).is_none());
        let escaped = CONTROLLER.replace("\"v1\"", "\"v\\u{32}\"");
        assert!(literal_only_changes(CONTROLLER, &escaped).is_none());
        let raw = CONTROLLER.replace("\"v1\"", "r\"v1\"");
        assert!(literal_only_changes(CONTROLLER, &raw).is_none());
        let duplicate = CONTROLLER.replace(
            "self.ctx.render()",
            "self.ctx.assign(\"v1\", json!(\"v1\"));\n        self.ctx.render()",
        );
        let duplicate_edit = duplicate.replace("\"v1\"", "\"v2\"");
        assert!(literal_only_changes(&duplicate, &duplicate_edit).is_none());
        let comment = CONTROLLER.replace("use iron::prelude::*;", "// v1\nuse iron::prelude::*;");
        assert!(literal_only_changes(CONTROLLER, &comment).is_none());
        let whitespace = CONTROLLER.replace("ctx: Context,", "ctx:  Context,");
        assert!(literal_only_changes(CONTROLLER, &whitespace).is_none());
    }

    #[test]
    fn rejects_unsupported_controller_shapes() {
        let mut source = CONTROLLER.to_string();
        source = source.replace("ctx: Context,", "ctx: Context,\n    extra: i32,");
        let parsed = parse_controller(&source).expect("parse");
        assert!(!simple_ctx_struct(&parsed.struct_block));
        let bad_params = CONTROLLER.replace(
            "async fn index(&mut self)",
            "async fn index(&mut self, id: i32)",
        );
        assert!(parse_controller(&bad_params).is_err());
        let bad_attr = CONTROLLER.replace("#[iron::controller]", "#[iron::controller]\n#[other]");
        assert!(parse_controller(&bad_attr).is_err());
    }

    #[test]
    fn discovers_the_single_controller_and_guards_changes() {
        let root = std::env::temp_dir().join(format!("iron-hot-slice-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let src = root.join("src");
        std::fs::create_dir_all(src.join("controllers")).unwrap();
        std::fs::create_dir_all(src.join("models")).unwrap();
        std::fs::create_dir_all(src.join("migrations")).unwrap();
        std::fs::write(
            src.join("lib.rs"),
            "pub mod controllers;\npub mod migrations;\npub mod models;\npub mod routes;\n",
        )
        .unwrap();
        std::fs::write(
            src.join("controllers/mod.rs"),
            "pub mod home;\npub use home::HomeController;\n",
        )
        .unwrap();
        std::fs::write(src.join("controllers/home.rs"), CONTROLLER).unwrap();
        std::fs::write(
            src.join("routes.rs"),
            "use crate::controllers::HomeController;\npub fn draw(_: &mut iron::Application) {}\n",
        )
        .unwrap();
        std::fs::write(src.join("models/mod.rs"), "pub struct Note;\n").unwrap();
        std::fs::write(
            src.join("migrations/mod.rs"),
            "pub fn all() -> Vec<iron::Migration> { Vec::new() }\n",
        )
        .unwrap();
        let mut plan = discover(&root).expect("discover");
        assert_eq!(plan.controller_rel, "controllers/home.rs");
        assert_eq!(plan.mod_name, "home");
        assert_eq!(plan.type_name, "HomeController");
        assert_eq!(plan.action_names[0], "index");
        let generated = root.join("generated.rs");
        let edited = CONTROLLER.replace("\"v1\"", "\"v2\"");
        std::fs::write(plan.controller_abs.clone(), &edited).unwrap();
        let snapshot = match plan.guard_change(&root, &generated).expect("guard") {
            HotChange::Controller(snapshot) => snapshot,
            HotChange::Routes(_) => panic!("controller edit reported as routes"),
        };
        let written = std::fs::read_to_string(&generated).unwrap();
        assert!(written.contains("\"v2\""));
        plan.baseline = snapshot;
        let layout = edited.replace("ctx: Context,", "ctx: Context,\n    extra: i32,");
        std::fs::write(&plan.controller_abs, &layout).unwrap();
        assert!(plan
            .guard_change(&root, &generated)
            .unwrap_err()
            .contains("struct layout"));
        std::fs::write(&plan.controller_abs, &edited).unwrap();
        let routes_file = src.join("routes.rs");
        let routes_edit = "use crate::controllers::HomeController;\n// route edit\npub fn draw(_: &mut iron::Application) {}\n";
        std::fs::write(&routes_file, routes_edit).unwrap();
        let routes_snapshot = match plan.guard_change(&root, &generated).expect("routes guard") {
            HotChange::Routes(snapshot) => snapshot,
            HotChange::Controller(_) => panic!("routes edit reported as controller"),
        };
        assert_ne!(
            routes_snapshot.get(ROUTES_REL),
            plan.baseline.get(ROUTES_REL)
        );
        plan.baseline = routes_snapshot;
        std::fs::write(src.join("models/mod.rs"), "pub struct Note;\n// edit\n").unwrap();
        assert!(plan
            .guard_change(&root, &generated)
            .unwrap_err()
            .contains("not controller-only or routes-only"));
        let stub_path = root.join("stub_home.rs");
        let routes_source = plan.routes_lib_source("reference", &stub_path, &routes_file);
        assert!(routes_source.contains("pub extern \"Rust\" fn __iron_hot_routes"));
        assert!(routes_source.contains("routes::draw(__app)"));
        assert!(routes_source.contains("pub use reference::models::*;"));
        let scaffold_source = plan.scaffold_lib_source("reference", &stub_path, &routes_file);
        assert!(scaffold_source.contains("__iron_hot_routes_slot()"));
        assert!(scaffold_source.contains("__draw(&mut app)"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
