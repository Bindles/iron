//! Boot tests for the asset pipeline that need `Application`.
//!
//! The asset functions moved to `iron-view`; these two tests exercise the
//! framework's boot step, so they stay beside `Application`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::config::Environment;
use crate::{Application, Config};

fn fixture(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "iron-assets-{}-{name}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// The manifest as logical name → path, read the way the build writes it.
fn manifest_entries(public_root: &Path) -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(public_root.join("assets/manifest.json")).unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    value
        .as_object()
        .expect("the manifest is an object")
        .iter()
        .filter_map(|(name, path)| path.as_str().map(|path| (name.clone(), path.to_string())))
        .collect()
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

    let config = Config::new("boot")
        .with_environment(Environment::Production)
        .with_public(&public)
        .with_views(&views);
    let app = Application::with_config(config).unwrap();
    assert_eq!(app.prepare_assets().unwrap(), 1);
    assert!(manifest_entries(&public).contains_key("app.css"));
    assert_eq!(app.prepare_assets().unwrap(), 1, "idempotent");

    let development = Config::new("dev").with_public(&public).with_views(&views);
    let dev_app = Application::with_config(development).unwrap();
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

    let config = Config::new("broken")
        .with_environment(Environment::Production)
        .with_public(&public)
        .with_views(&views);
    let app = Application::with_config(config).unwrap();
    let error = app.prepare_assets().unwrap_err();
    assert_eq!(error.kind(), "config");

    let _ = std::fs::remove_dir_all(root);
}
