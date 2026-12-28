//! Contract-mutation tests for the pure `iron dev` change classification.
//!
//! Each checker accepts the real decision table and must reject every
//! deliberate mutant: an ignored lane, swapped restart or refresh precedence,
//! a wrong replay flag and a changed restart message.

use iron_dev_plan::{classify, Action, ChangeSet, RestartReason};

fn lanes(mask: u16) -> ChangeSet {
    ChangeSet {
        rust: mask & 1 != 0,
        manifest: mask & 2 != 0,
        config: mask & 4 != 0,
        env: mask & 8 != 0,
        views: mask & 16 != 0,
        styles: mask & 32 != 0,
        assets: mask & 64 != 0,
        routes_data: mask & 128 != 0,
    }
}

fn check_classify(classify: &dyn Fn(&ChangeSet) -> Action) -> bool {
    for mask in 0u16..256 {
        let changes = lanes(mask);
        let expected = if changes.manifest {
            Action::Restart {
                reason: RestartReason::Manifest,
                replay: false,
            }
        } else if changes.rust {
            Action::Restart {
                reason: RestartReason::Rust,
                replay: !(changes.config || changes.env || changes.routes_data),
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
        } else if changes.routes_data {
            Action::RoutesData
        } else if changes.assets {
            Action::Reload
        } else if changes.views && changes.styles {
            Action::MarkupStyles
        } else if changes.views {
            Action::Markup
        } else if changes.styles {
            Action::Styles
        } else {
            Action::Idle
        };
        let action = classify(&changes);
        if action != expected {
            return false;
        }
        let restart_lanes = changes.manifest || changes.rust || changes.config || changes.env;
        if matches!(action, Action::Restart { .. }) != restart_lanes {
            return false;
        }
        let replays = matches!(action, Action::Restart { replay: true, .. });
        if replays
            != (changes.rust
                && !changes.manifest
                && !changes.config
                && !changes.env
                && !changes.routes_data)
        {
            return false;
        }
        if matches!(action, Action::RoutesData) != (!restart_lanes && changes.routes_data) {
            return false;
        }
        let refresh = !restart_lanes && !changes.routes_data;
        if matches!(action, Action::Reload) != (refresh && changes.assets) {
            return false;
        }
        if matches!(action, Action::MarkupStyles)
            != (refresh && !changes.assets && changes.views && changes.styles)
        {
            return false;
        }
        if matches!(action, Action::Markup)
            != (refresh && !changes.assets && changes.views && !changes.styles)
        {
            return false;
        }
        if matches!(action, Action::Styles)
            != (refresh && !changes.assets && !changes.views && changes.styles)
        {
            return false;
        }
        if matches!(action, Action::Idle) != (mask == 0) {
            return false;
        }
    }
    true
}

#[test]
fn classify_checker_rejects_decision_table_mutants() {
    let good = |changes: &ChangeSet| classify(changes);
    assert!(check_classify(&good));

    assert!(!check_classify(&|changes| classify(&ChangeSet {
        rust: false,
        ..*changes
    })));
    assert!(!check_classify(&|changes| classify(&ChangeSet {
        manifest: false,
        ..*changes
    })));
    assert!(!check_classify(&|changes| classify(&ChangeSet {
        config: false,
        ..*changes
    })));
    assert!(!check_classify(&|changes| classify(&ChangeSet {
        env: false,
        ..*changes
    })));
    assert!(!check_classify(&|changes| classify(&ChangeSet {
        views: false,
        ..*changes
    })));
    assert!(!check_classify(&|changes| classify(&ChangeSet {
        styles: false,
        ..*changes
    })));
    assert!(!check_classify(&|changes| classify(&ChangeSet {
        assets: false,
        ..*changes
    })));
    assert!(!check_classify(&|changes| classify(&ChangeSet {
        routes_data: false,
        ..*changes
    })));

    let replay_always_false = |changes: &ChangeSet| match classify(changes) {
        Action::Restart { reason, .. } => Action::Restart {
            reason,
            replay: false,
        },
        other => other,
    };
    assert!(!check_classify(&replay_always_false));

    let replay_cleared_by_refresh = |changes: &ChangeSet| match classify(changes) {
        Action::Restart { reason, replay } => Action::Restart {
            reason,
            replay: replay && !changes.views && !changes.styles && !changes.assets,
        },
        other => other,
    };
    assert!(!check_classify(&replay_cleared_by_refresh));

    let replay_ignores_config = |changes: &ChangeSet| match classify(changes) {
        Action::Restart {
            reason: RestartReason::Rust,
            ..
        } => Action::Restart {
            reason: RestartReason::Rust,
            replay: true,
        },
        other => other,
    };
    assert!(!check_classify(&replay_ignores_config));

    let replay_ignores_route_data = |changes: &ChangeSet| match classify(changes) {
        Action::Restart {
            reason: RestartReason::Rust,
            replay,
        } => Action::Restart {
            reason: RestartReason::Rust,
            replay: replay || (changes.routes_data && !changes.config && !changes.env),
        },
        other => other,
    };
    assert!(!check_classify(&replay_ignores_route_data));

    let rust_before_manifest = |changes: &ChangeSet| {
        if changes.manifest && changes.rust {
            Action::Restart {
                reason: RestartReason::Rust,
                replay: !(changes.config || changes.env || changes.routes_data),
            }
        } else {
            classify(changes)
        }
    };
    assert!(!check_classify(&rust_before_manifest));

    let config_before_rust = |changes: &ChangeSet| {
        if changes.rust && changes.config && !changes.manifest {
            Action::Restart {
                reason: RestartReason::Config,
                replay: false,
            }
        } else {
            classify(changes)
        }
    };
    assert!(!check_classify(&config_before_rust));

    let env_before_config = |changes: &ChangeSet| {
        if changes.config && changes.env && !changes.manifest && !changes.rust {
            Action::Restart {
                reason: RestartReason::Env,
                replay: false,
            }
        } else {
            classify(changes)
        }
    };
    assert!(!check_classify(&env_before_config));

    let routes_before_restart = |changes: &ChangeSet| {
        if changes.routes_data {
            Action::RoutesData
        } else {
            classify(changes)
        }
    };
    assert!(!check_classify(&routes_before_restart));

    let assets_before_route_data = |changes: &ChangeSet| {
        if changes.assets && changes.routes_data {
            Action::Reload
        } else {
            classify(changes)
        }
    };
    assert!(!check_classify(&assets_before_route_data));

    let reload_before_restart = |changes: &ChangeSet| {
        if changes.assets {
            Action::Reload
        } else {
            classify(changes)
        }
    };
    assert!(!check_classify(&reload_before_restart));

    let views_before_assets = |changes: &ChangeSet| {
        if changes.views && !changes.styles {
            Action::Markup
        } else {
            classify(changes)
        }
    };
    assert!(!check_classify(&views_before_assets));

    let styles_before_views = |changes: &ChangeSet| {
        if changes.styles {
            Action::Styles
        } else {
            classify(changes)
        }
    };
    assert!(!check_classify(&styles_before_views));

    let markup_styles_as_markup = |changes: &ChangeSet| match classify(changes) {
        Action::MarkupStyles => Action::Markup,
        other => other,
    };
    assert!(!check_classify(&markup_styles_as_markup));

    let markup_as_reload = |changes: &ChangeSet| match classify(changes) {
        Action::Markup => Action::Reload,
        other => other,
    };
    assert!(!check_classify(&markup_as_reload));

    let styles_as_reload = |changes: &ChangeSet| match classify(changes) {
        Action::Styles => Action::Reload,
        other => other,
    };
    assert!(!check_classify(&styles_as_reload));

    let routes_as_reload = |changes: &ChangeSet| match classify(changes) {
        Action::RoutesData => Action::Reload,
        other => other,
    };
    assert!(!check_classify(&routes_as_reload));
}

fn check_messages(message: &dyn Fn(RestartReason) -> &'static str) -> bool {
    message(RestartReason::Manifest) == "Cargo.toml changed"
        && message(RestartReason::Rust) == "Rust source changed"
        && message(RestartReason::Config) == "config changed"
        && message(RestartReason::Env) == ".env changed"
}

#[test]
fn message_checker_rejects_message_mutants() {
    let good = |reason: RestartReason| reason.message();
    assert!(check_messages(&good));

    let env_without_dot = |reason: RestartReason| match reason {
        RestartReason::Env => "env changed",
        other => other.message(),
    };
    assert!(!check_messages(&env_without_dot));

    let manifest_rename = |reason: RestartReason| match reason {
        RestartReason::Manifest => "manifest changed",
        other => other.message(),
    };
    assert!(!check_messages(&manifest_rename));

    let generic = |_reason: RestartReason| "watched files changed";
    assert!(!check_messages(&generic));
}
