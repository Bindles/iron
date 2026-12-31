//! Show or reset the live-refresh reload report aggregate over HTTP.
//!
//! `hotreload-reports --url http://127.0.0.1:3000` reads `/__hotreload/status`
//! and prints the bounded per-reason and per-generation reload report counts.
//! `--reset` posts to `/__hotreload/reports/reset` and clears the in-memory
//! aggregate without changing the serving generation. `--json` prints the
//! `reload_reports` object as JSON for tools.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::ExitCode;
use std::time::Duration;

struct Args {
    host: String,
    base_path: String,
    reset: bool,
    json: bool,
}

fn parse_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or("--url must start with http://")?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (
            &rest[..index],
            rest[index..].trim_end_matches('/').to_string(),
        ),
        None => (rest, String::new()),
    };
    if authority.is_empty() {
        return Err("--url needs a host and port, such as http://127.0.0.1:3000".to_string());
    }
    let authority = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    let base_path = if path.is_empty() || path == "/" {
        String::new()
    } else {
        path
    };
    Ok((authority, base_path))
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut url = "http://127.0.0.1:3000".to_string();
    let mut reset = false;
    let mut json = false;
    let mut iter = args.into_iter();
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--url" => {
                url = iter
                    .next()
                    .ok_or("--url needs a value, such as http://127.0.0.1:3000")?;
            }
            "--reset" => reset = true,
            "--json" => json = true,
            "--help" | "-h" => {
                println!(
                    "usage: hotreload-reports [--url http://127.0.0.1:3000] [--reset] [--json]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let (host, base_path) = parse_url(&url)?;
    Ok(Args {
        host,
        base_path,
        reset,
        json,
    })
}

fn request(host: &str, method: &str, path: &str) -> Result<String, String> {
    let mut stream =
        TcpStream::connect(host).map_err(|error| format!("connect {host} failed: {error}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("write failed: {error}"))?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|error| format!("read failed: {error}"))?;
    let (headers, body) = response
        .split_once("\r\n\r\n")
        .ok_or("server returned no HTTP headers")?;
    let status = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or("server returned an invalid HTTP status line")?;
    if !(200..300).contains(&status) {
        return Err(format!("server returned HTTP {status}: {}", body.trim()));
    }
    Ok(body.to_string())
}

fn render_reports(reports: &serde_json::Value) -> String {
    let mut out = String::new();
    let total = reports["total"].as_u64().unwrap_or(0);
    out.push_str(&format!("reload reports: {total}\n"));
    if let Some(by_reason) = reports["by_reason"].as_object() {
        for (reason, aggregate) in by_reason {
            out.push_str(&format!(
                "  reason {reason}: {} (first gen {}, last gen {}, {}..{} ms)\n",
                aggregate["count"].as_u64().unwrap_or(0),
                aggregate["first_generation"].as_u64().unwrap_or(0),
                aggregate["last_generation"].as_u64().unwrap_or(0),
                aggregate["first_seen_ms"].as_u64().unwrap_or(0),
                aggregate["last_seen_ms"].as_u64().unwrap_or(0),
            ));
        }
    }
    if let Some(generations) = reports["by_generation"].as_array() {
        for bucket in generations {
            out.push_str(&format!(
                "  generation {}: {}\n",
                bucket["generation"].as_u64().unwrap_or(0),
                bucket["count"].as_u64().unwrap_or(0),
            ));
        }
    }
    match reports["last"].as_object() {
        Some(last) => out.push_str(&format!(
            "last report: {} at generation {}\n",
            last["reason"].as_str().unwrap_or("unknown"),
            last["generation"].as_u64().unwrap_or(0),
        )),
        None => out.push_str("last report: none\n"),
    }
    out
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("hotreload-reports: {message}");
            return ExitCode::from(2);
        }
    };
    if args.reset {
        let path = format!("{}/__hotreload/reports/reset", args.base_path);
        return match request(&args.host, "POST", &path) {
            Ok(body) => {
                if args.json {
                    println!("{body}");
                } else {
                    match serde_json::from_str::<serde_json::Value>(&body) {
                        Ok(value) => println!(
                            "cleared {} reload report(s)",
                            value["cleared"].as_u64().unwrap_or(0)
                        ),
                        Err(error) => {
                            eprintln!("hotreload-reports: invalid reset response: {error}");
                            return ExitCode::from(1);
                        }
                    }
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("hotreload-reports: {error}");
                ExitCode::from(1)
            }
        };
    }
    let path = format!("{}/__hotreload/status", args.base_path);
    match request(&args.host, "GET", &path) {
        Ok(body) => match serde_json::from_str::<serde_json::Value>(&body) {
            Ok(value) => {
                let reports = &value["reload_reports"];
                if args.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(reports).unwrap_or_else(|_| "{}".to_string())
                    );
                } else {
                    print!("{}", render_reports(reports));
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("hotreload-reports: invalid status response: {error}");
                ExitCode::from(1)
            }
        },
        Err(error) => {
            eprintln!("hotreload-reports: {error}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_base_urls_and_paths() {
        assert_eq!(
            parse_url("http://127.0.0.1:3000").unwrap(),
            ("127.0.0.1:3000".to_string(), String::new())
        );
        assert_eq!(
            parse_url("http://localhost/prefix/").unwrap(),
            ("localhost:80".to_string(), "/prefix".to_string())
        );
        assert!(parse_url("https://localhost:3000").is_err());
        assert!(parse_url("http://").is_err());
    }

    #[test]
    fn renders_reason_totals_and_last_report() {
        let reports = serde_json::json!({
            "total": 2,
            "by_reason": {
                "asset": {"count": 2, "first_generation": 1, "last_generation": 2, "first_seen_ms": 10, "last_seen_ms": 20}
            },
            "by_generation": [{"generation": 1, "count": 1, "by_reason": {"asset": 1}}],
            "last": {"reason": "asset", "generation": 2, "seen_ms": 20}
        });
        let text = render_reports(&reports);
        assert!(text.contains("reload reports: 2"), "{text}");
        assert!(text.contains("reason asset: 2"), "{text}");
        assert!(
            text.contains("last report: asset at generation 2"),
            "{text}"
        );
    }
}
