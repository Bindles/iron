//! A controller wrapper that requires a signed-in user when auth is installed.

use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

use crate::controller::{AroundDecision, AroundFilter, Context, Controller, Filter, FilterSkip};
use crate::http::Response;
use crate::Result;

const SIGN_IN_FILTER: &str = "require_sign_in";

/// Wrap a controller so signed-out visitors must sign in first.
///
/// The guard is active only when the application installed the default auth
/// scope (`Application::install_auth` / `iron generate auth`). A signed-out
/// request is redirected to `<auth prefix>/login?next=<encoded path and query>`;
/// the sign-in page carries `next` through the form, and a successful sign-in
/// returns the visitor to the page they asked for.
///
/// Without the default auth service installed, every request passes through
/// to the wrapped controller unchanged, so an application with no auth keeps
/// its old behaviour. A named auth scope alone is not the default scope and
/// does not activate this guard.
///
/// ```ignore
/// app.routes().namespace("admin", |routes| {
///     routes.resources::<iron::auth::RequireSignIn<
///         iron_admin::AdminController<Post, PostsAdmin>,
///     >>("posts");
/// });
/// ```
pub struct RequireSignIn<C> {
    inner: Option<C>,
}

impl<C: Controller> RequireSignIn<C> {
    fn inner(&self) -> &C {
        self.inner
            .as_ref()
            .expect("the wrapped controller is present")
    }

    fn inner_mut(&mut self) -> &mut C {
        self.inner
            .as_mut()
            .expect("the wrapped controller is present")
    }
}

#[crate::async_trait]
impl<C: Controller> Controller for RequireSignIn<C> {
    fn new(context: Context) -> Self {
        Self {
            inner: Some(C::new(context)),
        }
    }

    fn context(&self) -> &Context {
        self.inner().context()
    }

    fn context_mut(&mut self) -> &mut Context {
        self.inner_mut().context_mut()
    }

    fn controller_name() -> String {
        C::controller_name()
    }

    fn filters(&self) -> Vec<Filter> {
        self.inner().filters()
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        if name == SIGN_IN_FILTER {
            return Ok(());
        }
        self.inner_mut().run_filter(name).await
    }

    fn skipped_filters(&self) -> Vec<FilterSkip> {
        self.inner().skipped_filters()
    }

    fn around_filters(&self) -> Vec<AroundFilter> {
        let mut filters = vec![AroundFilter::new(SIGN_IN_FILTER)];
        filters.extend(self.inner().around_filters());
        filters
    }

    async fn around_filter(&mut self, name: &'static str) -> Result<AroundDecision> {
        if name == SIGN_IN_FILTER {
            let login_path = match self.context().auth() {
                Some(auth) => auth.config().path("/login"),
                None => return Ok(AroundDecision::Continue),
            };
            if self.context().current_user().await?.is_none() {
                let request = self.context().request();
                let mut next = request.path.clone();
                if !request.query_string.is_empty() {
                    next.push('?');
                    next.push_str(&request.query_string);
                }
                let next = utf8_percent_encode(&next, NON_ALPHANUMERIC);
                return Ok(AroundDecision::Respond(Response::redirect(format!(
                    "{login_path}?next={next}"
                ))));
            }
            return Ok(AroundDecision::Continue);
        }
        self.inner_mut().around_filter(name).await
    }

    async fn after_around_filter(&mut self, name: &'static str, result: &mut Result<Response>) {
        if name == SIGN_IN_FILTER {
            return;
        }
        self.inner_mut().after_around_filter(name, result).await
    }

    async fn index(&mut self) -> Result<Response> {
        let mut inner = self
            .inner
            .take()
            .expect("the wrapped controller is present");
        let result = inner.index().await;
        self.inner = Some(inner);
        result
    }

    async fn show(&mut self) -> Result<Response> {
        let mut inner = self
            .inner
            .take()
            .expect("the wrapped controller is present");
        let result = inner.show().await;
        self.inner = Some(inner);
        result
    }

    async fn new_form(&mut self) -> Result<Response> {
        let mut inner = self
            .inner
            .take()
            .expect("the wrapped controller is present");
        let result = inner.new_form().await;
        self.inner = Some(inner);
        result
    }

    async fn create(&mut self) -> Result<Response> {
        let mut inner = self
            .inner
            .take()
            .expect("the wrapped controller is present");
        let result = inner.create().await;
        self.inner = Some(inner);
        result
    }

    async fn edit(&mut self) -> Result<Response> {
        let mut inner = self
            .inner
            .take()
            .expect("the wrapped controller is present");
        let result = inner.edit().await;
        self.inner = Some(inner);
        result
    }

    async fn update(&mut self) -> Result<Response> {
        let mut inner = self
            .inner
            .take()
            .expect("the wrapped controller is present");
        let result = inner.update().await;
        self.inner = Some(inner);
        result
    }

    async fn destroy(&mut self) -> Result<Response> {
        let mut inner = self
            .inner
            .take()
            .expect("the wrapped controller is present");
        let result = inner.destroy().await;
        self.inner = Some(inner);
        result
    }
}
