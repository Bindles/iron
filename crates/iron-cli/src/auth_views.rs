//! `iron generate auth:views`: write starter HTML templates that override the
//! built-in auth pages.
//!
//! The auth core checks [`AuthConfig::views_dir`] before a built-in page. For
//! an iron application the default directory is `views/auth` for the `user`
//! scope and `views/auth/<scope>` for a named scope. A template uses
//! `{{ name }}` placeholders; values are escaped and `{{content}}` inserts the
//! built-in inner markup.

use std::path::Path;

use crate::auth_generator::validate_scope;
use crate::generators::{ensure_application, Generator};

const PAGES: &[&str] = &[
    "login",
    "register",
    "forgot",
    "reset",
    "magic",
    "confirmation",
    "unlock",
    "request_email",
    "message",
    "account",
    "api_tokens",
    "sessions",
    "totp_challenge",
    "totp_setup",
    "recovery_codes",
];

const TEMPLATE_CSS: &str = "\
:root{color-scheme:light dark;--bg:#f4f1ea;--card:#fffdf8;--ink:#1f2528;\
--muted:#667075;--line:#d9d3c7;--accent:#155e63;--danger:#a33a32}\
@media(prefers-color-scheme:dark){:root{--bg:#161a1b;--card:#202627;\
--ink:#eef0ec;--muted:#a2acab;--line:#394241;--accent:#7fc7c3;\
--danger:#ff8f86}}*{box-sizing:border-box}body{margin:0;min-height:100dvh;\
display:grid;place-items:center;padding:24px;background:var(--bg);\
color:var(--ink);font:16px/1.55 ui-sans-serif,system-ui,-apple-system,\
Segoe UI,sans-serif}main{width:min(100%,420px);background:var(--card);\
border:1px solid var(--line);border-radius:18px;padding:32px;\
box-shadow:0 14px 40px rgb(0 0 0/.08)}h1{margin:0 0 6px;font-size:1.65rem}\
h2{margin:26px 0 8px;font-size:1.05rem}p{margin:0 0 18px}.muted{color:var(--muted)}\
label{display:block;margin:14px 0;font-size:.9rem;font-weight:600}\
input{display:block;width:100%;margin-top:6px;padding:11px 12px;\
border:1px solid var(--line);border-radius:10px;background:var(--bg);\
color:var(--ink);font:inherit}button{width:100%;margin-top:8px;padding:12px 14px;\
border:0;border-radius:10px;background:var(--accent);color:var(--card);\
font:600 1rem/1 inherit;cursor:pointer}button.secondary{background:transparent;\
color:var(--ink);border:1px solid var(--line)}.error{color:var(--danger);\
border:1px solid var(--danger);border-radius:10px;padding:10px 12px;\
font-size:.9rem}.links{margin:16px 0 0;color:var(--muted);font-size:.9rem}\
a{color:var(--accent)}\
@media(max-width:40rem){body{padding:12px}main{padding:24px 20px;border-radius:14px}\
input{min-height:44px}button{min-height:44px}\
.check{display:flex;align-items:center;gap:8px;min-height:44px}\
.check input{width:20px;height:20px;flex:0 0 20px;margin:0}\
.links a{display:inline-flex;align-items:center;min-height:40px;padding:0 .2rem}}";

fn page_template(page: &str) -> String {
    format!(
        r#"<!-- iron auth view: {page} -->
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="robots" content="noindex">
  <title>{{{{title}}}} · {{{{app_name}}}}</title>
  <style>{TEMPLATE_CSS}</style>
</head>
<body>
  <main>
    {{{{content}}}}
  </main>
</body>
</html>
"#
    )
}

/// Write starter auth page templates under `views/auth` (or
/// `views/auth/<scope>` when a scope is given).
pub fn generate_auth_views(
    root: &Path,
    scope: Option<&str>,
    force: bool,
    pretend: bool,
) -> Result<(), String> {
    ensure_application(root)?;
    let directory = match scope {
        None => "views/auth".to_string(),
        Some(scope) => {
            validate_scope(scope)?;
            format!("views/auth/{scope}")
        }
    };
    let mut files = Vec::with_capacity(PAGES.len());
    for page in PAGES {
        files.push((format!("{directory}/{page}.html"), page_template(page)));
    }
    if !force && !pretend {
        for (relative, _) in &files {
            if root.join(relative).exists() {
                return Err(format!(
                    "`{relative}` already exists; pass --force to overwrite it"
                ));
            }
        }
    }
    let mut generator = Generator::with_pretend(root, force, pretend);
    for (relative, contents) in &files {
        generator.write(relative, contents)?;
    }
    println!();
    println!(
        "Wrote {} auth view templates under {directory}/. Edit them to override the built-in pages.",
        PAGES.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "iron-auth-views-{name}-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn application() -> std::path::PathBuf {
        let root = temp_dir("app");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/main.rs"),
            "mod routes;\n\nfn main() {\n    routes::draw(&mut app);\n}\n",
        )
        .unwrap();
        root
    }

    #[test]
    fn writes_all_templates_with_placeholders_and_refuses_overwrite() {
        let root = application();
        generate_auth_views(&root, None, false, false).unwrap();
        let login = std::fs::read_to_string(root.join("views/auth/login.html")).unwrap();
        assert!(login.contains("<!-- iron auth view: login -->"));
        assert!(login.contains("{{title}}"));
        assert!(login.contains("{{app_name}}"));
        assert!(login.contains("{{content}}"));
        for page in PAGES {
            assert!(
                root.join(format!("views/auth/{page}.html")).exists(),
                "missing template for {page}"
            );
        }
        let error = generate_auth_views(&root, None, false, false).unwrap_err();
        assert!(error.contains("already exists"), "{error}");
        std::fs::write(root.join("views/auth/login.html"), "custom").unwrap();
        generate_auth_views(&root, None, true, false).unwrap();
        let login = std::fs::read_to_string(root.join("views/auth/login.html")).unwrap();
        assert!(login.contains("{{content}}"));
    }

    #[test]
    fn writes_named_scope_templates_and_rejects_bad_scopes() {
        let root = application();
        generate_auth_views(&root, Some("admin"), false, false).unwrap();
        assert!(root.join("views/auth/admin/account.html").exists());
        assert!(!root.join("views/auth/login.html").exists());
        assert!(generate_auth_views(&root, Some("Bad-Name"), false, false).is_err());
        assert!(generate_auth_views(&root, Some("auth"), false, false).is_err());
        assert!(generate_auth_views(&root, Some("user"), false, false).is_err());
    }

    #[test]
    fn pretend_writes_nothing_and_non_app_directories_are_refused() {
        let root = application();
        generate_auth_views(&root, None, false, true).unwrap();
        assert!(!root.join("views").exists());
        let empty = temp_dir("empty");
        let error = generate_auth_views(&empty, None, false, false).unwrap_err();
        assert!(error.contains("no src/main.rs"), "{error}");
    }
}
