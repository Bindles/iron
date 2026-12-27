//! The HTML scaffolding: escaping, query encoding and the page shell.

use iron::http::escape_html;
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};

/// The one stylesheet the admin ships.
///
/// It is embedded in every rendered page, so an application does not have to
/// copy a file into `public/` and the admin works on a read-only filesystem.
pub const CSS: &str = "\
:root { color-scheme: light; }
* { box-sizing: border-box; }
body { margin: 0; font: 16px/1.5 system-ui, -apple-system, \"Segoe UI\", sans-serif; color: #1f2933; background: #f6f7f9; }
a { color: #0b5fff; }
.admin-header { display: flex; align-items: center; gap: 1.5rem; padding: .9rem 1.5rem; background: #1f2933; color: #fff; }
.admin-header a { color: #fff; text-decoration: none; }
.admin-header .brand { font-weight: 700; }
.admin-header nav { margin-left: auto; }
main { max-width: 60rem; margin: 2rem auto; padding: 0 1.5rem; }
h1 { font-size: 1.6rem; margin: 0 0 1rem; }
table { width: 100%; border-collapse: collapse; background: #fff; }
.table-wrap { max-width: 100%; overflow-x: auto; -webkit-overflow-scrolling: touch; }
th, td { padding: .55rem .75rem; text-align: left; border-bottom: 1px solid #e4e7eb; vertical-align: top; }
th { background: #eef0f3; font-size: .85rem; text-transform: uppercase; letter-spacing: .03em; }
form.search { display: flex; gap: .5rem; margin-bottom: 1rem; }
input[type=\"search\"], input[type=\"text\"], input[type=\"email\"], input[type=\"password\"], input[type=\"number\"], input[type=\"datetime-local\"], textarea { width: 100%; max-width: 34rem; padding: .45rem .55rem; border: 1px solid #cbd2d9; border-radius: .25rem; font: inherit; }
textarea { min-height: 8rem; }
label { display: block; font-weight: 600; margin-bottom: .25rem; }
.field { margin-bottom: 1rem; }
.field-error { color: #b42318; margin: .2rem 0 0; }
.errors { background: #fde8e8; border: 1px solid #f5b5b5; padding: .75rem 1rem; margin-bottom: 1rem; }
.flash { padding: .65rem 1rem; margin-bottom: 1rem; border-radius: .25rem; }
.flash.notice { background: #e3f7e8; border: 1px solid #b7e2c1; }
.flash.alert { background: #fde8e8; border: 1px solid #f5b5b5; }
.button, button { display: inline-block; padding: .45rem .8rem; border: 1px solid #0b5fff; border-radius: .25rem; background: #0b5fff; color: #fff; font: inherit; text-decoration: none; cursor: pointer; }
.button.secondary { background: #fff; color: #0b5fff; }
button.danger { background: #b42318; border-color: #b42318; }
form.inline { display: inline; }
.actions { text-align: right; white-space: nowrap; }
.pagination { display: flex; gap: .4rem; margin-top: 1rem; }
.pagination a, .pagination span { padding: .3rem .55rem; border: 1px solid #cbd2d9; border-radius: .25rem; text-decoration: none; background: #fff; }
.pagination .pagination-current { background: #1f2933; color: #fff; border-color: #1f2933; }
dl { display: grid; grid-template-columns: 10rem 1fr; gap: .4rem 1rem; background: #fff; padding: 1rem; border: 1px solid #e4e7eb; }
dt { font-weight: 600; }
dd { margin: 0; overflow-wrap: anywhere; }
@media (max-width: 40rem) {
main { margin: 1.25rem auto; padding: 0 1rem; }
.admin-header { flex-wrap: wrap; gap: 0 0.75rem; padding: 0.65rem 1rem; }
.admin-header a { display: inline-flex; align-items: center; justify-content: center; min-height: 44px; min-width: 44px; }
.admin-header .brand { padding-right: 0.25rem; }
.admin-header nav { display: flex; flex-wrap: wrap; gap: 0 0.25rem; }
.admin-header nav a { padding: 0 0.5rem; }
.button, button { display: inline-flex; align-items: center; justify-content: center; min-height: 44px; padding: 0.55rem 0.9rem; }
input[type=\"search\"], input[type=\"text\"], input[type=\"email\"], input[type=\"password\"], input[type=\"number\"], input[type=\"datetime-local\"] { min-height: 44px; }
.actions a, th a { display: inline-flex; align-items: center; justify-content: center; min-height: 40px; min-width: 40px; padding: 0 0.25rem; }
.actions { text-align: left; }
form.search { flex-wrap: wrap; }
form.search input[type=\"search\"] { flex: 1 1 12rem; }
.pagination a, .pagination span { display: inline-flex; align-items: center; justify-content: center; min-height: 40px; min-width: 40px; padding: 0.35rem 0.6rem; }
dl { grid-template-columns: 1fr; gap: 0.15rem; }
dt { margin-top: 0.75rem; }
dt:first-child { margin-top: 0; }
dd { margin-bottom: 0.5rem; }
}
";

/// The characters percent-encoded in a link's query values.
///
/// `&` and `=` are separators, so a value that contains one must be encoded or
/// the next parameter changes meaning. `%` is encoded so a literal percent
/// cannot be read as an escape.
const QUERY: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'&')
    .add(b'+')
    .add(b'=')
    .add(b'?')
    .add(b'/');

/// Escape text for an element body or a quoted attribute.
pub(crate) fn escape(value: &str) -> String {
    escape_html(value)
}

/// Percent-encode one query value.
pub(crate) fn encode(value: &str) -> String {
    utf8_percent_encode(value, QUERY).to_string()
}

/// Wrap `body` in the admin's HTML document.
pub(crate) fn document(title: &str, body: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{}</title>\n<style>\n{CSS}</style>\n</head>\n<body>\n{body}\n</body>\n</html>\n",
        escape(title)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_values_keep_their_own_boundaries() {
        assert_eq!(encode("a b&c=d"), "a%20b%26c%3Dd");
        assert_eq!(encode("100%"), "100%25");
        assert_eq!(encode("plain-title"), "plain-title");
    }

    #[test]
    fn escaping_covers_every_significant_character() {
        assert_eq!(
            escape("<b>Tom & Jerry's</b>"),
            "&lt;b&gt;Tom &amp; Jerry&#39;s&lt;/b&gt;"
        );
    }
}
