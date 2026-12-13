from pathlib import Path

readme = Path("README.md")
text = readme.read_text()
anchor = "**Rails' conventions, in Rust, on [tokio](https://tokio.rs) and [axum](https://github.com/tokio-rs/axum).**\n\n"
note = (
    "<!-- repo-only -->\n"
    "**Site:** <https://ironrails-vision-rhkd1q.freebuff.site> \u2014 the home page, this\n"
    "README as HTML, the auth manual and the Go port notes. The hostname keeps its\n"
    "old project name; the URL is stable.\n"
    "<!-- /repo-only -->\n\n"
)
assert "ironrails-vision" not in text, "README already has the site note"
assert text.count(anchor) == 1, "README anchor is not unique"
readme.write_text(text.replace(anchor, anchor + note, 1))

renderer = Path("site/render-docs.mjs")
js = renderer.read_text()
helper_anchor = "const stripInlineMarkdown = (value) =>"
helper = (
    "// A repo-only block is for the GitHub README, not the site page. The site is\n"
    "// already the site, so a note like its own URL is noise there.\n"
    "const stripRepoOnly = (markdown) =>\n"
    "  markdown.replace(/<!--\\s*repo-only\\s*-->[\\s\\S]*?<!--\\s*\\/repo-only\\s*-->\\s*/g, \"\");\n\n"
    "const stripInlineMarkdown = (value) =>"
)
assert "stripRepoOnly" not in js, "renderer already strips repo-only blocks"
assert js.count(helper_anchor) == 1, "renderer anchor is not unique"
js = js.replace(helper_anchor, helper, 1)

call_old = "const markdown = rewriteLinks(source, page);"
call_new = "const markdown = rewriteLinks(stripRepoOnly(source), page);"
assert js.count(call_old) == 1, "render call is not unique"
renderer.write_text(js.replace(call_old, call_new, 1))
