//! `hotreload init`: write a project with `hotreload.toml`, a worker `cdylib`
//! skeleton and a smoke test that boots the host and proves one swap.
//!
//! The command creates files and never edits or removes an existing one. A
//! target file that already exists is a named error, so running `init` twice
//! in the same folder is safe.

use std::path::{Path, PathBuf};

/// Run `hotreload init [DIR] [--hotreload-path <crates-dir>]`.
pub fn run(args: Vec<String>) -> Result<(), String> {
    let mut dir: Option<PathBuf> = None;
    let mut hotreload_path: Option<PathBuf> = None;
    let mut help = false;
    let mut arguments = args.into_iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--help" | "-h" => help = true,
            "--hotreload-path" => {
                let value = arguments
                    .next()
                    .ok_or("--hotreload-path needs the checkout's crates folder")?;
                hotreload_path = Some(PathBuf::from(value));
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown init argument {other}"));
            }
            other => {
                if dir.is_some() {
                    return Err("init takes at most one folder".into());
                }
                dir = Some(PathBuf::from(other));
            }
        }
    }
    if help {
        println!("{}", usage());
        return Ok(());
    }
    if let Some(path) = &hotreload_path {
        if !path.join("hotreload-axum").join("Cargo.toml").is_file() {
            return Err(format!(
                "--hotreload-path {} does not contain hotreload-axum/Cargo.toml",
                path.display()
            ));
        }
    }
    let dir = dir.unwrap_or_else(|| PathBuf::from("."));
    let created = init_project(&dir, hotreload_path.as_deref())?;
    for path in &created {
        println!("Created {}", path.display());
    }
    println!(
        "\nNext:\n  hotreload        # reads hotreload.toml and serves the worker\n  node smoke.mjs   # boots the host, edits the worker and checks the swap"
    );
    Ok(())
}

fn usage() -> &'static str {
    "Usage:\n  hotreload init [DIR] [--hotreload-path <crates-dir>]\n\nWrites hotreload.toml, worker/Cargo.toml, worker/src/lib.rs, smoke.mjs and\nREADME.md into DIR (default .). It refuses to overwrite an existing file.\n--hotreload-path points the worker dependency at a local checkout's crates\nfolder (the folder that contains hotreload-axum) instead of the published\nversion."
}

fn init_project(dir: &Path, hotreload_path: Option<&Path>) -> Result<Vec<PathBuf>, String> {
    let dependency = match hotreload_path {
        Some(path) => {
            let absolute = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
            let axum = absolute.join("hotreload-axum");
            let text = axum.to_string_lossy().replace('\\', "/");
            // Windows canonical paths start with `\\?\`; drop that prefix so
            // the manifest keeps a plain `C:/...` path.
            let text = text.strip_prefix("//?/").unwrap_or(&text).to_string();
            format!("hotreload-axum = {{ path = \"{text}\", default-features = false }}")
        }
        None => "hotreload-axum = { version = \"1.0.0\", default-features = false }".to_string(),
    };
    let files = [
        ("hotreload.toml", CONFIG.to_string()),
        ("worker/Cargo.toml", worker_manifest(&dependency)),
        ("worker/src/lib.rs", WORKER.to_string()),
        ("smoke.mjs", SMOKE.to_string()),
        ("README.md", README.to_string()),
    ];
    for (relative, _) in &files {
        let target = dir.join(relative);
        if target.exists() {
            return Err(format!(
                "init refuses to overwrite existing file {}",
                target.display()
            ));
        }
    }
    let mut created = Vec::new();
    for (relative, contents) in files {
        let target = dir.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                format!("could not create folder {}: {error}", parent.display())
            })?;
        }
        std::fs::write(&target, contents)
            .map_err(|error| format!("could not write {}: {error}", target.display()))?;
        created.push(target);
    }
    Ok(created)
}

fn worker_manifest(dependency: &str) -> String {
    format!(
        "[package]\nname = \"hotreload-worker\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n\n[dependencies]\naxum = \"0.8\"\n{dependency}\n"
    )
}

const CONFIG: &str = r#"# Settings for the hotreload host. Run `hotreload` in this folder.
manifest = "worker/Cargo.toml"
package = "hotreload-worker"
bind = "127.0.0.1:3000"
health_path = "/health"
max_generations = 64

# watch defaults to the manifest and its src/ folder.
# Add browser lanes when the worker serves templates and assets:
# markup = ["worker/views"]
# css = ["worker/styles"]
# refresh = ["worker/public"]
"#;

const WORKER: &str = r##"//! Reloadable worker generated by `hotreload init`.
//!
//! Edit a route or the page text, save, and the host rebuilds this cdylib
//! and swaps the generation without rebinding the listener.

use axum::response::Html;
use axum::routing::get;
use axum::Router;

const PAGE: &str = r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>hotreload worker</title></head>
<body>
  <h1 id="title">hotreload worker: generation one</h1>
  <p>Edit <code>worker/src/lib.rs</code> and save. The host swaps the worker without a restart.</p>
</body>
</html>
"#;

fn app() -> Router {
    Router::new()
        .route("/", get(|| async { Html(PAGE) }))
        .route("/health", get(|| async { "ok" }))
}

hotreload_axum::export!(
    app(),
    manifest = hotreload_axum::hotreload::WorkerManifest {
        schema_version: hotreload_axum::hotreload::MANIFEST_SCHEMA_VERSION,
        routes: vec![
            hotreload_axum::hotreload::ManifestRoute::new("GET", "/"),
            hotreload_axum::hotreload::ManifestRoute::new("GET", "/health"),
        ],
        health: Some(hotreload_axum::hotreload::ManifestHealth::get("/health")),
        migrations: Vec::new(),
        capabilities: hotreload_axum::hotreload::ManifestCapabilities {
            stream: true,
            ..Default::default()
        },
    }
);
"##;

const SMOKE: &str = r##"// Smoke test for a project written by `hotreload init`.
//
// Usage: node smoke.mjs [--port 3000] [--hotreload <path-to-hotreload>]
//
// Starts the host with ./hotreload.toml, checks the first generation, edits
// worker/src/lib.rs to the second generation and waits for the swap.
import { spawn, spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(fileURLToPath(import.meta.url));
const options = process.argv.slice(2);
let port = 3000;
let hotreload = process.env.HOTRELOAD_BIN || "hotreload";
for (let index = 0; index < options.length; index += 1) {
  if (options[index] === "--port") {
    port = Number(options[++index]);
  } else if (options[index] === "--hotreload") {
    hotreload = options[++index];
  } else {
    console.error(`unknown argument ${options[index]}`);
    process.exit(2);
  }
}
const url = `http://127.0.0.1:${port}/`;
const worker = join(root, "worker", "src", "lib.rs");
const original = readFileSync(worker, "utf8");
const host = spawn(hotreload, ["--bind", `127.0.0.1:${port}`], {
  cwd: root,
  stdio: ["ignore", "pipe", "pipe"],
});
let log = "";
host.stdout.on("data", (chunk) => {
  log += chunk;
  process.stdout.write(chunk);
});
host.stderr.on("data", (chunk) => {
  log += chunk;
  process.stderr.write(chunk);
});

function stop() {
  if (process.platform === "win32") {
    spawnSync("taskkill", ["/PID", String(host.pid), "/T", "/F"], { stdio: "ignore" });
  } else {
    host.kill("SIGTERM");
  }
}

async function waitFor(text, timeoutMs, label) {
  const started = Date.now();
  let last = "";
  while (Date.now() - started < timeoutMs) {
    try {
      const response = await fetch(url);
      last = await response.text();
      if (response.ok && last.includes(text)) {
        return;
      }
    } catch {
      // The host is still starting or swapping.
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  throw new Error(`${label} timed out after ${timeoutMs} ms; last body: ${last.slice(0, 200)}`);
}

let exitCode = 0;
try {
  await waitFor("generation one", 240000, "initial generation");
  console.log("smoke: initial generation served");
  writeFileSync(worker, original.replace("generation one", "generation two"));
  await waitFor("generation two", 240000, "swapped generation");
  console.log("smoke: swapped generation served; PASS");
} catch (error) {
  console.error(`smoke: FAIL: ${error.message}`);
  if (log) {
    console.error(`host log tail:\n${log.slice(-2000)}`);
  }
  exitCode = 1;
} finally {
  writeFileSync(worker, original);
  stop();
  await new Promise((resolve) => setTimeout(resolve, 300));
}
process.exit(exitCode);
"##;

const README: &str = r#"# Hot-reload worker

Generated by `hotreload init`. The host reads `hotreload.toml`, builds
`worker` as a `cdylib` and swaps generations without a restart.

```sh
hotreload        # reads hotreload.toml and serves the worker
node smoke.mjs   # boots the host, edits the worker and checks the swap
```

Edit `worker/src/lib.rs`, save, and the host rebuilds and swaps the worker
without a restart. `node smoke.mjs` restores the file when it ends.

Add browser lanes to `hotreload.toml` when the worker serves templates and
assets: `markup`, `css` and `refresh` take lists of paths. See
`HOT_RELOAD_ADOPTION.md` in the iron repository.
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "hotreload-init-{}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn init_writes_a_config_worker_smoke_test_and_readme() {
        let dir = temp_dir();
        let created = init_project(&dir, None).unwrap();
        assert_eq!(created.len(), 5);
        let config = std::fs::read_to_string(dir.join("hotreload.toml")).unwrap();
        assert!(config.contains("package = \"hotreload-worker\""));
        assert!(config.contains("manifest = \"worker/Cargo.toml\""));
        let manifest = std::fs::read_to_string(dir.join("worker/Cargo.toml")).unwrap();
        assert!(manifest.contains("crate-type = [\"cdylib\", \"rlib\"]"));
        assert!(
            manifest.contains("hotreload-axum = { version = \"1.0.0\", default-features = false }")
        );
        let worker = std::fs::read_to_string(dir.join("worker/src/lib.rs")).unwrap();
        assert!(worker.contains("hotreload_axum::export!"));
        assert!(worker.contains("generation one"));
        assert!(worker.contains("\"/health\""));
        let smoke = std::fs::read_to_string(dir.join("smoke.mjs")).unwrap();
        assert!(smoke.contains("generation two"));
        assert!(smoke.contains("waitFor"));
        assert!(std::fs::read_to_string(dir.join("README.md"))
            .unwrap()
            .contains("node smoke.mjs"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn init_refuses_to_overwrite_an_existing_file_and_creates_nothing() {
        let dir = temp_dir();
        std::fs::write(dir.join("hotreload.toml"), "package = \"mine\"\n").unwrap();
        let error = init_project(&dir, None).unwrap_err();
        assert!(error.contains("refuses to overwrite"), "{error}");
        assert!(error.contains("hotreload.toml"), "{error}");
        assert_eq!(
            std::fs::read_to_string(dir.join("hotreload.toml")).unwrap(),
            "package = \"mine\"\n"
        );
        assert!(!dir.join("worker").exists());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn init_with_a_local_checkout_uses_a_path_dependency() {
        let dir = temp_dir();
        let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("crates");
        assert!(crates.join("hotreload-axum/Cargo.toml").is_file());
        init_project(&dir, Some(&crates)).unwrap();
        let manifest = std::fs::read_to_string(dir.join("worker/Cargo.toml")).unwrap();
        assert!(
            manifest.contains("hotreload-axum = { path = \""),
            "{manifest}"
        );
        assert!(manifest.contains("/crates/hotreload-axum"), "{manifest}");
        assert!(!manifest.contains("//?/"), "{manifest}");
        assert!(manifest.ends_with("\n"), "{manifest}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn init_arguments_are_checked() {
        let dir = temp_dir();
        let error = run(vec![
            "--hotreload-path".to_string(),
            dir.to_string_lossy().into_owned(),
            "extra".to_string(),
        ])
        .unwrap_err();
        assert!(error.contains("does not contain hotreload-axum"), "{error}");
        let error = run(vec!["--nope".to_string()]).unwrap_err();
        assert!(error.contains("unknown init argument"), "{error}");
        let error = run(vec!["one".to_string(), "two".to_string()]).unwrap_err();
        assert!(error.contains("at most one folder"), "{error}");
        let error = run(vec!["--hotreload-path".to_string()]).unwrap_err();
        assert!(
            error.contains("needs the checkout's crates folder"),
            "{error}"
        );
        assert!(run(vec!["--help".to_string()]).is_ok());
        std::fs::remove_dir_all(dir).ok();
    }
}
