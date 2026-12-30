//! Pure host status transitions for the hot-reload live refresh.
//!
//! The development host keeps one status snapshot and applies build and
//! refresh events to it under a lock. This crate is the executable spec for
//! those transitions, plus the error truncation rule. Every public function is
//! total, panic-free, and free of I/O, clocks, locks and global state.
//!
//! `hotreload-axum` calls [`step`] for each status change and serializes the
//! snapshot to the browser client. Host-only fields (`session`, `last_reload`
//! and `trace_tag`) stay in the host and are not part of [`Status`]. The
//! browser client decision tables live in `hotreload-axum::decisions`; bounded
//! Kani harnesses for this crate live in `verification/kani/src/live_plan.rs`.

/// The largest build or runtime error kept in a status snapshot, in bytes.
pub const MAX_ERROR_BYTES: usize = 16 * 1024;

/// The suffix appended to a truncated error message.
pub const TRUNCATED_SUFFIX: &str = "\n… (truncated)";

/// Why the generation changed: a full page reload or a stylesheet swap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// A full document refresh: try an in-place body swap, else reload.
    #[default]
    Reload,
    /// A stylesheet-only refresh: swap stylesheet links in place.
    Styles,
}

impl Mode {
    /// The JSON value for the `mode` field.
    ///
    /// # Requires
    /// None. Every [`Mode`] value is accepted.
    ///
    /// # Ensures
    /// Returns `"reload"` for [`Mode::Reload`] and `"styles"` for
    /// [`Mode::Styles`]. The result is one of those two static strings.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None. This is a pure mapping.
    ///
    /// # Termination
    /// Returns after one match.
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Reload => "reload",
            Mode::Styles => "styles",
        }
    }
}

/// What changed for a reload generation. `Markup` may patch in place;
/// `Asset` and `Build` replace the document and run its scripts again;
/// `Style` swaps stylesheet links.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Change {
    /// A successful rebuild published a new generation.
    #[default]
    Build,
    /// A non-CSS asset refresh.
    Asset,
    /// A template or markup refresh.
    Markup,
    /// A template and stylesheet refresh in one generation.
    MarkupStyle,
    /// A stylesheet-only refresh.
    Style,
}

impl Change {
    /// The JSON value for the `change` field.
    ///
    /// # Requires
    /// None. Every [`Change`] value is accepted.
    ///
    /// # Ensures
    /// Returns `"build"`, `"asset"`, `"markup"`, `"markup-style"` or
    /// `"style"`, one distinct string per variant.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None. This is a pure mapping.
    ///
    /// # Termination
    /// Returns after one match.
    pub fn as_str(self) -> &'static str {
        match self {
            Change::Build => "build",
            Change::Asset => "asset",
            Change::Markup => "markup",
            Change::MarkupStyle => "markup-style",
            Change::Style => "style",
        }
    }
}

/// The part of the development host's status snapshot that transitions own.
///
/// Host-only values (`session`, `last_reload`, `trace_tag`) stay in the host
/// and are not part of this snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// The build generation. Zero at start, plus one after each refresh.
    pub generation: u64,
    /// True between [`Transition::Begin`] and a build result.
    pub building: bool,
    /// The last build failure, truncated to [`MAX_ERROR_BYTES`] plus suffix.
    pub error: Option<String>,
    /// The last runtime error from the serving generation.
    pub runtime_error: Option<String>,
    /// The elapsed time of the last successful or finished build, in
    /// milliseconds.
    pub last_build_ms: Option<u64>,
    /// Why the generation last changed.
    pub mode: Mode,
    /// What changed for the last generation.
    pub change: Change,
    /// URL pathnames whose view changed for the latest markup generation. An
    /// empty list means every page may have changed.
    pub paths: Vec<String>,
    /// Monotonic id shared by the status events of one reload generation.
    pub trace_reload_id: u64,
}

/// One host status event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transition {
    /// A build started. Clears the build error and keeps the runtime error.
    Begin,
    /// A build succeeded with the given elapsed milliseconds and the sanitized
    /// route scope for the new generation.
    Success {
        /// Elapsed build time in milliseconds.
        last_build_ms: u64,
        /// Sanitized URL pathnames for the new markup generation.
        paths: Vec<String>,
    },
    /// A candidate load finished without a published generation change.
    CanaryLoaded {
        /// Elapsed time in milliseconds.
        last_build_ms: u64,
    },
    /// A rebuild finished with unchanged artifact bytes, so no swap happened.
    ArtifactUnchanged {
        /// Elapsed time in milliseconds.
        last_build_ms: u64,
    },
    /// A build failed with the given compiler output.
    Failure {
        /// Compiler output, truncated on a character boundary.
        error: String,
    },
    /// The serving generation reported a panic or failed request.
    RuntimeError {
        /// Panic text or error message, truncated on a character boundary.
        message: String,
    },
    /// A template or non-CSS asset refresh. Waits during a build.
    Bump,
    /// A template refresh for every page or for the given sanitized pathnames.
    /// Waits during a build.
    Markup {
        /// Sanitized URL pathnames for the new markup generation.
        paths: Vec<String>,
    },
    /// A template plus stylesheet refresh in one generation. Waits during a
    /// build.
    MarkupStyles {
        /// Sanitized URL pathnames for the new markup generation.
        paths: Vec<String>,
    },
    /// A stylesheet-only refresh. Waits during a build.
    Styles,
}

/// The next status and whether the host should publish it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepOutcome {
    /// The status after the transition.
    pub status: Status,
    /// False only when the transition had no effect: `Bump`, `Markup`,
    /// `MarkupStyles` or `Styles` during a build, or `RuntimeError` with the
    /// stored message.
    pub applied: bool,
}

/// Apply one status transition.
///
/// # Requires
/// None. Every [`Status`] and every [`Transition`] is accepted. The caller
/// owns the status lock, the subscriber list and the route pathname
/// sanitizer; the `paths` in a transition are stored as given.
///
/// # Ensures
/// - `Begin`: `building` becomes true and `error` becomes `None`; every other
///   field is kept. `applied` is true.
/// - `Success`: `generation` and `trace_reload_id` are each
///   `old.saturating_add(1)`, `building` is false, `error` and `runtime_error`
///   are `None`, `mode` is [`Mode::Reload`], `change` is [`Change::Build`],
///   `paths` is the given list and `last_build_ms` is the given value.
///   `applied` is true.
/// - `CanaryLoaded` and `ArtifactUnchanged`: `building` is false, `error` is
///   `None` and `last_build_ms` is the given value; the generation, trace id,
///   runtime error, mode, change and paths are kept. `applied` is true.
/// - `Failure`: `building` is false and `error` is the message truncated by
///   [`truncate_error`]; every other field is kept. `applied` is true.
/// - `RuntimeError`: the message is truncated. If it equals the stored runtime
///   error, the status is unchanged and `applied` is false. Otherwise
///   `runtime_error` becomes the truncated message and every other field is
///   kept. `applied` is true.
/// - `Bump`, `Markup`, `MarkupStyles` and `Styles`: if `building` is true, the
///   status is unchanged and `applied` is false. Otherwise `generation` and
///   `trace_reload_id` are each `old.saturating_add(1)`, `mode` is
///   [`Mode::Reload`] for `Bump`, `Markup` and `MarkupStyles`, and
///   [`Mode::Styles`] for `Styles`; `change` is [`Change::Asset`],
///   [`Change::Markup`], [`Change::MarkupStyle`] and [`Change::Style`]
///   respectively. `paths` is cleared for `Bump` and `Styles` and set to the
///   given list for `Markup` and `MarkupStyles`. The error fields, `building`
///   and `last_build_ms` are kept. `applied` is true.
///
/// Only `Success`, `Bump`, `Markup`, `MarkupStyles` and `Styles` can change
/// the generation. A failed build, a runtime error, a candidate load and an
/// unchanged artifact never change it. A refresh during a build waits for the
/// build result.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. The function allocates only when a message is truncated.
///
/// # Termination
/// The only loop is in [`truncate_error_to`]; it moves left by at least one
/// byte per step and stops at a character boundary, so it ends after at most
/// the message's byte length.
pub fn step(status: &Status, transition: Transition) -> StepOutcome {
    let mut next = status.clone();
    match transition {
        Transition::Begin => {
            next.building = true;
            next.error = None;
            StepOutcome {
                status: next,
                applied: true,
            }
        }
        Transition::Success {
            last_build_ms,
            paths,
        } => {
            next.building = false;
            next.error = None;
            next.runtime_error = None;
            next.mode = Mode::Reload;
            next.change = Change::Build;
            next.paths = paths;
            next.generation = next.generation.saturating_add(1);
            next.trace_reload_id = next.trace_reload_id.saturating_add(1);
            next.last_build_ms = Some(last_build_ms);
            StepOutcome {
                status: next,
                applied: true,
            }
        }
        Transition::CanaryLoaded { last_build_ms }
        | Transition::ArtifactUnchanged { last_build_ms } => {
            next.building = false;
            next.error = None;
            next.last_build_ms = Some(last_build_ms);
            StepOutcome {
                status: next,
                applied: true,
            }
        }
        Transition::Failure { error } => {
            next.building = false;
            next.error = Some(truncate_error(error));
            StepOutcome {
                status: next,
                applied: true,
            }
        }
        Transition::RuntimeError { message } => {
            let message = truncate_error(message);
            if next.runtime_error.as_deref() == Some(message.as_str()) {
                return StepOutcome {
                    status: next,
                    applied: false,
                };
            }
            next.runtime_error = Some(message);
            StepOutcome {
                status: next,
                applied: true,
            }
        }
        Transition::Bump => {
            if next.building {
                return StepOutcome {
                    status: next,
                    applied: false,
                };
            }
            next.mode = Mode::Reload;
            next.change = Change::Asset;
            next.paths.clear();
            next.generation = next.generation.saturating_add(1);
            next.trace_reload_id = next.trace_reload_id.saturating_add(1);
            StepOutcome {
                status: next,
                applied: true,
            }
        }
        Transition::Markup { paths } => {
            if next.building {
                return StepOutcome {
                    status: next,
                    applied: false,
                };
            }
            next.mode = Mode::Reload;
            next.change = Change::Markup;
            next.paths = paths;
            next.generation = next.generation.saturating_add(1);
            next.trace_reload_id = next.trace_reload_id.saturating_add(1);
            StepOutcome {
                status: next,
                applied: true,
            }
        }
        Transition::MarkupStyles { paths } => {
            if next.building {
                return StepOutcome {
                    status: next,
                    applied: false,
                };
            }
            next.mode = Mode::Reload;
            next.change = Change::MarkupStyle;
            next.paths = paths;
            next.generation = next.generation.saturating_add(1);
            next.trace_reload_id = next.trace_reload_id.saturating_add(1);
            StepOutcome {
                status: next,
                applied: true,
            }
        }
        Transition::Styles => {
            if next.building {
                return StepOutcome {
                    status: next,
                    applied: false,
                };
            }
            next.mode = Mode::Styles;
            next.change = Change::Style;
            next.paths.clear();
            next.generation = next.generation.saturating_add(1);
            next.trace_reload_id = next.trace_reload_id.saturating_add(1);
            StepOutcome {
                status: next,
                applied: true,
            }
        }
    }
}

/// Truncate an error message to [`MAX_ERROR_BYTES`] on a character boundary
/// and append [`TRUNCATED_SUFFIX`].
///
/// # Requires
/// None. Any string is accepted.
///
/// # Ensures
/// Equivalent to `truncate_error_to(error, MAX_ERROR_BYTES)`.
///
/// # Panics
/// Never.
///
/// # Effects
/// Allocates a new string only when the message is longer than
/// [`MAX_ERROR_BYTES`]; otherwise returns the input unchanged.
///
/// # Termination
/// See [`truncate_error_to`].
pub fn truncate_error(error: String) -> String {
    truncate_error_to(error, MAX_ERROR_BYTES)
}

/// Truncate an error message to at most `max_bytes` bytes on a character
/// boundary and append [`TRUNCATED_SUFFIX`].
///
/// # Requires
/// None. Any string and any `max_bytes` are accepted.
///
/// # Ensures
/// - If `error.len() <= max_bytes`, returns `error` unchanged.
/// - Otherwise returns the prefix of `error` that ends at the largest
///   character boundary less than or equal to `max_bytes`, followed by
///   [`TRUNCATED_SUFFIX`].
/// - The result is valid UTF-8, has a prefix of at most `max_bytes` bytes,
///   is at most `max_bytes + TRUNCATED_SUFFIX.len()` bytes long, and ends
///   with [`TRUNCATED_SUFFIX`].
///
/// # Panics
/// Never.
///
/// # Effects
/// Allocates a new string only when `error` is longer than `max_bytes`.
///
/// # Termination
/// The boundary loop starts at `max_bytes` and subtracts one per step. It
/// stops at zero at the latest, because zero is always a character boundary.
pub fn truncate_error_to(mut error: String, max_bytes: usize) -> String {
    if error.len() <= max_bytes {
        return error;
    }
    let mut end = max_bytes;
    while !error.is_char_boundary(end) {
        end -= 1;
    }
    error.truncate(end);
    error.push_str(TRUNCATED_SUFFIX);
    error
}
