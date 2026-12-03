//! Finding the Rust a proof is about, and digesting it.
//!
//! The set of files is deliberately mechanical to explain: every `.rs` file
//! under the crate directory, minus the build directory, minus anything under
//! a dot-directory. That is the same set `git ls-files '*.rs'` finds in a
//! fresh checkout, and it is the set the certificate's digest covers, so a
//! report cannot claim to be about code it never read.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// Directories that never contain the code a proof is about.
pub const SKIPPED_DIRECTORIES: [&str; 4] = ["target", ".git", "node_modules", ".freebuff"];

/// One file the proof covers, with its source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    /// The path relative to the crate, with `/` separators so a digest taken
    /// on one machine is comparable with one taken on another.
    pub path: String,
    pub text: String,
}

/// The crate directory for `target`.
///
/// `target` may be the crate itself, a `Cargo.toml`, or any directory inside
/// the crate — `rust-anything prove src/` from a crate root finds the crate
/// rather than failing, because that is what a person typing it meant.
pub fn manifest_dir(target: &Path) -> Result<PathBuf, String> {
    let absolute = absolute(target)?;

    let directory = if absolute.is_file() {
        if absolute
            .file_name()
            .map(|name| name == "Cargo.toml")
            .unwrap_or(false)
        {
            absolute
                .parent()
                .map(Path::to_path_buf)
                .ok_or_else(|| format!("`{}` has no parent directory", absolute.display()))?
        } else {
            return Err(format!(
                "`{}` is not a Cargo.toml; point `prove` at a crate directory or its manifest",
                absolute.display()
            ));
        }
    } else {
        absolute
    };

    let mut candidate = directory.as_path();
    for _ in 0..8 {
        if candidate.join("Cargo.toml").is_file() {
            return Ok(candidate.to_path_buf());
        }
        match candidate.parent() {
            Some(parent) => candidate = parent,
            None => break,
        }
    }
    Err(format!(
        "no Cargo.toml in `{}` or its parents",
        directory.display()
    ))
}

/// `path`, absolute and with `.` and `..` resolved.
///
/// `std::path::absolute` is newer than this workspace's MSRV, and the
/// normalisation matters here: `prove ../src` has to find the crate, not a
/// directory whose parent is still spelled `..`.
pub fn absolute(path: &Path) -> Result<PathBuf, String> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| format!("could not find the current directory: {error}"))?
            .join(path)
    };

    let mut parts: Vec<std::ffi::OsString> = Vec::new();
    // How many leading components are the prefix and the root: `..` may never
    // climb past them, which is what a shell does too.
    let mut floor = 0usize;
    for component in joined.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if parts.len() > floor {
                    parts.pop();
                }
            }
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {
                parts.push(component.as_os_str().to_os_string());
                floor = parts.len();
            }
            other => parts.push(other.as_os_str().to_os_string()),
        }
    }

    let mut normalised = PathBuf::new();
    for part in parts {
        normalised.push(part);
    }
    Ok(normalised)
}

/// Every Rust source file under `root`, sorted by path.
pub fn discover(root: &Path) -> Result<Vec<SourceFile>, String> {
    let mut files: Vec<SourceFile> = Vec::new();
    let mut pending = vec![root.to_path_buf()];

    while let Some(directory) = pending.pop() {
        let entries = std::fs::read_dir(&directory)
            .map_err(|error| format!("could not read `{}`: {error}", directory.display()))?;
        for entry in entries {
            let entry = entry
                .map_err(|error| format!("could not read `{}`: {error}", directory.display()))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let file_type = entry
                .file_type()
                .map_err(|error| format!("could not inspect `{}`: {error}", path.display()))?;

            if file_type.is_dir() {
                if SKIPPED_DIRECTORIES.contains(&name.as_str()) || name.starts_with('.') {
                    continue;
                }
                pending.push(path);
            } else if file_type.is_file()
                && path
                    .extension()
                    .map(|extension| extension == "rs")
                    .unwrap_or(false)
            {
                let text = std::fs::read_to_string(&path)
                    .map_err(|error| format!("could not read `{}`: {error}", path.display()))?;
                files.push(SourceFile {
                    path: relative(root, &path),
                    text,
                });
            }
        }
    }

    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Every file that does not parse, with the parser's message.
///
/// An empty result is the proof: `syn` parsed each file, and that is the whole
/// claim of the `parse` stage.
pub fn parse_failures(files: &[SourceFile]) -> Vec<(String, String)> {
    let mut failures = Vec::new();
    for file in files {
        if let Err(error) = syn::parse_file(&file.text) {
            failures.push((file.path.clone(), error.to_string()));
        }
    }
    failures
}

/// The digest a certificate carries: SHA-256 over the sorted files.
///
/// Paths and lengths are hashed with the text, so renaming a file or moving
/// bytes between files changes the digest.
pub fn digest(files: &[SourceFile]) -> String {
    let mut hasher = Sha256::new();
    for file in files {
        hasher.update(file.path.as_bytes());
        hasher.update([0u8]);
        hasher.update((file.text.len() as u64).to_le_bytes());
        hasher.update(file.text.as_bytes());
    }
    format!("sha256:{}", hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(DIGITS[(byte >> 4) as usize] as char);
        text.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_crate(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "rust-anything-sources-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"probe\"\n").unwrap();
        std::fs::write(root.join("src/lib.rs"), "pub fn one() -> i64 { 1 }\n").unwrap();
        std::fs::write(root.join("src/broken.rs"), "fn broken( {\n").unwrap();
        // Neither of these may be discovered.
        std::fs::write(
            root.join("target/debug/generated.rs"),
            "not rust at all {\n",
        )
        .unwrap();
        std::fs::write(root.join("src/notes.txt"), "not rust\n").unwrap();
        root
    }

    #[test]
    fn absolute_resolves_dots_without_climbing_out_of_the_root() {
        let here = absolute(Path::new("src/../src/./lib.rs")).unwrap();
        assert!(here.is_absolute());
        assert!(here.ends_with("src/lib.rs") || here.ends_with("src\\lib.rs"));
        assert!(!here.to_string_lossy().contains(".."));

        // `/` is a root on every platform, but only absolute on unix, so the
        // assertion is that climbing stops at the same place as the root.
        let root = absolute(Path::new("/")).unwrap();
        let climbed = absolute(Path::new("/../..")).unwrap();
        assert_eq!(climbed, root);
    }

    #[test]
    fn finds_the_crate_from_a_nested_directory() {
        let root = temp_crate("nested");
        let nested = manifest_dir(&root.join("src")).unwrap();
        assert_eq!(nested, manifest_dir(&root).unwrap());
        assert!(nested.join("Cargo.toml").is_file());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn manifests_are_accepted_and_other_files_are_not() {
        let root = temp_crate("manifest");
        let from_manifest = manifest_dir(&root.join("Cargo.toml")).unwrap();
        assert!(from_manifest.join("Cargo.toml").is_file());

        let error = manifest_dir(&root.join("src/lib.rs")).unwrap_err();
        assert!(error.contains("is not a Cargo.toml"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn discovery_skips_build_output_and_other_languages() {
        let root = temp_crate("discover");
        let files = discover(&root).unwrap();
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, vec!["src/broken.rs", "src/lib.rs"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn parsing_reports_the_file_that_does_not_parse() {
        let root = temp_crate("parse");
        let files = discover(&root).unwrap();
        let failures = parse_failures(&files);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, "src/broken.rs");
        assert!(!failures[0].1.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn digests_cover_paths_and_contents() {
        let one = vec![SourceFile {
            path: "src/a.rs".to_string(),
            text: "fn a() {}".to_string(),
        }];
        let first = digest(&one);
        assert!(first.starts_with("sha256:"));
        assert_eq!(first.len(), "sha256:".len() + 64);

        let mut changed = one.clone();
        changed[0].text = "fn a() { }".to_string();
        assert_ne!(digest(&changed), first);

        // Moving content between two files is a different crate.
        let split = vec![
            SourceFile {
                path: "src/a.rs".to_string(),
                text: "fn a() {}".to_string(),
            },
            SourceFile {
                path: "src/b.rs".to_string(),
                text: String::new(),
            },
        ];
        assert_ne!(digest(&split), first);
    }

    #[test]
    fn hex_is_lowercase_and_padded() {
        assert_eq!(hex(&[0x00, 0x0f, 0xff]), "000fff");
    }
}
