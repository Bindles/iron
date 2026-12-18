# Card Board System

The dark editorial roadmap from **Roadmap to 1.0**, extracted as a reusable
card-board system. It is plain CSS, ES modules, JSON, and TypeScript types. No
framework, build step, or runtime dependency.

Live demo: [`index.html`](./index.html) · 2.0 board: [`/roadmap-2.0`](/roadmap-2.0) · visual reference: [`palette.html`](./palette.html)

## What you get

| Format | File | Use it when |
| --- | --- | --- |
| Full system | `card-board.css` + `card-board.js` | You need the hero, progress, north stars, filters, lanes, cards, and footer. |
| Colors / tokens only | `tokens.css`, `tokens.json` | You only want the look, or you need to feed a design tool. |
| Visual reference | `palette.html` | You need swatches, type specimens, spacing, card states, and filter states on one page. |
| Data | `roadmap-1.0.json` | The 1.0 close board: 38 cards, three streams, four lanes. |
| Data | `roadmap-2.0.json` | The revised 2.0 board: 19 cards over five streams in three capped waves (Now 4, Next 5, Later 5 active) plus a Blocked lane (2) and Shipped (3). |
| Small schema example | `cards.json` | A four-card starter with every field and every state. |
| TypeScript | `card-board.d.ts` | Your host app is TypeScript. |
| Prompt / spec | `PROMPT.md` | You want an LLM to reproduce or adapt this extraction. |
| Skills | `skills/*/SKILL.md` | You want a local agent skill for the system, the colors, or the prompt. |

## Quick start

1. Copy this folder into your project.
2. Add `class="cb-page"` to the page or a wrapper. The tokens and component
   styles are scoped to it.
3. Load `card-board.css`.
4. Give the renderer an empty root and your data.

```html
<head>
  <link rel="stylesheet" href="./card-board.css">
</head>
<body class="cb-page">
  <main id="app"></main>
  <script type="module">
    import { createCardBoard } from "./card-board.js";
    const data = await fetch("./cards.json").then((response) => response.json());
    createCardBoard(document.getElementById("app"), data);
  </script>
</body>
```

The demo uses `fetch`, so serve the folder over HTTP while developing. Opening
`index.html` with `file://` will block the JSON request.

## Structure

```
card-board/
├── index.html            demo with the full roadmap
├── palette.html          color, type, spacing, card and filter states
├── card-board.css        components; imports tokens.css
├── card-board.js         createCardBoard(root, data)
├── card-board.d.ts       data and renderer types
├── tokens.css            the visual contract
├── tokens.json           W3C-style design tokens
├── roadmap-1.0.json      the 1.0 close board (38 cards)
├── roadmap-2.0.json      the revised 2.0 board (19 cards)
├── cards.json            small schema example
├── README.md             this guide
├── PROMPT.md             enhanced prompt for reproducing the extraction
└── skills/
    ├── card-board-system/SKILL.md
    ├── card-board-colors/SKILL.md
    └── card-board-prompt/SKILL.md
```

## Data model

```json
{
  "meta": {
    "title": "Roadmap",
    "titleEm": "to 1.0",
    "kicker": "Delivery roadmap",
    "date": "13 December 2026",
    "lede": "One sentence."
  },
  "northstars": [
    {
      "stream": "devise",
      "tag": "North star · Devise",
      "title": "A finished slice.",
      "body": "What finished means.",
      "chips": ["session and registration", "tests"]
    }
  ],
  "lanes": [
    { "key": "now", "label": "Now", "note": "Active, or next up." },
    { "key": "next", "label": "Next", "note": "Scoped and accepted." },
    { "key": "later", "label": "Later", "note": "Horizon; needs a decision." },
    { "key": "shipped", "label": "Shipped", "note": "Implementation and tests pass." }
  ],
  "streams": [
    { "key": "hot", "label": "Hot reload" },
    { "key": "devise", "label": "Devise" }
  ],
  "cards": [
    {
      "id": "H8",
      "stream": "hot",
      "status": "now",
      "effort": "L",
      "title": "Card title",
      "desc": "What the card covers.",
      "done": "Finished when ...",
      "evidence": "Optional proof.",
      "dep": "Optional dependency id."
    }
  ],
  "footer": {
    "note": "Status is a plan, not a promise.",
    "legend": "H = hot reload · D = Devise",
    "links": [{ "href": "./README.md", "label": "Guide" }]
  }
}
```

Required: `lanes`, `cards`; every card needs `stream`, `status`, `title`.
`streams` is optional; without it the board renders but has no stream filters.
`status` must match a lane `key`. `stream` must match a stream `key` for
filtering and for the stream badge label.

`createCardBoard(root, data)` returns:

```js
const board = createCardBoard(root, data);
board.setFilter("devise");  // "all", "hot", "devise"
board.filter;                // current filter
board.render();              // re-render after mutating data
```

## Behavior

- Counts per filter and per lane are derived from the data.
- Progress is **visible shipped cards / visible cards**, rounded to a percent.
  It changes with the active stream filter.
- Filter buttons use `aria-pressed`; the showing line and progress bar are
  updated live.
- Cards use `textContent`, not HTML injection. Escape user data normally.
- The layout is 4 lanes, 2 lanes at 1120px, and 1 lane at 760px.
- The toolbar is sticky below the optional top bar (`--cb-sticky-offset`).
- Reduced motion disables transitions. Print hides the toolbar and top bar.
- The top bar in the demo is demo-only chrome, not an extraction of the iron
  site header. The renderer creates the board only; use your host header.

## Customize

**Accent.** Change `--cb-accent` and `--cb-accent-2` in `tokens.css`. Keep
`--cb-on-accent` dark; it is the text color on the solid accent filter.

**Streams.** Add an entry to `streams`, then add a badge rule:

```css
.cb-stream[data-stream="infra"] {
  border-color: var(--cb-border-ok);
  background: var(--cb-tint-ok);
  color: var(--cb-ok);
}
```

The filter, count, and `data-stream` attribute are generated from the data.
Built-in stream colors cover `hot` (warm), `devise` (green) and the five 2.0
streams: `contract`, `runtime`, `agent`, `life` and `auth`.

**Lanes.** Change `lanes` in the data. Lane colors come from
`data-status`; the five built-ins are `now`, `next`, `later`, `blocked`,
`shipped`. Add a dot/border rule for a new status in `card-board.css`.

**Type.** The source uses Inter with Segoe UI and system-ui fallbacks, Iowan
Old Style with Palatino/Georgia, and JetBrains Mono with Consolas. If the host
loads Inter and JetBrains Mono, the rendering matches the source more closely.

**Spacing and width.** `--cb-max: 1480px`; the shell is
`min(1480px, 100% - clamp(32px, 6vw, 88px))`. The lane gap is 13px; the card
gap is 9px.

### Token map

`tokens.json` uses semantic paths; `tokens.css` uses the runtime names. These
are the main color mappings:

| JSON path | CSS token |
| --- | --- |
| `color.canvas.base` | `--cb-bg` |
| `color.surface.panel` | `--cb-panel` |
| `color.line.base` | `--cb-line` |
| `color.text.primary` | `--cb-text` |
| `color.text.muted` | `--cb-muted` |
| `color.accent.primary` | `--cb-accent` |
| `color.accent.warm` | `--cb-accent-2` |
| `color.status.ok` | `--cb-ok` |
| `color.status.later` | `--cb-later` |
| `color.text.onAccent` | `--cb-on-accent` |

## Fidelity notes

- The palette, type sizes, card anatomy, lane hierarchy, filter behavior,
  progress calculation, responsive breakpoints, and reduced-motion rule come
  from `site/public/tasks.html`.
- The extraction adds `cb-` / `--cb-` prefixes, a data-driven renderer, semantic
  JSON tokens, TypeScript declarations, and documentation. It does not redesign
  the board.
- Stream semantics are intentional: warm = active/hot path, green = Devise and
  shipped/evidence, grey = later. Do not swap them without a reason.
- `roadmap-1.0.json` is the 1.0 close snapshot for 18 December 2026: 38 cards,
  36 shipped (95%), H17 blocked on external adopters and D10 open on an external
  review. `roadmap-2.0.json` is the revised 2.0 board (19 cards; 3 shipped —
  A2-01, A2-02 and A2-16 — 14 active in three capped waves, and 2 blocked;
  A2-14 merged into A2-11 and A2-18 deferred out of 2.0); the plan behind it is
  `ROADMAP_2.0.md` at the repository root, rendered at `/roadmap-2.0`.

## Skills

The three local skills live in `skills/`. Point your agent at the relevant
`SKILL.md`:

- `card-board-system` — build or adapt a full board.
- `card-board-colors` — apply only the palette, type, and surface language.
- `card-board-prompt` — turn a rough request into a precise extraction prompt.

## License

Use the same license as the host project.
