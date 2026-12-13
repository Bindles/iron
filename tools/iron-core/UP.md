# UP Lang 0.1 · Universal Programming Language

UP is a small executable notation for the portable subset of Iron IR. Change the source language to UP Lang in the [live lab](https://bindles.github.io/iron-core/#demo). Select Rust or Go on the right. Change the comparison and inspect the replay.

```text
fn positive_total(nums: [i32]) -> i32
  let total = 0
  for n in nums
    if n > 0
      set total = total + n
    end
  end
  return total
end
```

One file defines one function. A declaration uses let. Subsequent assignments use set. Initialize locals before loops. Iterate a read-only input with for. Use if with one integer comparison and close every block with end. Return an integer at the end of the function. Use sum(nums), length(nums), parentheses and +, - or *. A # starts a comment. Lowercase names and checked i32 arithmetic follow the same restrictions as Iron Core. UP currently lowers through the Ruby syntax checker. Diagnostics preserve source lines, while columns refer to the lowered form. Regenerated UP can lose comments.

## Reproduce

From tools/iron-core run the following after npm ci.

```sh
node cli.mjs run fixtures/positive.up "[2,-3,5]"
node cli.mjs emit fixtures/positive.up rust
node cli.mjs verify fixtures/positive.up "[2,-3,5]"
node cli.mjs compare fixtures/positive.up fixtures/shop/app/services/positive_total.rb
node cli.mjs compare fixtures/positive.up fixtures/net.rb
node live.mjs fixtures/positive.up --watch
```

The comparison visits all 781 arrays of length 0–4 over integers −2 through 2 in increasing length order. It checks final interpreter results only. Errors stop the check. Equality outside this domain, backend behavior, allocation, timing and side effects remain unproven. The first differing input is a shortest witness. The trace comparison is by event index, so structurally different but equivalent programs can take different paths. Hashes identify the exact inputs for a rerun.
