//! Dependency-free pure decision rules for iron contracts and hosts.
//!
//! This crate is `no_std` and has no dependencies. It has no allocator, no I/O,
//! no clock, no locks and no global state. All inputs and outputs are plain
//! values, fixed-size buffers or slices supplied by the caller. The contract
//! crates re-export or call these functions, so a pure rule lives in one place
//! and is not copied into each host.
//!
//! Families:
//! - [`money`]: checked minor-unit arithmetic, decimal text and largest-
//!   remainder allocation into a caller slice;
//! - [`state`]: history bounds and sequence rules;
//! - [`guard`]: limit validation, token-bucket math and idempotency decisions;
//! - [`i18n`]: CLDR integer plural rules and locale rule lookup;
//! - [`hotreload`]: load, reload, stream and staging sweep decisions;
//! - [`change_plan`]: the browser reload-vs-patch decision table.
//!
//! I/O, allocation, clocks, locks and framework errors stay in the calling
//! crates. A change to a rule here changes one source; the shared fixtures in
//! `fixtures/` pin the decision tables for the JS and Go hosts.

#![no_std]

pub mod change_plan;
pub mod guard;
pub mod hotreload;
pub mod i18n;
pub mod money;
pub mod state;

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    #[test]
    fn money_rules_cover_rounding_allocation_and_canonical_text() {
        assert!(money::valid_currency_code("USD"));
        assert!(!money::valid_currency_code("usd"));
        assert!(money::valid_decimals(4));
        assert!(!money::valid_decimals(5));
        assert_eq!(money::checked_add(i64::MAX, 1), None);
        assert_eq!(money::checked_sub(0, i64::MIN), None);
        assert_eq!(money::checked_neg(i64::MIN), None);
        assert_eq!(money::sum_minor(&[34, 33, 33]), Some(100));
        assert!(money::allocation_sums(&[34, 33, 33], 100));
        let mut parts = [0i128; 3];
        assert_eq!(
            money::allocate_reference_into(100, &[1, 1, 1], &mut parts),
            Some(3)
        );
        assert_eq!(parts, [34, 33, 33]);
        assert_eq!(
            money::allocate_reference_into(-100, &[1, 1, 1], &mut parts),
            Some(3)
        );
        assert_eq!(parts, [-34, -33, -33]);
        assert_eq!(
            money::allocate_reference_into(100, &[1, 1], &mut [0i128; 1]),
            None
        );
        assert_eq!(money::allocate_reference_into(100, &[], &mut parts), None);
        assert_eq!(
            money::allocate_reference_into(100, &[0, 0], &mut parts),
            None
        );
        let mut buffer = [0u8; 24];
        let len = money::write_canonical_amount(i64::MIN, 2, &mut buffer);
        assert_eq!(
            std::str::from_utf8(&buffer[..len]).unwrap(),
            "-92233720368547758.08"
        );
    }

    #[test]
    fn guard_rules_match_the_bounds() {
        assert!(guard::valid_limit(1, 1e-9));
        assert!(!guard::valid_limit(0, 1.0));
        assert!(!guard::valid_limit(1, f64::NAN));
        assert_eq!(guard::refill_tokens(0.5, 2, 1.0, 0.5), 1.0);
        assert!(guard::allows(1.0));
        assert!(!guard::allows(0.99));
        assert_eq!(guard::remaining_after_allow(2.9), 1);
        assert_eq!(guard::retry_after_seconds(0.5, 1.0), 0.5);
        assert_eq!(guard::retry_after_seconds(0.999999, 1.0), 0.001);
        assert_eq!(
            guard::begin_action(guard::EntryState::Complete, false),
            guard::BeginAction::Replay
        );
        assert_eq!(
            guard::begin_action(guard::EntryState::Complete, true),
            guard::BeginAction::New
        );
        assert!(guard::is_expired_nanos(Some(5), 5));
        assert!(!guard::is_expired_nanos(None, 0));
        assert!(guard::can_insert(2, 3));
        assert!(!guard::can_insert(3, 3));
    }

    #[test]
    fn state_rules_bound_history_and_sequences() {
        assert!(state::history_is_bounded(1, 1));
        assert!(!state::history_is_bounded(0, 0));
        assert!(!state::history_is_bounded(1, 2));
        assert!(!state::sequence_increases(0, 0));
        assert!(state::sequence_increases(0, 1));
        assert!(state::sequence_increases(1, 2));
        assert_eq!(state::next_sequence(None), 1);
        assert_eq!(state::next_sequence(Some(4)), 5);
        assert_eq!(state::next_sequence(Some(u64::MAX)), u64::MAX);
    }

    #[test]
    fn i18n_rules_cover_all_plural_rules_and_locales() {
        use i18n::{allowed_forms, plural_form, PluralRule};
        let cases = [
            (PluralRule::English, 1, "one"),
            (PluralRule::English, 0, "other"),
            (PluralRule::French, 0, "one"),
            (PluralRule::French, 2, "other"),
            (PluralRule::Russian, 21, "one"),
            (PluralRule::Russian, 22, "few"),
            (PluralRule::Russian, 11, "many"),
            (PluralRule::Ukrainian, 12, "many"),
            (PluralRule::Arabic, 0, "zero"),
            (PluralRule::Arabic, 2, "two"),
            (PluralRule::Arabic, 10, "few"),
            (PluralRule::Arabic, 11, "many"),
            (PluralRule::Arabic, 100, "other"),
            (PluralRule::Polish, 1, "one"),
            (PluralRule::Polish, 22, "few"),
            (PluralRule::Polish, 25, "many"),
            (PluralRule::Czech, 1, "one"),
            (PluralRule::Czech, 4, "few"),
            (PluralRule::Czech, 5, "other"),
            (PluralRule::Japanese, 1, "other"),
            (PluralRule::Chinese, 1, "other"),
        ];
        for (rule, count, expected) in cases {
            assert_eq!(plural_form(rule, count), expected, "{rule:?} {count}");
            assert_eq!(rule.form(count), expected, "{rule:?} {count}");
            assert!(allowed_forms(rule).contains(&expected));
        }
        assert_eq!(plural_form(PluralRule::Russian, -21), "one");
        assert_eq!(PluralRule::for_locale("en_US"), PluralRule::English);
        assert_eq!(PluralRule::for_locale("FR-ca"), PluralRule::French);
        assert_eq!(PluralRule::for_locale("ru_RU"), PluralRule::Russian);
        assert_eq!(PluralRule::for_locale("uk"), PluralRule::Ukrainian);
        assert_eq!(PluralRule::for_locale("ar-EG"), PluralRule::Arabic);
        assert_eq!(PluralRule::for_locale("ja"), PluralRule::Japanese);
        assert_eq!(PluralRule::for_locale("pl"), PluralRule::Polish);
        assert_eq!(PluralRule::for_locale("cs-CZ"), PluralRule::Czech);
        assert_eq!(PluralRule::for_locale("zh-Hans"), PluralRule::Chinese);
        assert_eq!(PluralRule::for_locale("de"), PluralRule::English);
        assert_eq!(PluralRule::for_locale(""), PluralRule::English);
        assert_eq!(i18n::selected_form(PluralRule::Russian, None), "other");
        assert_eq!(i18n::selected_form(PluralRule::Russian, Some(21)), "one");
    }

    #[test]
    fn hotreload_rules_cover_load_reload_stream_and_sweep() {
        use hotreload::{ReloadAction, StagedName, StreamOutcome};
        assert!(hotreload::abi_matches(7, 7));
        assert!(!hotreload::abi_matches(7, 8));
        assert!(hotreload::protocol_supported(2, 1));
        assert!(!hotreload::protocol_supported(2, 3));
        assert!(hotreload::warm_admits(0));
        assert!(!hotreload::warm_admits(1));
        assert_eq!(
            hotreload::reload_decision(true, Some((7, 100)), (7, 100)),
            ReloadAction::Unchanged
        );
        assert_eq!(
            hotreload::reload_decision(true, None, (7, 100)),
            ReloadAction::Swap
        );
        assert_eq!(
            hotreload::stream_outcome(true, hotreload::STATUS_OK),
            StreamOutcome::Done
        );
        assert_eq!(
            hotreload::stream_outcome(false, hotreload::STATUS_OK),
            StreamOutcome::MissingHead
        );
        assert_eq!(
            hotreload::stream_outcome(false, hotreload::STATUS_STREAM_CLOSED),
            StreamOutcome::Done
        );
        assert_eq!(hotreload::stream_outcome(true, 2), StreamOutcome::Guest(2));
        assert_eq!(
            hotreload::parse_staged_name("libhot-reload-demo_guest-1234-7-1765500000123.dll"),
            Some(StagedName {
                pid: 1234,
                millis: 1_765_500_000_123
            })
        );
        assert_eq!(hotreload::parse_staged_name("guest-x-0-1.dll"), None);
        let parsed = StagedName {
            pid: 7,
            millis: 1_000,
        };
        assert!(!hotreload::should_sweep(parsed, 1_999, 1_000, 8));
        assert!(hotreload::should_sweep(parsed, 2_000, 1_000, 8));
        assert!(!hotreload::should_sweep(parsed, 5_000, 1_000, 7));
    }

    #[test]
    fn change_plan_matches_the_shared_fixture() {
        use change_plan::{change_plan, Action, Change, Options, Outcome, ReloadReason};
        let fixture = include_str!("../fixtures/change-plan.tsv");
        let mut lines = fixture.lines();
        assert_eq!(
            lines.next(),
            Some("change\tstyleSwappable\trouteSkipped\thasDom\thasBaseline\tbaselineReason\texpectedKind\texpectedValue")
        );
        let mut count = 0usize;
        for line in lines {
            let fields: Vec<&str> = line.split('\t').collect();
            assert_eq!(fields.len(), 8, "{line}");
            let change = match fields[0] {
                "style" => Change::Style,
                "markup-style" => Change::MarkupStyle,
                "markup" => Change::Markup,
                "build" => Change::Build,
                "asset" => Change::Asset,
                "other" => Change::Other,
                other => panic!("unknown change {other}"),
            };
            let baseline_reason = match fields[5] {
                "none" => None,
                "no-baseline-stamp" => Some(ReloadReason::NoBaselineStamp),
                "baseline-race" => Some(ReloadReason::BaselineRace),
                other => panic!("unknown baseline reason {other}"),
            };
            let options = Options {
                style_swappable: fields[1] == "true",
                route_skipped: fields[2] == "true",
                has_dom: fields[3] == "true",
                has_baseline: fields[4] == "true",
                baseline_reason,
            };
            let outcome = change_plan(change, options);
            match fields[6] {
                "reload" => assert_eq!(
                    outcome,
                    Outcome::Reload(match fields[7] {
                        "style-unavailable" => ReloadReason::StyleUnavailable,
                        "no-dom" => ReloadReason::NoDom,
                        "no-baseline" => ReloadReason::NoBaseline,
                        "no-baseline-stamp" => ReloadReason::NoBaselineStamp,
                        "baseline-race" => ReloadReason::BaselineRace,
                        "asset" => ReloadReason::Asset,
                        "unknown-change" => ReloadReason::UnknownChange,
                        other => panic!("unknown reload reason {other}"),
                    }),
                    "{line}"
                ),
                "action" => assert_eq!(
                    outcome,
                    Outcome::Action(match fields[7] {
                        "skip" => Action::Skip,
                        "styles" => Action::Styles,
                        "markup-style" => Action::MarkupStyle,
                        "markup" => Action::Markup,
                        other => panic!("unknown action {other}"),
                    }),
                    "{line}"
                ),
                other => panic!("unknown expected kind {other}"),
            }
            count += 1;
        }
        assert_eq!(count, 288);
        assert_eq!(ReloadReason::BaselineRace.as_str(), "baseline-race");
        assert_eq!(
            change_plan(Change::Markup, Options::default()),
            Outcome::Action(Action::Markup)
        );
    }
}
