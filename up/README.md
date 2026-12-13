# UP 0.2

[Try UP in the browser](https://bindles.github.io/iron-core/#showcase) · [How it works](https://bindles.github.io/iron-core/#up) · [Download the standalone package](https://bindles.github.io/iron-core/up.tgz)

UP is a small programming language for writing an algorithm once, following its execution and exporting it in other languages. This directory is self-contained. It runs with Node 22 or later, with no npm dependencies, web server, Ruby or Iron installation. Rust is optional for native builds.

## First program

Save this as `score.up` or use the included `examples/positive.up`.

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

From this directory, or the extracted archive's package folder, run the following.

```sh
node cli.mjs check examples/positive.up
node cli.mjs run examples/positive.up '[[2,-3,5]]'
node cli.mjs trace examples/positive.up '[[2,-3,5]]'
node cli.mjs emit examples/positive.up python
node cli.mjs build examples/positive.up score.exe
./score.exe 2 -3 5
```

Both execution paths return 7. The comparison skips −3, leaving 2 + 5. Change `>` to `<` and the answer becomes −3. The JSON outer array contains the arguments. This function takes one array. Use PowerShell or a POSIX shell for the quoted JSON. Give each native build a fresh output name. The compiler refuses to overwrite an existing file.

## What the language does

* Declare a function with fn, typed arguments, an arrow and the result type. Close blocks with end. The entry point is main or the first declared function. Each function needs a final return. Comments begin with #.
* let declares a local. set updates it without changing its type. Inputs and loop items cannot be rebound. Use +, - and * with checked signed i32 values. Use comparisons and if blocks for decisions.
* The portable subset takes one [i32] and returns i32. It supports sequential iteration, scalar locals, conditions, sum and length. Emit Rust, Python, Ruby, Go, UP or pseudocode. The app target adds a checked Rust CLI. Other language adapters live in [Iron Core](https://github.com/Bindles/iron/tree/codex/iron-core/tools/iron-core).
* The interpreter adds functions, recursion, early returns, strings, booleans, nil, sets, maps, records and mutable arrays. See `examples/graph.up`. It counts Unicode code points, tracks aliases and preserves recursive frames. It rejects external writes and escaping borrows. These extensions cannot yet be emitted as native code.
* One unit permits 16 KiB of source. Use arrays of at most 1,024 integers. Execution stops at the depth, step or allocation limits. Trace output records up to 512 events with a separate snapshot budget.

## Modules and tests

```sh
node cli.mjs test examples/modules.json examples/modules.lock
node cli.mjs fmt examples/positive.up
node cli.mjs run examples/graph.up '[[2,-3,5],"café🌏"]'
```

The project fixture contains three modules linked by explicit use declarations and two tests. The lock records source digests. Generate a new file with `node cli.mjs lock examples/modules.json new.lock`. Review the differences before accepting new pins. Formatting writes to standard output. The graph example returns 10. `examples/borrow.up` is an intentional error that points back to a borrowed array.

## Embed the language

```js
import {run, translate} from './index.mjs';
import {readFileSync} from 'node:fs';
const source = readFileSync('examples/positive.up', 'utf8');
const {result, trace} = run(source, [[2, -3, 5]]);
console.log(result, trace.length);
console.log(translate(source, 'rust'));
```

From the source checkout run `node --test test/*.test.mjs` to check the standalone package. Use `npm pack --ignore-scripts` to create a local archive. No registry publication is required.
