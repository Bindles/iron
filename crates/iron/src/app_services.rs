//! The services a host owns across application generations.
//!
//! A hot-reloading host builds a fresh [`crate::Application`] around the same
//! [`AppServices`] for every generation, so the database, template engine,
//! session store and host-owned migrations survive while controllers and
//! routes are replaced.

use std::sync::Arc;

use crate::config::Config;
#[cfg(not(feature = "sqlite"))]
use crate::error::Error;
use crate::error::Result;
use crate::orm::{Database, Migration};
use crate::session::SessionStore;
use crate::view::i18n::Translations;
use crate::view::ViewEngine;

/// The services a host owns across application generations.
///
/// A hot-reloading host builds a fresh [`crate::Application`] around the same
/// `AppServices` for every generation, so the database, template engine,
/// session store and host-owned migrations survive while controllers and
/// routes are replaced.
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
        let mut views = ViewEngine::new(config.views_path.clone(), config.eager_load_views);
        // `config/locales` is loaded once, at boot: a bad file fails the boot
        // rather than a page, and every render reads the same translations.
        // The default locale stays `en`.
        if let Some(path) = &config.locales_path {
            let mut translations = Translations::new("en");
            translations.load_dir(path)?;
            views = views.with_i18n(translations);
        }
        let views = Arc::new(views);
        let sessions = Arc::new(SessionStore::from_config(&config));
        Ok(AppServices {
            config,
            db,
            views,
            sessions,
            migrations: Vec::new(),
        })
    }

    /// The application configuration.
    pub fn config(&self) -> &Config {
        &self.config
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Environment;

    #[test]
    fn a_missing_locale_directory_fails_the_boot() {
        let config = Config::new("locale-test")
            .with_environment(Environment::Test)
            .with_locales("definitely/not/a/locale/directory");
        let error = AppServices::new(config)
            .err()
            .expect("a missing locale directory is a boot error");
        assert!(
            error.message().contains("locale directory"),
            "{}",
            error.message()
        );
    }
}
