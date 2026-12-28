//! Bounded Kani proofs for the pure `iron dev` change classification.
//!
//! Eight boolean lanes give a finite 256-case decision table, so the harnesses
//! cover every input. File scanning, fingerprint hashing, the watcher loop,
//! process restart and the proxy stay outside Kani.

use iron_dev_plan::{classify, Action, ChangeSet, RestartReason};

fn any_changes() -> ChangeSet {
    ChangeSet {
        rust: kani::any(),
        manifest: kani::any(),
        config: kani::any(),
        env: kani::any(),
        views: kani::any(),
        styles: kani::any(),
        assets: kani::any(),
        routes_data: kani::any(),
    }
}

/// The decision order matches the named cases for every lane combination.
#[kani::proof]
fn classify_matches_the_named_cases() {
    let changes = any_changes();
    let action = classify(&changes);
    if changes.manifest {
        assert_eq!(
            action,
            Action::Restart {
                reason: RestartReason::Manifest,
                replay: false
            }
        );
    } else if changes.rust {
        assert_eq!(
            action,
            Action::Restart {
                reason: RestartReason::Rust,
                replay: !(changes.config || changes.env || changes.routes_data)
            }
        );
    } else if changes.config {
        assert_eq!(
            action,
            Action::Restart {
                reason: RestartReason::Config,
                replay: false
            }
        );
    } else if changes.env {
        assert_eq!(
            action,
            Action::Restart {
                reason: RestartReason::Env,
                replay: false
            }
        );
    } else if changes.routes_data {
        assert_eq!(action, Action::RoutesData);
    } else if changes.assets {
        assert_eq!(action, Action::Reload);
    } else if changes.views && changes.styles {
        assert_eq!(action, Action::MarkupStyles);
    } else if changes.views {
        assert_eq!(action, Action::Markup);
    } else if changes.styles {
        assert_eq!(action, Action::Styles);
    } else {
        assert_eq!(action, Action::Idle);
    }
}

/// Restart, replay, route data, reload, markup, markup styles, styles and idle
/// hold exactly under their stated lane conditions; restart messages are the
/// stable printed lines.
#[kani::proof]
fn classify_action_invariants_hold() {
    let changes = any_changes();
    let action = classify(&changes);
    let restart_lanes = changes.manifest || changes.rust || changes.config || changes.env;
    assert_eq!(matches!(action, Action::Restart { .. }), restart_lanes);
    let replays = matches!(action, Action::Restart { replay: true, .. });
    assert_eq!(
        replays,
        changes.rust
            && !changes.manifest
            && !changes.config
            && !changes.env
            && !changes.routes_data
    );
    if replays {
        assert!(matches!(
            action,
            Action::Restart {
                reason: RestartReason::Rust,
                ..
            }
        ));
    }
    assert_eq!(
        matches!(action, Action::RoutesData),
        !restart_lanes && changes.routes_data
    );
    let refresh = !restart_lanes && !changes.routes_data;
    assert_eq!(
        matches!(action, Action::Reload),
        refresh && changes.assets
    );
    assert_eq!(
        matches!(action, Action::MarkupStyles),
        refresh && !changes.assets && changes.views && changes.styles
    );
    assert_eq!(
        matches!(action, Action::Markup),
        refresh && !changes.assets && changes.views && !changes.styles
    );
    assert_eq!(
        matches!(action, Action::Styles),
        refresh && !changes.assets && !changes.views && changes.styles
    );
    assert_eq!(
        matches!(action, Action::Idle),
        !restart_lanes
            && !changes.routes_data
            && !changes.assets
            && !changes.views
            && !changes.styles
    );
    assert_eq!(RestartReason::Manifest.message(), "Cargo.toml changed");
    assert_eq!(RestartReason::Rust.message(), "Rust source changed");
    assert_eq!(RestartReason::Config.message(), "config changed");
    assert_eq!(RestartReason::Env.message(), ".env changed");
}
