//! Ruby and Python behavior parity for printed views.
//!
//! The test loads the canonical Ruby and Python printings of
//! `examples/core-catalog/core/app.up` in real interpreters, serves their JSON
//! API through `scripts/core-parity.{rb,py}`, and runs `iron core verify`
//! against each server. Every step of the behavior script must match the core
//! interpreter, including validation depth, filters, sorts, guards, nested
//! keys, cascade and restrict deletes.

use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root exists")
}

fn interpreter_from(env_key: &str, candidates: &[PathBuf]) -> Option<PathBuf> {
    if let Some(value) = std::env::var_os(env_key) {
        let path = PathBuf::from(value);
        if works(&path) {
            return Some(path);
        }
    }
    candidates.iter().find(|path| works(path)).cloned()
}

fn works(path: &Path) -> bool {
    Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn ruby_candidates() -> Vec<PathBuf> {
    vec![
        PathBuf::from("ruby"),
        PathBuf::from("ruby.exe"),
        PathBuf::from("C:/Ruby40-x64/bin/ruby.exe"),
    ]
}

fn python_candidates(root: &Path) -> Vec<PathBuf> {
    vec![
        root.join("../../pyembed/python.exe"),
        PathBuf::from("python3"),
        PathBuf::from("python"),
        PathBuf::from("python.exe"),
    ]
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind a free loopback port");
    listener.local_addr().unwrap().port()
}

fn wait_for_port(child: &mut Child, port: u16, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            panic!("{label} harness exited early with {status}");
        }
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        if Instant::now() >= deadline {
            panic!("{label} harness did not listen on port {port}");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn verify(example: &Path, port: u16) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_iron"))
        .arg("core")
        .arg("verify")
        .arg("--base")
        .arg(format!("http://127.0.0.1:{port}"))
        .current_dir(example)
        .output()
        .expect("run iron core verify");
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), text)
}

fn assert_parity(
    label: &str,
    interpreter: &Path,
    harness: &Path,
    view: &Path,
    example: &Path,
    revision: &str,
) {
    let port = free_port();
    let mut child = Command::new(interpreter)
        .arg(harness)
        .arg(view)
        .arg(port.to_string())
        .arg(revision)
        .current_dir(example)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap_or_else(|error| panic!("spawn {label} parity harness: {error}"));
    wait_for_port(&mut child, port, label);
    let (ok, output) = verify(example, port);
    let _ = child.kill();
    let _ = child.wait();
    assert!(ok, "{label} parity failed:\n{output}");
    assert!(
        output.contains(&format!(
            "ok: 119 steps match core/app.up (revision {revision})"
        )),
        "{label} verify output:\n{output}"
    );
}

#[test]
fn printed_ruby_and_python_views_match_the_behavior_script() {
    let root = workspace_root();
    let example = root.join("examples/core-catalog");
    let sync = Command::new(env!("CARGO_BIN_EXE_iron"))
        .arg("core")
        .arg("sync")
        .arg("--check")
        .current_dir(&example)
        .output()
        .expect("run iron core sync --check");
    assert!(
        sync.status.success(),
        "core sync --check failed:\n{}{}",
        String::from_utf8_lossy(&sync.stdout),
        String::from_utf8_lossy(&sync.stderr)
    );
    let sync_text = String::from_utf8_lossy(&sync.stdout);
    let revision = sync_text
        .split("revision ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .filter(|value| value.len() == 12)
        .unwrap_or_else(|| panic!("no revision in sync output: {sync_text}"))
        .to_string();

    let ruby = interpreter_from("IRON_RUBY", &ruby_candidates())
        .expect("ruby is required for Core parity; install Ruby or set IRON_RUBY");
    let python = interpreter_from("IRON_PYTHON", &python_candidates(&root))
        .expect("python is required for Core parity; install Python or set IRON_PYTHON");

    assert_parity(
        "Ruby",
        &ruby,
        &root.join("scripts/core-parity.rb"),
        &example.join("core/views/studio.rb"),
        &example,
        &revision,
    );
    assert_parity(
        "Python",
        &python,
        &root.join("scripts/core-parity.py"),
        &example.join("core/views/studio.py"),
        &example,
        &revision,
    );
}
