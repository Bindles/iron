use crate::auth::config::AuthConfig;
use crate::auth::user::PublicUser;
use crate::http::escape_html;

pub(crate) fn login(config: &AuthConfig, csrf: &str, email: &str, error: Option<&str>) -> String {
    let fields = [
        text_input("Email", "email", email, "email", "required autofocus"),
        password_input("Password", "password", "current-password", ""),
        r#"<label class="check"><input type="checkbox" name="remember_me" value="1"> Keep me signed in</label>"#.to_string(),
    ];
    let mut links = vec![
        link(&config.path("/password/forgot"), "Forgot your password?"),
        link(&config.path("/register"), "Create an account"),
        link(&config.path("/magic"), "Email me a sign-in link"),
    ];
    if config.google_enabled() {
        links.insert(
            0,
            format!(
                r#"<a class="provider" href="{}">Continue with Google</a>"#,
                escape_html(&config.path("/oauth/google/start"))
            ),
        );
    }
    page(
        config,
        "Sign in",
        &format!(
            "<h1>Welcome back</h1><p class=\"muted\">Sign in to {}.</p>{}",
            escape_html(&config.app_name),
            form(
                &config.path("/login"),
                csrf,
                &fields,
                "Sign in",
                error,
                &links,
            )
        ),
    )
}

pub(crate) fn register(
    config: &AuthConfig,
    csrf: &str,
    email: &str,
    error: Option<&str>,
) -> String {
    let min = config.minimum_password_length;
    let fields = [
        text_input("Email", "email", email, "email", "required autofocus"),
        password_input(
            "Password",
            "password",
            "new-password",
            &format!("minlength=\"{min}\""),
        ),
        password_input(
            "Confirm password",
            "password_confirmation",
            "new-password",
            &format!("minlength=\"{min}\""),
        ),
    ];
    let links = [link(&config.path("/login"), "Already registered? Sign in")];
    page(
        config,
        "Create account",
        &format!(
            "<h1>Create your account</h1><p class=\"muted\">One email, one password, no ceremony.</p>{}",
            form(&config.path("/register"), csrf, &fields, "Create account", error, &links)
        ),
    )
}

fn email_form(
    config: &AuthConfig,
    csrf: &str,
    title: &str,
    intro: &str,
    action: &str,
    submit: &str,
    error: Option<&str>,
) -> String {
    let fields = [text_input(
        "Email",
        "email",
        "",
        "email",
        "required autofocus",
    )];
    page(
        config,
        title,
        &format!(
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
        ),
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
    page(
        config,
        "Choose password",
        &format!(
            "<h1>Choose a new password</h1><p class=\"muted\">The link works once. Older sessions are signed out when you save.</p>{}",
            form(
                &config.path("/password/reset"),
                csrf,
                &fields,
                "Save password",
                error,
                &links,
            )
        ),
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
    email_form(config, csrf, title, intro, action, submit, None)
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
    page(
        config,
        title,
        &format!(
            "<h1>{}</h1><p class=\"muted\">{}</p>{footer}",
            escape_html(title),
            escape_html(body)
        ),
    )
}

pub(crate) fn account(config: &AuthConfig, user: &PublicUser, csrf: &str) -> String {
    let mut links = Vec::new();
    links.push(link(&config.after_sign_in_path, "Continue"));
    #[cfg(feature = "oauth")]
    if config.google.is_some() {
        links.push(if user.google_connected {
            "<span class=\"muted\">Google connected</span>".to_string()
        } else {
            link(&config.path("/oauth/google/start"), "Connect Google")
        });
    }
    page(
        config,
        "Your account",
        &format!(
            "<h1>Your account</h1><p class=\"muted\">Signed in as <strong>{}</strong>.</p><form method=\"post\" action=\"{}\">{}<button type=\"submit\" class=\"secondary\">Sign out</button></form><p class=\"links\">{}</p>",
            escape_html(&user.email),
            config.path("/logout"),
            csrf_field(csrf),
            links.join(" · ")
        ),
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
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="robots" content="noindex"><title>{title} · {app}</title><style>
:root{{color-scheme:light dark;--bg:#f4f1ea;--card:#fffdf8;--ink:#1f2528;--muted:#667075;--line:#d9d3c7;--accent:#155e63;--danger:#a33a32}}@media(prefers-color-scheme:dark){{:root{{--bg:#161a1b;--card:#202627;--ink:#eef0ec;--muted:#a2acab;--line:#394241;--accent:#7fc7c3;--danger:#ff8f86}}}}*{{box-sizing:border-box}}body{{margin:0;min-height:100dvh;display:grid;place-items:center;padding:24px;background:var(--bg);color:var(--ink);font:16px/1.55 ui-sans-serif,system-ui,-apple-system,Segoe UI,sans-serif}}main{{width:min(100%,420px);background:var(--card);border:1px solid var(--line);border-radius:18px;padding:32px;box-shadow:0 14px 40px rgb(0 0 0/.08)}}h1{{margin:0 0 6px;font-size:1.65rem;letter-spacing:-.03em}}p{{margin:0 0 18px}}.muted{{color:var(--muted)}}label{{display:block;margin:14px 0;font-size:.9rem;font-weight:600}}input[type=email],input[type=password]{{display:block;width:100%;margin-top:6px;padding:11px 12px;border:1px solid var(--line);border-radius:10px;background:var(--bg);color:var(--ink);font:inherit}}.check{{display:flex;gap:8px;align-items:center;font-weight:400}}button{{width:100%;margin-top:8px;padding:12px 14px;border:0;border-radius:10px;background:var(--accent);color:var(--card);font:600 1rem/1 inherit;cursor:pointer}}button.secondary{{background:transparent;color:var(--ink);border:1px solid var(--line)}}.error{{color:var(--danger);border:1px solid var(--danger);border-radius:10px;padding:10px 12px;font-size:.9rem}}.links{{margin:16px 0 0;color:var(--muted);font-size:.9rem}}a{{color:var(--accent)}}.provider{{display:block;text-align:center;padding:11px 12px;margin:4px 0 10px;border:1px solid var(--line);border-radius:10px;background:var(--bg);color:var(--ink);text-decoration:none}}
</style></head><body><main>{content}</main></body></html>"#,
        title = escape_html(title),
        app = escape_html(&config.app_name),
    )
}
