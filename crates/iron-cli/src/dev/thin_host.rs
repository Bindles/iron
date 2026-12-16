// Persistent thin-plugin dev host source, compiled with the application's
// captured binary rustc arguments. The generated main() prepends a reference
// to the application's build function so the framework call graph stays in the
// host export table for the plugin link.

use std::ffi::{c_void, OsStr};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use iron::application::AppServices;
use iron::{Application, Method, Request, Response};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(path: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

type BuildFn = unsafe extern "C" fn(*const AppServices) -> *mut Application;
type PrepareFn = unsafe extern "C" fn(*const Application) -> i32;

struct LoadedLibrary {
    module: *mut c_void,
}

unsafe impl Send for LoadedLibrary {}
unsafe impl Sync for LoadedLibrary {}

impl LoadedLibrary {
    fn load(path: &str) -> Result<LoadedLibrary, String> {
        let wide: Vec<u16> = OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            return Err(format!("LoadLibraryW failed for {path}"));
        }
        Ok(LoadedLibrary { module })
    }

    fn symbol(&self, name: &[u8]) -> Result<*mut c_void, String> {
        let symbol = unsafe { GetProcAddress(self.module, name.as_ptr()) };
        if symbol.is_null() {
            Err(format!(
                "plugin is missing {}",
                String::from_utf8_lossy(&name[..name.len().saturating_sub(1)])
            ))
        } else {
            Ok(symbol)
        }
    }

    fn symbol_opt(&self, name: &[u8]) -> Option<*mut c_void> {
        let symbol = unsafe { GetProcAddress(self.module, name.as_ptr()) };
        (!symbol.is_null()).then_some(symbol)
    }
}

struct Generation {
    app: Box<Application>,
}

struct Host {
    current: RwLock<Option<Arc<Generation>>>,
    services: Mutex<Option<AppServices>>,
    activate_lock: tokio::sync::Mutex<()>,
    generation: AtomicUsize,
    // Libraries stay mapped until the host exits. An old request, response
    // body or runtime task can still hold code pointers into a previous
    // generation; a 450 KB mapping is cheaper than an unload race.
    libraries: Mutex<Vec<LoadedLibrary>>,
}

impl Host {
    fn new() -> Host {
        Host {
            current: RwLock::new(None),
            services: Mutex::new(None),
            activate_lock: tokio::sync::Mutex::new(()),
            generation: AtomicUsize::new(0),
            libraries: Mutex::new(Vec::new()),
        }
    }
}

async fn activate(state: &Arc<Host>, path: &str) -> Result<usize, String> {
    let _guard = state.activate_lock.lock().await;
    let total_start = Instant::now();
    if !Path::new(path).is_file() {
        return Err(format!("plugin file does not exist: {path}"));
    }
    let load_start = Instant::now();
    let (app, prepare, first_services) = {
        let services_guard = state.services.lock().unwrap();
        let pointer = services_guard
            .as_ref()
            .map_or(std::ptr::null(), |services| services as *const AppServices);
        let library = LoadedLibrary::load(path)?;
        let build_ptr = match library.symbol(b"iron_thin_build\0") {
            Ok(pointer) => pointer,
            Err(error) => {
                state.libraries.lock().unwrap().push(library);
                return Err(error);
            }
        };
        let prepare_ptr = library.symbol_opt(b"iron_thin_prepare\0");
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
        (app, prepare_ptr, first)
    };
    let load_ms = load_start.elapsed().as_secs_f64() * 1000.0;

    let prepare_start = Instant::now();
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
    eprintln!(
        "[thin-host] generation {generation_number}: load+build {load_ms:.1} ms, prepare {prepare_ms:.1} ms, swap {total_ms:.1} ms total"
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

        if method == "POST" && target.split('?').next() == Some("/__iron_dev/activate") {
            let path = String::from_utf8_lossy(&body).trim().to_string();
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
            let (code, reason, json) = match result {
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
                        format!(
                            "{{\"ok\":false,\"error\":\"{}\"}}",
                            json_escape(&error)
                        ),
                    )
                }
            };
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

async fn iron_dev_host_main() {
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
