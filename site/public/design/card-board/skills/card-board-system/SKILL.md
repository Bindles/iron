---
name: card-board-system
description: Build or adapt a dark editorial roadmap board with the extracted Roadmap 1.0 card-board system. Use for card boards, project roadmaps, status lanes, stream filters, or progress summaries.
---

# Card Board System

## When to use

Use this skill when a task asks for a card-style roadmap, delivery board,
project board, or status lane layout with the Roadmap 1.0 look: near-black
surfaces, a warm editorial accent, serif display type, mono labels, and
shipped/now/next/later lanes.

## Assets

Read these before changing anything:

- `../../card-board.css` — all components; imports the tokens.
- `../../tokens.css` — colors, type, spacing, shapes, effects.
- `../../card-board.js` — `createCardBoard(root, data)`.
- `../../cards.json` — small schema example.
- `../../roadmap-1.0.json` — full 38-card reference.
- `../../card-board.d.ts` — data types.

## Steps

1. Decide the scope. For a full page, use the hero + north stars + toolbar +
   lanes + footer. For an embed, use only the toolbar + lanes and omit the hero.
2. Copy `tokens.css`, `card-board.css`, `card-board.js`, and
   `card-board.d.ts` into the host.
3. Add `class="cb-page"` to the page or wrapper. Load `card-board.css`.
4. Build the data: `meta`, `northstars`, `lanes`, `streams`, `cards`, and
   optional `footer`. Every card needs `stream`, `status`, and `title`.
   `status` must match a lane key.
5. Mount:

   ```js
   import { createCardBoard } from "./card-board.js";
   const board = createCardBoard(document.getElementById("app"), data);
   board.setFilter("devise");
   ```

6. Check the visual contract: 4 / 2 / 1 lanes at the breakpoints; sticky
   toolbar; progress = visible shipped / visible; empty lane note; visible
   focus; reduced motion; no color-only status.

## Rules

- Extract, do not redesign. Keep the exact palette roles and hierarchy.
- Warm accent = active path and kicker. Green = Devise, shipped, evidence.
  Grey = later. Do not swap these meanings.
- Use plain CSS and ES modules. No framework, bundler, or dependency.
- Keep `cb-` and `--cb-` prefixes so the host CSS does not collide.
- Use `textContent` for data. Do not inject card HTML.
- Do not add a light mode, auth, analytics, sound, or extra pages unless asked.

## Done means

- The demo data renders with the correct card count and progress.
- Filters update counts, the showing line, and the progress bar.
- The layout collapses 4 → 2 → 1 at 1120px and 760px.
- Keyboard and screen-reader labels work.
- The build/typecheck for the host passes; no console errors.
