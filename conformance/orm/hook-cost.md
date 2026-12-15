# Load-hook cost

Measured on Windows x86_64, rustc 1.100.1, release profile:

```text
cargo run --release -p iron --example hook_cost
```

| Adapter | Plain `find` | Hooked `find` | Difference |
|---|---:|---:|---:|
| memory | 1611 ns | 1594 ns | -17 ns (-1.1%) |
| SQLite | 2241 ns | 2192 ns | -49 ns (-2.2%) |

Median of 5 runs of 20,000 `find` calls, after 1,000 warm-up calls. Both
models have the same five fields, so decoding costs the same and only the
hooks differ. The hooks increment a counter and set a flag.

The medians differ by 1.1% and 2.2%, and both differences are negative: the
two virtual calls are at or below the run-to-run noise. The hook dispatch is
not measurable next to decoding a row on this machine. Repeat the command on
the machine you care about and compare the two columns, not the absolute
numbers.

This measures the dispatch and a trivial hook body, not a hook that does real
work. A hook that allocates or formats is a cost of that hook, not of the
feature.
