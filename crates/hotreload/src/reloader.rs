//! Atomic generation replacement.
//!
//! [`Reloader`] keeps one current [`Generation`] behind an `Arc`. A request
//! clones the current generation before calling it, so a swap can happen at
//! any point without shortening the life of an in-flight request. The old
//! library is dropped only after the last clone is released.
//!
//! A failed load leaves the previous generation serving. That is the property
//! a development loop needs: a typo must not take the app down.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::loader::{Generation, HandleError, LoadError};
use crate::protocol::{Request, Response};

/// A source of generated responses.
///
/// [`Reloader`] implements this for a real dynamic library. A framework
/// adapter can depend on the trait while a test supplies a fake, without
/// opening a library.
pub trait GenerationSource: Send + Sync {
    /// Handle one request through the current generation.
    fn handle(&self, request: Request) -> Result<Response, HandleError>;
}

/// The current generation plus the artifact path most recently loaded.
pub struct Reloader {
    state: Mutex<State>,
}

struct State {
    path: PathBuf,
    current: Arc<Generation>,
}

impl std::fmt::Debug for Reloader {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        formatter
            .debug_struct("Reloader")
            .field("path", &state.path)
            .field("generation", &state.current)
            .finish()
    }
}

impl Reloader {
    /// Load the first generation from `path`.
    ///
    /// The artifact is copied to a unique staging path before loading, so the
    /// original stays replaceable even on Windows.
    pub fn open(path: impl Into<PathBuf>) -> Result<Reloader, LoadError> {
        let path = path.into();
        let generation = Arc::new(Generation::load_staged(&path)?);
        Ok(Reloader {
            state: Mutex::new(State {
                path,
                current: generation,
            }),
        })
    }

    /// The artifact path most recently loaded.
    pub fn path(&self) -> PathBuf {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .path
            .clone()
    }

    /// A snapshot of the current generation.
    pub fn current(&self) -> Arc<Generation> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(&state.current)
    }

    /// Rebuild-less reload from the same artifact path.
    ///
    /// The new library is opened before the lock is taken; if it is invalid,
    /// nothing is swapped.
    pub fn reload(&self) -> Result<Arc<Generation>, LoadError> {
        self.reload_from(self.path())
    }

    /// Load `path` and make it current if it passes validation.
    ///
    /// The old generation is dropped after the lock is released, so its
    /// unload cannot block a concurrent request behind the mutex.
    pub fn reload_from(&self, path: impl AsRef<Path>) -> Result<Arc<Generation>, LoadError> {
        let path = path.as_ref().to_path_buf();
        let generation = Arc::new(Generation::load_staged(&path)?);
        let old = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let old = std::mem::replace(&mut state.current, Arc::clone(&generation));
            state.path = path;
            old
        };
        drop(old);
        Ok(generation)
    }

    /// Handle a request through a snapshot of the current generation.
    pub fn handle(&self, request: Request) -> Result<Response, HandleError> {
        self.current().handle(request)
    }
}

impl GenerationSource for Reloader {
    fn handle(&self, request: Request) -> Result<Response, HandleError> {
        Reloader::handle(self, request)
    }
}
