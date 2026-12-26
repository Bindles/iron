//! The per-scope auth registry.
//!
//! One application can install several auth identities, for example `user` and
//! `admin`. Each scope owns its [`Auth`] service, [`AuthConfig`] and
//! [`CookieConfig`]. The registry rejects duplicate scope names, route
//! prefixes, table prefixes and cookie names when scopes are registered, so a
//! collision fails at startup instead of at request time.

use std::collections::BTreeMap;

use crate::error::AuthError;
use crate::service::{Auth, AuthResult};

/// One [`Auth`] service per named scope.
#[derive(Clone, Default)]
pub struct AuthRegistry {
    entries: BTreeMap<String, Auth>,
}

impl AuthRegistry {
    /// Create an empty registry.
    pub fn new() -> AuthRegistry {
        AuthRegistry::default()
    }

    /// Register one scope.
    ///
    /// The scope name, route prefix, table prefix and session cookie name come
    /// from the service's normalized [`AuthConfig`](crate::AuthConfig) and
    /// [`CookieConfig`](crate::CookieConfig). A duplicate scope name or any
    /// duplicate prefix or cookie name returns an auth error.
    pub fn register(&mut self, auth: Auth) -> AuthResult<()> {
        let scope = auth.config().scope.as_str();
        if self.entries.contains_key(scope) {
            return Err(AuthError::internal(format!(
                "auth scope `{scope}` is already registered"
            )));
        }
        let path_prefix = auth.config().path_prefix.as_str();
        if let Some((existing, _)) = self
            .entries
            .iter()
            .find(|(_, other)| other.config().path_prefix == path_prefix)
        {
            return Err(AuthError::internal(format!(
                "auth path_prefix `{path_prefix}` is already used by scope `{existing}`"
            )));
        }
        let table_prefix = auth.config().table_prefix.as_str();
        if let Some((existing, _)) = self
            .entries
            .iter()
            .find(|(_, other)| other.config().table_prefix == table_prefix)
        {
            return Err(AuthError::internal(format!(
                "auth table_prefix `{table_prefix}` is already used by scope `{existing}`"
            )));
        }
        let session_name = auth.cookies().session_name.as_str();
        let remember_name = auth.cookies().remember_name();
        if let Some((existing, _)) = self.entries.iter().find(|(_, other)| {
            let other_remember = other.cookies().remember_name();
            other.cookies().session_name == session_name
                || other.cookies().session_name == remember_name
                || other_remember == session_name
                || other_remember == remember_name
        }) {
            return Err(AuthError::internal(format!(
                "auth cookie `{session_name}` or `{remember_name}` is already used by scope `{existing}`"
            )));
        }
        self.entries.insert(scope.to_string(), auth);
        Ok(())
    }

    /// Look up a scope, or `None` when it is not registered.
    pub fn get(&self, scope: &str) -> Option<&Auth> {
        self.entries.get(scope)
    }

    /// Look up a scope and return an auth error for an unknown name.
    ///
    /// Startup and routing code should use this so an unknown scope is an
    /// explicit error, not a silent fallback to another scope.
    pub fn require(&self, scope: &str) -> AuthResult<&Auth> {
        self.get(scope)
            .ok_or_else(|| AuthError::internal(format!("unknown auth scope `{scope}`")))
    }

    /// Whether a scope is registered.
    pub fn contains(&self, scope: &str) -> bool {
        self.entries.contains_key(scope)
    }

    /// Registered scope names in stable order.
    pub fn scopes(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// How many scopes are registered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the registry has no scopes.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl std::fmt::Debug for AuthRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AuthRegistry")
            .field("scopes", &self.entries.keys().collect::<Vec<_>>())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::config::{AuthConfig, CookieConfig};
    use crate::memory::MemoryStore;
    use crate::service::Auth;

    fn auth(config: AuthConfig, cookies: CookieConfig) -> Auth {
        Auth::new(Arc::new(MemoryStore::new()), config, cookies).unwrap()
    }

    #[test]
    fn default_user_scope_registers_and_resolves() {
        let mut registry = AuthRegistry::new();
        assert!(registry.is_empty());
        let service = auth(AuthConfig::default(), CookieConfig::default());
        registry.register(service).unwrap();
        assert_eq!(registry.len(), 1);
        assert!(registry.contains("user"));
        assert_eq!(registry.scopes().collect::<Vec<_>>(), vec!["user"]);
        assert_eq!(registry.get("user").unwrap().config().scope, "user");
        assert_eq!(
            registry.require("user").unwrap().cookies().session_name,
            "_iron_auth_session"
        );
        assert!(registry.require("admin").is_err());
        assert!(registry.get("admin").is_none());
    }

    #[test]
    fn named_scope_registers_alongside_the_default_scope() {
        let mut registry = AuthRegistry::new();
        registry
            .register(auth(AuthConfig::default(), CookieConfig::default()))
            .unwrap();
        registry
            .register(auth(
                AuthConfig::for_scope("admin").unwrap(),
                CookieConfig::for_scope("admin").unwrap(),
            ))
            .unwrap();
        assert_eq!(registry.scopes().collect::<Vec<_>>(), vec!["admin", "user"]);
        let admin = registry.require("admin").unwrap();
        assert_eq!(admin.config().path_prefix, "/admin/auth");
        assert_eq!(admin.config().table_prefix, "admin_");
        assert_eq!(admin.cookies().session_name, "_iron_auth_admin_session");
        assert_eq!(
            admin.remember_cookie_name(),
            "_iron_auth_admin_session_remember"
        );
    }

    #[test]
    fn duplicate_scope_name_is_rejected() {
        let mut registry = AuthRegistry::new();
        registry
            .register(auth(AuthConfig::default(), CookieConfig::default()))
            .unwrap();
        let duplicate = auth(AuthConfig::default(), CookieConfig::default());
        let error = registry.register(duplicate).unwrap_err();
        assert!(error
            .internal_detail()
            .unwrap()
            .contains("already registered"));
        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn duplicate_path_prefix_is_rejected() {
        let mut registry = AuthRegistry::new();
        let mut first = AuthConfig::for_scope("admin").unwrap();
        first.path_prefix = "/staff".to_string();
        first.after_sign_out_path = "/staff/login".to_string();
        registry
            .register(auth(first, CookieConfig::for_scope("admin").unwrap()))
            .unwrap();
        let mut second = AuthConfig::for_scope("staff").unwrap();
        second.path_prefix = "/staff".to_string();
        second.after_sign_out_path = "/staff/login".to_string();
        let error = registry
            .register(auth(second, CookieConfig::for_scope("staff").unwrap()))
            .unwrap_err();
        assert!(error.internal_detail().unwrap().contains("path_prefix"));
        assert!(!registry.contains("staff"));
    }

    #[test]
    fn duplicate_table_prefix_is_rejected() {
        let mut registry = AuthRegistry::new();
        let mut first = AuthConfig::for_scope("admin").unwrap();
        first.table_prefix = "shared_".to_string();
        registry
            .register(auth(first, CookieConfig::for_scope("admin").unwrap()))
            .unwrap();
        let mut second = AuthConfig::for_scope("staff").unwrap();
        second.table_prefix = "shared_".to_string();
        let error = registry
            .register(auth(second, CookieConfig::for_scope("staff").unwrap()))
            .unwrap_err();
        assert!(error.internal_detail().unwrap().contains("table_prefix"));
    }

    #[test]
    fn duplicate_cookie_name_is_rejected() {
        let mut registry = AuthRegistry::new();
        registry
            .register(auth(
                AuthConfig::for_scope("admin").unwrap(),
                CookieConfig::for_scope("admin").unwrap(),
            ))
            .unwrap();
        let mut second = AuthConfig::for_scope("staff").unwrap();
        second.path_prefix = "/staff/auth".to_string();
        let error = registry
            .register(auth(second, CookieConfig::for_scope("admin").unwrap()))
            .unwrap_err();
        assert!(error.internal_detail().unwrap().contains("cookie"));
    }

    #[test]
    fn cross_pair_session_and_remember_cookie_collision_is_rejected() {
        let mut registry = AuthRegistry::new();
        let first_cookies = CookieConfig {
            session_name: "alpha".to_string(),
        };
        registry
            .register(auth(AuthConfig::for_scope("admin").unwrap(), first_cookies))
            .unwrap();

        // `alpha_remember` is the first scope's remember cookie, and this
        // second scope tries to use the same name as its session cookie.
        let mut second_cookies = CookieConfig::for_scope("staff").unwrap();
        second_cookies.session_name = "alpha_remember".to_string();
        let error = registry
            .register(auth(
                AuthConfig::for_scope("staff").unwrap(),
                second_cookies,
            ))
            .unwrap_err();
        assert!(error.internal_detail().unwrap().contains("cookie"));
        assert_eq!(registry.len(), 1);
    }
}
