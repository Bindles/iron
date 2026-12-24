//! Loading and calling a worker generation.
//!
//! A [`Generation`] owns one loaded library. Hosts should normally use
//! [`Reloader`](crate::Reloader), which stages a link to each build and swaps
//! generations atomically; this module exposes the raw loader for hosts with
//! their own loading policy.

use std::ffi::c_void;
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::guest::{self, Buffer, EmitFn};
use crate::manifest::{ManifestError, WorkerManifest, MAX_MANIFEST_BYTES};
use crate::platform::{LibraryError, LibraryHandle, UnloadTracker};
use crate::protocol::{
    self, CodecError, Request, Response, StreamEvent, StreamReader, MIN_PROTOCOL_VERSION,
    PROTOCOL_VERSION,
};
use crate::spec;
use crate::staging::{ArtifactIdentity, StageError, StagedArtifact};

const ABI_SYMBOL: &[u8] = b"hot_reload_abi\0";
const PROTOCOL_SYMBOL: &[u8] = b"hot_reload_protocol\0";
const DISPATCH_SYMBOL: &[u8] = b"hot_reload_dispatch\0";
const STREAM_SYMBOL: &[u8] = b"hot_reload_dispatch_stream\0";
const FREE_SYMBOL: &[u8] = b"hot_reload_free\0";
/// An optional hook. A worker that owns a runtime, a thread pool or a
/// connection can export it; the host calls it after the last request is done
/// and before the library is unloaded.
const SHUTDOWN_SYMBOL: &[u8] = b"hot_reload_shutdown\0";
/// An optional hook. A worker that has work to do before the first request
/// (a runtime, a router, a connection) exports it; 0 means ready.
const WARM_SYMBOL: &[u8] = b"hot_reload_warm\0";
/// An optional versioned JSON worker manifest.
const MANIFEST_SYMBOL: &[u8] = b"hot_reload_manifest\0";
/// Legacy optional read-only route listing. A worker that exports it returns
/// the same buffer convention as dispatch, containing one route per line. It
/// is a fallback when `hot_reload_manifest` is absent.
const ROUTES_SYMBOL: &[u8] = b"hot_reload_routes\0";
/// Bound the route listing a worker can return. A listing is a diagnostic,
/// not a response body; an oversized listing is ignored.
const MAX_ROUTES_BYTES: usize = 64 * 1024;

/// How long a generation's shutdown hook may run before the host abandons the
/// unload. A stuck hook leaks one mapping; it never blocks the swap.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

type AbiFn = unsafe extern "C" fn() -> u64;
type ProtocolFn = unsafe extern "C" fn() -> u32;
type DispatchFn = unsafe extern "C" fn(*const u8, usize) -> Buffer;
type StreamFn = unsafe extern "C" fn(*const u8, usize, Option<EmitFn>, *mut c_void) -> i32;
type FreeFn = unsafe extern "C" fn(Buffer);
type ShutdownFn = unsafe extern "C" fn() -> usize;
type WarmFn = unsafe extern "C" fn() -> i32;
type RoutesFn = unsafe extern "C" fn() -> Buffer;
type ManifestFn = unsafe extern "C" fn() -> Buffer;

/// A failure while opening or validating a worker library.
#[derive(Debug)]
pub enum LoadError {
    /// The dynamic loader could not open the file.
    Open(LibraryError),
    /// A required export was missing.
    Symbol(&'static str, LibraryError),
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
    /// The worker could not be staged for loading, or its source changed
    /// after staging (the named `artifact-changed-in-place` error).
    Stage(StageError),
    /// The worker's optional warm hook refused to initialise.
    Warm(i32),
    /// The worker exported a manifest that failed validation.
    Manifest(ManifestError),
    /// A candidate failed its configured health gate and was not published.
    Health {
        /// The HTTP method of the health probe.
        method: String,
        /// The request path of the health probe.
        path: String,
        /// The number of probes attempted.
        attempts: u32,
        /// The last failure detail.
        detail: String,
    },
    /// The configured loaded-generation cap is reached.
    GenerationLimit {
        /// The number of generations already loaded.
        loaded: u64,
        /// The configured cap; zero means unlimited.
        limit: u64,
    },
    /// A retired image is still mapped, so the next generation is refused.
    StillMapped {
        /// The staged path that is still mapped.
        path: PathBuf,
    },
    /// A canary operation was requested when no canary is ready.
    NoCanary,
    /// The canary changed while its promotion health check was running.
    CanaryChanged,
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
            LoadError::Manifest(error) => write!(formatter, "worker manifest: {error}"),
            LoadError::Health {
                method,
                path,
                attempts,
                detail,
            } => write!(
                formatter,
                "health check {method} {path} failed after {attempts} attempt(s): {detail}"
            ),
            LoadError::GenerationLimit { loaded, limit } => write!(
                formatter,
                "generation limit reached: {loaded} generation(s) loaded, cap is {limit}; restart the host"
            ),
            LoadError::StillMapped { path } => write!(
                formatter,
                "old generation is still mapped at {}; refusing to load the next generation",
                path.display()
            ),
            LoadError::NoCanary => write!(formatter, "no canary generation is ready"),
            LoadError::CanaryChanged => write!(
                formatter,
                "the canary changed while its health check was running; retry"
            ),
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LoadError::Open(error) | LoadError::Symbol(_, error) => Some(error),
            LoadError::Stage(error) => Some(error),
            LoadError::AbiMismatch { .. }
            | LoadError::ProtocolMismatch { .. }
            | LoadError::Warm(_)
            | LoadError::Manifest(_)
            | LoadError::Health { .. }
            | LoadError::GenerationLimit { .. }
            | LoadError::StillMapped { .. }
            | LoadError::NoCanary
            | LoadError::CanaryChanged => None,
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
        }
    }
}

impl std::error::Error for HandleError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            HandleError::Codec(error) => Some(error),
            HandleError::Guest(_) | HandleError::InvalidBuffer | HandleError::StreamProtocol(_) => {
                None
            }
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
    library: Option<LibraryHandle>,
    dispatch: DispatchFn,
    stream: Option<StreamFn>,
    free: FreeFn,
    // The optional reclaim hook, copied out while the library is loaded.
    shutdown: Option<ShutdownFn>,
    abi: u64,
    protocol: u32,
    staged: Option<PathBuf>,
    // Optional versioned worker manifest read once after the warm hook.
    manifest: Option<WorkerManifest>,
    // Canonical sorted route listing from the manifest or legacy export.
    routes: Option<Vec<String>>,
    // Unique route paths for browser route scoping.
    route_paths: Vec<String>,
    route_fingerprint: Option<u64>,
    // Present when a Reloader tracks this generation for in-flight accounting.
    live: Option<Arc<AtomicU64>>,
    // Present when a Reloader checks old images before the next load.
    unloads: Option<Arc<UnloadTracker>>,
}

impl fmt::Debug for Generation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Generation")
            .field("abi", &format_args!("{:#018x}", self.abi))
            .field("protocol", &self.protocol)
            .field("staged", &self.staged)
            .field(
                "manifest",
                &self
                    .manifest
                    .as_ref()
                    .map(|manifest| manifest.schema_version),
            )
            .field("routes", &self.routes.as_ref().map(|routes| routes.len()))
            .finish_non_exhaustive()
    }
}

impl Generation {
    /// Load a library in place.
    ///
    /// On Windows a loaded DLL cannot be replaced; prefer
    /// [`Reloader`](crate::reloader::Reloader), which loads a staged link. This
    /// constructor is for hosts that already build to a unique path.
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
        unsafe { Generation::open(path.as_ref(), None, None) }
    }

    /// Load a unique staged link or copy of `path`, leaving the artifact unlocked.
    ///
    /// This is what [`Reloader`] uses so a running Windows host does not pin
    /// the file cargo is about to replace.
    /// Adopt a snapshot that [`staging::stage_snapshot`](crate::staging::stage_snapshot)
    /// already made. The caller hashes these exact bytes before loading, so the
    /// signature describes the image that is mapped, not the source file.
    ///
    /// The source snapshot is checked before the library opens and again after
    /// it opens. A mismatch removes the staged name and returns the named
    /// `artifact-changed-in-place` error, so unknown bytes are never served.
    ///
    /// # Requires
    ///
    /// `staged` names a trusted dynamic library built against the hotreload C
    /// ABI, and the caller permits it to be removed after a failed load or
    /// when the generation is dropped.
    ///
    /// # Ensures
    ///
    /// On `Ok`, the generation was loaded from `staged` and owns that staged
    /// name. On `Err`, the staged link is removed and no library stays loaded.
    ///
    /// # Panics
    ///
    /// Never panics in Rust; validation errors are returned as [`LoadError`].
    ///
    /// # Effects
    ///
    /// Checks the snapshot before and after opening, maps `staged` into the
    /// process, tracks unloads and, on `Err`, discards the staged file.
    ///
    /// # Termination
    ///
    /// Returns after validation and the optional warm hook.
    pub(crate) fn adopt_staged(
        staged: &StagedArtifact,
        unloads: Option<Arc<UnloadTracker>>,
        expected_identity: Option<ArtifactIdentity>,
    ) -> Result<Generation, LoadError> {
        staged.verify().map_err(LoadError::Stage)?;
        #[cfg(windows)]
        if let Some(expected) = expected_identity {
            staged.verify_identity(expected).map_err(LoadError::Stage)?;
        }
        #[cfg(not(windows))]
        let _ = expected_identity;
        let path = staged.path();
        // SAFETY: the path came from this crate's staging step, and the caller
        // asked for it to be loaded.
        let generation = match unsafe { Generation::open(path, Some(path.to_path_buf()), unloads) }
        {
            Ok(generation) => generation,
            Err(error) => {
                staged.discard();
                return Err(error);
            }
        };
        if let Err(error) = staged.verify() {
            drop(generation);
            return Err(LoadError::Stage(error));
        }
        #[cfg(windows)]
        if let Some(expected) = expected_identity {
            if let Err(error) = staged.verify_identity(expected) {
                drop(generation);
                return Err(LoadError::Stage(error));
            }
        }
        Ok(generation)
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
        let staged = crate::staging::stage_snapshot(path.as_ref()).map_err(LoadError::Stage)?;
        let expected_identity = crate::staging::artifact_identity(staged.path()).ok();
        Generation::adopt_staged(&staged, None, expected_identity)
    }

    unsafe fn open(
        path: &Path,
        staged: Option<PathBuf>,
        unloads: Option<Arc<UnloadTracker>>,
    ) -> Result<Generation, LoadError> {
        // SAFETY: the caller promised the library is trusted and compatible.
        let library = unsafe { LibraryHandle::open(path) }.map_err(LoadError::Open)?;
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
        let manifest_fn = match unsafe { library.get::<ManifestFn>(MANIFEST_SYMBOL) } {
            // SAFETY: optional zero-argument symbol with the buffer contract.
            Ok(symbol) => Some(*symbol),
            Err(_) => None,
        };
        let manifest = match manifest_fn {
            Some(manifest_fn) => match read_manifest(manifest_fn, free) {
                Ok(manifest) => Some(manifest),
                Err(error) => {
                    // The warm hook may have built a runtime; reclaim it while
                    // the library is still mapped before refusing the load.
                    if let Some(shutdown) = shutdown {
                        // SAFETY: no request has been dispatched to this
                        // generation and the library is still loaded.
                        unsafe { shutdown() };
                    }
                    return Err(error);
                }
            },
            None => None,
        };
        let (routes, route_paths) = if let Some(manifest) = &manifest {
            (Some(manifest.route_listing()), manifest.route_paths())
        } else {
            let routes_fn = match unsafe { library.get::<RoutesFn>(ROUTES_SYMBOL) } {
                // SAFETY: optional zero-argument symbol with the buffer contract.
                Ok(symbol) => Some(*symbol),
                Err(_) => None,
            };
            let routes = routes_fn.and_then(|routes_fn| read_routes(routes_fn, free));
            let route_paths = routes
                .as_ref()
                .map(|routes| legacy_route_paths(routes))
                .unwrap_or_default();
            (routes, route_paths)
        };
        let route_fingerprint = routes.as_ref().map(|routes| fingerprint_routes(routes));
        Ok(Generation {
            library: Some(library),
            dispatch,
            stream,
            free,
            shutdown,
            abi,
            protocol,
            staged,
            manifest,
            routes,
            route_paths,
            route_fingerprint,
            live: None,
            unloads,
        })
    }

    /// The validated worker manifest, when the worker exports
    /// `hot_reload_manifest`.
    pub fn manifest(&self) -> Option<&WorkerManifest> {
        self.manifest.as_ref()
    }

    /// Migration names declared by the manifest, in declaration order.
    pub fn migrations(&self) -> &[String] {
        self.manifest
            .as_ref()
            .map(|manifest| manifest.migrations.as_slice())
            .unwrap_or(&[])
    }

    /// Unique route paths declared by the manifest or legacy route export,
    /// for browser route scoping.
    pub fn route_paths(&self) -> &[String] {
        &self.route_paths
    }

    /// The sorted, unique route listing recorded at load, when the worker
    /// exports `hot_reload_manifest` or `hot_reload_routes`. `None` means the
    /// worker does not export a listing; `Some(&[])` means it reported an
    /// empty route table.
    pub fn routes(&self) -> Option<&[String]> {
        self.routes.as_deref()
    }

    /// The number of routes recorded at load; zero when no listing was
    /// exported.
    pub fn route_count(&self) -> usize {
        self.routes.as_ref().map_or(0, Vec::len)
    }

    /// The stable FNV-1a fingerprint of the sorted route listing, when one was
    /// exported.
    pub fn route_fingerprint(&self) -> Option<u64> {
        self.route_fingerprint
    }

    /// Start tracking this generation in a Reloader's live counter. The
    /// matching drop decrements the counter once, after the last Arc is gone.
    pub(crate) fn track_live(&mut self, live: Arc<AtomicU64>) {
        live.fetch_add(1, Ordering::Relaxed);
        self.live = Some(live);
    }

    /// The worker's ABI fingerprint.
    pub fn abi(&self) -> u64 {
        self.abi
    }

    /// The worker's protocol version.
    pub fn protocol(&self) -> u32 {
        self.protocol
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

    /// Whether this generation exports the v2 streaming symbol.
    ///
    /// A v1 worker returns false; [`Generation::dispatch_stream`] then falls
    /// back to the buffered call and emits one head and one body chunk.
    pub fn supports_streaming(&self) -> bool {
        self.stream.is_some()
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
}

struct EmitState<F> {
    reader: StreamReader,
    emit: F,
    failed: Option<String>,
}

unsafe extern "C" fn emit_trampoline<F>(context: *mut c_void, bytes: *const u8, len: usize) -> i32
where
    F: FnMut(StreamEvent) -> bool,
{
    if context.is_null() || (bytes.is_null() && len != 0) {
        return -1;
    }
    let state = unsafe { &mut *context.cast::<EmitState<F>>() };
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
        if let Some(live) = self.live.take() {
            live.fetch_sub(1, Ordering::Relaxed);
        }
        // This runs only when the last `Arc<Generation>` is gone, so no request
        // can still be inside the library. Reclaim the worker's own state
        // before unloading: a runtime, thread pool or buffer that lives in the
        // library must stop while its code is still mapped.
        let mut leaked = false;
        if let Some(shutdown) = self.shutdown.take() {
            // Run the hook on this thread when it is not inside a Tokio
            // runtime. A current-thread runtime can only be shut down by its
            // owner thread; running the hook on a spawned thread blocks that
            // owner and deadlocks on Linux. When this thread is inside a
            // runtime, fall back to a plain spawned thread (the runtime-context
            // case, rare and tested separately).
            let in_rt = tokio::runtime::Handle::try_current().is_ok();
            let finished = if in_rt {
                run_shutdown_within(shutdown, SHUTDOWN_TIMEOUT)
            } else {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                    shutdown()
                }));
                result.is_ok()
            };
            if !finished {
                // The hook is still running. Unloading now would free code it
                // is executing, so keep the mapping instead. One deliberately
                // leaked generation is a bounded cost; a use-after-free is not.
                if let Some(library) = self.library.take() {
                    std::mem::forget(library);
                }
                leaked = true;
                eprintln!(
                    "hotreload: shutdown hook did not finish in {} ms; keeping the generation mapped",
                    SHUTDOWN_TIMEOUT.as_millis()
                );
            }
        }
        if !leaked {
            // Dropping the handle unloads the image on every OS.
            self.library.take();
        }
        if let Some(path) = self.staged.take() {
            let still_mapped = leaked || crate::platform::library_is_mapped(&path);
            if still_mapped {
                if !leaked {
                    eprintln!(
                        "hotreload: old generation is still mapped at {}; keeping its staged file",
                        path.display()
                    );
                }
                if let Some(unloads) = &self.unloads {
                    unloads.record(path);
                }
            } else {
                let _ = crate::platform::remove_library_file(&path);
            }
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

/// Copy and validate the optional manifest out of the worker while it is
/// loaded.
fn read_manifest(manifest_fn: ManifestFn, free: FreeFn) -> Result<WorkerManifest, LoadError> {
    // SAFETY: the symbol's declared signature is the manifest buffer contract.
    let buffer = unsafe { manifest_fn() };
    let guard = BufferGuard { buffer, free };
    let status = guard.buffer.status();
    if status != guest::STATUS_OK {
        return Err(LoadError::Manifest(ManifestError::ExportStatus(status)));
    }
    let (ptr, len) = guard.buffer.parts();
    if ptr.is_null() && len != 0 {
        return Err(LoadError::Manifest(ManifestError::ExportShape(
            "null pointer with a non-zero length".into(),
        )));
    }
    if len > MAX_MANIFEST_BYTES {
        return Err(LoadError::Manifest(ManifestError::InvalidJson(format!(
            "manifest is {len} bytes; the limit is {MAX_MANIFEST_BYTES} bytes"
        ))));
    }
    // SAFETY: the guard keeps the worker allocation live until after parse.
    let bytes = if len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    };
    WorkerManifest::parse_json(bytes).map_err(LoadError::Manifest)
}

/// Extract unique pathnames from a legacy newline-separated route listing.
fn legacy_route_paths(routes: &[String]) -> Vec<String> {
    let mut paths = Vec::new();
    for line in routes {
        let mut parts = line.split_whitespace();
        let first = parts.next().unwrap_or("");
        let path = if first.starts_with('/') {
            first
        } else {
            parts.next().unwrap_or("")
        };
        if path.starts_with('/') && !paths.iter().any(|existing| existing == path) {
            paths.push(path.to_string());
        }
    }
    paths
}

/// Copy the optional route listing out of the worker while it is loaded.
/// Invalid status, non-UTF-8, oversize or a null non-empty buffer is treated
/// as no listing rather than failing the generation.
fn read_routes(routes_fn: RoutesFn, free: FreeFn) -> Option<Vec<String>> {
    // SAFETY: the symbol's declared signature is the route-listing contract.
    let buffer = unsafe { routes_fn() };
    let guard = BufferGuard { buffer, free };
    if guard.buffer.status() != guest::STATUS_OK {
        return None;
    }
    let (ptr, len) = guard.buffer.parts();
    if ptr.is_null() {
        return (len == 0).then(Vec::new);
    }
    if len > MAX_ROUTES_BYTES {
        return None;
    }
    // SAFETY: the guard keeps the worker allocation live until after copy.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    let text = std::str::from_utf8(bytes).ok()?;
    let mut routes: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    routes.sort();
    routes.dedup();
    Some(routes)
}

/// Stable FNV-1a fingerprint over sorted unique routes. This value is shown
/// in status and is stable across builds on every platform.
pub(crate) fn fingerprint_routes(routes: &[String]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for route in routes {
        for byte in route.bytes().chain(std::iter::once(b'\n')) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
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
    use std::fs;
    use std::sync::atomic::Ordering;

    #[test]
    fn loading_a_missing_library_is_an_open_error() {
        let missing = std::env::temp_dir().join(format!(
            "hotreload-does-not-exist{}",
            crate::platform::library_suffix()
        ));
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

    #[test]
    fn display_explains_a_still_mapped_old_generation() {
        let message = LoadError::StillMapped {
            path: PathBuf::from("old-generation.so"),
        }
        .to_string();
        assert!(message.contains("still mapped"), "{message}");
        assert!(message.contains("old-generation.so"), "{message}");
        assert!(
            message.contains("refusing to load the next generation"),
            "{message}"
        );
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
        let library = root.join(format!("warm_worker{}", crate::platform::library_suffix()));
        let mut command = std::process::Command::new(compiler);
        command.arg("-shared");
        if let Some(flag) = crate::platform::c_shared_library_flag() {
            command.arg(flag);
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
