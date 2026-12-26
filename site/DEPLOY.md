# Deploy the site

The site is static. `site/public` is served as-is, with `site/deploy.json` as
the manifest. Nothing is built at deploy time, so the committed HTML must
already match the Markdown.

## Before a deploy

1. `cd site && bun install --frozen-lockfile` (once per checkout).
2. Make sure the tree is clean and the commit is pushed: `git status` is empty
   and `git rev-parse HEAD` equals the remote branch.
3. `cd site && bun run check:docs` — the HTML under `site/public/docs` must
   match the Markdown sources.
4. `cd site && bun run stamp` — writes `site/public/build.json` with the
   commit, time and a dirty flag. It refuses a dirty tree. The file is
   ignored by git and is never committed.
5. `cd site && bun run check:links` — optional, checks the current production
   site before the change.

## Preview

1. Deploy the `site` folder to the preview environment of site **Iron docs**
   (id `8daaa0b8-a91e-4414-857c-43d2bee8407e`) with the site deploy tool. The
   manifest is `site/deploy.json`.
2. `cd site && bun run check:live <preview-deploy-url>` — the stamp commit and
   the page bytes must match this checkout.
3. `cd site && bun run check:links <preview-deploy-url>` — every internal
   link, fragment and external link must pass.

## Production

1. Deploy the same files to production.
2. `cd site && bun run check:live https://iron-docs-hom6sa.freebuff.site/` —
   must print `ok` for the commit and every page.
3. `cd site && bun run check:links https://iron-docs-hom6sa.freebuff.site/` —
   must exit 0.

If `check:live` says the commit differs, the deploy is stale. Deploy again;
do not edit the stamp by hand.

## Hosts

- **Live site:** <https://iron-docs-hom6sa.freebuff.site> — site "Iron docs", id `8daaa0b8-a91e-4414-857c-43d2bee8407e`. Read `/build.json` on that host for the deployed commit.
- The preview environment of the same site is for checks before production. Do not link it as the live site.
- The former docs hosts are retired and must not be linked as current.
- <https://bindles.github.io/iron-core/> is a mirror of the Iron Core demo. It
  is not the canonical host for the docs or the demo.
