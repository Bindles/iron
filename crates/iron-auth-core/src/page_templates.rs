//! Optional HTML overrides for the built-in auth pages.
//!
//! An application may place files such as `login.html` or `account.html` in
//! the directory named by [`AuthConfig::views_dir`]. A file with the same
//! page name replaces the built-in page. Missing files keep the built-in page.
//!
//! Templates use `{{ name }}` placeholders. Values are HTML-escaped, except
//! the built-in inner markup exposed as `{{content}}`, which is already
//! escaped by the page builder. Unknown placeholders stay unchanged.

use crate::config::AuthConfig;

/// Render `<page>.html` from the configured views directory when it exists.
///
/// `variables` adds page-specific escaped values. They are looked up after the
/// built-in `page`, `app_name`, `title`, `scope` and `content` names.
pub(crate) fn render_override(
    config: &AuthConfig,
    page: &str,
    title: &str,
    content: &str,
    variables: &[(&str, &str)],
) -> Option<String> {
    let directory = config.views_dir.as_ref()?;
    if page.is_empty()
        || !page
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
    {
        return None;
    }
    let path = directory.join(format!("{page}.html"));
    let template = std::fs::read_to_string(path).ok()?;
    let lookup = |name: &str| -> Option<(&str, bool)> {
        match name {
            "page" => return Some((page, false)),
            "app_name" => return Some((config.app_name.as_str(), false)),
            "title" => return Some((title, false)),
            "scope" => return Some((config.scope.as_str(), false)),
            "content" => return Some((content, true)),
            _ => {}
        }
        variables
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| (*value, false))
    };

    let mut output = String::with_capacity(template.len() + content.len());
    let mut rest = template.as_str();
    while let Some(start) = rest.find("{{") {
        output.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            output.push_str(&rest[start..]);
            return Some(output);
        };
        let name = after[..end].trim();
        if let Some((value, raw)) = lookup(name) {
            if raw {
                output.push_str(value);
            } else {
                output.push_str(&escape_html(value));
            }
        } else {
            output.push_str(&rest[start..start + 2 + end + 2]);
        }
        rest = &after[end + 2..];
    }
    output.push_str(rest);
    Some(output)
}

fn escape_html(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_escaped_variables_and_raw_content_but_keeps_unknown_tokens() {
        let directory =
            std::env::temp_dir().join(format!("iron-auth-page-templates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("login.html"),
            "<h1>{{ title }}</h1><p>{{email}}</p>{{ content }}<i>{{ unknown }}</i>",
        )
        .unwrap();
        let config = AuthConfig {
            views_dir: Some(directory.clone()),
            ..AuthConfig::default()
        };
        let rendered = render_override(
            &config,
            "login",
            "Sign <in>",
            "<p>inner</p>",
            &[("email", "a<b>&\"'@example.com")],
        )
        .unwrap();
        assert_eq!(
            rendered,
            "<h1>Sign &lt;in&gt;</h1><p>a&lt;b&gt;&amp;&quot;&#39;@example.com</p><p>inner</p><i>{{ unknown }}</i>"
        );
        assert!(render_override(&config, "register", "Title", "body", &[]).is_none());
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn rejects_page_names_that_look_like_paths() {
        let config = AuthConfig {
            views_dir: Some(std::env::temp_dir()),
            ..AuthConfig::default()
        };
        assert!(render_override(&config, "../login", "Title", "body", &[]).is_none());
        assert!(render_override(&config, "Login", "Title", "body", &[]).is_none());
    }
}
