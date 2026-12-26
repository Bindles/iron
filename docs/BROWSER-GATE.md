# Browser gate: new-user path

- **Date:** 2026-12-26
- **Commit tested:** `abd85d28` (branch `feat/iron-core-roundtrip`, clean tree)
- **Host:** Windows 10 x64, Git Bash
- **CLI binary:** `target/release/iron.exe`, 6,833,152 bytes, sha256
  `d9197e02489f5cd8cf43b38077a80e237b8dabfbb2248891a28d3481b66bce3c`
- **Browser:** Freebuff Local browser (packaged Chromium, Electron):
  Chromium 156.0.8078.109, Electron 45.5.0, Freebuff 0.0.213.
  User agent:
  `Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Freebuff/0.0.213 Chrome/156.0.8078.109 Electron/45.5.0 Safari/537.36`
- **Result:** Pass. No app bug broke the path and no code fix was needed.

## Commands

The shell environment has `PORT=0` set, so the gate sets `PORT=3000` for a
fixed address. The app is outside the repository, so `IRON_PATH` points at the
local `crates/iron` checkout.

Terminal 1:

```sh
export IRON_PATH="C:/Project/ironruby/work/iron-auth-mail/crates/iron"
IRON=/c/Project/ironruby/work/iron-auth-mail/target/release/iron.exe
rm -rf "$TEMP/iron-browser-gate" && mkdir -p "$TEMP/iron-browser-gate"
cd "$TEMP/iron-browser-gate"
"$IRON" new demo
cd demo
PORT=3000 "$IRON" dev
```

Terminal 2 (same app folder and `IRON_PATH`):

```sh
cd "$TEMP/iron-browser-gate/demo"
"$IRON" generate scaffold post title:string body:text
"$IRON" generate scaffold comment body:text
```

The browser opened `http://127.0.0.1:3000` in the Freebuff Local browser tab.

## How the browser was driven

The desktop Freebuff window was minimized during most of the run. The first
nav-link click used the browser panel's pointer click; after that, the pointer
click tool reported success without reaching the page, so links and buttons
were activated in the same rendered page and forms were submitted natively.
Text was entered through the browser panel into the real form fields. Every
page result below was read from the rendered page (accessibility snapshots and
a screenshot); every request was checked in the `iron dev` log.

## Steps and observed results

### 1. `iron new demo` and `iron dev`

- `iron new demo` exited 0. It wrote `AGENTS.md`, `Cargo.toml`, `README.md`,
  `db/`, `public/`, `src/`, `views/` and printed:
  `Created demo in demo.` followed by `Next: cd demo`, `iron dev`,
  `cargo run`, and `Then open http://127.0.0.1:3000 in a browser.`
- `iron dev` built in 91.6 s, reported 1 route, database
  `file:db/development.json`, and `listening http://127.0.0.1:3000`.
- Browser home page loaded: title `Home · demo`, header brand `demo`, nav with
  only `Home`, heading `Welcome to demo`, cards `Add a resource`,
  `Apply migrations`, `Inspect routes`, `Application: demo`, footer
  `Built with iron.` The stylesheet `/app.css` loaded (200/304). No console
  errors at this point.

### 2. `iron generate scaffold post title:string body:text`

- Output: `Scaffolded Post with seven action(s).` and
  `Route /posts and a nav link were added. Run iron dev and open http://127.0.0.1:3000/posts.`
- `iron dev` detected `Restarting: Rust source changed`, rebuilt automatically
  and restarted with 10 routes (including `GET /posts`, `POST /posts`,
  `/posts/:id/edit` and `DELETE /posts/:id`).
- Reloaded home page: nav now showed `Home` and `Posts`.

### 3. Post list, create, edit, delete

- Activated the `Posts` nav link: browser moved to `http://127.0.0.1:3000/posts`.
  Title `Posts · demo`, heading `Posts`, `New post` link, and empty state
  `No posts yet.` with `Create the first one.` Server log: `GET /posts` 200.
- `New post` opened `/posts/new`: heading `New post`, form with `Title`,
  `Body`, `Save`, and `Back to posts`.
- Typed Title `Browser gate post` and Body
  `Created in the browser gate on 2026-12-26.` and submitted. Server log:
  `POST /posts` 302, then `GET /posts/1` 200. Page showed flash
  `Post was created.`, heading `Post #1`, Id `1`, Title `Browser gate post`,
  Body `Created in the browser gate on 2026-12-26.`, Created
  `December 26, 2026`, Updated `just now`, plus `Edit` and `Delete`.
- Posts list showed a table with columns `TITLE` and `BODY`, and one row:
  `Browser gate post` / `Created in the browser gate on 2026-12-26.` /
  `Show`, `Edit`, `Delete`.
- `Edit` opened `/posts/1/edit`: heading `Edit post` with the saved Title and
  Body already filled in. Changed Title to `Browser gate post (edited)` and
  Body to `Edited in the browser gate on 2026-12-26.`, then submitted. Server
  log: `POST /posts/1` (PATCH override) 302, then `GET /posts/1` 200. Page
  showed flash `Post was updated.` and the new Title and Body.
- `Delete` opened the delete form (`POST /posts/1` with `_method=delete`).
  Submitting it gave `DELETE /posts/1` 302, then `GET /posts` 200. Page showed
  flash `Post was deleted.` and the empty state `No posts yet.` with
  `Create the first one.`

### 4. Default admin or auth page

A plain scaffold adds no admin or auth page: the generated app has no
`iron-admin` dependency, no admin/auth nav links, and no admin or auth route.
As a check, `/admin/posts` returned the 404 page titled
`404 — Page not found`: `The page you were looking for does not exist.`,
`not_found`, `No route matches GET /admin/posts`. The server log shows
`GET /admin/posts` 404, and the browser console has one 404 error from this
deliberate probe. This item is not applicable to a plain scaffold.

### 5. Second resource: `iron generate scaffold comment body:text`

- Output: `Scaffolded Comment with seven action(s).` and
  `Route /comments and a nav link were added. Run iron dev and open http://127.0.0.1:3000/comments.`
- `iron dev` rebuilt and restarted automatically with 19 routes (including
  `/comments` and `/comments/:id`).
- Reloaded home page: nav showed `Home`, `Comments`, `Posts` (the new
  `Comments` link landed before `Posts`, with normal spacing in the
  screenshot). The `Comments` link points to `/comments`.
- Activated the `Comments` nav link: browser moved to `/comments`. Title
  `Comments · demo`, heading `Comments`, `New comment` link, empty state
  `No comments yet.` with `Create the first one.`
- `New comment` opened `/comments/new`: heading `New comment`, form with
  `Body`, `Save`, and `Back to comments`. Typed
  `Second resource works in the browser gate.` and submitted. Server log:
  `POST /comments` 302, then `GET /comments/1` 200. Page showed flash
  `Comment was created.`, heading `Comment #1`, Id `1`, Body
  `Second resource works in the browser gate.`, Created `December 26, 2026`,
  Updated `just now`.
- `Edit` opened `/comments/1/edit`: heading `Edit comment` with the saved Body
  filled in. Changed Body to `Edited second resource in the browser gate.` and
  submitted. Server log: `POST /comments/1` (PATCH override) 302, then
  `GET /comments/1` 200. Page showed flash `Comment was updated.` and the new
  Body.
- `Delete` submitted the delete form: `DELETE /comments/1` 302, then
  `GET /comments` 200. Page showed flash `Comment was deleted.` and the empty
  state `No comments yet.` with `Create the first one.`

### Network and console summary

- All document requests returned 200; `/app.css` returned 200 or 304.
- Form posts returned 302 and redirected to the show or list page, which
  returned 200.
- The only 404 was the deliberate `/admin/posts` probe, and the only console
  error is its 404 message.

## What passed, what broke, what changed

- **Passed:** home page load, scaffold route wiring, first scaffold nav link
  (`Posts`), post list, create, show, edit, delete, second scaffold nav link
  (`Comments`) and comment list, create, show, edit, delete, automatic
  `iron dev` rebuild and migration on each scaffold, and the expected 404 for
  an absent admin page.
- **Broke:** nothing in iron. The only rough spot was the browser tool's
  pointer clicks when the desktop window was minimized; in-page clicks and
  native form submissions worked.
- **Fixed:** no code change; this document is the only change.

## Still open

- A plain scaffold has no admin or auth page; generating
  `iron generate admin post` or `iron generate auth` and checking those pages
  in the browser is a separate gate.
- Re-run on a visible window to confirm every pointer click (only the first
  nav-link click used the pointer).
- Other browsers (Firefox, WebKit), small screens, `iron dev --refresh` browser
  reload, and validation error rendering were not part of this gate.
- Cosmetic note: the scaffold command example in the home page card scrolls
  horizontally at 1280x720; it is readable and was not changed.
