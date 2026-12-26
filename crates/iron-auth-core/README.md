# iron-auth-core

The rules of Iron's authentication, with no HTTP framework attached.

This crate owns the parts every host shares: registration and sign-in, Argon2id
password hashing, server-side sessions and remember cookies, confirmation,
reset, unlock, magic links, TOTP and recovery codes, API tokens, CSRF, throttling,
the pages, and the typed `Principal`/`Decision` vocabulary. It talks to storage
through the `AuthStore` and `Session` traits. `current_user` reads the account
and its TOTP row together through `AuthStore::find_user_with_totp`; a store that
implements the default keeps the old two-call behavior.

Auth mail uses the shared `iron-i18n` engine: the built-in catalogs live in
`locales/auth/` (English and Polish), the text and HTML layouts live in
`templates/auth/`, and `AuthConfig::locale` selects the language. Pass another
locale or replace built-in keys with `Auth::with_mail_translations` (type alias
`MailTranslations`); the service reads only `auth.mail.*`, merges it over the
built-ins by language subtag, and ignores other messages. A locale without auth
mail messages adds no language, and a missing key falls back to the built-in
catalog for that locale, then English. Every auth message has a plain-text
`body` and an HTML `html` body.

`MemoryStore` and `MemorySession` are included for tests and demos. A production
host implements the traits over its own database.

```toml
[dependencies]
iron-auth-core = "0.1"
```

Read [`AUTH_CRATES.md`](../../AUTH_CRATES.md) for where this crate sits, and
[`AUTH.md`](../../AUTH.md) for the behaviour.
