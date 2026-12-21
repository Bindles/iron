//! `iron deploy:init`: write a container definition and a deploy manifest.
//!
//! The generated files need no cloud credentials. `Dockerfile` is a
//! multi-stage build with a `HEALTHCHECK` against `/health`; `.dockerignore`
//! keeps build output and local databases out of the context; `deploy.json`
//! is a schema-1 manifest that names the container port, health checks and
//! runtime environment.

use std::path::Path;

use serde_json::json;

/// The container file written by `iron deploy:init`.
pub const DOCKERFILE: &str = "Dockerfile";
/// The context filter written by `iron deploy:init`.
pub const DOCKERIGNORE: &str = ".dockerignore";
/// The deploy manifest written by `iron deploy:init`.
pub const MANIFEST: &str = "deploy.json";

/// The manifest schema version.
pub const SCHEMA_VERSION: u32 = 1;

/// Run `iron deploy:init` in `root`.
pub fn init(root: &Path, force: bool) -> Result<(), String> {
    if !root.join("Cargo.toml").is_file() {
        return Err("no Cargo.toml here; run `iron deploy:init` inside an application".to_string());
    }
    if !root.join("src/main.rs").is_file() {
        return Err(
            "no src/main.rs here; run `iron deploy:init` inside an application".to_string(),
        );
    }
    let name = package_name(root)?;
    let core = detect_core(root)?;
    let core_data = core.as_ref().map(|core| core.data);
    let generated = [
        (DOCKERFILE, dockerfile(&name, core_data)),
        (DOCKERIGNORE, dockerignore().to_string()),
        (MANIFEST, manifest(&name, core_data)),
    ];
    for (relative, _) in &generated {
        if root.join(relative).exists() && !force {
            return Err(format!(
                "`{relative}` already exists; pass `--force` to overwrite it"
            ));
        }
    }
    for (relative, contents) in &generated {
        std::fs::write(root.join(relative), contents)
            .map_err(|error| format!("could not write {relative}: {error}"))?;
        println!("Created {relative}");
    }

    let main = std::fs::read_to_string(root.join("src/main.rs")).unwrap_or_default();
    if main.contains("mount_health") {
        println!("Health check: GET /health; readiness: GET /ready");
    } else {
        println!(
            "Note: src/main.rs does not call `app.mount_health()`; add it so /health and /ready answer"
        );
    }
    if let Some(core) = &core {
        if core.units > 1 {
            println!(
                "Core store: folder {} (IRON_CORE_DATA) holding one <segment>.json per resource ({} resources); /app/db is a volume",
                core.data, core.units
            );
        } else {
            println!(
                "Core store: file {} (IRON_CORE_DATA); /app/db is a volume",
                core.data
            );
        }
    }
    println!();
    println!("Next:");
    println!("  docker build -t {name} .");
    println!("  iron smoke");
    Ok(())
}

/// Core store settings for an app that has `core/app.up`.
struct CoreDeploy {
    /// The `IRON_CORE_DATA` path inside the container.
    data: &'static str,
    units: usize,
}

/// Read `core/app.up` when it exists. A broken core file is an error, not a
/// silent fall back to a non-core deploy.
fn detect_core(root: &Path) -> Result<Option<CoreDeploy>, String> {
    let path = root.join("core/app.up");
    if !path.is_file() {
        return Ok(None);
    }
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read core/app.up: {error}"))?;
    let program = iron_up::parse(iron_up::Language::Up, &source)
        .map_err(|error| format!("core/app.up is not a valid core app: {}", error.message()))?;
    program
        .validate()
        .map_err(|error| format!("core/app.up is not a valid core app: {}", error.message()))?;
    let units = program.units.len();
    Ok(Some(CoreDeploy {
        data: if units > 1 {
            "/app/db/core"
        } else {
            "/app/db/core.json"
        },
        units,
    }))
}

/// Read the package name from `[package]` in `Cargo.toml`.
pub(crate) fn package_name(root: &Path) -> Result<String, String> {
    let manifest = std::fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|error| format!("could not read Cargo.toml: {error}"))?;
    let mut in_package = false;
    for line in manifest.lines() {
        let line = line.trim();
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
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('"') else {
            continue;
        };
        let Some(name) = rest.split('"').next() else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        if !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        {
            return Err(format!(
                "package name `{name}` must use only ASCII letters, digits, `_` or `-` for deploy:init"
            ));
        }
        return Ok(name.to_string());
    }
    Err("Cargo.toml has no `name` under [package]".to_string())
}

/// The multi-stage container definition with a `/health` check.
fn dockerfile(name: &str, core_data: Option<&str>) -> String {
    let core_env = match core_data {
        Some(data) => format!(" \\\n    IRON_CORE_DATA={data}"),
        None => String::new(),
    };
    DOCKERFILE_TEMPLATE
        .replace("%%APP%%", name)
        .replace("%%CORE_ENV%%", &core_env)
}

fn dockerignore() -> &'static str {
    "target\n.git\n.gitignore\ndb/*.json\ndb/*.sqlite3\ndb/*.tmp\n"
}

/// The schema-1 deploy manifest.
fn manifest(name: &str, core_data: Option<&str>) -> String {
    let mut environment = serde_json::Map::new();
    environment.insert("HOST".to_string(), json!("0.0.0.0"));
    environment.insert("PORT".to_string(), json!("3000"));
    environment.insert("IRON_ENV".to_string(), json!("production"));
    if let Some(data) = core_data {
        environment.insert("IRON_CORE_DATA".to_string(), json!(data));
    }
    let document = json!({
        "schemaVersion": SCHEMA_VERSION,
        "name": name,
        "container": {
            "dockerfile": DOCKERFILE,
            "port": 3000,
            "healthcheck": {
                "path": "/health",
                "readyPath": "/ready",
                "intervalSeconds": 30,
                "timeoutSeconds": 3,
                "retries": 3
            }
        },
        "environment": serde_json::Value::Object(environment)
    });
    let mut text = serde_json::to_string_pretty(&document).unwrap_or_default();
    text.push('\n');
    text
}

const DOCKERFILE_TEMPLATE: &str = r#"# syntax=docker/dockerfile:1
# Generated by `iron deploy:init` for %%APP%%.
# Build context is this application directory:
#   docker build -t %%APP%% .
# Cargo dependencies must resolve inside the context. If Cargo.toml names a
# local iron checkout by path, vendor it (`cargo vendor`) or use a published
# iron-framework dependency before building the image.

FROM rust:1.89-bookworm AS builder
WORKDIR /build
COPY . .
RUN cargo build --release

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
RUN mkdir -p /app/db
COPY --from=builder /build/target/release/%%APP%% /usr/local/bin/%%APP%%
COPY --from=builder /build/views /app/views
COPY --from=builder /build/public /app/public
ENV HOST=0.0.0.0 \
    PORT=3000 \
    IRON_ENV=production%%CORE_ENV%%
EXPOSE 3000
VOLUME ["/app/db"]
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:3000/health || exit 1
CMD ["%%APP%%"]
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_app(label: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "iron-deploy-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"blog\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/main.rs"),
            "async fn main() { let mut app = Application::new(\"blog\"); app.mount_health(); }\n",
        )
        .unwrap();
        root
    }

    #[test]
    fn writes_dockerfile_dockerignore_and_a_health_checked_manifest() {
        let root = temp_app("init");
        init(&root, false).unwrap();

        let dockerfile = std::fs::read_to_string(root.join(DOCKERFILE)).unwrap();
        assert!(dockerfile.contains("FROM rust:1.89-bookworm AS builder"));
        assert!(dockerfile.contains("HEALTHCHECK"));
        assert!(dockerfile.contains("curl -fsS http://127.0.0.1:3000/health"));
        assert!(dockerfile.contains("CMD [\"blog\"]"));
        assert!(dockerfile.contains("/build/target/release/blog"));
        let ignore = std::fs::read_to_string(root.join(DOCKERIGNORE)).unwrap();
        assert!(ignore.contains("target"));
        assert!(ignore.contains("db/*.json"));

        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(MANIFEST)).unwrap()).unwrap();
        assert_eq!(manifest["schemaVersion"], 1);
        assert_eq!(manifest["name"], "blog");
        assert_eq!(manifest["container"]["dockerfile"], "Dockerfile");
        assert_eq!(manifest["container"]["port"], 3000);
        assert_eq!(manifest["container"]["healthcheck"]["path"], "/health");
        assert_eq!(manifest["container"]["healthcheck"]["readyPath"], "/ready");
        assert_eq!(manifest["environment"]["HOST"], "0.0.0.0");
        assert_eq!(manifest["environment"]["PORT"], "3000");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn refuses_to_overwrite_without_force_and_force_replaces() {
        let root = temp_app("force");
        init(&root, false).unwrap();
        std::fs::write(root.join(DOCKERFILE), "custom\n").unwrap();
        let error = init(&root, false).unwrap_err();
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(
            std::fs::read_to_string(root.join(DOCKERFILE)).unwrap(),
            "custom\n"
        );
        init(&root, true).unwrap();
        let dockerfile = std::fs::read_to_string(root.join(DOCKERFILE)).unwrap();
        assert!(dockerfile.contains("HEALTHCHECK"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn detects_a_core_app_and_sets_its_store_path() {
        // Single-resource core app: one store file.
        let root = temp_app("core-single");
        std::fs::create_dir_all(root.join("core")).unwrap();
        let blog = iron_up::up::print(&iron_up::demo::blog_program()).unwrap();
        std::fs::write(root.join("core/app.up"), &blog).unwrap();
        init(&root, false).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(MANIFEST)).unwrap()).unwrap();
        assert_eq!(
            manifest["environment"]["IRON_CORE_DATA"],
            "/app/db/core.json"
        );
        assert_eq!(manifest["environment"]["IRON_ENV"], "production");
        let dockerfile = std::fs::read_to_string(root.join(DOCKERFILE)).unwrap();
        assert!(
            dockerfile.contains(
                "IRON_ENV=production \\\n    IRON_CORE_DATA=/app/db/core.json\nEXPOSE 3000"
            ),
            "{dockerfile}"
        );
        assert!(dockerfile.contains("VOLUME [\"/app/db\"]"));
        let _ = std::fs::remove_dir_all(root);

        // Multi-resource core app: a folder, one file per resource.
        let root = temp_app("core-multi");
        std::fs::create_dir_all(root.join("core")).unwrap();
        let catalog = iron_up::up::print(&iron_up::demo::catalog_program()).unwrap();
        std::fs::write(root.join("core/app.up"), catalog).unwrap();
        init(&root, false).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(MANIFEST)).unwrap()).unwrap();
        assert_eq!(manifest["environment"]["IRON_CORE_DATA"], "/app/db/core");
        let dockerfile = std::fs::read_to_string(root.join(DOCKERFILE)).unwrap();
        assert!(dockerfile.contains("IRON_CORE_DATA=/app/db/core\n"));
        let _ = std::fs::remove_dir_all(root);

        // A plain app keeps the manifest without IRON_CORE_DATA.
        let root = temp_app("core-none");
        init(&root, false).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(MANIFEST)).unwrap()).unwrap();
        assert!(manifest["environment"].get("IRON_CORE_DATA").is_none());
        let dockerfile = std::fs::read_to_string(root.join(DOCKERFILE)).unwrap();
        assert!(!dockerfile.contains("IRON_CORE_DATA"));
        assert!(dockerfile.contains("IRON_ENV=production\nEXPOSE 3000"));
        let _ = std::fs::remove_dir_all(root);

        // A broken core/app.up is refused with a clear error.
        let root = temp_app("core-broken");
        std::fs::create_dir_all(root.join("core")).unwrap();
        std::fs::write(root.join("core/app.up"), "model Post\n  bogus\n").unwrap();
        let error = init(&root, false).unwrap_err();
        assert!(
            error.contains("core/app.up is not a valid core app"),
            "{error}"
        );
        assert!(!root.join(MANIFEST).exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn refuses_directories_that_are_not_applications() {
        let root = std::env::temp_dir().join(format!(
            "iron-deploy-empty-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let error = init(&root, false).unwrap_err();
        assert!(error.contains("no Cargo.toml"), "{error}");
        let _ = std::fs::remove_dir_all(root);
    }
}
