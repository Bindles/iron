//! The HTTP edge.
//!
//! axum owns the socket and the HTTP implementation; this module translates
//! between axum's types and ironrails' own [`Request`]/[`Response`], serves
//! `public/`, and renders the error pages.

use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::Request as AxumRequest;
use axum::http::{HeaderName, HeaderValue};

use crate::controller::Format;
use crate::error::{Error, Result};
use crate::http::{escape_html, HeaderMap, Method, Request, Response, Status};

/// Requests larger than this are rejected with 413.
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// Convert an axum request into an ironrails request, reading the body.
pub async fn to_request(
    request: AxumRequest,
    path_params: &HashMap<String, String>,
) -> Result<Request> {
    let (parts, body) = request.into_parts();

    let bytes = axum::body::to_bytes(body, MAX_BODY_BYTES)
        .await
        .map_err(|_| Error::bad_request("request body is too large"))?;

    let mut headers = HeaderMap::new();
    for (name, value) in parts.headers.iter() {
        if let Ok(value) = value.to_str() {
            headers.append(name.as_str(), value);
        }
    }

    let method = Method::parse(parts.method.as_str())?;
    let request = Request {
        method,
        path: crate::http::normalize_path(parts.uri.path()),
        query_string: parts.uri.query().unwrap_or("").to_string(),
        headers,
        body: bytes.to_vec(),
        path_params: {
            let mut params: Vec<(String, String)> = path_params
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            params.sort();
            params
        },
        remote_addr: None,
    };
    Ok(request)
}

/// Convert an ironrails response into an axum response.
pub fn to_response(response: Response) -> axum::response::Response {
    let mut builder = axum::http::Response::builder().status(response.status.code());
    for (name, value) in response.headers.iter() {
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            builder = builder.header(name, value);
        }
    }
    builder.body(Body::from(response.body)).unwrap_or_else(|_| {
        axum::http::Response::builder()
            .status(500)
            .body(Body::from("response could not be built"))
            .expect("static response")
    })
}

/// Serve a file from `public/`, refusing paths that escape the directory.
///
/// This is the unconditional `GET`: it answers with the file and its
/// validators, which a cache can store. [`serve_public_with`] is the entry
/// point that reads a request's conditional headers and handles `HEAD`.
pub fn serve_public(public: &Path, path: &str) -> Option<Response> {
    serve_public_with(public, Method::Get, &HeaderMap::new(), path)
}

/// Serve a file, honouring `If-None-Match`, `If-Modified-Since` and `HEAD`.
///
/// Every answer carries an `ETag` and a `Last-Modified` date, so a client can
/// revalidate with either. A validator that still matches the file answers
/// `304 Not Modified` with both validators, no body and no `content-type` —
/// there is nothing to describe. `HEAD` answers exactly like `GET` with the
/// body dropped, which is what `HEAD` means.
pub fn serve_public_with(
    public: &Path,
    method: Method,
    request_headers: &HeaderMap,
    path: &str,
) -> Option<Response> {
    if !public.is_dir() {
        return None;
    }
    let relative = path.trim_start_matches('/');
    if relative.is_empty() || relative.contains("..") || relative.contains('\0') {
        return None;
    }

    let candidate = public.join(relative);
    let canonical = candidate.canonicalize().ok()?;
    let root = public.canonicalize().ok()?;
    if !canonical.starts_with(&root) || !canonical.is_file() {
        return None;
    }
    let bytes = std::fs::read(&canonical).ok()?;
    let modified = std::fs::metadata(&canonical)
        .ok()
        .and_then(|metadata| metadata.modified().ok());
    let etag = etag_for(&bytes);
    let fresh = is_fresh(request_headers, &etag, modified);

    let mut response = if fresh {
        Response::new(Status::NOT_MODIFIED)
    } else {
        Response::bytes(bytes)
    };
    if !fresh {
        response = response.with_header("content-type", mime_for(&canonical));
    }
    response = response
        .with_header("cache-control", "public, max-age=3600")
        .with_header("etag", etag);
    if let Some(modified) = modified {
        response = response.with_header("last-modified", http_date(modified));
    }
    if method == Method::Head {
        response.body.clear();
    }
    Some(response)
}

/// A weak `ETag` for a file: its length and an FNV-1a hash of its bytes.
///
/// FNV-1a is fixed by its specification, so the value does not drift between
/// compiler versions the way `DefaultHasher` may, and it is a hash of the
/// bytes rather than of the modification time, so a rewrite inside one
/// filesystem timestamp still gets a new validator. It is a cache validator,
/// not a security token: FNV is not cryptographic.
fn etag_for(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("W/\"{:x}-{hash:x}\"", bytes.len())
}

/// Whether the request already has this version of the file.
fn is_fresh(request_headers: &HeaderMap, etag: &str, modified: Option<SystemTime>) -> bool {
    if let Some(if_none_match) = request_headers.get("if-none-match") {
        // RFC 9110 gives `If-None-Match` precedence over the date.
        return matches_etag(if_none_match, etag);
    }
    let modified = modified.and_then(unix_seconds);
    let (Some(if_modified_since), Some(modified)) =
        (request_headers.get("if-modified-since"), modified)
    else {
        return false;
    };
    match http_date_seconds(if_modified_since) {
        Some(since) => modified <= since,
        None => false,
    }
}

fn matches_etag(header: &str, etag: &str) -> bool {
    header.split(',').map(str::trim).any(|candidate| {
        candidate == "*" || without_weak_prefix(candidate) == without_weak_prefix(etag)
    })
}

fn without_weak_prefix(etag: &str) -> &str {
    etag.strip_prefix("W/").unwrap_or(etag)
}

/// Seconds since the Unix epoch, or `None` for a time before it.
fn unix_seconds(time: SystemTime) -> Option<i64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs() as i64)
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A `SystemTime` as an HTTP date, `Sun, 06 Nov 1994 08:49:37 GMT`.
fn http_date(time: SystemTime) -> String {
    let seconds = unix_seconds(time).unwrap_or(0);
    let days = seconds.div_euclid(86_400);
    let clock = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    // 1970-01-01 was a Thursday.
    let weekday = (days + 4).rem_euclid(7) as usize;
    format!(
        "{}, {day:02} {} {year} {:02}:{:02}:{:02} GMT",
        WEEKDAYS[weekday],
        MONTHS[month as usize - 1],
        clock / 3_600,
        (clock % 3_600) / 60,
        clock % 60
    )
}

/// Parse an HTTP date into seconds since the Unix epoch.
fn http_date_seconds(value: &str) -> Option<i64> {
    let value = value.trim().strip_suffix(" GMT")?;
    let (_, rest) = value.split_once(", ")?;
    let mut parts = rest.split(' ');
    let day: u32 = parts.next()?.parse().ok()?;
    let month = month_number(parts.next()?)?;
    let year: i64 = parts.next()?.parse().ok()?;
    let mut clock = parts.next()?.split(':');
    let hour: i64 = clock.next()?.parse().ok()?;
    let minute: i64 = clock.next()?.parse().ok()?;
    let second: i64 = clock.next()?.parse().ok()?;
    if !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn month_number(name: &str) -> Option<u32> {
    MONTHS
        .iter()
        .position(|month| *month == name)
        .map(|index| index as u32 + 1)
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_position = i64::from(if month > 2 { month - 3 } else { month + 9 });
    let day_of_year = (153 * month_position + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The civil date for a number of days since 1970-01-01, the inverse above.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u32;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = i64::from(year_of_era) + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_position = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_position + 2) / 5 + 1;
    let month = if month_position < 10 {
        month_position + 3
    } else {
        month_position - 9
    };
    (year + i64::from(month <= 2), month, day)
}

/// A best-effort content type for a static file.
pub fn mime_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "html" | "htm" => "text/html; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "pdf" => "application/pdf",
        "wasm" => "application/wasm",
        "map" => "application/json",
        _ => "application/octet-stream",
    }
}

/// The error page, in the format the client asked for.
pub fn error_response(error: &Error, format: Format, show_details: bool) -> Response {
    let status = error.status();
    match format {
        Format::Json => {
            let body = serde_json::json!({
                "error": error.kind(),
                "message": if show_details || status.is_client_error() {
                    error.message().to_string()
                } else {
                    "Something went wrong".to_string()
                },
                "status": status.code(),
            });
            Response::json(&body)
                .unwrap_or_else(|_| Response::new(status))
                .with_status(status)
        }
        Format::Html => {
            Response::html(error_page_html(error, status, show_details)).with_status(status)
        }
    }
}

fn error_page_html(error: &Error, status: Status, show_details: bool) -> String {
    let (title, guidance) = match status {
        Status::NOT_FOUND => (
            "Page not found",
            "The page you were looking for does not exist.",
        ),
        Status::UNAUTHORIZED => ("Not authorised", "You need to sign in to continue."),
        Status::FORBIDDEN => ("Forbidden", "You are not allowed to do that."),
        Status::UNPROCESSABLE_ENTITY => (
            "Unprocessable request",
            "The request could not be processed as submitted.",
        ),
        _ if status.is_server_error() => (
            "Something went wrong",
            "The server could not complete this request.",
        ),
        _ => ("Request failed", "The request could not be completed."),
    };

    let detail = if show_details {
        format!(
            "<section class=\"detail\"><p class=\"kind\">{}</p><pre>{}</pre></section>",
            escape_html(error.kind()),
            escape_html(error.message())
        )
    } else if status.is_client_error() {
        format!("<p class=\"detail\">{}</p>", escape_html(error.message()))
    } else {
        String::new()
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{code} — {title}</title>
<style>
  :root {{ color-scheme: light dark; }}
  body {{ margin: 0; min-height: 100vh; display: grid; place-items: center;
         font: 16px/1.55 ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif;
         background: #12100e; color: #f5efe6; }}
  main {{ max-width: 44rem; padding: 3rem 2rem; }}
  .code {{ font: 600 5rem/1 ui-monospace, SFMono-Regular, Menlo, monospace; color: #e2542c; }}
  h1 {{ font-size: 1.6rem; margin: 1rem 0 .5rem; }}
  p {{ color: #b9ab99; margin: 0 0 1rem; }}
  .detail {{ margin-top: 1.5rem; padding: 1rem 1.25rem; border-radius: .6rem;
             background: #1d1915; border: 1px solid #302820; }}
  .kind {{ font-family: ui-monospace, monospace; color: #e2542c; margin-bottom: .5rem; }}
  pre {{ margin: 0; white-space: pre-wrap; word-break: break-word;
         font: 13px/1.5 ui-monospace, SFMono-Regular, Menlo, monospace; color: #e8dccb; }}
</style>
</head>
<body>
<main>
  <div class="code">{code}</div>
  <h1>{title}</h1>
  <p>{guidance}</p>
  {detail}
</main>
</body>
</html>"#,
        code = status.code(),
        title = escape_html(title),
        guidance = escape_html(guidance),
        detail = detail
    )
}

/// Serve `public/` for a GET/HEAD that did not match a route, then 404 in the
/// format the client asked for.
///
/// This is the unconditional form; an application should call
/// [`fallback_with`] so a browser can revalidate a cached file.
pub fn fallback(public: &Path, method: Method, path: &str, format: Format) -> Response {
    fallback_with(public, method, path, format, &HeaderMap::new())
}

/// [`fallback`], with the request's conditional headers.
pub fn fallback_with(
    public: &Path,
    method: Method,
    path: &str,
    format: Format,
    request_headers: &HeaderMap,
) -> Response {
    if matches!(method, Method::Get | Method::Head) {
        if let Some(response) = serve_public_with(public, method, request_headers, path) {
            return response;
        }
    }
    let error = Error::not_found(format!("No route matches {method} {path}"));
    let mut response = error_response(&error, format, false);
    if method == Method::Head {
        response.body.clear();
    }
    response
}

/// Wait for Ctrl-C so in-flight requests can finish.
pub async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_types_cover_the_common_assets() {
        assert_eq!(mime_for(Path::new("a.css")), "text/css; charset=utf-8");
        assert_eq!(
            mime_for(Path::new("a.js")),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(mime_for(Path::new("a.svg")), "image/svg+xml");
        assert_eq!(mime_for(Path::new("a.unknown")), "application/octet-stream");
    }

    #[test]
    fn error_pages_hide_details_in_production() {
        let error = Error::internal("database exploded");
        let public = error_response(&error, Format::Html, false);
        assert_eq!(public.status, Status::INTERNAL_SERVER_ERROR);
        assert!(!public.body_string().contains("database exploded"));

        let shown = error_response(&error, Format::Html, true);
        assert!(shown.body_string().contains("database exploded"));
    }

    #[test]
    fn json_errors_are_structured() {
        let error = Error::not_found("Couldn't find Post with 'id'=1");
        let response = error_response(&error, Format::Json, true);
        assert_eq!(
            response.content_type(),
            Some("application/json; charset=utf-8")
        );
        let body: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(body["status"], 404);
        assert_eq!(body["error"], "not_found");
        assert_eq!(body["message"], "Couldn't find Post with 'id'=1");
    }

    #[test]
    fn static_files_are_served_and_traversal_is_refused() {
        let root = std::env::temp_dir().join(format!(
            "ironrails-public-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let response = serve_public(&root, "/app.css").unwrap();
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.content_type(), Some("text/css; charset=utf-8"));
        assert_eq!(response.body_string(), "body{}");

        assert!(serve_public(&root, "/../Cargo.toml").is_none());
        assert!(serve_public(&root, "/missing.css").is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fallback_404s_with_a_page_or_json() {
        let response = fallback(Path::new("no-such-dir"), Method::Get, "/nope", Format::Html);
        assert_eq!(response.status, Status::NOT_FOUND);
        assert!(response.body_string().contains("Page not found"));

        let json = fallback(Path::new("no-such-dir"), Method::Get, "/nope", Format::Json);
        assert_eq!(json.content_type(), Some("application/json; charset=utf-8"));
    }

    #[test]
    fn responses_keep_duplicate_set_cookie_headers() {
        let mut response = Response::ok();
        response.headers.append("set-cookie", "a=1; Path=/");
        response.headers.append("set-cookie", "b=2; Path=/");
        let axum_response = to_response(response);
        let cookies: Vec<&str> = axum_response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect();
        assert_eq!(cookies, vec!["a=1; Path=/", "b=2; Path=/"]);
    }

    fn public_root() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "ironrails-public-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn http_dates_are_written_and_parsed_the_same_way() {
        let epoch = UNIX_EPOCH + std::time::Duration::from_secs(784_111_777);
        let written = http_date(epoch);
        assert_eq!(written, "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(http_date_seconds(&written), Some(784_111_777));
        assert_eq!(http_date_seconds("not a date"), None);
        assert_eq!(http_date_seconds("Sun, 06 Nov 1994 08:49:37 PST"), None);
    }

    #[test]
    fn conditional_get_answers_304_when_the_validator_matches() {
        let root = public_root();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let fresh = serve_public(&root, "/app.css").unwrap();
        let etag = fresh.headers.get("etag").unwrap().to_string();
        let last_modified = fresh.headers.get("last-modified").unwrap().to_string();
        assert!(etag.starts_with("W/\""));
        assert!(last_modified.ends_with(" GMT"));

        let mut headers = HeaderMap::new();
        headers.insert("if-none-match", etag.clone());
        let cached = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(cached.status, Status::NOT_MODIFIED);
        assert_eq!(cached.headers.get("etag"), Some(etag.as_str()));
        assert_eq!(
            cached.headers.get("last-modified"),
            Some(last_modified.as_str())
        );
        assert!(cached.body.is_empty());
        // A 304 has no body, so it has nothing to describe.
        assert!(cached.headers.get("content-type").is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn conditional_get_answers_200_when_the_validator_is_stale() {
        let root = public_root();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let mut headers = HeaderMap::new();
        headers.insert("if-none-match", "W/\"stale\"");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "body{}");
        assert_eq!(response.content_type(), Some("text/css; charset=utf-8"));

        // `*` matches whatever the current validator is.
        let mut headers = HeaderMap::new();
        headers.insert("if-none-match", "*");
        assert_eq!(
            serve_public_with(&root, Method::Get, &headers, "/app.css")
                .unwrap()
                .status,
            Status::NOT_MODIFIED
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn if_modified_since_answers_304_until_the_date_is_stale() {
        let root = public_root();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let mut headers = HeaderMap::new();
        headers.insert("if-modified-since", "Fri, 01 Jan 2100 00:00:00 GMT");
        let cached = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(cached.status, Status::NOT_MODIFIED);

        // A date before the file was written is a miss.
        let mut headers = HeaderMap::new();
        headers.insert("if-modified-since", "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(
            serve_public_with(&root, Method::Get, &headers, "/app.css")
                .unwrap()
                .status,
            Status::OK
        );

        // `If-None-Match` wins over the date: a stale tag is a hit.
        let mut headers = HeaderMap::new();
        headers.insert("if-modified-since", "Fri, 01 Jan 2100 00:00:00 GMT");
        headers.insert("if-none-match", "W/\"stale\"");
        assert_eq!(
            serve_public_with(&root, Method::Get, &headers, "/app.css")
                .unwrap()
                .status,
            Status::OK
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn head_keeps_the_headers_and_drops_the_body() {
        let root = public_root();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let response =
            serve_public_with(&root, Method::Head, &HeaderMap::new(), "/app.css").unwrap();
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.content_type(), Some("text/css; charset=utf-8"));
        assert!(response.headers.get("etag").is_some());
        assert!(response.body.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn head_on_an_unknown_path_is_a_404_without_a_body() {
        let response = fallback_with(
            Path::new("no-such-dir"),
            Method::Head,
            "/nope",
            Format::Html,
            &HeaderMap::new(),
        );
        assert_eq!(response.status, Status::NOT_FOUND);
        assert_eq!(response.content_type(), Some("text/html; charset=utf-8"));
        assert!(response.body.is_empty());
    }
}
