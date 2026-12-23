//! Pure decision logic for the browser live-refresh client and the host
//! status snapshot.
//!
//! This crate is the executable spec for `hotreload-axum`'s live reload. It
//! uses the contract structure borrowed from Rattle (Requires, Ensures,
//! Panics, Effects, Termination) without a Rattle or AnTT dependency. Every
//! public function is total, panic-free, and free of I/O, clocks, locks and
//! global state.
//!
//! `hotreload-axum` calls [`step`] under its status lock and serializes
//! [`Status`] to the client. The browser client mirrors [`client_step`] in
//! `crates/hotreload-axum/src/live.js`; the shared fixture
//! `crates/hotreload-axum/tests/live_plan_cases.json` keeps both sides in
//! step. Bounded proofs live in `verification/kani/src/live_plan.rs`.

/// The largest build or runtime error kept in a status snapshot, in bytes.
pub const MAX_ERROR_BYTES: usize = 16 * 1024;

/// The suffix appended to a truncated error message.
pub const TRUNCATED_SUFFIX: &str = "\n… (truncated)";

/// Why the generation changed: a full page refresh or a stylesheet swap.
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

/// A snapshot of the development host's build state.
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
    /// The elapsed time of the last successful build, in milliseconds.
    pub last_build_ms: Option<u64>,
    /// Why the generation last changed.
    pub mode: Mode,
}

/// One host status event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transition {
    /// A build started. Clears the build error and keeps the runtime error.
    Begin,
    /// A build succeeded with the given elapsed milliseconds.
    Success { last_build_ms: u64 },
    /// A build failed with the given compiler output.
    Failure { error: String },
    /// The serving generation reported a panic or failed request.
    RuntimeError { message: String },
    /// A template or non-CSS asset refresh. Waits during a build.
    Bump,
    /// A stylesheet-only refresh. Waits during a build.
    Styles,
}

/// The next status and whether the host should publish it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepOutcome {
    /// The status after the transition.
    pub status: Status,
    /// False only when the transition had no effect: `Bump` or `Styles`
    /// during a build, or `RuntimeError` with the stored message.
    pub applied: bool,
}

/// Apply one status transition.
///
/// # Requires
/// None. Every [`Status`] and every [`Transition`] is accepted. The caller
/// owns the status lock and the subscriber list.
///
/// # Ensures
/// - `Begin`: `building` becomes true and `error` becomes `None`; the
///   generation, runtime error, mode and last build time are kept. `applied`
///   is true.
/// - `Success`: `generation` is `old.generation.saturating_add(1)`,
///   `building` is false, `error` and `runtime_error` are `None`, `mode` is
///   [`Mode::Reload`], and `last_build_ms` is the given value. `applied` is
///   true.
/// - `Failure`: `building` is false and `error` is the message truncated by
///   [`truncate_error`]; the generation, runtime error, mode and last build
///   time are kept. `applied` is true.
/// - `RuntimeError`: the message is truncated. If it equals the stored runtime
///   error, the status is unchanged and `applied` is false. Otherwise
///   `runtime_error` becomes the truncated message and every other field is
///   kept. `applied` is true.
/// - `Bump` and `Styles`: if `building` is true, the status is unchanged and
///   `applied` is false. Otherwise `generation` is
///   `old.generation.saturating_add(1)`, `mode` is [`Mode::Reload`] for `Bump`
///   and [`Mode::Styles`] for `Styles`, and the error fields, `building` and
///   `last_build_ms` are kept. `applied` is true.
///
/// Only `Success`, `Bump` and `Styles` can change the generation. A failed
/// build or a runtime error never changes it. A refresh during a build waits
/// for the build result.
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
        Transition::Success { last_build_ms } => {
            next.building = false;
            next.error = None;
            next.runtime_error = None;
            next.mode = Mode::Reload;
            next.generation = next.generation.saturating_add(1);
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
            next.generation = next.generation.saturating_add(1);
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
            next.generation = next.generation.saturating_add(1);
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

/// The parts of a status snapshot that the browser client reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientStatus {
    /// The status generation.
    pub generation: u64,
    /// Whether a build is running.
    pub building: bool,
    /// True when `error` is a non-empty string, matching JavaScript
    /// truthiness in the client.
    pub has_error: bool,
    /// True when `runtime_error` is a non-empty string, matching JavaScript
    /// truthiness in the client.
    pub has_runtime_error: bool,
    /// The elapsed time of the last successful build, in milliseconds.
    pub last_build_ms: Option<u64>,
    /// Why the generation last changed.
    pub mode: Mode,
}

impl ClientStatus {
    /// Build the browser client's view of a host status.
    ///
    /// # Requires
    /// None. Every [`Status`] is accepted.
    ///
    /// # Ensures
    /// Copies `generation`, `building`, `last_build_ms` and `mode`.
    /// `has_error` is true exactly when `status.error` is `Some` with a
    /// non-empty string; `has_runtime_error` is true exactly when
    /// `status.runtime_error` is `Some` with a non-empty string. This matches
    /// the client's `if (status.error)` truthiness check.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns after copying fields.
    pub fn from_status(status: &Status) -> ClientStatus {
        ClientStatus {
            generation: status.generation,
            building: status.building,
            has_error: status
                .error
                .as_deref()
                .is_some_and(|message| !message.is_empty()),
            has_runtime_error: status
                .runtime_error
                .as_deref()
                .is_some_and(|message| !message.is_empty()),
            last_build_ms: status.last_build_ms,
            mode: status.mode,
        }
    }
}

/// What the browser client remembers between status updates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClientState {
    /// The generation the page has acted on, or `None` before the first
    /// valid status.
    pub seen: Option<u64>,
}

/// One client action in the decision table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientAction {
    /// The status is missing or not an object. Change nothing.
    Ignore,
    /// Show the build error overlay and hide the badge.
    ShowBuildError,
    /// Rewrite same-origin stylesheet links in place.
    SwapStyles { generation: u64 },
    /// Swap the document body in place, or reload when that is unsafe.
    SwapDocument { generation: u64 },
    /// Show the runtime error overlay and hide the badge.
    ShowRuntimeError,
    /// Show the rebuilding badge, with the last build time when known.
    ShowBuilding { last_build_ms: Option<u64> },
    /// Hide the error overlay and the badge.
    Clear,
}

impl ClientAction {
    /// The action name shared with the JavaScript client and the fixture.
    ///
    /// # Requires
    /// None. Every [`ClientAction`] value is accepted.
    ///
    /// # Ensures
    /// Returns one of `"ignore"`, `"build-error"`, `"swap-styles"`,
    /// `"swap-document"`, `"runtime-error"`, `"building"` or `"idle"`, and
    /// each action maps to a distinct name.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns after one match.
    pub fn code(&self) -> &'static str {
        match self {
            ClientAction::Ignore => "ignore",
            ClientAction::ShowBuildError => "build-error",
            ClientAction::SwapStyles { .. } => "swap-styles",
            ClientAction::SwapDocument { .. } => "swap-document",
            ClientAction::ShowRuntimeError => "runtime-error",
            ClientAction::ShowBuilding { .. } => "building",
            ClientAction::Clear => "idle",
        }
    }
}

/// The client state and action after one status update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientStep {
    /// The `seen` generation after this update.
    pub seen: Option<u64>,
    /// What the client does for this status.
    pub action: ClientAction,
}

/// Decide what the browser client does for one status update.
///
/// This is the single decision table for the client. It mirrors
/// `planStatus` in `live.js`; the shared fixture keeps both in step.
///
/// # Requires
/// None. `status: None` models a missing or non-object status payload.
/// `styles_swappable` is the caller's fact that the page has at least one
/// same-origin stylesheet link without an `integrity` attribute that can be
/// rewritten in place.
///
/// # Ensures
/// The decision takes the first matching case:
/// - `status` is `None`: `seen` is kept and the action is
///   [`ClientAction::Ignore`].
/// - Otherwise, if `seen` is `None`, it is first set to the status generation.
/// - A non-empty build error: action is [`ClientAction::ShowBuildError`].
///   `seen` is the value after the first-status step; a newer generation in
///   the same status does not replace an existing `seen`, matching the
///   client.
/// - Otherwise, when the generation differs from `seen` (including an older
///   generation): `seen` becomes the generation. The action is
///   [`ClientAction::SwapStyles`] when `mode` is [`Mode::Styles`] and
///   `styles_swappable` is true, and [`ClientAction::SwapDocument`]
///   otherwise.
/// - Otherwise (the generation equals `seen`): a non-empty runtime error
///   gives [`ClientAction::ShowRuntimeError`], else `building` gives
///   [`ClientAction::ShowBuilding`] with `last_build_ms`, else
///   [`ClientAction::Clear`]. `seen` is unchanged.
///
/// In particular, the first valid status never swaps; a build error wins over
/// a generation change; a generation change wins over a runtime error; a
/// runtime error wins over the building badge.
///
/// # Panics
/// Never.
///
/// # Effects
/// None.
///
/// # Termination
/// Returns after at most a constant number of comparisons.
pub fn client_step(
    state: ClientState,
    status: Option<&ClientStatus>,
    styles_swappable: bool,
) -> ClientStep {
    let Some(status) = status else {
        return ClientStep {
            seen: state.seen,
            action: ClientAction::Ignore,
        };
    };
    let mut seen = state.seen;
    if seen.is_none() {
        seen = Some(status.generation);
    }
    if status.has_error {
        return ClientStep {
            seen,
            action: ClientAction::ShowBuildError,
        };
    }
    if seen != Some(status.generation) {
        let generation = status.generation;
        if status.mode == Mode::Styles && styles_swappable {
            return ClientStep {
                seen: Some(generation),
                action: ClientAction::SwapStyles { generation },
            };
        }
        return ClientStep {
            seen: Some(generation),
            action: ClientAction::SwapDocument { generation },
        };
    }
    if status.has_runtime_error {
        return ClientStep {
            seen,
            action: ClientAction::ShowRuntimeError,
        };
    }
    if status.building {
        return ClientStep {
            seen,
            action: ClientAction::ShowBuilding {
                last_build_ms: status.last_build_ms,
            },
        };
    }
    ClientStep {
        seen,
        action: ClientAction::Clear,
    }
}
