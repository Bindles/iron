//! SaaS proof app: tenancy, policy, jobs, schedule and webhooks in one app.
//!
//! The app is a small tenant-scoped projects API that exercises five batteries
//! together:
//!
//! | Battery | Where it is used |
//! |---|---|
//! | `iron-tenancy` | subdomain resolution (`acme.saas.test`), fail-closed store, shared with the iron host and `/tenant/probe` |
//! | `iron-policy` | `ProjectPolicy` authorizes every project action and scopes lists |
//! | `iron-jobs` | a durable `FileAdapter` queue; creating a project enqueues a serializable provisioning job |
//! | `iron-schedule` | cron cleanup/audit jobs, one leader lease, persisted cursors and explicit `RunOnce`/`Skip` missed-run reports |
//! | `iron-webhooks` | signed outgoing events, replay guard, signature verification and delivery retry records |
//!
//! ## Running
//!
//! ```text
//! cargo run -p saas
//! ```
//!
//! The server listens on `127.0.0.1:3000` (or `HOST`/`PORT` from the
//! environment). Data lives in `SAAS_DATA_DIR`, defaulting to a directory
//! under the OS temp folder. See `examples/saas/README.md` for the endpoint
//! list and the proof matrix.
//!
//! ## Trust boundary
//!
//! The proof app does not install `iron::auth`. An upstream gateway is assumed
//! to send `x-user` and `x-role` (`admin` or `member`) on tenant routes, and
//! the internal worker routes require `x-internal-token`. Tenant identity is
//! never read from a body or header: it comes only from the subdomain resolved
//! by `iron_tenancy`.

pub mod jobs;
pub mod policy;
pub mod routes;
pub mod state;

use std::path::PathBuf;
use std::sync::Arc;

use iron::prelude::{Application, Config, Environment, Error, Request, Response};
use iron_tenancy::TenantResolver;

pub use policy::{Actor, Project, ProjectPolicy, Role};
pub use routes::TenantProbe;
pub use state::{
    delivery_json, seed_tenants, AcceptedWebhook, AttemptError, DrainReport, JobOutcome,
    ReceiveError, SaasState, SignedEvent, BASE_DOMAIN, DEFAULT_INTERNAL_TOKEN,
};

/// Test-safe configuration: test environment, ephemeral port, memory database.
pub fn app_config() -> Config {
    Config::new("saas")
        .with_environment(Environment::Test)
        .with_bind("127.0.0.1", 0)
}

/// Server configuration from the environment (`HOST`, `PORT`, `IRON_ENV`).
pub fn server_config() -> Config {
    Config::from_env("saas")
}

/// A built proof app and its shared state.
pub struct SaasApp {
    app: Application,
    state: Arc<SaasState>,
}

impl SaasApp {
    /// Build the app with test-safe configuration and `data_dir`.
    ///
    /// `data_dir` holds the durable queue (`jobs.json`), scheduler state
    /// (`schedule.json`), leader lease (`leader.json`) and the JSON-lines logs
    /// written by performed jobs.
    pub fn build(data_dir: impl Into<PathBuf>) -> iron::Result<SaasApp> {
        SaasApp::build_with_config(app_config(), data_dir)
    }

    /// Build the app with the environment-derived server configuration.
    pub fn build_for_server(data_dir: impl Into<PathBuf>) -> iron::Result<SaasApp> {
        SaasApp::build_with_config(server_config(), data_dir)
    }

    /// Build the app with an explicit iron configuration and data directory.
    pub fn build_with_config(
        config: Config,
        data_dir: impl Into<PathBuf>,
    ) -> iron::Result<SaasApp> {
        let data_dir = data_dir.into();
        let mut app = Application::with_config(config)?;
        let resolver = TenantResolver::subdomain(BASE_DOMAIN)
            .map_err(|error| Error::internal(format!("invalid tenant base domain: {error}")))?;
        app.set_tenancy(resolver.clone());
        seed_tenants(app.host().tenants.as_ref())?;
        let tenants = app.host().tenants.as_ref().clone();
        let state = SaasState::new(data_dir, tenants, resolver)?;
        app.mount(routes::router(state.clone()));
        app.get::<TenantProbe>("/tenant/probe", "index");
        Ok(SaasApp { app, state })
    }

    /// The underlying iron application.
    pub fn app(&self) -> &Application {
        &self.app
    }

    /// The shared proof-app state.
    pub fn state(&self) -> &Arc<SaasState> {
        &self.state
    }

    /// Drive one request through the real iron pipeline in-process.
    pub async fn call(&self, request: Request) -> Response {
        self.app.call(request).await
    }

    /// Serve the app until shutdown.
    pub async fn run(self) -> iron::Result<()> {
        self.app.run_default().await
    }
}
