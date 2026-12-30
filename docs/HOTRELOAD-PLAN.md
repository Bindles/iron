# Hot reload plan: fewer full reloads for ordinary view edits

Status: plan only. No code changed, no public API changed.

## Observation picked

From the Rattle notes (`iron-rattle.md` section C, `iron-rattle-deep.md`
section 6): the browser client falls back to a full page reload when a markup
change touches the DOM shape, a script or the `<head>`. A markup patch keeps
text, attributes and keyed nodes in place, so page script state survives only
for those edits.

This costs Nick the most time when he uses iron. Most view edits while working
on a page add, remove or reorder a plain element, or edit an inline script.
Each such save reloads the whole page. Scroll, focus and safe form values come
back, but script state (counters, open panels, client-side stores) does not.

## Why this is not a small safe change now

- `crates/hotreload-axum/tests/live_client.test.mjs` pins the current
  fallbacks: a changed element type or child count returns `shape-changed`, an
  unkeyed add or remove returns `shape-changed`, a changed or new script
  returns `script-changed`, and any non-style/title head change returns
  `head-changed`. A code change that reduces these reloads breaks those tests,
  so it is a deliberate behavior change, not a small fix.
- Matching unkeyed elements is ambiguous when tags repeat. A wrong match can
  move a live node with user state under the wrong parent. That is worse than
  a reload.
- Re-running a changed inline script without a reload is unsafe: old listeners
  and timers stay alive. Rattle leaves an inline script untouched; iron
  reloads on purpose.
- The patch runs in the browser. A change needs the three-browser gate
  (`scripts/browser-gate.mjs` in Chromium, Firefox and WebKit), not only Bun
  unit tests.

## Proposed design (in order, each step shippable alone)

1. **Name the identity rule.** Extend the patch key to elements that already
   have a stable author identity: `data-key`, a non-empty `id`, and (scoped to
   one parent) a unique `name` on form controls. A duplicate key still falls
   back to `shape-changed`. This turns many existing forms into keyed
   children without a view edit.
2. **Unkeyed prefix/suffix rule.** When a parent has no keyed children on
   either side and the child lists differ only by contiguous nodes appended
   at the end (or removed from the end), patch the common prefix and append or
   remove the tail. Any other unkeyed add, remove or rename stays
   `shape-changed`. New nodes that contain a script stay `script-changed`.
   Removed nodes that contain a script stay `shape-changed` (a reload is
   needed to undo script effects).
3. **Script change lane (separate card, needs Nick).** Decide between
   "reload" (today) and "mark and reload only the script": remove old script
   nodes and append fresh ones, keep the rest of the DOM. This needs a
   browser-level proof that old listeners and timers cannot leak. Do not start
   it without a browser gate result in all three browsers.
4. **Update the pinned tests in the same commit as the behavior change.**
   Each changed expectation gets a note in `HOT_RELOAD.md` and the CHANGELOG.

## Risks and limits

- Node identity mistakes can move a node that holds focus, selection or a
  form value. The fuzzer (`tests/live_fuzz.test.mjs`) and the browser gate must
  cover mixed keyed/unkeyed lists and whitespace text nodes.
- The Rust decision table (`hotreload_axum::decisions`) does not see the DOM,
  so steps 1 and 2 stay in `live.js` only. No public API change either way.
- Step 3 touches script execution order observed by page code. Treat it as
  experimental and off by default.

## Tests to add with step 1 and 2

- Appending a plain `<p>` at the end of an unkeyed block patches in place and
  keeps existing node identity, live script text and form values.
- Removing the last plain element patches in place; removing a trailing
  `<script>` still returns `shape-changed`; appending a node with a `<script>`
  returns `script-changed`.
- Inserting or removing an unkeyed element in the middle still returns
  `shape-changed`.
- A unique form `name` acts as a key (a sibling field can be added or removed
  without a reload); a duplicate `name` still falls back to `shape-changed`.
- A browser gate case: edit a view that adds one row to an unkeyed list; a
  counter in page script keeps its value.

## Effort

Steps 1 and 2: one small card each, with Bun tests and the browser gate.
Step 3: a larger, riskier card that needs Nick's decision and a Linux/macOS
browser gate run.

## Needs Nick

- Yes or no to changing the pinned fallback expectations (steps 1 and 2).
- Yes or no to the script re-run lane (step 3).
