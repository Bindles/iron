//! Loading and calling a worker generation.
//!
//! A [`Generation`] owns one loaded library. Hosts should normally use
//! [`Reloader`](crate::Reloader), which stages a copy of each build and swaps
//! generations atomically; this module exposes the raw loader for hosts with
//! their own loading policy.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use libloading::Library;

use crate::guest::{self, Buffer};
use crate::protocol::{self, CodecError, Request, Response};

const ABI_SYMBOL: &[u8] = b"hot_reload_abi\0";
const PROTOCOL_SYMBOL: &[u8] = b"hot_reload_protocol\0";
const DISPATCH_SYMBOL: &[u8] = b"hot_reload_dispatch\0";
const FREE_SYMBOL: &[u8] = b"hot_reload_free\0";

type AbiFn = unsafe extern "C" fn() -> u64;
type ProtocolFn = unsafe extern "C" fn() -> u32;
type DispatchFn = unsafe extern "C" fn(*const u8, usize) -> Buffer;
type FreeFn = unsafe extern "C" fn(Buffer);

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
                "generation protocol {guest} does not match host {host}"
            ),
            LoadError::Stage(error) => {
                write!(formatter, "could not stage the generation: {error}")
            }
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LoadError::Open(error) | LoadError::Symbol(_, error) => Some(error),
            LoadError::Stage(error) => Some(error),
            LoadError::AbiMismatch { .. } | LoadError::ProtocolMismatch { .. } => None,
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
        }
    }
}

impl std::error::Error for HandleError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            HandleError::Codec(error) => Some(error),
            HandleError::Guest(_) | HandleError::InvalidBuffer => None,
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
    free: FreeFn,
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
    /// On Windows a loaded DLL cannot be replaced; prefer [`Reloader`], which
    /// loads a staged copy. This constructor is for hosts that already build
    /// to a unique path.
    ///
    /// # Safety
    ///
    /// The file must be a trusted `cdylib` built against the hotreload C ABI.
    /// The loader checks the magic and protocol exports, but no host can verify
    /// what a library actually does.
    pub unsafe fn load(path: impl AsRef<Path>) -> Result<Generation, LoadError> {
        unsafe { Generation::open(path.as_ref(), None) }
    }

    /// Load a unique copy of `path`, leaving the build artifact unlocked.
    ///
    /// This is what [`Reloader`] uses so a running Windows host does not pin
    /// the file cargo is about to replace.
    pub fn load_staged(path: impl AsRef<Path>) -> Result<Generation, LoadError> {
        let source = path.as_ref();
        let staged = stage(source)?;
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
        if abi != crate::ABI_FINGERPRINT {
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
        if protocol != protocol::PROTOCOL_VERSION {
            return Err(LoadError::ProtocolMismatch {
                host: protocol::PROTOCOL_VERSION,
                guest: protocol,
            });
        }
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
        Ok(Generation {
            library: Some(library),
            dispatch,
            free,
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

    /// Call this generation. The call is synchronous and may block; an async
    /// host should run it on a blocking thread.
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
}

impl Drop for Generation {
    fn drop(&mut self) {
        // Unload before deleting the staged file: Windows keeps a loaded DLL
        // open, and Unix is happy either way.
        self.library.take();
        if let Some(path) = self.staged.take() {
            let _ = fs::remove_file(path);
        }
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

/// Copy `source` to a unique path so cargo can replace the original.
fn stage(source: &Path) -> Result<PathBuf, LoadError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let directory = std::env::temp_dir().join("hotreload-generations");
    fs::create_dir_all(&directory).map_err(LoadError::Stage)?;
    let stem = source
        .file_stem()
        .map(OsString::from)
        .unwrap_or_else(|| OsString::from("generation"));
    let suffix = source
        .extension()
        .map(|extension| {
            let mut name = OsString::from(".");
            name.push(extension);
            name
        })
        .unwrap_or_default();
    let mut name = stem;
    name.push(format!(
        "-{}-{}{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        suffix.to_string_lossy()
    ));
    let staged = directory.join(name);
    fs::copy(source, &staged).map_err(LoadError::Stage)?;
    Ok(staged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_a_missing_library_is_an_open_error() {
        let missing = std::env::temp_dir().join("hotreload-does-not-exist.dll");
        let error = Generation::load_staged(missing).unwrap_err();
        assert!(matches!(error, LoadError::Stage(_)));
    }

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
}
