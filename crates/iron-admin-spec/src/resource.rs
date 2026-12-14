//! The resource trait: one implementation per model.

use crate::field::Field;

/// One model's admin resource.
///
/// The trait has no Iron types, so the core can compile without the `iron`
/// crate. The Iron adapter adds the controller that reads these declarations.
///
/// ```
/// use iron_admin::AdminResource;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Default, Serialize, Deserialize, iron_orm::Model)]
/// #[model(crate = "iron_orm")]
/// struct Post {
///     id: Option<i64>,
///     title: String,
/// }
///
/// impl iron_orm::Validate for Post {
///     fn validate(&self) -> iron_orm::Validation {
///         iron_orm::Validation::new()
///     }
/// }
///
/// struct PostsAdmin;
///
/// impl AdminResource for PostsAdmin {
///     type Model = Post;
///
///     fn resource_name() -> &'static str {
///         "posts"
///     }
/// }
///
/// assert_eq!(PostsAdmin::label(), "Posts");
/// ```
pub trait AdminResource: Send + Sync + 'static {
    /// The model this resource manages.
    ///
    /// `Validate` is required because create and update run the model's own
    /// validation before writing. `Default` builds the empty form.
    type Model: iron_orm::Model + iron_orm::Validate + Default + Send + Sync + 'static;

    /// The resource's path segment and form namespace, such as `posts`.
    fn resource_name() -> &'static str;

    /// The heading and navigation label. Defaults to the titleized resource
    /// name.
    fn label() -> String {
        iron_foundation::inflect::titleize(Self::resource_name())
    }

    /// Overrides for the model's fields. Left empty, every column in
    /// `M::FIELDS` is shown with its default widget.
    fn fields() -> Vec<Field> {
        Vec::new()
    }

    /// The columns the index's `q` searches. Left empty, the index has no
    /// search box.
    fn search_fields() -> Vec<&'static str> {
        Vec::new()
    }

    /// How many rows one index page holds.
    fn per_page() -> u32 {
        25
    }
}
