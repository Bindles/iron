//! Specification tests for the pure `iron dev` change classification.

use iron_dev_plan::{classify, Action, ChangeSet, RestartReason};

#[test]
fn idle_when_nothing_changed() {
    assert_eq!(ChangeSet::default(), ChangeSet::NONE);
    assert_eq!(classify(&ChangeSet::NONE), Action::Idle);
    let none = ChangeSet {
        rust: false,
        manifest: false,
        config: false,
        env: false,
        views: false,
        styles: false,
        assets: false,
        routes_data: false,
    };
    assert_eq!(none, ChangeSet::NONE);
    assert_eq!(classify(&none), Action::Idle);
}

#[test]
fn manifest_change_wins_over_all_other_lanes() {
    let all = ChangeSet {
        rust: true,
        manifest: true,
        config: true,
        env: true,
        views: true,
        styles: true,
        assets: true,
        routes_data: true,
    };
    assert_eq!(
        classify(&all),
        Action::Restart {
            reason: RestartReason::Manifest,
            replay: false,
        }
    );
    let manifest_and_rust = ChangeSet {
        rust: true,
        manifest: true,
        ..ChangeSet::NONE
    };
    assert_eq!(
        classify(&manifest_and_rust),
        Action::Restart {
            reason: RestartReason::Manifest,
            replay: false,
        }
    );
}

#[test]
fn rust_only_restarts_and_replays() {
    let rust = ChangeSet {
        rust: true,
        ..ChangeSet::NONE
    };
    assert_eq!(
        classify(&rust),
        Action::Restart {
            reason: RestartReason::Rust,
            replay: true,
        }
    );
}

#[test]
fn views_styles_and_assets_do_not_clear_rust_replay() {
    for extra in [
        ChangeSet {
            views: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            styles: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            assets: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            views: true,
            styles: true,
            assets: true,
            ..ChangeSet::NONE
        },
    ] {
        let changes = ChangeSet {
            rust: true,
            ..extra
        };
        assert_eq!(
            classify(&changes),
            Action::Restart {
                reason: RestartReason::Rust,
                replay: true,
            },
            "{changes:?}"
        );
    }
}

#[test]
fn rust_with_restart_or_route_data_lane_restarts_without_replay() {
    for extra in [
        ChangeSet {
            config: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            env: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            routes_data: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            config: true,
            env: true,
            routes_data: true,
            views: true,
            styles: true,
            assets: true,
            ..ChangeSet::NONE
        },
    ] {
        let changes = ChangeSet {
            rust: true,
            ..extra
        };
        assert_eq!(
            classify(&changes),
            Action::Restart {
                reason: RestartReason::Rust,
                replay: false,
            },
            "{changes:?}"
        );
    }
}

#[test]
fn config_change_restarts_without_replay() {
    let config = ChangeSet {
        config: true,
        ..ChangeSet::NONE
    };
    assert_eq!(
        classify(&config),
        Action::Restart {
            reason: RestartReason::Config,
            replay: false,
        }
    );
    let config_and_env = ChangeSet {
        config: true,
        env: true,
        ..ChangeSet::NONE
    };
    assert_eq!(
        classify(&config_and_env),
        Action::Restart {
            reason: RestartReason::Config,
            replay: false,
        }
    );
    let config_with_refresh = ChangeSet {
        config: true,
        views: true,
        styles: true,
        assets: true,
        routes_data: true,
        ..ChangeSet::NONE
    };
    assert_eq!(
        classify(&config_with_refresh),
        Action::Restart {
            reason: RestartReason::Config,
            replay: false,
        }
    );
}

#[test]
fn env_change_restarts_without_replay() {
    let env = ChangeSet {
        env: true,
        ..ChangeSet::NONE
    };
    assert_eq!(
        classify(&env),
        Action::Restart {
            reason: RestartReason::Env,
            replay: false,
        }
    );
    let env_with_refresh = ChangeSet {
        env: true,
        views: true,
        styles: true,
        assets: true,
        routes_data: true,
        ..ChangeSet::NONE
    };
    assert_eq!(
        classify(&env_with_refresh),
        Action::Restart {
            reason: RestartReason::Env,
            replay: false,
        }
    );
}

#[test]
fn routes_data_change_reloads_routes_ahead_of_refreshes() {
    assert_eq!(
        classify(&ChangeSet {
            routes_data: true,
            ..ChangeSet::NONE
        }),
        Action::RoutesData
    );
    assert_eq!(
        classify(&ChangeSet {
            routes_data: true,
            views: true,
            styles: true,
            assets: true,
            ..ChangeSet::NONE
        }),
        Action::RoutesData
    );
}

#[test]
fn assets_reload_the_page_ahead_of_views_and_styles() {
    for changes in [
        ChangeSet {
            assets: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            views: true,
            assets: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            assets: true,
            styles: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            views: true,
            styles: true,
            assets: true,
            ..ChangeSet::NONE
        },
    ] {
        assert_eq!(classify(&changes), Action::Reload, "{changes:?}");
    }
}

#[test]
fn views_patch_markup_and_views_with_styles_do_both() {
    assert_eq!(
        classify(&ChangeSet {
            views: true,
            ..ChangeSet::NONE
        }),
        Action::Markup
    );
    assert_eq!(
        classify(&ChangeSet {
            views: true,
            styles: true,
            ..ChangeSet::NONE
        }),
        Action::MarkupStyles
    );
}

#[test]
fn stylesheet_only_change_swaps_styles() {
    let styles = ChangeSet {
        styles: true,
        ..ChangeSet::NONE
    };
    assert_eq!(classify(&styles), Action::Styles);
}

#[test]
fn restart_lanes_win_over_every_refresh() {
    for refresh in [
        ChangeSet {
            views: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            styles: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            assets: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            routes_data: true,
            ..ChangeSet::NONE
        },
        ChangeSet {
            views: true,
            styles: true,
            assets: true,
            routes_data: true,
            ..ChangeSet::NONE
        },
    ] {
        for (restart, expected) in [
            (
                ChangeSet {
                    rust: true,
                    ..refresh
                },
                Action::Restart {
                    reason: RestartReason::Rust,
                    replay: !(refresh.config || refresh.env || refresh.routes_data),
                },
            ),
            (
                ChangeSet {
                    config: true,
                    ..refresh
                },
                Action::Restart {
                    reason: RestartReason::Config,
                    replay: false,
                },
            ),
            (
                ChangeSet {
                    env: true,
                    ..refresh
                },
                Action::Restart {
                    reason: RestartReason::Env,
                    replay: false,
                },
            ),
            (
                ChangeSet {
                    manifest: true,
                    ..refresh
                },
                Action::Restart {
                    reason: RestartReason::Manifest,
                    replay: false,
                },
            ),
        ] {
            assert_eq!(classify(&restart), expected, "{restart:?}");
        }
    }
}

#[test]
fn restart_reason_messages_are_stable() {
    assert_eq!(RestartReason::Manifest.message(), "Cargo.toml changed");
    assert_eq!(RestartReason::Rust.message(), "Rust source changed");
    assert_eq!(RestartReason::Config.message(), "config changed");
    assert_eq!(RestartReason::Env.message(), ".env changed");
}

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

#[test]
fn every_lane_combination_matches_the_named_clauses() {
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
        assert_eq!(action, expected, "{changes:?}");

        let restart_lanes = changes.manifest || changes.rust || changes.config || changes.env;
        assert_eq!(
            matches!(action, Action::Restart { .. }),
            restart_lanes,
            "{changes:?}"
        );
        let replays = matches!(action, Action::Restart { replay: true, .. });
        assert_eq!(
            replays,
            changes.rust
                && !changes.manifest
                && !changes.config
                && !changes.env
                && !changes.routes_data,
            "{changes:?}"
        );
        assert_eq!(
            matches!(action, Action::RoutesData),
            !restart_lanes && changes.routes_data,
            "{changes:?}"
        );
        let refresh = !restart_lanes && !changes.routes_data;
        assert_eq!(
            matches!(action, Action::Reload),
            refresh && changes.assets,
            "{changes:?}"
        );
        assert_eq!(
            matches!(action, Action::MarkupStyles),
            refresh && !changes.assets && changes.views && changes.styles,
            "{changes:?}"
        );
        assert_eq!(
            matches!(action, Action::Markup),
            refresh && !changes.assets && changes.views && !changes.styles,
            "{changes:?}"
        );
        assert_eq!(
            matches!(action, Action::Styles),
            refresh && !changes.assets && !changes.views && changes.styles,
            "{changes:?}"
        );
        assert_eq!(matches!(action, Action::Idle), mask == 0, "{changes:?}");
    }
}

#[test]
fn replay_is_true_only_when_rust_is_the_only_changed_restart_or_route_data_lane() {
    for mask in 0u16..256 {
        let changes = lanes(mask);
        let action = classify(&changes);
        let replays = matches!(action, Action::Restart { replay: true, .. });
        assert_eq!(
            replays,
            changes.rust
                && !changes.manifest
                && !changes.config
                && !changes.env
                && !changes.routes_data,
            "{changes:?}"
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
    }
}
