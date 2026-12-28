use crate::auth::config::AuthConfig;
use crate::auth::user::PublicUser;
use crate::http::escape_html;

pub(crate) fn account(
    config: &AuthConfig,
    user: &PublicUser,
    csrf: &str,
    error: Option<&str>,
) -> String {
    let error_text = error.unwrap_or("");
    let error = error
        .map(|error| {
            format!(
                r#"<p class="error" role="alert">{}</p>"#,
                escape_html(error)
            )
        })
        .unwrap_or_default();
    let current_password = if user.password_set {
        password_input(
            "Current password",
            "current_password",
            "current-password",
            "",
        )
    } else {
        String::new()
    };
    let email_form = if user.password_set {
        format!(
            r#"<form method="post" action="{}">{}<label>New email<input type="email" name="email" autocomplete="email" required></label>{}<button type="submit">Change email</button></form>"#,
            escape_html(&config.path("/account/email")),
            csrf_field(csrf),
            current_password
        )
    } else {
        r#"<p class="muted">Set a password before you change your email.</p>"#.to_string()
    };
    let password_note = if user.password_set {
        String::new()
    } else {
        r#"<p class="muted">This account has no password yet. Set one here so you can sign in without an OAuth provider.</p>"#.to_string()
    };
    let min = config.minimum_password_length;
    let password_form = format!(
        r#"<form method="post" action="{}">{}<label>New password<input type="password" name="password" autocomplete="new-password" minlength="{min}" required></label><label>Confirm new password<input type="password" name="password_confirmation" autocomplete="new-password" minlength="{min}" required></label><button type="submit">Change password</button></form>"#,
        escape_html(&config.path("/account/password")),
        csrf_field(csrf),
    );
    let totp = if user.totp_enabled {
        format!(
            r#"<p class="muted">Two-factor authentication is on. <strong>{count}</strong> recovery codes left.</p><form method="post" action="{recovery}">{}<label>Authenticator or recovery code<input type="text" name="code" autocomplete="one-time-code" required></label><button type="submit" class="secondary">New recovery codes</button></form><form method="post" action="{disable}">{}<label>Authenticator or recovery code<input type="text" name="code" autocomplete="one-time-code" required></label><button type="submit" class="secondary">Turn off two-factor authentication</button></form>"#,
            csrf_field(csrf),
            csrf_field(csrf),
            count = user.totp_recovery_codes,
            recovery = escape_html(&config.path("/account/totp/recovery")),
            disable = escape_html(&config.path("/account/totp/disable")),
        )
    } else {
        format!(
            r#"<p class="muted">Authenticator-app codes add a second step after your password, a magic link or OAuth.</p><form method="post" action="{}">{}<button type="submit">Set up two-factor authentication</button></form>"#,
            escape_html(&config.path("/account/totp/start")),
            csrf_field(csrf),
        )
    };
    let mut provider_sections = String::new();
    for provider in config.enabled_oauth_providers() {
        let name = provider.as_str();
        let display = provider.display_name();
        let body = if user.oauth_provider == name {
            let mut body = format!(r#"<p class="muted">{display} connected.</p>"#);
            if user.password_set {
                body.push_str(&format!(
                    r#"<form method="post" action="{}">{}<button type="submit" class="secondary">Disconnect {display}</button></form>"#,
                    escape_html(&config.path(&format!("/account/{name}/disconnect"))),
                    csrf_field(csrf),
                ));
            }
            body
        } else {
            link(
                &config.path(&format!("/oauth/{name}/start")),
                &format!("Connect {display}"),
            )
        };
        provider_sections.push_str(&format!("<h2>{display}</h2>{body}"));
    }
    let email_section = if config.modules.registerable {
        let password_section = if config.modules.database_authenticatable {
            format!("<h2>Password</h2>{password_note}{password_form}")
        } else {
            String::new()
        };
        format!("<h2>Email</h2>{email_form}{password_section}")
    } else {
        String::new()
    };
    let totp_section = if config.modules.two_factor_authenticatable {
        format!("<h2>Two-factor authentication</h2>{totp}")
    } else {
        String::new()
    };
    let delete_section = if config.modules.registerable && user.password_set {
        format!(
            r#"<h2>Delete account</h2><p class="muted">This removes your account and all its credentials. This cannot be undone.</p><form method="post" action="{}">{}<label>Current password<input type="password" name="current_password" autocomplete="current-password" required></label><button type="submit" class="secondary">Delete account</button></form>"#,
            escape_html(&config.path("/account/delete")),
            csrf_field(csrf)
        )
    } else {
        String::new()
    };
    let logout_url = config.path("/logout");
    let action = logout_url.clone();
    let content = format!(
        "<h1>Your account</h1><p class=\"muted\">Signed in as <strong>{}</strong>.</p><p class=\"muted\">Two-step sign-in: {}.</p>{error}{email_section}{totp_section}{provider_sections}{delete_section}<h2>Session</h2><form method=\"post\" action=\"{}\">{}<button type=\"submit\" class=\"secondary\">Sign out</button></form><p class=\"links\">{}</p>",
        escape_html(&user.email),
        if user.totp_enabled { "on" } else { "off" },
        escape_html(&action),
        csrf_field(csrf),
        link(&config.after_sign_in_path, "Continue")
    );
    let core_config = iron_auth_core::AuthConfig {
        app_name: config.app_name.clone(),
        scope: config.scope.clone(),
        views_dir: config.views_dir.clone(),
        ..iron_auth_core::AuthConfig::default()
    };
    if let Some(rendered) = iron_auth_core::render_auth_page_override(
        &core_config,
        "account",
        "Your account",
        &content,
        &[
            ("email", &user.email),
            ("csrf_token", csrf),
            ("error", error_text),
            ("delete_account_url", &config.path("/account/delete")),
            ("logout_url", &logout_url),
            ("continue_url", &config.after_sign_in_path),
        ],
    ) {
        return rendered;
    }
    page(config, "Your account", &content)
}

fn password_input(label: &str, name: &str, autocomplete: &str, extra: &str) -> String {
    format!(
        r#"<label>{}<input type="password" name="{}" autocomplete="{autocomplete}" required {extra}></label>"#,
        escape_html(label),
        name,
    )
}

fn link(href: &str, label: &str) -> String {
    format!(
        r#"<a href="{}">{}</a>"#,
        escape_html(href),
        escape_html(label)
    )
}

fn csrf_field(token: &str) -> String {
    format!(
        r#"<input type="hidden" name="authenticity_token" value="{}">"#,
        escape_html(token)
    )
}

fn page(config: &AuthConfig, title: &str, content: &str) -> String {
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="robots" content="noindex"><title>{title} · {app}</title><style>
:root{{color-scheme:light dark;--bg:#f4f1ea;--card:#fffdf8;--ink:#1f2528;--muted:#667075;--line:#d9d3c7;--accent:#155e63;--danger:#a33a32}}@media(prefers-color-scheme:dark){{:root{{--bg:#161a1b;--card:#202627;--ink:#eef0ec;--muted:#a2acab;--line:#394241;--accent:#7fc7c3;--danger:#ff8f86}}}}*{{box-sizing:border-box}}body{{margin:0;min-height:100dvh;display:grid;place-items:center;padding:24px;background:var(--bg);color:var(--ink);font:16px/1.55 ui-sans-serif,system-ui,-apple-system,Segoe UI,sans-serif}}main{{width:min(100%,420px);background:var(--card);border:1px solid var(--line);border-radius:18px;padding:32px;box-shadow:0 14px 40px rgb(0 0 0/.08)}}h1{{margin:0 0 6px;font-size:1.65rem;letter-spacing:-.03em}}h2{{margin:26px 0 8px;font-size:1.05rem;letter-spacing:-.01em}}p{{margin:0 0 18px}}.muted{{color:var(--muted)}}label{{display:block;margin:14px 0;font-size:.9rem;font-weight:600}}input[type=email],input[type=password],input[type=text]{{display:block;width:100%;margin-top:6px;padding:11px 12px;border:1px solid var(--line);border-radius:10px;background:var(--bg);color:var(--ink);font:inherit}}.secret code{{display:block;word-break:break-all;padding:10px 12px;border:1px solid var(--line);border-radius:10px;background:var(--bg);font-size:.9rem}}pre.codes{{padding:14px;border:1px solid var(--line);border-radius:10px;background:var(--bg);font-size:.95rem;line-height:1.7;white-space:pre-wrap}}.check{{display:flex;gap:8px;align-items:center;font-weight:400}}button{{width:100%;margin-top:8px;padding:12px 14px;border:0;border-radius:10px;background:var(--accent);color:var(--card);font:600 1rem/1 inherit;cursor:pointer}}button.secondary{{background:transparent;color:var(--ink);border:1px solid var(--line)}}.error{{color:var(--danger);border:1px solid var(--danger);border-radius:10px;padding:10px 12px;font-size:.9rem}}.links{{margin:16px 0 0;color:var(--muted);font-size:.9rem}}a{{color:var(--accent)}}.provider{{display:block;text-align:center;padding:11px 12px;margin:4px 0 10px;border:1px solid var(--line);border-radius:10px;background:var(--bg);color:var(--ink);text-decoration:none}}
</style></head><body><main>{content}</main></body></html>"#,
        title = escape_html(title),
        app = escape_html(&config.app_name),
    )
}
