# Browser gates

## First gate: new-user path (2026-12-26)

The second gate at the end of this file covers the admin page, auth scopes,
validation errors and the home-page command card note from this first gate.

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

## Second gate: admin, auth and validation (2026-12-26)

- **Date:** 2026-12-26
- **Commit tested:** `a1b2b658` for the two fixes in this gate. The temp app
  was generated just before that commit with the same generators, then rebuilt
  from the path crates and given the stylesheet generated by the rebuilt CLI
  at `a1b2b658`.
- **Host:** Windows 10 x64, Git Bash
- **CLI binary:** `target/release/iron.exe`, 6,833,152 bytes, sha256
  `a47ac0cf05a3b46d036b1a44ca6ba5536cca4d7092a3b7b92e1290c6433821de`
- **Browser:** Freebuff Local browser (packaged Chromium, Electron):
  Chromium 156.0.8078.109, Electron 45.5.0, Freebuff 0.0.213, Windows 10 x64.
  User agent: same as the first gate above.
- **Result:** Pass after two small fixes. Admin CRUD, both auth scopes and the
  validation error pages worked. The admin "New Post" link was broken and is
  fixed; the home command card now wraps at 1281x720.

### Commands

Fresh temp app in `$TEMP/iron-browser-gate2` with the same `IRON_PATH`:

```sh
export IRON_PATH="C:/Project/ironruby/work/iron-auth-mail/crates/iron"
IRON=/c/Project/ironruby/work/iron-auth-mail/target/release/iron.exe
rm -rf "$TEMP/iron-browser-gate2" && mkdir -p "$TEMP/iron-browser-gate2"
cd "$TEMP/iron-browser-gate2"
"$IRON" new demo
cd demo
"$IRON" generate scaffold post title:string body:text
"$IRON" generate admin post
"$IRON" generate auth
"$IRON" generate auth member
PORT=3000 "$IRON" dev
```

Output: `iron new` exited 0. Scaffold printed `Scaffolded Post with seven
action(s).` and `Route /posts and a nav link were added.` Admin printed
`Mounted /admin/posts behind no authentication.` and `Guard the admin
namespace before you deploy it.` Auth printed `Mounted /auth.` and the
`/auth/register` URL; the `member` scope printed `Mounted /member/auth.` and
the `/member/auth/register` URL. `iron dev` compiled 232 packages and listened
on `http://127.0.0.1:3000` at 06:36:17 UTC with 19 routes (admin posts, public
posts and root; the auth routers are mounted separately) and database
`file:db/development.json`.

### Protected pages before sign-in

- Signed out, `GET /auth/account` returned 303 to `/auth/login`; the browser
  landed on `/auth/login`, titled `Sign in · iron`, with heading
  `Welcome back`, fields `Email` and `Password`, a `Keep me signed in`
  checkbox, a `Sign in` button, and links `Forgot your password?`,
  `Create an account` and `Email me a sign-in link`.
- Signed out, `/member/auth/account` redirected to `/member/auth/login` with
  the same sign-in form.

### Default auth scope (`/auth`)

- `Create an account` opened `/auth/register`, titled `Create account · iron`,
  with heading `Create your account`, fields `Email`, `Password`,
  `Confirm password`, button `Create account`, and link
  `Already registered? Sign in`.
- Registered `gate@example.com` and submitted. The browser went to `/` home.
  `/auth/account` showed title `Your account · iron`, heading `Your account`,
  `Signed in as gate@example.com.`, sections `Email`, `Password`,
  `Two-factor authentication`, `API tokens`, `Delete account`, and `Session`
  with a `Sign out` button.
- `Sign out` submitted `/auth/logout` and landed on `/auth/login`. Going to
  `/auth/account` again redirected to `/auth/login`.
- Signed in with `gate@example.com` and the same password. The browser went to
  `/` home, and `/auth/account` showed `Signed in as gate@example.com.` again.

### Named auth scope (`/member/auth`)

- Registered `member@example.com` at `/member/auth/register`; the browser went
  to `/` home. `/member/auth/account` showed `member@example.com` and form
  actions under `/member/auth/...`.
- `Sign out` landed on `/member/auth/login`; `/member/auth/account` again
  redirected to `/member/auth/login`.
- Signed in as `member@example.com`; the browser went to `/` home and
  `/member/auth/account` showed `member@example.com`.
- With both scopes signed in, `/member/auth/account` showed
  `member@example.com` and `/auth/account` showed `gate@example.com`: the two
  scopes keep separate sessions.

### Admin page (`/admin/posts`)

- A signed-out browser session could open `/admin/posts`, because the
  generated admin namespace is mounted without authentication (the generator
  prints a warning and a TODO to guard it). The index was titled
  `Post · Admin` with heading `Post`, columns ID, TITLE, BODY, CREATED AT,
  UPDATED AT, ACTIONS, empty state `No records yet.`, and a `New Post` link.
- **Broke:** the header `New Post` link pointed to `/admin/posts#new` and
  stayed on the index, because the index has no `#new` form. I changed the
  header link to `<base>/new` in `crates/iron-admin/src/render.rs` and added
  `header_new_link_opens_the_new_form` in `crates/iron-admin/src/tests/index.rs`.
  After the rebuild, `New Post` opened `/admin/posts/new`, titled
  `New Post · Post`, with heading `New Post`, fields `Title` and `Body`,
  buttons `Create Post` and `Cancel`.
- Create: submitted Title `Admin gate post` and Body
  `Created from the admin page in the browser gate on 2026-12-26.` The server
  log showed `POST /admin/posts` 302 then `GET /admin/posts` 200. The flash was
  `Post was created.`, and row ID 1 showed the title, body, and `View`,
  `Edit`, `Delete` actions.
- Edit: `Edit` opened `/admin/posts/1/edit`, titled `Edit Post · Post`, heading
  `Edit Post`, with the saved values filled in. Submitted Title
  `Admin gate post (edited)` and Body
  `Edited from the admin page in the browser gate.` through
  `PATCH /admin/posts/1` (method override) 302 then `GET /admin/posts` 200.
  The flash was `Post was updated.` and row 1 showed the new title and body.
- Delete: submitted the row Delete form (`_method=delete`). The server log
  showed `DELETE /admin/posts/1` 302 then `GET /admin/posts` 200. The flash was
  `Post was deleted.` and the page showed `No records yet.`
- On the fixed build I also created `Admin link fix post` (row ID 2) from the
  `New Post` link (`Post was created.`) and deleted it (`Post was deleted.`,
  empty list again).

### Validation error pages

- Public scaffold `/posts/new`: submitted the empty form. The server log showed
  `POST /posts` 422; the page stayed at `/posts` and re-rendered heading
  `New post` with `Please fix the following:` and list items
  `Title can't be blank` and `Body can't be blank`. I then typed Title
  `Typed title kept on error` with Body still empty and submitted: `POST
  /posts` 422, the error list showed only `Body can't be blank`, and the Title
  field kept `Typed title kept on error`.
- Admin `/admin/posts/new`: submitted the empty form: `POST /admin/posts` 422;
  the page re-rendered heading `New Post` with `This Post could not be saved:`
  and list items `Title can't be blank` and `Body can't be blank`, plus
  `can't be blank` next to each field. I then typed Title `Admin gate post`
  with Body still empty and submitted: 422, the error list showed only
  `Body can't be blank`, and the Title field kept `Admin gate post`.
- The browser console had four 422 errors, one for each deliberate invalid
  submit; no other console errors. Every other page and stylesheet request
  returned 200 or 304.

### Home page command card

- Fixed the cosmetic note from the first gate in
  `crates/iron-cli/src/templates.rs`: the generated stylesheet now has
  `.card pre { white-space: pre-wrap; overflow-wrap: anywhere; }`, and
  `templates::tests::scaffold_views_post_delete_forms` checks it.
- In the browser at 1281x720 the `Add a resource` card shows
  `iron generate scaffold post title:string body:text` on two lines. Each
  `.card pre` had `scrollWidth` 273 equal to `clientWidth` 273 and no
  horizontal overflow; the screenshot confirmed the wrapped command. The
  other two card commands fit on one line.

### Checks

- `cargo fmt --all -- --check`: pass.
- `cargo test -p iron-admin --offline header_new_link_opens_the_new_form`: 1
  passed, 0 failed (41 filtered).
- `cargo test -p iron-cli --offline --bin iron scaffold_views_post_delete_forms`:
  1 passed, 0 failed (346 filtered).
- Release rebuild `cargo build -p iron-cli --release --offline` at `a1b2b658`:
  6,833,152 bytes, sha256 `a47ac0cf…`, under the 7,815,552 ceiling.
- Full perf gate
  `node scripts/perf-budget.mjs --json benchmarks/results/2026-12-26-windows-admin-auth-gate-perf-budget.json`
  passed every row: routed 2,701 ns, overhead 1,510.3 ns, 19 allocations /
  4,869 bytes, `current_user` 1.2 µs, API-token 1.7 µs, cold start 25.4 ms,
  DB fixture browse 0.7 ms / read 0.6 ms, load p50 53.8 µs / p99 170.8 µs /
  13.1 MiB / 0 errors.
- Site docs `bun run docs`, `bun run test:docs`, `bun run check:docs`: pass.
  Release artifact and provenance checks: pass after the records-only refresh.

### How the browser was driven

The desktop Freebuff window stayed minimized. Links and buttons were activated
in the rendered page and forms were submitted natively, with values typed into
the real form fields through the browser panel. Every page result was read
from the rendered page (snapshots, a screenshot and in-page checks); the
`iron dev` log was checked for page, admin and posts requests. Auth routes are
mounted separately and do not appear in the `iron dev` request log. Pointer
clicks were not verified in this run.

## Third gate: admin sign-in guard and app name (2026-12-26)

- **Date:** 2026-12-26
- **Commit tested:** `cf95c387` (release CLI built from this commit; the docs
  record follows it).
- **Host:** Windows 10 x64, Git Bash
- **CLI binary:** `target/release/iron.exe`, 6,834,688 bytes, sha256
  `85a4461db4c2a3d0b3b81815911bf06df6c1da0be0c42be19b442797b962c4cf`
- **Browser:** Freebuff Local browser (packaged Chromium, Electron):
  Chromium 156.0.8078.109, Electron 45.5.0, Freebuff 0.0.213, Windows 10 x64.
  User agent: same as the first gate above.
- **Result:** Pass. No app bug broke the path.

The rule now written in the generated `src/admin.rs`, the `iron-admin` README
and the `RequireSignIn` docs:

- When the app installs the **default** auth scope (`Application::install_auth`,
  which `iron generate auth` does), every generated admin action requires a
  signed-in user. A signed-out request gets `302` to
  `/auth/login?next=<encoded path and query>`. The login page says
  "Sign in to continue.", keeps `next` in a hidden field, and after sign-in
  returns to the requested admin page. Register and the TOTP step carry `next`
  the same way. `next` must be a same-origin path starting with one `/`, at
  most 2048 bytes, with no backslash or control characters; anything else is
  ignored and sign-in uses `after_sign_in_path`.
- When the app does **not** install the default auth scope (no
  `iron generate auth`), `RequireSignIn` passes every request through and the
  admin stays open as before. A named scope installed only with
  `install_auth_in` is not the default scope and also leaves the admin open;
  that admin needs a custom guard.

### Commands

Fresh temp apps in `$TEMP/iron-admin-guard-gate` with the same `IRON_PATH`:

```sh
export IRON_PATH="C:/Project/ironruby/work/iron-auth-mail/crates/iron"
IRON=/c/Project/ironruby/work/iron-auth-mail/target/release/iron.exe
rm -rf "$TEMP/iron-admin-guard-gate" && mkdir -p "$TEMP/iron-admin-guard-gate"
cd "$TEMP/iron-admin-guard-gate"
"$IRON" new demo
cd demo
"$IRON" generate model post title:string body:text
"$IRON" generate admin post
"$IRON" generate auth
PORT=3000 "$IRON" dev
```

A second app `demo-noauth` ran `iron new`, `generate model post` and
`generate admin post` only, with no `generate auth`, on the same port after
stopping the first server.

Output: admin printed `Mounted /admin/posts.` and `Admin pages require a
signed-in user when auth is installed; without auth they stay open.` The
generated `src/routes.rs` wrapped the controller in
`iron::auth::RequireSignIn<iron_admin::AdminController<...>>`; the generated
`src/auth.rs` set `app_name: "demo".to_string()` from `APP_NAME`. `iron dev`
listened on `http://127.0.0.1:3000` with 10 routes.

### Steps and observed results

- Signed-out `/admin/posts?q=gate`: redirected to
  `/auth/login?next=%2Fadmin%2Fposts%3Fq%3Dgate`, title `Sign in · demo`,
  heading `Welcome back`, text `Sign in to demo.` and
  `Sign in to continue.`, hidden `next` value `/admin/posts?q=gate`, and
  `Create an account` linking to
  `/auth/register?next=%2Fadmin%2Fposts%3Fq%3Dgate`. The dev log showed
  `GET /admin/posts?q=gate` `302 Found`.
- Followed `Create an account`: `/auth/register?next=%2Fadmin%2Fposts%3Fq%3Dgate`,
  title `Create account · demo`, hidden `next` `/admin/posts?q=gate`, and
  `Already registered? Sign in` linking to
  `/auth/login?next=%2Fadmin%2Fposts%3Fq%3Dgate`. Typed `gate@example.com`
  and the password into the real fields through the browser panel; native
  submit returned to `/admin/posts?q=gate` with `Post` and `No records yet.`;
  the dev log showed `200 OK`.
- Signed in, `/admin/posts/new` opened the `New Post` form with `Title` and
  `Body` fields (`200 OK`).
- Signed out from `/auth/account` (`Sign out`). `/admin/posts?q=gate` again
  redirected to `/auth/login?next=%2Fadmin%2Fposts%3Fq%3Dgate`; typed the
  email and password and submitted. The login page said `Sign in to demo.`
  and `Sign in to continue.`; sign-in returned to `/admin/posts?q=gate` with
  `No records yet.` (`200 OK` in the dev log).
- Signed out, `/auth/login?next=https%3A%2F%2Fevil.example` showed
  `Sign in to demo.` only: no hidden `next` input and no `Sign in to continue.`
  Signing in went to `/` (home page), not to the external URL.
- App without auth (`demo-noauth`): `/admin/posts` opened directly with `Post`
  and `No records yet.` (`200 OK`); no sign-in page and no `src/auth.rs`.
- Browser console was empty; no console errors were reported.

### Checks

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --offline -p iron-framework -p iron-auth-core -p iron-admin
  -p iron-cli --all-targets -- -D warnings`: pass.
- `cargo test -p iron-admin --offline --lib auth_guard`: 4 passed, 0 failed
  (signed-out redirect and return after register and after sign-in,
  signed-in page, external `next` rejection, app without auth open).
- `cargo test -p iron-auth-core --offline --lib`: 103 passed, 0 failed, 1
  ignored.
- `cargo test -p iron-framework --offline --lib auth::tests`: 33 passed, 0
  failed.
- `cargo test -p iron-cli --offline --test first_run_text`: 14 passed, 0
  failed; `--bin iron auth_generator`: 4 passed; `--bin iron admin_generator`:
  2 passed.
- Release rebuild `cargo build --release --offline -p iron-cli --bin iron` at
  `cf95c387`: 6,834,688 bytes, sha256 `85a4461d…`, under the 7,815,552
  ceiling.
- Full perf gate
  `node scripts/perf-budget.mjs --json benchmarks/results/2026-12-26-windows-admin-guard-perf-budget.json`
  passed every row: routed 4,175.7 ns, overhead 2,868.5 ns, 19 allocations /
  4,869 bytes, `current_user` 1.3 µs, API-token 1.9 µs, cold start 59.1 ms,
  DB fixture browse 1.0 ms / read 0.8 ms, load p50 108.7 µs / p99 700 µs /
  8 MiB / 0 errors.
- Site docs `bun run docs`, `bun run test:docs`, `bun run check:docs`: pass.
  Release artifact and provenance checks: pass after the records-only refresh.

### How the browser was driven

The desktop Freebuff window stayed minimized. Links were activated in the
rendered page and forms were submitted natively, with values typed into the
real form fields through the browser panel. Every page result was read from
the rendered page (snapshots and in-page checks); the `iron dev` log was
checked for admin requests. Auth routes are mounted separately and do not
appear in the `iron dev` request log. Pointer clicks were not verified in this
run.

## Fourth gate: phone width and shared mobile CSS (2026-12-27)

- **Date:** 2026-12-27
- **Commit tested:** `b686ab7e` (branch `feat/iron-core-roundtrip`; the
  release CLI was built from this tree; the docs record follows it).
- **Host:** Windows 10 x64, Git Bash
- **CLI binary:** `target/release/iron.exe`, 6,836,736 bytes. The gate binary
  from the `b686ab7e` tree had sha256
  `60cde84582fdc2bdf6af0b7deb838bdf5f763592dd1bdb20fb59eac399211794`; the
  final release rebuild from the same tree has sha256 `95d47def…` (see
  Checks).
- **Browser:** Freebuff Local browser (packaged Chromium, Electron):
  Chromium 156.0.8078.109, Electron 45.5.0, Freebuff 0.0.213, Windows 10 x64.
  User agent: same as the first gate above.
- **Viewports:** 390x844 (~390 px phone), 768x1024 (tablet) and 1280x900
  (desktop before and after).
- **Result:** Pass after shared CSS fixes. All ten pages fit the phone screen
  with no sideways scroll and no tap target under 40 px; 768 px and desktop
  keep the existing layout.

### Commands

Fresh temp app in `$TEMP/iron-mobile-gate/final/demo` with the same `IRON_PATH`:

```sh
export IRON_PATH="C:/Project/ironruby/work/iron-auth-mail/crates/iron"
IRON=/c/Project/ironruby/work/iron-auth-mail/target/release/iron.exe
rm -rf "$TEMP/iron-mobile-gate/final" && mkdir -p "$TEMP/iron-mobile-gate/final"
cd "$TEMP/iron-mobile-gate/final"
"$IRON" new demo
cd demo
"$IRON" generate scaffold post title:string body:text
"$IRON" generate admin post
"$IRON" generate auth
PORT=3000 "$IRON" dev
```

Output: every command exited 0. `iron dev` listened on
`http://127.0.0.1:3000` with 19 routes and database
`file:db/development.json`.

### Before and after at 390x844

Before the fix, on the same kind of fresh app:

- `/admin/posts` broke the page width: the document had `scrollWidth` 614
  against `clientWidth` 390, the table was 590 px wide from x=24 to 614, and
  the `UPDATED AT` and `ACTIONS` columns were cut off.
- Tap targets were under about 40 px: the scaffold topbar brand was 26 px
  high, nav links 21 px high and the footer `iron` link 19 px high; scaffold
  table actions `Show`, `Edit` and `Delete` were 26 px high; `Save` was 35 px
  high and back links 21 px high; auth buttons were 39 px high, auth links
  20 px high, and the `Keep me signed in` checkbox was 13x13 px; admin header
  links were 24/21 px high and admin table action links 21 px high.

After the fix, on the fresh app built from `60cde845…`:

- `/admin/posts`: the document stays at the viewport width (`scrollWidth`
  equals `clientWidth`, 390); the table is 614 px wide inside a `.table-wrap`
  box 358 px wide (`overflow-x: auto`, `scrollWidth` 614, `clientWidth` 358).
  The box scrolls 256 px to the right to show `UPDATED AT` and `ACTIONS`; the
  page itself does not scroll sideways.
- All visible controls on all ten pages are at least 40 px wide and 40 px
  high. The checkbox uses its 44 px-high label as the tap target; the box is
  now 20x20 px.
- At 390 px: home cards stack in one column (343 px wide) and the command
  text wraps; scaffold list actions are `Show` 50x44, `Edit` 44x44 and
  `Delete` 57x44; scaffold form fields are 324 px wide and `Save` is 44 px
  high; admin new inputs are 358x44 and its buttons are 44 px high; sign-in
  card is 366 px wide with 46 px inputs, a 44 px button and 40 px links;
  account inputs are 309x46, its buttons 309x44 and its links 40 px high;
  admin header links are 44 px high and admin table actions are 40 to 44 px
  high.
- Screenshots of the home, scaffold list, admin list and sign-in pages show
  no overlapping text and no clipped controls. The admin table scrolls inside
  its own box.

### Pages walked (fresh app, 390x844)

- **Home `/`**: loaded; 3 cards stacked; no sideways scroll.
- **Scaffold list `/posts`**: empty state and one-row table fit; actions are
  44 px high; no sideways scroll.
- **New post `/posts/new`**: title and body fields are 324 px wide; `Save` is
  44 px high; no sideways scroll.
- **Edit form `/posts/1/edit`**: saved title and body values shown; fields
  and buttons fit; no sideways scroll.
- **Validation error page**: empty submit gave `POST /posts` 422, heading
  `New post`, `Please fix the following:`, `Title can't be blank` and
  `Body can't be blank`; no sideways scroll.
- **Sign-in `/auth/login?next=%2Fadmin%2Fposts`**: signed-out `/admin/posts`
  redirected here with hidden `next` `/admin/posts`; card is 366 px wide; no
  sideways scroll.
- **Sign-up `/auth/register?next=%2Fadmin%2Fposts`**: three 46 px fields, a
  44 px button and a 40 px link; registering `gate@example.com` returned to
  `/admin/posts`; no sideways scroll.
- **Account `/auth/account`**: all six sections render in a 351 px-wide card
  (375 px layout width with the scrollbar); inputs, buttons and links meet
  the tap target size; no sideways scroll.
- **Admin list `/admin/posts`**: signed in; table scrolls inside `.table-wrap`
  as above; header brand and `New Post` are 44 px high; no page overflow.
- **Admin new `/admin/posts/new`**: two 358x44 inputs, `Create Post` and
  `Cancel` 44 px high; no sideways scroll.

### 768 px and desktop

- At 768x1024 all ten pages have no sideways scroll. The app topbar keeps its
  desktop 55 px height, the admin header 53 px, the admin table is 720 px
  wide inside a 720 px wrapper (no scroll needed), and the auth card stays
  420 px wide and centered. The mobile rules apply only below 40rem (640 px),
  so 768 px uses the desktop layout.
- At 1280x900 every measured bounding box is equal before and after the fix:
  home topbar 55 px high, main 1024 px wide at x=128, three 315x277 cards;
  scaffold `New post` form 544x353 at x=152, y=158; admin list header 53 px
  high, main 960x160 at x=160, table 912x106 at x=184; admin new form
  912x209 at x=184; sign-in card 420x477 at x=430; register card 420x507 at
  x=430; account card 420x1633 at x=423. The `.table-wrap` boxes match their
  tables exactly, so they add no desktop change.

### What broke, what changed

- **Broke:** the admin list overflowed sideways at 390 px, and shared
  controls and links across generated scaffold, auth and admin pages had tap
  targets under 40 px.
- **Fixed in shared CSS and markup (no new dependency):**
  - `crates/iron-cli/src/templates.rs`: app CSS `@media (max-width: 40rem)`
    rules for padding, topbar/brand/nav, buttons, link buttons, table actions,
    record details and back/footer links; `.table-wrap` box around scaffold
    index tables; test checks.
  - `crates/iron-admin/src/html.rs` and `render.rs`: admin CSS mobile rules
    for header, links, buttons, inputs, search, pagination and details; the
    `.table-wrap` box around the admin index table; test checks.
  - `crates/iron-auth-core/src/page.rs`: built-in auth CSS mobile rules for
    card padding, inputs, buttons, the checkbox row, links and providers.
  - `crates/iron-cli/src/auth_views.rs`: the generated auth view CSS template
    gets the same mobile rules.
- **Still open:** a full pointer-click pass with the Freebuff window visible,
  other browsers (Firefox, WebKit), `iron dev --refresh`, auth
  emails/OAuth/passkeys/TOTP/API tokens, an admin guarded only by a named
  auth scope, screens below 320 px or high zoom, and the earlier roadmap items
  that need other hosts or Nick.

### Checks

- `cargo fmt --all -- --check`: pass.
- `cargo test -p iron-admin --offline --lib render::tests`: 6 passed, 0
  failed (40 filtered out).
- `cargo test -p iron-cli --offline --bin iron scaffold_views_post_delete_forms`:
  1 passed, 0 failed (346 filtered out).
- `cargo test -p iron-auth-core --offline --lib`: 103 passed, 0 failed, 1
  ignored.
- `cargo clippy --offline -p iron-admin -p iron-auth-core -p iron-cli
  --all-targets -- -D warnings`: pass.
- Release rebuild `cargo build --release -p iron-cli --locked` at `b686ab7e`:
  6,836,736 bytes, sha256
  `95d47def7cc131ece549480b251a6d7bd3e8ff6af064fa01354f55ea311f5589`, under
  the 7,815,552 ceiling.
- Full perf gate
  `node scripts/perf-budget.mjs --json benchmarks/results/2026-12-27-windows-phone-layout-perf-budget.json`
  passed every row: routed 2,682.9 ns, overhead 1,454.4 ns, 19 allocations /
  4,869 bytes, CLI 6,836,736 bytes, `current_user` 1.2 µs, API-token 1.7 µs,
  cold start 34.2 ms, DB fixture browse 0.9 ms / read 0.7 ms, load p50
  60.5 µs / p99 257.6 µs / 13.1 MiB / 0 errors.
- Site docs `bun run docs`, `bun run test:docs`, `bun run check:docs`: pass.
  Release artifact and provenance checks: pass after the records-only refresh.

## Still open after four gates

- Full pointer-click pass with the Freebuff window visible.
- Other browsers (Firefox, WebKit), `iron dev --refresh`.
- Screens below 320 px wide, high zoom, and pages for a named auth scope were
  not tested in this gate.
- Auth password reset, confirmation and magic-link emails (the generated
  default uses `NoopMailer` and discards mail), OAuth, passkeys, TOTP and
  API-token pages.
- An admin guarded only by a named auth scope (`install_auth_in` without the
  default scope) still needs a custom guard; the generated guard covers the
  default scope only.
- Earlier roadmap items that need other hosts or Nick are unchanged.
