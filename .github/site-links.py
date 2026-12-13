from pathlib import Path

readme = Path("README.md")
text = readme.read_text()

old = (
    "**Rails' conventions, in Rust, on [tokio](https://tokio.rs) and [axum](https://github.com/tokio-rs/axum).**\n\n"
    "<!-- repo-only -->\n"
    "**Site:** <https://ironrails-vision-rhkd1q.freebuff.site> \u2014 the home page, this\n"
    "README as HTML, the auth manual and the Go port notes. The hostname keeps its\n"
    "old project name; the URL is stable.\n"
    "<!-- /repo-only -->"
)
new = (
    "**Rails' conventions, in Rust, on [tokio](https://tokio.rs) and [axum](https://github.com/tokio-rs/axum).**"
)
assert text.count(old) == 1, "old site note is not where expected"
text = text.replace(old, new, 1)

bar = (
    "<!-- repo-only -->\n"
    "**[Website](https://ironrails-vision-rhkd1q.freebuff.site)** \u00b7 "
    "**[Manual](https://ironrails-vision-rhkd1q.freebuff.site/docs/readme)** \u00b7 "
    "**[Auth](https://ironrails-vision-rhkd1q.freebuff.site/docs/auth)** \u00b7 "
    "**[Go port](https://ironauth-oa2pif.freebuff.site/)**\n"
    "<!-- /repo-only -->\n\n"
)
anchor = "# iron\n\n[![CI]"
assert text.count(anchor) == 1, "README head is not where expected"
text = text.replace(anchor, "# iron\n\n" + bar + "[![CI]", 1)
readme.write_text(text)
