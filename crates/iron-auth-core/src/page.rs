//! HTML pages the core returns through the neutral `Reply`.

use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

use crate::config::AuthConfig;
use crate::model::{ApiToken, PublicUser};
use crate::page_templates;
use crate::passkey::PasskeySummary;
use crate::session::SessionSummary;

fn render_page(
    config: &AuthConfig,
    page_name: &str,
    title: &str,
    content: &str,
    variables: &[(&str, &str)],
) -> String {
    if let Some(rendered) =
        page_templates::render_override(config, page_name, title, content, variables)
    {
        return rendered;
    }
    page(config, title, content)
}

pub(crate) fn login(
    config: &AuthConfig,
    csrf: &str,
    email: &str,
    error: Option<&str>,
    next: &str,
) -> String {
    let mut fields = Vec::new();
    if !next.is_empty() {
        fields.push(format!(
            r#"<input type="hidden" name="next" value="{}">"#,
            escape_html(next)
        ));
    }
    fields.push(text_input(
        "Email",
        "email",
        email,
        "email",
        "required autofocus",
    ));
    fields.push(password_input(
        "Password",
        "password",
        "current-password",
        "",
    ));
    if config.modules.rememberable {
        fields.push(
            r#"<label class="check"><input type="checkbox" name="remember_me" value="1"> Keep me signed in</label>"#
                .to_string(),
        );
    }
    let mut links = Vec::new();
    if config.passkeys_enabled() {
        links.push(link(
            &config.path("/passkeys/sign-in"),
            "Sign in with a passkey",
        ));
    }
    if config.modules.recoverable {
        links.push(link(
            &config.path("/password/forgot"),
            "Forgot your password?",
        ));
    }
    let register_href = if next.is_empty() {
        config.path("/register")
    } else {
        format!(
            "{}?next={}",
            config.path("/register"),
            utf8_percent_encode(next, NON_ALPHANUMERIC)
        )
    };
    if config.modules.registerable {
        links.push(link(&register_href, "Create an account"));
    }
    if config.modules.magic_link {
        links.push(link(&config.path("/magic"), "Email me a sign-in link"));
    }
    let mut provider_links = Vec::new();
    for provider in config.enabled_oauth_providers() {
        provider_links.push(format!(
            r#"<a class="provider" href="{}">Continue with {}</a>"#,
            escape_html(&config.path(&format!("/oauth/{}/start", provider.as_str()))),
            escape_html(provider.display_name())
        ));
    }
    links.splice(0..0, provider_links);
    let passkeys_url = if config.passkeys_enabled() {
        config.path("/passkeys/sign-in")
    } else {
        String::new()
    };
    let action = config.path("/login");
    let forgot_url = if config.modules.recoverable {
        config.path("/password/forgot")
    } else {
        String::new()
    };
    let register_url = if config.modules.registerable {
        register_href
    } else {
        String::new()
    };
    let magic_url = if config.modules.magic_link {
        config.path("/magic")
    } else {
        String::new()
    };
    let google_url = if config.google_enabled() {
        config.path("/oauth/google/start")
    } else {
        String::new()
    };
    let github_url = if config.github_enabled() {
        config.path("/oauth/github/start")
    } else {
        String::new()
    };
    let microsoft_url = if config.microsoft_enabled() {
        config.path("/oauth/microsoft/start")
    } else {
        String::new()
    };
    let notice = if next.is_empty() {
        ""
    } else {
        r#"<p class="muted">Sign in to continue.</p>"#
    };
    let content = format!(
        "<h1>Welcome back</h1><p class=\"muted\">Sign in to {}.</p>{notice}{}",
        escape_html(&config.app_name),
        form(&action, csrf, &fields, "Sign in", error, &links)
    );
    render_page(
        config,
        "login",
        "Sign in",
        &content,
        &[
            ("email", email),
            ("csrf_token", csrf),
            ("error", error.unwrap_or("")),
            ("action", &action),
            ("forgot_url", &forgot_url),
            ("passkeys_url", &passkeys_url),
            ("register_url", &register_url),
            ("magic_url", &magic_url),
            ("google_url", &google_url),
            ("github_url", &github_url),
            ("microsoft_url", &microsoft_url),
            ("next", next),
        ],
    )
}

pub(crate) fn register(
    config: &AuthConfig,
    csrf: &str,
    email: &str,
    error: Option<&str>,
    next: &str,
) -> String {
    let min = config.minimum_password_length;
    let mut fields = Vec::new();
    if !next.is_empty() {
        fields.push(format!(
            r#"<input type="hidden" name="next" value="{}">"#,
            escape_html(next)
        ));
    }
    fields.push(text_input(
        "Email",
        "email",
        email,
        "email",
        "required autofocus",
    ));
    fields.push(password_input(
        "Password",
        "password",
        "new-password",
        &format!("minlength=\"{min}\""),
    ));
    fields.push(password_input(
        "Confirm password",
        "password_confirmation",
        "new-password",
        &format!("minlength=\"{min}\""),
    ));
    let login_href = if next.is_empty() {
        config.path("/login")
    } else {
        format!(
            "{}?next={}",
            config.path("/login"),
            utf8_percent_encode(next, NON_ALPHANUMERIC)
        )
    };
    let links = if config.modules.database_authenticatable {
        vec![link(&login_href, "Already registered? Sign in")]
    } else {
        Vec::new()
    };
    let action = config.path("/register");
    let min_text = min.to_string();
    let content = format!(
        "<h1>Create your account</h1><p class=\"muted\">One email, one password, no ceremony.</p>{}",
        form(&action, csrf, &fields, "Create account", error, &links)
    );
    render_page(
        config,
        "register",
        "Create account",
        &content,
        &[
            ("email", email),
            ("csrf_token", csrf),
            ("error", error.unwrap_or("")),
            ("action", &action),
            ("min_password_length", &min_text),
            ("next", next),
        ],
    )
}

#[allow(clippy::too_many_arguments)]
fn email_form(
    config: &AuthConfig,
    csrf: &str,
    title: &str,
    intro: &str,
    action: &str,
    submit: &str,
    error: Option<&str>,
    template: &str,
) -> String {
    let fields = [text_input(
        "Email",
        "email",
        "",
        "email",
        "required autofocus",
    )];
    let content = format!(
        "<h1>{}</h1><p class=\"muted\">{}</p>{}",
        escape_html(title),
        escape_html(intro),
        form(
            action,
            csrf,
            &fields,
            submit,
            error,
            &[link(&config.path("/login"), "Back to sign in")]
        )
    );
    render_page(
        config,
        template,
        title,
        &content,
        &[
            ("csrf_token", csrf),
            ("error", error.unwrap_or("")),
            ("action", action),
            ("intro", intro),
            ("submit", submit),
        ],
    )
}

pub(crate) fn forgot(config: &AuthConfig, csrf: &str, error: Option<&str>) -> String {
    email_form(
        config,
        csrf,
        "Reset your password",
        "We will email a single-use link if the address has an account.",
        &config.path("/password/forgot"),
        "Send reset link",
        error,
        "forgot",
    )
}

pub(crate) fn reset(config: &AuthConfig, csrf: &str, token: &str, error: Option<&str>) -> String {
    let min = config.minimum_password_length;
    let fields = [
        format!(
            r#"<input type="hidden" name="token" value="{}">"#,
            escape_html(token)
        ),
        password_input(
            "New password",
            "password",
            "new-password",
            &format!("minlength=\"{min}\" autofocus"),
        ),
        password_input(
            "Confirm password",
            "password_confirmation",
            "new-password",
            &format!("minlength=\"{min}\""),
        ),
    ];
    let links = [link(&config.path("/login"), "Back to sign in")];
    let action = config.path("/password/reset");
    let min_text = min.to_string();
    let content = format!(
        "<h1>Choose a new password</h1><p class=\"muted\">The link works once. Older sessions are signed out when you save.</p>{}",
        form(&action, csrf, &fields, "Save password", error, &links)
    );
    render_page(
        config,
        "reset",
        "Choose password",
        &content,
        &[
            ("token", token),
            ("csrf_token", csrf),
            ("error", error.unwrap_or("")),
            ("action", &action),
            ("min_password_length", &min_text),
        ],
    )
}

pub(crate) fn magic(config: &AuthConfig, csrf: &str, error: Option<&str>) -> String {
    email_form(
        config,
        csrf,
        "Sign in without a password",
        "We will email a short-lived, single-use link.",
        &config.path("/magic"),
        "Email me a link",
        error,
        "magic",
    )
}

pub(crate) fn request_email(
    config: &AuthConfig,
    csrf: &str,
    title: &str,
    intro: &str,
    action: &str,
    submit: &str,
) -> String {
    let template = if action.ends_with("/confirmation") {
        "confirmation"
    } else if action.ends_with("/unlock") {
        "unlock"
    } else {
        "request_email"
    };
    email_form(config, csrf, title, intro, action, submit, None, template)
}

pub(crate) fn message(
    config: &AuthConfig,
    title: &str,
    body: &str,
    target: Option<(&str, &str)>,
) -> String {
    let footer = target
        .map(|(href, label)| link(href, label))
        .unwrap_or_default();
    let (target_href, target_label) = target.unwrap_or(("", ""));
    let content = format!(
        "<h1>{}</h1><p class=\"muted\">{}</p>{footer}",
        escape_html(title),
        escape_html(body)
    );
    render_page(
        config,
        "message",
        title,
        &content,
        &[
            ("body", body),
            ("target_href", target_href),
            ("target_label", target_label),
        ],
    )
}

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
        r#"<p class="muted">This account has no password yet. Set one here so you can sign in without Google.</p>"#.to_string()
    };
    let min = config.minimum_password_length;
    let password_form = format!(
        r#"<form method="post" action="{}">{}<label>New password<input type="password" name="password" autocomplete="new-password" minlength="{min}" required></label><label>Confirm new password<input type="password" name="password_confirmation" autocomplete="new-password" minlength="{min}" required></label>{current_password}<button type="submit">Change password</button></form>"#,
        escape_html(&config.path("/account/password")),
        csrf_field(csrf),
        current_password = current_password,
    );
    // A stolen session must not be able to turn on its own authenticator and
    // lock the owner out. The current password is required when the account
    // has one; an OAuth-only account must have signed in minutes ago.
    let password_field = if user.password_set {
        r#"<label>Current password<input type="password" name="password" autocomplete="current-password" required></label>"#
    } else {
        ""
    };
    let totp = if user.totp_enabled {
        format!(
            r#"<p class="muted">Two-factor authentication is on. <strong>{count}</strong> recovery codes left.</p><form method="post" action="{recovery}">{}<label>Authenticator or recovery code<input type="text" name="code" autocomplete="one-time-code" required></label>{password}<button type="submit" class="secondary">New recovery codes</button></form><form method="post" action="{disable}">{}<label>Authenticator or recovery code<input type="text" name="code" autocomplete="one-time-code" required></label>{password}<button type="submit" class="secondary">Turn off two-factor authentication</button></form>"#,
            csrf_field(csrf),
            csrf_field(csrf),
            count = user.totp_recovery_codes,
            recovery = escape_html(&config.path("/account/totp/recovery")),
            disable = escape_html(&config.path("/account/totp/disable")),
            password = password_field,
        )
    } else {
        format!(
            r#"<p class="muted">Authenticator-app codes add a second step after your password, a magic link or Google.</p><form method="post" action="{}">{} {password}<button type="submit">Set up two-factor authentication</button></form>"#,
            escape_html(&config.path("/account/totp/start")),
            csrf_field(csrf),
            password = password_field,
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
    let mut link_parts = Vec::new();
    if config.modules.api_tokens {
        link_parts.push(link(&config.path("/api-tokens"), "Manage API tokens"));
    }
    link_parts.push(link(&config.path("/sessions"), "Manage sessions"));
    let token_links = link_parts.join(" ");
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
    let api_section = if config.modules.api_tokens {
        r#"<h2>API tokens</h2><p class="muted">Create a bearer token for a CLI or another non-browser client. The raw value is shown once.</p>"#
            .to_string()
    } else {
        String::new()
    };
    let passkey_section = if config.passkeys_enabled() {
        format!(
            r#"<h2>Passkeys</h2><p class="muted">Use a passkey to sign in without a password.</p><p class="links">{}</p>"#,
            link(&config.path("/passkeys"), "Manage passkeys")
        )
    } else {
        String::new()
    };
    let passkeys_url = config.path("/passkeys");
    let delete_section = if config.modules.registerable {
        if user.password_set {
            format!(
                r#"<h2>Delete account</h2><p class="muted">This removes your account and all its credentials. This cannot be undone.</p><form method="post" action="{}">{}<label>Current password<input type="password" name="current_password" autocomplete="current-password" required></label><button type="submit" class="secondary">Delete account</button></form>"#,
                escape_html(&config.path("/account/delete")),
                csrf_field(csrf),
            )
        } else {
            r#"<h2>Delete account</h2><p class="muted">Set a password before you delete your account.</p>"#.to_string()
        }
    } else {
        String::new()
    };
    let action = config.path("/logout");
    let content = format!(
        "<h1>Your account</h1><p class=\"muted\">Signed in as <strong>{}</strong>.</p><p class=\"muted\">Two-step sign-in: {}.</p>{error}{email_section}{totp_section}{provider_sections}{passkey_section}{api_section}<p class=\"links\">{token_links}</p>{delete_section}<h2>Session</h2><form method=\"post\" action=\"{}\">{}<button type=\"submit\" class=\"secondary\">Sign out</button></form><p class=\"links\">{}</p>",
        escape_html(&user.email),
        if user.totp_enabled { "on" } else { "off" },
        escape_html(&action),
        csrf_field(csrf),
        link(&config.after_sign_in_path, "Continue")
    );
    let change_email_url = config.path("/account/email");
    let change_password_url = config.path("/account/password");
    let totp_start_url = config.path("/account/totp/start");
    let totp_confirm_url = config.path("/account/totp/confirm");
    let totp_disable_url = config.path("/account/totp/disable");
    let totp_recovery_url = config.path("/account/totp/recovery");
    let google_disconnect_url = config.path("/account/google/disconnect");
    let github_disconnect_url = config.path("/account/github/disconnect");
    let microsoft_disconnect_url = config.path("/account/microsoft/disconnect");
    let api_tokens_url = config.path("/api-tokens");
    let sessions_url = config.path("/sessions");
    let delete_account_url = config.path("/account/delete");
    let min_text = min.to_string();
    render_page(
        config,
        "account",
        "Your account",
        &content,
        &[
            ("email", &user.email),
            ("csrf_token", csrf),
            ("error", error_text),
            ("action", &action),
            ("change_email_url", &change_email_url),
            ("change_password_url", &change_password_url),
            ("totp_start_url", &totp_start_url),
            ("totp_confirm_url", &totp_confirm_url),
            ("totp_disable_url", &totp_disable_url),
            ("totp_recovery_url", &totp_recovery_url),
            ("google_disconnect_url", &google_disconnect_url),
            ("github_disconnect_url", &github_disconnect_url),
            ("microsoft_disconnect_url", &microsoft_disconnect_url),
            ("oauth_provider", &user.oauth_provider),
            ("passkeys_url", &passkeys_url),
            ("api_tokens_url", &api_tokens_url),
            ("sessions_url", &sessions_url),
            ("delete_account_url", &delete_account_url),
            ("logout_url", &action),
            ("continue_url", &config.after_sign_in_path),
            ("min_password_length", &min_text),
        ],
    )
}

pub(crate) fn api_tokens(
    config: &AuthConfig,
    csrf: &str,
    tokens: &[ApiToken],
    raw: Option<&str>,
    error: Option<&str>,
    now: i64,
) -> String {
    let error_text = error.unwrap_or("");
    let raw_text = raw.unwrap_or("");
    let error = error
        .map(|error| {
            format!(
                r#"<p class="error" role="alert">{}</p>"#,
                escape_html(error)
            )
        })
        .unwrap_or_default();
    let raw = raw
        .map(|raw| {
            format!(
                r#"<h2>New token</h2><p class="muted">Copy it now. It is shown once and cannot be recovered.</p><p class="secret"><code>{}</code></p>"#,
                escape_html(raw)
            )
        })
        .unwrap_or_default();
    let list = if tokens.is_empty() {
        r#"<p class="muted">No API tokens yet.</p>"#.to_string()
    } else {
        let mut list = String::from(r#"<ul class="tokens">"#);
        for token in tokens {
            let id = token.id.unwrap_or_default();
            let state = if token.expired_at(now) {
                "expired"
            } else {
                "active"
            };
            let last_used = token.last_used_at.as_deref().unwrap_or("never");
            let scopes = if token.scopes.is_empty() {
                "unrestricted".to_string()
            } else {
                escape_html(&token.scopes.join(", "))
            };
            list.push_str(&format!(
                r#"<li><strong>{}</strong> <span class="muted">({state})</span><p class="muted">Scopes {scopes} · Created {} · Expires {} · Last used {}</p><form method="post" action="{}">{csrf}<button type="submit" class="secondary">Revoke</button></form></li>"#,
                escape_html(&token.name),
                escape_html(&token.created_at),
                escape_html(&token.expires_at),
                escape_html(last_used),
                escape_html(&config.path(&format!("/api-tokens/{id}/revoke"))),
                csrf = csrf_field(csrf),
            ));
        }
        list.push_str("</ul>");
        list
    };
    let fields = r#"<label>Name<input type="text" name="name" placeholder="CLI" autocomplete="off"></label><label>Scopes<input type="text" name="scopes" placeholder="posts:read, posts:write" autocomplete="off"></label><p class="muted">Leave scopes empty for an unrestricted token.</p><label>Expires in days<input type="number" name="expires_in_days" value="30" min="1" max="3650" required></label>"#;
    let action = config.path("/api-tokens");
    let account_url = config.path("/account");
    let content = format!(
        r#"<h1>API tokens</h1><p class="muted">Create a bearer token for a CLI or another non-browser client. Only the token digest is stored.</p>{error}{raw}<h2>Create a token</h2><form method="post" action="{}">{}{fields}<button type="submit">Create token</button></form><h2>Your tokens</h2>{list}<p class="links">{}</p>"#,
        escape_html(&action),
        csrf_field(csrf),
        link(&account_url, "Back to your account")
    );
    render_page(
        config,
        "api_tokens",
        "API tokens",
        &content,
        &[
            ("csrf_token", csrf),
            ("error", error_text),
            ("raw", raw_text),
            ("action", &action),
            ("account_url", &account_url),
        ],
    )
}

/// Mask an address before it appears in a page or a JSON list.
///
/// IPv4 keeps its network, IPv6 keeps its first two groups, and loopback is
/// named instead of shown. An address this code cannot read is `unknown`.
pub(crate) fn mask_ip(ip: &str) -> String {
    let ip = ip.trim();
    if ip.is_empty() {
        return "unknown".to_string();
    }
    if ip == "::1" || ip.starts_with("127.") {
        return "localhost".to_string();
    }
    let parts: Vec<&str> = ip.split('.').collect();
    if parts.len() == 4 && parts.iter().all(|part| part.parse::<u8>().is_ok()) {
        return format!("{}.{}.{}.0", parts[0], parts[1], parts[2]);
    }
    if ip.contains(':') {
        let groups: Vec<&str> = ip.split(':').filter(|group| !group.is_empty()).collect();
        if groups.len() >= 2 {
            return format!("{}:{}::", groups[0], groups[1]);
        }
    }
    "unknown".to_string()
}

pub(crate) fn sessions(
    config: &AuthConfig,
    user: &PublicUser,
    csrf: &str,
    sessions: &[SessionSummary],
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
    let mut rows = String::new();
    for summary in sessions {
        let device = summary
            .user_agent
            .as_deref()
            .filter(|agent| !agent.is_empty())
            .map(|agent| agent.chars().take(80).collect::<String>())
            .unwrap_or_else(|| "Unknown device".to_string());
        let ip = summary
            .ip
            .as_deref()
            .map(mask_ip)
            .unwrap_or_else(|| "unknown".to_string());
        let current = if summary.current {
            r#" <span class="muted">(this session)</span>"#
        } else {
            ""
        };
        let revoke = if summary.current {
            String::new()
        } else {
            format!(
                r#"<form method="post" action="{}">{}{}<button type="submit" class="secondary">Revoke</button></form>"#,
                escape_html(&config.path(&format!("/sessions/{}/revoke", summary.id))),
                csrf_field(csrf),
                r#"<input type="hidden" name="confirm" value="1">"#,
            )
        };
        rows.push_str(&format!(
            r#"<li><strong>{device}</strong>{current}<p class="muted">IP {ip} · Started {} · Last seen {}</p>{revoke}</li>"#,
            escape_html(&summary.signed_in_at),
            escape_html(&summary.last_seen),
        ));
    }
    let list = if sessions.is_empty() {
        r#"<p class="muted">No sessions are recorded for this account.</p>"#.to_string()
    } else {
        format!(r#"<ul class="tokens">{rows}</ul>"#)
    };
    let revoke_others = if sessions.len() > 1 {
        format!(
            r#"<form method="post" action="{}">{}<button type="submit" class="secondary">Sign out every other session</button></form><p class="muted">This needs a sign-in from the last five minutes.</p>"#,
            escape_html(&config.path("/sessions/revoke-others")),
            csrf_field(csrf),
        )
    } else {
        String::new()
    };
    let revoke_others_url = config.path("/sessions/revoke-others");
    let account_url = config.path("/account");
    let content = format!(
        r#"<h1>Sessions</h1><p class="muted">Signed in as <strong>{}</strong>. Addresses are masked.</p>{error}{list}{revoke_others}<p class="links">{}</p>"#,
        escape_html(&user.email),
        link(&account_url, "Back to your account")
    );
    render_page(
        config,
        "sessions",
        "Sessions",
        &content,
        &[
            ("email", &user.email),
            ("csrf_token", csrf),
            ("error", error_text),
            ("revoke_others_url", &revoke_others_url),
            ("account_url", &account_url),
        ],
    )
}

pub(crate) fn totp_challenge(
    config: &AuthConfig,
    csrf: &str,
    error: Option<&str>,
    next: &str,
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
    let action = config.path("/totp");
    let login_url = if next.is_empty() {
        config.path("/login")
    } else {
        format!(
            "{}?next={}",
            config.path("/login"),
            utf8_percent_encode(next, NON_ALPHANUMERIC)
        )
    };
    let next_field = if next.is_empty() {
        String::new()
    } else {
        format!(
            r#"<input type="hidden" name="next" value="{}">"#,
            escape_html(next)
        )
    };
    let content = format!(
        r#"<h1>Two-factor authentication</h1><p class="muted">Enter the code from your authenticator app, or one of your recovery codes.</p>{error}<form method="post" action="{}">{}{}<label>Code<input type="text" name="code" inputmode="text" autocomplete="one-time-code" required autofocus></label><button type="submit">Verify</button></form><p class="links">{}</p>"#,
        escape_html(&action),
        csrf_field(csrf),
        next_field,
        link(&login_url, "Back to sign in")
    );
    render_page(
        config,
        "totp_challenge",
        "Two-factor authentication",
        &content,
        &[
            ("csrf_token", csrf),
            ("error", error_text),
            ("action", &action),
            ("login_url", &login_url),
            ("next", next),
        ],
    )
}

pub(crate) fn totp_setup(
    config: &AuthConfig,
    csrf: &str,
    secret: &str,
    uri: &str,
    password_required: bool,
    error: Option<&str>,
) -> String {
    let password_field = if password_required {
        r#"<label>Current password<input type="password" name="password" autocomplete="current-password" required></label>"#
    } else {
        ""
    };
    let error_text = error.unwrap_or("");
    let error = error
        .map(|error| {
            format!(
                r#"<p class="error" role="alert">{}</p>"#,
                escape_html(error)
            )
        })
        .unwrap_or_default();
    let action = config.path("/account/totp/confirm");
    let cancel_url = config.path("/account");
    let content = format!(
        r#"<h1>Set up two-factor authentication</h1><p class="muted">Add this secret to your authenticator app, then enter the code it shows.</p><p class="secret"><code>{}</code></p><p class="links"><a href="{}">Open in an authenticator app</a></p>{error}<form method="post" action="{}">{}<label>Authenticator code<input type="text" name="code" inputmode="text" autocomplete="one-time-code" required autofocus></label>{password}<button type="submit">Turn on two-factor authentication</button></form><p class="links">{}</p>"#,
        escape_html(secret),
        escape_html(uri),
        escape_html(&action),
        csrf_field(csrf),
        link(&cancel_url, "Cancel"),
        password = password_field
    );
    render_page(
        config,
        "totp_setup",
        "Set up two-factor authentication",
        &content,
        &[
            ("csrf_token", csrf),
            ("error", error_text),
            ("secret", secret),
            ("uri", uri),
            ("action", &action),
            ("cancel_url", &cancel_url),
        ],
    )
}

pub(crate) fn recovery_codes(
    config: &AuthConfig,
    title: &str,
    intro: &str,
    codes: &[String],
) -> String {
    let list = if codes.is_empty() {
        r#"<p class="muted">No recovery codes were generated. Raise the configured count and regenerate them.</p>"#.to_string()
    } else {
        format!(
            r#"<pre class="codes">{}</pre>"#,
            codes
                .iter()
                .map(|code| escape_html(code))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    let account_url = config.path("/account");
    let content = format!(
        "<h1>{}</h1><p class=\"muted\">{}</p>{list}<p class=\"links\">{}</p>",
        escape_html(title),
        escape_html(intro),
        link(&account_url, "Back to your account")
    );
    let codes_text = codes.join("\n");
    render_page(
        config,
        "recovery_codes",
        title,
        &content,
        &[
            ("intro", intro),
            ("codes", &codes_text),
            ("account_url", &account_url),
        ],
    )
}

pub(crate) fn passkeys(
    config: &AuthConfig,
    _user: &PublicUser,
    csrf: &str,
    passkeys: &[PasskeySummary],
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
    let list = if passkeys.is_empty() {
        r#"<p class="muted">No passkeys yet.</p>"#.to_string()
    } else {
        let mut html = String::new();
        for passkey in passkeys {
            let credential = escape_html(&passkey.credential_id);
            let rename =
                escape_html(&config.path(&format!("/passkeys/{}/rename", passkey.credential_id)));
            let remove =
                escape_html(&config.path(&format!("/passkeys/{}/remove", passkey.credential_id)));
            let last = passkey
                .last_used_at
                .map(|time| format!("last used {time}"))
                .unwrap_or_else(|| "not used yet".to_string());
            html.push_str(&format!(
                r#"<div class="passkey" data-passkey="{credential}"><p><strong>{name}</strong> <span class="muted">created {created}, {last}</span></p><form method="post" action="{rename}">{csrf}<label>Name<input type="text" name="name" value="{name}" maxlength="100" required></label><button type="submit" class="secondary">Rename</button></form><form method="post" action="{remove}">{csrf}<button type="submit" class="secondary">Remove</button></form></div>"#,
                name = escape_html(&passkey.name),
                created = passkey.created_at,
                last = escape_html(&last),
                csrf = csrf_field(csrf),
            ));
        }
        html
    };
    let register_url = config.path("/passkeys/register/start");
    let account_url = config.path("/account");
    let count = passkeys.len().to_string();
    let content = format!(
        r#"<h1>Passkeys</h1><p class="muted">Sign in with a passkey or manage your devices. Adding or removing a passkey needs a recent sign-in.</p>{error}{list}<h2>Add a passkey</h2><form method="post" action="{register_url}">{csrf}<label>Name<input type="text" name="name" placeholder="Laptop" maxlength="100"></label><button type="submit">Add a passkey</button></form><p class="links">{account}</p>"#,
        csrf = csrf_field(csrf),
        register_url = escape_html(&register_url),
        account = link(&account_url, "Back to your account"),
    );
    render_page(
        config,
        "passkeys",
        "Passkeys",
        &content,
        &[
            ("csrf_token", csrf),
            ("error", error_text),
            ("register_url", &register_url),
            ("account_url", &account_url),
            ("passkey_count", &count),
        ],
    )
}

pub(crate) fn passkey_sign_in(
    config: &AuthConfig,
    csrf: &str,
    email: &str,
    error: Option<&str>,
) -> String {
    let action = config.path("/passkeys/sign-in/start");
    let login_url = config.path("/login");
    let fields = [text_input(
        "Email",
        "email",
        email,
        "email",
        "required autofocus",
    )];
    let content = format!(
        "<h1>Sign in with a passkey</h1><p class=\"muted\">Use a passkey registered for {}.</p>{}",
        escape_html(&config.app_name),
        form(
            &action,
            csrf,
            &fields,
            "Continue with a passkey",
            error,
            &[link(&login_url, "Use a password instead")]
        )
    );
    render_page(
        config,
        "passkey_sign_in",
        "Sign in with a passkey",
        &content,
        &[
            ("email", email),
            ("csrf_token", csrf),
            ("error", error.unwrap_or("")),
            ("action", &action),
            ("login_url", &login_url),
        ],
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn passkey_challenge(
    config: &AuthConfig,
    title: &str,
    challenge: &str,
    state_id: &str,
    finish_url: &str,
    csrf: &str,
    allow_name: bool,
    allow_remember: bool,
    back_url: &str,
    back_label: &str,
) -> String {
    let mut fields = format!(
        r#"<input type="hidden" name="state_id" value="{}">"#,
        escape_html(state_id)
    );
    if allow_name {
        fields.push_str(r#"<label>Name<input type="text" name="name" placeholder="Passkey" maxlength="100"></label>"#);
    }
    if allow_remember {
        fields.push_str(
            r#"<label><input type="checkbox" name="remember_me" value="1"> Remember me</label>"#,
        );
    }
    fields.push_str(r#"<label>Credential JSON<textarea name="credential" rows="6" required></textarea></label>"#);
    let form = format!(
        r#"<form method="post" action="{}">{}{}<button type="submit">Finish</button></form>"#,
        escape_html(finish_url),
        csrf_field(csrf),
        fields
    );
    let content = format!(
        "<h1>{}</h1><p class=\"muted\">Complete the passkey ceremony in your browser, then submit the credential JSON to finish.</p><pre class=\"codes\">{}</pre>{}<p class=\"links\">{}</p>",
        escape_html(title),
        escape_html(challenge),
        form,
        link(back_url, back_label)
    );
    render_page(
        config,
        "passkey_challenge",
        title,
        &content,
        &[
            ("title", title),
            ("challenge", challenge),
            ("state_id", state_id),
            ("finish_url", finish_url),
            ("back_url", back_url),
            ("back_label", back_label),
        ],
    )
}

fn form(
    action: &str,
    csrf: &str,
    fields: &[String],
    submit: &str,
    error: Option<&str>,
    links: &[String],
) -> String {
    let error = error
        .map(|error| {
            format!(
                r#"<p class="error" role="alert">{}</p>"#,
                escape_html(error)
            )
        })
        .unwrap_or_default();
    format!(
        r#"<form method="post" action="{}">{}{}{}<button type="submit">{}</button></form><p class="links">{}</p>"#,
        escape_html(action),
        csrf_field(csrf),
        error,
        fields.concat(),
        escape_html(submit),
        links.join(" · ")
    )
}

fn text_input(label: &str, name: &str, value: &str, kind: &str, extra: &str) -> String {
    format!(
        r#"<label>{}<input type="{}" name="{}" value="{}" autocomplete="{}" {extra}></label>"#,
        escape_html(label),
        kind,
        name,
        escape_html(value),
        name
    )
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
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="robots" content="noindex"><title>{title} · {app}</title><style>{CSS}</style></head><body><main>{content}</main></body></html>"#,
        title = escape_html(title),
        app = escape_html(&config.app_name),
    )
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

const CSS: &str = "\
:root{color-scheme:light dark;--bg:#f4f1ea;--card:#fffdf8;--ink:#1f2528;--muted:#667075;\
--line:#d9d3c7;--accent:#155e63;--danger:#a33a32}\
@media(prefers-color-scheme:dark){:root{--bg:#161a1b;--card:#202627;--ink:#eef0ec;\
--muted:#a2acab;--line:#394241;--accent:#7fc7c3;--danger:#ff8f86}}\
*{box-sizing:border-box}body{margin:0;min-height:100dvh;display:grid;place-items:center;\
padding:24px;background:var(--bg);color:var(--ink);\
font:16px/1.55 ui-sans-serif,system-ui,-apple-system,Segoe UI,sans-serif}\
main{width:min(100%,420px);background:var(--card);border:1px solid var(--line);\
border-radius:18px;padding:32px;box-shadow:0 14px 40px rgb(0 0 0/.08)}\
h1{margin:0 0 6px;font-size:1.65rem;letter-spacing:-.03em}h2{margin:26px 0 8px;\
font-size:1.05rem;letter-spacing:-.01em}p{margin:0 0 18px}.muted{color:var(--muted)}\
label{display:block;margin:14px 0;font-size:.9rem;font-weight:600}\
input[type=email],input[type=password],input[type=text],input[type=number]{display:block;width:100%;\
margin-top:6px;padding:11px 12px;border:1px solid var(--line);border-radius:10px;\
background:var(--bg);color:var(--ink);font:inherit}\
.secret code{display:block;word-break:break-all;padding:10px 12px;border:1px solid var(--line);\
border-radius:10px;background:var(--bg);font-size:.9rem}\
pre.codes{padding:14px;border:1px solid var(--line);border-radius:10px;background:var(--bg);\
font-size:.95rem;line-height:1.7;white-space:pre-wrap}\
.tokens{list-style:none;margin:0;padding:0;display:grid;gap:10px}\
.tokens li{border:1px solid var(--line);border-radius:10px;padding:12px}\
.tokens p{margin:6px 0 8px;font-size:.85rem}\
.check{display:flex;gap:8px;align-items:center;font-weight:400}\
button{width:100%;margin-top:8px;padding:12px 14px;border:0;border-radius:10px;\
background:var(--accent);color:var(--card);font:600 1rem/1 inherit;cursor:pointer}\
button.secondary{background:transparent;color:var(--ink);border:1px solid var(--line)}\
.error{color:var(--danger);border:1px solid var(--danger);border-radius:10px;\
padding:10px 12px;font-size:.9rem}.links{margin:16px 0 0;color:var(--muted);font-size:.9rem}\
a{color:var(--accent)}.provider{display:block;text-align:center;padding:11px 12px;\
margin:4px 0 12px;border:1px solid var(--line);border-radius:10px;text-decoration:none}\
@media(max-width:40rem){body{padding:12px}main{padding:24px 20px;border-radius:14px}\
input[type=email],input[type=password],input[type=text],input[type=number]{min-height:44px}\
button{min-height:44px}.check{min-height:44px;gap:10px}\
.check input[type=checkbox]{width:20px;height:20px;flex:0 0 20px;margin:0}\
.links a{display:inline-flex;align-items:center;min-height:40px;padding:0 .2rem}\
.provider{display:flex;align-items:center;justify-content:center;min-height:44px}}";
