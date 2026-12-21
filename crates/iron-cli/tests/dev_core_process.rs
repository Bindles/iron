//! End-to-end check for Iron core in `iron dev`: startup sync, a view edit,
//! a refusal, a repair, and the read-only `get_core_state` / `get_errors`
//! tools over HTTP.
//!
//! The first two tests start a real `iron dev` process in a small temporary
//! app with a `core/` folder. The app is a tiny std-only probe crate so those
//! tests do not need a full framework build. The last test copies the real
//! `examples/core-studio` app into a temporary folder, lets `iron dev` build
//! it, and checks over HTTP that the running app serves changed behavior after
//! a core view edit.
//!
//! The shared dev-process harness (probe crate, `iron dev` wrapper and MCP
//! client) is in `tests/support/mod.rs`; the blog fixture comes from
//! `iron_up::demo::blog_program()`, the tree behind `crates/up/demo/`.

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iron_up::demo::blog_program;
use iron_up::Language;
use serde_json::{json, Value};
use support::{call_tool_ok, free_port, temp_dir, write_probe_app, DevProcess};

/// Poll `get_core_state` until `ready` accepts the state.
fn wait_for_core(url: &str, ready: impl Fn(&Value) -> bool, dev: &DevProcess) -> Value {
    wait_for_core_for(url, ready, dev, Duration::from_secs(90))
}

fn wait_for_core_for(
    url: &str,
    ready: impl Fn(&Value) -> bool,
    dev: &DevProcess,
    timeout: Duration,
) -> Value {
    let deadline = Instant::now() + timeout;
    let mut id = 100;
    loop {
        id += 1;
        let state = call_tool_ok(url, id, "get_core_state", json!({}));
        if ready(&state) {
            return state;
        }
        if Instant::now() >= deadline {
            panic!(
                "timed out waiting for the core state; last={state}\n{}",
                dev.log_text()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn core_edits_are_synced_refused_and_repaired_in_a_running_iron_dev_process() {
    let root = temp_dir("process");
    let port = free_port();
    let program = blog_program();
    write_probe_app(&root, "devcore-probe", port, None);
    std::fs::create_dir_all(root.join("core/views")).unwrap();
    // Write the canonical forms; generated files are left for startup to repair.
    std::fs::write(
        root.join("core/app.up"),
        iron_up::up::print(&program).unwrap(),
    )
    .unwrap();
    std::fs::write(
        root.join("core/views/blog.rb"),
        iron_up::print(&program, Language::Ruby).unwrap(),
    )
    .unwrap();

    let mut dev = DevProcess::start(&root, port);
    let url = dev.wait_for_startup(Duration::from_secs(120));

    // Startup synced from core/app.up, repaired the missing generated file and
    // the build that is serving matches that revision.
    let initial = wait_for_core(
        &url,
        |state| {
            state["serving"]["in_sync"] == true
                && state["serving"]["generation"].as_u64().unwrap_or(0) >= 1
        },
        &dev,
    );
    assert_eq!(initial["concepts"]["models"][0]["model"], "Post");
    assert_eq!(initial["concepts"]["resources"][0]["segment"], "posts");
    assert_eq!(initial["canonical"]["path"], "core/app.up");
    assert_eq!(
        initial["views"],
        json!([{ "path": "core/views/blog.rb", "language": "ruby" }])
    );
    assert_eq!(
        initial["generated"],
        json!(["src/generated_core.rs", "src/routes.rs#iron:core"])
    );
    assert_eq!(initial["last_sync"]["ok"], true);
    assert_eq!(initial["last_sync"]["source"], "core/app.up");
    assert_eq!(initial["last_sync"]["superseded_views"], json!([]));
    assert!(initial["error"].is_null(), "{initial}");
    let first_revision = initial["revision"]
        .as_str()
        .expect("a revision")
        .to_string();
    assert_eq!(first_revision.len(), 12);
    assert!(
        first_revision.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{first_revision}"
    );
    assert_eq!(initial["serving"]["revision"], first_revision.as_str());
    assert_eq!(
        initial["concepts"]["controllers"][0]["conditions"][0]["id"],
        "condition.PostsController.destroy"
    );
    assert_eq!(
        initial["concepts"]["controllers"][0]["conditions"][0]["reject"]["status"],
        409
    );
    assert_eq!(
        initial["concepts"]["models"][0]["validation"][0]["id"],
        "validation.Post.title.presence"
    );
    let first_generation = initial["serving"]["generation"].as_u64().unwrap();
    let generated = root.join("src/generated_core.rs");
    let generated_text = std::fs::read_to_string(&generated).unwrap();
    assert!(
        generated_text.contains("core_error(409, \"Published posts cannot be deleted\")"),
        "{generated_text}"
    );
    assert!(std::fs::read_to_string(root.join("src/routes.rs"))
        .unwrap()
        .contains("resources_only::<PostsController>(\"posts\""));
    let initial_errors = call_tool_ok(&url, 10, "get_errors", json!({}));
    assert_eq!(initial_errors["errors"], json!([]), "{initial_errors}");

    // A view edit is used as the input: it reprints core/app.up, regenerates
    // the Rust and restarts the app on a new serving generation.
    let view = std::fs::read_to_string(root.join("core/views/blog.rb"))
        .unwrap()
        .replace(
            "return { status: 409, error: \"Published posts cannot be deleted\" }",
            "return { status: 423, error: \"Published posts are locked\" }",
        );
    assert!(view.contains("status: 423"));
    std::fs::write(root.join("core/views/blog.rb"), &view).unwrap();
    let edited = wait_for_core(
        &url,
        |state| {
            state["last_sync"]["source"] == "core/views/blog.rb"
                && state["last_sync"]["ok"] == true
                && state["serving"]["in_sync"] == true
                && state["revision"].as_str() != Some(first_revision.as_str())
        },
        &dev,
    );
    let second_revision = edited["revision"].as_str().unwrap().to_string();
    assert_ne!(second_revision, first_revision);
    assert_eq!(edited["serving"]["revision"], second_revision.as_str());
    assert!(
        edited["serving"]["generation"].as_u64().unwrap() > first_generation,
        "{edited}"
    );
    assert_eq!(edited["last_sync"]["runtime_changed"], true);
    let condition = &edited["concepts"]["controllers"][0]["conditions"][0];
    assert_eq!(condition["reject"]["status"], 423);
    assert_eq!(condition["reject"]["message"], "Published posts are locked");
    assert!(std::fs::read_to_string(root.join("core/app.up"))
        .unwrap()
        .contains("reject 423 \"Published posts are locked\""));
    let generated_text = std::fs::read_to_string(&generated).unwrap();
    assert!(
        generated_text.contains("core_error(423, \"Published posts are locked\")"),
        "{generated_text}"
    );
    let second_generation = edited["serving"]["generation"].as_u64().unwrap();

    // A refused edit keeps the last good tree and serving state, and shows the
    // refusal with its file and line in get_core_state and get_errors.
    let canonical = std::fs::read_to_string(root.join("core/app.up")).unwrap();
    let broken = canonical.replace(
        "  action index\n    list\n",
        "  action index\n    list\n    bogus\n",
    );
    assert_ne!(broken, canonical);
    let expected_line = broken
        .lines()
        .position(|line| line.trim() == "bogus")
        .unwrap()
        + 1;
    std::fs::write(root.join("core/app.up"), &broken).unwrap();
    let refused = wait_for_core(&url, |state| !state["error"].is_null(), &dev);
    assert_eq!(refused["revision"], second_revision.as_str());
    assert_eq!(refused["serving"]["revision"], second_revision.as_str());
    assert_eq!(refused["serving"]["generation"], second_generation);
    assert_eq!(refused["serving"]["in_sync"], false);
    assert_eq!(
        refused["concepts"]["controllers"][0]["conditions"][0]["reject"]["status"],
        423
    );
    assert!(refused["error"]["hint"].is_null());
    assert_eq!(refused["error"]["kind"], "core");
    assert_eq!(refused["error"]["file"], "core/app.up");
    assert_eq!(refused["error"]["line"], expected_line);
    assert_eq!(refused["last_sync"]["ok"], false);
    assert_eq!(refused["last_sync"]["source"], "core/app.up");
    let refusal_message = refused["error"]["message"].as_str().unwrap().to_string();
    assert!(
        refusal_message.starts_with("Rust-only: "),
        "{refusal_message}"
    );
    let errors = call_tool_ok(&url, 20, "get_errors", json!({}));
    let core_errors: Vec<&Value> = errors["errors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|error| error["kind"] == "core")
        .collect();
    assert_eq!(core_errors.len(), 1, "{errors}");
    assert_eq!(
        core_errors[0]["message"],
        format!("{refusal_message} (core/app.up:{expected_line})")
    );
    // Nothing was rewritten by the refusal.
    assert_eq!(
        std::fs::read_to_string(root.join("core/app.up")).unwrap(),
        broken
    );
    assert_eq!(
        std::fs::read_to_string(root.join("core/views/blog.rb")).unwrap(),
        view
    );
    assert_eq!(std::fs::read_to_string(&generated).unwrap(), generated_text);

    // Restoring the canonical bytes is accepted again, clears the error and
    // keeps the running generation (the tree did not change).
    std::fs::write(root.join("core/app.up"), &canonical).unwrap();
    let repaired = wait_for_core(
        &url,
        |state| {
            state["error"].is_null()
                && state["serving"]["in_sync"] == true
                && state["last_sync"]["ok"] == true
        },
        &dev,
    );
    assert_eq!(repaired["revision"], second_revision.as_str());
    assert_eq!(repaired["last_sync"]["source"], "core/app.up");
    assert_eq!(repaired["last_sync"]["runtime_changed"], false);
    assert_eq!(repaired["serving"]["generation"], second_generation);
    let errors = call_tool_ok(&url, 21, "get_errors", json!({}));
    assert_eq!(errors["errors"], json!([]), "{errors}");

    drop(dev);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_failed_build_does_not_adopt_the_runtime_on_a_comment_only_core_edit() {
    let root = temp_dir("failed-build");
    let port = free_port();
    let program = blog_program();
    write_probe_app(&root, "devcore-probe", port, None);
    // Break the probe so the first cargo build fails.
    let main = std::fs::read_to_string(root.join("src/main.rs")).unwrap();
    let broken_main = main.replace(
        "fn main() {",
        "fn main() { let broken: u32 = \"not a number\"; let _ = broken;",
    );
    assert_ne!(broken_main, main);
    std::fs::write(root.join("src/main.rs"), &broken_main).unwrap();
    std::fs::create_dir_all(root.join("core/views")).unwrap();
    std::fs::write(
        root.join("core/app.up"),
        iron_up::up::print(&program).unwrap(),
    )
    .unwrap();
    std::fs::write(
        root.join("core/views/blog.rb"),
        iron_up::print(&program, Language::Ruby).unwrap(),
    )
    .unwrap();

    let mut dev = DevProcess::start(&root, port);
    let url = dev.wait_for_mcp_url(Duration::from_secs(120));

    // The first build fails, so no child is serving.
    let status_deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let status = call_tool_ok(&url, 11, "get_reload_status", json!({}));
        if status["building"] == false && !status["error"].is_null() {
            break;
        }
        if Instant::now() >= status_deadline {
            panic!(
                "the broken probe never failed to build: {status}\n{}",
                dev.log_text()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let initial = call_tool_ok(&url, 12, "get_core_state", json!({}));
    assert_eq!(initial["serving"]["generation"], Value::Null, "{initial}");
    assert_eq!(initial["serving"]["revision"], Value::Null, "{initial}");
    assert_eq!(initial["serving"]["in_sync"], false, "{initial}");
    assert_eq!(initial["last_sync"]["ok"], true, "{initial}");
    let first_revision = initial["revision"]
        .as_str()
        .expect("a revision")
        .to_string();

    // A comment-only edit changes the revision and the generated CORE_REVISION
    // header, but with no child serving there is nothing to adopt: in_sync
    // must stay false until a build succeeds.
    let canonical = std::fs::read_to_string(root.join("core/app.up")).unwrap();
    let edited = canonical.replace("# A blog post.", "# A blog post (comment-only edit).");
    assert_ne!(edited, canonical);
    std::fs::write(root.join("core/app.up"), &edited).unwrap();
    let comment_only = wait_for_core(
        &url,
        |state| {
            state["last_sync"]["ok"] == true
                && state["last_sync"]["source"] == "core/app.up"
                && state["last_sync"]["runtime_changed"] == true
                && state["revision"].as_str() != Some(first_revision.as_str())
        },
        &dev,
    );
    assert_eq!(comment_only["last_sync"]["runtime_changed"], true);
    assert_eq!(comment_only["serving"]["generation"], Value::Null);
    assert_eq!(comment_only["serving"]["revision"], Value::Null);
    assert_eq!(comment_only["serving"]["in_sync"], false, "{comment_only}");
    let comment_revision = comment_only["revision"].as_str().unwrap().to_string();
    // The sync triggered a rebuild of the broken probe. Wait for that build to
    // fail; get_errors then lists the build error next to the good core state.
    let error_deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let errors = call_tool_ok(&url, 13, "get_errors", json!({}));
        let has_build_error = errors["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|error| error["kind"] == "build");
        if errors["building"] == false && has_build_error {
            break;
        }
        if Instant::now() >= error_deadline {
            panic!(
                "the broken probe never reported a build error: {errors}\n{}",
                dev.log_text()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    // Fixing the probe lets the build succeed; the new generation serves the
    // edited revision and in_sync becomes true.
    let fixed = std::fs::read_to_string(root.join("src/main.rs"))
        .unwrap()
        .replace(
            "fn main() { let broken: u32 = \"not a number\"; let _ = broken;",
            "fn main() {",
        );
    assert_eq!(fixed, main);
    std::fs::write(root.join("src/main.rs"), &fixed).unwrap();
    let serving = wait_for_core(
        &url,
        |state| {
            state["serving"]["in_sync"] == true
                && state["serving"]["generation"].as_u64().unwrap_or(0) >= 1
                && state["last_sync"]["ok"] == true
        },
        &dev,
    );
    assert_eq!(serving["revision"], comment_revision.as_str());
    assert_eq!(serving["serving"]["revision"], comment_revision.as_str());
    assert!(serving["serving"]["generation"].as_u64().unwrap() >= 1);
    assert!(serving["error"].is_null(), "{serving}");

    drop(dev);
    let _ = std::fs::remove_dir_all(&root);
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A forward-slash path that a TOML manifest and Cargo accept on Windows
/// (canonicalize adds the `\\?\` prefix, which is stripped here).
fn manifest_path(path: &Path) -> String {
    let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let separator = std::path::MAIN_SEPARATOR;
    let text = full.display().to_string();
    // Windows canonical paths start with the verbatim prefix (two separators,
    // a question mark and a separator); Cargo rejects it in a manifest path.
    let prefix = format!("{separator}{separator}?{separator}");
    let text = text.strip_prefix(&prefix).unwrap_or(&text);
    text.replace(separator, "/")
}

/// Rewrite the `path = "..."` values of a manifest line. Relative paths are
/// resolved against the example folder so the temporary app, which lives
/// outside the workspace, points at the same crates.
fn adapt_manifest_line(line: &str, example: &Path) -> String {
    let Some(start) = line.find("path = \"") else {
        return line.to_string();
    };
    let value_start = start + "path = \"".len();
    let Some(offset) = line[value_start..].find('"') else {
        return line.to_string();
    };
    let value = &line[value_start..value_start + offset];
    let resolved = if Path::new(value).is_relative() {
        manifest_path(&example.join(value))
    } else {
        value.replace(std::path::MAIN_SEPARATOR, "/")
    };
    format!(
        "{}{resolved}{}",
        &line[..value_start],
        &line[value_start + offset..]
    )
}

/// Copy the real `examples/core-studio` app into `root`: everything under
/// `src/` except the generated `src/generated_core.rs` (so `iron dev` startup
/// must write it) and the `core/` folder. The example's own `Cargo.toml` is
/// adapted, not rewritten: a standalone workspace with the license it
/// inherits, the crate name `core-studio-dev-smoke`, the library name
/// `core_studio` that `src/main.rs` calls, and absolute paths for the local
/// path dependencies.
fn write_core_studio_app(repo: &Path, root: &Path) {
    let example = repo.join("examples/core-studio");
    copy_dir(&example.join("src"), &root.join("src"));
    let generated = root.join("src/generated_core.rs");
    if generated.exists() {
        std::fs::remove_file(&generated).expect("remove the copied generated_core.rs");
    }
    copy_dir(&example.join("core"), &root.join("core"));
    let manifest = std::fs::read_to_string(example.join("Cargo.toml"))
        .expect("read examples/core-studio/Cargo.toml");
    let mut adapted = String::from(
        "[workspace]\n\n[workspace.package]\nlicense = \"MIT\"\n\n[lib]\nname = \"core_studio\"\npath = \"src/lib.rs\"\n\n",
    );
    for line in manifest.lines() {
        if line.trim() == "name = \"core-studio\"" {
            adapted.push_str("name = \"core-studio-dev-smoke\"\n");
        } else {
            adapted.push_str(&adapt_manifest_line(line, &example));
            adapted.push('\n');
        }
    }
    std::fs::write(root.join("Cargo.toml"), adapted).unwrap();
    // Reuse the workspace lockfile so offline resolution picks the exact
    // crate versions that are already compiled in the shared target folder.
    let lock = repo.join("Cargo.lock");
    if lock.is_file() {
        std::fs::copy(&lock, root.join("Cargo.lock")).unwrap();
    }
}

/// The target folder where the workspace dependencies are compiled. The
/// real-app test builds there so it reuses the framework artifacts instead of
/// compiling the dependency graph again in a private folder. A relative
/// `CARGO_TARGET_DIR` is resolved against the workspace root, where cargo is
/// normally started.
fn workspace_target_dir(repo: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map(|dir| {
            if dir.is_absolute() {
                dir
            } else {
                repo.join(dir)
            }
        })
        .unwrap_or_else(|| repo.join("target"))
}

/// Remove the real-app test's build outputs from the shared target folder:
/// the debug binary, its dependency and fingerprint files, and any staged
/// `.iron-dev-` link left behind when the dev process tree was killed.
fn clean_shared_target(target: &Path) {
    let debug = target.join("debug");
    let Ok(entries) = std::fs::read_dir(&debug) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with("core-studio-dev-smoke")
            || name.starts_with(".iron-dev-core-studio-dev-smoke-")
            || name.starts_with(".iron-dev-replay-core-studio-dev-smoke")
            || name.starts_with(".iron-dev-thin-core-studio-dev-smoke")
        {
            remove_entry(&entry);
        }
    }
    for folder in ["deps", "incremental", ".fingerprint", "build"] {
        let Ok(entries) = std::fs::read_dir(debug.join(folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with("core_studio_dev_smoke-")
                || name.starts_with("core-studio-dev-smoke-")
            {
                remove_entry(&entry);
            }
        }
    }
}

fn remove_entry(entry: &std::fs::DirEntry) {
    let path = entry.path();
    if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

/// One HTTP/1.1 request to the app under test, retried while the app is
/// restarting or still binding its port.
fn http_request(port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match try_http_request(port, method, path, body) {
            Ok(response) => return response,
            Err(error) => {
                if Instant::now() >= deadline {
                    panic!("{method} {path} on port {port} failed: {error}");
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn try_http_request(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> std::io::Result<(u16, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let payload = body.unwrap_or("");
    let content_type = if body.is_some() {
        "Content-Type: application/json\r\n"
    } else {
        ""
    };
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\n{content_type}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    let (head, body) = response.split_once("\r\n\r\n").ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("malformed HTTP response: {response}"),
        )
    })?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("HTTP response has no status code: {head}"),
            )
        })?;
    Ok((status, body.to_string()))
}

/// Check the status of a JSON response and return its parsed body.
fn expect_json(port: u16, method: &str, path: &str, body: Option<&str>, status: u16) -> Value {
    let (actual, text) = http_request(port, method, path, body);
    assert_eq!(actual, status, "{method} {path} returned {text}");
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{method} {path} did not return JSON: {error}\n{text}"))
}

#[test]
fn a_real_core_studio_app_serves_changed_behavior_after_a_core_edit() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = temp_dir("core-studio-app");
    let port = free_port();
    write_core_studio_app(&repo, &root);
    let target = workspace_target_dir(&repo);

    let mut dev = DevProcess::start_with(&root, port, |command| {
        // Build into the shared workspace target folder and keep the system
        // linker (the plain `cargo build` path). That path reuses the
        // dependency artifacts already cached there; the probe tests cover
        // the default fast-linker build.
        command
            .env("CARGO_TARGET_DIR", &target)
            .env("IRON_DEV_NO_FAST_LINKER", "1");
    });

    // The first build can compile the framework on a cold target folder.
    let url = dev.wait_for_startup(Duration::from_secs(600));

    // The real app started from the copied core-studio core/: startup repaired
    // the generated files and the built app is serving that revision.
    let initial = wait_for_core(
        &url,
        |state| {
            state["serving"]["in_sync"] == true
                && state["serving"]["generation"].as_u64().unwrap_or(0) >= 1
        },
        &dev,
    );
    assert_eq!(initial["concepts"]["models"][0]["model"], "Post");
    assert_eq!(initial["last_sync"]["source"], "core/app.up");
    assert_eq!(initial["last_sync"]["ok"], true);
    assert_eq!(
        initial["concepts"]["controllers"][0]["conditions"][0]["reject"],
        json!({ "status": 409, "message": "Published posts cannot be deleted" })
    );
    let first_revision = initial["revision"]
        .as_str()
        .expect("a revision")
        .to_string();
    let first_generation = initial["serving"]["generation"].as_u64().unwrap();
    let generated = root.join("src/generated_core.rs");
    let generated_text = std::fs::read_to_string(&generated).expect("startup generated core Rust");
    assert!(
        generated_text.contains("core_error(409, \"Published posts cannot be deleted\")"),
        "{generated_text}"
    );
    assert!(std::fs::read_to_string(root.join("src/routes.rs"))
        .unwrap()
        .contains("resources_only::<PostsController>(\"posts\""));

    // The running Iron app serves the original behavior over HTTP: create a
    // published post and the destroy guard refuses with 409.
    let (status, body) = http_request(port, "GET", "/posts", None);
    assert_eq!(status, 200, "GET /posts: {body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!([]));
    let created = expect_json(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"Hello","published":true}"#),
        201,
    );
    assert_eq!(created["id"], 1);
    assert_eq!(created["title"], "Hello");
    assert_eq!(created["published"], true);
    assert_eq!(
        expect_json(port, "GET", "/posts/1", None, 200)["title"],
        "Hello"
    );
    let refused_delete = expect_json(port, "DELETE", "/posts/1", None, 409);
    assert_eq!(
        refused_delete,
        json!({ "error": "Published posts cannot be deleted" })
    );
    assert_eq!(
        expect_json(port, "GET", "/posts/1", None, 200)["title"],
        "Hello"
    );

    // Edit the Ruby view: the destroy guard now rejects with 423. `iron dev`
    // syncs the view, rebuilds the app and restarts it on a new generation.
    let view_path = root.join("core/views/blog.rb");
    let view = std::fs::read_to_string(&view_path).unwrap();
    let edited_view = view.replace(
        "return { status: 409, error: \"Published posts cannot be deleted\" }",
        "return { status: 423, error: \"Published posts are locked\" }",
    );
    assert_ne!(
        edited_view, view,
        "the core-studio destroy guard was not found in core/views/blog.rb"
    );
    std::fs::write(&view_path, &edited_view).unwrap();
    let edited = wait_for_core_for(
        &url,
        |state| {
            state["last_sync"]["source"] == "core/views/blog.rb"
                && state["last_sync"]["ok"] == true
                && state["last_sync"]["runtime_changed"] == true
                && state["serving"]["in_sync"] == true
                && state["revision"].as_str() != Some(first_revision.as_str())
        },
        &dev,
        Duration::from_secs(180),
    );
    assert_eq!(edited["serving"]["revision"], edited["revision"]);
    assert!(
        edited["serving"]["generation"].as_u64().unwrap() > first_generation,
        "{edited}"
    );
    assert_eq!(
        edited["concepts"]["controllers"][0]["conditions"][0]["reject"],
        json!({ "status": 423, "message": "Published posts are locked" })
    );
    assert!(std::fs::read_to_string(root.join("core/app.up"))
        .unwrap()
        .contains("reject 423 \"Published posts are locked\""));
    let generated_text = std::fs::read_to_string(&generated).unwrap();
    assert!(
        generated_text.contains("core_error(423, \"Published posts are locked\")"),
        "{generated_text}"
    );

    // The rebuilt real app serves the changed behavior. The restart reset the
    // in-memory store, so create a fresh published post and check the guard.
    let (status, body) = http_request(port, "GET", "/posts", None);
    assert_eq!(status, 200, "GET /posts after the edit: {body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!([]));
    let created = expect_json(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"After edit","published":true}"#),
        201,
    );
    assert_eq!(created["id"], 1);
    let locked = expect_json(port, "DELETE", "/posts/1", None, 423);
    assert_eq!(locked, json!({ "error": "Published posts are locked" }));
    assert_eq!(
        expect_json(port, "GET", "/posts/1", None, 200)["title"],
        "After edit"
    );
    let updated = expect_json(
        port,
        "PATCH",
        "/posts/1",
        Some(r#"{"title":"After edit","published":false}"#),
        200,
    );
    assert_eq!(updated["published"], false);
    let (status, body) = http_request(port, "DELETE", "/posts/1", None);
    assert_eq!(status, 204, "DELETE /posts/1: {body}");
    let missing = expect_json(port, "GET", "/posts/1", None, 404);
    assert_eq!(missing, json!({ "error": "Post not found" }));
    let errors = call_tool_ok(&url, 60, "get_errors", json!({}));
    assert_eq!(errors["errors"], json!([]), "{errors}");
    // History lists the edited revision as current and keeps the first one.
    let edited_revision = edited["revision"].as_str().unwrap().to_string();
    let edited_generation = edited["serving"]["generation"].as_u64().unwrap();
    let history = edited["history"].as_array().expect("history list");
    assert_eq!(history[0]["revision"], edited_revision.as_str());
    assert_eq!(history[0]["current"], true);
    assert!(history
        .iter()
        .any(|entry| entry["revision"] == first_revision.as_str() && entry["current"] == false));

    // Undo the core edit from the shell. `iron core restore` rewrites
    // core/app.up, the view and src/generated_core.rs from the kept snapshot;
    // `iron dev` sees the new generated file, rebuilds and restarts the app.
    let restored = std::process::Command::new(env!("CARGO_BIN_EXE_iron"))
        .args(["core", "restore", &first_revision])
        .current_dir(&root)
        .output()
        .expect("iron core restore runs");
    let stdout = String::from_utf8_lossy(&restored.stdout);
    let stderr = String::from_utf8_lossy(&restored.stderr);
    assert!(
        restored.status.success(),
        "iron core restore failed: {stdout}{stderr}"
    );
    assert!(
        stdout.contains(&format!("ok: restored {first_revision}")),
        "{stdout}{stderr}"
    );
    let restored_state = wait_for_core_for(
        &url,
        |state| {
            state["revision"] == first_revision.as_str()
                && state["serving"]["in_sync"] == true
                && state["serving"]["revision"] == first_revision.as_str()
                && state["serving"]["generation"].as_u64().unwrap_or(0) > edited_generation
                && state["concepts"]["controllers"][0]["conditions"][0]["reject"]["status"] == 409
        },
        &dev,
        Duration::from_secs(180),
    );
    assert_eq!(
        restored_state["concepts"]["controllers"][0]["conditions"][0]["reject"],
        json!({ "status": 409, "message": "Published posts cannot be deleted" })
    );
    let history = restored_state["history"].as_array().expect("history list");
    assert_eq!(history[0]["revision"], first_revision.as_str());
    assert_eq!(history[0]["current"], true);
    assert!(history
        .iter()
        .any(|entry| entry["revision"] == edited_revision.as_str() && entry["current"] == false));
    assert!(std::fs::read_to_string(root.join("core/app.up"))
        .unwrap()
        .contains("reject 409 \"Published posts cannot be deleted\""));
    assert!(std::fs::read_to_string(&generated)
        .unwrap()
        .contains("core_error(409, \"Published posts cannot be deleted\")"));

    // The rebuilt real app serves the restored behavior again.
    let created = expect_json(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"After restore","published":true}"#),
        201,
    );
    assert_eq!(created["id"], 1);
    let refused_again = expect_json(port, "DELETE", "/posts/1", None, 409);
    assert_eq!(
        refused_again,
        json!({ "error": "Published posts cannot be deleted" })
    );
    assert_eq!(
        expect_json(port, "GET", "/posts/1", None, 200)["title"],
        "After restore"
    );
    let errors = call_tool_ok(&url, 60, "get_errors", json!({}));
    assert_eq!(errors["errors"], json!([]), "{errors}");

    // Restoring the same revision again from the shell writes nothing.
    let again = std::process::Command::new(env!("CARGO_BIN_EXE_iron"))
        .args(["core", "restore", &first_revision])
        .current_dir(&root)
        .output()
        .expect("iron core restore runs again");
    assert!(
        again.status.success(),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
    assert!(
        String::from_utf8_lossy(&again.stdout)
            .contains(&format!("ok: already at revision {first_revision}")),
        "{}",
        String::from_utf8_lossy(&again.stdout)
    );

    drop(dev);
    let _ = std::fs::remove_dir_all(&root);
    clean_shared_target(&target);
}
