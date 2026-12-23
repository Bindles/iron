//! Rails' Pundit authorization for iron: a policy per resource, explicit
//! actions, and a denial that becomes a `403`.
//!
//! A policy is an ordinary Rust type that holds whatever the decision needs —
//! usually the current user — and implements [`Policy`] for one resource.
//! The crate does not guess the current user, the resource's class or the
//! controller's action; the call site names all three.
//!
//! ```
//! use iron_policy::{authorize, Action, Policy};
//!
//! struct Post {
//!     owner_id: i64,
//!     published: bool,
//! }
//!
//! struct PostPolicy {
//!     user_id: i64,
//! }
//!
//! impl Policy for PostPolicy {
//!     type Resource = Post;
//!
//!     fn authorize(&self, action: Action, post: &Post) -> bool {
//!         match action {
//!             Action::Index | Action::Show | Action::New | Action::Create => true,
//!             Action::Edit | Action::Update | Action::Destroy => {
//!                 post.owner_id == self.user_id
//!             }
//!             Action::Custom(_) => false,
//!         }
//!     }
//! }
//!
//! let policy = PostPolicy { user_id: 7 };
//! let post = Post { owner_id: 7, published: false };
//! assert!(authorize(&policy, Action::Update, &post).is_ok());
//!
//! let other = Post { owner_id: 8, published: true };
//! let denied = authorize(&policy, Action::Update, &other).unwrap_err();
//! let error: iron::Error = denied.into();
//! assert_eq!(error.status().code(), 403);
//! ```
//!
//! ## Scopes
//!
//! Pundit's second half is the policy scope: the set of records the user may
//! see. [`Policy::scope`] defaults to an empty vector: forgetting to write a
//! scope hides records rather than exposing every record, and a policy that
//! only needs action checks is explicit about returning what it wants. A
//! policy that hides drafts filters the vector it is given:
//!
//! ```
//! # use iron_policy::{Policy, Action};
//! # struct Post { owner_id: i64, published: bool }
//! # struct PostPolicy { user_id: i64 }
//! impl Policy for PostPolicy {
//! #   type Resource = Post;
//! #   fn authorize(&self, _: Action, _: &Post) -> bool { true }
//!     fn scope(&self, posts: Vec<Post>) -> Vec<Post> {
//!         posts
//!             .into_iter()
//!             .filter(|post| post.published || post.owner_id == self.user_id)
//!             .collect()
//!     }
//! }
//! # let policy = PostPolicy { user_id: 7 };
//! # let posts = vec![Post { owner_id: 8, published: false }];
//! assert!(policy.scope(posts).is_empty());
//! ```
//!
//! The scope is a plain `Vec`, not a query builder. Pundit can compose an
//! ActiveRecord relation and let the database filter; iron's query builder is
//! not a type-erased relation, so a large scope should add its conditions to
//! the query instead. The method is still useful for in-memory lists, policy
//! pipelines, and tests, and its default is intentionally honest rather than
//! pretending every policy has a scoped query.
//!
//! ## Why there is no `authorize!` macro
//!
//! Rust already has `?`. [`authorize`] returns `Result<(), Denied>`, and
//! [`Denied`] converts into iron's `403` error, so a controller reads:
//!
//! ```ignore
//! let post = Post::find(ctx.db(), ctx.id()?).await?;
//! authorize(&PostPolicy { user }, Action::Update, &post)?;
//! ```
//!
//! The action is a typed [`Action`], not the string `"update?"`, so a typo is
//! a compile error or a parse error at the boundary — not a policy method that
//! silently returns `nil` and allows the request.
//!
//! ## Contracts
//!
//! Public operations carry **Requires**, **Ensures**, **Panics**, **Effects**
//! and **Termination** sections. The [`spec`] module holds total, panic-free
//! reference functions for action names, parsing, decision mapping and denial
//! attributes. The crate is not in the Kani proof crate because it depends on
//! the full framework; its pure wrappers are covered by spec and
//! contract-mutation tests.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod spec;

use std::fmt;
use std::str::FromStr;

/// A controller action a policy decides on.
///
/// The seven variants are Rails' RESTful actions, in the order the router
/// generates them. [`Action::Custom`] covers a member or collection action
/// such as `publish` without turning every action into a string.
///
/// ```
/// use iron_policy::Action;
///
/// assert_eq!(Action::Update.as_str(), "update");
/// assert_eq!("destroy".parse::<Action>(), Ok(Action::Destroy));
/// assert!("publish".parse::<Action>().is_err());
/// assert_eq!(Action::Custom("publish").as_str(), "publish");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// `GET /posts`
    Index,
    /// `GET /posts/:id`
    Show,
    /// `GET /posts/new`
    New,
    /// `POST /posts`
    Create,
    /// `GET /posts/:id/edit`
    Edit,
    /// `PATCH/PUT /posts/:id`
    Update,
    /// `DELETE /posts/:id`
    Destroy,
    /// An application-defined member or collection action.
    Custom(&'static str),
}

impl Action {
    /// The lowercase name Rails uses for this action.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_policy::Action::Index.as_str(), "index");
    /// ```
    ///
    /// # Requires
    ///
    /// Any action.
    ///
    /// # Ensures
    ///
    /// A RESTful action returns its lowercase Rails name; a custom action
    /// returns the name it was built with. The result equals
    /// [`spec::action_name`].
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always.
    pub fn as_str(&self) -> &'static str {
        match self {
            Action::Index => "index",
            Action::Show => "show",
            Action::New => "new",
            Action::Create => "create",
            Action::Edit => "edit",
            Action::Update => "update",
            Action::Destroy => "destroy",
            Action::Custom(name) => name,
        }
    }
}

impl fmt::Display for Action {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The error returned when a string is not one of the seven RESTful actions.
///
/// A custom action is not a parse failure to guess at: construct
/// [`Action::Custom`] explicitly. This keeps `"publish?"` from quietly
/// becoming an update or an index.
///
/// ```
/// use iron_policy::Action;
///
/// let error = "publish".parse::<Action>().unwrap_err();
/// assert_eq!(error.action(), "publish");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownAction {
    action: String,
}

impl UnknownAction {
    /// The string that failed to parse.
    ///
    /// # Examples
    ///
    /// ```
    /// let error = "publish".parse::<iron_policy::Action>().unwrap_err();
    /// assert_eq!(error.action(), "publish");
    /// ```
    pub fn action(&self) -> &str {
        &self.action
    }
}

impl fmt::Display for UnknownAction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "unknown policy action `{}`", self.action)
    }
}

impl std::error::Error for UnknownAction {}

impl FromStr for Action {
    type Err = UnknownAction;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "index" => Ok(Action::Index),
            "show" => Ok(Action::Show),
            "new" => Ok(Action::New),
            "create" => Ok(Action::Create),
            "edit" => Ok(Action::Edit),
            "update" => Ok(Action::Update),
            "destroy" => Ok(Action::Destroy),
            other => Err(UnknownAction {
                action: other.to_string(),
            }),
        }
    }
}

/// A decision procedure for one resource type.
///
/// The policy owns its actor context. In a controller that is usually a
/// borrowed or cloned `PublicUser`; in a job or a test it can be a role or a
/// plain integer, which makes the policy easy to exercise without a request.
///
/// A default policy should deny. Implement every action explicitly, including
/// [`Action::Custom`], so adding a route does not inherit an accidental allow.
///
/// ```
/// use iron_policy::{Action, Policy};
///
/// struct Comment {
///     author_id: i64,
/// }
///
/// struct CommentPolicy {
///     user_id: i64,
/// }
///
/// impl Policy for CommentPolicy {
///     type Resource = Comment;
///
///     fn authorize(&self, action: Action, comment: &Comment) -> bool {
///         comment.author_id == self.user_id && action == Action::Destroy
///     }
/// }
/// ```
pub trait Policy {
    /// The type this policy decides on.
    type Resource;

    /// Whether the actor may perform `action` on `resource`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_policy::{Action, Policy};
    /// # struct Post;
    /// # struct Allow;
    /// # impl Policy for Allow {
    /// #     type Resource = Post;
    /// #     fn authorize(&self, _: Action, _: &Post) -> bool { true }
    /// # }
    /// assert!(Allow.authorize(Action::Show, &Post));
    /// ```
    ///
    /// # Requires
    ///
    /// Any action and resource of this policy's type.
    ///
    /// # Ensures
    ///
    /// `true` only when `action` on `resource` is permitted. The default
    /// implementation posture is deny: unknown and custom actions return
    /// `false`, and a policy must implement every allowed case explicitly.
    ///
    /// # Panics
    ///
    /// Should not panic; a panic propagates to the caller.
    ///
    /// # Effects
    ///
    /// Implementations should be side-effect free so a decision can be tested
    /// without a request.
    ///
    /// # Termination
    ///
    /// Should terminate for every input.
    fn authorize(&self, action: Action, resource: &Self::Resource) -> bool;

    /// Filter a collection to the rows this actor may see.
    ///
    /// The default returns no rows, so forgetting a scope cannot expose the
    /// collection. It is not an authorization decision: use [`authorize`] for
    /// the action on a specific row. Override this when a policy has a
    /// meaningful visibility rule.
    ///
    /// This filters records that are already loaded. It does not compose with
    /// SQL pagination: applying it after `Paginator::load` leaves the total
    /// and page size counted over the unscoped relation. Add the same
    /// visibility conditions to the query before paginating.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_policy::{Action, Policy};
    /// # struct Post;
    /// # struct Allow;
    /// # impl Policy for Allow {
    /// #     type Resource = Post;
    /// #     fn authorize(&self, _: Action, _: &Post) -> bool { true }
    /// # }
    /// assert!(Allow.scope(vec![Post]).is_empty());
    /// ```
    ///
    /// # Requires
    ///
    /// The loaded rows to filter.
    ///
    /// # Ensures
    ///
    /// The default returns no rows, so forgetting a scope hides every row
    /// instead of exposing it. An override returns exactly the rows the actor
    /// may see, in their input order; it never adds a row.
    ///
    /// # Panics
    ///
    /// Should not panic; a panic propagates to the caller.
    ///
    /// # Effects
    ///
    /// None beyond consuming the input vector.
    ///
    /// # Termination
    ///
    /// Should terminate; the input is finite.
    fn scope(&self, _resources: Vec<Self::Resource>) -> Vec<Self::Resource> {
        Vec::new()
    }
}

/// The denial produced by [`authorize`].
///
/// It carries the action for diagnostics and converts to iron's `403`
/// [`Error`](iron::Error), so a controller can use `?` and keep its normal
/// error rendering.
///
/// ```
/// use iron_policy::{Action, Denied};
///
/// let denied = Denied::new(Action::Update);
/// assert_eq!(denied.action(), Action::Update);
/// assert_eq!(denied.to_string(), "not authorized to update");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denied {
    action: Action,
}

impl Denied {
    /// A denial for `action`.
    ///
    /// # Examples
    ///
    /// ```
    /// let denied = iron_policy::Denied::new(iron_policy::Action::Destroy);
    /// assert_eq!(denied.action(), iron_policy::Action::Destroy);
    /// ```
    ///
    /// # Requires
    ///
    /// Any action.
    ///
    /// # Ensures
    ///
    /// `action()` of the result is the given action.
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always.
    pub fn new(action: Action) -> Denied {
        Denied { action }
    }

    /// The action that was refused.
    ///
    /// # Examples
    ///
    /// ```
    /// let denied = iron_policy::Denied::new(iron_policy::Action::Edit);
    /// assert_eq!(denied.action().as_str(), "edit");
    /// ```
    ///
    /// # Requires
    ///
    /// Any denial.
    ///
    /// # Ensures
    ///
    /// Returns the refused action unchanged.
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always.
    pub fn action(&self) -> Action {
        self.action
    }
}

impl fmt::Display for Denied {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "not authorized to {}", self.action)
    }
}

impl std::error::Error for Denied {}

/// Convert a denial into iron's `403` error.
///
/// # Requires
///
/// Any denial.
///
/// # Ensures
///
/// The result has status `403` (see [`spec::DENIED_STATUS`]), kind
/// `"forbidden"` (see [`spec::DENIED_KIND`]), and message
/// `not authorized to <action>` (see [`spec::denied_message`]).
///
/// # Panics
///
/// Never.
///
/// # Effects
///
/// None.
///
/// # Termination
///
/// Always.
impl From<Denied> for iron::Error {
    fn from(denied: Denied) -> iron::Error {
        iron::Error::forbidden(denied.to_string())
    }
}

/// Ask a policy, turning a refusal into a [`Denied`].
///
/// The result is deliberately not an `iron::Error`: callers that want to
/// branch on a denial can inspect [`Denied::action`], and a controller can let
/// `?` convert it to a `403` because `From<Denied> for iron::Error` exists.
///
/// # Examples
///
/// ```
/// use iron_policy::{authorize, Action, Policy};
///
/// struct AlwaysNo;
/// # struct Post;
/// impl Policy for AlwaysNo {
///     type Resource = Post;
///     fn authorize(&self, _: Action, _: &Post) -> bool { false }
/// }
///
/// let denied = authorize(&AlwaysNo, Action::Show, &Post).unwrap_err();
/// assert_eq!(denied.action(), Action::Show);
/// ```
///
/// # Requires
///
/// Any policy, action and resource of the policy's type.
///
/// # Ensures
///
/// `Ok(())` when `policy.authorize(action, resource)` is `true`; otherwise
/// `Err(Denied)` whose `action()` is the refused action. The mapping equals
/// [`spec::authorize_result`]. The policy is called exactly once.
///
/// # Panics
///
/// Never itself; a panic in the policy propagates.
///
/// # Effects
///
/// None beyond the policy call.
///
/// # Termination
///
/// Always when the policy terminates.
pub fn authorize<P: Policy>(
    policy: &P,
    action: Action,
    resource: &P::Resource,
) -> Result<(), Denied> {
    if policy.authorize(action, resource) {
        Ok(())
    } else {
        Err(Denied::new(action))
    }
}
