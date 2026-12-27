//! The worker side of the generation ABI.
//!
//! A worker crate exports one synchronous handler with the `export_handler!` macro.
//! The macro emits the required `extern "C"` functions and the v2 stream
//! call a host looks for:
//!
//! | Symbol | Purpose |
//! |---|---|
//! | `hot_reload_abi` | the worker's [`ABI_FINGERPRINT`](crate::ABI_FINGERPRINT) |
//! | `hot_reload_protocol` | [`PROTOCOL_VERSION`](crate::protocol::PROTOCOL_VERSION) |
//! | `hot_reload_dispatch` | decode a request, call the handler, encode a buffered response |
//! | `hot_reload_dispatch_stream` | decode a request, emit a head and body chunks |
//! | `hot_reload_free` | release the response buffer in the worker's allocator |
//!
//! The handler is synchronous because a C ABI has no way to await. Async
//! frameworks bridge to it: [`hotreload-axum`](https://docs.rs/hotreload-axum)
//! exports an Axum router through a current-thread Tokio runtime inside the
//! worker. A framework integration can do the same with its own runtime.
//!
//! Panics are caught at the boundary and become a failed response. A panic
//! that escapes an `extern "C"` function would abort the process, so both the
//! lazily constructed handler and the handler call are inside `catch_unwind`.
//!
//! Worker crates must build as a dynamic library:
//!
//! ```toml
//! [lib]
//! crate-type = ["cdylib"]
//! ```
//!
//! and depend on this crate without the host-only loader:
//!
//! ```toml
//! hotreload = { version = "0.1", default-features = false }
//! ```

use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::slice;

#[cfg(test)]
use bytes::Bytes;

use crate::protocol::{self, Request, Response, StreamEvent, StreamReader, MAX_STREAM_CHUNK};

/// A decoded request handler owned by the worker.
///
/// It must be `Send + Sync`: a host may have several requests in flight on the
/// same generation, and the old generation stays alive until all of them finish.
pub type Handler = Box<dyn Fn(Request) -> Response + Send + Sync>;

/// The host callback a streaming worker calls for each frame.
///
/// It returns zero when the host accepted the frame. A non-zero result means
/// the receiver is gone; the worker must stop. The callback must not unwind
/// across this C boundary.
pub type EmitFn = unsafe extern "C" fn(context: *mut c_void, bytes: *const u8, len: usize) -> i32;

/// A worker handler that emits its own response head and body chunks.
///
/// It returns a [`STATUS_OK`] value, or a protocol failure. The sink owns the
/// frame order: [`StreamSink::head`] must succeed before any chunk.
pub type StreamHandler = Box<dyn Fn(Request, &mut StreamSink) -> i32 + Send + Sync>;

/// The worker side of one streamed response.
///
/// A sink writes a JSON head once, then raw body chunks. It never buffers the
/// whole body. When the host's bounded channel is full the callback blocks; a
/// closed host returns a non-zero value and the worker stops.
pub struct StreamSink {
    emit: EmitFn,
    context: *mut c_void,
    head_sent: bool,
    closed: bool,
}

impl StreamSink {
    fn new(emit: EmitFn, context: *mut c_void) -> StreamSink {
        StreamSink {
            emit,
            context,
            head_sent: false,
            closed: false,
        }
    }

    /// Send the status and headers. Returns false for an invalid head or a
    /// closed host.
    pub fn head(&mut self, response: &Response) -> bool {
        if self.closed || self.head_sent {
            return false;
        }
        let Ok(frame) = protocol::encode_stream_head(response) else {
            return false;
        };
        if !self.send(&frame) {
            return false;
        }
        self.head_sent = true;
        true
    }

    /// Send one body chunk. A chunk larger than [`MAX_STREAM_CHUNK`] is split.
    /// Returns false when the head is missing or the host closed the stream.
    pub fn chunk(&mut self, bytes: &[u8]) -> bool {
        if self.closed || !self.head_sent {
            return false;
        }
        if bytes.is_empty() {
            return true;
        }
        for chunk in bytes.chunks(MAX_STREAM_CHUNK) {
            let Ok(frame) = protocol::encode_stream_body(chunk) else {
                return false;
            };
            if !self.send(&frame) {
                return false;
            }
        }
        true
    }

    /// Whether the host accepted a head.
    pub fn has_head(&self) -> bool {
        self.head_sent
    }

    /// Whether the host closed the stream or a frame could not be sent.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    fn send(&mut self, frame: &[u8]) -> bool {
        // SAFETY: the host supplied this callback and context for the duration
        // of the dispatch call. The frame lives for the call.
        let result = unsafe { (self.emit)(self.context, frame.as_ptr(), frame.len()) };
        if result == 0 {
            true
        } else {
            self.closed = true;
            false
        }
    }
}

/// The response returned across the C boundary.
///
/// The pointer, length and capacity belong to the worker's allocator. A host
/// must copy the bytes and then call the worker's `hot_reload_free`; it must
/// never free them with its own allocator. That is why the ABI carries a free
/// function instead of returning an owned Rust `Vec`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Buffer {
    ptr: *mut u8,
    len: usize,
    cap: usize,
    status: i32,
}

/// Build a JSON manifest buffer for an optional `hot_reload_manifest` export.
#[must_use]
pub fn manifest_buffer(manifest: &crate::manifest::WorkerManifest) -> Buffer {
    Buffer::from_vec(manifest.to_json_bytes())
}

/// Build a manifest buffer from hand-written JSON. The host validates it on
/// load, so a malformed block becomes a named load error, not a crash.
#[must_use]
pub fn manifest_json_buffer(json: &str) -> Buffer {
    Buffer::from_vec(json.as_bytes().to_vec())
}

/// Build a route-listing buffer for an optional `hot_reload_routes` export.
///
/// Pass one route per entry, such as `"/"` or `"GET /users"`. The host reads
/// the listing once after the optional warm hook and records a sorted,
/// unique fingerprint.
#[must_use]
pub fn routes_buffer(routes: &[&str]) -> Buffer {
    Buffer::from_vec(routes.join("\n").into_bytes())
}

impl Buffer {
    /// A response with no body for a non-zero failure status.
    pub fn empty(status: i32) -> Buffer {
        Buffer {
            ptr: std::ptr::null_mut(),
            len: 0,
            cap: 0,
            status,
        }
    }

    fn from_vec(mut bytes: Vec<u8>) -> Buffer {
        let ptr = bytes.as_mut_ptr();
        let len = bytes.len();
        let cap = bytes.capacity();
        std::mem::forget(bytes);
        Buffer {
            ptr,
            len,
            cap,
            status: STATUS_OK,
        }
    }

    /// The dispatch status: zero means the payload is a response.
    pub fn status(self) -> i32 {
        self.status
    }

    /// The payload bytes, without taking ownership.
    ///
    /// # Safety
    ///
    /// The buffer must have come from this worker's `hot_reload_dispatch`, and
    /// must not have been freed yet.
    pub unsafe fn bytes(&self) -> &[u8] {
        if self.ptr.is_null() || self.len == 0 {
            &[]
        } else {
            // The allocation belongs to the worker and remains live until the
            // host calls `hot_reload_free`.
            unsafe { slice::from_raw_parts(self.ptr, self.len) }
        }
    }

    /// Reclaim the allocation. Called only by the worker's free function.
    ///
    /// # Safety
    ///
    /// `self` must be exactly the value returned by `from_vec`; it must not be
    /// used after this call.
    pub(crate) unsafe fn into_vec(self) -> Vec<u8> {
        if self.ptr.is_null() {
            Vec::new()
        } else {
            unsafe { Vec::from_raw_parts(self.ptr, self.len, self.cap) }
        }
    }

    /// The parts a host needs for a defensive length check.
    pub(crate) fn parts(self) -> (*mut u8, usize) {
        (self.ptr, self.len)
    }
}

/// Dispatch succeeded; the bytes are a serialized [`Response`].
pub const STATUS_OK: i32 = 0;
/// The request bytes were not a valid protocol request.
pub const STATUS_BAD_REQUEST: i32 = 1;
/// The handler panicked.
pub const STATUS_PANIC: i32 = 2;
/// The handler returned a response that could not be encoded.
pub const STATUS_BAD_RESPONSE: i32 = 3;
/// The host closed the stream, or a frame could not be sent.
pub const STATUS_STREAM_CLOSED: i32 = 4;

/// Decode, call and encode one request.
///
/// The exported macro calls this with a process-wide handler. It is public so
/// a framework integration can build its own exports without the macro.
///
/// # Safety
///
/// `request` must point to `len` readable bytes for the duration of the call.
/// A null pointer is allowed only when `len` is zero.
pub unsafe fn dispatch(handler: &Handler, request: *const u8, len: usize) -> Buffer {
    // SAFETY: the closure returns the caller's handler and the pointer/length
    // contract is passed through unchanged.
    unsafe { dispatch_lazy(|| handler, request, len) }
}

/// Decode, construct the handler and dispatch one request.
///
/// This is the form the exported macros use. The initializer is evaluated
/// inside the panic boundary, so a router that panics while being built becomes
/// [`STATUS_PANIC`] instead of unwinding across `extern "C"`.
///
/// # Safety
///
/// `request` must point to `len` readable bytes for the duration of the call.
/// A null pointer is allowed only when `len` is zero. The initializer must
/// return a handler that remains valid for the call.
pub unsafe fn dispatch_lazy<'a, F>(make_handler: F, request: *const u8, len: usize) -> Buffer
where
    F: FnOnce() -> &'a Handler,
{
    if request.is_null() && len != 0 {
        return Buffer::empty(STATUS_BAD_REQUEST);
    }
    let bytes = if len == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(request, len) }
    };
    let request = match protocol::decode_request(bytes) {
        Ok(request) => request,
        Err(_) => return Buffer::empty(STATUS_BAD_REQUEST),
    };
    let response = match catch_unwind(AssertUnwindSafe(|| {
        let handler = make_handler();
        handler(request)
    })) {
        Ok(response) => response,
        Err(_) => return Buffer::empty(STATUS_PANIC),
    };
    match protocol::encode_response(&response) {
        Ok(bytes) => Buffer::from_vec(bytes),
        Err(_) => Buffer::empty(STATUS_BAD_RESPONSE),
    }
}

/// Decode a request and run a streaming handler, sending each frame through
/// `emit`.
///
/// The handler emits a head first and then body chunks. A null `emit` or
/// request is a bad request. A handler that returns success without a head is a
/// bad response, because the host cannot build an HTTP response from chunks
/// alone.
///
/// # Safety
///
/// `request` must point to `len` readable bytes for the duration of the call.
/// A null pointer is allowed only when `len` is zero. `emit` must remain valid
/// for the call and must not unwind.
pub unsafe fn dispatch_stream_lazy<'a, F>(
    make_handler: F,
    request: *const u8,
    len: usize,
    emit: Option<EmitFn>,
    context: *mut c_void,
) -> i32
where
    F: FnOnce() -> &'a StreamHandler,
{
    let Some(emit) = emit else {
        return STATUS_BAD_REQUEST;
    };
    if request.is_null() && len != 0 {
        return STATUS_BAD_REQUEST;
    }
    let bytes = if len == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(request, len) }
    };
    let request = match protocol::decode_request(bytes) {
        Ok(request) => request,
        Err(_) => return STATUS_BAD_REQUEST,
    };
    let mut sink = StreamSink::new(emit, context);
    let status = catch_unwind(AssertUnwindSafe(|| (make_handler())(request, &mut sink)))
        .unwrap_or(STATUS_PANIC);
    if sink.is_closed() {
        STATUS_STREAM_CLOSED
    } else if status == STATUS_OK && !sink.has_head() {
        STATUS_BAD_RESPONSE
    } else {
        status
    }
}

/// Run a streaming handler with a Rust callback instead of a C function
/// pointer. This is for an adapter test or a host that already owns a Rust
/// channel.
pub fn dispatch_stream_with<F>(handler: &StreamHandler, request: Request, emit: F) -> i32
where
    F: FnMut(StreamEvent) -> bool,
{
    let mut bridge = Bridge {
        reader: StreamReader::default(),
        emit,
        failed: false,
    };
    let mut sink = StreamSink::new(
        bridge_callback::<F>,
        (&mut bridge as *mut Bridge<F>).cast::<c_void>(),
    );
    let status =
        catch_unwind(AssertUnwindSafe(|| handler(request, &mut sink))).unwrap_or(STATUS_PANIC);
    if bridge.failed {
        STATUS_BAD_RESPONSE
    } else if sink.is_closed() {
        STATUS_STREAM_CLOSED
    } else if status == STATUS_OK && !bridge.reader.saw_head() {
        STATUS_BAD_RESPONSE
    } else {
        status
    }
}

struct Bridge<F> {
    reader: StreamReader,
    emit: F,
    failed: bool,
}

unsafe extern "C" fn bridge_callback<F>(context: *mut c_void, bytes: *const u8, len: usize) -> i32
where
    F: FnMut(StreamEvent) -> bool,
{
    if context.is_null() || (bytes.is_null() && len != 0) {
        return -1;
    }
    let bridge = unsafe { &mut *context.cast::<Bridge<F>>() };
    let slice = if len == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(bytes, len) }
    };
    let event = match bridge.reader.push(slice) {
        Ok(event) => event,
        Err(_) => {
            bridge.failed = true;
            return -1;
        }
    };
    match catch_unwind(AssertUnwindSafe(|| (bridge.emit)(event))) {
        Ok(true) => 0,
        Ok(false) | Err(_) => -1,
    }
}

/// Release a buffer produced by [`dispatch`].
///
/// # Safety
///
/// `buffer` must be a value returned by [`dispatch`] that has not already been
/// freed.
pub unsafe fn free(buffer: Buffer) {
    let _ = unsafe { buffer.into_vec() };
}

/// Emit the required C symbols and the optional warm hook around a handler
/// constructor.
///
/// This is the single definition of the export surface. [`export_handler!`]
/// and `hotreload-axum::export!` both delegate here; a framework adapter does
/// not need to duplicate the symbol names or the free contract.
///
/// `hot_reload_warm` builds the handler once and returns `0`. It exists so a
/// host can pay router and runtime construction during the load, not on the
/// refresh the developer is watching. A panic becomes `1`, not an abort. The
/// optional shutdown hook is left to an adapter that owns a runtime.
#[doc(hidden)]
#[macro_export]
macro_rules! export_symbols {
    // An adapter that exports its own warm hook cannot also use the default
    // one: two `#[no_mangle]` functions with one name do not link.
    (@core_only $make_handler:expr) => {
        #[no_mangle]
        pub extern "C" fn hot_reload_abi() -> u64 {
            $crate::ABI_FINGERPRINT
        }

        #[no_mangle]
        pub extern "C" fn hot_reload_protocol() -> u32 {
            $crate::protocol::PROTOCOL_VERSION
        }

        /// # Safety
        ///
        /// `request` must point to `len` readable bytes, or be null with a
        /// zero length.
        #[no_mangle]
        pub unsafe extern "C" fn hot_reload_dispatch(
            request: *const u8,
            len: usize,
        ) -> $crate::guest::Buffer {
            // SAFETY: the host owns a readable request buffer for this call.
            unsafe { $crate::guest::dispatch_lazy($make_handler, request, len) }
        }

        /// # Safety
        ///
        /// The host must pass the exact buffer returned by
        /// `hot_reload_dispatch`, exactly once.
        #[no_mangle]
        pub unsafe extern "C" fn hot_reload_free(buffer: $crate::guest::Buffer) {
            // SAFETY: the host received this buffer from dispatch and frees it
            // once.
            unsafe { $crate::guest::free(buffer) }
        }
    };
    ($make_handler:expr) => {
        #[no_mangle]
        pub extern "C" fn hot_reload_abi() -> u64 {
            $crate::ABI_FINGERPRINT
        }

        #[no_mangle]
        pub extern "C" fn hot_reload_protocol() -> u32 {
            $crate::protocol::PROTOCOL_VERSION
        }

        /// # Safety
        ///
        /// `request` must point to `len` readable bytes, or be null with a
        /// zero length.
        #[no_mangle]
        pub unsafe extern "C" fn hot_reload_dispatch(
            request: *const u8,
            len: usize,
        ) -> $crate::guest::Buffer {
            // SAFETY: the host owns a readable request buffer for this call.
            unsafe { $crate::guest::dispatch_lazy($make_handler, request, len) }
        }

        /// # Safety
        ///
        /// The host must pass the exact buffer returned by
        /// `hot_reload_dispatch`, exactly once.
        #[no_mangle]
        pub unsafe extern "C" fn hot_reload_free(buffer: $crate::guest::Buffer) {
            // SAFETY: the host received this buffer from dispatch and frees it
            // once.
            unsafe { $crate::guest::free(buffer) }
        }

        /// Build the handler before the first request. `0` means ready.
        ///
        /// A worker that owns a runtime should export its own warm symbol, so
        /// this one is the no-runtime default. A missing symbol is legal for a
        /// hand-written worker.
        #[no_mangle]
        pub extern "C" fn hot_reload_warm() -> i32 {
            match ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| {
                let _handler = $make_handler();
            })) {
                Ok(()) => 0,
                Err(_) => 1,
            }
        }
    };
}

/// Export the optional v2 streaming symbol around a [`StreamHandler`].
///
/// A v1 host never looks for this symbol. A v2 host calls it for every request;
/// the handler sends a head and then body chunks through the bounded callback.
#[doc(hidden)]
#[macro_export]
macro_rules! export_stream_symbol {
    ($make_handler:expr) => {
        /// # Safety
        ///
        /// `request` must point to `len` readable bytes, or be null with a
        /// zero length. `emit` must stay valid for the call and must not
        /// unwind into the worker.
        #[no_mangle]
        pub unsafe extern "C" fn hot_reload_dispatch_stream(
            request: *const u8,
            len: usize,
            emit: Option<$crate::guest::EmitFn>,
            context: *mut ::std::ffi::c_void,
        ) -> i32 {
            // SAFETY: the host owns the request bytes and the callback for
            // this call.
            unsafe {
                $crate::guest::dispatch_stream_lazy($make_handler, request, len, emit, context)
            }
        }
    };
}

/// Export the four C ABI symbols and the warm hook around a synchronous
/// handler.
///
/// The expression is evaluated on the first request, or by
/// `hot_reload_warm`, not at load time. The evaluation itself is inside the
/// panic boundary: a bad route declaration becomes a failed response rather
/// than aborting the host.
///
/// ```ignore
/// use hotreload::{Request, Response};
///
/// fn app(_request: Request) -> Response {
///     Response::text(200, "hello")
/// }
///
/// hotreload::export_handler!(app);
/// ```
///
/// The worker must be built as a `cdylib`; see the [module docs](crate::guest).
#[macro_export]
macro_rules! export_handler {
    ($handler:expr) => {
        fn __hotreload_handler() -> &'static $crate::guest::Handler {
            static HANDLER: ::std::sync::OnceLock<$crate::guest::Handler> =
                ::std::sync::OnceLock::new();
            HANDLER.get_or_init(|| ::std::boxed::Box::new($handler))
        }

        fn __hotreload_stream_handler() -> &'static $crate::guest::StreamHandler {
            static HANDLER: ::std::sync::OnceLock<$crate::guest::StreamHandler> =
                ::std::sync::OnceLock::new();
            HANDLER.get_or_init(|| {
                ::std::boxed::Box::new(|request, sink| {
                    let response = __hotreload_handler()(request);
                    if !sink.head(&response.head_only()) {
                        return if sink.is_closed() {
                            $crate::guest::STATUS_STREAM_CLOSED
                        } else {
                            $crate::guest::STATUS_BAD_RESPONSE
                        };
                    }
                    if !sink.chunk(&response.body) {
                        return $crate::guest::STATUS_STREAM_CLOSED;
                    }
                    $crate::guest::STATUS_OK
                })
            })
        }

        $crate::export_symbols!(__hotreload_handler);
        $crate::export_stream_symbol!(__hotreload_stream_handler);
    };
    ($handler:expr, manifest = $manifest:expr) => {
        $crate::export_handler!($handler);
        $crate::export_manifest!($manifest);
    };
}

/// Export the optional worker manifest JSON block.
///
/// The manifest is a small versioned JSON object with `routes`, `health`,
/// `migrations` and `capabilities`; see [`crate::manifest::WorkerManifest`].
/// It can be used with any adapter, including a hand-written C or Ruby worker,
/// because it only adds the optional `hot_reload_manifest` C symbol.
///
/// ```ignore
/// use hotreload::{ManifestCapabilities, ManifestHealth, ManifestRoute, WorkerManifest};
///
/// hotreload::export_manifest!(WorkerManifest {
///     schema_version: hotreload::MANIFEST_SCHEMA_VERSION,
///     routes: vec![ManifestRoute::new("GET", "/"), ManifestRoute::new("GET", "/health")],
///     health: Some(ManifestHealth::get("/health")),
///     migrations: Vec::new(),
///     capabilities: ManifestCapabilities { stream: true, ..Default::default() },
/// });
/// ```
///
/// Use `export_manifest!(json: "...")` to publish hand-written JSON; the host
/// validates it on load and reports a named error when it is malformed.
#[macro_export]
macro_rules! export_manifest {
    (json: $json:expr) => {
        /// # Safety
        ///
        /// The host passes the returned buffer to `hot_reload_free`.
        #[no_mangle]
        pub extern "C" fn hot_reload_manifest() -> $crate::guest::Buffer {
            $crate::guest::manifest_json_buffer($json)
        }
    };
    ($json:literal) => {
        $crate::export_manifest!(json: $json);
    };
    ($manifest:expr) => {
        /// # Safety
        ///
        /// The host passes the returned buffer to `hot_reload_free`.
        #[no_mangle]
        pub extern "C" fn hot_reload_manifest() -> $crate::guest::Buffer {
            $crate::guest::manifest_buffer(&$manifest)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handler(request: Request) -> Response {
        Response::text(200, format!("{} {}", request.method, request.uri))
    }

    #[test]
    fn a_valid_request_is_dispatched_through_the_buffer() {
        let request = protocol::Request::new("GET", "/hello");
        let bytes = protocol::encode_request(&request).unwrap();
        let handler: Handler = Box::new(handler);
        let buffer = unsafe { dispatch(&handler, bytes.as_ptr(), bytes.len()) };
        assert_eq!(buffer.status(), STATUS_OK);
        let response =
            protocol::decode_response(unsafe { buffer.bytes() }).expect("response encoded");
        assert_eq!(response.status, 200);
        assert_eq!(&response.body[..], b"GET /hello");
        unsafe { free(buffer) };
    }

    #[test]
    fn malformed_inputs_and_panics_become_statuses() {
        let handler: Handler = Box::new(handler);
        let bad = b"not a request";
        let buffer = unsafe { dispatch(&handler, bad.as_ptr(), bad.len()) };
        assert_eq!(buffer.status(), STATUS_BAD_REQUEST);
        unsafe { free(buffer) };

        let panicking: Handler = Box::new(|_| panic!("handler exploded"));
        let bytes = protocol::encode_request(&Request::new("GET", "/")).unwrap();
        let buffer = unsafe { dispatch(&panicking, bytes.as_ptr(), bytes.len()) };
        assert_eq!(buffer.status(), STATUS_PANIC);
        unsafe { free(buffer) };

        let buffer = unsafe { dispatch(&handler, std::ptr::null(), 1) };
        assert_eq!(buffer.status(), STATUS_BAD_REQUEST);
        unsafe { free(buffer) };
    }

    #[test]
    fn the_c_buffer_layout_matches_the_header_size() {
        assert_eq!(
            std::mem::size_of::<Buffer>(),
            4 * std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::align_of::<Buffer>(),
            std::mem::align_of::<usize>()
        );
    }

    #[test]
    fn a_streaming_handler_emits_a_head_then_body_chunks() {
        let handler: StreamHandler = Box::new(|_request, sink| {
            let head = Response {
                status: 200,
                headers: vec![("content-type".into(), "text/event-stream".into())],
                body: Bytes::new(),
            };
            if !sink.head(&head) {
                return STATUS_STREAM_CLOSED;
            }
            if !sink.chunk(b"data: one\n\n") || !sink.chunk(b"data: two\n\n") {
                return STATUS_STREAM_CLOSED;
            }
            STATUS_OK
        });
        let mut events = Vec::new();
        let status = dispatch_stream_with(&handler, Request::new("GET", "/events"), |event| {
            events.push(event);
            true
        });
        assert_eq!(status, STATUS_OK);
        assert_eq!(events.len(), 3);
        assert!(matches!(&events[0], StreamEvent::Head(head) if head.status == 200));
        assert_eq!(
            events[1],
            StreamEvent::Body(Bytes::from_static(b"data: one\n\n"))
        );
        assert_eq!(
            events[2],
            StreamEvent::Body(Bytes::from_static(b"data: two\n\n"))
        );
    }

    #[test]
    fn a_stream_without_a_head_is_refused() {
        let handler: StreamHandler = Box::new(|_request, _sink| STATUS_OK);
        assert_eq!(
            dispatch_stream_with(&handler, Request::new("GET", "/"), |_| true),
            STATUS_BAD_RESPONSE
        );
    }

    #[test]
    fn a_closed_receiver_stops_a_stream() {
        let handler: StreamHandler = Box::new(|_request, sink| {
            let head = Response {
                status: 200,
                headers: Vec::new(),
                body: Bytes::new(),
            };
            if !sink.head(&head) {
                return STATUS_STREAM_CLOSED;
            }
            if !sink.chunk(b"one") {
                return STATUS_STREAM_CLOSED;
            }
            STATUS_OK
        });
        let status = dispatch_stream_with(&handler, Request::new("GET", "/"), |event| {
            matches!(event, StreamEvent::Head(_))
        });
        assert_eq!(status, STATUS_STREAM_CLOSED);
    }

    #[test]
    fn a_panicking_handler_initializer_becomes_a_status() {
        fn make_handler() -> &'static Handler {
            panic!("router construction exploded")
        }
        let bytes = protocol::encode_request(&Request::new("GET", "/")).unwrap();
        let buffer = unsafe { dispatch_lazy(make_handler, bytes.as_ptr(), bytes.len()) };
        assert_eq!(buffer.status(), STATUS_PANIC);
        unsafe { free(buffer) };
    }
}
