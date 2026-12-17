// Persistent thin-plugin dev host runtime, compiled with the application's
// captured binary rustc arguments. The generated main() prepends a reference
// to the application's build function so the framework call graph stays in the
// host export table for the plugin link.
//
// This file is compiled into `iron-cli` on Windows (`cargo check` and its unit
// tests cover it) and is copied into the generated host as `mod thin_host`.
// The manual PE loader lives in `pe_loader.rs` and the COFF hot-slice mapper
// lives in `hot_mapper.rs`; both are compiled as sibling modules here and in
// the generated host.

use std::io;
use std::path::Path;
use std::ptr::write_unaligned;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use iron::application::AppServices;
use iron::{Application, Method, Request, Response};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::hot_mapper;
use super::pe_loader::LoadedLibrary;

type BuildFn = unsafe extern "C" fn(*const AppServices) -> *mut Application;
type PrepareFn = unsafe extern "C" fn(*const Application) -> i32;

fn parse_hot_payload(payload: &[u8]) -> Result<(usize, Vec<u8>, Vec<Vec<u8>>), String> {
    fn take_u32(data: &[u8], cursor: &mut usize) -> Result<u32, String> {
        let end = cursor.checked_add(4).ok_or("hot payload offset overflow")?;
        if end > data.len() {
            return Err("truncated hot payload".to_string());
        }
        let value = u32::from_le_bytes([
            data[*cursor],
            data[*cursor + 1],
            data[*cursor + 2],
            data[*cursor + 3],
        ]);
        *cursor = end;
        Ok(value)
    }
    fn take_bytes(data: &[u8], cursor: &mut usize, max: usize) -> Result<Vec<u8>, String> {
        let len = take_u32(data, cursor)? as usize;
        if len > max {
            return Err("hot payload chunk is too large".to_string());
        }
        let end = cursor
            .checked_add(len)
            .ok_or("hot payload offset overflow")?;
        if end > data.len() {
            return Err("truncated hot payload".to_string());
        }
        let bytes = data[*cursor..end].to_vec();
        *cursor = end;
        Ok(bytes)
    }
    if payload.len() < 8 || &payload[..8] != b"IRONHOT1" {
        return Err("bad hot payload magic".to_string());
    }
    let mut cursor = 8usize;
    let action_count = take_u32(payload, &mut cursor)? as usize;
    if action_count > 256 {
        return Err("hot payload has too many actions".to_string());
    }
    let scaffold = take_bytes(payload, &mut cursor, 16 * 1024 * 1024)?;
    if scaffold.is_empty() {
        return Err("hot payload has no scaffold image".to_string());
    }
    let count = take_u32(payload, &mut cursor)? as usize;
    if count == 0 || count > 64 {
        return Err("hot payload has an invalid object count".to_string());
    }
    let mut objects = Vec::with_capacity(count);
    for _ in 0..count {
        objects.push(take_bytes(payload, &mut cursor, 16 * 1024 * 1024)?);
    }
    if cursor != payload.len() {
        return Err("hot payload has trailing bytes".to_string());
    }
    Ok((action_count, scaffold, objects))
}

struct Generation {
    app: Box<Application>,
}

struct Host {
    current: RwLock<Option<Arc<Generation>>>,
    services: Mutex<Option<AppServices>>,
    activate_lock: tokio::sync::Mutex<()>,
    generation: AtomicUsize,
    // Every loaded plugin stays mapped until the host exits. An old request,
    // response body or runtime task can still hold code pointers into a
    // previous generation; keeping the image alive is cheaper than an unload
    // race.
    libraries: Mutex<Vec<LoadedLibrary>>,
    /// Hot images stay mapped for the same reason as plugins. The module
    /// tables registered with `RtlAddFunctionTable` point into these images.
    hot_images: Mutex<Vec<usize>>,
}

impl Host {
    fn new() -> Host {
        Host {
            current: RwLock::new(None),
            services: Mutex::new(None),
            activate_lock: tokio::sync::Mutex::new(()),
            generation: AtomicUsize::new(0),
            libraries: Mutex::new(Vec::new()),
            hot_images: Mutex::new(Vec::new()),
        }
    }
}

fn plugin_from_json(raw: &str) -> Option<String> {
    let key = raw.find("\"plugin\"")?;
    let rest = &raw[key + "\"plugin\"".len()..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    if !rest.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = rest[1..].chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(char::from_u32(code)?);
                }
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

fn split_skip_prepare(raw: &str) -> (bool, &str) {
    if let Some(rest) = raw.strip_prefix("skip-prepare|") {
        (true, rest)
    } else {
        (false, raw)
    }
}

async fn activate(state: &Arc<Host>, path: &str) -> Result<usize, String> {
    activate_common(state, path, None, None).await
}

async fn activate_bytes(state: &Arc<Host>, name: &str, bytes: Vec<u8>) -> Result<usize, String> {
    activate_common(state, name, Some(bytes), None).await
}

async fn activate_hot(state: &Arc<Host>, name: &str, payload: Vec<u8>) -> Result<usize, String> {
    activate_common(state, name, None, Some(payload)).await
}

async fn activate_common(
    state: &Arc<Host>,
    raw_path: &str,
    bytes: Option<Vec<u8>>,
    hot_payload: Option<Vec<u8>>,
) -> Result<usize, String> {
    let (wants_skip_prepare, path) = split_skip_prepare(raw_path);
    let _guard = state.activate_lock.lock().await;
    let total_start = Instant::now();
    let already_loaded = state.generation.load(Ordering::SeqCst) > 0;
    let skip_prepare = wants_skip_prepare && already_loaded;
    if bytes.is_none() && hot_payload.is_none() && !Path::new(path).is_file() {
        return Err(format!("plugin file does not exist: {path}"));
    }
    let load_start = Instant::now();
    let (app, prepare, first_services, loader_mode) = {
        let services_guard = state.services.lock().unwrap();
        let pointer = services_guard
            .as_ref()
            .map_or(std::ptr::null(), |services| services as *const AppServices);
        let (library, build_ptr, prepare_ptr, loader_mode) = if let Some(payload) = hot_payload {
            let (action_count, scaffold_bytes, objects) = parse_hot_payload(&payload)?;
            let library = LoadedLibrary::load(path, Some(scaffold_bytes))?;
            let loader_mode = if library.manual {
                "manual"
            } else {
                "loadlibrary"
            };
            let build_ptr = match library.symbol(b"iron_thin_build\0") {
                Ok(pointer) => pointer,
                Err(error) => {
                    state.libraries.lock().unwrap().push(library);
                    return Err(error);
                }
            };
            let image = match hot_mapper::map_hot_image(&objects) {
                Ok(image) => image,
                Err(error) => {
                    state.libraries.lock().unwrap().push(library);
                    return Err(error);
                }
            };
            state.hot_images.lock().unwrap().push(image.base() as usize);
            let mut patch_error = None;
            for index in 0..action_count {
                let slot_name = format!("__iron_hot_slot_{index}\0");
                let slot = match library.symbol(slot_name.as_bytes()) {
                    Ok(pointer) => pointer,
                    Err(error) => {
                        patch_error = Some(error);
                        break;
                    }
                };
                let action_name = format!("__iron_hot_action_{index}");
                let Some(action) = image.symbol(&action_name) else {
                    patch_error = Some(format!("hot image is missing {action_name}"));
                    break;
                };
                unsafe { write_unaligned(slot as *mut u64, action as usize as u64) }
            }
            if let Some(error) = patch_error {
                state.libraries.lock().unwrap().push(library);
                return Err(error);
            }
            let prepare_ptr = library.symbol_opt(b"iron_thin_prepare\0");
            (library, build_ptr, prepare_ptr, loader_mode)
        } else {
            let library = LoadedLibrary::load(path, bytes)?;
            let loader_mode = if library.manual {
                "manual"
            } else {
                "loadlibrary"
            };
            let build_ptr = match library.symbol(b"iron_thin_build\0") {
                Ok(pointer) => pointer,
                Err(error) => {
                    state.libraries.lock().unwrap().push(library);
                    return Err(error);
                }
            };
            let prepare_ptr = library.symbol_opt(b"iron_thin_prepare\0");
            (library, build_ptr, prepare_ptr, loader_mode)
        };
        state.libraries.lock().unwrap().push(library);
        let build: BuildFn = unsafe { std::mem::transmute(build_ptr) };
        let raw = unsafe { build(pointer) };
        if raw.is_null() {
            return Err("plugin build returned null".to_string());
        }
        let app = unsafe { Box::from_raw(raw) };
        let first = if services_guard.is_none() {
            Some(app.services())
        } else {
            None
        };
        (app, prepare_ptr, first, loader_mode)
    };
    let load_ms = load_start.elapsed().as_secs_f64() * 1000.0;

    let prepare_start = Instant::now();
    if !skip_prepare {
        if let Some(pointer) = prepare {
            let app_address = app.as_ref() as *const Application as usize;
            let prepare_fn: PrepareFn = unsafe { std::mem::transmute(pointer) };
            let thread_result = std::thread::Builder::new()
                .name("iron-thin-prepare".to_string())
                .spawn(move || unsafe { prepare_fn(app_address as *const Application) })
                .map_err(|error| format!("could not start plugin prepare: {error}"))?
                .join();
            match thread_result {
                Ok(0) => {}
                Ok(code) => return Err(format!("plugin prepare failed with status {code}")),
                Err(_) => return Err("plugin prepare panicked".to_string()),
            }
        } else {
            app.migrate()
                .await
                .map_err(|error| format!("migration failed: {error}"))?;
        }
    }
    let prepare_ms = prepare_start.elapsed().as_secs_f64() * 1000.0;

    if let Some(services) = first_services {
        *state.services.lock().unwrap() = Some(services);
    }
    let generation_number = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let new_generation = Arc::new(Generation { app });
    let previous = {
        let mut current = state.current.write().unwrap();
        current.replace(new_generation)
    };
    drop(previous);
    let total_ms = total_start.elapsed().as_secs_f64() * 1000.0;
    let label = if path.is_empty() {
        "plugin-bytes"
    } else {
        path
    };
    eprintln!(
        "[thin-host] generation {generation_number}: load+build {load_ms:.1} ms ({loader_mode}), prepare {prepare_ms:.1} ms{}, swap {total_ms:.1} ms total ({label})",
        if skip_prepare { " skipped" } else { "" }
    );
    Ok(generation_number)
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn json_escape(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

async fn write_response(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    headers: &[(String, String)],
    body: &[u8],
    close: bool,
    head_only: bool,
) -> io::Result<()> {
    let mut out = Vec::with_capacity(body.len() + 512);
    out.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", code, reason).as_bytes());
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-length")
            || name.eq_ignore_ascii_case("connection")
            || name.eq_ignore_ascii_case("transfer-encoding")
        {
            continue;
        }
        out.extend_from_slice(format!("{}: {}\r\n", name, value).as_bytes());
    }
    out.extend_from_slice(format!("content-length: {}\r\n", body.len()).as_bytes());
    out.extend_from_slice(
        format!(
            "connection: {}\r\n\r\n",
            if close { "close" } else { "keep-alive" }
        )
        .as_bytes(),
    );
    if !head_only {
        out.extend_from_slice(body);
    }
    stream.write_all(&out).await?;
    stream.flush().await?;
    Ok(())
}

async fn respond_json(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    json: &str,
    close: bool,
) -> io::Result<()> {
    write_response(
        stream,
        code,
        reason,
        &[("content-type".to_string(), "application/json".to_string())],
        json.as_bytes(),
        close,
        false,
    )
    .await
}

fn activation_json(result: Result<usize, String>) -> (u16, &'static str, String) {
    match result {
        Ok(generation) => (
            200,
            "OK",
            format!("{{\"ok\":true,\"generation\":{generation}}}"),
        ),
        Err(error) => {
            eprintln!("[thin-host] activation failed: {error}");
            (
                500,
                "Internal Server Error",
                format!("{{\"ok\":false,\"error\":\"{}\"}}", json_escape(&error)),
            )
        }
    }
}

async fn handle_connection(mut stream: TcpStream, state: Arc<Host>) {
    let _ = stream.set_nodelay(true);
    let mut buffer: Vec<u8> = Vec::new();
    loop {
        let header_end = loop {
            if let Some(position) = find_bytes(&buffer, b"\r\n\r\n") {
                break position;
            }
            if buffer.len() > 1 << 20 {
                return;
            }
            let mut chunk = [0u8; 8192];
            match stream.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(read) => buffer.extend_from_slice(&chunk[..read]),
            }
        };
        let header_text = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
        let mut lines = header_text.split("\r\n");
        let request_line = lines.next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("GET").to_ascii_uppercase();
        let target = parts.next().unwrap_or("/").to_string();
        let version = parts.next().unwrap_or("HTTP/1.1").to_string();
        let mut headers: Vec<(String, String)> = Vec::new();
        let mut content_length = 0usize;
        let mut connection_header = String::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                let name = name.trim().to_ascii_lowercase();
                let value = value.trim().to_string();
                if name == "content-length" {
                    content_length = value.parse().unwrap_or(0);
                }
                if name == "connection" {
                    connection_header = value.to_ascii_lowercase();
                }
                headers.push((name, value));
            }
        }
        if headers.iter().any(|(name, value)| {
            name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked")
        }) {
            let json = "{\"ok\":false,\"error\":\"chunked request bodies are not supported by the thin dev host\"}";
            let _ = respond_json(&mut stream, 501, "Not Implemented", json, true).await;
            return;
        }
        let body_start = header_end + 4;
        while buffer.len() < body_start + content_length {
            let mut chunk = [0u8; 8192];
            match stream.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(read) => buffer.extend_from_slice(&chunk[..read]),
            }
        }
        let body = buffer[body_start..body_start + content_length].to_vec();
        buffer.drain(..body_start + content_length);
        let close = if version == "HTTP/1.0" {
            !connection_header.contains("keep-alive")
        } else {
            connection_header.contains("close")
        };

        let route = target.split('?').next();
        if method == "POST" && route == Some("/__iron_dev/activate_hot") {
            let label = headers
                .iter()
                .find(|(name, _)| name == "x-iron-plugin-name" || name == "x-iron-plugin")
                .map(|(_, value)| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "plugin-hot".to_string());
            let result = activate_hot(&state, &label, body).await;
            let (code, reason, json) = activation_json(result);
            if respond_json(&mut stream, code, reason, &json, close)
                .await
                .is_err()
                || close
            {
                return;
            }
            continue;
        }

        if method == "POST" && route == Some("/__iron_dev/activate_bytes") {
            let label = headers
                .iter()
                .find(|(name, _)| name == "x-iron-plugin-name" || name == "x-iron-plugin")
                .map(|(_, value)| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "plugin-bytes".to_string());
            let result = activate_bytes(&state, &label, body).await;
            let (code, reason, json) = activation_json(result);
            if respond_json(&mut stream, code, reason, &json, close)
                .await
                .is_err()
                || close
            {
                return;
            }
            continue;
        }

        if method == "POST" && route == Some("/__iron_dev/activate") {
            let raw = String::from_utf8_lossy(&body).trim().to_string();
            let path = if raw.starts_with('{') {
                match plugin_from_json(&raw) {
                    Some(path) => path,
                    None => {
                        let json = "{\"ok\":false,\"error\":\"missing plugin path\"}";
                        if respond_json(&mut stream, 400, "Bad Request", json, close)
                            .await
                            .is_err()
                            || close
                        {
                            return;
                        }
                        continue;
                    }
                }
            } else {
                raw
            };
            if path.is_empty() {
                let json = "{\"ok\":false,\"error\":\"missing plugin path\"}";
                if respond_json(&mut stream, 400, "Bad Request", json, close)
                    .await
                    .is_err()
                    || close
                {
                    return;
                }
                continue;
            }
            let result = activate(&state, &path).await;
            let (code, reason, json) = activation_json(result);
            if respond_json(&mut stream, code, reason, &json, close)
                .await
                .is_err()
                || close
            {
                return;
            }
            continue;
        }

        let current = state.current.read().unwrap().clone();
        let Some(generation) = current else {
            let json = "{\"ok\":false,\"error\":\"no generation loaded\"}";
            if respond_json(&mut stream, 503, "Service Unavailable", json, close)
                .await
                .is_err()
                || close
            {
                return;
            }
            continue;
        };
        let head_only = method == "HEAD";
        let framework_method = if method == "HEAD" {
            Method::Get
        } else {
            match Method::parse(&method) {
                Ok(method) => method,
                Err(_) => {
                    let json = "{\"ok\":false,\"error\":\"unsupported HTTP method\"}";
                    let _ = respond_json(&mut stream, 405, "Method Not Allowed", json, true).await;
                    return;
                }
            }
        };
        let mut request = Request::new(framework_method, &target);
        if method != "GET" && method != "HEAD" {
            request = request.body(body);
        }
        for (name, value) in &headers {
            if matches!(
                name.as_str(),
                "connection" | "content-length" | "transfer-encoding" | "accept-encoding"
            ) {
                continue;
            }
            request = request.header(name.clone(), value.clone());
        }
        let response: Response = generation.app.call(request).await;
        let status_headers: Vec<(String, String)> = response
            .headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let reason = response.status.canonical_reason().unwrap_or("OK");
        drop(generation);
        if write_response(
            &mut stream,
            response.status.code(),
            reason,
            &status_headers,
            &response.body,
            close,
            head_only,
        )
        .await
        .is_err()
            || close
        {
            return;
        }
    }
}

pub(super) async fn iron_dev_host_main() {
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port = std::env::var("PORT").unwrap_or_else(|_| "3000".to_string());
    let plugin = match std::env::var("IRON_THIN_PLUGIN") {
        Ok(plugin) if !plugin.is_empty() => plugin,
        _ => {
            eprintln!("[thin-host] IRON_THIN_PLUGIN is required");
            std::process::exit(2);
        }
    };
    let state = Arc::new(Host::new());
    if let Err(error) = activate(&state, &plugin).await {
        eprintln!("[thin-host] initial activation failed: {error}");
        std::process::exit(1);
    }
    let address = format!("{host}:{port}");
    let listener = match TcpListener::bind(&address).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("[thin-host] could not bind {address}: {error}");
            std::process::exit(1);
        }
    };
    let local = listener
        .local_addr()
        .map(|addr| addr.to_string())
        .unwrap_or(address);
    eprintln!("[thin-host] listening on {local}");
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let state = Arc::clone(&state);
                tokio::spawn(async move {
                    handle_connection(stream, state).await;
                });
            }
            Err(error) => {
                eprintln!("[thin-host] accept error: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_hot_payload, plugin_from_json, split_skip_prepare};

    #[test]
    fn plugin_path_is_decoded_from_json() {
        assert_eq!(
            plugin_from_json(r#"{"plugin":"C:\\tmp\\plugin.dll"}"#).as_deref(),
            Some(r"C:\tmp\plugin.dll")
        );
        assert_eq!(plugin_from_json(r#"{"other":1}"#), None);
        assert_eq!(plugin_from_json(r#"{"plugin":2}"#), None);
    }

    #[test]
    fn skip_prepare_prefix_is_optional() {
        assert_eq!(
            split_skip_prepare("skip-prepare|plugin-1.dll"),
            (true, "plugin-1.dll")
        );
        assert_eq!(split_skip_prepare("plugin-1.dll"), (false, "plugin-1.dll"));
    }

    #[test]
    fn hot_payload_round_trip_and_malformed_chunks() {
        let mut payload = b"IRONHOT1".to_vec();
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.push(b'S');
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.push(b'O');
        let (actions, scaffold, objects) = parse_hot_payload(&payload).unwrap();
        assert_eq!(actions, 1);
        assert_eq!(scaffold, b"S");
        assert_eq!(objects, vec![b"O".to_vec()]);
        let mut trailing = payload.clone();
        trailing.push(0);
        assert!(parse_hot_payload(&trailing)
            .unwrap_err()
            .contains("trailing bytes"));
        let mut bad_magic = payload.clone();
        bad_magic[0] = b'X';
        assert!(parse_hot_payload(&bad_magic)
            .unwrap_err()
            .contains("bad hot payload magic"));
        let mut truncated = payload.clone();
        truncated.pop();
        assert!(parse_hot_payload(&truncated)
            .unwrap_err()
            .contains("truncated hot payload"));
    }
}
