//! The services a host owns across application generations.
//!
//! A hot-reloading host builds a fresh [`crate::Application`] around the same
//! [`AppServices`] for every generation, so the database, template engine,
//! session store, audit store and host-owned migrations survive while
//! controllers and routes are replaced.

use std::sync::Arc;

use iron_audit::MemoryAuditStore;

use crate::config::Config;
#[cfg(not(feature = "sqlite"))]
use crate::error::Error;
use crate::error::Result;
use crate::orm::{Database, Migration};
use crate::session::SessionStore;
use crate::view::ViewEngine;

/// The services a host owns across application generations.
///
/// A hot-reloading host builds a fresh [`crate::Application`] around the same
/// `AppServices` for every generation, so the database, template engine,
/// session store, audit store and host-owned migrations survive while
/// controllers and routes are replaced.
///
/// ```
/// # use iron::prelude::*;
/// let services = AppServices::new(Config::new("blog")).unwrap();
/// let first = Application::from_services(services.clone());
/// let second = Application::from_services(services);
/// assert_eq!(first.name(), second.name());
/// ```
#[derive(Clone)]
pub struct AppServices {
    /// Application configuration; the host owns it.
    pub config: Config,
    /// The shared database handle.
    pub db: Database,
    /// The shared template engine.
    pub views: Arc<ViewEngine>,
    /// The shared session store.
    pub sessions: Arc<SessionStore>,
    /// The shared audit store. Events recorded by one generation stay visible
    /// to the next.
    pub audit: MemoryAuditStore,
    /// The shared host-adapter stores: flags, tenancy, webhooks, media,
    /// search, slug, state and guard. They survive a hot reload with the audit
    /// store.
    pub host: crate::host_services::HostServices,
    /// Migrations owned by the host, not by a reloadable generation.
    ///
    /// A host adds framework or infrastructure migrations here once; each
    /// [`crate::Application::from_services`] carries them into
    /// [`crate::Application::migrate`]. A reloadable worker registers its own
    /// migrations alongside its routes.
    pub migrations: Vec<Migration>,
}

impl AppServices {
    /// Open the services described by `config`.
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// let services = AppServices::new(Config::new("blog")).unwrap();
    /// assert_eq!(services.config.app_name, "blog");
    /// ```
    pub fn new(config: Config) -> Result<AppServices> {
        let db = match (&config.sqlite_path, &config.database_path) {
            #[cfg(feature = "sqlite")]
            (Some(path), _) => Database::sqlite(path)?,
            #[cfg(not(feature = "sqlite"))]
            (Some(_), _) => {
                return Err(Error::internal(
                    "this build of iron omits the `sqlite` feature; \
                     configure `database_path` or use the in-memory database",
                ))
            }
            (None, Some(path)) => Database::file(path)?,
            (None, None) => Database::memory(),
        };
        let views = Arc::new(ViewEngine::new(
            config.views_path.clone(),
            config.eager_load_views,
        ));
        let sessions = Arc::new(SessionStore::from_config(&config));
        Ok(AppServices {
            config,
            db,
            views,
            sessions,
            audit: MemoryAuditStore::new(),
            host: crate::host_services::HostServices::new(),
            migrations: Vec::new(),
        })
    }

    /// The host-owned stores shared by every generation.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// let services = AppServices::new(Config::new("blog")).unwrap();
    /// assert!(services.host().webhooks.is_empty());
    /// ```
    pub fn host(&self) -> &crate::host_services::HostServices {
        &self.host
    }

    /// The application configuration.
    pub fn config(&self) -> &Config {
        &self.config
    }
}
