# UP Lang 0.2 · Universal Programming Language

UP gives the common operations of Iron a readable, executable form. [Try the live editor](https://bindles.github.io/iron-core/#showcase) · [Step-by-step guide](https://bindles.github.io/iron-core/#up) · [UP milestone notes](https://bindles.github.io/iron-core/#journal)

Choose **Edit UP**. Change the comparison, read the Rust output and choose **Play**. Save the .up file and open it again from another editor. Save the original source separately to retain its comments and formatting. Select **Save test** to reproduce the observed result and operation sequence on another machine.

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

The portable v1 subset defines one function. A declaration uses let. Subsequent assignments use set. Initialize locals before loops. Iterate a read-only input with for. Use if with one integer comparison and close every block with end. Return an integer at the end of the function. Use sum(nums), length(nums), parentheses and +, - or *. A # starts a comment. Lowercase names and checked i32 arithmetic follow the same restrictions as Iron Core. The standalone parser in up.mjs checks UP directly. Diagnostics refer to the original text. Regenerated code can lose comments. The module formatter preserves them.

## Interpreter extensions

[Shared values](fixtures/graph.up) demonstrates multiple functions, early returns, recursion, strings, sets, maps, records, nil and arrays. The main function is the entry point. Pass a positional JSON tuple to a v2 program. The v1 integer-array convention remains unchanged.

```powershell
node cli.mjs run fixtures/graph.up '[[2,-3,5],"café🌏"]'
node cli.mjs build-up fixtures/modules.json fixtures/modules.lock
node cli.mjs ownership fixtures/borrow.up
```

Use i32, [i32], bool, str and nil as external inputs. Functions may use set, record, map and value internally. Arithmetic checks every i32 result. Strings count Unicode code points. Use array, push, at, sum, length, chars, set, add, has, map, record, put, get, same, require, copy and borrow. Missing keys return nil. Invalid indexes and require(nil) stop evaluation. Arrays and dictionaries have identity. A borrow cannot escape the function. External write calls stop before evaluation. Preview an inspect edit to remove the effect.

A project declares its entry, module sources and test vectors in JSON. Explicit use lines import directly referenced modules. The builder rejects cycles, unreachable modules and lock mismatches. See [the example](fixtures/modules.json). The formatter normalizes indentation around blocks.

The interpreter limits input source to 16 KiB, arrays to 1,024 elements, call depth to 48 and steps to 20,000. The trace retains up to 512 events with a separate heap snapshot budget. Values stay local to the run. Native and cross-language generation reject v2 programs.

## Reproduce

To write in one language and deliver another, run `node cli.mjs translate fixtures/positive.py rust` or `node cli.mjs app fixtures/positive.up score.rs`. The first command emits a function. The second writes a complete Rust CLI without overwriting an existing file. Compile with `rustc --edition=2021 -O score.rs`. Use `node preview.mjs` for local native checks after edits.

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
