//! Host-owned stores shared by every hot-reloaded generation.
//!
//! The W2-B host adapters put their state here instead of in a global. One
//! [`HostServices`] value travels through [`crate::AppServices`], so a reload
//! keeps every flag, tenant setting, delivery, upload and indexed document.

#[cfg(feature = "auth")]
use std::collections::BTreeMap;
#[cfg(feature = "auth")]
use std::sync::Mutex;
use std::sync::{Arc, RwLock};

use iron_flags::MemoryFlags;
use iron_media::MemoryMediaStore;
use iron_search::MemorySearch;
use iron_slug::SlugHistory;
use iron_tenancy::{MemoryTenantStore, TenantResolver};
use iron_webhooks::InMemoryDeliveryLog;

use crate::host_guard::GuardState;
use crate::host_state::StateStore;
#[cfg(feature = "auth")]
use crate::session::SessionStore;

/// The delivery log capacity used when the host does not choose one.
///
/// ```
/// assert_eq!(iron::host_services::DEFAULT_WEBHOOK_CAPACITY, 10_000);
/// ```
pub const DEFAULT_WEBHOOK_CAPACITY: usize = 10_000;

/// The stores behind the host adapters.
///
/// Clones share the same stores. The host reads and writes through
/// [`crate::Application::host`]; a controller uses the accessor for the store
/// it needs, such as [`crate::Context::flags`]. The audit store stays on
/// [`crate::Application::audit`] because it predates this group; it travels in
/// [`crate::AppServices`] the same way.
///
/// ```
/// use iron::host_services::HostServices;
///
/// let host = HostServices::new();
/// assert!(host.webhooks.is_empty());
/// ```
#[derive(Debug, Clone)]
pub struct HostServices {
    /// Feature flags. The write lock lets the host change a flag at runtime.
    pub flags: Arc<RwLock<MemoryFlags>>,
    /// Resolves a tenant from the request host or path.
    pub tenancy: TenantResolver,
    /// The tenant records used by the fail-closed
    /// [`crate::Context::require_tenant`].
    pub tenants: Arc<MemoryTenantStore>,
    /// Old-to-current slug redirects.
    pub slug: Arc<RwLock<SlugHistory>>,
    /// Current state and history for state-machine records.
    pub states: Arc<StateStore>,
    /// The rate limiter and idempotency store used by controllers.
    pub guard: Arc<GuardState>,
    /// Outbound webhook deliveries waiting for a worker.
    pub webhooks: Arc<InMemoryDeliveryLog>,
    /// Uploaded media bytes and metadata.
    pub media: Arc<MemoryMediaStore>,
    /// The in-memory search index.
    pub search: Arc<MemorySearch>,
    /// Per-scope auth session stores, keyed by scope name. They travel with
    /// the host like the default session store, so a generation swap keeps
    /// every named scope signed in.
    #[cfg(feature = "auth")]
    pub(crate) auth_sessions: Arc<Mutex<BTreeMap<String, Arc<SessionStore>>>>,
}

impl HostServices {
    /// The session store for one named auth scope, reused across generations.
    ///
    /// The default `user` scope uses the application's own store. A named
    /// scope owns its cookie and its own store; keeping it here lets a hot
    /// reload keep that scope's sessions. A cookie-name change replaces the
    /// store, so a config change cannot revive stale sessions.
    #[cfg(feature = "auth")]
    pub(crate) fn auth_session_store(
        &self,
        scope: &str,
        cookie_name: &str,
        secure: bool,
    ) -> Arc<SessionStore> {
        let mut stores = self
            .auth_sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = stores.get(scope) {
            if existing.cookie_name() == cookie_name {
                return existing.clone();
            }
        }
        let store = Arc::new(SessionStore::new(cookie_name, 30 * 24 * 60 * 60).secure(secure));
        stores.insert(scope.to_string(), store.clone());
        store
    }

    /// Empty stores ready for a new application.
    ///
    /// ```
    /// let host = iron::host_services::HostServices::new();
    /// assert!(host.search.is_empty());
    /// ```
    pub fn new() -> Self {
        Self::default()
    }
}

impl Default for HostServices {
    fn default() -> Self {
        Self {
            flags: Arc::new(RwLock::new(MemoryFlags::new())),
            tenancy: TenantResolver::new(),
            tenants: Arc::new(MemoryTenantStore::new()),
            slug: Arc::new(RwLock::new(SlugHistory::new())),
            states: Arc::new(StateStore::new()),
            guard: Arc::new(GuardState::default()),
            webhooks: Arc::new(
                InMemoryDeliveryLog::new(DEFAULT_WEBHOOK_CAPACITY)
                    .expect("the default webhook capacity is not zero"),
            ),
            media: Arc::new(MemoryMediaStore::new()),
            search: Arc::new(MemorySearch::new()),
            #[cfg(feature = "auth")]
            auth_sessions: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Application;
    use iron_flags::{Flag, FlagProvider};
    use iron_tenancy::{Tenant, TenantId, TenantStore};

    #[test]
    fn host_stores_survive_a_services_handoff() {
        let app = Application::new("host-reload");
        app.flags().write().unwrap().insert(
            Flag::new("beta")
                .unwrap()
                .with_enabled(true)
                .with_percentage(100)
                .unwrap(),
        );
        app.host()
            .tenants
            .insert(Tenant::new(TenantId::new("acme").unwrap(), "Acme").unwrap())
            .unwrap();

        let next = Application::from_services(app.services());

        assert!(Arc::ptr_eq(app.flags(), next.flags()));
        assert!(Arc::ptr_eq(app.webhooks(), next.webhooks()));
        assert!(Arc::ptr_eq(app.media(), next.media()));
        assert!(Arc::ptr_eq(app.search(), next.search()));
        assert!(Arc::ptr_eq(&app.host().tenants, &next.host().tenants));
        assert!(next
            .flags()
            .read()
            .unwrap()
            .evaluate("beta", "user-1")
            .enabled());
        assert_eq!(next.host().tenants.list().unwrap().len(), 1);
    }
}
