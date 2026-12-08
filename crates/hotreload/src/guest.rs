//! The worker side of the generation ABI.
//!
//! A worker crate exports one synchronous handler with [`export_handler!`].
//! The macro emits the four `extern "C"` functions a host looks for:
//!
//! | Symbol | Purpose |
//! |---|---|
//! | `hot_reload_abi` | the worker's [`ABI_FINGERPRINT`](crate::ABI_FINGERPRINT) |
//! | `hot_reload_protocol` | [`PROTOCOL_VERSION`](crate::protocol::PROTOCOL_VERSION) |
//! | `hot_reload_dispatch` | decode a request, call the handler, encode a response |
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

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::slice;

use crate::protocol::{self, Request, Response};

/// A decoded request handler owned by the worker.
///
/// It must be `Send + Sync`: a host may have several requests in flight on the
/// same generation, and the old generation stays alive until all of them finish.
pub type Handler = Box<dyn Fn(Request) -> Response + Send + Sync>;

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

/// Release a buffer produced by [`dispatch`].
///
/// # Safety
///
/// `buffer` must be a value returned by [`dispatch`] that has not already been
/// freed.
pub unsafe fn free(buffer: Buffer) {
    let _ = unsafe { buffer.into_vec() };
}

/// Emit the four C symbols around a handler constructor.
///
/// This is the single definition of the export surface. [`export_handler!`]
/// and `hotreload-axum::export!` both delegate here; a framework adapter does
/// not need to duplicate the symbol names or the free contract.
#[doc(hidden)]
#[macro_export]
macro_rules! export_symbols {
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
    };
}

/// Export the four C ABI symbols around a synchronous handler.
///
/// The expression is evaluated on the first request, not at load time. The
/// evaluation itself is inside the panic boundary: a bad route declaration
/// becomes a failed response rather than aborting the host.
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

        $crate::export_symbols!(__hotreload_handler);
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
        assert_eq!(response.body, b"GET /hello");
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
