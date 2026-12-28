//! A controller wrapper that requires a signed-in user when auth is installed.

use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use std::marker::PhantomData;

use crate::controller::{AroundDecision, AroundFilter, Context, Controller, Filter, FilterSkip};
use crate::http::Response;
use crate::Result;

const SIGN_IN_FILTER: &str = "require_sign_in";

/// A scope that `RequireSignIn` can guard against.
///
/// The default scope is [`DefaultScope`]. An application that installs a
/// named auth scope can implement this trait for a small marker type and
/// pass that type as the second parameter of [`RequireSignIn`].
pub trait AuthScope: Send + Sync {
    /// The installed auth scope name, for example `"user"` or `"admin"`.
    const SCOPE: &'static str;
}

/// The default auth scope (`"user"`).
pub struct DefaultScope;

impl AuthScope for DefaultScope {
    const SCOPE: &'static str = "user";
}

/// Wrap a controller so signed-out visitors must sign in first.
///
/// `RequireSignIn<C>` guards the default auth scope (`"user"`), exactly as
/// before. `RequireSignIn<C, S>` guards the scope named by `S::SCOPE`, so an
/// admin that is protected by a named scope can use the built-in guard instead
/// of a hand-written one.
///
/// The guard is active only when the application installed that auth scope.
/// A signed-out request is redirected to `<auth prefix>/login?next=<encoded
/// path and query>`; the sign-in page carries `next` through the form, and a
/// successful sign-in returns the visitor to the page they asked for.
///
/// Without that auth service installed, every request passes through to the
/// wrapped controller unchanged, so an application with no auth keeps its old
/// behaviour.
///
/// ```ignore
/// struct AdminScope;
/// impl iron::auth::AuthScope for AdminScope {
///     const SCOPE: &'static str = "admin";
/// }
///
/// app.routes().namespace("admin", |routes| {
///     routes.resources::<iron::auth::RequireSignIn<
///         iron_admin::AdminController<Post, PostsAdmin>,
///         AdminScope,
///     >>("posts");
/// });
/// ```
pub struct RequireSignIn<C, S = DefaultScope> {
    inner: Option<C>,
    _scope: PhantomData<S>,
}

impl<C: Controller, S: AuthScope + 'static> RequireSignIn<C, S> {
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
impl<C: Controller, S: AuthScope + 'static> Controller for RequireSignIn<C, S> {
    fn new(context: Context) -> Self {
        Self {
            inner: Some(C::new(context)),
            _scope: PhantomData,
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
            let auth = match self.context().auth_scope(S::SCOPE) {
                Some(auth) => auth,
                None => return Ok(AroundDecision::Continue),
            };
            let login_path = auth.config().path("/login");
            let session = auth.sessions().load(self.context().request());
            let signed_in = auth
                .current_user(&session)
                .await
                .map_err(|error| crate::Error::internal(error.to_string()))?
                .is_some();
            if !signed_in {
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
