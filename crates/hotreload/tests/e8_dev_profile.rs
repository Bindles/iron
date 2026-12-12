//! E8: a worker with its own `[profile.dev]` still builds with the fast-dev
//! arguments, and the builder does not edit the manifest.

#![cfg(feature = "builder")]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hotreload::CargoBuilder;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        let root = std::env::temp_dir().join(format!(
            "hotreload-e8-{}-{:x}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        Temp(root)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn worker(temp: &Temp) -> (PathBuf, String) {
    let manifest = temp.0.join("Cargo.toml");
    let text = "\
[package]
name = \"e8-profile-worker\"
version = \"0.1.0\"
edition = \"2021\"

[lib]
crate-type = [\"cdylib\"]

[profile.dev]
debug = true
";
    fs::write(&manifest, text).unwrap();
    fs::write(
        temp.0.join("src/lib.rs"),
        "#[no_mangle]\npub extern \"C\" fn e8_probe() -> u32 { 8 }\n",
    )
    .unwrap();
    (manifest, text.to_string())
}

#[test]
fn a_worker_with_a_dev_profile_builds_and_its_manifest_is_unchanged() {
    let temp = Temp::new();
    let (manifest, before) = worker(&temp);
    assert!(
        before.contains("[profile.dev]"),
        "the fixture must exercise the existing-profile path"
    );

    let artifact = CargoBuilder::new(&manifest, "e8-profile-worker")
        .build()
        .expect("a worker with [profile.dev] builds");

    assert!(artifact.is_file(), "{} is not a file", artifact.display());
    assert_eq!(
        fs::read_to_string(Path::new(&manifest)).unwrap(),
        before,
        "the builder must not edit the worker manifest"
    );
}
