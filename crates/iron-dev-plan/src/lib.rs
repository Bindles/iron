//! Pure change classification for `iron dev`.
//!
//! The watcher fingerprints seven lanes under the application root: Rust
//! sources, `Cargo.toml`, `config/`, `.env`, `views/`, stylesheets under
//! `public/` and other public assets. After each scan, the differences between
//! two snapshots are turned into one [`ChangeSet`], and [`classify`] maps that
//! set to exactly one [`Action`]: idle, restart (with a [`RestartReason`] and
//! whether captured rustc calls may be replayed), reload the page, or swap
//! styles in place.
//!
//! The crate uses the contract structure borrowed from Rattle (Requires,
//! Ensures, Panics, Effects, Termination) without a Rattle or AnTT dependency.
//! Every public function is total and panic-free, with no I/O, clocks, locks or
//! global state. Bounded proofs live in `verification/kani/src/dev_plan_proofs.rs`;
//! contract-mutation tests live in `tests/contract_mutations.rs`.
//!
//! # Decision order
//!
//! Restart lanes win over browser refresh: `Cargo.toml`, then Rust sources,
//! then `config/`, then `.env`. A Rust restart replays the captured rustc
//! invocations from the last cargo build only when the manifest, config and
//! environment did not change; views, styles and assets do not clear replay.
//! Without a restart, a template or non-CSS public asset change reloads the
//! page, and it wins over a stylesheet change. A stylesheet change with no
//! other action swaps styles in place. Nothing changed is idle.

/// Which watched lanes differ between two snapshots.
///
/// Each field is `true` when that lane's fingerprint changed. The lanes are
/// independent; one save can change several at once. [`ChangeSet::NONE`] and
/// `ChangeSet::default()` have all seven fields false.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChangeSet {
    /// `src/**/*.rs` changed.
    pub rust: bool,
    /// `Cargo.toml` changed.
    pub manifest: bool,
    /// `config/**` changed.
    pub config: bool,
    /// `.env` changed.
    pub env: bool,
    /// `views/**` changed.
    pub views: bool,
    /// A `.css` file under `public/` changed.
    pub styles: bool,
    /// A non-CSS file under `public/` changed.
    pub assets: bool,
}

impl ChangeSet {
    /// The empty set: no watched lane changed.
    pub const NONE: ChangeSet = ChangeSet {
        rust: false,
        manifest: false,
        config: false,
        env: false,
        views: false,
        styles: false,
        assets: false,
    };
}

/// Why the application must restart after a saved change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartReason {
    /// `Cargo.toml` changed.
    Manifest,
    /// Rust source under `src/` changed.
    Rust,
    /// `config/**` changed.
    Config,
    /// `.env` changed.
    Env,
}

impl RestartReason {
    /// The line printed before the restart.
    ///
    /// # Requires
    /// None.
    ///
    /// # Ensures
    /// Returns exactly one of these stable messages: `Cargo.toml changed`,
    /// `Rust source changed`, `config changed` or `.env changed`.
    ///
    /// # Panics
    /// Never.
    ///
    /// # Effects
    /// None.
    ///
    /// # Termination
    /// Returns at once.
    pub const fn message(self) -> &'static str {
        match self {
            RestartReason::Manifest => "Cargo.toml changed",
            RestartReason::Rust => "Rust source changed",
            RestartReason::Config => "config changed",
            RestartReason::Env => ".env changed",
        }
    }
}

/// The one thing `iron dev` does after a save is classified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// No watched lane changed; keep the process and the page.
    Idle,
    /// Rebuild and restart.
    ///
    /// `reason` is the first changed restart lane in decision order.
    /// `replay` is `true` exactly when Rust sources are the only changed
    /// restart lane, so the captured rustc invocations may be replayed instead
    /// of running cargo again. Views, styles and assets do not clear `replay`.
    Restart {
        /// Why the application restarts.
        reason: RestartReason,
        /// Whether captured rustc calls may be replayed.
        replay: bool,
    },
    /// Views or a non-CSS public asset changed and no restart lane changed:
    /// reload the page. This wins over a simultaneous stylesheet change.
    Reload,
    /// Only stylesheets changed: swap styles in place without a page reload.
    Styles,
}

/// Decide what `iron dev` should do for one set of changed lanes.
///
/// # Requires
/// None.
///
/// # Ensures
/// Applies the cases in this order and returns the first that matches:
///
/// 1. `changes.manifest` is true: `Restart { reason: Manifest, replay: false }`.
/// 2. `changes.rust` is true: `Restart { reason: Rust, replay: !(changes.config || changes.env) }`.
/// 3. `changes.config` is true: `Restart { reason: Config, replay: false }`.
/// 4. `changes.env` is true: `Restart { reason: Env, replay: false }`.
/// 5. `changes.views || changes.assets`: `Reload`, even when `styles` is also
///    true.
/// 6. `changes.styles`: `Styles`.
/// 7. Otherwise: `Idle`.
///
/// Consequently:
/// - The result is `Restart` if and only if `manifest || rust || config || env`.
/// - On a restart, `replay` is true if and only if
///   `rust && !manifest && !config && !env`; views, styles and assets do not
///   affect `replay`.
/// - The result is `Reload` if and only if no restart lane changed and
///   `views || assets`.
/// - The result is `Styles` if and only if no restart lane, view or asset lane
///   changed and `styles` changed.
/// - The result is `Idle` if and only if all seven lanes are false.
///
/// # Panics
/// Never.
///
/// # Effects
/// None. Pure decision on seven booleans.
///
/// # Termination
/// Returns after at most seven boolean checks.
pub fn classify(changes: &ChangeSet) -> Action {
    if changes.manifest {
        Action::Restart {
            reason: RestartReason::Manifest,
            replay: false,
        }
    } else if changes.rust {
        Action::Restart {
            reason: RestartReason::Rust,
            replay: !(changes.config || changes.env),
        }
    } else if changes.config {
        Action::Restart {
            reason: RestartReason::Config,
            replay: false,
        }
    } else if changes.env {
        Action::Restart {
            reason: RestartReason::Env,
            replay: false,
        }
    } else if changes.views || changes.assets {
        Action::Reload
    } else if changes.styles {
        Action::Styles
    } else {
        Action::Idle
    }
}
