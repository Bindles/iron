//! Shared guest fixtures for the integration tests.
//!
//! The demo and Tower/Hyper guests are built once per source revision and
//! cached under `target/hotreload-test-fixtures`. A cross-process lock file
//! makes concurrent test binaries wait for one cargo build instead of starting
//! duplicate builds. Each test copies the cached library to its own temporary
//! folder before loading it: on Windows a loaded library locks its file object,
//! so loading the shared cache path would block other tests or reuse.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use hotreload::CargoBuilder;

const DEMO_PACKAGE: &str = "hotreload-demo-guest";
const HYPER_PACKAGE: &str = "hotreload-hyper-guest";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the workspace root exists")
}

fn cache_dir() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("target"));
    target.join("hotreload-test-fixtures")
}

fn manifest_for(relative: &str) -> PathBuf {
    workspace_root().join(relative)
}

fn demo_manifest() -> PathBuf {
    manifest_for("examples/hot-reload/guest/Cargo.toml")
}

fn hyper_manifest() -> PathBuf {
    manifest_for("examples/hot-reload/hyper-guest/Cargo.toml")
}

/// The demo guest, built at most once for all tests in this process and shared
/// with other test processes through the on-disk cache.
pub fn demo_guest() -> &'static Path {
    static DEMO: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    match DEMO.get_or_init(|| build_once("demo", &demo_manifest(), DEMO_PACKAGE, &[])) {
        Ok(path) => path,
        Err(error) => panic!("the demo guest fixture did not build: {error}"),
    }
}

/// The Tower/Hyper guest, with or without its `next` feature. Both variants
/// are built at most once and cached separately.
pub fn hyper_guest(next: bool) -> &'static Path {
    static DEFAULT: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    static NEXT: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    let slot = if next { &NEXT } else { &DEFAULT };
    let features: &[&str] = if next { &["next"] } else { &[] };
    match slot.get_or_init(|| {
        build_once(
            if next { "hyper-next" } else { "hyper-default" },
            &hyper_manifest(),
            HYPER_PACKAGE,
            features,
        )
    }) {
        Ok(path) => path,
        Err(error) => panic!("the Tower/Hyper guest fixture did not build: {error}"),
    }
}

/// Copy a shared cached library to a test-owned path before loading it.
///
/// Windows keeps a loaded DLL locked against deletion and replacement. Tests
/// therefore load only copies in their own temporary folder and remove that
/// folder after dropping every generation.
pub fn copy_fixture(shared: &Path, directory: &Path, name: &str) -> PathBuf {
    fs::create_dir_all(directory).unwrap_or_else(|error| {
        panic!(
            "could not create fixture folder {}: {error}",
            directory.display()
        )
    });
    let destination = directory.join(format!("{name}{}", std::env::consts::DLL_SUFFIX));
    fs::copy(shared, &destination).unwrap_or_else(|error| {
        panic!(
            "could not copy fixture {} to {}: {error}",
            shared.display(),
            destination.display()
        )
    });
    // A freshly copied DLL costs about 220 ms on its first read on Windows
    // (real-time scan and cache fill), versus about 6 ms after that. Read the
    // copy once here so the load path does not pay that cold-start spike.
    fs::read(&destination).unwrap_or_else(|error| {
        panic!(
            "could not pre-read fixture copy {}: {error}",
            destination.display()
        )
    });
    destination
}

struct FixtureLock {
    path: PathBuf,
}

impl Drop for FixtureLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn build_once(
    label: &str,
    manifest: &Path,
    package: &str,
    features: &[&str],
) -> Result<PathBuf, String> {
    let fingerprint = fixture_fingerprint(label, manifest, package, features)?;
    let artifact = cache_dir().join(format!(
        "{label}-{fingerprint:016x}.{}",
        std::env::consts::DLL_EXTENSION
    ));
    if artifact.is_file() {
        return Ok(artifact);
    }
    fs::create_dir_all(cache_dir()).map_err(|error| {
        format!(
            "could not create fixture cache {}: {error}",
            cache_dir().display()
        )
    })?;
    let lock_path = artifact.with_extension("lock");
    let deadline = Instant::now() + Duration::from_secs(600);
    loop {
        if artifact.is_file() {
            return Ok(artifact);
        }
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
        {
            Ok(mut lock_file) => {
                let _lock = FixtureLock {
                    path: lock_path.clone(),
                };
                let _ = write!(lock_file, "{}", std::process::id());
                // Another process may have finished while this one opened the
                // lock after it was released.
                if artifact.is_file() {
                    return Ok(artifact);
                }
                let builder = CargoBuilder::new(manifest, package);
                let builder = if features.is_empty() {
                    builder
                } else {
                    builder.features(features.iter().map(|feature| feature.to_string()))
                };
                let built = builder
                    .build()
                    .map_err(|error| format!("{package} build failed: {error}"))?;
                let temporary = artifact.with_extension(format!(
                    "{}.tmp-{}",
                    std::env::consts::DLL_EXTENSION,
                    std::process::id()
                ));
                if let Err(error) = fs::copy(&built, &temporary) {
                    let _ = fs::remove_file(&temporary);
                    return Err(format!(
                        "could not cache {} from {}: {error}",
                        package,
                        built.display()
                    ));
                }
                match fs::rename(&temporary, &artifact) {
                    Ok(()) => return Ok(artifact),
                    Err(_) if artifact.is_file() => {
                        let _ = fs::remove_file(&temporary);
                        return Ok(artifact);
                    }
                    Err(error) => {
                        let _ = fs::remove_file(&temporary);
                        return Err(format!(
                            "could not publish cached {} to {}: {error}",
                            package,
                            artifact.display()
                        ));
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                // Remove a lock left by an interrupted process after ten
                // minutes, then wait for the active builder.
                let stale = fs::metadata(&lock_path)
                    .and_then(|metadata| metadata.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .is_some_and(|age| age > Duration::from_secs(600));
                if stale {
                    let _ = fs::remove_file(&lock_path);
                } else if Instant::now() >= deadline {
                    return Err(format!(
                        "timed out waiting for the fixture lock {}",
                        lock_path.display()
                    ));
                } else {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            Err(error) => {
                return Err(format!(
                    "could not create fixture lock {}: {error}",
                    lock_path.display()
                ))
            }
        }
    }
}

fn fixture_fingerprint(
    label: &str,
    manifest: &Path,
    package: &str,
    features: &[&str],
) -> Result<u64, String> {
    let root = workspace_root();
    let mut files = BTreeMap::new();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    fnv_update(&mut hash, label.as_bytes());
    fnv_update(&mut hash, package.as_bytes());
    for feature in features {
        fnv_update(&mut hash, feature.as_bytes());
    }

    let manifest_relative = manifest
        .strip_prefix(&root)
        .map_err(|error| format!("fixture manifest {}: {error}", manifest.display()))?;
    files.insert(manifest_relative.to_path_buf(), manifest.to_path_buf());
    if let Some(directory) = manifest.parent() {
        collect_files(&root, &directory.join("src"), &mut files)?;
    }
    for relative in [
        "Cargo.toml",
        "Cargo.lock",
        "crates/hotreload/Cargo.toml",
        "crates/hotreload/src",
        "crates/hotreload-axum/Cargo.toml",
        "crates/hotreload-axum/src",
    ] {
        let path = root.join(relative);
        if path.is_dir() {
            collect_files(&root, &path, &mut files)?;
        } else if path.is_file() {
            files.insert(PathBuf::from(relative), path);
        }
    }
    for (relative, path) in files {
        fnv_update(&mut hash, relative.to_string_lossy().as_bytes());
        let bytes = fs::read(&path)
            .map_err(|error| format!("could not read fixture input {}: {error}", path.display()))?;
        fnv_update(&mut hash, &bytes);
    }
    Ok(hash)
}

fn collect_files(
    root: &Path,
    directory: &Path,
    files: &mut BTreeMap<PathBuf, PathBuf>,
) -> Result<(), String> {
    let entries = fs::read_dir(directory).map_err(|error| {
        format!(
            "could not read fixture directory {}: {error}",
            directory.display()
        )
    })?;
    for entry in entries {
        let path = entry
            .map_err(|error| format!("could not read fixture entry: {error}"))?
            .path();
        if path.is_dir() {
            collect_files(root, &path, files)?;
        } else if path.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|error| format!("fixture path {}: {error}", path.display()))?
                .to_path_buf();
            files.insert(relative, path);
        }
    }
    Ok(())
}

fn fnv_update(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    *hash ^= 0;
    *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
}
