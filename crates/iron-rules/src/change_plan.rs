//! The browser reload-vs-patch decision table shared with `live.js`, AnTT and
//! the Go host fixture.

/// The kind of change the server status announced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// A stylesheet-only generation.
    Style,
    /// A markup generation that can also swap styles.
    MarkupStyle,
    /// A markup generation.
    Markup,
    /// A successful build generation that patches markup like a markup change.
    Build,
    /// An asset-only change.
    Asset,
    /// Any change the client does not know.
    Other,
}

/// An in-place action the client can take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Do nothing because the route is outside the refresh scope.
    Skip,
    /// Swap stylesheets in place.
    Styles,
    /// Swap stylesheets and patch markup in place.
    MarkupStyle,
    /// Patch markup in place.
    Markup,
}

/// A reload reason the decision table can return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReloadReason {
    /// The stylesheet cannot be swapped.
    StyleUnavailable,
    /// No DOM parser or document is available.
    NoDom,
    /// No baseline document is stored.
    NoBaseline,
    /// The baseline has no generation stamp.
    NoBaselineStamp,
    /// The baseline generation differs from the document generation.
    BaselineRace,
    /// An asset version changed.
    Asset,
    /// A change the client does not recognize.
    UnknownChange,
}

impl ReloadReason {
    /// The reason text shared with `live.js` and the status aggregate.
    pub fn as_str(self) -> &'static str {
        match self {
            ReloadReason::StyleUnavailable => "style-unavailable",
            ReloadReason::NoDom => "no-dom",
            ReloadReason::NoBaseline => "no-baseline",
            ReloadReason::NoBaselineStamp => "no-baseline-stamp",
            ReloadReason::BaselineRace => "baseline-race",
            ReloadReason::Asset => "asset",
            ReloadReason::UnknownChange => "unknown-change",
        }
    }
}

/// The result of the client decision table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Apply an in-place action.
    Action(Action),
    /// Reload the page for this reason.
    Reload(ReloadReason),
}

/// The normalized options the client reader produces.
///
/// `style_swappable`, `has_dom` and `has_baseline` already apply the
/// `!== false` defaulting; `route_skipped` is truthy; `baseline_reason` is the
/// result of `baselineGenerationReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Whether the stylesheet can be swapped in place.
    pub style_swappable: bool,
    /// Whether the current route is outside the refresh scope.
    pub route_skipped: bool,
    /// Whether a DOM parser and document are available.
    pub has_dom: bool,
    /// Whether a baseline document is stored.
    pub has_baseline: bool,
    /// A forced reload reason from the baseline generation check.
    pub baseline_reason: Option<ReloadReason>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            style_swappable: true,
            route_skipped: false,
            has_dom: true,
            has_baseline: true,
            baseline_reason: None,
        }
    }
}

fn with_baseline_reason(fallback: Outcome, reason: Option<ReloadReason>) -> Outcome {
    match reason {
        Some(reason) => Outcome::Reload(reason),
        None => fallback,
    }
}

/// The single decision table of `live.js`, in the same branch order.
pub fn change_plan(change: Change, options: Options) -> Outcome {
    match change {
        Change::Style => {
            if !options.style_swappable {
                Outcome::Reload(ReloadReason::StyleUnavailable)
            } else {
                Outcome::Action(Action::Styles)
            }
        }
        Change::MarkupStyle => {
            if !options.style_swappable {
                Outcome::Reload(ReloadReason::StyleUnavailable)
            } else if options.route_skipped {
                Outcome::Action(Action::Styles)
            } else if !options.has_dom {
                Outcome::Reload(ReloadReason::NoDom)
            } else if !options.has_baseline {
                Outcome::Reload(ReloadReason::NoBaseline)
            } else {
                with_baseline_reason(
                    Outcome::Action(Action::MarkupStyle),
                    options.baseline_reason,
                )
            }
        }
        Change::Markup | Change::Build => {
            if change == Change::Markup && options.route_skipped {
                Outcome::Action(Action::Skip)
            } else if !options.has_dom {
                Outcome::Reload(ReloadReason::NoDom)
            } else if !options.has_baseline {
                Outcome::Reload(ReloadReason::NoBaseline)
            } else {
                with_baseline_reason(Outcome::Action(Action::Markup), options.baseline_reason)
            }
        }
        Change::Asset => Outcome::Reload(ReloadReason::Asset),
        Change::Other => Outcome::Reload(ReloadReason::UnknownChange),
    }
}
