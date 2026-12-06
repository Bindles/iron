//! `iron dev`: rebuild and restart the application when Rust changes.
//!
//! Rails' development server reloads application code between requests; Rust
//! is compiled ahead of time, so the nearest honest thing is a watcher that
//! rebuilds and restarts the process. Templates keep the framework's own hot
//! reloading: a change under `views/` is noticed and reported, but it does not
//! restart the server.
//!
//! ## What is watched
//!
//! * `src/**/*.rs` — a restart.
//! * `Cargo.toml` — a restart, because a dependency or feature changed.
//! * `config/**` — a restart, because settings are read at boot.
//! * `views/**` — reported, but not a restart: `iron::view::ViewEngine`
//!   re-reads a template when it changes. `public/` is not watched at all;
//!   those files are served from disk on every request.
//!
//! ## Process handling
//!
//! The application is built with `cargo build` and then run as the *direct*
//! child, not through `cargo run`. Stopping it therefore kills the application
//! itself instead of the cargo wrapper, which would otherwise leave the app
//! listening on its port with no parent. The standard library has no signal
//! handler: on Ctrl+C the child shares the console (and, on Unix, the process
//! group), so it receives the same signal, and the parent exits on the default
//! disposition. A child that ignores SIGINT, and grandchildren the application
//! spawns itself, are outside what `std` can reap; use a process-group wrapper
//! or a supervisor when that matters.
//!
//! The binary is looked up at `$CARGO_TARGET_DIR/debug/<package>` when that
//! variable is set, and at `target/debug/<package>` otherwise. A target
//! directory configured only in `.cargo/config.toml` is not read; generated
//! applications do not use one.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::time::Duration;

/// How often the watched tree is re-read.
const POLL: Duration = Duration::from_millis(250);

/// Run `iron dev` in the current application.
///
/// This function does not return a successful status: the watcher runs until
/// the process is interrupted, or it returns an error it cannot recover from
/// (no `Cargo.toml`, no `src/main.rs`, an application that cannot be spawned).
pub fn run() -> Result<u8, String> {
    let root = Path::new(".");
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).map_err(|error| {
        format!("could not read Cargo.toml ({error}); run `iron dev` inside an application")
    })?;
    if !root.join("src/main.rs").is_file() {
        return Err("no src/main.rs here; run `iron dev` inside an application".to_string());
    }
    let package = package_name(&manifest)
        .ok_or_else(|| "Cargo.toml has no [package] name; cannot find the binary".to_string())?;

    println!("iron dev — watching src/, views/, config/ and Cargo.toml");
    println!("templates reload without a restart; Rust and Cargo.toml changes restart the app");

    let mut stamp = ChangeStamp::scan(root);
    println!("Watching {} Rust file(s)", stamp.rust.files());
    let mut child: Option<Running> = None;
    let mut start = true;

    loop {
        if start {
            start = false;
            match build(root) {
                Ok(()) => {
                    let running = spawn(root, &package)?;
                    println!("Running {}", running.0.id());
                    child = Some(running);
                }
                Err(error) => eprintln!("{error}"),
            }
        }

        if let Some(running) = child.as_mut() {
            if let Some(status) = running.try_wait()? {
                report_exit(status);
                child = None;
            }
        }

        std::thread::sleep(POLL);
        let next = ChangeStamp::scan(root);

        if restart_needed(&stamp, &next) {
            let reason = restart_reason(&stamp, &next).unwrap_or("watched files changed");
            println!("Restarting: {reason}");
            if let Some(mut running) = child.take() {
                running.stop();
            }
            stamp = next;
            start = true;
            continue;
        }
        if views_changed(&stamp, &next) {
            println!("View changed; the running app reloads templates.");
        }
        stamp = next;
    }
}

/// The `[package] name` from a manifest, without a TOML dependency.
///
/// Generated manifests put the key on its own line inside `[package]`; this
/// reads exactly that shape and returns `None` for anything else, so a
/// workspace manifest cannot silently name the wrong binary.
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

/// Build the application, returning the compiler's failure as a message.
fn build(root: &Path) -> Result<(), String> {
    println!("Building…");
    let status = Command::new("cargo")
        .arg("build")
        .current_dir(root)
        .status()
        .map_err(|error| format!("could not run cargo: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "cargo build failed ({status}); waiting for a change"
        ))
    }
}

/// Start the built binary for `package`.
fn spawn(root: &Path, package: &str) -> Result<Running, String> {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let binary = target
        .join("debug")
        .join(format!("{package}{}", std::env::consts::EXE_SUFFIX));
    if !binary.is_file() {
        return Err(format!(
            "cargo build succeeded but {} does not exist; \
             a custom [[bin]] name needs `cargo run` instead",
            binary.display()
        ));
    }
    let child = Command::new(&binary)
        .current_dir(root)
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", binary.display()))?;
    Ok(Running(child))
}

/// The application process, killed and reaped when it is dropped.
struct Running(Child);

impl Running {
    fn try_wait(&mut self) -> Result<Option<ExitStatus>, String> {
        self.0
            .try_wait()
            .map_err(|error| format!("could not check the application: {error}"))
    }

    fn stop(&mut self) {
        // The process may have exited between the check and the kill; that is
        // not an error, and `wait` below still reaps it.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

fn report_exit(status: ExitStatus) {
    match status.code() {
        Some(code) => println!("Application exited with status {code}; waiting for a change."),
        None => println!("Application exited; waiting for a change."),
    }
}

/// A content fingerprint of every file under a watched directory.
///
/// Hashing contents rather than comparing modification times makes a change
/// observable even on a filesystem whose timestamps are coarse, and makes the
/// tests deterministic. The tree is small (`src`, `views`, `config`), and the
/// cost is a few reads every [`POLL`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    hash: u64,
    files: usize,
}

impl Fingerprint {
    /// How many files were hashed.
    pub fn files(&self) -> usize {
        self.files
    }

    fn empty() -> Fingerprint {
        Fingerprint {
            hash: 0xcbf2_9ce4_8422_2325,
            files: 0,
        }
    }
}

/// One snapshot of everything `iron dev` watches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeStamp {
    rust: Fingerprint,
    manifest: Fingerprint,
    config: Fingerprint,
    views: Fingerprint,
}

impl ChangeStamp {
    /// Read the watched tree under `root` (usually `.`).
    ///
    /// A missing directory is an empty fingerprint, not an error: an
    /// application without `config/` or `views/` is still watchable.
    pub fn scan(root: &Path) -> ChangeStamp {
        ChangeStamp {
            rust: fingerprint_dir(&root.join("src"), Some("rs")),
            manifest: fingerprint_file(&root.join("Cargo.toml")),
            config: fingerprint_dir(&root.join("config"), None),
            views: fingerprint_dir(&root.join("views"), None),
        }
    }
}

/// Why the application must restart, or `None` when it can keep running.
///
/// `views_changed` is separate because a template edit must not restart the
/// server; [`run`] prints it and keeps the process.
pub fn restart_reason(old: &ChangeStamp, new: &ChangeStamp) -> Option<&'static str> {
    if old.manifest != new.manifest {
        Some("Cargo.toml changed")
    } else if old.rust != new.rust {
        Some("Rust source changed")
    } else if old.config != new.config {
        Some("config changed")
    } else {
        None
    }
}

/// Whether the application must restart.
pub fn restart_needed(old: &ChangeStamp, new: &ChangeStamp) -> bool {
    restart_reason(old, new).is_some()
}

/// Whether a template changed under `views/`.
pub fn views_changed(old: &ChangeStamp, new: &ChangeStamp) -> bool {
    old.views != new.views
}

fn fingerprint_dir(root: &Path, extension: Option<&str>) -> Fingerprint {
    let mut fingerprint = Fingerprint::empty();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            if file_type.is_dir() {
                pending.push(path);
            } else if file_type.is_file()
                && extension
                    .map(|extension| {
                        path.extension().and_then(|value| value.to_str()) == Some(extension)
                    })
                    .unwrap_or(true)
            {
                fingerprint.mix(&path);
            }
        }
    }
    fingerprint
}

fn fingerprint_file(path: &Path) -> Fingerprint {
    if path.is_file() {
        let mut fingerprint = Fingerprint::empty();
        fingerprint.mix(path);
        fingerprint
    } else {
        Fingerprint::empty()
    }
}

impl Fingerprint {
    fn mix(&mut self, path: &Path) {
        // FNV-1a is fixed by its specification, so a fingerprint does not
        // drift between compiler versions, and it is not a security token.
        let mut hash = self.hash;
        let feed = |hash: &mut u64, bytes: &[u8]| {
            for byte in bytes {
                *hash ^= u64::from(*byte);
                *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        feed(&mut hash, path.to_string_lossy().as_bytes());
        feed(&mut hash, b"\0");
        match std::fs::read(path) {
            Ok(bytes) => feed(&mut hash, &bytes),
            // An unreadable file still changes when it is replaced by a
            // readable one; mixing its name and a marker is enough.
            Err(_) => feed(&mut hash, b"<unreadable>"),
        }
        self.hash = hash;
        self.files += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(label: &str) -> Temp {
            let root = std::env::temp_dir().join(format!(
                "iron-cli-dev-{}-{label}-{:x}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_nanos() as u64)
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(&root).unwrap();
            Temp(root)
        }

        fn write(&self, relative: &str, contents: &str) {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, contents).unwrap();
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_rust_edit_needs_a_restart() {
        let temp = Temp::new("rust");
        temp.write("src/main.rs", "fn main() {}");
        let before = ChangeStamp::scan(&temp.0);

        temp.write("src/main.rs", "fn main() { println!(\"hi\"); }");
        let after = ChangeStamp::scan(&temp.0);

        assert_eq!(restart_reason(&before, &after), Some("Rust source changed"));
        assert!(restart_needed(&before, &after));
        assert!(!views_changed(&before, &after));
    }

    #[test]
    fn a_nested_rust_file_counts_and_views_do_not_restart() {
        let temp = Temp::new("nested");
        temp.write("src/main.rs", "fn main() {}");
        temp.write("src/controllers/posts.rs", "pub fn index() {}");
        temp.write("views/posts/index.html.erb", "<p>one</p>");
        let before = ChangeStamp::scan(&temp.0);

        temp.write("views/posts/index.html.erb", "<p>two</p>");
        let after_view = ChangeStamp::scan(&temp.0);
        assert!(!restart_needed(&before, &after_view));
        assert!(views_changed(&before, &after_view));

        temp.write("src/controllers/posts.rs", "pub fn index() { }\n");
        let after_rust = ChangeStamp::scan(&temp.0);
        assert_eq!(
            restart_reason(&after_view, &after_rust),
            Some("Rust source changed")
        );
    }

    #[test]
    fn a_manifest_or_config_edit_needs_a_restart() {
        let temp = Temp::new("manifest");
        temp.write("Cargo.toml", "[package]\nname = \"blog\"\n");
        temp.write("src/main.rs", "fn main() {}");
        let before = ChangeStamp::scan(&temp.0);

        temp.write("config/app.toml", "port = 3000\n");
        let config = ChangeStamp::scan(&temp.0);
        assert_eq!(
            restart_reason(&before, &config),
            Some("config changed"),
            "a new config file is a change"
        );

        temp.write(
            "Cargo.toml",
            "[package]\nname = \"blog\"\nversion = \"0.2.0\"\n",
        );
        let manifest = ChangeStamp::scan(&temp.0);
        assert_eq!(
            restart_reason(&config, &manifest),
            Some("Cargo.toml changed")
        );
    }

    #[test]
    fn a_same_size_rewrite_is_still_a_change() {
        let temp = Temp::new("same-size");
        temp.write("src/main.rs", "aa");
        let before = ChangeStamp::scan(&temp.0);
        temp.write("src/main.rs", "bb");
        let after = ChangeStamp::scan(&temp.0);
        assert_ne!(before, after);
        assert!(restart_needed(&before, &after));
    }

    #[test]
    fn a_missing_directory_is_an_empty_fingerprint() {
        let temp = Temp::new("missing");
        let stamp = ChangeStamp::scan(&temp.0);
        assert_eq!(stamp.rust.files(), 0);
        assert_eq!(stamp.config.files(), 0);
        assert_eq!(stamp.views.files(), 0);
        assert!(!restart_needed(&stamp, &stamp));
    }

    #[test]
    fn only_rust_files_under_src_restart() {
        let temp = Temp::new("non-rust");
        temp.write("src/main.rs", "fn main() {}");
        temp.write("src/notes.txt", "one");
        let before = ChangeStamp::scan(&temp.0);
        temp.write("src/notes.txt", "two");
        let after = ChangeStamp::scan(&temp.0);
        assert!(!restart_needed(&before, &after));
    }

    #[test]
    fn the_package_name_is_read_from_the_package_section() {
        assert_eq!(
            package_name("[package]\nname = \"blog\"\nversion = \"0.1.0\"\n").as_deref(),
            Some("blog")
        );
        assert_eq!(
            package_name("[workspace]\nmembers = [\"blog\"]\n").as_deref(),
            None
        );
        assert_eq!(
            package_name("[dependencies]\nname = \"iron\"\n").as_deref(),
            None
        );
    }
}
