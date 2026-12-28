//! The macro is part of the public contract, so it is invoked from a separate
//! test crate rather than only testing the hand-written fixture.

use std::ffi::c_void;

use bytes::Bytes;
use hotreload::guest::STATUS_OK;
use hotreload::protocol::{self, StreamEvent, StreamReader};
use hotreload::{Request, Response};

fn app(request: Request) -> Response {
    Response::text(200, format!("{} {}", request.method, request.uri))
}

hotreload::export_handler!(app);

hotreload::export_manifest!(hotreload::WorkerManifest {
    schema_version: hotreload::MANIFEST_SCHEMA_VERSION,
    routes: vec![
        hotreload::ManifestRoute::new("get", "/"),
        hotreload::ManifestRoute::new("GET", "/stream"),
    ],
    health: Some(hotreload::ManifestHealth::get("/")),
    migrations: vec!["0001_init".to_string()],
    capabilities: hotreload::ManifestCapabilities {
        stream: true,
        ..Default::default()
    },
});

struct Collected {
    reader: StreamReader,
    events: Vec<StreamEvent>,
}

unsafe extern "C" fn collect(context: *mut c_void, bytes: *const u8, len: usize) -> i32 {
    let collected = unsafe { &mut *context.cast::<Collected>() };
    let bytes = unsafe { std::slice::from_raw_parts(bytes, len) };
    match collected.reader.push(bytes) {
        Ok(event) => {
            collected.events.push(event);
            0
        }
        Err(_) => -1,
    }
}

#[test]
fn the_exported_manifest_macro_publishes_versioned_json() {
    // SAFETY: the manifest export returns an owned buffer; the host frees it
    // once after copying the bytes.
    let buffer = hot_reload_manifest();
    assert_eq!(buffer.status(), hotreload::guest::STATUS_OK);
    let bytes = unsafe { buffer.bytes() };
    let manifest = hotreload::WorkerManifest::parse_json(bytes).expect("manifest is valid");
    assert_eq!(manifest.schema_version, hotreload::MANIFEST_SCHEMA_VERSION);
    assert_eq!(manifest.routes.len(), 2);
    assert_eq!(
        manifest.routes[0].method, "GET",
        "validator normalizes methods"
    );
    assert_eq!(manifest.health.as_ref().unwrap().path, "/");
    assert_eq!(manifest.migrations, ["0001_init"]);
    assert!(manifest.capabilities.stream);
    // SAFETY: the buffer came from this export and is freed once.
    unsafe { hot_reload_free(buffer) };
}

#[test]
fn the_exported_macro_streams_a_real_request() {
    let bytes = protocol::encode_request(&Request::new("GET", "/stream")).unwrap();
    let mut collected = Collected {
        reader: StreamReader::default(),
        events: Vec::new(),
    };
    // SAFETY: the bytes and the context live for the call; the context is the
    // matching `Collected` value the callback expects.
    let status = unsafe {
        hot_reload_dispatch_stream(
            bytes.as_ptr(),
            bytes.len(),
            Some(collect),
            (&mut collected as *mut Collected).cast::<c_void>(),
        )
    };
    assert_eq!(status, STATUS_OK);
    assert_eq!(collected.events.len(), 2);
    assert!(matches!(
        &collected.events[0],
        StreamEvent::Head(head) if head.status == 200
    ));
    assert_eq!(
        collected.events[1],
        StreamEvent::Body(Bytes::from_static(b"GET /stream"))
    );
}

#[test]
fn a_null_stream_emit_is_refused_before_the_handler_runs() {
    let bytes = protocol::encode_request(&Request::new("GET", "/stream")).unwrap();
    // SAFETY: the bytes are readable. A null callback is exactly the invalid
    // input this guard exists for, so the handler must not run.
    let status = unsafe {
        hot_reload_dispatch_stream(bytes.as_ptr(), bytes.len(), None, std::ptr::null_mut())
    };
    assert_eq!(status, hotreload::guest::STATUS_BAD_REQUEST);
}

#[test]
fn the_exported_macro_dispatches_a_real_request() {
    let bytes = protocol::encode_request(&Request::new("GET", "/macro")).unwrap();
    // SAFETY: the request points at readable bytes for the call; this is the
    // same contract the host loader uses.
    let buffer = unsafe { hot_reload_dispatch(bytes.as_ptr(), bytes.len()) };
    assert_eq!(buffer.status(), hotreload::guest::STATUS_OK);
    let response =
        protocol::decode_response(unsafe { buffer.bytes() }).expect("macro response is valid");
    assert_eq!(response.status, 200);
    assert_eq!(&response.body[..], b"GET /macro");
    // SAFETY: the buffer came from this dispatch and is freed once.
    unsafe { hot_reload_free(buffer) };
}
