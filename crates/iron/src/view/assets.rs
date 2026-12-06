//! The asset pipeline: `asset_path`, fingerprinting and include tags.
//!
//! | Rails / Sprockets | iron |
//! |---|---|
//! | `app/assets/**` compiled with a digest in `public/assets` | [`fingerprint`] |
//! | `config.assets.manifest` | `public/assets/manifest.json` |
//! | `asset_path "app.css"` | [`asset_path`] |
//! | `javascript_include_tag` / `stylesheet_link_tag` | [`crate::view::helpers`] |
//!
//! `public/` is the directory the server already serves. [`fingerprint`] reads a
//! source directory, copies every file into `public/assets/` under a name that
//! contains a digest of its bytes, and records the logical name in a manifest.
//! [`asset_path`] reads that manifest and falls back to the original
//! `/<name>` when the asset has not been compiled, which is what a development
//! server serves.
//!
//! The digest is FNV-1a, the same fixed function the static file server uses
//! for its `ETag`. It is a cache name, not a security token: two different
//! files with the same FNV hash would get the same name, and FNV is not
//! cryptographic. The names exist so a cached asset can be trusted for as long
//! as its URL names that content, which is the point of Sprockets' digest.
//!
//! [`compile`] is the production pipeline: it expands `//= require` (JS) and
//! `*= require` / `/*= require ... */` (CSS) directives from files beside the
//! including one, refuses a cycle with the chain in the error, and writes the
//! expanded bytes under a fingerprinted name. It does not minify: removing
//! whitespace or comments from JavaScript or CSS needs a language-aware build
//! step, which belongs to the application's tool (esbuild, lightningcss or
//! similar), not this directive copier. It is deliberately not a compiler:
//! there is no CoffeeScript or Sass, no identifier renaming and no dead-code
//! removal, and a directive may only name a file under the same source root.
//! A missing require or a cycle is a startup error, not a half-compiled asset.
//!
//! An application with `app/assets/` beside `public/` compiles it at boot in
//! every environment but development ([`crate::Application::prepare_assets`]);
//! development keeps the on-demand lookup, so a change is visible without a
//! rebuild. Compiling a changed file writes a new digest name and leaves the
//! old one in `public/assets`; `assets:clobber` removes that whole directory
//! when a deploy needs a clean one. [`fingerprint`] remains the raw copier for
//! callers with no directives; [`compile`] is the directive-aware pipeline,
//! and it leaves every non-directive byte alone.
//!
//! # How the public root is chosen
//!
//! [`asset_path`] belongs to a render, so [`crate::view::ViewEngine`] sets the
//! public root around rendering with [`with_root`]. The engine's root is
//! `views/`, so its public root is the sibling `public/`; a caller with a
//! different layout can override it with
//! [`crate::view::ViewEngine::with_assets_root`]. A helper called outside a
//! render, or a render with no public directory, falls back to `/<name>`
//! rather than guessing a directory.
//!
//! # Examples
//!
//! ```
//! # use iron::view::assets::{asset_path, with_root};
//! // With no compiled manifest, a development path is still a path.
//! let path = with_root(std::env::temp_dir(), || asset_path("app.css"));
//! assert_eq!(path.as_deref(), Some("/app.css"));
//! ```

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};

/// The manifest file, relative to `public/`.
const MANIFEST: &str = "assets/manifest.json";

/// The directory the compiled assets live in, relative to `public/`.
const ASSETS: &str = "assets";

thread_local! {
    /// The public roots of the renders in progress on this thread. The last
    /// one is the current render; a nested render restores the one before
    /// it when it finishes.
    static ROOTS: RefCell<Vec<PathBuf>> = RefCell::new(Vec::with_capacity(4));
}

/// Run `work` with `root` as the public directory for [`asset_path`].
///
/// The previous root is restored even if `work` panics, so a render that
/// fails cannot leave its directory behind for the next one. Nested calls
/// save and restore in order, which is what makes a partial rendered inside
/// a page see the same root and a template test run in parallel with
/// another test see only its own.
///
/// # Examples
///
/// ```
/// # use iron::view::assets::{asset_path, with_root};
/// let path = with_root("public", || asset_path("app.css"));
/// assert_eq!(path.as_deref(), Some("/app.css"));
/// // The root is gone outside the closure.
/// let _ = asset_path("app.css");
/// ```
pub fn with_root<R>(root: impl Into<PathBuf>, work: impl FnOnce() -> R) -> R {
    ROOTS.with(|roots| roots.borrow_mut().push(root.into()));
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            ROOTS.with(|roots| {
                roots.borrow_mut().pop();
            });
        }
    }
    let _restore = Restore;
    work()
}

/// The public directory of the render in progress, if any.
fn current_root() -> Option<PathBuf> {
    ROOTS.with(|roots| roots.borrow().last().cloned())
}

/// Compile `source` into `<public_root>/assets`.
///
/// Every regular file under `source` is copied to a name that carries a
/// digest of its bytes, and the logical name (`app.css`,
/// `images/logo.png`) is written to `assets/manifest.json`. The return value
/// is the number of files copied.
///
/// Re-running with unchanged sources produces the same names and the same
/// count; a changed file gets a new name and its old file is left in place
/// (see the module docs). The manifest keeps entries for sources that no
/// longer exist, so a page that still names one keeps working until the
/// directory is clobbered, as Sprockets' manifest does.
///
/// A source path that resolves outside `source`, a `source` that is not a
/// directory, and a public root that cannot be created are errors. Nothing
/// is written outside `public_root`.
///
/// # Examples
///
/// ```no_run
/// # use iron::view::assets::fingerprint;
/// # fn main() -> iron::Result<()> {
/// let copied = fingerprint(
///     std::path::Path::new("public"),
///     std::path::Path::new("app/assets"),
/// )?;
/// # let _ = copied;
/// # Ok(())
/// # }
/// ```
pub fn fingerprint(public_root: &Path, source: &Path) -> Result<usize> {
    if !source.is_dir() {
        return Err(Error::config(format!(
            "asset source {} is not a directory",
            source.display()
        )));
    }
    let source_root = source.canonicalize().map_err(|error| {
        Error::config(format!(
            "could not resolve asset source {}: {error}",
            source.display()
        ))
    })?;

    std::fs::create_dir_all(public_root).map_err(|error| {
        Error::config(format!(
            "could not create the public directory {}: {error}",
            public_root.display()
        ))
    })?;
    let public_root = public_root.canonicalize().map_err(|error| {
        Error::config(format!(
            "could not resolve the public directory {}: {error}",
            public_root.display()
        ))
    })?;
    let assets = create_dirs_within(&public_root, &public_root.join(ASSETS))?;

    let mut found = Vec::new();
    collect_files(&source_root, &mut found).map_err(|error| {
        Error::config(format!(
            "could not read asset source {}: {error}",
            source.display()
        ))
    })?;

    let mut manifest = read_manifest(&public_root);
    let mut copied = 0;
    for file in found {
        // `collect_files` starts from the canonical source root, so the
        // canonical file must still sit below it. A symlink that named a
        // file outside the source is refused before it is read.
        let canonical = file.canonicalize().map_err(|error| {
            Error::config(format!(
                "could not resolve asset {}: {error}",
                file.display()
            ))
        })?;
        if !canonical.starts_with(&source_root) {
            return Err(Error::config(format!(
                "asset {} resolves outside {}",
                file.display(),
                source.display()
            )));
        }

        let relative = file
            .strip_prefix(&source_root)
            .expect("a collected file is under the source root");
        let logical = relative_name(relative);
        if !valid_name(&logical) {
            return Err(Error::config(format!(
                "asset name `{logical}` is not a relative, safe name"
            )));
        }

        let bytes = std::fs::read(&canonical).map_err(|error| {
            Error::config(format!("could not read asset {}: {error}", file.display()))
        })?;
        let digested = fingerprinted_name(&logical, &bytes);
        let destination = assets.join(digested.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(parent) = destination.parent() {
            create_dirs_within(&assets, parent)?;
        }
        std::fs::write(&destination, &bytes).map_err(|error| {
            Error::config(format!(
                "could not write asset {}: {error}",
                destination.display()
            ))
        })?;
        manifest.insert(logical, Json::String(format!("/{ASSETS}/{digested}")));
        copied += 1;
    }

    write_manifest(&public_root, &manifest)?;
    Ok(copied)
}

/// The path a template should use for a logical asset name.
///
/// The name in the manifest wins. A name that has not been compiled falls
/// back to `/<name>`, which the static server serves from `public/`, exactly
/// as a development Rails app serves an unprocessed asset. An invalid name
/// — absolute, escaping with `..`, or containing a backslash, a colon or
/// NUL — is `None`, because there is no safe path it could name.
///
/// The lookup is deliberately per call rather than cached: a compile while
/// the server is running is visible on the next page, and a test does not
/// need to clear anything.
///
/// # Examples
///
/// ```
/// # use iron::view::assets::{asset_path, with_root};
/// let path = with_root(std::env::temp_dir(), || asset_path("app.css"));
/// assert_eq!(path.as_deref(), Some("/app.css"));
/// // A name that could leave `public/` is refused.
/// assert_eq!(asset_path("../secret"), None);
/// assert_eq!(asset_path("a:b.css"), None);
/// ```
pub fn asset_path(name: &str) -> Option<String> {
    if !valid_name(name) {
        return None;
    }
    let fallback = format!("/{name}");
    let Some(root) = current_root() else {
        return Some(fallback);
    };
    let manifest = read_manifest(&root);
    match manifest.get(name).and_then(Json::as_str) {
        // A manifest is a build artifact, but it is still read rather than
        // trusted: a hand-edited value that climbs out of `assets/` is
        // treated as a miss and the development fallback answers, so no
        // name can produce a path the server would not serve.
        Some(path)
            if path.starts_with(&format!("/{ASSETS}/"))
                && valid_name(path.trim_start_matches('/')) =>
        {
            Some(path.to_string())
        }
        // A manifest that does not mention the name, or one that a hand
        // edit left malformed, is the development fallback rather than an
        // error: a page should not fail to render because a build did not
        // run.
        _ => Some(fallback),
    }
}

/// Whether `name` is a safe, relative asset name.
///
/// A logical name is one or more `/`-separated segments; each segment must
/// be non-empty and must not be `.` or `..`, and the name must not contain
/// `\`, `:` or NUL. That is the same rule the static server applies to a
/// path, so a name that is allowed here cannot leave `public/`.
fn valid_name(name: &str) -> bool {
    if name.is_empty() || name.contains('\\') || name.contains(':') || name.contains('\0') {
        return false;
    }
    if name.starts_with('/') || name.ends_with('/') {
        return false;
    }
    name.split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// The logical name of a file relative to its source directory.
fn relative_name(relative: &Path) -> String {
    relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            // A collected file has no `.` or `..`; treating one as a name
            // segment would let `valid_name` refuse it, which is the safe
            // failure for a source file that somehow did.
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// `images/logo.png` -> `images/logo-<digest>.png`.
///
/// The digest is inserted before the last extension, as Sprockets does; a
/// file without an extension gets it appended. The directory stays the
/// same, so a relative image reference still works after compilation.
fn fingerprinted_name(name: &str, bytes: &[u8]) -> String {
    let digest = digest(bytes);
    let (directory, file) = match name.rsplit_once('/') {
        Some((directory, file)) => (Some(directory), file),
        None => (None, name),
    };
    let stamped = match file.rfind('.') {
        Some(index) if index > 0 => {
            format!("{}-{digest}.{}", &file[..index], &file[index + 1..])
        }
        _ => format!("{file}-{digest}"),
    };
    match directory {
        Some(directory) => format!("{directory}/{stamped}"),
        None => stamped,
    }
}

/// A fixed FNV-1a digest of the bytes, as 16 hexadecimal digits.
///
/// FNV is specified by its constants, so this value does not change between
/// compilers or runs, which is what a cache name needs.
fn digest(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Every regular file under `directory`, in a stable order.
fn collect_files(directory: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_files(&path, found)?;
        } else if path.is_file() {
            found.push(path);
        }
    }
    Ok(())
}

/// The manifest as a map, or an empty map when it does not exist yet.
///
/// A manifest that is not a JSON object is treated as empty: a build
/// rewrites it, and a page falls back to `/<name>` until then, which is
/// better than failing every render because a build was interrupted.
fn read_manifest(public_root: &Path) -> JsonMap<String, Json> {
    let path = public_root.join(MANIFEST);
    let Ok(text) = std::fs::read_to_string(path) else {
        return JsonMap::new();
    };
    match serde_json::from_str::<Json>(&text) {
        Ok(Json::Object(object)) => object,
        _ => JsonMap::new(),
    }
}

/// Create `directory` below `root`, refusing a symlink on the way.
///
/// `root` is already canonical. A symlink below it is refused before any
/// directory is created on the other side, so a build cannot write outside
/// the public root through a link.
fn create_dirs_within(root: &Path, directory: &Path) -> Result<PathBuf> {
    let relative = directory.strip_prefix(root).map_err(|_| {
        Error::config(format!(
            "asset directory {} is not below {}",
            directory.display(),
            root.display()
        ))
    })?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err(Error::config(format!(
                "asset directory {} is not a relative, safe path",
                directory.display()
            )));
        };
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(Error::config(format!(
                    "asset directory {} is a symlink",
                    current.display()
                )));
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(Error::config(format!(
                    "asset directory {} is not a directory",
                    current.display()
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&current).map_err(|error| {
                    Error::config(format!(
                        "could not create asset directory {}: {error}",
                        current.display()
                    ))
                })?;
            }
            Err(error) => {
                return Err(Error::config(format!(
                    "could not inspect asset directory {}: {error}",
                    current.display()
                )));
            }
        }
    }
    Ok(current)
}

/// Write the manifest, creating `public/assets` when it is missing.
fn write_manifest(public_root: &Path, manifest: &JsonMap<String, Json>) -> Result<()> {
    std::fs::create_dir_all(public_root).map_err(|error| {
        Error::config(format!(
            "could not create the public directory {}: {error}",
            public_root.display()
        ))
    })?;
    let canonical = public_root.canonicalize().map_err(|error| {
        Error::config(format!(
            "could not resolve the public directory {}: {error}",
            public_root.display()
        ))
    })?;
    let directory = create_dirs_within(&canonical, &canonical.join(ASSETS))?;
    let text = serde_json::to_string_pretty(&Json::Object(manifest.clone()))
        .map_err(|error| Error::config(format!("could not encode the asset manifest: {error}")))?;
    let path = directory.join("manifest.json");
    std::fs::write(&path, text).map_err(|error| {
        Error::config(format!(
            "could not write the asset manifest {}: {error}",
            path.display()
        ))
    })
}

/// The deepest chain of `require` directives `compile` will follow.
///
/// A cycle is detected by the chain itself, so this only stops a pathological
/// acyclic tree (thousands of files each requiring the next) from overflowing
/// the stack with a clearer error than a crash.
const MAX_INCLUDE_DEPTH: usize = 64;

/// Compile the directive entry points under `source` into
/// `<public_root>/assets`.
///
/// Every `.css` and `.js` file is expanded (`//= require`, `*= require` and
/// `/*= require ... */`) and written under a fingerprinted name; every other
/// file is copied byte for byte. The logical names and their paths are merged
/// into `assets/manifest.json`, so a stale entry survives until the directory
/// is clobbered, as Sprockets' manifest does.
///
/// Re-running with unchanged sources is idempotent: the same names and the
/// same bytes are written again. A missing include, an include outside
/// `source`, a cycle, and an unreadable source are errors, so a boot that
/// returns `Ok` never leaves a half-compiled entry point behind.
///
/// This is the conservative pipeline: it concatenates directive entry points
/// and copies every other file. It does not minify or rewrite source; use a
/// language-aware tool in the application's build for that.
///
/// # Examples
///
/// ```no_run
/// # use iron::view::assets::compile;
/// # fn main() -> iron::Result<()> {
/// let compiled = compile(
///     std::path::Path::new("public"),
///     std::path::Path::new("app/assets"),
/// )?;
/// # let _ = compiled;
/// # Ok(())
/// # }
/// ```
pub fn compile(public_root: &Path, source: &Path) -> Result<usize> {
    if !source.is_dir() {
        return Err(Error::config(format!(
            "asset source {} is not a directory",
            source.display()
        )));
    }
    let source_root = source.canonicalize().map_err(|error| {
        Error::config(format!(
            "could not resolve asset source {}: {error}",
            source.display()
        ))
    })?;

    std::fs::create_dir_all(public_root).map_err(|error| {
        Error::config(format!(
            "could not create the public directory {}: {error}",
            public_root.display()
        ))
    })?;
    let public_root = public_root.canonicalize().map_err(|error| {
        Error::config(format!(
            "could not resolve the public directory {}: {error}",
            public_root.display()
        ))
    })?;
    let assets = create_dirs_within(&public_root, &public_root.join(ASSETS))?;

    let mut found = Vec::new();
    collect_files(&source_root, &mut found).map_err(|error| {
        Error::config(format!(
            "could not read asset source {}: {error}",
            source.display()
        ))
    })?;

    let mut manifest = read_manifest(&public_root);
    let mut compiled = 0;
    for file in found {
        let canonical = file.canonicalize().map_err(|error| {
            Error::config(format!(
                "could not resolve asset {}: {error}",
                file.display()
            ))
        })?;
        if !canonical.starts_with(&source_root) {
            return Err(Error::config(format!(
                "asset {} resolves outside {}",
                file.display(),
                source.display()
            )));
        }
        let relative = file
            .strip_prefix(&source_root)
            .expect("a collected file is under the source root");
        let logical = relative_name(relative);
        if !valid_name(&logical) {
            return Err(Error::config(format!(
                "asset name `{logical}` is not a relative, safe name"
            )));
        }

        let bytes = if is_script(&logical) {
            let mut done = HashSet::new();
            expand(&canonical, &source_root, &mut Vec::new(), &mut done)?.into_bytes()
        } else {
            std::fs::read(&canonical).map_err(|error| {
                Error::config(format!("could not read asset {}: {error}", file.display()))
            })?
        };

        let digested = fingerprinted_name(&logical, &bytes);
        let destination = assets.join(digested.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(parent) = destination.parent() {
            create_dirs_within(&assets, parent)?;
        }
        std::fs::write(&destination, &bytes).map_err(|error| {
            Error::config(format!(
                "could not write asset {}: {error}",
                destination.display()
            ))
        })?;
        manifest.insert(logical, Json::String(format!("/{ASSETS}/{digested}")));
        compiled += 1;
    }

    write_manifest(&public_root, &manifest)?;
    Ok(compiled)
}

/// Compile `public_root`'s sibling `app/assets`, if it exists.
///
/// This is the convention [`crate::Application::prepare_assets`] uses: an
/// application generated by `iron new` has no `app/assets`, so this is a
/// no-op there, and an application that adopts the pipeline gets it without
/// configuration. The public root is the source's build destination, so a
/// caller never has to name both.
///
/// # Examples
///
/// ```no_run
/// # use iron::view::assets::compile_default;
/// # fn main() -> iron::Result<()> {
/// // Compiles `<public_root>/../app/assets` when it exists, else zero.
/// let compiled = compile_default(std::path::Path::new("public"))?;
/// # let _ = compiled;
/// # Ok(())
/// # }
/// ```
pub fn compile_default(public_root: &Path) -> Result<usize> {
    let parent = public_root
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let source = parent.join("app").join("assets");
    if !source.is_dir() {
        return Ok(0);
    }
    compile(public_root, &source)
}

/// Remove the compiled directory `<public_root>/assets`.
///
/// Only the build output is removed: the sources live elsewhere (`app/assets`),
/// so clobbering cannot delete them. The return value is the number of files
/// that were removed. A missing directory is zero, not an error.
///
/// # Examples
///
/// ```no_run
/// # use iron::view::assets::clobber;
/// # fn main() -> iron::Result<()> {
/// let removed = clobber(std::path::Path::new("public"))?;
/// # let _ = removed;
/// # Ok(())
/// # }
/// ```
pub fn clobber(public_root: &Path) -> Result<usize> {
    let assets = public_root.join(ASSETS);
    if !assets.exists() {
        return Ok(0);
    }
    let mut found = Vec::new();
    collect_files(&assets, &mut found).map_err(|error| {
        Error::config(format!(
            "could not read the compiled assets {}: {error}",
            assets.display()
        ))
    })?;
    std::fs::remove_dir_all(&assets).map_err(|error| {
        Error::config(format!(
            "could not remove the compiled assets {}: {error}",
            assets.display()
        ))
    })?;
    Ok(found.len())
}

/// Whether a logical name is a script whose directives are expanded.
fn is_script(name: &str) -> bool {
    matches!(
        name.rsplit_once('.').map(|(_, extension)| extension),
        Some("css") | Some("js")
    )
}

/// Expand one file's directives, depth first, in source order.
///
/// `stack` is the chain currently being expanded (a path in it is a cycle);
/// `done` is every file already included by this entry point, so a diamond
/// includes the shared file once, as Sprockets does. Directive lines are
/// dropped; every other byte, including its line ending, is kept.
fn expand(
    path: &Path,
    source_root: &Path,
    stack: &mut Vec<PathBuf>,
    done: &mut HashSet<PathBuf>,
) -> Result<String> {
    let canonical = path.canonicalize().map_err(|error| {
        Error::config(format!(
            "could not resolve required asset {}: {error}",
            path.display()
        ))
    })?;
    if !canonical.starts_with(source_root) {
        return Err(Error::config(format!(
            "required asset {} resolves outside {}",
            canonical.display(),
            source_root.display()
        )));
    }
    if stack.contains(&canonical) {
        let mut chain: Vec<String> = stack
            .iter()
            .map(|entry| display_name(entry, source_root))
            .collect();
        chain.push(display_name(&canonical, source_root));
        return Err(Error::config(format!(
            "asset directive cycle: {}",
            chain.join(" -> ")
        )));
    }
    if done.contains(&canonical) {
        return Ok(String::new());
    }
    if stack.len() >= MAX_INCLUDE_DEPTH {
        return Err(Error::config(format!(
            "asset directive chain is deeper than {MAX_INCLUDE_DEPTH} files at {}",
            canonical.display()
        )));
    }

    let text = std::fs::read_to_string(&canonical).map_err(|error| {
        Error::config(format!(
            "could not read asset {}: {error}",
            canonical.display()
        ))
    })?;

    stack.push(canonical.clone());
    let mut expanded = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        match directive(line) {
            Some(name) => {
                let child = resolve_include(&canonical, source_root, name)?;
                let body = expand(&child, source_root, stack, done)?;
                expanded.push_str(&body);
                if !body.is_empty() && !body.ends_with('\n') {
                    expanded.push('\n');
                }
            }
            None => expanded.push_str(line),
        }
    }
    stack.pop();
    done.insert(canonical);
    Ok(expanded)
}

/// The path named by a `require` directive line, if the whole line is one.
///
/// Accepted forms are `//= require name` (JS), `*= require name` and
/// `/*= require name */` (CSS). Anything else on the line, including a second
/// word, means the line is ordinary source and is kept.
fn directive(line: &str) -> Option<&str> {
    let line = line.trim();
    let rest = line
        .strip_prefix("//=")
        .or_else(|| line.strip_prefix("/*="))
        .or_else(|| line.strip_prefix("*="))?;
    let rest = rest.trim_start().strip_prefix("require")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
    let rest = rest.strip_suffix("*/").unwrap_or(rest).trim();
    if rest.is_empty() || rest.split_whitespace().count() != 1 {
        return None;
    }
    Some(rest)
}

/// Resolve `name` beside `current`, refusing a path outside `source_root`.
fn resolve_include(current: &Path, source_root: &Path, name: &str) -> Result<PathBuf> {
    if !valid_name(name) {
        return Err(Error::config(format!(
            "asset directive `{name}` in {} is not a relative, safe name",
            current.display()
        )));
    }
    let directory = current.parent().unwrap_or(source_root);
    let mut candidate = directory.join(name.replace('/', std::path::MAIN_SEPARATOR_STR));
    if !candidate.is_file() && candidate.extension().is_none() {
        if let Some(extension) = current.extension().and_then(|extension| extension.to_str()) {
            candidate.set_extension(extension);
        }
    }
    if !candidate.is_file() {
        return Err(Error::config(format!(
            "asset directive `{name}` in {} names no file",
            current.display()
        )));
    }
    let canonical = candidate.canonicalize().map_err(|error| {
        Error::config(format!(
            "could not resolve required asset `{name}`: {error}"
        ))
    })?;
    if !canonical.starts_with(source_root) {
        return Err(Error::config(format!(
            "asset directive `{name}` in {} resolves outside {}",
            current.display(),
            source_root.display()
        )));
    }
    Ok(canonical)
}

/// A path as it was named under the source root, for error messages.
fn display_name(path: &Path, source_root: &Path) -> String {
    path.strip_prefix(source_root)
        .map(relative_name)
        .unwrap_or_else(|_| path.display().to_string())
}

/// The manifest as logical name → path, for the tests that assert on it.
#[cfg(test)]
pub(crate) fn manifest_entries(public_root: &Path) -> std::collections::BTreeMap<String, String> {
    read_manifest(public_root)
        .into_iter()
        .filter_map(|(name, path)| path.as_str().map(|path| (name, path.to_string())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{Assigns, ViewEngine};

    fn fixture(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "iron-assets-{}-{name}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn fixture_with_source(name: &str) -> (PathBuf, PathBuf) {
        let root = fixture(name);
        let source = root.join("src");
        std::fs::create_dir_all(&source).unwrap();
        (root, source)
    }

    #[test]
    fn fingerprint_copies_and_writes_the_manifest() {
        let (root, source) = fixture_with_source("copy");
        std::fs::write(source.join("app.css"), "body {}").unwrap();

        let copied = fingerprint(&root, &source).unwrap();
        assert_eq!(copied, 1);

        let entries = manifest_entries(&root);
        let path = entries.get("app.css").expect("app.css in the manifest");
        assert!(path.starts_with("/assets/app-"), "{path}");
        assert!(path.ends_with(".css"), "{path}");
        let compiled = root.join(path.trim_start_matches('/'));
        assert_eq!(std::fs::read_to_string(compiled).unwrap(), "body {}");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn changing_contents_changes_the_name_and_unchanged_keeps_it() {
        let (root, source) = fixture_with_source("digest");
        std::fs::write(source.join("app.css"), "one").unwrap();
        assert_eq!(fingerprint(&root, &source).unwrap(), 1);
        let first = manifest_entries(&root)["app.css"].clone();

        assert_eq!(fingerprint(&root, &source).unwrap(), 1);
        assert_eq!(manifest_entries(&root)["app.css"], first);

        std::fs::write(source.join("app.css"), "two").unwrap();
        fingerprint(&root, &source).unwrap();
        let second = manifest_entries(&root)["app.css"].clone();
        assert_ne!(first, second);
        // The old compiled file is left in place; cleanup is a deploy step.
        assert!(root.join(first.trim_start_matches('/')).is_file());
        assert!(root.join(second.trim_start_matches('/')).is_file());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn nested_files_keep_their_directory() {
        let (root, source) = fixture_with_source("nested");
        std::fs::create_dir_all(source.join("images")).unwrap();
        std::fs::write(source.join("images/logo.png"), "png").unwrap();
        fingerprint(&root, &source).unwrap();

        let path = manifest_entries(&root)["images/logo.png"].clone();
        assert!(path.starts_with("/assets/images/logo-"), "{path}");
        assert!(path.ends_with(".png"), "{path}");
        assert!(root.join(path.trim_start_matches('/')).is_file());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn asset_path_uses_the_manifest_and_falls_back() {
        let (root, source) = fixture_with_source("lookup");
        std::fs::write(source.join("app.css"), "body {}").unwrap();
        fingerprint(&root, &source).unwrap();
        let compiled = manifest_entries(&root)["app.css"].clone();

        with_root(&root, || {
            assert_eq!(asset_path("app.css"), Some(compiled.clone()));
            // An uncompiled asset is served from `public/` as it is.
            assert_eq!(asset_path("print.css"), Some("/print.css".to_string()));
            // No quote, backslash or `..` can name a file, so no path is
            // built for it.
            assert_eq!(asset_path("../app.css"), None);
            assert_eq!(asset_path("/app.css"), None);
            assert_eq!(asset_path("images//logo.png"), None);
            assert_eq!(asset_path("a\\b.css"), None);
            assert_eq!(asset_path("a:b.css"), None);
            assert_eq!(asset_path(""), None);
        });

        // Outside a render there is no public root; the fallback still
        // names the file in `public/` rather than a digest under a
        // guessed directory.
        assert_eq!(asset_path("app.css"), Some("/app.css".to_string()));

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_manifest_value_that_escapes_assets_falls_back() {
        let (root, source) = fixture_with_source("manifest-escape");
        std::fs::write(source.join("app.css"), "body {}").unwrap();
        fingerprint(&root, &source).unwrap();

        // A hand-edited manifest is not a way to build a path the server
        // would refuse to serve.
        let path = root.join(MANIFEST);
        let mut manifest = read_manifest(&root);
        manifest.insert(
            "app.css".to_string(),
            Json::String("/assets/../app.css".to_string()),
        );
        write_manifest(&root, &manifest).unwrap();
        assert!(path.is_file());

        with_root(&root, || {
            assert_eq!(asset_path("app.css"), Some("/app.css".to_string()));
        });

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fingerprint_refuses_a_source_that_is_not_a_directory() {
        let root = fixture("not-a-directory");
        std::fs::write(root.join("app.css"), "body {}").unwrap();
        let error = fingerprint(&root, &root.join("app.css")).unwrap_err();
        assert_eq!(error.kind(), "config");
        let _ = std::fs::remove_dir_all(root);
    }

    fn make_dir_link(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_dir(target, link).is_ok()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (target, link);
            false
        }
    }

    #[test]
    fn fingerprint_refuses_a_linked_assets_directory() {
        let (root, source) = fixture_with_source("linked-assets");
        std::fs::write(source.join("app.css"), "body {}").unwrap();
        let public = root.join("public");
        let outside = root.join("outside");
        std::fs::create_dir_all(&public).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        if !make_dir_link(&outside, &public.join(ASSETS)) {
            let _ = std::fs::remove_dir_all(root);
            return;
        }

        let error = fingerprint(&public, &source).unwrap_err();
        assert_eq!(error.kind(), "config");
        assert_eq!(
            std::fs::read_dir(&outside).unwrap().count(),
            0,
            "the build wrote outside the public root before refusing the link"
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fingerprint_errors_when_the_public_root_cannot_be_created() {
        let (root, source) = fixture_with_source("unwritable");
        std::fs::write(source.join("app.css"), "body {}").unwrap();
        // The public root is a file, so `create_dir_all` cannot make
        // `assets/` below it.
        let public = root.join("public");
        std::fs::write(&public, "not a directory").unwrap();
        let error = fingerprint(&public, &source).unwrap_err();
        assert_eq!(error.kind(), "config");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_render_sets_the_public_root_for_asset_path() {
        let root = fixture("render");
        let views = root.join("views");
        let public = root.join("public");
        std::fs::create_dir_all(&views).unwrap();
        let source = root.join("src");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("app.css"), "body {}").unwrap();
        fingerprint(&public, &source).unwrap();
        let compiled = manifest_entries(&public)["app.css"].clone();

        std::fs::write(
            views.join("index.html.erb"),
            "<link href=\"<%= asset_path(\"app.css\") %>\">",
        )
        .unwrap();
        let engine = ViewEngine::new(&views, true);
        assert_eq!(engine.assets_root(), public);
        let html = engine.render("index", &Assigns::new()).unwrap();
        assert_eq!(html, format!("<link href=\"{compiled}\">"));

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn directives_concatenate_in_order_and_disappear() {
        let (root, source) = fixture_with_source("directives");
        std::fs::write(source.join("base.css"), "html { margin: 0; }").unwrap();
        std::fs::write(
            source.join("app.css"),
            "/*= require base.css */\nbody { color: red; }\n",
        )
        .unwrap();
        let public = root.join("public");

        assert_eq!(compile(&public, &source).unwrap(), 2);
        let path = manifest_entries(&public)["app.css"].clone();
        let compiled = std::fs::read_to_string(public.join(path.trim_start_matches('/'))).unwrap();
        assert_eq!(compiled, "html { margin: 0; }\nbody { color: red; }\n");
        assert!(!compiled.contains("require"), "{compiled}");
        assert!(compiled.find("html").unwrap() < compiled.find("body").unwrap());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn nested_js_directives_keep_source_order() {
        let (root, source) = fixture_with_source("nested-directives");
        std::fs::write(source.join("one.js"), "var one = 1;").unwrap();
        std::fs::write(source.join("two.js"), "//= require one.js\nvar two = 2;\n").unwrap();
        std::fs::write(
            source.join("app.js"),
            "//= require two.js\nvar three = 3;\n",
        )
        .unwrap();
        let public = root.join("public");
        compile(&public, &source).unwrap();

        let path = manifest_entries(&public)["app.js"].clone();
        let compiled = std::fs::read_to_string(public.join(path.trim_start_matches('/'))).unwrap();
        let one = compiled.find("one").expect("one included");
        let two = compiled.find("two").expect("two included");
        let three = compiled.find("three").expect("three included");
        assert!(one < two && two < three, "{compiled}");
        assert!(!compiled.contains("require"), "{compiled}");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn css_directives_accept_both_comment_forms() {
        let (root, source) = fixture_with_source("css-directive-forms");
        std::fs::write(source.join("base.css"), "html{}").unwrap();
        std::fs::write(source.join("app.css"), "*= require base.css\nbody{}\n").unwrap();
        let public = root.join("public");
        compile(&public, &source).unwrap();
        let path = manifest_entries(&public)["app.css"].clone();
        let compiled = std::fs::read_to_string(public.join(path.trim_start_matches('/'))).unwrap();
        assert_eq!(compiled, "html{}\nbody{}\n");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_directive_cycle_names_the_chain() {
        let (root, source) = fixture_with_source("cycle");
        std::fs::write(source.join("a.css"), "/*= require b.css */").unwrap();
        std::fs::write(source.join("b.css"), "/*= require a.css */").unwrap();

        let error = compile(&root.join("public"), &source).unwrap_err();
        assert_eq!(error.kind(), "config");
        assert!(error.message().contains("cycle"), "{error}");
        assert!(error.message().contains("a.css"), "{error}");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_missing_directive_names_the_file() {
        let (root, source) = fixture_with_source("missing-include");
        std::fs::write(source.join("app.css"), "/*= require absent.css */").unwrap();

        let error = compile(&root.join("public"), &source).unwrap_err();
        assert_eq!(error.kind(), "config");
        assert!(error.message().contains("absent.css"), "{error}");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn compile_preserves_script_bytes_without_rewriting_them() {
        let (root, source) = fixture_with_source("compile-preserves");
        let js = "// leading\nfunction f(){ return\n42; }\n";
        let css = "/*! banner */\nbody { color: red; }\n";
        std::fs::write(source.join("app.js"), js).unwrap();
        std::fs::write(source.join("app.css"), css).unwrap();
        let public = root.join("public");

        compile(&public, &source).unwrap();
        let entries = manifest_entries(&public);
        let compiled_js =
            std::fs::read_to_string(public.join(entries["app.js"].trim_start_matches('/')))
                .unwrap();
        let compiled_css =
            std::fs::read_to_string(public.join(entries["app.css"].trim_start_matches('/')))
                .unwrap();
        assert_eq!(compiled_js, js, "JavaScript must not be rewritten");
        assert_eq!(compiled_css, css, "CSS must not be rewritten");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn compile_is_idempotent_and_clobber_removes_only_output() {
        let (root, source) = fixture_with_source("compile-idempotent");
        std::fs::write(source.join("app.css"), "body { color: red; }").unwrap();
        std::fs::write(source.join("logo.png"), b"png").unwrap();
        let public = root.join("public");

        assert_eq!(compile(&public, &source).unwrap(), 2);
        let first = manifest_entries(&public);
        assert_eq!(compile(&public, &source).unwrap(), 2);
        assert_eq!(manifest_entries(&public), first, "idempotent");

        let compiled = public.join(first["app.css"].trim_start_matches('/'));
        assert!(compiled.is_file());
        assert_eq!(
            std::fs::read_to_string(&compiled).unwrap(),
            "body { color: red; }"
        );

        let removed = clobber(&public).unwrap();
        assert!(removed >= 2, "{removed}");
        assert!(!public.join("assets").exists());
        assert!(source.join("app.css").is_file(), "the source survived");
        assert_eq!(compile(&public, &source).unwrap(), 2, "recompiles");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_production_application_compiles_assets_at_startup() {
        let root = fixture("boot-compile");
        let public = root.join("public");
        let views = root.join("views");
        let source = root.join("app/assets");
        std::fs::create_dir_all(&public).unwrap();
        std::fs::create_dir_all(&views).unwrap();
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("app.css"), "body { color: red; }").unwrap();

        let config = crate::Config::new("boot")
            .with_environment(crate::config::Environment::Production)
            .with_public(&public)
            .with_views(&views);
        let app = crate::Application::with_config(config).unwrap();
        assert_eq!(app.prepare_assets().unwrap(), 1);
        assert!(manifest_entries(&public).contains_key("app.css"));
        assert_eq!(app.prepare_assets().unwrap(), 1, "idempotent");

        let development = crate::Config::new("dev")
            .with_public(&public)
            .with_views(&views);
        let dev_app = crate::Application::with_config(development).unwrap();
        assert_eq!(
            dev_app.prepare_assets().unwrap(),
            0,
            "development stays on demand"
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_broken_directive_fails_the_boot_compile() {
        let root = fixture("boot-failure");
        let public = root.join("public");
        let views = root.join("views");
        let source = root.join("app/assets");
        std::fs::create_dir_all(&public).unwrap();
        std::fs::create_dir_all(&views).unwrap();
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("app.css"), "/*= require absent.css */").unwrap();

        let config = crate::Config::new("broken")
            .with_environment(crate::config::Environment::Production)
            .with_public(&public)
            .with_views(&views);
        let app = crate::Application::with_config(config).unwrap();
        let error = app.prepare_assets().unwrap_err();
        assert_eq!(error.kind(), "config");

        let _ = std::fs::remove_dir_all(root);
    }
}
