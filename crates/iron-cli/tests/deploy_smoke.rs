//! End-to-end checks for `iron deploy:init` and `iron smoke` (card A2-17).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn iron() -> Command {
    Command::new(env!("CARGO_BIN_EXE_iron"))
}

fn repo_root() -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    // `canonicalize` returns a verbatim `\\?\` path on Windows; Cargo path
    // dependencies cannot use that prefix.
    let text = path.to_string_lossy();
    match text.strip_prefix("\\\\?\\") {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
    }
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "iron-deploy-smoke-it-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn generated_app(root: &Path, name: &str) -> PathBuf {
    let app = root.join(name);
    let iron_path = repo_root().join("crates/iron");
    let output = iron()
        .args([
            "new",
            name,
            app.to_str().unwrap(),
            "--iron-path",
            iron_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "iron new failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    app
}

#[test]
fn deploy_init_writes_the_manifest_and_refuses_to_clobber_without_force() {
    let root = temp_dir("init");
    let app = generated_app(&root, "blog");

    let first = iron()
        .args(["deploy:init"])
        .current_dir(&app)
        .output()
        .unwrap();
    assert!(
        first.status.success(),
        "deploy:init failed: {}{}",
        String::from_utf8_lossy(&first.stdout),
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(app.join("Dockerfile").is_file());
    assert!(app.join(".dockerignore").is_file());
    assert!(app.join("deploy.json").is_file());
    let dockerfile = std::fs::read_to_string(app.join("Dockerfile")).unwrap();
    assert!(dockerfile.contains("HEALTHCHECK"));
    assert!(dockerfile.contains("http://127.0.0.1:3000/health"));
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(app.join("deploy.json")).unwrap()).unwrap();
    assert_eq!(manifest["schemaVersion"], 1);
    assert_eq!(manifest["name"], "blog");
    assert_eq!(manifest["container"]["healthcheck"]["path"], "/health");
    assert_eq!(manifest["container"]["healthcheck"]["readyPath"], "/ready");
    assert_eq!(manifest["environment"]["PORT"], "3000");

    let second = iron()
        .args(["deploy:init", "--json"])
        .current_dir(&app)
        .output()
        .unwrap();
    assert_eq!(second.status.code(), Some(1));
    let text = String::from_utf8_lossy(&second.stdout);
    let document: Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(document["schemaVersion"], 1);
    assert_eq!(document["ok"], false);
    assert_eq!(document["exitCode"], 1);
    assert_eq!(document["error"]["where"], "iron deploy:init");
    assert!(document["error"]["summary"]
        .as_str()
        .unwrap()
        .contains("already exists"));

    let forced = iron()
        .args(["deploy:init", "--force"])
        .current_dir(&app)
        .output()
        .unwrap();
    assert!(forced.status.success());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_generated_app_passes_deploy_init_and_smoke() {
    let root = temp_dir("smoke");
    let app = generated_app(&root, "smokeapp");
    let scaffold = iron()
        .args(["generate", "scaffold", "post", "title:string"])
        .current_dir(&app)
        .output()
        .unwrap();
    assert!(
        scaffold.status.success(),
        "scaffold failed: {}{}",
        String::from_utf8_lossy(&scaffold.stdout),
        String::from_utf8_lossy(&scaffold.stderr)
    );
    let deploy = iron()
        .args(["deploy:init"])
        .current_dir(&app)
        .output()
        .unwrap();
    assert!(
        deploy.status.success(),
        "deploy:init failed: {}",
        String::from_utf8_lossy(&deploy.stderr)
    );

    let output: Output = iron().arg("smoke").current_dir(&app).output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "iron smoke failed with {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status.code()
    );
    assert!(stdout.contains("ok  GET /  200"), "{stdout}");
    assert!(stdout.contains("ok  GET /health  200 healthy"), "{stdout}");
    assert!(stdout.contains("ok  GET /ready  200 healthy"), "{stdout}");
    assert!(stdout.contains("ok  route GET /posts"), "{stdout}");
    assert!(stdout.contains("Smoke passed: 4 checks."), "{stdout}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_core_starter_syncs_deploys_and_passes_smoke() {
    let root = temp_dir("core-starter");
    let app = root.join("notes");
    let iron_path = repo_root().join("crates/iron");
    let created = iron()
        .args([
            "new",
            "notes",
            app.to_str().unwrap(),
            "--core",
            "--iron-path",
            iron_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&created.stdout);
    assert!(
        created.status.success(),
        "iron new --core failed: {stdout}{}",
        String::from_utf8_lossy(&created.stderr)
    );
    assert!(stdout.contains("Iron core starter"), "{stdout}");
    assert!(app.join("core/app.up").is_file());
    assert!(app.join("core/views/blog.rb").is_file());
    assert!(app.join("src/generated_core.rs").is_file());
    let routes = std::fs::read_to_string(app.join("src/routes.rs")).unwrap();
    assert!(routes.contains("// iron:core begin"), "{routes}");
    assert!(
        routes.contains("resources_only::<PostsController>(\"posts\""),
        "{routes}"
    );
    assert!(routes.contains("// iron:core end"), "{routes}");

    // The first sync already ran; check, dry run and openapi agree.
    let check = iron()
        .args(["core", "sync", "--check"])
        .current_dir(&app)
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "core sync --check failed: {}{}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
    let dry = iron()
        .args(["core", "sync", "--dry-run"])
        .current_dir(&app)
        .output()
        .unwrap();
    let dry_out = String::from_utf8_lossy(&dry.stdout).into_owned();
    assert!(dry.status.success(), "{dry_out}");
    assert!(
        dry_out.contains("ok: dry run, up to date; revision "),
        "{dry_out}"
    );
    let openapi = iron()
        .args(["core", "openapi"])
        .current_dir(&app)
        .output()
        .unwrap();
    assert!(openapi.status.success());
    let document: Value = serde_json::from_slice(&openapi.stdout).unwrap();
    assert_eq!(document["openapi"], "3.1.0");
    assert!(document["paths"]["/posts"]["post"].is_object());
    let script = iron()
        .args(["core", "script"])
        .current_dir(&app)
        .output()
        .unwrap();
    assert!(script.status.success());
    let steps: Value = serde_json::from_slice(&script.stdout).unwrap();
    assert!(steps.as_array().unwrap().len() >= 10, "{steps}");
    assert_eq!(steps[0]["method"], "GET");
    assert_eq!(steps[0]["path"], "/posts?limit=100&offset=0");

    // deploy:init knows the core store and puts it in the manifest and image.
    let deploy = iron()
        .args(["deploy:init"])
        .current_dir(&app)
        .output()
        .unwrap();
    let deploy_out = String::from_utf8_lossy(&deploy.stdout).into_owned();
    assert!(
        deploy.status.success(),
        "deploy:init failed: {deploy_out}{}",
        String::from_utf8_lossy(&deploy.stderr)
    );
    assert!(
        deploy_out.contains("Core store: file /app/db/core.json"),
        "{deploy_out}"
    );
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(app.join("deploy.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["environment"]["IRON_CORE_DATA"],
        "/app/db/core.json"
    );
    let dockerfile = std::fs::read_to_string(app.join("Dockerfile")).unwrap();
    assert!(
        dockerfile.contains("IRON_CORE_DATA=/app/db/core.json"),
        "{dockerfile}"
    );

    // Smoke sets a temporary store and checks the resource route and header.
    let mut target = repo_root().join("target");
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        let dir = PathBuf::from(dir);
        target = if dir.is_absolute() {
            dir
        } else {
            repo_root().join(dir)
        };
    }
    let output = iron()
        .arg("smoke")
        .current_dir(&app)
        .env("CARGO_TARGET_DIR", &target)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "iron smoke failed with {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status.code()
    );
    assert!(stdout.contains("ok  GET /health  200 healthy"), "{stdout}");
    assert!(stdout.contains("ok  GET /ready  200 healthy"), "{stdout}");
    assert!(stdout.contains("ok  route GET /posts"), "{stdout}");
    assert!(
        stdout.contains("ok  GET /posts  200 json, revision "),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok  core verify  22 steps match core/app.up, revision "),
        "{stdout}"
    );
    assert!(stdout.contains("Smoke passed: 5 checks."), "{stdout}");
    let _ = std::fs::remove_dir_all(&root);
}
