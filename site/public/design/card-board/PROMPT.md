# Prompt: extract the Roadmap 1.0 card-board system

This is the cleaned and enhanced version of the original request. It keeps the
intent, fixes the spelling, and adds the constraints an LLM needs to produce a
usable result instead of a loose inspiration board.

---

## Original request (cleaned)

> That Roadmap to 1.0 layout/UI is sick. Can you extract this for me in several
> scopes and several formats: the entire system for a card-style programming
> system, and just the layout/UI colors. I love this. And maybe any other
> relevant format I might need. Also a skill for each, maybe. I don't know — use
> your best judgment. Enhance this prompt with LLM best practices and fix the
> spelling.

## Copy-paste prompt

**Role.** You are a senior design-systems engineer. You extract existing UI
faithfully; you do not redesign it.

**Goal.** Turn the “Roadmap to 1.0” board into a reusable card-board system in
several scopes and formats, with a local skill for each scope.

**Source of truth.** `site/public/tasks.html` in this repository. Read the
actual HTML, CSS, JavaScript, and card data before writing anything. If the
source is not available, ask for it. Do not invent the look from the name.

**What to preserve exactly.**

- Palette and semantic color roles: near-black canvas (`#0a0b0d`, `#0f1115`,
  `#12141a`, `#161922`), warm off-white text (`#eeeae2`), muted grey
  (`#9aa0ab`), warm accent (`#e8623a`), warm secondary (`#f0a15f`), green
  (`#8fc9a8`), later grey (`#6d7480`).
- Type: old-style serif for the headline, neutral sans for body, mono for
  system labels. The exact source stacks and fallbacks.
- The hero, progress bar, north-star cards, sticky filter toolbar, four lanes,
  card anatomy (id, stream badge, effort, title, description, finished-when,
  optional evidence and dependency), footer, and empty-lane note.
- The 4 → 2 → 1 lane layout at 1120px and 760px.
- Filter behavior: `All` plus one button per stream; counts and progress are
  derived from the visible cards.
- Accessibility: real buttons, `aria-pressed`, labelled progress, visible focus,
  reduced-motion behavior, no color-only status.
- The look is dark-only. Do not add a light mode unless asked.

**Deliverables — several scopes and formats.**

1. **Full system.** Framework-free CSS + ES module renderer + demo data.
   Prefix classes `cb-` and tokens `--cb-`. No build step, no dependencies.
2. **Layout/color-only.** A standalone token file and a one-page visual
   reference with swatches, type specimens, spacing, card states, and filter
   states.
3. **Machine-readable formats.** Semantic design tokens (JSON), a small data
   schema example, and TypeScript declarations.
4. **Prompt/spec.** A cleaned, enhanced, copy-paste prompt that another LLM can
   follow to reproduce or adapt the extraction.
5. **Skills.** One local skill for the full system, one for the colors/tokens,
   and one for the prompt/spec. Each skill must say when to use it, which files
   to read, the steps, the rules, and the acceptance checks.

**Data contract.**

```json
{
  "meta": { "title": "Roadmap", "titleEm": "to 1.0", "kicker": "...", "date": "...", "lede": "..." },
  "northstars": [{ "stream": "hot", "tag": "...", "title": "...", "body": "...", "chips": ["..."] }],
  "lanes": [{ "key": "now", "label": "Now", "note": "..." }],
  "streams": [{ "key": "hot", "label": "Hot reload" }],
  "cards": [{ "id": "H8", "stream": "hot", "status": "now", "effort": "L", "title": "...", "desc": "...", "done": "...", "evidence": "...", "dep": "..." }],
  "footer": { "note": "...", "legend": "...", "links": [{ "href": "...", "label": "..." }] }
}
```

Required: `lanes`, `cards`; cards need `stream`, `status`, `title`. Status must
match a lane key. Use `textContent`, not HTML injection, for card data.

**Constraints.**

- Extract, do not redesign. Keep the exact spacing, hierarchy, and color roles.
- Use plain CSS and ES modules. Do not add React, Tailwind, a bundler, or a
  runtime dependency.
- Keep the system self-contained. Do not depend on the host site's CSS.
- Do not add pages beyond the requested demo and palette reference. Do not add
  auth, a database, analytics, sound, or interactions beyond the filters.
- Use one accent for the active path, green for the Devise stream and
  finished/evidence, and grey for later. Do not use color as the only status
  signal.
- Make the extraction discoverable from the source page with one small link.
- Put reusable assets in `site/public/design/card-board/` so they are served.

**Acceptance criteria.**

- The demo loads the full board with 38 cards, 24 shipped, 63% progress.
- The filters show correct counts and update progress for the visible set.
- The layout is 4 lanes wide, 2 at ≤1120px, and 1 at ≤760px.
- Keyboard focus is visible; the progress bar has an accessible value; the
  empty lane has a clear note.
- `tokens.json` is valid JSON and maps to the CSS names.
- The three skills are usable without extra explanation.
- No console errors on the demo page.

**Output.** Write the files, then report the paths, what you checked, and what
you could not check. Ask only questions that block the work. Do not commit,
push, or deploy unless asked.

---

## Why this version is stronger

- It defines the **source of truth** instead of relying on a vibe.
- It separates **scopes** (full system, tokens, prompt, skills) from **formats**
  (CSS, JS, JSON, TypeScript, HTML, Markdown).
- It makes the **visual contract** and **data contract** explicit.
- It adds **acceptance criteria** that can be checked.
- It states **non-goals** so the model does not add a framework, auth, or a
  redesign.
- It fixes the original spelling and keeps the original enthusiasm.
