---
name: card-board-colors
description: Apply the Roadmap 1.0 palette, type, and dark editorial surface language without the full board runtime. Use for color matching, design tokens, or restyling an existing page to this look.
---

# Card Board Colors

## When to use

Use this skill when the task is about the **look only**: matching the Roadmap
1.0 palette, building a dark editorial page, adding the warm accent, or
exporting tokens. Do not pull in the lane/card renderer unless the task also
needs the board.

## Assets

- `../../tokens.css` — runtime tokens; import this.
- `../../tokens.json` — W3C-style tokens for Figma Tokens, Style Dictionary,
  or a generator.
- `../../palette.html` — visual swatches, type, spacing, card and filter states.

## The palette

| Token | Value | Role |
| --- | --- | --- |
| `--cb-bg` | `#0a0b0d` | Page canvas |
| `--cb-bg-2` | `#0f1115` | Raised canvas |
| `--cb-panel` | `#12141a` | Cards, filters |
| `--cb-panel-2` | `#161922` | North-star top |
| `--cb-line` | `#242832` | Primary border |
| `--cb-line-soft` | `#1b1e26` | Lane/toolbar rule |
| `--cb-text` | `#eeeae2` | Warm off-white |
| `--cb-muted` | `#9aa0ab` | Body and labels |
| `--cb-accent` | `#e8623a` | Now, kicker, focus |
| `--cb-accent-2` | `#f0a15f` | Warm secondary |
| `--cb-ok` | `#8fc9a8` | Devise, shipped, evidence |
| `--cb-later` | `#6d7480` | Later lane dot |
| `--cb-on-accent` | `#180a05` | Text on solid accent |

## Steps

1. Import `tokens.css` before the host styles.
2. Use the semantic names, not raw hex values, in components.
3. Keep the page dark. Set `color-scheme: dark`.
4. Use the serif stack for display headlines, sans for body, mono for system
   labels.
5. Use borders and surface steps for separation. Do not add drop shadows.
6. For a solid accent button, use `--cb-on-accent` text. For accent text on the
   dark canvas, use `--cb-accent` or `--cb-accent-2`.
7. Check contrast for body text (`--cb-muted` on `--cb-panel`) and focus rings.

## Rules

- Keep the meanings: warm = active path; green = Devise + finished/evidence;
  grey = later. Do not add a new decorative green beyond those roles.
- Do not add a light theme unless asked; the source is dark-only.
- Do not replace the serif with a geometric sans; the editorial contrast is the
  point.
- Do not add gradients beyond the two page glows and the progress fill.
- Keep shadows at zero; the card border is the elevation.

## Done means

- A page uses only the token names, not ad-hoc hex values.
- The four status roles are still distinguishable without color alone.
- The token JSON still matches the CSS names and values.
- `palette.html` renders correctly at desktop and mobile widths.
