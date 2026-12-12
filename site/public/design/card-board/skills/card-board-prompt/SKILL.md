---
name: card-board-prompt
description: Turn a rough request for a card-board or design-system extraction into a precise, testable prompt with scopes, formats, constraints, and acceptance criteria.
---

# Card Board Prompt

## When to use

Use this skill when the user wants a prompt or spec for extracting a UI, not
the extraction itself. It is tuned for the Roadmap 1.0 card-board look but the
structure works for any design-system extraction.

## Assets

- `../../PROMPT.md` — the finished prompt and the cleaned original request.
- `../../README.md` — the formats and data contract to reference.
- `../../palette.html` — the visual contract to name in the prompt.

## Steps

1. **Preserve intent.** Keep the user's enthusiasm and goal; fix spelling and
   grammar only. Do not quietly change the scope.
2. **Name the source of truth.** A file, URL, screenshot, or live page. If it is
   missing, make the prompt ask for it before the model invents a look.
3. **Separate scopes from formats.** Scopes: full system, layout/colors only,
   data/schema, prompt/spec, skills. Formats: CSS, JS/ESM, JSON, TypeScript,
   HTML, Markdown, tokens.
4. **Write the visual contract.** Exact palette roles, type stacks, spacing,
   card anatomy, lane order, breakpoints, progress rule, filter behavior,
   focus, reduced motion. Name what must not change.
5. **Write the data contract.** Required and optional fields; the status ↔ lane
   and stream ↔ filter relationships; the safe-rendering rule.
6. **State non-goals.** No framework, no auth, no database, no analytics, no
   light mode, no redesign.
7. **Add acceptance checks.** Counts, progress, responsive lanes, keyboard,
   valid JSON, no console errors.
8. **Set the output.** File paths, a short report of what was checked and what
   was not, and no commit/push/deploy unless asked.

## Template

```text
Role: ...
Goal: ...
Source of truth: ...
Preserve: ...
Deliverables (scopes × formats): ...
Data contract: ...
Constraints / non-goals: ...
Acceptance criteria: ...
Output: ...
Ask only if: ...
```

## Rules

- A prompt without a source of truth and acceptance checks is not done.
- Do not add deliverables the user did not ask for; offer them as follow-ups.
- Prefer exact tokens and file paths over adjectives like “modern” or “sleek”.
- Keep the prompt copy-paste ready. Do not wrap it in commentary.

## Done means

- The prompt names the source, the scopes, the formats, and the checks.
- Spelling and grammar are fixed; the intent is unchanged.
- Another model could execute it without asking what “the entire system” means.
