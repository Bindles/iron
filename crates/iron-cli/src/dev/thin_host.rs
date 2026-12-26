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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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

/// Host-owned dispatch slots. The scaffold stub and the route-table hot slice
/// call `__iron_hot_slot` and `__iron_hot_routes_slot` through the host export
/// table, so one slot table serves every mapped hot image.
pub(super) const HOT_ACTION_SLOT_COUNT: usize = 256;
static HOT_ACTION_SLOTS: [AtomicUsize; HOT_ACTION_SLOT_COUNT] =
    [const { AtomicUsize::new(0) }; HOT_ACTION_SLOT_COUNT];
static HOT_ROUTES_SLOT: AtomicUsize = AtomicUsize::new(0);

#[no_mangle]
pub extern "C" fn __iron_hot_slot(index: usize) -> usize {
    HOT_ACTION_SLOTS
        .get(index)
        .map_or(0, |slot| slot.load(Ordering::Acquire))
}

#[no_mangle]
pub extern "C" fn __iron_hot_routes_slot() -> usize {
    HOT_ROUTES_SLOT.load(Ordering::Acquire)
}

pub(super) fn set_hot_routes_slot(address: usize) {
    HOT_ROUTES_SLOT.store(address, Ordering::Release);
}

/// Restores a slot to its previous value unless disarmed. Dropping it on an
/// error or panic keeps the old generation's slot mapping intact.
struct SlotRollback {
    previous: usize,
    restore: fn(usize),
    active: bool,
}

impl SlotRollback {
    fn new(previous: usize, restore: fn(usize)) -> Self {
        Self {
            previous,
            restore,
            active: true,
        }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for SlotRollback {
    fn drop(&mut self) {
        if self.active {
            (self.restore)(self.previous);
        }
    }
}

/// Validate every action slot before the first write, then store the plan. A
/// bad plan leaves all action slots unchanged.
fn write_hot_action_slots(actions: &[(usize, usize)]) -> Result<(), String> {
    if let Some((index, _)) = actions
        .iter()
        .find(|(index, _)| *index >= HOT_ACTION_SLOT_COUNT)
    {
        return Err(format!("hot action slot {index} is out of range"));
    }
    for &(index, address) in actions {
        HOT_ACTION_SLOTS[index].store(address, Ordering::Release);
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
enum HotPayloadKind {
    Actions { action_count: usize },
    Routes,
}

#[derive(Debug)]
struct HotPayload {
    kind: HotPayloadKind,
    action_count: usize,
    scaffold: Vec<u8>,
    action_objects: Vec<Vec<u8>>,
    route_objects: Vec<Vec<u8>>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct HotPatchPlan {
    route: Option<usize>,
    actions: Vec<(usize, usize)>,
}

/// Resolve every symbol a hot payload needs before any slot is written. A
/// failure leaves the host's slot tables unchanged.
fn plan_hot_patch(
    kind: &HotPayloadKind,
    action_count: usize,
    has_action_image: bool,
    actions_installed: bool,
    route_symbol: impl FnOnce() -> Option<usize>,
    mut action_symbol: impl FnMut(usize) -> Option<usize>,
) -> Result<HotPatchPlan, String> {
    let mut plan = HotPatchPlan::default();
    if matches!(kind, HotPayloadKind::Routes) {
        plan.route = Some(route_symbol().ok_or("hot image is missing __iron_hot_routes")?);
    }
    if has_action_image {
        if action_count > HOT_ACTION_SLOT_COUNT {
            return Err(format!(
                "hot payload has {action_count} actions, more than {HOT_ACTION_SLOT_COUNT} slots"
            ));
        }
        for index in 0..action_count {
            let address = action_symbol(index)
                .ok_or_else(|| format!("hot image is missing __iron_hot_action_{index}"))?;
            plan.actions.push((index, address));
        }
    } else if matches!(kind, HotPayloadKind::Actions { .. }) {
        return Err("hot payload has no action objects".to_string());
    } else if !actions_installed {
        return Err(
            "routes hot payload has no action objects and no installed action slots".to_string(),
        );
    }
    Ok(plan)
}

fn parse_hot_payload(payload: &[u8]) -> Result<HotPayload, String> {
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
    fn take_objects(
        data: &[u8],
        cursor: &mut usize,
        allow_empty: bool,
    ) -> Result<Vec<Vec<u8>>, String> {
        let count = take_u32(data, cursor)? as usize;
        if count > 64 || (!allow_empty && count == 0) {
            return Err("hot payload has an invalid object count".to_string());
        }
        let mut objects = Vec::with_capacity(count);
        for _ in 0..count {
            objects.push(take_bytes(data, cursor, 16 * 1024 * 1024)?);
        }
        Ok(objects)
    }
    if payload.len() < 8 {
        return Err("bad hot payload magic".to_string());
    }
    let magic = &payload[..8];
    let mut cursor = 8usize;
    let (kind, action_count, scaffold, action_objects, route_objects) = if magic == b"IRONHOT1" {
        let action_count = take_u32(payload, &mut cursor)? as usize;
        if action_count > HOT_ACTION_SLOT_COUNT {
            return Err("hot payload has too many actions".to_string());
        }
        let scaffold = take_bytes(payload, &mut cursor, 16 * 1024 * 1024)?;
        if scaffold.is_empty() {
            return Err("hot payload has no scaffold image".to_string());
        }
        let action_objects = take_objects(payload, &mut cursor, false)?;
        (
            HotPayloadKind::Actions { action_count },
            action_count,
            scaffold,
            action_objects,
            Vec::new(),
        )
    } else if magic == b"IRONRT01" {
        let action_count = take_u32(payload, &mut cursor)? as usize;
        if action_count > HOT_ACTION_SLOT_COUNT {
            return Err("hot payload has too many actions".to_string());
        }
        let scaffold = take_bytes(payload, &mut cursor, 16 * 1024 * 1024)?;
        if scaffold.is_empty() {
            return Err("hot payload has no scaffold image".to_string());
        }
        let action_objects = take_objects(payload, &mut cursor, true)?;
        let route_objects = take_objects(payload, &mut cursor, false)?;
        (
            HotPayloadKind::Routes,
            action_count,
            scaffold,
            action_objects,
            route_objects,
        )
    } else {
        return Err("bad hot payload magic".to_string());
    };
    if cursor != payload.len() {
        return Err("hot payload has trailing bytes".to_string());
    }
    Ok(HotPayload {
        kind,
        action_count,
        scaffold,
        action_objects,
        route_objects,
    })
}

struct Generation {
    app: Box<Application>,
}

/// The scaffold DLL is built once per host and every hot payload carries the
/// same bytes. Keep the first mapped image alive and reuse it, so a hot reload
/// maps only its small action and route objects. The library itself stays in
/// `Host.libraries` for the host lifetime, so cached function pointers remain
/// valid even if a later payload carries different scaffold bytes.
struct HotScaffold {
    bytes: Vec<u8>,
    build_ptr: usize,
    prepare_ptr: Option<usize>,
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
    hot_scaffold: Mutex<Option<HotScaffold>>,
    /// Hot images stay mapped for the same reason as plugins. The module
    /// tables registered with `RtlAddFunctionTable` point into these images.
    hot_images: Mutex<Vec<usize>>,
    /// True only after a hot payload wrote an action image into the slots.
    action_slots_installed: AtomicBool,
}

impl Host {
    fn new() -> Host {
        Host {
            current: RwLock::new(None),
            services: Mutex::new(None),
            activate_lock: tokio::sync::Mutex::new(()),
            generation: AtomicUsize::new(0),
            libraries: Mutex::new(Vec::new()),
            hot_scaffold: Mutex::new(None),
            hot_images: Mutex::new(Vec::new()),
            action_slots_installed: AtomicBool::new(false),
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

/// Load route data text into the current generation's live route table.
///
/// No library is loaded and no router is rebuilt. The new table is validated
/// before the swap, so a bad file returns an error and the old table keeps
/// serving.
fn apply_route_data(state: &Host, body: &[u8]) -> Result<usize, String> {
    let source =
        std::str::from_utf8(body).map_err(|error| format!("route data is not UTF-8: {error}"))?;
    let current = state
        .current
        .read()
        .unwrap()
        .clone()
        .ok_or_else(|| "no generation loaded".to_string())?;
    let table = current
        .app
        .apply_routes_data(source)
        .map_err(|error| error.to_string())?;
    eprintln!("[thin-host] routes data loaded: {} route(s)", table.len());
    Ok(table.len())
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
    let (app, prepare, first_services, loader_mode, hot_patch, route_rollback) = {
        let services_guard = state.services.lock().unwrap();
        let pointer = services_guard
            .as_ref()
            .map_or(std::ptr::null(), |services| services as *const AppServices);
        let mut route_rollback: Option<SlotRollback> = None;
        let (build_ptr, prepare_ptr, loader_mode, hot_patch) = if let Some(payload) = hot_payload {
            let parsed = parse_hot_payload(&payload)?;
            let cached = {
                let cache = state.hot_scaffold.lock().unwrap();
                cache
                    .as_ref()
                    .filter(|cached| cached.bytes == parsed.scaffold)
                    .map(|cached| (cached.build_ptr, cached.prepare_ptr, "cached"))
            };
            let (build_ptr, prepare_ptr, loader_mode) = if let Some(hit) = cached {
                hit
            } else {
                let bytes = parsed.scaffold.clone();
                let library = LoadedLibrary::load(path, Some(parsed.scaffold))?;
                let mode = if library.manual {
                    "manual"
                } else {
                    "loadlibrary"
                };
                let build_ptr = match library.symbol(b"iron_thin_build\0") {
                    Ok(pointer) => pointer as usize,
                    Err(error) => {
                        state.libraries.lock().unwrap().push(library);
                        return Err(error);
                    }
                };
                let prepare_ptr = library
                    .symbol_opt(b"iron_thin_prepare\0")
                    .map(|p| p as usize);
                state.libraries.lock().unwrap().push(library);
                let mut cache = state.hot_scaffold.lock().unwrap();
                *cache = Some(HotScaffold {
                    bytes,
                    build_ptr,
                    prepare_ptr,
                });
                (build_ptr, prepare_ptr, mode)
            };
            let map = |objects: &[Vec<u8>]| -> Result<hot_mapper::HotImage, String> {
                hot_mapper::map_hot_image(objects)
            };
            let route_image = if parsed.route_objects.is_empty() {
                None
            } else {
                Some(map(&parsed.route_objects)?)
            };
            let action_image = if parsed.action_objects.is_empty() {
                None
            } else {
                Some(map(&parsed.action_objects)?)
            };
            {
                let mut hot_images = state.hot_images.lock().unwrap();
                for image in [route_image.as_ref(), action_image.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    hot_images.push(image.base() as usize);
                }
            }
            let patch = plan_hot_patch(
                &parsed.kind,
                parsed.action_count,
                action_image.is_some(),
                state.action_slots_installed.load(Ordering::Acquire),
                || {
                    route_image
                        .as_ref()
                        .and_then(|image| image.symbol("__iron_hot_routes"))
                        .map(|address| address as usize)
                },
                |index| {
                    action_image
                        .as_ref()
                        .and_then(|image| image.symbol(&format!("__iron_hot_action_{index}")))
                        .map(|address| address as usize)
                },
            )?;
            // The scaffold's iron_thin_build reads the route slot to build the
            // new generation, so the route slot switches before build. Keep the
            // previous value and restore it if build or prepare fails.
            if let Some(routes) = patch.route {
                let previous = HOT_ROUTES_SLOT.load(Ordering::Acquire);
                set_hot_routes_slot(routes);
                route_rollback = Some(SlotRollback::new(previous, set_hot_routes_slot));
            }
            (build_ptr, prepare_ptr, loader_mode, Some(patch))
        } else {
            let library = LoadedLibrary::load(path, bytes)?;
            let loader_mode = if library.manual {
                "manual"
            } else {
                "loadlibrary"
            };
            let build_ptr = match library.symbol(b"iron_thin_build\0") {
                Ok(pointer) => pointer as usize,
                Err(error) => {
                    state.libraries.lock().unwrap().push(library);
                    return Err(error);
                }
            };
            let prepare_ptr = library
                .symbol_opt(b"iron_thin_prepare\0")
                .map(|p| p as usize);
            state.libraries.lock().unwrap().push(library);
            (build_ptr, prepare_ptr, loader_mode, None)
        };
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
        (
            app,
            prepare_ptr,
            first,
            loader_mode,
            hot_patch,
            route_rollback,
        )
    };
    let load_ms = load_start.elapsed().as_secs_f64() * 1000.0;

    let prepare_start = Instant::now();
    if !skip_prepare {
        let prepare_result: Result<(), String> = if let Some(pointer) = prepare {
            let app_address = app.as_ref() as *const Application as usize;
            let prepare_fn: PrepareFn = unsafe { std::mem::transmute(pointer) };
            match std::thread::Builder::new()
                .name("iron-thin-prepare".to_string())
                .spawn(move || unsafe { prepare_fn(app_address as *const Application) })
            {
                Ok(handle) => match handle.join() {
                    Ok(0) => Ok(()),
                    Ok(code) => Err(format!("plugin prepare failed with status {code}")),
                    Err(_) => Err("plugin prepare panicked".to_string()),
                },
                Err(error) => Err(format!("could not start plugin prepare: {error}")),
            }
        } else {
            app.migrate()
                .await
                .map(|_| ())
                .map_err(|error| format!("migration failed: {error}"))
        };
        prepare_result?;
    }
    let prepare_ms = prepare_start.elapsed().as_secs_f64() * 1000.0;

    if let Some(services) = first_services {
        *state.services.lock().unwrap() = Some(services);
    }
    // The route slot is already active for the new scaffold. Switch the
    // action slots only after build and prepare succeeded, just before the
    // current-generation swap, so a failed activation leaves them untouched.
    if let Some(patch) = hot_patch {
        write_hot_action_slots(&patch.actions)?;
        if !patch.actions.is_empty() {
            state.action_slots_installed.store(true, Ordering::Release);
        }
    } else {
        state.action_slots_installed.store(false, Ordering::Release);
    }
    if let Some(mut rollback) = route_rollback {
        rollback.disarm();
    }
    let generation_number = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    swap_generation(state, app);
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

/// Publish a generation's routes into the serving application.
///
/// A route or action hot slice and a full plugin activation both carry a new
/// route table. The previous generation already has its axum router built and
/// its host-side state prepared, so swap the table into it instead of
/// replacing the whole application. The old table drops when its last request
/// finishes. The first activation stores the application itself.
fn swap_generation(state: &Host, app: Box<Application>) {
    let new_table = app.route_table();
    let mut current = state.current.write().unwrap();
    if let Some(previous) = current.as_ref() {
        previous.app.swap_route_table(new_table);
    } else {
        *current = Some(Arc::new(Generation { app }));
    }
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

fn route_data_json(result: Result<usize, String>) -> (u16, &'static str, String) {
    match result {
        Ok(routes) => (200, "OK", format!("{{\"ok\":true,\"routes\":{routes}}}")),
        Err(error) => {
            eprintln!("[thin-host] routes data rejected: {error}");
            (
                422,
                "Unprocessable Entity",
                format!("{{\"ok\":false,\"error\":\"{}\"}}", json_escape(&error)),
            )
        }
    }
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
        if method == "POST" && route == Some("/__iron_dev/activate_routes") {
            let result = apply_route_data(&state, &body);
            let (code, reason, json) = route_data_json(result);
            if respond_json(&mut stream, code, reason, &json, close)
                .await
                .is_err()
                || close
            {
                return;
            }
            continue;
        }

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
        let parsed = parse_hot_payload(&payload).unwrap();
        assert_eq!(
            parsed.kind,
            super::HotPayloadKind::Actions { action_count: 1 }
        );
        assert_eq!(parsed.action_count, 1);
        assert_eq!(parsed.scaffold, b"S");
        assert_eq!(parsed.action_objects, vec![b"O".to_vec()]);
        assert!(parsed.route_objects.is_empty());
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

    #[test]
    fn routes_payload_carries_route_and_action_objects() {
        let mut payload = b"IRONRT01".to_vec();
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.push(b'S');
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.push(b'A');
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.push(b'R');
        let parsed = parse_hot_payload(&payload).unwrap();
        assert_eq!(parsed.kind, super::HotPayloadKind::Routes);
        assert_eq!(parsed.action_count, 1);
        assert_eq!(parsed.scaffold, b"S");
        assert_eq!(parsed.action_objects, vec![b"A".to_vec()]);
        assert_eq!(parsed.route_objects, vec![b"R".to_vec()]);
        let mut no_actions = b"IRONRT01".to_vec();
        no_actions.extend_from_slice(&1u32.to_le_bytes());
        no_actions.extend_from_slice(&1u32.to_le_bytes());
        no_actions.push(b'S');
        no_actions.extend_from_slice(&0u32.to_le_bytes());
        no_actions.extend_from_slice(&1u32.to_le_bytes());
        no_actions.extend_from_slice(&1u32.to_le_bytes());
        no_actions.push(b'R');
        let parsed = parse_hot_payload(&no_actions).unwrap();
        assert_eq!(parsed.action_objects, Vec::<Vec<u8>>::new());
        assert_eq!(parsed.route_objects, vec![b"R".to_vec()]);
        let mut missing_routes = b"IRONRT01".to_vec();
        missing_routes.extend_from_slice(&0u32.to_le_bytes());
        missing_routes.extend_from_slice(&1u32.to_le_bytes());
        missing_routes.push(b'S');
        missing_routes.extend_from_slice(&0u32.to_le_bytes());
        missing_routes.extend_from_slice(&0u32.to_le_bytes());
        assert!(parse_hot_payload(&missing_routes)
            .unwrap_err()
            .contains("invalid object count"));
    }

    #[test]
    fn hot_patch_plan_validates_all_symbols_before_writing() {
        let resolved = super::plan_hot_patch(
            &super::HotPayloadKind::Routes,
            2,
            true,
            true,
            || Some(0x1000),
            |index| Some(0x2000 + index),
        )
        .unwrap();
        assert_eq!(resolved.route, Some(0x1000));
        assert_eq!(resolved.actions, vec![(0, 0x2000), (1, 0x2001)]);
        let missing = super::plan_hot_patch(
            &super::HotPayloadKind::Routes,
            2,
            true,
            true,
            || Some(0x1000),
            |index| (index == 0).then_some(0x2000),
        );
        assert!(missing.unwrap_err().contains("__iron_hot_action_1"));
        let no_actions = super::plan_hot_patch(
            &super::HotPayloadKind::Actions { action_count: 1 },
            1,
            false,
            false,
            || None,
            |_| Some(1),
        );
        assert!(no_actions.unwrap_err().contains("no action objects"));
        let route_only = super::plan_hot_patch(
            &super::HotPayloadKind::Routes,
            1,
            false,
            true,
            || Some(0x1000),
            |_| Some(1),
        )
        .unwrap();
        assert_eq!(route_only.route, Some(0x1000));
        assert!(route_only.actions.is_empty());
        let route_without_installed_slots = super::plan_hot_patch(
            &super::HotPayloadKind::Routes,
            1,
            false,
            false,
            || Some(0x1000),
            |_| Some(1),
        );
        assert!(route_without_installed_slots
            .unwrap_err()
            .contains("no installed action slots"));
        let too_many = super::plan_hot_patch(
            &super::HotPayloadKind::Actions {
                action_count: super::HOT_ACTION_SLOT_COUNT + 1,
            },
            super::HOT_ACTION_SLOT_COUNT + 1,
            true,
            true,
            || None,
            |_| Some(1),
        );
        assert!(too_many.unwrap_err().contains("more than"));
    }

    #[test]
    fn hot_slots_start_empty_and_store_addresses() {
        assert_eq!(super::__iron_hot_routes_slot(), 0);
        super::set_hot_routes_slot(0x1234);
        assert_eq!(super::__iron_hot_routes_slot(), 0x1234);
        super::set_hot_routes_slot(0);
        assert_eq!(super::__iron_hot_slot(super::HOT_ACTION_SLOT_COUNT), 0);
        super::write_hot_action_slots(&[(7, 0x5678)]).unwrap();
        assert_eq!(super::__iron_hot_slot(7), 0x5678);
        super::write_hot_action_slots(&[(7, 0)]).unwrap();
    }

    #[test]
    fn hot_action_slot_plan_does_not_partially_write_on_invalid_index() {
        super::write_hot_action_slots(&[(5, 0x11)]).unwrap();
        let error =
            super::write_hot_action_slots(&[(5, 0x22), (super::HOT_ACTION_SLOT_COUNT, 0x33)])
                .unwrap_err();
        assert!(error.contains("out of range"));
        assert_eq!(super::__iron_hot_slot(5), 0x11);
        super::write_hot_action_slots(&[(5, 0x22), (6, 0x23)]).unwrap();
        assert_eq!(super::__iron_hot_slot(5), 0x22);
        assert_eq!(super::__iron_hot_slot(6), 0x23);
        super::write_hot_action_slots(&[(5, 0), (6, 0)]).unwrap();
    }

    static TEST_ROLLBACK_SLOT: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    fn set_test_rollback_slot(value: usize) {
        TEST_ROLLBACK_SLOT.store(value, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn a_generation_swap_replaces_the_route_table_and_keeps_the_application() {
        use iron::{Application, Method, Request};
        use std::sync::Arc;

        let state = super::Host::new();
        let first = Box::new(Application::new("swap-host"));
        let mut old_router = iron::router::Router::new();
        old_router.redirect("/old", "/gone");
        let old_handler = old_router.handler("__redirect:/old").expect("handler");
        let old_alive = Arc::downgrade(&old_handler);
        drop(old_handler);
        first.swap_route_table(old_router.table());
        drop(old_router);
        super::swap_generation(&state, first);

        let mut second = Box::new(Application::new("swap-host"));
        second.redirect("/new", "/target");
        // Build the first application's router on the old table before the
        // generation change, as the dev host does for a live request.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let old_response = runtime.block_on(async {
            let current = state.current.read().unwrap().clone().expect("generation");
            current.app.call(Request::new(Method::Get, "/old")).await
        });
        assert_eq!(old_response.status.code(), 302);
        assert!(old_alive.upgrade().is_some(), "the old table is live");

        super::swap_generation(&state, second);
        assert!(
            old_alive.upgrade().is_none(),
            "the old route table must drop after the swap"
        );
        let new_response = runtime.block_on(async {
            let current = state.current.read().unwrap().clone().expect("generation");
            current.app.call(Request::new(Method::Get, "/new")).await
        });
        assert_eq!(new_response.status.code(), 302);
        let missing = runtime.block_on(async {
            let current = state.current.read().unwrap().clone().expect("generation");
            current.app.call(Request::new(Method::Get, "/old")).await
        });
        assert_eq!(missing.status.code(), 404);
    }

    #[test]
    fn route_data_swaps_the_live_table_and_rejects_a_bad_file() {
        use iron::{Application, Method, Request};

        let state = super::Host::new();
        let first = Box::new(Application::new("route-data-host"));
        first
            .apply_routes_data("redirect /old /target\n")
            .expect("initial routes");
        super::swap_generation(&state, first);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let old_response = runtime.block_on(async {
            let current = state.current.read().unwrap().clone().expect("generation");
            current.app.call(Request::new(Method::Get, "/old")).await
        });
        assert_eq!(old_response.status.code(), 302);

        let applied = super::apply_route_data(&state, b"redirect /new /target\n")
            .expect("the new route data loads");
        assert_eq!(applied, 1);
        let new_response = runtime.block_on(async {
            let current = state.current.read().unwrap().clone().expect("generation");
            current.app.call(Request::new(Method::Get, "/new")).await
        });
        assert_eq!(new_response.status.code(), 302);
        let dropped = runtime.block_on(async {
            let current = state.current.read().unwrap().clone().expect("generation");
            current.app.call(Request::new(Method::Get, "/old")).await
        });
        assert_eq!(dropped.status.code(), 404);

        // A bad route file is rejected without replacing the live table or
        // taking the app down.
        let rejected = super::apply_route_data(&state, b"redirect /broken\n");
        assert!(rejected.is_err(), "a malformed route file must be rejected");
        let still_serving = runtime.block_on(async {
            let current = state.current.read().unwrap().clone().expect("generation");
            current.app.call(Request::new(Method::Get, "/new")).await
        });
        assert_eq!(still_serving.status.code(), 302);
        let still_missing = runtime.block_on(async {
            let current = state.current.read().unwrap().clone().expect("generation");
            current.app.call(Request::new(Method::Get, "/broken")).await
        });
        assert_eq!(still_missing.status.code(), 404);
    }

    #[test]
    fn slot_rollback_restores_previous_value_until_disarmed() {
        TEST_ROLLBACK_SLOT.store(0, std::sync::atomic::Ordering::SeqCst);
        {
            let _rollback = super::SlotRollback::new(0x11, set_test_rollback_slot);
            assert_eq!(
                TEST_ROLLBACK_SLOT.load(std::sync::atomic::Ordering::SeqCst),
                0
            );
        }
        assert_eq!(
            TEST_ROLLBACK_SLOT.load(std::sync::atomic::Ordering::SeqCst),
            0x11
        );
        TEST_ROLLBACK_SLOT.store(0, std::sync::atomic::Ordering::SeqCst);
        let mut rollback = super::SlotRollback::new(0x22, set_test_rollback_slot);
        rollback.disarm();
        drop(rollback);
        assert_eq!(
            TEST_ROLLBACK_SLOT.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }
}
