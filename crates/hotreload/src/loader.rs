//! Loading and calling a worker generation.
//!
//! A [`Generation`] owns one loaded library. Hosts should normally use
//! [`Reloader`](crate::Reloader), which stages a link to each build and swaps
//! generations atomically; this module exposes the raw loader for hosts with
//! their own loading policy.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::fmt;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use libloading::Library;

use crate::guest::{self, Buffer, EmitFn};
use crate::manifest::{ManifestError, WorkerManifest};
use crate::protocol::{
    self, CancellationToken, CodecError, Request, Response, StreamEvent, StreamReader,
    WebSocketFrame, MAX_REQUEST_CHUNK, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION,
};
use crate::spec;

const ABI_SYMBOL: &[u8] = b"hot_reload_abi\0";
const PROTOCOL_SYMBOL: &[u8] = b"hot_reload_protocol\0";
const DISPATCH_SYMBOL: &[u8] = b"hot_reload_dispatch\0";
const STREAM_SYMBOL: &[u8] = b"hot_reload_dispatch_stream\0";
const CANCEL_STREAM_SYMBOL: &[u8] = b"hot_reload_dispatch_stream_cancel\0";
const FULL_SYMBOL: &[u8] = b"hot_reload_dispatch_v3\0";
const WEBSOCKET_SYMBOL: &[u8] = b"hot_reload_websocket\0";
const FREE_SYMBOL: &[u8] = b"hot_reload_free\0";
/// An optional manifest export. A worker that publishes JSON routes, health and
/// migrations exports it; the host validates it before the generation loads.
const MANIFEST_SYMBOL: &[u8] = b"hot_reload_manifest\0";
/// An optional hook. A worker that owns a runtime, a thread pool or a
/// connection can export it; the host calls it after the last request is done
/// and before the library is unloaded.
const SHUTDOWN_SYMBOL: &[u8] = b"hot_reload_shutdown\0";
/// An optional hook. A worker that has work to do before the first request
/// (a runtime, a router, a connection) exports it; 0 means ready.
const WARM_SYMBOL: &[u8] = b"hot_reload_warm\0";

/// How long a generation's shutdown hook may run before the host abandons the
/// unload. A stuck hook leaks one mapping; it never blocks the swap.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

type AbiFn = unsafe extern "C" fn() -> u64;
type ProtocolFn = unsafe extern "C" fn() -> u32;
type DispatchFn = unsafe extern "C" fn(*const u8, usize) -> Buffer;
type StreamFn = unsafe extern "C" fn(*const u8, usize, Option<EmitFn>, *mut c_void) -> i32;
/// A cancellation poll callback. Non-zero means the host cancelled the call.
pub type CancelFn = unsafe extern "C" fn(*mut c_void) -> i32;
type CancelStreamFn = unsafe extern "C" fn(
    *const u8,
    usize,
    Option<EmitFn>,
    *mut c_void,
    Option<CancelFn>,
    *mut c_void,
) -> i32;
/// A request-body read callback. Returns bytes copied, 0 at end, or negative
/// for an error or cancellation.
pub type ReadFn = unsafe extern "C" fn(*mut c_void, *mut u8, usize) -> i32;
type FullFn = unsafe extern "C" fn(
    *const u8,
    usize,
    Option<EmitFn>,
    *mut c_void,
    Option<ReadFn>,
    *mut c_void,
    Option<CancelFn>,
    *mut c_void,
) -> i32;
type WsSendFn = unsafe extern "C" fn(*mut c_void, *const u8, usize) -> i32;
type WsRecvFn = unsafe extern "C" fn(*mut c_void, *mut u8, usize) -> i32;
type WsFn = unsafe extern "C" fn(
    *const u8,
    usize,
    Option<WsSendFn>,
    *mut c_void,
    Option<WsRecvFn>,
    *mut c_void,
    Option<CancelFn>,
    *mut c_void,
) -> i32;
type FreeFn = unsafe extern "C" fn(Buffer);
type ManifestFn = unsafe extern "C" fn() -> Buffer;
type ShutdownFn = unsafe extern "C" fn() -> usize;
type WarmFn = unsafe extern "C" fn() -> i32;

/// A failure while opening or validating a worker library.
#[derive(Debug)]
pub enum LoadError {
    /// The dynamic loader could not open the file.
    Open(libloading::Error),
    /// A required export was missing.
    Symbol(&'static str, libloading::Error),
    /// The worker does not export the hotreload C-ABI magic.
    AbiMismatch {
        /// The host's fingerprint.
        host: u64,
        /// The worker's exported value.
        guest: u64,
    },
    /// The worker speaks a different protocol version.
    ProtocolMismatch {
        /// The host's version.
        host: u32,
        /// The worker's exported version.
        guest: u32,
    },
    /// The worker could not be staged for loading.
    Stage(std::io::Error),
    /// The worker's optional warm hook refused to initialise.
    Warm(i32),
    /// The worker's optional manifest export was present but invalid.
    Manifest(ManifestError),
    /// The candidate failed the configured health gate.
    Unhealthy(String),
    /// The generation cap refused a new load; the current generation keeps
    /// serving and the host should restart.
    GenerationCapReached {
        /// Configured maximum loaded generations.
        limit: u64,
    },
}

impl fmt::Display for LoadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Open(error) => write!(formatter, "could not open the generation: {error}"),
            LoadError::Symbol(name, error) => {
                write!(formatter, "generation is missing {name}: {error}")
            }
            LoadError::AbiMismatch { host, guest } => write!(
                formatter,
                "generation ABI {guest:#018x} does not match host {host:#018x}; \
                 build the worker against the hotreload C header or crate"
            ),
            LoadError::ProtocolMismatch { host, guest } => write!(
                formatter,
                "generation protocol {guest} does not match host protocols \
                 {MIN_PROTOCOL_VERSION}..={host}"
            ),
            LoadError::Stage(error) => {
                write!(formatter, "could not stage the generation: {error}")
            }
            LoadError::Warm(status) => write!(
                formatter,
                "generation warm hook failed with status {status}; keeping the old generation"
            ),
            LoadError::Manifest(error) => write!(formatter, "invalid worker manifest: {error}"),
            LoadError::Unhealthy(reason) => write!(
                formatter,
                "candidate failed the health gate: {reason}; keeping the old generation"
            ),
            LoadError::GenerationCapReached { limit } => write!(
                formatter,
                "generation cap {limit} reached; the current generation keeps serving; restart the host"
            ),
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LoadError::Open(error) | LoadError::Symbol(_, error) => Some(error),
            LoadError::Stage(error) => Some(error),
            LoadError::Manifest(error) => Some(error),
            LoadError::AbiMismatch { .. }
            | LoadError::ProtocolMismatch { .. }
            | LoadError::Warm(_) => None,
            LoadError::Unhealthy(_) => None,
            LoadError::GenerationCapReached { .. } => None,
        }
    }
}

/// A failure while calling a generation after it was loaded.
#[derive(Debug)]
pub enum HandleError {
    /// The request or response did not match the wire protocol.
    Codec(CodecError),
    /// The worker's dispatch returned a non-zero status.
    Guest(i32),
    /// The worker returned an impossible buffer.
    InvalidBuffer,
    /// The worker emitted a stream frame the host could not accept.
    StreamProtocol(String),
    /// The host cancelled the call before the worker finished.
    Cancelled,
}

impl fmt::Display for HandleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HandleError::Codec(error) => write!(formatter, "{error}"),
            HandleError::Guest(status) => {
                write!(formatter, "generation dispatch failed with status {status}")
            }
            HandleError::InvalidBuffer => {
                write!(
                    formatter,
                    "generation returned a null buffer with a non-zero length"
                )
            }
            HandleError::StreamProtocol(message) => {
                write!(formatter, "generation stream failed: {message}")
            }
            HandleError::Cancelled => write!(formatter, "generation call was cancelled"),
        }
    }
}

impl std::error::Error for HandleError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            HandleError::Codec(error) => Some(error),
            HandleError::Guest(_)
            | HandleError::InvalidBuffer
            | HandleError::StreamProtocol(_)
            | HandleError::Cancelled => None,
        }
    }
}

impl From<CodecError> for HandleError {
    fn from(error: CodecError) -> Self {
        HandleError::Codec(error)
    }
}

/// One loaded worker generation.
///
/// The library stays loaded for as long as any request holds a clone of the
/// surrounding `Arc<Generation>`. Function pointers are copied out of
/// `libloading` symbols, but they remain valid only while the library is
/// loaded, which this type guarantees.
pub struct Generation {
    // `Drop` takes the library before removing the staged file.
    library: Option<Library>,
    dispatch: DispatchFn,
    stream: Option<StreamFn>,
    stream_cancel: Option<CancelStreamFn>,
    full: Option<FullFn>,
    websocket: Option<WsFn>,
    free: FreeFn,
    // The optional reclaim hook, copied out while the library is loaded.
    shutdown: Option<ShutdownFn>,
    manifest: Option<WorkerManifest>,
    abi: u64,
    protocol: u32,
    staged: Option<PathBuf>,
}

impl fmt::Debug for Generation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Generation")
            .field("abi", &format_args!("{:#018x}", self.abi))
            .field("protocol", &self.protocol)
            .field("staged", &self.staged)
            .finish_non_exhaustive()
    }
}

impl Generation {
    /// Load a library in place.
    ///
    /// On Windows a loaded DLL cannot be replaced; prefer [`Reloader`](crate::Reloader),
    /// which
    /// loads a staged link. This constructor is for hosts that already build
    /// to a unique path.
    ///
    /// # Safety
    ///
    /// The file must be a trusted `cdylib` built against the hotreload C ABI.
    /// The loader checks the magic and protocol exports, but no host can verify
    /// what a library actually does.
    ///
    /// # Ensures
    ///
    /// On `Ok(generation)`, `generation.abi()` equals
    /// [`ABI_FINGERPRINT`](crate::ABI_FINGERPRINT) and `generation.protocol()`
    /// is inside `MIN_PROTOCOL_VERSION..=PROTOCOL_VERSION`; the required
    /// `dispatch` and `free` exports are bound. A worker warm hook that exists
    /// must return `0`. On `Err`, the library is not kept loaded.
    ///
    /// # Panics
    ///
    /// Never panics in Rust for a conforming C-ABI worker; an ABI-invalid
    /// worker returns [`LoadError`].
    ///
    /// # Effects
    ///
    /// Maps the library into the process, calls its ABI and protocol probes
    /// and its optional warm hook, and calls its shutdown hook when the warm
    /// hook refuses.
    ///
    /// # Termination
    ///
    /// Returns after the optional warm hook returns.
    pub unsafe fn load(path: impl AsRef<Path>) -> Result<Generation, LoadError> {
        unsafe { Generation::open(path.as_ref(), None) }
    }

    /// Adopt a link that [`staging::stage`](crate::staging::stage) already
    /// made. The caller hashes these exact bytes before loading, so the
    /// signature describes the image that is mapped, not the source file.
    ///
    /// # Requires
    ///
    /// `staged` names a trusted dynamic library built against the hotreload C
    /// ABI, and the caller permits it to be removed after a failed load or
    /// when the generation is dropped.
    ///
    /// # Ensures
    ///
    /// On `Ok`, the generation was loaded from `staged` and owns that link. On
    /// `Err`, the staged link is removed and no library stays loaded.
    ///
    /// # Panics
    ///
    /// Never panics in Rust; validation errors are returned as [`LoadError`].
    ///
    /// # Effects
    ///
    /// Maps `staged` into the process, validates it and, on `Err`, deletes the
    /// staged file.
    ///
    /// # Termination
    ///
    /// Returns after validation and the optional warm hook.
    pub(crate) fn adopt_staged(staged: &Path) -> Result<Generation, LoadError> {
        // SAFETY: the path came from this crate's staging step, and the caller
        // asked for it to be loaded.
        match unsafe { Generation::open(staged, Some(staged.to_path_buf())) } {
            Ok(generation) => Ok(generation),
            Err(error) => {
                let _ = fs::remove_file(staged);
                Err(error)
            }
        }
    }

    /// Load a unique hard link to `path`, leaving the build artifact unlocked.
    ///
    /// This is what [`Reloader`](crate::Reloader) uses so a running Windows host does not pin
    /// the file cargo is about to replace.
    ///
    /// # Requires
    ///
    /// `path` names a trusted dynamic library built against the hotreload C ABI.
    ///
    /// # Ensures
    ///
    /// On `Ok`, the generation was loaded from a staged link to `path` and the
    /// link is removed when the generation is dropped. On `Err`, the staged
    /// link is removed and no library stays loaded.
    ///
    /// # Panics
    ///
    /// Never panics in Rust; staging and validation errors are returned as
    /// [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages a link to `path` (a hard link, or a copy when linking is not
    /// supported) and maps it into the process.
    ///
    /// # Termination
    ///
    /// Returns after staging and validation.
    ///
    /// # Errors
    ///
    /// Returns [`LoadError::Stage`] when staging fails, and the load errors of
    /// [`Generation::load`] when validation fails.
    pub fn load_staged(path: impl AsRef<Path>) -> Result<Generation, LoadError> {
        let staged = crate::staging::stage_checked(path.as_ref()).map_err(LoadError::Stage)?;
        let staged_path = staged.path.clone();
        let generation = Generation::load_at(staged_path)?;
        if let Err(error) = crate::staging::verify_staged(&staged) {
            drop(generation);
            return Err(LoadError::Stage(error));
        }
        Ok(generation)
    }

    fn load_at(staged: PathBuf) -> Result<Generation, LoadError> {
        // SAFETY: the caller asked to load a build artifact; staging only
        // changes its path, not its contents.
        match unsafe { Generation::open(&staged, Some(staged.clone())) } {
            Ok(generation) => Ok(generation),
            Err(error) => {
                let _ = fs::remove_file(&staged);
                Err(error)
            }
        }
    }

    unsafe fn open(path: &Path, staged: Option<PathBuf>) -> Result<Generation, LoadError> {
        // SAFETY: the caller promised the library is trusted and compatible.
        let library = unsafe { Library::new(path) }.map_err(LoadError::Open)?;
        let abi = {
            // SAFETY: the symbol's declared signature is the ABI contract.
            let symbol = unsafe { library.get::<AbiFn>(ABI_SYMBOL) }
                .map_err(|error| LoadError::Symbol("hot_reload_abi", error))?;
            // SAFETY: calling the worker's version probe has no arguments and
            // returns a plain u64.
            unsafe { symbol() }
        };
        if !spec::abi_matches(crate::ABI_FINGERPRINT, abi) {
            return Err(LoadError::AbiMismatch {
                host: crate::ABI_FINGERPRINT,
                guest: abi,
            });
        }
        let protocol = {
            // SAFETY: same contract as `hot_reload_abi`.
            let symbol = unsafe { library.get::<ProtocolFn>(PROTOCOL_SYMBOL) }
                .map_err(|error| LoadError::Symbol("hot_reload_protocol", error))?;
            // SAFETY: no arguments, plain u32.
            unsafe { symbol() }
        };
        if !spec::protocol_supported(PROTOCOL_VERSION, protocol) {
            return Err(LoadError::ProtocolMismatch {
                host: PROTOCOL_VERSION,
                guest: protocol,
            });
        }
        let stream = {
            // SAFETY: an optional symbol with the declared streaming ABI.
            // A v1 worker simply does not export it.
            match unsafe { library.get::<StreamFn>(STREAM_SYMBOL) } {
                Ok(symbol) => Some(*symbol),
                Err(_) => None,
            }
        };
        let stream_cancel = {
            // SAFETY: an optional v3 symbol with the cancellation callback ABI.
            match unsafe { library.get::<CancelStreamFn>(CANCEL_STREAM_SYMBOL) } {
                Ok(symbol) => Some(*symbol),
                Err(_) => None,
            }
        };
        let full = {
            // SAFETY: an optional v3 symbol with the request-read callback ABI.
            match unsafe { library.get::<FullFn>(FULL_SYMBOL) } {
                Ok(symbol) => Some(*symbol),
                Err(_) => None,
            }
        };
        let websocket = {
            // SAFETY: an optional v3 symbol with the WebSocket frame ABI.
            match unsafe { library.get::<WsFn>(WEBSOCKET_SYMBOL) } {
                Ok(symbol) => Some(*symbol),
                Err(_) => None,
            }
        };
        let dispatch = {
            // SAFETY: the symbol's declared signature is the ABI contract.
            let symbol = unsafe { library.get::<DispatchFn>(DISPATCH_SYMBOL) }
                .map_err(|error| LoadError::Symbol("hot_reload_dispatch", error))?;
            *symbol
        };
        let free = {
            // SAFETY: the symbol's declared signature is the ABI contract.
            let symbol = unsafe { library.get::<FreeFn>(FREE_SYMBOL) }
                .map_err(|error| LoadError::Symbol("hot_reload_free", error))?;
            *symbol
        };
        let shutdown = {
            // SAFETY: an optional symbol with the declared hook signature.
            // A worker that does not need reclaim simply does not export it.
            match unsafe { library.get::<ShutdownFn>(SHUTDOWN_SYMBOL) } {
                Ok(symbol) => Some(*symbol),
                Err(_) => None,
            }
        };
        let manifest = {
            // SAFETY: an optional symbol with the manifest export signature.
            // A worker without a manifest simply does not export it.
            match unsafe { library.get::<ManifestFn>(MANIFEST_SYMBOL) } {
                Ok(symbol) => {
                    // SAFETY: the export takes no arguments and returns a buffer
                    // owned by this loaded library.
                    let buffer = unsafe { symbol() };
                    let status = buffer.status();
                    // SAFETY: the buffer came from this library and is copied
                    // before the worker frees it.
                    let bytes = unsafe { buffer.bytes() }.to_vec();
                    // SAFETY: the free symbol was resolved above and the buffer
                    // is freed exactly once.
                    unsafe { free(buffer) };
                    if status != guest::STATUS_OK {
                        return Err(LoadError::Manifest(ManifestError::MalformedJson(format!(
                            "manifest export failed with status {status}"
                        ))));
                    }
                    Some(WorkerManifest::parse(&bytes).map_err(LoadError::Manifest)?)
                }
                Err(_) => None,
            }
        };
        let warm = match unsafe { library.get::<WarmFn>(WARM_SYMBOL) } {
            // SAFETY: an optional symbol with the declared hook signature.
            Ok(symbol) => Some(*symbol),
            Err(_) => None,
        };
        if let Some(warm) = warm {
            // Run the worker's own initialisation before the generation can be
            // published. A refusal keeps the old generation serving.
            // SAFETY: the hook takes no arguments and is called once, while
            // the library is still loaded.
            let status = unsafe { warm() };
            if !spec::warm_admits(status) {
                // A refused generation may already own a runtime. Reclaim it
                // while the library is mapped; dropping the mapping with a
                // live runtime is the one thing this boundary must not do.
                if let Some(shutdown) = shutdown {
                    // SAFETY: the library is still loaded and no request has
                    // been dispatched to this generation.
                    unsafe { shutdown() };
                }
                return Err(LoadError::Warm(status));
            }
        }
        Ok(Generation {
            library: Some(library),
            dispatch,
            stream,
            stream_cancel,
            full,
            websocket,
            free,
            shutdown,
            manifest,
            abi,
            protocol,
            staged,
        })
    }

    /// The worker's ABI fingerprint.
    pub fn abi(&self) -> u64 {
        self.abi
    }

    /// The worker's protocol version.
    pub fn protocol(&self) -> u32 {
        self.protocol
    }

    /// The staged link this generation was loaded from, when it was staged by
    /// a [`Reloader`](crate::Reloader). Used by the unload diagnostic.
    pub fn staged_path(&self) -> Option<&Path> {
        self.staged.as_deref()
    }

    /// Whether this generation exports the optional `hot_reload_shutdown`
    /// hook.
    ///
    /// A host does not need to ask: [`Drop`](Generation) calls the hook when it
    /// exists. The accessor is for a diagnostic that wants to report which
    /// workers reclaim their own state.
    pub fn has_shutdown(&self) -> bool {
        self.shutdown.is_some()
    }

    /// Call this generation. The call is synchronous and may block; an async
    /// host should run it on a blocking thread.
    ///
    /// # Requires
    ///
    /// None. Any request is accepted; the generation returns an error for a
    /// malformed request or response.
    ///
    /// # Ensures
    ///
    /// On `Ok`, the response was decoded from the worker's dispatch result.
    /// On `Err`, the matching [`HandleError`] names the protocol, guest,
    /// buffer or stream failure. The worker buffer is freed once before this
    /// call returns.
    ///
    /// # Panics
    ///
    /// Never panics in Rust; a worker panic is caught at the C-ABI boundary.
    ///
    /// # Effects
    ///
    /// Calls into the loaded worker. The generation is unchanged; the worker's
    /// own state may change.
    ///
    /// # Termination
    ///
    /// Returns when the worker's synchronous dispatch returns.
    pub fn handle(&self, request: Request) -> Result<Response, HandleError> {
        let bytes = protocol::encode_request(&request)?;
        // SAFETY: `dispatch` is the validated export; the bytes live for the
        // call and the guest promises to treat the pointer as read-only.
        let buffer = unsafe { (self.dispatch)(bytes.as_ptr(), bytes.len()) };
        let guard = BufferGuard {
            buffer,
            free: self.free,
        };
        if guard.buffer.status() != guest::STATUS_OK {
            return Err(HandleError::Guest(guard.buffer.status()));
        }
        let (ptr, len) = guard.buffer.parts();
        if ptr.is_null() && len != 0 {
            return Err(HandleError::InvalidBuffer);
        }
        let response = protocol::decode_response(unsafe { guard.buffer.bytes() })?;
        // `guard` frees the worker allocation after the bytes have been copied.
        Ok(response)
    }

    /// The optional validated worker manifest.
    pub fn manifest(&self) -> Option<&WorkerManifest> {
        self.manifest.as_ref()
    }

    /// Whether this generation exports the v2 streaming symbol.
    ///
    /// A v1 worker returns false; [`Generation::dispatch_stream`] then falls
    /// back to the buffered call and emits one head and one body chunk.
    pub fn supports_streaming(&self) -> bool {
        self.stream.is_some() || self.stream_cancel.is_some()
    }

    /// Whether this generation exports the v3 cancellation callback symbol.
    pub fn supports_cancellation(&self) -> bool {
        self.stream_cancel.is_some()
    }

    /// Whether this generation exports the v3 request-body streaming symbol.
    pub fn supports_request_streaming(&self) -> bool {
        self.full.is_some()
    }

    /// Whether this generation exports the v3 WebSocket session symbol.
    pub fn supports_websocket(&self) -> bool {
        self.websocket.is_some()
    }

    /// Call this generation and deliver its response head and body chunks to
    /// `emit`.
    ///
    /// The callback returns whether the host wants more. A false result stops a
    /// streaming worker at its next frame; that is how a dropped client closes
    /// the bounded channel and releases the worker.
    ///
    /// # Requires
    ///
    /// None. Any request and any callback are accepted.
    ///
    /// # Ensures
    ///
    /// A v1 generation emits a head, then one body event when the body is not
    /// empty, through `emit`. A v2 generation forwards each decoded frame to
    /// `emit`. A callback result of `false` stops the stream without an error.
    /// A callback failure or malformed frame returns
    /// [`HandleError::StreamProtocol`]. After a worker call with no callback
    /// failure, the returned status follows
    /// [`crate::spec::stream_outcome`]: status `0` with a head is `Ok`, status
    /// `0` without a head is [`HandleError::StreamProtocol`], the stream-closed
    /// status is `Ok`, and any other status is [`HandleError::Guest`].
    ///
    /// # Panics
    ///
    /// Never panics in Rust; a panic in `emit` is caught and returned as
    /// [`HandleError::StreamProtocol`]. A worker panic is caught at the C-ABI
    /// boundary.
    ///
    /// # Effects
    ///
    /// Calls into the loaded worker and the `emit` callback. The generation is
    /// unchanged; the worker's own state may change.
    ///
    /// # Termination
    ///
    /// Returns when the worker's synchronous call returns or `emit` stops it.
    pub fn dispatch_stream<F>(&self, request: Request, mut emit: F) -> Result<(), HandleError>
    where
        F: FnMut(StreamEvent) -> bool,
    {
        let Some(stream) = self.stream else {
            // A v1 worker is still a valid generation. Adapt its buffered
            // response to the same event shape, without pretending it streams.
            let response = self.handle(request)?;
            if !emit(StreamEvent::Head(response.head_only())) {
                return Ok(());
            }
            if !response.body.is_empty() && !emit(StreamEvent::Body(response.body)) {
                return Ok(());
            }
            return Ok(());
        };

        let bytes = protocol::encode_request(&request)?;
        let mut state = EmitState {
            reader: StreamReader::default(),
            emit,
            failed: None,
            cancelled: None,
        };
        // SAFETY: `stream` is the validated export. The request bytes live for
        // the call; `state` and the trampoline stay valid until it returns.
        let status = unsafe {
            stream(
                bytes.as_ptr(),
                bytes.len(),
                Some(emit_trampoline::<F>),
                (&mut state as *mut EmitState<F>).cast::<c_void>(),
            )
        };
        if let Some(error) = state.failed {
            return Err(HandleError::StreamProtocol(error));
        }
        match spec::stream_outcome(state.reader.saw_head(), status) {
            spec::StreamOutcome::Done => Ok(()),
            spec::StreamOutcome::MissingHead => Err(HandleError::StreamProtocol(
                "the worker ended the stream before its head".to_string(),
            )),
            // The error belongs to the caller. The host reports it once,
            // after the callback has carried every accepted frame.
            spec::StreamOutcome::Guest(other) => Err(HandleError::Guest(other)),
        }
    }

    /// Call this generation with a cancellation token and deliver its response
    /// head and body chunks to `emit`.
    ///
    /// A v3 worker polls the token through the cancel callback and stops at its
    /// next safe point. Older workers fall back to the v2 stream: the host's
    /// emit callback returns false as soon as the token is cancelled, so the
    /// worker sees a closed stream. When cancellation was requested, the call
    /// returns [`HandleError::Cancelled`] after the worker stops.
    pub fn dispatch_stream_cancel<F>(
        &self,
        request: Request,
        token: CancellationToken,
        mut emit: F,
    ) -> Result<(), HandleError>
    where
        F: FnMut(StreamEvent) -> bool,
    {
        if let Some(stream_cancel) = self.stream_cancel {
            let bytes = protocol::encode_request(&request)?;
            let mut state = EmitState {
                reader: StreamReader::default(),
                emit,
                failed: None,
                cancelled: Some(token.clone()),
            };
            let mut cancel_state = CancelState {
                token: token.clone(),
            };
            // SAFETY: `stream_cancel` is the validated optional v3 export. The
            // request bytes and both state values stay valid for the call.
            let status = unsafe {
                stream_cancel(
                    bytes.as_ptr(),
                    bytes.len(),
                    Some(emit_trampoline::<F>),
                    (&mut state as *mut EmitState<F>).cast::<c_void>(),
                    Some(cancel_trampoline),
                    (&mut cancel_state as *mut CancelState).cast::<c_void>(),
                )
            };
            if token.is_cancelled() {
                return Err(HandleError::Cancelled);
            }
            if let Some(error) = state.failed {
                return Err(HandleError::StreamProtocol(error));
            }
            return match spec::stream_outcome(state.reader.saw_head(), status) {
                spec::StreamOutcome::Done => Ok(()),
                spec::StreamOutcome::MissingHead => Err(HandleError::StreamProtocol(
                    "the worker ended the stream before its head".to_string(),
                )),
                spec::StreamOutcome::Guest(other) => Err(HandleError::Guest(other)),
            };
        }
        let mut guarded = |event: StreamEvent| {
            if token.is_cancelled() {
                false
            } else {
                emit(event)
            }
        };
        let result = self.dispatch_stream(request, &mut guarded);
        if token.is_cancelled() {
            return Err(HandleError::Cancelled);
        }
        result
    }

    /// Stream a request body to a v3 worker in bounded chunks and deliver the
    /// streamed response through `emit`. A v1/v2 worker falls back to the
    /// buffered request body.
    pub fn dispatch_stream_body<F>(
        &self,
        request: Request,
        body: &[u8],
        token: CancellationToken,
        emit: F,
    ) -> Result<(), HandleError>
    where
        F: FnMut(StreamEvent) -> bool,
    {
        if body.len() > protocol::MAX_BODY_BYTES {
            return Err(HandleError::Codec(CodecError::BodyTooLarge {
                len: body.len(),
                max: protocol::MAX_BODY_BYTES,
            }));
        }
        let Some(full) = self.full else {
            let mut buffered = request;
            buffered.body = body.to_vec();
            return self.dispatch_stream_cancel(buffered, token, emit);
        };
        let mut head_request = request;
        head_request.body = Vec::new();
        let bytes = protocol::encode_request(&head_request)?;
        let mut state = EmitState {
            reader: StreamReader::default(),
            emit,
            failed: None,
            cancelled: Some(token.clone()),
        };
        let mut read_state = ReadState {
            body,
            offset: 0,
            token: token.clone(),
        };
        let mut cancel_state = CancelState {
            token: token.clone(),
        };
        // SAFETY: `full` is the validated optional v3 export. The request bytes
        // and callback states stay valid until the call returns.
        let status = unsafe {
            full(
                bytes.as_ptr(),
                bytes.len(),
                Some(emit_trampoline::<F>),
                (&mut state as *mut EmitState<F>).cast::<c_void>(),
                Some(read_trampoline),
                (&mut read_state as *mut ReadState).cast::<c_void>(),
                Some(cancel_trampoline),
                (&mut cancel_state as *mut CancelState).cast::<c_void>(),
            )
        };
        if token.is_cancelled() {
            return Err(HandleError::Cancelled);
        }
        if let Some(error) = state.failed {
            return Err(HandleError::StreamProtocol(error));
        }
        match spec::stream_outcome(state.reader.saw_head(), status) {
            spec::StreamOutcome::Done => Ok(()),
            spec::StreamOutcome::MissingHead => Err(HandleError::StreamProtocol(
                "the worker ended the stream before its head".to_string(),
            )),
            spec::StreamOutcome::Guest(other) => Err(HandleError::Guest(other)),
        }
    }

    /// Run one WebSocket session through a v3 worker. Host frames come from
    /// `bus`; worker frames go to `on_frame`. The session keeps the generation
    /// mapped until the worker returns.
    pub fn websocket<F>(
        &self,
        request: Request,
        token: CancellationToken,
        bus: &WebSocketBus,
        on_frame: F,
    ) -> Result<(), HandleError>
    where
        F: FnMut(WebSocketFrame) -> bool,
    {
        let Some(ws) = self.websocket else {
            return Err(HandleError::StreamProtocol(
                "generation does not export hot_reload_websocket".to_string(),
            ));
        };
        let bytes = protocol::encode_request(&request)?;
        let mut send_state = WsSendState {
            token: token.clone(),
            on_frame,
            failed: None,
        };
        let mut recv_state = WsRecvState {
            incoming: Arc::clone(&bus.incoming),
            token: token.clone(),
        };
        let mut cancel_state = CancelState {
            token: token.clone(),
        };
        // SAFETY: `ws` is the validated optional v3 export. The request bytes
        // and callback states stay valid until the call returns.
        let status = unsafe {
            ws(
                bytes.as_ptr(),
                bytes.len(),
                Some(ws_send_trampoline::<F>),
                (&mut send_state as *mut WsSendState<F>).cast::<c_void>(),
                Some(ws_recv_trampoline),
                (&mut recv_state as *mut WsRecvState).cast::<c_void>(),
                Some(cancel_trampoline),
                (&mut cancel_state as *mut CancelState).cast::<c_void>(),
            )
        };
        if token.is_cancelled() {
            return Err(HandleError::Cancelled);
        }
        if let Some(error) = send_state.failed {
            return Err(HandleError::StreamProtocol(error));
        }
        if status == 0 {
            Ok(())
        } else {
            Err(HandleError::Guest(status))
        }
    }
}

/// Host-side frame queue for one full-duplex WebSocket session.
#[derive(Clone, Default)]
pub struct WebSocketBus {
    incoming: Arc<Mutex<VecDeque<WebSocketFrame>>>,
}

impl WebSocketBus {
    /// Create an empty queue.
    pub fn new() -> Self {
        WebSocketBus::default()
    }

    /// Queue one host-to-worker frame. Safe to call while the session runs.
    /// Returns false when the bounded queue is full.
    pub fn send(&self, frame: WebSocketFrame) -> bool {
        let mut queue = self
            .incoming
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if queue.len() >= 1024 {
            return false;
        }
        queue.push_back(frame);
        true
    }

    /// Number of queued host-to-worker frames not read yet.
    pub fn pending(&self) -> usize {
        self.incoming
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

struct ReadState<'a> {
    body: &'a [u8],
    offset: usize,
    token: CancellationToken,
}

unsafe extern "C" fn read_trampoline(context: *mut c_void, buffer: *mut u8, len: usize) -> i32 {
    if context.is_null() {
        return -1;
    }
    let state = unsafe { &mut *context.cast::<ReadState<'_>>() };
    if state.token.is_cancelled() {
        return -1;
    }
    let remaining = state.body.len().saturating_sub(state.offset);
    if remaining == 0 {
        return 0;
    }
    if buffer.is_null() || len == 0 {
        return -1;
    }
    let take = remaining.min(len).min(MAX_REQUEST_CHUNK);
    // SAFETY: the worker provided a writable buffer of `len` bytes and the
    // source slice lives in `state.body` for the call.
    unsafe {
        std::ptr::copy_nonoverlapping(state.body.as_ptr().add(state.offset), buffer, take);
    }
    state.offset += take;
    i32::try_from(take).unwrap_or(i32::MAX)
}

struct WsSendState<F> {
    token: CancellationToken,
    on_frame: F,
    failed: Option<String>,
}

struct WsRecvState {
    incoming: Arc<Mutex<VecDeque<WebSocketFrame>>>,
    token: CancellationToken,
}

unsafe extern "C" fn ws_send_trampoline<F>(
    context: *mut c_void,
    bytes: *const u8,
    len: usize,
) -> i32
where
    F: FnMut(WebSocketFrame) -> bool,
{
    if context.is_null() || (bytes.is_null() && len != 0) {
        return -1;
    }
    let state = unsafe { &mut *context.cast::<WsSendState<F>>() };
    if state.token.is_cancelled() {
        return -1;
    }
    let slice = if len == 0 {
        &[]
    } else {
        // SAFETY: the worker passed a readable frame for this call.
        unsafe { std::slice::from_raw_parts(bytes, len) }
    };
    let frame = match WebSocketFrame::decode(slice) {
        Ok(frame) => frame,
        Err(error) => {
            state.failed = Some(error.to_string());
            return -1;
        }
    };
    if catch_unwind(AssertUnwindSafe(|| (state.on_frame)(frame))).unwrap_or(false) {
        0
    } else {
        -1
    }
}

unsafe extern "C" fn ws_recv_trampoline(context: *mut c_void, buffer: *mut u8, len: usize) -> i32 {
    if context.is_null() {
        return -1;
    }
    let state = unsafe { &*context.cast::<WsRecvState>() };
    if state.token.is_cancelled() {
        return -1;
    }
    let mut queue = state
        .incoming
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(frame) = queue.front().cloned() else {
        return 0;
    };
    let Ok(encoded) = frame.encode() else {
        return -1;
    };
    if encoded.len() > len {
        if len == 0 {
            return i32::try_from(encoded.len()).unwrap_or(i32::MAX);
        }
        return -2;
    }
    if buffer.is_null() {
        return -1;
    }
    // SAFETY: the worker provided a writable buffer of `len` bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(encoded.as_ptr(), buffer, encoded.len());
    }
    queue.pop_front();
    i32::try_from(encoded.len()).unwrap_or(i32::MAX)
}

struct EmitState<F> {
    reader: StreamReader,
    emit: F,
    failed: Option<String>,
    cancelled: Option<CancellationToken>,
}

struct CancelState {
    token: CancellationToken,
}

unsafe extern "C" fn cancel_trampoline(context: *mut c_void) -> i32 {
    if context.is_null() {
        return 1;
    }
    let state = unsafe { &*context.cast::<CancelState>() };
    i32::from(state.token.is_cancelled())
}

unsafe extern "C" fn emit_trampoline<F>(context: *mut c_void, bytes: *const u8, len: usize) -> i32
where
    F: FnMut(StreamEvent) -> bool,
{
    if context.is_null() || (bytes.is_null() && len != 0) {
        return -1;
    }
    let state = unsafe { &mut *context.cast::<EmitState<F>>() };
    if state
        .cancelled
        .as_ref()
        .is_some_and(CancellationToken::is_cancelled)
    {
        return -1;
    }
    let slice = if len == 0 {
        &[]
    } else {
        // SAFETY: the worker passed a readable frame for this call.
        unsafe { std::slice::from_raw_parts(bytes, len) }
    };
    let event = match state.reader.push(slice) {
        Ok(event) => event,
        Err(error) => {
            state.failed = Some(error.to_string());
            return -1;
        }
    };
    match catch_unwind(AssertUnwindSafe(|| (state.emit)(event))) {
        Ok(true) => 0,
        Ok(false) => -1,
        Err(_) => {
            state.failed = Some("the host emit callback panicked".to_string());
            -1
        }
    }
}

impl Drop for Generation {
    fn drop(&mut self) {
        // This runs only when the last `Arc<Generation>` is gone, so no request
        // can still be inside the library. Reclaim the worker's own state
        // before unloading: a runtime, thread pool or buffer that lives in the
        // library must stop while its code is still mapped.
        if let Some(shutdown) = self.shutdown.take() {
            if !run_shutdown_within(shutdown, SHUTDOWN_TIMEOUT) {
                // The hook is still running. Unloading now would free code it
                // is executing, so keep the mapping instead. One deliberately
                // leaked generation is a bounded cost; a use-after-free is not.
                if let Some(library) = self.library.take() {
                    std::mem::forget(library);
                }
                eprintln!(
                    "hotreload: shutdown hook did not finish in {} ms; keeping the generation mapped",
                    SHUTDOWN_TIMEOUT.as_millis()
                );
                if let Some(path) = self.staged.take() {
                    let _ = fs::remove_file(path);
                }
                return;
            }
        }
        // Unload before deleting the staged file: Windows keeps a loaded DLL
        // open, and Unix is happy either way.
        self.library.take();
        if let Some(path) = self.staged.take() {
            let _ = fs::remove_file(path);
        }
    }
}

/// Run a shutdown hook on a plain thread and wait at most `timeout`.
///
/// `Runtime::shutdown_timeout` panics when it runs inside a runtime, and the
/// last `Arc<Generation>` can be dropped on a Tokio worker thread. A plain
/// thread has no runtime context, so the hook is safe there. Returns false if
/// the thread could not be started or the hook did not finish in time.
fn run_shutdown_within(hook: ShutdownFn, timeout: Duration) -> bool {
    let (done, finished) = std::sync::mpsc::channel::<usize>();
    let spawned = std::thread::Builder::new()
        .name("hotreload-shutdown".to_string())
        .spawn(move || {
            // SAFETY: the hook takes no arguments; the caller keeps the library
            // mapped until this thread has finished or abandons the mapping.
            let released = unsafe { hook() };
            let _ = done.send(released);
        });
    match spawned {
        Ok(_) => finished.recv_timeout(timeout).is_ok(),
        Err(_) => false,
    }
}

struct BufferGuard {
    buffer: Buffer,
    free: FreeFn,
}

impl Drop for BufferGuard {
    fn drop(&mut self) {
        // SAFETY: the buffer came from this generation's dispatch and is
        // freed exactly once, here.
        unsafe { (self.free)(self.buffer) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn loading_a_missing_library_is_an_open_error() {
        let missing = std::env::temp_dir().join("hotreload-does-not-exist.dll");
        let error = Generation::load_staged(missing).unwrap_err();
        assert!(matches!(error, LoadError::Stage(_)));
    }

    #[test]
    fn a_shutdown_hook_runs_on_its_own_thread() {
        extern "C" fn record_thread() -> usize {
            let owned = std::thread::current()
                .name()
                .is_some_and(|name| name == "hotreload-shutdown");
            ON_SHUTDOWN_THREAD.store(owned, Ordering::SeqCst);
            0
        }
        assert!(run_shutdown_within(record_thread, Duration::from_secs(2)));
        assert!(
            ON_SHUTDOWN_THREAD.load(Ordering::SeqCst),
            "the hook must run on the dedicated thread, not the dropping thread"
        );
    }

    #[test]
    fn a_stuck_shutdown_hook_times_out_instead_of_blocking_unload() {
        extern "C" fn slow() -> usize {
            std::thread::sleep(Duration::from_millis(200));
            0
        }
        let started = std::time::Instant::now();
        assert!(!run_shutdown_within(slow, Duration::from_millis(10)));
        assert!(
            started.elapsed() < Duration::from_millis(150),
            "the timeout must return promptly"
        );
    }

    static ON_SHUTDOWN_THREAD: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    #[test]
    fn display_explains_an_abi_mismatch() {
        let message = LoadError::AbiMismatch {
            host: 0x1234,
            guest: 0x5678,
        }
        .to_string();
        assert!(message.contains("does not match host"));
        assert!(message.contains("C header"));
    }

    #[test]
    fn display_explains_a_refused_warm_hook() {
        let message = LoadError::Warm(9).to_string();
        assert!(message.contains("status 9"), "{message}");
        assert!(message.contains("keeping the old generation"), "{message}");
    }

    /// A worker whose warm hook refuses to initialise. It proves the loader
    /// runs the hook and treats a refusal as a refused generation.
    const WARM_WORKER: &str = r#"
#include "hotreload.h"
#ifdef _WIN32
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif
uint64_t hot_reload_abi(void) { return HOT_RELOAD_ABI; }
uint32_t hot_reload_protocol(void) { return HOT_RELOAD_PROTOCOL; }
hot_reload_buffer_t hot_reload_dispatch(const uint8_t *request, size_t len) {
    (void)request; (void)len;
    hot_reload_buffer_t buffer = {0, 0, 0, 1};
    return buffer;
}
void hot_reload_free(hot_reload_buffer_t buffer) { (void)buffer; }
/* The header does not declare warm yet; export it explicitly. */
EXPORT int32_t hot_reload_warm(void) { return 9; }
"#;

    fn compiler() -> Option<std::ffi::OsString> {
        if let Some(explicit) = std::env::var_os("CC") {
            return Some(explicit);
        }
        for candidate in ["cc", "gcc", "clang"] {
            if std::process::Command::new(candidate)
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success())
            {
                return Some(candidate.into());
            }
        }
        None
    }

    #[test]
    fn a_refused_warm_hook_is_a_named_refusal() {
        let Some(compiler) = compiler() else {
            eprintln!("skipping warm hook test: no C compiler on PATH (set CC to require it)");
            return;
        };
        let root = std::env::temp_dir().join(format!(
            "hotreload-warm-{}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        fs::create_dir_all(&root).unwrap();
        let source = root.join("warm_worker.c");
        fs::write(&source, WARM_WORKER).unwrap();
        let library = root.join(format!("warm_worker{}", std::env::consts::DLL_SUFFIX));
        let mut command = std::process::Command::new(compiler);
        command.arg("-shared");
        if !cfg!(windows) {
            command.arg("-fPIC");
        }
        let status = command
            .arg("-O1")
            .arg("-I")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("include"))
            .arg("-o")
            .arg(&library)
            .arg(&source)
            .output()
            .expect("run the C compiler");
        assert!(
            status.status.success(),
            "the warm fixture did not build: {}",
            String::from_utf8_lossy(&status.stderr)
        );

        let error = Generation::load_staged(&library).expect_err("warm must refuse");

        assert!(matches!(error, LoadError::Warm(9)), "got {error:?}");
        let _ = fs::remove_dir_all(&root);
    }
}
