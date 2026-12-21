//! `iron core verify --base URL`: replay the behavior script of core/app.up
//! against a served app and compare every answer with the interpreter.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

use iron_up::compiled::{
    behavior_script, interpreter_lines, request_body, request_method, request_path,
};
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
    let expected_lines = interpreter_lines(&program, &script)?;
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
        if let Some(served) = header(&head, "x-iron-core-revision") {
            if served != revision {
                return Err(format!(
                    "step {index} {method} {path}: served revision {served} does not match core/app.up revision {revision}; run `iron core sync` and restart the app"
                ));
            }
        }
        lines.push(format!("ok step {index} {method} {path} {status}"));
        debug_assert_eq!(expected_lines.len(), script.len());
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
