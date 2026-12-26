//! `iron core verify --base URL`: replay the behavior script of core/app.up
//! against a served app and compare every answer with the interpreter.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

use iron_up::compiled::{behavior_script, request_body, request_method, request_path};
use iron_up::Interpreter;

use super::load_canonical;

struct Endpoint {
    host: String,
    port: u16,
    base_path: String,
    display: String,
}

fn parse_base(base: &str) -> Result<Endpoint, String> {
    let trimmed = base.trim().trim_end_matches('/');
    let rest = trimmed.strip_prefix("http://").ok_or_else(|| {
        format!("`{base}` is not an http:// URL; pass --base http://127.0.0.1:3000")
    })?;
    let (authority, base_path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, format!("/{}", path.trim_matches('/'))),
        None => (rest, String::new()),
    };
    if authority.is_empty() {
        return Err(format!(
            "`{base}` has no host; pass --base http://127.0.0.1:3000"
        ));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port_text)) => {
            let port: u16 = port_text.parse().map_err(|_| {
                format!("`{base}` has no valid port; pass --base http://127.0.0.1:3000")
            })?;
            (host.to_string(), port)
        }
        None => (authority.to_string(), 80),
    };
    if host.is_empty() {
        return Err(format!(
            "`{base}` has no host; pass --base http://127.0.0.1:3000"
        ));
    }
    Ok(Endpoint {
        host,
        port,
        display: format!("http://{authority}"),
        base_path,
    })
}

fn send(
    endpoint: &Endpoint,
    method: &str,
    path: &str,
    body: Option<&serde_json::Value>,
) -> Result<(u16, String, String), String> {
    let address = format!("{}:{}", endpoint.host, endpoint.port);
    let mut stream = TcpStream::connect(&address).map_err(|error| {
        format!(
            "could not connect to {}: {error}; start the app with `iron dev` first",
            endpoint.display
        )
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let body_text = body.map(|value| value.to_string()).unwrap_or_default();
    let mut request = format!(
        "{method} {}{} HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nConnection: close\r\n",
        endpoint.base_path, path, address
    );
    if body.is_some() {
        request.push_str("Content-Type: application/json\r\n");
    }
    if body.is_some() {
        request.push_str(&format!("Content-Length: {}\r\n", body_text.len()));
    }
    request.push_str("\r\n");
    request.push_str(&body_text);
    stream.write_all(request.as_bytes()).map_err(|error| {
        format!(
            "could not send {method} {path} to {}: {error}",
            endpoint.display
        )
    })?;
    let _ = stream.flush();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|error| {
        format!(
            "could not read the answer to {method} {path} from {}: {error}",
            endpoint.display
        )
    })?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| {
            format!(
                "malformed HTTP answer for {method} {path} from {}",
                endpoint.display
            )
        })?;
    Ok((status, head.to_string(), body.to_string()))
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim().eq_ignore_ascii_case(name) {
            Some(value.trim())
        } else {
            None
        }
    })
}

fn format_body(value: Option<&serde_json::Value>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "<empty>".to_string(),
    }
}

/// Replay the behavior script against `base` and compare each response with
/// the interpreter. Returns the step lines on success.
pub fn verify_against(root: &Path, base: &str) -> Result<Vec<String>, String> {
    let program = load_canonical(root).map_err(|refusal| refusal.display())?;
    let endpoint = parse_base(base)?;
    let revision = iron_up::revision(&program).map_err(|error| error.to_string())?;
    let script = behavior_script(&program).map_err(|error| error.to_string())?;
    let mut interpreter = Interpreter::new(program.clone()).map_err(|error| error.to_string())?;
    let mut lines = Vec::new();
    for (index, request) in script.iter().enumerate() {
        let expected = interpreter.handle(request);
        let unit = program
            .unit_for(request.resource())
            .ok_or_else(|| format!("unknown resource `{}`", request.resource()))?;
        let method = request_method(request);
        let path = request_path(request);
        let body = request_body(&program, request);
        let (status, head, response_body) = send(&endpoint, method, &path, body.as_ref())?;
        let want_body = expected.body_json(&unit.model);
        let actual_body: Option<serde_json::Value> = if response_body.trim().is_empty() {
            None
        } else {
            Some(serde_json::from_str(&response_body).map_err(|error| {
                format!("step {index} {method} {path}: the response body is not JSON: {error}")
            })?)
        };
        if status != expected.status || actual_body.as_ref() != want_body.as_ref() {
            return Err(format!(
                "step {index} {method} {path}: expected {} {}, got {status} {}",
                expected.status,
                format_body(want_body.as_ref()),
                format_body(actual_body.as_ref())
            ));
        }
        match header(&head, "x-iron-core-revision") {
            Some(served) if served == revision => {}
            Some(served) => {
                return Err(format!(
                    "step {index} {method} {path}: served revision {served} does not match core/app.up revision {revision}; run `iron core sync` and restart the app"
                ));
            }
            None => {
                return Err(format!(
                    "step {index} {method} {path}: the answer has no x-iron-core-revision header (expected {revision}); run `iron core sync` and restart the app"
                ));
            }
        }
        lines.push(format!("ok step {index} {method} {path} {status}"));
    }
    Ok(lines)
}

/// `iron core verify --base URL` in `root`.
pub fn run_cli(root: &Path, base: &str) -> Result<u8, String> {
    let lines = verify_against(root, base)?;
    for line in lines {
        println!("{line}");
    }
    let program = load_canonical(root).map_err(|refusal| refusal.display())?;
    let revision = iron_up::revision(&program).map_err(|error| error.to_string())?;
    println!(
        "ok: {} steps match core/app.up (revision {revision})",
        behavior_script(&program)
            .map_err(|error| error.to_string())?
            .len()
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::thread;

    const ROUTES: &str = "use iron::prelude::*;\n\npub fn draw(app: &mut Application) {\n    // iron:core begin\n    // iron:core end\n}\n";

    #[derive(Clone, Copy)]
    enum Fault {
        None,
        DropHeader,
        WrongHeader,
        WrongStatus,
        WrongBody,
    }

    fn app(label: &str) -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "iron-cli-verify-{}-{label}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let program = iron_up::demo::blog_program();
        std::fs::create_dir_all(root.join("core/views")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("core/app.up"),
            iron_up::up::print(&program).unwrap(),
        )
        .unwrap();
        std::fs::write(
            root.join("core/views/blog.rb"),
            iron_up::print(&program, iron_up::Language::Ruby).unwrap(),
        )
        .unwrap();
        std::fs::write(root.join("src/routes.rs"), ROUTES).unwrap();
        crate::core::sync(&root).unwrap();
        root
    }

    /// A loopback HTTP server that answers the behavior script from the
    /// interpreter, with one optional fault to prove verify rejects it.
    fn stub(program: &iron_up::Program, fault: Fault) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let program = program.clone();
        thread::spawn(move || {
            let script = behavior_script(&program).unwrap();
            let revision = iron_up::revision(&program).unwrap();
            let mut interpreter = Interpreter::new(program.clone()).unwrap();
            for request in &script {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut raw = Vec::new();
                let mut buffer = [0u8; 1024];
                loop {
                    let count = stream.read(&mut buffer).unwrap_or(0);
                    if count == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buffer[..count]);
                    if let Some(end) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
                        let length = head
                            .lines()
                            .find_map(|line| {
                                line.strip_prefix("content-length:")
                                    .and_then(|value| value.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if raw.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let response = interpreter.handle(request);
                let unit = program.unit_for(request.resource()).unwrap();
                let want = response.body_json(&unit.model);
                let body = match fault {
                    Fault::WrongBody => "[{\"id\":99}]".to_string(),
                    _ => want.map(|value| value.to_string()).unwrap_or_default(),
                };
                let status = match fault {
                    Fault::WrongStatus => 418,
                    _ => response.status,
                };
                let mut head = format!(
                    "HTTP/1.1 {status} status\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                );
                match fault {
                    Fault::DropHeader => {}
                    Fault::WrongHeader => head.push_str("x-iron-core-revision: 000000000000\r\n"),
                    _ => head.push_str(&format!("x-iron-core-revision: {revision}\r\n")),
                }
                head.push_str("\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body.as_bytes());
                let _ = stream.flush();
                if !matches!(fault, Fault::None) {
                    return;
                }
            }
        });
        port
    }

    fn verify_fault(label: &str, fault: Fault) -> Result<Vec<String>, String> {
        let root = app(label);
        let program = load_canonical(&root).unwrap();
        let port = stub(&program, fault);
        let result = verify_against(&root, &format!("http://127.0.0.1:{port}"));
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    #[test]
    fn every_script_step_matches_an_honest_server() {
        let lines = verify_fault("ok", Fault::None).expect("an honest server passes");
        assert!(lines.len() > 10, "{} steps", lines.len());
        assert_eq!(lines[0], "ok step 0 GET /posts?limit=100&offset=0 200");
        assert!(lines.last().unwrap().starts_with("ok step "));
    }

    #[test]
    fn a_wrong_status_fails_with_the_step_and_both_answers() {
        let error = verify_fault("status", Fault::WrongStatus).unwrap_err();
        assert!(
            error.starts_with("step 0 GET /posts?limit=100&offset=0: expected 200 []"),
            "{error}"
        );
        assert!(error.contains("got 418"), "{error}");
    }

    #[test]
    fn a_wrong_body_fails_with_the_step_and_both_bodies() {
        let error = verify_fault("body", Fault::WrongBody).unwrap_err();
        assert!(
            error.starts_with("step 0 GET /posts?limit=100&offset=0: expected 200 []"),
            "{error}"
        );
        assert!(error.contains("[{\"id\":99}]"), "{error}");
    }

    #[test]
    fn a_wrong_or_missing_revision_header_fails_the_step() {
        let wrong = verify_fault("wrong-header", Fault::WrongHeader).unwrap_err();
        assert!(
            wrong.starts_with(
                "step 0 GET /posts?limit=100&offset=0: served revision 000000000000 does not match"
            ),
            "{wrong}"
        );
        assert!(wrong.contains("iron core sync"), "{wrong}");

        let missing = verify_fault("drop-header", Fault::DropHeader).unwrap_err();
        assert!(missing.starts_with("step 0 GET /posts?limit=100&offset=0: the answer has no x-iron-core-revision header"), "{missing}");
        assert!(missing.contains("expected "), "{missing}");
    }

    #[test]
    fn a_refused_connection_is_a_setup_error() {
        let root = app("refused");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let error = verify_against(&root, &format!("http://127.0.0.1:{port}")).unwrap_err();
        assert!(error.contains("could not connect"), "{error}");
        let bad = verify_against(&root, "ftp://example.test").unwrap_err();
        assert!(bad.contains("not an http:// URL"), "{bad}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
