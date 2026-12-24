# Hello hot reload example

A small iron app for trying hot reload in four ways: a text change, a style
change, a keyed list insert and a form value that survives a full reload.

## Run

From the repository root:

```sh
bash examples/hello-hot-reload/run.sh
```

Open <http://127.0.0.1:3000>. The script builds `iron` if needed and starts
`iron dev --refresh` in this folder. That is the same path the browser gate
uses. Stop the server with Ctrl+C.

## Try the four edits

1. **Text change** — in `views/home/index.html.erb`, change
   `Hello from iron` to `Hello from hot reload` and save. The text patches in
   place without a full reload.
2. **Style change** — in `public/app.css`, change `--accent: #c2410c;` to
   `--accent: #1d4ed8;` and save. The heading color changes in place.
3. **Keyed list insert** — in `views/home/index.html.erb`, add
   `<li data-key="three">Third item</li>` before `</ul>` inside `#demo-list`
   and save. The new keyed item is inserted in place and the form value stays.
4. **Form value across a reload** — type your name in the field, then in
   `public/demo.js` change `"first"` to `"second"` and save. The page does a
   full reload and keeps your text.

`scripts/hello-hot-reload-gate.mjs` checks all four steps in Chromium.
