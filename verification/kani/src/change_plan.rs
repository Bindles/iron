//! Bounded Kani proofs for the dependency-free `change_plan` table.

use iron_rules::change_plan::{change_plan, Action, Change, Options, Outcome, ReloadReason};

fn any_change() -> Change {
    match kani::any::<u8>() % 6 {
        0 => Change::Style,
        1 => Change::MarkupStyle,
        2 => Change::Markup,
        3 => Change::Build,
        4 => Change::Asset,
        _ => Change::Other,
    }
}

fn any_baseline_reason() -> Option<ReloadReason> {
    match kani::any::<u8>() % 3 {
        0 => None,
        1 => Some(ReloadReason::NoBaselineStamp),
        _ => Some(ReloadReason::BaselineRace),
    }
}

fn any_options() -> Options {
    Options {
        style_swappable: kani::any(),
        route_skipped: kani::any(),
        has_dom: kani::any(),
        has_baseline: kani::any(),
        baseline_reason: any_baseline_reason(),
    }
}

/// In-place markup patches require a DOM, a baseline and no forced baseline
/// reload; asset and unknown changes always reload.
#[kani::proof]
fn change_plan_patches_require_safe_baseline() {
    let change = any_change();
    let options = any_options();
    let outcome = change_plan(change, options);
    if let Outcome::Action(Action::Markup | Action::MarkupStyle) = outcome {
        assert!(options.has_dom);
        assert!(options.has_baseline);
        assert!(options.baseline_reason.is_none());
    }
    if change == Change::Asset {
        assert_eq!(outcome, Outcome::Reload(ReloadReason::Asset));
    }
    if change == Change::Other {
        assert_eq!(outcome, Outcome::Reload(ReloadReason::UnknownChange));
    }
    if !options.style_swappable && matches!(change, Change::Style | Change::MarkupStyle) {
        assert_eq!(outcome, Outcome::Reload(ReloadReason::StyleUnavailable));
    }
    if change == Change::Markup && options.route_skipped {
        assert_eq!(outcome, Outcome::Action(Action::Skip));
    }
}
