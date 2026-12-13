//! Iron access to the host's tenant store and resolver.

use crate::{Context, Error, Result};

impl Context {
    /// The tenant id for this request, without checking the store.
    ///
    /// An unconfigured resolver returns `None`. A malformed host or path
    /// segment is a 400, because it is client input. Use
    /// [`Context::require_tenant`] when a route must run for an active tenant.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// fn tenant_name(context: &Context) -> iron::Result<String> {
    ///     Ok(context
    ///         .tenant()?
    ///         .map_or_else(|| "none".into(), |id| id.to_string()))
    /// }
    /// ```
    pub fn tenant(&self) -> Result<Option<iron_tenancy::TenantId>> {
        self.state()
            .host
            .tenancy
            .resolve(self.header("host"), &self.request.path)
            .map_err(|error| Error::bad_request(error.to_string()))
    }

    /// The active tenant for this request, or an error.
    ///
    /// This is the fail-closed form. A missing or unknown tenant is a 404, a
    /// disabled tenant is a 403, and malformed host input is a 400.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// fn tenant_name(context: &Context) -> iron::Result<String> {
    ///     Ok(context.require_tenant()?.id().to_string())
    /// }
    /// ```
    pub fn require_tenant(&self) -> Result<iron_tenancy::TenantContext> {
        iron_tenancy::TenantContext::resolve(
            self.state().host.tenants.as_ref(),
            &self.state().host.tenancy,
            self.header("host"),
            &self.request.path,
        )
        .map_err(|error| match error {
            iron_tenancy::Error::MissingTenant | iron_tenancy::Error::UnknownTenant(_) => {
                Error::not_found("tenant not found")
            }
            iron_tenancy::Error::DisabledTenant(_) => Error::forbidden("tenant is disabled"),
            iron_tenancy::Error::StoreUnavailable => {
                Error::internal("the tenant store is unavailable")
            }
            _ => Error::bad_request(error.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use iron_tenancy::{Tenant, TenantId, TenantResolver, TenantStore};

    use crate::http::Status;
    use crate::prelude::*;

    struct ShowTenant {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for ShowTenant {
        crate::controller_context!();

        async fn index(&mut self) -> Result<Response> {
            let name = self
                .ctx
                .tenant()?
                .map_or_else(|| "none".to_string(), |id| id.to_string());
            Ok(Response::text(name))
        }
    }

    struct RequireTenant {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for RequireTenant {
        crate::controller_context!();

        async fn index(&mut self) -> Result<Response> {
            Ok(Response::text(self.ctx.require_tenant()?.id().to_string()))
        }
    }

    fn tenant(id: &str) -> Tenant {
        Tenant::new(TenantId::new(id).unwrap(), "Acme").unwrap()
    }

    #[tokio::test]
    async fn a_request_resolves_and_requires_a_tenant() {
        let mut app = Application::new("tenancy-host");
        app.set_tenancy(TenantResolver::subdomain("example.com").unwrap());
        app.host().tenants.insert(tenant("acme")).unwrap();
        app.host()
            .tenants
            .insert(tenant("closed").with_active(false))
            .unwrap();
        app.get::<ShowTenant>("/", "index");
        app.get::<RequireTenant>("/require", "index");

        let acme = app
            .call(Request::get("/").header("host", "acme.example.com"))
            .await;
        assert_eq!(acme.body_string(), "acme");

        let base = app
            .call(Request::get("/").header("host", "example.com"))
            .await;
        assert_eq!(base.body_string(), "none");

        let required = app
            .call(Request::get("/require").header("host", "acme.example.com"))
            .await;
        assert_eq!(required.status, Status::OK);
        assert_eq!(required.body_string(), "acme");

        let missing = app
            .call(Request::get("/require").header("host", "other.example.com"))
            .await;
        assert_eq!(missing.status, Status::NOT_FOUND);

        let disabled = app
            .call(Request::get("/require").header("host", "closed.example.com"))
            .await;
        assert_eq!(disabled.status, Status::FORBIDDEN);

        let malformed = app
            .call(Request::get("/require").header("host", "bad_label.example.com"))
            .await;
        assert_eq!(malformed.status, Status::BAD_REQUEST);
    }
}
