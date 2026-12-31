# iron-rules

Dependency-free pure decision rules for iron contracts and hosts.

This crate is `no_std`, has no dependencies and has no allocator, I/O, clock,
locks or global state. Every rule uses plain values, fixed-size buffers or
caller-supplied slices.

## Ownership

A pure rule lives in one place, here. Do not copy these tables or predicates
into a host, a JavaScript client or a contract crate. The contract crates
re-export or call these functions:

- `crates/iron-money/src/spec.rs` -> `iron_rules::money`
- `crates/iron-state/src/spec.rs` -> `iron_rules::state`
- `crates/iron-guard/src/spec.rs` -> `iron_rules::guard`
- `crates/iron-i18n/src/lib.rs` and `src/spec.rs` -> `iron_rules::i18n`
- `crates/hotreload/src/spec.rs` -> `iron_rules::hotreload`
- `live.js`, `ChangePlan.antt` and `go/rules` compare against the shared
  `change_plan` table and `fixtures/change-plan.tsv`.

Allocation, `Duration`, `String`, locks, files, sockets, clocks and framework
errors stay in the calling crate as thin wrappers. `iron-policy::spec` stays
in `iron-policy` because `Action::Custom(String)` and `Denied` depend on the
framework's owned types; it is not part of this crate.

## Checks

```sh
cargo test -p iron-rules
bash scripts/check-pure-rules.sh
cargo check --manifest-path verification/kani/Cargo.toml
```

`scripts/check-pure-rules.sh` fails if `Cargo.toml` gains a dependency or the
non-test source uses `std`, `alloc` or I/O. Kani harnesses in
`verification/kani` import `iron_rules::*` directly for the pure rules.
Kani is not available on the Windows development host used for R16, so the
proof run and wall-time comparison remain open and must run in the Linux
`deep-checks` job or WSL.
