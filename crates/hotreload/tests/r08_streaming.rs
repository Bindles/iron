//! Integration tests for R08 streamed request bodies, WebSocket sessions,
//! dropped-client closure and drain-timeout release.

#![cfg(feature = "loader")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use hotreload::protocol::StreamEvent;
use hotreload::{
    CancellationToken, DrainAction, DrainTracker, Reloader, Request, WebSocketBus, WebSocketFrame,
};

struct Temp(PathBuf);

impl Temp {
    fn new(label: &str) -> Temp {
        let root = std::env::temp_dir().join(format!(
            "hotreload-r08-{}-{label}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).unwrap();
        Temp(root)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn compile_guest(temp: &Temp) -> PathBuf {
    let source = temp.0.join("guest.rs");
    let output = temp
        .0
        .join(format!("guest{}", std::env::consts::DLL_SUFFIX));
    let source_text = format!(
        r##"
#[repr(C)]
pub struct Buffer {{
    ptr: *mut u8,
    len: usize,
    cap: usize,
    status: i32,
}}

type EmitFn = unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize) -> i32;
type CancelFn = unsafe extern "C" fn(*mut std::ffi::c_void) -> i32;
type ReadFn = unsafe extern "C" fn(*mut std::ffi::c_void, *mut u8, usize) -> i32;
type WsSendFn = unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize) -> i32;
type WsRecvFn = unsafe extern "C" fn(*mut std::ffi::c_void, *mut u8, usize) -> i32;

#[no_mangle]
pub extern "C" fn hot_reload_abi() -> u64 {{
    {}
}}

#[no_mangle]
pub extern "C" fn hot_reload_protocol() -> u32 {{
    3
}}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(_request: *const u8, _len: usize) -> Buffer {{
    let mut bytes = br#"{{"status":200,"headers":[],"body":"aGk="}}"#.to_vec();
    let ptr = bytes.as_mut_ptr();
    let len = bytes.len();
    let cap = bytes.capacity();
    std::mem::forget(bytes);
    Buffer {{ ptr, len, cap, status: 0 }}
}}

#[no_mangle]
pub unsafe extern "C" fn hot_reload_free(buffer: Buffer) {{
    if !buffer.ptr.is_null() {{
        let _ = Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap);
    }}
}}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch_stream_cancel(
    _request: *const u8,
    _len: usize,
    emit: Option<EmitFn>,
    context: *mut std::ffi::c_void,
    cancel: Option<CancelFn>,
    cancel_context: *mut std::ffi::c_void,
) -> i32 {{
    let Some(emit) = emit else {{ return 3; }};
    let head = b"\0{{\"status\":200,\"headers\":[],\"body\":\"\"}}";
    if unsafe {{ emit(context, head.as_ptr(), head.len()) }} != 0 {{
        return 4;
    }}
    loop {{
        if let Some(cancel) = cancel {{
            if unsafe {{ cancel(cancel_context) }} != 0 {{
                return 0;
            }}
        }}
        std::thread::sleep(std::time::Duration::from_millis(2));
    }}
}}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch_v3(
    _request: *const u8,
    _len: usize,
    emit: Option<EmitFn>,
    emit_context: *mut std::ffi::c_void,
    read: Option<ReadFn>,
    read_context: *mut std::ffi::c_void,
    cancel: Option<CancelFn>,
    cancel_context: *mut std::ffi::c_void,
) -> i32 {{
    let Some(emit) = emit else {{ return 3; }};
    let Some(read) = read else {{ return 3; }};
    let head = b"\0{{\"status\":200,\"headers\":[],\"body\":\"\"}}";
    if unsafe {{ emit(emit_context, head.as_ptr(), head.len()) }} != 0 {{
        return 5;
    }}
    let mut buffer = vec![0_u8; 65536];
    loop {{
        if let Some(cancel) = cancel {{
            if unsafe {{ cancel(cancel_context) }} != 0 {{
                return 5;
            }}
        }}
        let count = unsafe {{ read(read_context, buffer.as_mut_ptr(), buffer.len()) }};
        if count < 0 {{
            return 5;
        }}
        if count == 0 {{
            return 0;
        }}
        let mut frame = vec![1_u8];
        frame.extend_from_slice(&buffer[..count as usize]);
        if unsafe {{ emit(emit_context, frame.as_ptr(), frame.len()) }} != 0 {{
            return 5;
        }}
    }}
}}

#[no_mangle]
pub extern "C" fn hot_reload_websocket(
    _request: *const u8,
    _len: usize,
    send: Option<WsSendFn>,
    send_context: *mut std::ffi::c_void,
    recv: Option<WsRecvFn>,
    recv_context: *mut std::ffi::c_void,
    cancel: Option<CancelFn>,
    cancel_context: *mut std::ffi::c_void,
) -> i32 {{
    let Some(send) = send else {{ return 3; }};
    let Some(recv) = recv else {{ return 3; }};
    let mut buffer = vec![0_u8; 4096];
    loop {{
        if let Some(cancel) = cancel {{
            if unsafe {{ cancel(cancel_context) }} != 0 {{
                return 0;
            }}
        }}
        let count = unsafe {{ recv(recv_context, buffer.as_mut_ptr(), buffer.len()) }};
        if count < 0 {{
            return 4;
        }}
        if count == 0 {{
            std::thread::sleep(std::time::Duration::from_millis(1));
            continue;
        }}
        let slice = &buffer[..count as usize];
        if unsafe {{ send(send_context, slice.as_ptr(), slice.len()) }} != 0 {{
            return 4;
        }}
        let text = std::str::from_utf8(slice).unwrap_or("");
        if text.contains("\"opcode\":8") {{
            return 0;
        }}
    }}
}}
"##,
        hotreload::ABI_FINGERPRINT
    );
    std::fs::write(&source, source_text).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .arg("--edition=2021")
        .arg("--crate-type=cdylib")
        .arg("--crate-name=hotreload_r08_guest")
        .arg("-o")
        .arg(&output)
        .arg(&source)
        .status()
        .expect("rustc is available");
    assert!(status.success(), "fixture guest failed to compile");
    output
}

fn open_guest(label: &str) -> (Temp, Arc<Reloader>) {
    let temp = Temp::new(label);
    let library = compile_guest(&temp);
    let reloader = Arc::new(Reloader::open(&library).expect("open"));
    (temp, reloader)
}

#[test]
fn streamed_request_body_arrives_in_bounded_chunks() {
    let (_temp, reloader) = open_guest("body");
    let generation = reloader.current();
    assert!(generation.supports_request_streaming());
    assert!(generation.supports_cancellation());

    let body: Vec<u8> = (0..150_000).map(|index| (index % 251) as u8).collect();
    let mut head = false;
    let mut echoed = Vec::new();
    reloader
        .dispatch_stream_body(
            Request::new("POST", "/echo"),
            &body,
            CancellationToken::new(),
            |event| {
                match event {
                    StreamEvent::Head(_) => head = true,
                    StreamEvent::Body(chunk) => {
                        assert!(chunk.len() <= hotreload::protocol::MAX_STREAM_CHUNK);
                        echoed.extend_from_slice(&chunk);
                    }
                    StreamEvent::Error(_) => {}
                }
                true
            },
        )
        .expect("streamed body call succeeds");
    assert!(head, "the response head arrived");
    assert_eq!(
        echoed, body,
        "every streamed request body byte was echoed back"
    );
    assert_eq!(reloader.in_flight(), 0);
}

#[test]
fn full_duplex_websocket_exchange_and_close_handshake() {
    let (_temp, reloader) = open_guest("ws");
    assert!(reloader.current().supports_websocket());
    let bus = WebSocketBus::new();
    let token = CancellationToken::new();
    let (frames_tx, frames_rx) = std::sync::mpsc::channel();
    let worker_reloader = Arc::clone(&reloader);
    let worker_token = token.clone();
    let worker_bus = bus.clone();
    let session = std::thread::spawn(move || {
        worker_reloader.run_websocket(
            Request::new("GET", "/ws"),
            worker_token,
            &worker_bus,
            move |frame| frames_tx.send(frame).is_ok(),
        )
    });

    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while reloader.in_flight() == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "websocket did not start"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    bus.send(WebSocketFrame::text("hello"));
    let first = frames_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("text echo");
    assert_eq!(first, WebSocketFrame::text("hello"));

    bus.send(WebSocketFrame::binary(vec![1, 2, 3, 4]));
    let second = frames_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("binary echo");
    assert_eq!(second, WebSocketFrame::binary(vec![1, 2, 3, 4]));

    bus.send(WebSocketFrame::ping(vec![9]));
    let third = frames_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("ping echo");
    assert_eq!(third, WebSocketFrame::ping(vec![9]));

    bus.send(WebSocketFrame::close());
    let close = frames_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("close echo");
    assert_eq!(close, WebSocketFrame::close());

    session
        .join()
        .expect("session thread finished")
        .expect("session closes cleanly");
    assert_eq!(reloader.in_flight(), 0, "socket pin released on close");
    assert_eq!(bus.pending(), 0);
}

#[test]
fn dropped_client_and_drain_timeout_release_the_pin() {
    let (_temp, reloader) = open_guest("drop");
    let events = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = Arc::clone(&events);
    let result = reloader.dispatch_stream_body(
        Request::new("POST", "/echo"),
        b"payload",
        CancellationToken::new(),
        move |event| {
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            !matches!(event, StreamEvent::Head(_))
        },
    );
    assert!(matches!(result, Err(hotreload::HandleError::Guest(5))));
    assert_eq!(
        events.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "client stopped at the head"
    );
    assert_eq!(reloader.in_flight(), 0, "dropped client released the pin");

    let token = CancellationToken::new();
    let worker_token = token.clone();
    let worker_reloader = Arc::clone(&reloader);
    let call = std::thread::spawn(move || {
        worker_reloader
            .dispatch_stream_cancel(Request::new("GET", "/stream"), worker_token, |_| true)
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while reloader.in_flight() == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "drain test stream did not start"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut drain = DrainTracker::new(10, 100);
    assert_eq!(drain.check(0, reloader.in_flight()), DrainAction::Continue);
    assert_eq!(drain.check(100, reloader.in_flight()), DrainAction::Kill);
    token.cancel();
    let result = call.join().expect("drain call finished");
    assert!(matches!(result, Err(hotreload::HandleError::Cancelled)));
    assert_eq!(
        reloader.in_flight(),
        0,
        "drain timeout/cancel released the pin"
    );
    assert_eq!(drain.check(200, reloader.in_flight()), DrainAction::Clear);
}
