//! Guarded hot slices for fast dev reloads.
//!
//! The hot plan discovers every simple controller listed in
//! `src/controllers/mod.rs` and
//! `routes.rs`. A controller edit is expanded from `#[iron::controller]` into
//! action wrappers (`__iron_hot_action_N`) that read the host-owned dispatch
//! slots; a routes edit compiles `routes::draw` as `__iron_hot_routes`. Both
//! slices compile to object files against a prebuilt scaffold with the same
//! hot compile flags and are mapped into the host (`thin_host.rs`); the
//! scaffold calls `__iron_hot_routes_slot` when a route image is active. Each
//! controller gets a fixed range of action slots, and an edit to any one
//! controller or to `routes.rs` is accepted; other edits, struct layout
//! changes, action signature changes or unsupported shapes fall back to the
//! full plugin path.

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
    Controller {
        rel: String,
        snapshot: BTreeMap<String, Vec<u8>>,
    },
    Routes(BTreeMap<String, Vec<u8>>),
    /// The source tree matches the last successful baseline (for example a
    /// revert after a failed edit). Restore generated files and keep serving.
    Unchanged,
}

#[derive(Debug, Clone)]
pub(super) struct ControllerEntry {
    pub(super) rel: String,
    pub(super) abs: PathBuf,
    pub(super) mod_name: String,
    pub(super) type_name: String,
    pub(super) struct_block: String,
    pub(super) signatures: Vec<String>,
    pub(super) action_names: Vec<String>,
    pub(super) slot_base: usize,
}

#[derive(Debug, Clone)]
pub(super) struct HotPlan {
    pub(super) controllers: Vec<ControllerEntry>,
    pub(super) modules: Vec<String>,
    pub(super) baseline: BTreeMap<String, Vec<u8>>,
}

impl HotPlan {
    pub(super) fn action_count(&self) -> usize {
        self.controllers
            .iter()
            .map(|controller| controller.action_names.len())
            .sum()
    }

    fn generated_path(&self, index: usize, generated_dir: &Path) -> PathBuf {
        generated_dir.join(format!("generated-{}.rs", self.controllers[index].mod_name))
    }

    fn stub_path(&self, index: usize, stub_dir: &Path) -> PathBuf {
        stub_dir.join(format!("stub-{}.rs", self.controllers[index].mod_name))
    }

    pub(super) fn write_stub_files(&self, stub_dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(stub_dir).map_err(|error| error.to_string())?;
        for (index, controller) in self.controllers.iter().enumerate() {
            let source = generate_stub_controller(
                &controller.type_name,
                &controller.action_names,
                controller.slot_base,
            );
            std::fs::write(self.stub_path(index, stub_dir), source)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub(super) fn write_generated_controllers(&self, generated_dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(generated_dir).map_err(|error| error.to_string())?;
        for index in 0..self.controllers.len() {
            self.write_generated_controller(index, generated_dir)?;
        }
        Ok(())
    }

    fn write_generated_controller(&self, index: usize, generated_dir: &Path) -> Result<(), String> {
        let controller = self
            .controllers
            .get(index)
            .ok_or_else(|| "controller index is out of range".to_string())?;
        let source = self
            .baseline
            .get(&controller.rel)
            .ok_or_else(|| format!("controller {} is missing from the baseline", controller.rel))
            .and_then(|bytes| {
                std::str::from_utf8(bytes)
                    .map(str::to_string)
                    .map_err(|error| format!("controller source is not UTF-8: {error}"))
            })?;
        let expanded = self.expanded_controller(index, &source)?;
        std::fs::create_dir_all(generated_dir).map_err(|error| error.to_string())?;
        std::fs::write(self.generated_path(index, generated_dir), expanded)
            .map_err(|error| error.to_string())
    }

    /// Rewrite one generated controller from the last successful baseline so a
    /// failed compile cannot leave a broken file behind for a later edit.
    pub(super) fn restore_generated_controller(
        &self,
        rel: &str,
        generated_dir: &Path,
    ) -> Result<(), String> {
        if let Some(index) = self
            .controllers
            .iter()
            .position(|controller| controller.rel == rel)
        {
            self.write_generated_controller(index, generated_dir)?;
        }
        Ok(())
    }

    /// Rewrite every generated controller from the baseline (revert path).
    pub(super) fn restore_generated_controllers(&self, generated_dir: &Path) -> Result<(), String> {
        self.write_generated_controllers(generated_dir)
    }

    fn expanded_controller(&self, index: usize, source: &str) -> Result<String, String> {
        let controller = self
            .controllers
            .get(index)
            .ok_or_else(|| "controller index is out of range".to_string())?;
        let parsed = parse_controller(source)?;
        if parsed.type_name != controller.type_name {
            return Err("controller type renamed".to_string());
        }
        if collapse_ws(&parsed.struct_block) != controller.struct_block {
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
        if sigs != controller.signatures {
            return Err("controller action signatures changed".to_string());
        }
        Ok(generate_expanded_controller(
            source,
            &parsed,
            controller.slot_base,
        ))
    }

    /// Check that only one controller or the route table changed. A controller
    /// change is expanded and written to its generated file; a routes change
    /// needs no generated file.
    pub(super) fn guard_change(
        &self,
        app_root: &Path,
        generated_dir: &Path,
    ) -> Result<HotChange, String> {
        let current = snapshot_tree(&app_root.join("src"))?;
        let keys: BTreeSet<&String> = self.baseline.keys().chain(current.keys()).collect();
        let changed: Vec<&String> = keys
            .into_iter()
            .filter(|rel| self.baseline.get(*rel) != current.get(*rel))
            .collect();
        if changed.is_empty() {
            return Ok(HotChange::Unchanged);
        }
        if changed.len() == 1 && changed[0].as_str() == ROUTES_REL {
            return Ok(HotChange::Routes(current));
        }
        if changed.len() == 1 {
            if let Some(index) = self
                .controllers
                .iter()
                .position(|controller| controller.rel == *changed[0])
            {
                let source = std::fs::read_to_string(&self.controllers[index].abs)
                    .map_err(|error| format!("controller read: {error}"))?;
                let expanded = self.expanded_controller(index, &source)?;
                std::fs::create_dir_all(generated_dir).map_err(|error| error.to_string())?;
                std::fs::write(self.generated_path(index, generated_dir), expanded)
                    .map_err(|error| error.to_string())?;
                return Ok(HotChange::Controller {
                    rel: self.controllers[index].rel.clone(),
                    snapshot: current,
                });
            }
        }
        let names: Vec<&str> = changed.iter().map(|name| name.as_str()).collect();
        Err(format!(
            "changed files [{}] are not controller-only or routes-only",
            names.join(", ")
        ))
    }

    fn controllers_module(&self, paths: &[PathBuf], app_crate: &str) -> String {
        let mut out = String::from("pub mod controllers {\n");
        for (controller, path) in self.controllers.iter().zip(paths.iter()) {
            out.push_str(&format!(
                "    #[path = \"{}\"]\n    pub mod {};\n    pub use {}::{};\n",
                forward_path(path),
                controller.mod_name,
                controller.mod_name,
                controller.type_name
            ));
        }
        // Controllers outside the simple hot shape stay compiled in the base
        // app crate. Re-export them so routes and scaffolds can still name
        // them while the supported controllers hot compile.
        out.push_str(&format!("    pub use {app_crate}::controllers::*;\n"));
        out.push_str("}\n");
        out
    }

    pub(super) fn hot_lib_source(&self, app_crate: &str, generated_dir: &Path) -> String {
        let paths: Vec<PathBuf> = (0..self.controllers.len())
            .map(|index| self.generated_path(index, generated_dir))
            .collect();
        let controllers = self.controllers_module(&paths, app_crate);
        let aliases = aliases_source(&self.modules, app_crate);
        format!(
            "#![allow(warnings)]\nuse iron::prelude::*;\n{controllers}{aliases}pub use {app_crate}::*;\n"
        )
    }

    pub(super) fn scaffold_lib_source(
        &self,
        app_crate: &str,
        stub_dir: &Path,
        routes_path: &Path,
    ) -> String {
        let stub_paths: Vec<PathBuf> = (0..self.controllers.len())
            .map(|index| self.stub_path(index, stub_dir))
            .collect();
        let controllers = self.controllers_module(&stub_paths, app_crate);
        let aliases = aliases_source(&self.modules, app_crate);
        let routes = forward_path(routes_path);
        let mut out = format!(
            "#![allow(warnings)]\nuse iron::prelude::*;\n{controllers}{aliases}pub use {app_crate}::*;\n#[path = \"{routes}\"]\npub mod routes;\nuse iron::application::AppServices as __IronThinServices;\nextern \"C\" {{ fn __iron_hot_routes_slot() -> usize; }}\n"
        );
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

    /// Source for the route-table hot slice: stubs for every controller (so
    /// route entries dispatch through the host action slots), the module
    /// aliases and `routes.rs` itself as an exported `__iron_hot_routes`
    /// wrapper.
    pub(super) fn routes_lib_source(
        &self,
        app_crate: &str,
        stub_dir: &Path,
        routes_path: &Path,
    ) -> String {
        let stub_paths: Vec<PathBuf> = (0..self.controllers.len())
            .map(|index| self.stub_path(index, stub_dir))
            .collect();
        let controllers = self.controllers_module(&stub_paths, app_crate);
        let aliases = aliases_source(&self.modules, app_crate);
        let routes = forward_path(routes_path);
        format!(
            "#![allow(warnings)]\nuse iron::prelude::*;\n{controllers}{aliases}pub use {app_crate}::*;\n#[path = \"{routes}\"]\npub mod routes;\n#[no_mangle]\npub extern \"Rust\" fn __iron_hot_routes(__app: &mut Application) {{\n    routes::draw(__app);\n}}\n"
        )
    }
}

/// One string-literal byte change that can be patched in compiled objects
/// without running rustc. Both decoded values have the same byte length, so
/// every code pointer and length immediate stays valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LiteralPatch {
    pub(super) old: Vec<u8>,
    pub(super) new: Vec<u8>,
}

enum SourceToken<'a> {
    Code(&'a [u8]),
    Plain {
        start: usize,
        raw: &'a [u8],
        inner: &'a [u8],
        escaped: bool,
        raw_string: bool,
    },
    Other {
        raw: &'a [u8],
        inner: &'a [u8],
    },
}

fn hex_digit(byte: u8) -> Option<u32> {
    match byte {
        b'0'..=b'9' => Some((byte - b'0') as u32),
        b'a'..=b'f' => Some((byte - b'a' + 10) as u32),
        b'A'..=b'F' => Some((byte - b'A' + 10) as u32),
        _ => None,
    }
}

/// Decode a Rust string literal body into the bytes rustc stores in the
/// binary. Returns `None` for an unsupported escape so the caller keeps the
/// normal compile path.
fn decode_plain_literal(inner: &[u8], escaped: bool, raw_string: bool) -> Option<Vec<u8>> {
    if raw_string || !escaped {
        return Some(inner.to_vec());
    }
    let mut out = Vec::with_capacity(inner.len());
    let mut index = 0usize;
    while index < inner.len() {
        if inner[index] != b'\\' {
            out.push(inner[index]);
            index += 1;
            continue;
        }
        index += 1;
        let escape = *inner.get(index)?;
        index += 1;
        match escape {
            b'\\' => out.push(b'\\'),
            b'"' => out.push(b'"'),
            b'\'' => out.push(b'\''),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'0' => out.push(0),
            b'x' => {
                let high = hex_digit(*inner.get(index)?)?;
                let low = hex_digit(*inner.get(index + 1)?)?;
                let value = high * 16 + low;
                if value > 0x7f {
                    return None;
                }
                out.push(value as u8);
                index += 2;
            }
            b'u' => {
                if inner.get(index) != Some(&b'{') {
                    return None;
                }
                index += 1;
                let mut value = 0u32;
                let mut digits = 0usize;
                while let Some(&byte) = inner.get(index) {
                    if byte == b'}' {
                        break;
                    }
                    if byte != b'_' {
                        value = value.checked_mul(16)?.checked_add(hex_digit(byte)?)?;
                        digits += 1;
                        if digits > 6 {
                            return None;
                        }
                    }
                    index += 1;
                }
                if inner.get(index) != Some(&b'}') || digits == 0 {
                    return None;
                }
                index += 1;
                let ch = char::from_u32(value)?;
                let mut buffer = [0u8; 4];
                out.extend_from_slice(ch.encode_utf8(&mut buffer).as_bytes());
            }
            b'\n' => {
                while let Some(&byte) = inner.get(index) {
                    if !byte.is_ascii_whitespace() {
                        break;
                    }
                    index += 1;
                }
            }
            b'\r' => {
                if inner.get(index) == Some(&b'\n') {
                    index += 1;
                }
                while let Some(&byte) = inner.get(index) {
                    if !byte.is_ascii_whitespace() {
                        break;
                    }
                    index += 1;
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

/// Return same-length decoded literal replacements when `old` and `new` differ
/// only inside string literals (plain, escaped, or raw `str` literals). Length
/// changes, byte/C strings, const/static shapes and compile-time uses return
/// `None` so the caller keeps the normal rustc path. Every other source byte,
/// including comments and whitespace, must match. Only direct
/// `const NAME: &str = "...";` initializers whose constant is passed as a bare
/// runtime argument are accepted; anything that can use the value at compile
/// time (other const/static items, patterns, attributes, const blocks/functions,
/// method/index uses or local macros) returns `None` so the caller keeps the
/// normal rustc path.
pub(super) fn literal_only_changes(old: &str, new: &str) -> Option<Vec<LiteralPatch>> {
    if old == new {
        return None;
    }
    let old_tokens = tokenize_rust(old)?;
    let new_tokens = tokenize_rust(new)?;
    if old_tokens.len() != new_tokens.len() {
        return None;
    }
    let old_literals: Vec<Vec<u8>> = old_tokens
        .iter()
        .filter_map(|token| match token {
            SourceToken::Plain {
                inner,
                escaped,
                raw_string,
                ..
            } => decode_plain_literal(inner, *escaped, *raw_string),
            SourceToken::Other { inner, .. } => Some(inner.to_vec()),
            SourceToken::Code(_) => None,
        })
        .collect();
    let mut patches = Vec::new();
    let mut changed_literals = Vec::new();
    for (left, right) in old_tokens.iter().zip(new_tokens.iter()) {
        match (left, right) {
            (SourceToken::Code(a), SourceToken::Code(b)) => {
                if a != b {
                    return None;
                }
            }
            (
                SourceToken::Plain {
                    start: old_start,
                    raw: old_raw,
                    inner: old_inner,
                    escaped: old_escaped,
                    raw_string: old_raw_string,
                },
                SourceToken::Plain {
                    raw: new_raw,
                    inner: new_inner,
                    escaped: new_escaped,
                    raw_string: new_raw_string,
                    ..
                },
            ) => {
                if old_raw == new_raw {
                    continue;
                }
                let old_decoded = decode_plain_literal(old_inner, *old_escaped, *old_raw_string)?;
                let new_decoded = decode_plain_literal(new_inner, *new_escaped, *new_raw_string)?;
                if old_decoded.is_empty()
                    || old_decoded.len() != new_decoded.len()
                    || old_decoded == new_decoded
                {
                    return None;
                }
                if old_inner.contains(&b'\n')
                    || old_inner.contains(&b'\r')
                    || new_inner.contains(&b'\n')
                    || new_inner.contains(&b'\r')
                {
                    return None;
                }
                let mut occurrences = 0usize;
                for literal in &old_literals {
                    if literal == &old_decoded {
                        occurrences += 1;
                    } else if literal
                        .windows(old_decoded.len())
                        .any(|window| window == old_decoded.as_slice())
                    {
                        return None;
                    }
                }
                if occurrences != 1 {
                    return None;
                }
                changed_literals.push((*old_start, *old_start + old_raw.len()));
                patches.push(LiteralPatch {
                    old: old_decoded,
                    new: new_decoded,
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
    if patches.is_empty() {
        return None;
    }
    literal_patch_guard(old, &changed_literals)?;
    Some(patches)
}

fn masked_code(source: &str) -> Option<Vec<u8>> {
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    let mut index = 0usize;
    while index < bytes.len() {
        let end = if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'/') {
            match bytes[index + 2..].iter().position(|byte| *byte == b'\n') {
                Some(offset) => index + 2 + offset + 1,
                None => bytes.len(),
            }
        } else if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
            let mut depth = 1usize;
            let mut cursor = index + 2;
            while cursor < bytes.len() && depth > 0 {
                if bytes[cursor] == b'/' && bytes.get(cursor + 1) == Some(&b'*') {
                    depth += 1;
                    cursor += 2;
                } else if bytes[cursor] == b'*' && bytes.get(cursor + 1) == Some(&b'/') {
                    depth -= 1;
                    cursor += 2;
                } else {
                    cursor += 1;
                }
            }
            cursor
        } else if bytes[index] == b'\'' {
            match char_literal_end(bytes, index) {
                Some(end) => end,
                None => {
                    index += 1;
                    continue;
                }
            }
        } else if let Some((end, _)) = string_literal_at(source, index) {
            end
        } else {
            index += 1;
            continue;
        };
        out[index..end].fill(b' ');
        index = end;
    }
    Some(out)
}

fn skip_ws_back(bytes: &[u8], mut end: usize) -> usize {
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    end
}

fn skip_ws_forward(bytes: &[u8], mut start: usize) -> usize {
    while start < bytes.len() && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    start
}

fn prev_ident(bytes: &[u8], end: usize) -> Option<(usize, usize)> {
    if end == 0 || !is_ident_continue(bytes[end - 1]) {
        return None;
    }
    let mut start = end - 1;
    while start > 0 && is_ident_continue(bytes[start - 1]) {
        start -= 1;
    }
    is_ident_start(bytes[start]).then_some((start, end))
}

fn prev_non_space(bytes: &[u8], mut index: usize) -> Option<u8> {
    while index > 0 {
        index -= 1;
        if !bytes[index].is_ascii_whitespace() {
            return Some(bytes[index]);
        }
    }
    None
}

fn next_non_space(bytes: &[u8], mut index: usize) -> Option<u8> {
    while index < bytes.len() {
        if !bytes[index].is_ascii_whitespace() {
            return Some(bytes[index]);
        }
        index += 1;
    }
    None
}

fn direct_const_string_name(
    masked: &[u8],
    literal_start: usize,
    literal_end: usize,
) -> Option<(usize, String, usize, usize)> {
    let after = skip_ws_forward(masked, literal_end);
    if masked.get(after) != Some(&b';') {
        return None;
    }
    let mut cursor = skip_ws_back(masked, literal_start);
    if cursor == 0 || masked[cursor - 1] != b'=' {
        return None;
    }
    cursor = skip_ws_back(masked, cursor - 1);
    let (str_start, str_end) = prev_ident(masked, cursor)?;
    if str_end != cursor || &masked[str_start..str_end] != b"str" {
        return None;
    }
    cursor = skip_ws_back(masked, str_start);
    if let Some((ident_start, ident_end)) = prev_ident(masked, cursor) {
        if ident_end == cursor && ident_start > 0 && masked[ident_start - 1] == b'\'' {
            cursor = skip_ws_back(masked, ident_start - 1);
        }
    }
    if cursor == 0 || masked[cursor - 1] != b'&' {
        return None;
    }
    cursor = skip_ws_back(masked, cursor - 1);
    if cursor == 0 || masked[cursor - 1] != b':' {
        return None;
    }
    cursor = skip_ws_back(masked, cursor - 1);
    let name_end = cursor;
    let (name_start, checked_name_end) = prev_ident(masked, name_end)?;
    if checked_name_end != name_end {
        return None;
    }
    let name = std::str::from_utf8(&masked[name_start..name_end])
        .ok()?
        .to_string();
    cursor = skip_ws_back(masked, name_start);
    let const_end = cursor;
    let (const_start, checked_const_end) = prev_ident(masked, const_end)?;
    if checked_const_end != const_end || &masked[const_start..const_end] != b"const" {
        return None;
    }
    cursor = skip_ws_back(masked, const_start);
    if let Some((vis_start, vis_end)) = prev_ident(masked, cursor) {
        if vis_end == cursor && &masked[vis_start..vis_end] == b"pub" {
            cursor = skip_ws_back(masked, vis_start);
        }
    } else if cursor > 0 && masked[cursor - 1] == b')' {
        let mut depth = 1usize;
        let mut scan = cursor - 1;
        while scan > 0 {
            scan -= 1;
            if masked[scan] == b')' {
                depth += 1;
            } else if masked[scan] == b'(' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
        }
        if depth != 0 {
            return None;
        }
        let before = skip_ws_back(masked, scan);
        let (pub_start, pub_end) = prev_ident(masked, before)?;
        if pub_end != before || &masked[pub_start..pub_end] != b"pub" {
            return None;
        }
        cursor = skip_ws_back(masked, pub_start);
    }
    if cursor > 0 && !matches!(masked[cursor - 1], b';' | b'{' | b'}') {
        return None;
    }
    Some((const_start, name, name_start, name_end))
}

fn attribute_spans(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'#' {
            let mut cursor = index + 1;
            if bytes.get(cursor) == Some(&b'!') {
                cursor += 1;
            }
            cursor = skip_ws_forward(bytes, cursor);
            if bytes.get(cursor) == Some(&b'[') {
                let start = index;
                let mut depth = 0usize;
                let mut scan = cursor;
                while scan < bytes.len() {
                    if bytes[scan] == b'[' {
                        depth += 1;
                    } else if bytes[scan] == b']' {
                        depth -= 1;
                        if depth == 0 {
                            scan += 1;
                            break;
                        }
                    }
                    scan += 1;
                }
                if depth == 0 {
                    spans.push((start, scan));
                    index = scan;
                    continue;
                }
            }
        }
        index += 1;
    }
    spans
}

fn literal_patch_guard(source: &str, changed: &[(usize, usize)]) -> Option<()> {
    let masked = masked_code(source)?;
    let text = std::str::from_utf8(&masked).ok()?;
    let mut accepted_consts = Vec::new();
    let mut accepted_names = Vec::new();
    for &(start, end) in changed {
        let (const_start, name, name_start, name_end) =
            direct_const_string_name(&masked, start, end)?;
        accepted_consts.push(const_start);
        accepted_names.push((name, name_start, name_end));
    }
    let mut words: Vec<(usize, usize, &str)> = Vec::new();
    let bytes = masked.as_slice();
    let mut index = 0usize;
    while index < bytes.len() {
        if is_ident_start(bytes[index]) {
            let start = index;
            index += 1;
            while index < bytes.len() && is_ident_continue(bytes[index]) {
                index += 1;
            }
            words.push((start, index, &text[start..index]));
        } else {
            index += 1;
        }
    }
    for (position, &(start, _, word)) in words.iter().enumerate() {
        match word {
            "macro_rules" | "match" => return None,
            "static" => {
                if start == 0 || bytes[start - 1] != b'\'' {
                    return None;
                }
            }
            "if" | "while" => {
                if words
                    .get(position + 1)
                    .is_some_and(|&(_, _, next)| next == "let")
                {
                    return None;
                }
            }
            "const" => {
                if !accepted_consts.contains(&start) {
                    return None;
                }
            }
            _ => {}
        }
    }
    let attributes = attribute_spans(&masked);
    for (name, decl_start, _) in accepted_names {
        for &(start, end, word) in &words {
            if word != name || start == decl_start {
                continue;
            }
            if attributes
                .iter()
                .any(|&(span_start, span_end)| start >= span_start && end <= span_end)
            {
                return None;
            }
            let previous = prev_non_space(&masked, start);
            let next = next_non_space(&masked, end);
            if !matches!(previous, Some(b'(' | b',')) || !matches!(next, Some(b',' | b')')) {
                return None;
            }
        }
    }
    Some(())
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
                start,
                raw: &bytes[start..end],
                inner: &bytes[start + 1..end - 1],
                escaped,
                raw_string: false,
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
                        if bytes[start] == b'r' {
                            return Some((
                                end,
                                SourceToken::Plain {
                                    start,
                                    raw: &bytes[start..end],
                                    inner: &bytes[inner_start..inner_end],
                                    escaped: false,
                                    raw_string: true,
                                },
                            ));
                        }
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
    if controller_files.is_empty() {
        return Err("expected at least one controller file, found 0".to_string());
    }
    let controllers_mod =
        std::fs::read_to_string(controllers_dir.join("mod.rs")).unwrap_or_default();
    let mut controllers = Vec::new();
    let mut seen_types = BTreeSet::new();
    let mut seen_mod_names = BTreeSet::new();
    let mut slot_base = 0usize;
    for rel in &controller_files {
        let mod_name = rel.trim_end_matches(".rs").replace(['/', '\\'], "_");
        if !is_identifier(&mod_name) {
            continue;
        }
        if !controllers_mod.contains(&format!("pub mod {mod_name}")) {
            continue;
        }
        let controller_abs = controllers_dir.join(rel);
        if !seen_mod_names.insert(mod_name.clone()) {
            continue;
        }
        let controller_source =
            std::fs::read_to_string(&controller_abs).map_err(|error| error.to_string())?;
        // A controller outside the simple shape stays compiled in the base
        // app crate. Routes and other hot controllers still compile while an
        // edit to this file falls back to the full plugin path.
        let Ok(parsed) = parse_controller(&controller_source) else {
            continue;
        };
        if !simple_ctx_struct(&parsed.struct_block) {
            continue;
        }
        if parsed.actions.is_empty() || parsed.actions.len() > 256 {
            continue;
        }
        if !seen_types.insert(parsed.type_name.clone()) {
            continue;
        }
        let action_count = parsed.actions.len();
        if slot_base + action_count > 256 {
            continue;
        }
        let signatures: Vec<String> = parsed
            .actions
            .iter()
            .map(|action| format!("{}({})->{}", action.name, action.params, action.return_type))
            .collect();
        controllers.push(ControllerEntry {
            rel: format!("controllers/{}", rel.replace('\\', "/")),
            abs: controller_abs,
            mod_name,
            type_name: parsed.type_name,
            struct_block: collapse_ws(&parsed.struct_block),
            signatures,
            action_names: parsed
                .actions
                .iter()
                .map(|action| action.name.clone())
                .collect(),
            slot_base,
        });
        slot_base += action_count;
    }
    if controllers.is_empty() {
        return Err("no supported simple controller files".to_string());
    }
    let baseline = snapshot_tree(&src_root)?;
    let plan = HotPlan {
        controllers,
        modules,
        baseline,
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

fn generate_expanded_controller(
    source: &str,
    parsed: &ParsedController,
    slot_base: usize,
) -> String {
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
        let slot = slot_base + index;
        implementation.push_str(&format!(
            "#[no_mangle]\npub extern \"Rust\" fn __iron_hot_action_{slot}<'life>(__this: &'life mut {type_name})\n    -> ::core::pin::Pin<::std::boxed::Box<dyn ::core::future::Future<Output = {result_ty}> + ::core::marker::Send + 'life>> {{\n    {type_name}::__iron_hot_impl_{index}(__this)\n}}\n"
        ));
    }
    let mut out = String::with_capacity(source.len() + implementation.len());
    out.push_str(&source[..parsed.attr_start]);
    out.push_str(&implementation);
    out.push_str(&source[parsed.close_brace + 1..]);
    out
}

fn generate_stub_controller(type_name: &str, action_names: &[String], slot_base: usize) -> String {
    let result_ty = "::std::result::Result<::iron::Response, ::iron::Error>";
    let mut text = format!(
        "pub struct {type_name} {{ ctx: ::iron::Context }}\nextern \"C\" {{\n    fn __iron_hot_slot(index: usize) -> usize;\n}}\n"
    );
    text.push_str(&format!(
        "impl ::iron::Controller for {type_name} {{\n    fn new(__context: ::iron::Context) -> Self {{ Self {{ ctx: __context }} }}\n    fn context(&self) -> &::iron::Context {{ &self.ctx }}\n    fn context_mut(&mut self) -> &mut ::iron::Context {{ &mut self.ctx }}\n"
    ));
    for (offset, name) in action_names.iter().enumerate() {
        let slot = slot_base + offset;
        text.push_str(&format!(
            "    #[inline(never)]\n    fn {name}<'life0, 'async_trait>(&'life0 mut self)\n        -> ::core::pin::Pin<::std::boxed::Box<dyn ::core::future::Future<Output = {result_ty}> + ::core::marker::Send + 'async_trait>>\n        where 'life0: 'async_trait, Self: 'async_trait {{\n        type __IronHotAction = for<'slot> fn(&'slot mut {type_name})\n            -> ::core::pin::Pin<::std::boxed::Box<dyn ::core::future::Future<Output = {result_ty}> + ::core::marker::Send + 'slot>>;\n        let __slot = unsafe {{ __iron_hot_slot({slot}) }};\n        if __slot != 0 {{\n            let __action: __IronHotAction = unsafe {{ ::core::mem::transmute(__slot) }};\n            return __action(self);\n        }}\n        ::std::boxed::Box::pin(async move {{\n            let _ = &mut *self;\n            self.ctx.render()\n        }})\n    }}\n"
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
        let expanded = generate_expanded_controller(CONTROLLER, &parsed, 0);
        assert!(expanded.contains("impl HomeController"));
        assert!(expanded.contains("pub const EDITION: &str = \"v1\";"));
        assert!(expanded.contains("let mut __self = __this;"));
        assert!(expanded.contains("__self.ctx.render()"));
        assert!(expanded.contains("pub extern \"Rust\" fn __iron_hot_action_0"));
        assert!(!expanded.contains("#[iron::controller]"));
        let stub = generate_stub_controller("HomeController", &["index".to_string()], 0);
        assert!(stub.contains("fn __iron_hot_slot(index: usize) -> usize"));
        assert!(stub.contains("let __slot = unsafe { __iron_hot_slot(0) }"));
        assert!(!stub.contains("static mut __iron_hot_slot"));
        assert!(stub.contains("let __action: __IronHotAction"));
        let shifted = generate_expanded_controller(CONTROLLER, &parsed, 7);
        assert!(shifted.contains("pub extern \"Rust\" fn __iron_hot_action_7"));
        let shifted_stub = generate_stub_controller("PostsController", &["index".to_string()], 7);
        assert!(shifted_stub.contains("__iron_hot_slot(7)"));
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
        let escaped_longer = CONTROLLER.replace("\"v1\"", "\"v\\u{32}1\"");
        assert!(literal_only_changes(CONTROLLER, &escaped_longer).is_none());
        let byte_string = CONTROLLER.replace("\"v1\"", "b\"v2\"");
        assert!(literal_only_changes(CONTROLLER, &byte_string).is_none());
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
    fn literal_only_changes_rejects_compile_time_uses_and_raw_newlines() {
        let const_use = CONTROLLER.replace(
            "use iron::prelude::*;",
            "use iron::prelude::*;\nconst FIRST: u8 = EDITION.as_bytes()[0];",
        );
        assert!(literal_only_changes(&const_use, &const_use.replace("\"v1\"", "\"v2\"")).is_none());
        let method_use = CONTROLLER.replace(
            "self.ctx.render()",
            "let _first = EDITION.as_bytes()[0];\n        self.ctx.render()",
        );
        assert!(
            literal_only_changes(&method_use, &method_use.replace("\"v1\"", "\"v2\"")).is_none()
        );
        let match_use = CONTROLLER.replace(
            "self.ctx.render()",
            "match EDITION { _ => {} }\n        self.ctx.render()",
        );
        assert!(literal_only_changes(&match_use, &match_use.replace("\"v1\"", "\"v2\"")).is_none());
        let if_let_use = CONTROLLER.replace(
            "self.ctx.render()",
            "if let Some(_) = Some(EDITION) {}\n        self.ctx.render()",
        );
        assert!(
            literal_only_changes(&if_let_use, &if_let_use.replace("\"v1\"", "\"v2\"")).is_none()
        );
        let attribute_use = CONTROLLER.replace(
            "#[iron::controller]",
            "#[iron::controller]\n#[allow(EDITION)]",
        );
        assert!(
            literal_only_changes(&attribute_use, &attribute_use.replace("\"v1\"", "\"v2\""))
                .is_none()
        );
        let newline = CONTROLLER.replace("\"v1\"", "\"v\n\"");
        assert_eq!(newline.len(), CONTROLLER.len());
        assert!(literal_only_changes(CONTROLLER, &newline).is_none());
        let carriage = CONTROLLER.replace("\"v1\"", "\"v\r\"");
        assert_eq!(carriage.len(), CONTROLLER.len());
        assert!(literal_only_changes(CONTROLLER, &carriage).is_none());
        let substring = CONTROLLER.replace(
            "self.ctx.render()",
            "self.ctx.assign(\"xv1\", json!(\"xv1\"));\n        self.ctx.render()",
        );
        assert!(literal_only_changes(&substring, &substring.replace("\"v1\"", "\"v2\"")).is_none());
        let raw_edit = CONTROLLER.replace(
            "use iron::prelude::*;",
            "use iron::prelude::*;\nconst _RAW: &str = r\"abc\";",
        );
        assert!(
            literal_only_changes(&raw_edit, &raw_edit.replace("r\"abc\"", "r\"abd\""),).is_none()
        );
    }

    #[test]
    fn literal_only_changes_accepts_raw_and_escaped_literals() {
        for replacement in ["\"v\\u{32}\"", "\"v\\x32\"", "r#\"v2\"#"] {
            let edited = CONTROLLER.replace("\"v1\"", replacement);
            let patches = literal_only_changes(CONTROLLER, &edited)
                .unwrap_or_else(|| panic!("literal edit {replacement}"));
            assert_eq!(patches.len(), 1);
            assert_eq!(patches[0].old, b"v1");
            assert_eq!(patches[0].new, b"v2");
        }
        let same_decoded = CONTROLLER.replace("\"v1\"", "\"v\\u{31}\"");
        assert!(literal_only_changes(CONTROLLER, &same_decoded).is_none());
        let unknown_escape = CONTROLLER.replace("\"v1\"", "\"v\\q\"");
        assert!(literal_only_changes(CONTROLLER, &unknown_escape).is_none());
        let raw_hash_edit = CONTROLLER.replace("\"v1\"", "r##\"v2\"##");
        let patches = literal_only_changes(CONTROLLER, &raw_hash_edit).expect("raw hash edit");
        assert_eq!(patches[0].new, b"v2");
        let raw_to_plain = CONTROLLER
            .replace("\"v1\"", "r\"v1\"")
            .replace("r\"v1\"", "\"v2\"");
        let patches = literal_only_changes(CONTROLLER, &raw_to_plain).expect("plain edit");
        assert_eq!(patches[0].new, b"v2");
    }

    #[test]
    fn literal_only_changes_accepts_safe_consts_and_ignores_comment_quotes() {
        let commented = CONTROLLER.replace(
            "use iron::prelude::*;",
            "// \"v1\" and 'x'\nuse iron::prelude::*;",
        );
        let commented_edit = commented.replace(
            "pub const EDITION: &str = \"v1\";",
            "pub const EDITION: &str = \"v2\";",
        );
        let patches = literal_only_changes(&commented, &commented_edit)
            .expect("comment quotes do not count as literals");
        assert_eq!(patches.len(), 1);
        assert_eq!(&patches[0].old, b"v1");
        assert_eq!(&patches[0].new, b"v2");

        let static_type = CONTROLLER.replace(
            "pub const EDITION: &str =",
            "pub const EDITION: &'static str =",
        );
        let patches = literal_only_changes(&static_type, &static_type.replace("\"v1\"", "\"v2\""))
            .expect("static lifetime const");
        assert_eq!(patches.len(), 1);

        let two = CONTROLLER
            .replace(
                "pub const EDITION: &str = \"v1\";",
                "pub const EDITION: &str = \"v1\";\npub const SECOND: &str = \"aa\";",
            )
            .replace("json!(EDITION)", "json!((EDITION, SECOND))");
        let two_edited = two.replace("\"v1\"", "\"v2\"").replace("\"aa\"", "\"bb\"");
        let patches = literal_only_changes(&two, &two_edited).expect("two safe const edits");
        assert_eq!(patches.len(), 2);
        assert_eq!(&patches[0].old, b"v1");
        assert_eq!(&patches[1].old, b"aa");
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
        assert_eq!(plan.controllers.len(), 1);
        assert_eq!(plan.action_count(), 1);
        let controller = plan.controllers[0].clone();
        assert_eq!(controller.rel, "controllers/home.rs");
        assert_eq!(controller.mod_name, "home");
        assert_eq!(controller.type_name, "HomeController");
        assert_eq!(controller.action_names[0], "index");
        let generated_dir = root.join("generated");
        plan.write_generated_controllers(&generated_dir).unwrap();
        let generated = generated_dir.join("generated-home.rs");
        let edited = CONTROLLER.replace("\"v1\"", "\"v2\"");
        std::fs::write(controller.abs.clone(), &edited).unwrap();
        let snapshot = match plan.guard_change(&root, &generated_dir).expect("guard") {
            HotChange::Controller { rel, snapshot } => {
                assert_eq!(rel, "controllers/home.rs");
                snapshot
            }
            HotChange::Routes(_) => panic!("controller edit reported as routes"),
            HotChange::Unchanged => panic!("edited controller reported unchanged"),
        };
        let written = std::fs::read_to_string(&generated).unwrap();
        assert!(written.contains("\"v2\""));
        // A revert to the last good baseline before that baseline is updated
        // (the failed-edit path) is unchanged, not a fallback.
        std::fs::write(&controller.abs, CONTROLLER).unwrap();
        assert!(matches!(
            plan.guard_change(&root, &generated_dir)
                .expect("revert guard"),
            HotChange::Unchanged
        ));
        std::fs::write(&controller.abs, &edited).unwrap();
        plan.baseline = snapshot;
        let layout = edited.replace("ctx: Context,", "ctx: Context,\n    extra: i32,");
        std::fs::write(&controller.abs, &layout).unwrap();
        assert!(plan
            .guard_change(&root, &generated_dir)
            .unwrap_err()
            .contains("struct layout"));
        std::fs::write(&controller.abs, &edited).unwrap();
        let routes_file = src.join("routes.rs");
        let routes_edit = "use crate::controllers::HomeController;\n// route edit\npub fn draw(_: &mut iron::Application) {}\n";
        std::fs::write(&routes_file, routes_edit).unwrap();
        let routes_snapshot = match plan
            .guard_change(&root, &generated_dir)
            .expect("routes guard")
        {
            HotChange::Routes(snapshot) => snapshot,
            HotChange::Controller { .. } => panic!("routes edit reported as controller"),
            HotChange::Unchanged => panic!("routes edit reported unchanged"),
        };
        assert_ne!(
            routes_snapshot.get(ROUTES_REL),
            plan.baseline.get(ROUTES_REL)
        );
        plan.baseline = routes_snapshot;
        std::fs::write(src.join("models/mod.rs"), "pub struct Note;\n// edit\n").unwrap();
        assert!(plan
            .guard_change(&root, &generated_dir)
            .unwrap_err()
            .contains("not controller-only or routes-only"));
        let stub_dir = root.join("stubs");
        plan.write_stub_files(&stub_dir).unwrap();
        let routes_source = plan.routes_lib_source("reference", &stub_dir, &routes_file);
        assert!(routes_source.contains("pub extern \"Rust\" fn __iron_hot_routes"));
        assert!(routes_source.contains("routes::draw(__app)"));
        assert!(routes_source.contains("pub use reference::models::*;"));
        assert!(routes_source.contains("stub-home.rs"));
        let hot_source = plan.hot_lib_source("reference", &generated_dir);
        assert!(hot_source.contains("generated-home.rs"));
        let scaffold_source = plan.scaffold_lib_source("reference", &stub_dir, &routes_file);
        assert!(scaffold_source.contains("__iron_hot_routes_slot()"));
        assert!(scaffold_source.contains("__draw(&mut app)"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn discovers_and_guards_multiple_controllers_with_shared_slots() {
        const POSTS: &str = r#"use iron::prelude::*;
pub struct PostsController {
    ctx: Context,
}
#[iron::controller]
impl PostsController {
    async fn index(&mut self) -> Result<Response> {
        self.ctx.render()
    }
    async fn show(&mut self) -> Result<Response> {
        self.ctx.render()
    }
}
"#;
        let root =
            std::env::temp_dir().join(format!("iron-hot-slice-multi-test-{}", std::process::id()));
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
            "pub mod home;\npub mod posts;\npub use home::HomeController;\npub use posts::PostsController;\n",
        )
        .unwrap();
        std::fs::write(src.join("controllers/home.rs"), CONTROLLER).unwrap();
        std::fs::write(src.join("controllers/posts.rs"), POSTS).unwrap();
        std::fs::write(
            src.join("routes.rs"),
            "use crate::controllers::{HomeController, PostsController};\npub fn draw(_: &mut iron::Application) {}\n",
        )
        .unwrap();
        std::fs::write(src.join("models/mod.rs"), "pub struct Note;\n").unwrap();
        std::fs::write(
            src.join("migrations/mod.rs"),
            "pub fn all() -> Vec<iron::Migration> { Vec::new() }\n",
        )
        .unwrap();
        let mut plan = discover(&root).expect("discover multiple controllers");
        assert_eq!(plan.controllers.len(), 2);
        assert_eq!(plan.action_count(), 3);
        assert_eq!(plan.controllers[0].rel, "controllers/home.rs");
        assert_eq!(plan.controllers[0].slot_base, 0);
        assert_eq!(plan.controllers[1].rel, "controllers/posts.rs");
        assert_eq!(plan.controllers[1].slot_base, 1);
        assert_eq!(plan.controllers[1].action_names, vec!["index", "show"]);
        let generated_dir = root.join("generated");
        let stub_dir = root.join("stubs");
        plan.write_generated_controllers(&generated_dir).unwrap();
        plan.write_stub_files(&stub_dir).unwrap();
        let posts_stub = std::fs::read_to_string(stub_dir.join("stub-posts.rs")).unwrap();
        assert!(posts_stub.contains("__iron_hot_slot(1)"));
        assert!(posts_stub.contains("__iron_hot_slot(2)"));
        let posts_generated =
            std::fs::read_to_string(generated_dir.join("generated-posts.rs")).unwrap();
        assert!(posts_generated.contains("__iron_hot_action_1"));
        assert!(posts_generated.contains("__iron_hot_action_2"));
        let home_source = std::fs::read_to_string(plan.controllers[0].abs.clone()).unwrap();
        let edited_home = home_source.replace("\"v1\"", "\"v2\"");
        std::fs::write(&plan.controllers[0].abs, &edited_home).unwrap();
        let snapshot = match plan
            .guard_change(&root, &generated_dir)
            .expect("home guard")
        {
            HotChange::Controller { rel, snapshot } => {
                assert_eq!(rel, "controllers/home.rs");
                snapshot
            }
            HotChange::Routes(_) => panic!("home edit reported as routes"),
            HotChange::Unchanged => panic!("home edit reported unchanged"),
        };
        plan.baseline = snapshot;
        std::fs::write(
            generated_dir.join("generated-home.rs"),
            "pub struct Broken;\n",
        )
        .unwrap();
        plan.restore_generated_controller("controllers/home.rs", &generated_dir)
            .expect("restore generated controller");
        let restored = std::fs::read_to_string(generated_dir.join("generated-home.rs")).unwrap();
        assert!(restored.contains("\"v2\""));
        assert!(!restored.contains("Broken"));
        let edited_posts =
            POSTS.replace("self.ctx.render()", "let _ = 1;\n        self.ctx.render()");
        std::fs::write(&plan.controllers[1].abs, &edited_posts).unwrap();
        match plan
            .guard_change(&root, &generated_dir)
            .expect("posts guard")
        {
            HotChange::Controller { rel, .. } => assert_eq!(rel, "controllers/posts.rs"),
            HotChange::Routes(_) => panic!("posts edit reported as routes"),
            HotChange::Unchanged => panic!("posts edit reported unchanged"),
        }
        let hot_source = plan.hot_lib_source("reference", &generated_dir);
        assert!(hot_source.contains("generated-home.rs"));
        assert!(hot_source.contains("generated-posts.rs"));
        assert!(hot_source.contains("pub use home::HomeController;"));
        assert!(hot_source.contains("pub use posts::PostsController;"));
        assert!(hot_source.contains("pub use reference::controllers::*;"));
        // A controller outside the simple shape stays in the base crate; the
        // other controllers and routes keep the hot path.
        std::fs::write(
            src.join("controllers/complex.rs"),
            "pub struct ComplexController { extra: i32 }\n",
        )
        .unwrap();
        let mod_source = std::fs::read_to_string(src.join("controllers/mod.rs")).unwrap()
            + "pub mod complex;\npub use complex::ComplexController;\n";
        std::fs::write(src.join("controllers/mod.rs"), mod_source).unwrap();
        let mut mixed = discover(&root).expect("discover with a passthrough controller");
        assert_eq!(mixed.controllers.len(), 2);
        assert!(mixed
            .hot_lib_source("reference", &generated_dir)
            .contains("pub use reference::controllers::*;"));
        std::fs::write(
            src.join("controllers/complex.rs"),
            "pub struct ComplexController { extra: i64 }\n",
        )
        .unwrap();
        mixed.baseline = snapshot_tree(&src).unwrap();
        std::fs::write(
            src.join("controllers/complex.rs"),
            "pub struct ComplexController { extra: i32 }\n// edit\n",
        )
        .unwrap();
        assert!(mixed.guard_change(&root, &generated_dir).is_err());
        let routes_file = src.join("routes.rs");
        let routes_source = plan.routes_lib_source("reference", &stub_dir, &routes_file);
        assert!(routes_source.contains("stub-home.rs"));
        assert!(routes_source.contains("stub-posts.rs"));
        assert!(routes_source.contains("pub use posts::PostsController;"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
