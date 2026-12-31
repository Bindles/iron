// Package rules holds the Go host view of the shared pure decision tables.
//
// The table mirrors crates/iron-rules/src/change_plan.rs and the shared TSV
// fixture in crates/iron-rules/fixtures/change-plan.tsv. Change the Rust rule
// and the fixture together, then update this host; the fixture test fails when
// the host drifts.
package rules

// Options are the normalized client options from live.js.
type Options struct {
	StyleSwappable bool
	RouteSkipped   bool
	HasDom         bool
	HasBaseline    bool
	BaselineReason string
}

// Outcome is either an in-place action or a reload reason.
type Outcome struct {
	Action string
	Reload string
}

// ChangePlan returns the action or reload reason for a change and options.
func ChangePlan(change string, options Options) Outcome {
	if change == "style" {
		if !options.StyleSwappable {
			return Outcome{Reload: "style-unavailable"}
		}
		return Outcome{Action: "styles"}
	}
	if change == "markup-style" {
		if !options.StyleSwappable {
			return Outcome{Reload: "style-unavailable"}
		}
		if options.RouteSkipped {
			return Outcome{Action: "styles"}
		}
		if !options.HasDom {
			return Outcome{Reload: "no-dom"}
		}
		if !options.HasBaseline {
			return Outcome{Reload: "no-baseline"}
		}
		if options.BaselineReason != "" {
			return Outcome{Reload: options.BaselineReason}
		}
		return Outcome{Action: "markup-style"}
	}
	if change == "markup" || change == "build" {
		if change == "markup" && options.RouteSkipped {
			return Outcome{Action: "skip"}
		}
		if !options.HasDom {
			return Outcome{Reload: "no-dom"}
		}
		if !options.HasBaseline {
			return Outcome{Reload: "no-baseline"}
		}
		if options.BaselineReason != "" {
			return Outcome{Reload: options.BaselineReason}
		}
		return Outcome{Action: "markup"}
	}
	if change == "asset" {
		return Outcome{Reload: "asset"}
	}
	return Outcome{Reload: "unknown-change"}
}
