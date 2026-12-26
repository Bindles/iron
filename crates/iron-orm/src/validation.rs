//! Collected validation failures, Rails' `model.errors`, validation contexts
//! and the database-backed uniqueness check.

use std::marker::PhantomData;

use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{Query, Where, WhereOp};
use super::{Database, Model};
use crate::{Error, Result};

/// Collected validation failures.
///
/// ```
/// # use iron_orm::Validation;
/// let errors = Validation::new()
///     .presence("title", "Hello")
///     .length_max("title", "Hello", 200);
/// assert!(errors.is_empty());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Validation {
    errors: Vec<(String, String)>,
}

impl Validation {
    /// No errors yet.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new();
    /// assert!(errors.is_empty());
    /// ```
    pub fn new() -> Validation {
        Validation::default()
    }

    /// The value must not be empty.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().presence("title", "  ");
    /// assert_eq!(errors.on("title"), Some("can't be blank"));
    /// ```
    pub fn presence(mut self, field: &str, value: &str) -> Validation {
        if value.trim().is_empty() {
            self.errors
                .push((field.to_string(), "can't be blank".to_string()));
        }
        self
    }

    /// The value must be empty, Rails' `absence: true`.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().absence("discount", "10");
    /// assert_eq!(errors.on("discount"), Some("must be blank"));
    /// ```
    pub fn absence(mut self, field: &str, value: &str) -> Validation {
        if !value.trim().is_empty() {
            self.errors
                .push((field.to_string(), "must be blank".to_string()));
        }
        self
    }

    /// A confirmation box must be ticked, Rails' `acceptance: true`.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().acceptance("terms", false);
    /// assert_eq!(errors.on("terms"), Some("must be accepted"));
    /// ```
    pub fn acceptance(mut self, field: &str, accepted: bool) -> Validation {
        if !accepted {
            self.errors
                .push((field.to_string(), "must be accepted".to_string()));
        }
        self
    }

    /// The value must not exceed `max` characters.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().length_max("title", "abcdef", 3);
    /// assert_eq!(errors.on("title"), Some("is too long (maximum is 3 characters)"));
    /// ```
    pub fn length_max(mut self, field: &str, value: &str, max: usize) -> Validation {
        if value.chars().count() > max {
            self.errors.push((
                field.to_string(),
                format!("is too long (maximum is {max} characters)"),
            ));
        }
        self
    }

    /// The value must be at least `min` characters.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().length_min("title", "ab", 3);
    /// assert_eq!(errors.on("title"), Some("is too short (minimum is 3 characters)"));
    /// ```
    pub fn length_min(mut self, field: &str, value: &str, min: usize) -> Validation {
        if !value.is_empty() && value.chars().count() < min {
            self.errors.push((
                field.to_string(),
                format!("is too short (minimum is {min} characters)"),
            ));
        }
        self
    }

    /// The value must parse as an integer.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().numeric("seats", "many");
    /// assert_eq!(errors.on("seats"), Some("is not a number"));
    /// ```
    pub fn numeric(mut self, field: &str, value: &str) -> Validation {
        if !value.trim().is_empty() && value.trim().parse::<f64>().is_err() {
            self.errors
                .push((field.to_string(), "is not a number".to_string()));
        }
        self
    }

    /// The value must be one of `allowed`.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().inclusion("status", "weird", &["draft", "published"]);
    /// assert_eq!(
    ///     errors.on("status"),
    ///     Some("is not included in the list (draft, published)")
    /// );
    /// ```
    pub fn inclusion(mut self, field: &str, value: &str, allowed: &[&str]) -> Validation {
        if !value.is_empty() && !allowed.contains(&value) {
            self.errors.push((
                field.to_string(),
                format!("is not included in the list ({})", allowed.join(", ")),
            ));
        }
        self
    }

    /// The value must satisfy `valid`, Rails' `format: with:`.
    ///
    /// The rule is a plain closure rather than a regular expression: this
    /// crate has no regex dependency, and a closure keeps the rule at the
    /// call site.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new()
    ///     .format("email", "not-an-address", |email| email.contains('@'));
    /// assert_eq!(errors.on("email"), Some("is invalid"));
    /// ```
    pub fn format(mut self, field: &str, value: &str, valid: impl Fn(&str) -> bool) -> Validation {
        if !value.is_empty() && !valid(value) {
            self.errors
                .push((field.to_string(), "is invalid".to_string()));
        }
        self
    }

    /// The value must be between `min` and `max` characters.
    ///
    /// Rails' `length: { in: 6..=20 }`: the same two messages as
    /// [`Validation::length_min`] and [`Validation::length_max`], including
    /// their rule that an empty value has no length to check.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().length_in("code", "abc", 2, 6);
    /// assert!(errors.is_empty());
    /// ```
    pub fn length_in(self, field: &str, value: &str, min: usize, max: usize) -> Validation {
        self.length_min(field, value, min)
            .length_max(field, value, max)
    }

    /// `validates_confirmation_of`: `{field}_confirmation` must match.
    ///
    /// The message goes on the confirmation key, `password_confirmation`,
    /// which is the input a form renders it next to.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().confirmation("password", "secret", "secre");
    /// assert_eq!(errors.on("password_confirmation"), Some("doesn't match Password"));
    /// ```
    pub fn confirmation(mut self, field: &str, value: &str, confirmation: &str) -> Validation {
        if value != confirmation {
            self.errors.push((
                format!("{field}_confirmation"),
                format!(
                    "doesn't match {}",
                    iron_foundation::inflect::humanize(field)
                ),
            ));
        }
        self
    }

    /// The value must not be one of `reserved`, Rails' `exclusion`.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().exclusion("username", "admin", &["admin", "root"]);
    /// assert_eq!(errors.on("username"), Some("is reserved"));
    /// ```
    pub fn exclusion(mut self, field: &str, value: &str, reserved: &[&str]) -> Validation {
        if reserved.contains(&value) {
            self.errors
                .push((field.to_string(), "is reserved".to_string()));
        }
        self
    }

    /// The value must parse as an integer.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().only_integer("seats", "4.5");
    /// assert_eq!(errors.on("seats"), Some("must be an integer"));
    /// ```
    pub fn only_integer(mut self, field: &str, value: &str) -> Validation {
        if !value.trim().is_empty() && value.trim().parse::<i64>().is_err() {
            self.errors
                .push((field.to_string(), "must be an integer".to_string()));
        }
        self
    }

    /// The value must be greater than `limit`.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().greater_than("seats", "3", 3.0);
    /// assert_eq!(errors.on("seats"), Some("must be greater than 3"));
    /// ```
    pub fn greater_than(self, field: &str, value: &str, limit: f64) -> Validation {
        self.numeric_bound(
            field,
            value,
            limit,
            |number, limit| number > limit,
            "greater than",
        )
    }

    /// The value must be greater than or equal to `limit`.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().greater_than_or_equal_to("seats", "3", 4.0);
    /// assert_eq!(errors.on("seats"), Some("must be greater than or equal to 4"));
    /// ```
    pub fn greater_than_or_equal_to(self, field: &str, value: &str, limit: f64) -> Validation {
        self.numeric_bound(
            field,
            value,
            limit,
            |number, limit| number >= limit,
            "greater than or equal to",
        )
    }

    /// The value must be less than `limit`.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().less_than("seats", "5", 5.0);
    /// assert_eq!(errors.on("seats"), Some("must be less than 5"));
    /// ```
    pub fn less_than(self, field: &str, value: &str, limit: f64) -> Validation {
        self.numeric_bound(
            field,
            value,
            limit,
            |number, limit| number < limit,
            "less than",
        )
    }

    /// The value must be less than or equal to `limit`.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().less_than_or_equal_to("seats", "5", 4.0);
    /// assert_eq!(errors.on("seats"), Some("must be less than or equal to 4"));
    /// ```
    pub fn less_than_or_equal_to(self, field: &str, value: &str, limit: f64) -> Validation {
        self.numeric_bound(
            field,
            value,
            limit,
            |number, limit| number <= limit,
            "less than or equal to",
        )
    }

    /// A numericality bound: an empty value has nothing to compare, a
    /// non-number is `is not a number` (and skips the bound, as Rails does),
    /// and a number is checked against `satisfied` with its message.
    fn numeric_bound(
        mut self,
        field: &str,
        value: &str,
        limit: f64,
        satisfied: impl Fn(f64, f64) -> bool,
        wording: &str,
    ) -> Validation {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return self;
        }
        match trimmed.parse::<f64>() {
            Ok(number) if satisfied(number, limit) => {}
            Ok(_) => self
                .errors
                .push((field.to_string(), format!("must be {wording} {limit}"))),
            Err(_) => self
                .errors
                .push((field.to_string(), "is not a number".to_string())),
        }
        self
    }

    /// Attach a custom message.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().add("title", "is already taken");
    /// assert_eq!(errors.on("title"), Some("is already taken"));
    /// ```
    pub fn add(mut self, field: &str, message: impl Into<String>) -> Validation {
        self.errors.push((field.to_string(), message.into()));
        self
    }

    /// Combine two validation results, keeping every message in order.
    ///
    /// Use this to add a database-backed rule (such as
    /// [`Database::validate_uniqueness`]) to a model's synchronous rules.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new()
    ///     .presence("title", "")
    ///     .merge(Validation::new().add("slug", "has already been taken"));
    /// assert_eq!(errors.len(), 2);
    /// assert_eq!(errors.on("title"), Some("can't be blank"));
    /// assert_eq!(errors.on("slug"), Some("has already been taken"));
    /// ```
    pub fn merge(mut self, other: Validation) -> Validation {
        self.errors.extend(other.errors);
        self
    }

    /// Whether no rule failed.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// assert!(Validation::new().presence("title", "Hello").is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.errors.is_empty()
    }

    /// How many messages were collected.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().presence("title", "").presence("body", "");
    /// assert_eq!(errors.len(), 2);
    /// ```
    pub fn len(&self) -> usize {
        self.errors.len()
    }

    /// Every `(field, message)` pair, in the order the rules ran.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().presence("title", "");
    /// assert_eq!(errors.errors()[0].0, "title");
    /// assert_eq!(errors.errors()[0].1, "can't be blank");
    /// ```
    pub fn errors(&self) -> &[(String, String)] {
        &self.errors
    }

    /// The first message for a field, for inline display in a form.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().presence("title", "");
    /// assert_eq!(errors.on("title"), Some("can't be blank"));
    /// assert_eq!(errors.on("body"), None);
    /// ```
    pub fn on(&self, field: &str) -> Option<&str> {
        self.errors
            .iter()
            .find(|(name, _)| name == field)
            .map(|(_, message)| message.as_str())
    }

    /// Messages as `{"title": ["can't be blank"]}` — what views render.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().presence("title", "");
    /// assert_eq!(errors.to_json()["title"][0], "can't be blank");
    /// ```
    pub fn to_json(&self) -> Json {
        let mut object: JsonMap<String, Json> = JsonMap::new();
        for (field, message) in &self.errors {
            object
                .entry(field.clone())
                .or_insert_with(|| Json::Array(Vec::new()))
                .as_array_mut()
                .expect("entry is an array")
                .push(Json::String(message.clone()));
        }
        Json::Object(object)
    }

    /// Rails' `full_messages`: `["Title can't be blank"]`.
    ///
    /// ```
    /// # use iron_orm::Validation;
    /// let errors = Validation::new().presence("title", "");
    /// assert_eq!(errors.full_messages(), vec!["Title can't be blank"]);
    /// ```
    pub fn full_messages(&self) -> Vec<String> {
        self.errors
            .iter()
            .map(|(field, message)| {
                format!("{} {message}", iron_foundation::inflect::humanize(field))
            })
            .collect()
    }
}

/// Rails' validation context: `on: :create`, `on: :update`, or a named
/// context such as `:publish`.
///
/// `ValidationContext::parse` turns the lower-case names `create` and `update`
/// into the two built-in contexts and everything else into a named context.
///
/// ```
/// # use iron_orm::ValidationContext;
/// assert_eq!(ValidationContext::parse("create"), ValidationContext::Create);
/// assert_eq!(ValidationContext::parse("update"), ValidationContext::Update);
/// assert_eq!(
///     ValidationContext::parse("publish"),
///     ValidationContext::Custom("publish")
/// );
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValidationContext {
    /// Rules declared `on: :create`.
    Create,
    /// Rules declared `on: :update`.
    Update,
    /// A named validation context, such as `:publish`.
    Custom(&'static str),
}

impl ValidationContext {
    /// Build a context from its name: `"create"` and `"update"` are built in,
    /// and any other static name becomes [`ValidationContext::Custom`].
    pub fn parse(name: &'static str) -> ValidationContext {
        match name {
            "create" => ValidationContext::Create,
            "update" => ValidationContext::Update,
            other => ValidationContext::Custom(other),
        }
    }

    /// The context name Rails writes in `on:`.
    pub fn as_str(self) -> &'static str {
        match self {
            ValidationContext::Create => "create",
            ValidationContext::Update => "update",
            ValidationContext::Custom(name) => name,
        }
    }
}

impl std::fmt::Display for ValidationContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A model's validation rules, callable without naming its concrete type.
///
/// The derive cannot generate this: validation is application policy, not
/// column metadata. A generic tool such as an admin calls it before a save so
/// the rules live in one place, next to the model.
///
/// ```
/// # use iron_orm::{Validate, Validation};
/// struct Post { title: String }
/// impl Validate for Post {
///     fn validate(&self) -> Validation {
///         Validation::new().presence("title", &self.title)
///     }
/// }
/// assert!(Post { title: String::new() }.validate().on("title").is_some());
/// ```
///
/// A model with context-dependent rules overrides [`Validate::validate_in`].
/// The default implementation delegates to [`Validate::validate`], so adding a
/// context never changes existing models.
///
/// ```
/// # use iron_orm::{Validate, Validation, ValidationContext};
/// struct User { email: String, password: String }
/// impl Validate for User {
///     fn validate(&self) -> Validation {
///         Validation::new().presence("email", &self.email)
///     }
///
///     fn validate_in(&self, context: ValidationContext) -> Validation {
///         match context {
///             ValidationContext::Create => self.validate().presence("password", &self.password),
///             _ => self.validate(),
///         }
///     }
/// }
/// let user = User { email: "ada@example.com".into(), password: String::new() };
/// assert!(user.validate().is_empty());
/// assert_eq!(user.validate_in(ValidationContext::Create).on("password"), Some("can't be blank"));
/// ```
pub trait Validate {
    /// The model's validation result, with no context.
    fn validate(&self) -> Validation;

    /// The model's validation result for a Rails validation context.
    ///
    /// The default delegates to [`Validate::validate`]. Override it to add
    /// rules for `create`, `update` or a named context.
    fn validate_in(&self, _context: ValidationContext) -> Validation {
        self.validate()
    }

    /// Validate in the built-in `create` context.
    fn validate_create(&self) -> Validation {
        self.validate_in(ValidationContext::Create)
    }

    /// Validate in the built-in `update` context.
    fn validate_update(&self) -> Validation {
        self.validate_in(ValidationContext::Update)
    }
}

/// A database-backed Rails uniqueness check, built by
/// [`Database::validate_uniqueness`].
///
/// The check runs one `SELECT` against the model's table and returns a
/// [`Validation`] with `"has already been taken"` on the field when another
/// row has the same value. Add `.scoped_by(column, value)` to restrict the
/// match to a tenant or any other column, and `.except(id)` when updating the
/// row itself so it does not conflict with its old value. A null value passes,
/// as in Rails (pair uniqueness with a presence rule when the value is
/// required).
#[derive(Debug)]
pub struct Uniqueness<'a, M: Model> {
    db: &'a Database,
    field: String,
    value: Json,
    scopes: Vec<(String, Json)>,
    exclude_id: Option<i64>,
    message: String,
    model: PhantomData<fn() -> M>,
}

impl<'a, M: Model> Uniqueness<'a, M> {
    /// Build a uniqueness check for `field` with `value`.
    pub fn new(db: &'a Database, field: &str, value: impl Into<Json>) -> Uniqueness<'a, M> {
        Uniqueness {
            db,
            field: field.to_string(),
            value: value.into(),
            scopes: Vec::new(),
            exclude_id: None,
            message: "has already been taken".to_string(),
            model: PhantomData,
        }
    }

    /// Require the scoping `column` to equal `value` for a row to conflict.
    ///
    /// Call it more than once to scope by several columns, for example a
    /// tenant column and a parent foreign key.
    pub fn scoped_by(mut self, column: &str, value: impl Into<Json>) -> Uniqueness<'a, M> {
        self.scopes.push((column.to_string(), value.into()));
        self
    }

    /// Ignore the row with this primary key (the record being updated).
    pub fn except(mut self, id: i64) -> Uniqueness<'a, M> {
        self.exclude_id = Some(id);
        self
    }

    /// Ignore the row with this primary key when the record is persisted.
    pub fn except_id(mut self, id: Option<i64>) -> Uniqueness<'a, M> {
        self.exclude_id = id;
        self
    }

    /// Replace the Rails default message `"has already been taken"`.
    pub fn message(mut self, message: impl Into<String>) -> Uniqueness<'a, M> {
        self.message = message.into();
        self
    }

    /// Run the query and return the validation result.
    ///
    /// An unknown field or scope column is a database error, not a silently
    /// ignored condition. A table that does not exist yet has no conflicting
    /// rows, so the result is empty.
    pub async fn validate(self) -> Result<Validation> {
        let table = M::table_name();
        if !M::COLUMNS.contains(&self.field.as_str()) {
            return Err(Error::database(format!(
                "unknown column `{}` for model `{table}`",
                self.field
            )));
        }
        for (column, _) in &self.scopes {
            if !M::COLUMNS.contains(&column.as_str()) {
                return Err(Error::database(format!(
                    "unknown scope column `{column}` for model `{table}`"
                )));
            }
        }
        if self.value.is_null() {
            return Ok(Validation::new());
        }
        if self.db.adapter().schema(&table).await?.is_none() {
            return Ok(Validation::new());
        }

        let mut query = Query::new();
        query.wheres.push(Where::new(
            self.field.clone(),
            WhereOp::Eq,
            self.value.clone(),
        ));
        for (column, value) in &self.scopes {
            let op = if value.is_null() {
                WhereOp::IsNull
            } else {
                WhereOp::Eq
            };
            query
                .wheres
                .push(Where::new(column.clone(), op, value.clone()));
        }
        if let Some(id) = self.exclude_id {
            query
                .wheres
                .push(Where::new("id", WhereOp::NotEq, Json::from(id)));
        }
        let rows = self.db.adapter().select(&table, &query).await?;
        if rows.is_empty() {
            Ok(Validation::new())
        } else {
            Ok(Validation::new().add(&self.field, self.message))
        }
    }
}

impl Database {
    /// Start a Rails uniqueness validation for model `M`.
    ///
    /// ```
    /// # use iron_orm::{Database, Model};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Account { id: Option<i64>, tenant_id: i64, slug: String }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// let mut first = Account { id: None, tenant_id: 1, slug: "hello".into() };
    /// first.save(&db).await?;
    /// let duplicate = db.validate_uniqueness::<Account>("slug", "hello")
    ///     .scoped_by("tenant_id", 1)
    ///     .validate()
    ///     .await?;
    /// assert_eq!(duplicate.on("slug"), Some("has already been taken"));
    /// let other_tenant = db.validate_uniqueness::<Account>("slug", "hello")
    ///     .scoped_by("tenant_id", 2)
    ///     .validate()
    ///     .await?;
    /// assert!(other_tenant.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub fn validate_uniqueness<M: Model>(
        &self,
        field: &str,
        value: impl Into<Json>,
    ) -> Uniqueness<'_, M> {
        Uniqueness::new(self, field, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validations_collect_messages() {
        let validation = Validation::new()
            .presence("title", "  ")
            .length_max("body", "abcdef", 3)
            .inclusion("status", "weird", &["draft", "published"]);
        assert_eq!(validation.len(), 3);
        assert_eq!(validation.on("title"), Some("can't be blank"));
        assert_eq!(
            validation.full_messages(),
            vec![
                "Title can't be blank",
                "Body is too long (maximum is 3 characters)",
                "Status is not included in the list (draft, published)",
            ]
        );
        let json = validation.to_json();
        assert_eq!(json["title"][0], "can't be blank");
    }

    #[test]
    fn format_takes_a_predicate() {
        assert!(Validation::new()
            .format("email", "me@example.com", |email| email.contains('@'))
            .is_empty());
        let invalid = Validation::new().format("email", "nope", |email| email.contains('@'));
        assert_eq!(invalid.on("email"), Some("is invalid"));
        // A blank value has no format to check, like the length rules.
        assert!(Validation::new()
            .format("email", "", |email| email.contains('@'))
            .is_empty());
    }

    #[test]
    fn length_in_uses_the_short_and_long_messages() {
        assert!(Validation::new().length_in("body", "abcd", 2, 6).is_empty());
        assert_eq!(
            Validation::new().length_in("body", "a", 2, 6).on("body"),
            Some("is too short (minimum is 2 characters)")
        );
        assert_eq!(
            Validation::new()
                .length_in("body", "abcdefg", 2, 6)
                .on("body"),
            Some("is too long (maximum is 6 characters)")
        );
    }

    #[test]
    fn confirmation_must_match_and_reports_on_the_confirmation() {
        assert!(Validation::new()
            .confirmation("password", "secret", "secret")
            .is_empty());

        let mismatch = Validation::new().confirmation("password", "secret", "secre");
        assert_eq!(mismatch.len(), 1);
        assert_eq!(
            mismatch.on("password_confirmation"),
            Some("doesn't match Password")
        );
        assert_eq!(
            mismatch.full_messages(),
            vec!["Password confirmation doesn't match Password"]
        );
    }

    #[test]
    fn exclusion_rejects_reserved_values() {
        assert!(Validation::new()
            .exclusion("username", "ada", &["admin", "root"])
            .is_empty());
        assert_eq!(
            Validation::new()
                .exclusion("username", "admin", &["admin", "root"])
                .on("username"),
            Some("is reserved")
        );
    }

    #[test]
    fn numericality_bounds_carry_rails_messages() {
        assert!(Validation::new()
            .only_integer("seats", "4")
            .greater_than("seats", "4", 3.0)
            .greater_than_or_equal_to("seats", "4", 4.0)
            .less_than("seats", "4", 5.0)
            .less_than_or_equal_to("seats", "4", 4.0)
            .is_empty());

        let out_of_range = Validation::new()
            .only_integer("seats", "4.5")
            .greater_than("seats", "3", 3.0)
            .greater_than_or_equal_to("seats", "3", 4.0)
            .less_than("seats", "5", 5.0)
            .less_than_or_equal_to("seats", "5", 4.0);
        assert_eq!(out_of_range.len(), 5);
        assert_eq!(out_of_range.errors()[0].1, "must be an integer");
        assert_eq!(out_of_range.errors()[1].1, "must be greater than 3");
        assert_eq!(
            out_of_range.errors()[2].1,
            "must be greater than or equal to 4"
        );
        assert_eq!(out_of_range.errors()[3].1, "must be less than 5");
        assert_eq!(
            out_of_range.errors()[4].1,
            "must be less than or equal to 4"
        );
        // Several messages for one field accumulate in `to_json`.
        assert_eq!(out_of_range.to_json()["seats"][0], "must be an integer");
        assert_eq!(
            out_of_range.to_json()["seats"][4],
            "must be less than or equal to 4"
        );

        assert_eq!(
            Validation::new()
                .greater_than("seats", "many", 3.0)
                .on("seats"),
            Some("is not a number")
        );
        // An empty value has nothing to compare.
        assert!(Validation::new().greater_than("seats", "", 3.0).is_empty());
    }

    #[test]
    fn empty_validation_passes() {
        let validation = Validation::new().presence("title", "Hello");
        assert!(validation.is_empty());
        assert_eq!(validation.to_json(), serde_json::json!({}));
    }

    #[test]
    fn merge_keeps_every_message_in_order() {
        let merged = Validation::new()
            .presence("title", "")
            .merge(Validation::new().add("slug", "has already been taken"));
        assert_eq!(merged.len(), 2);
        assert_eq!(merged.on("title"), Some("can't be blank"));
        assert_eq!(merged.on("slug"), Some("has already been taken"));
    }

    #[test]
    fn contexts_parse_and_display_by_name() {
        assert_eq!(
            ValidationContext::parse("create"),
            ValidationContext::Create
        );
        assert_eq!(
            ValidationContext::parse("update"),
            ValidationContext::Update
        );
        assert_eq!(
            ValidationContext::parse("publish"),
            ValidationContext::Custom("publish")
        );
        assert_eq!(ValidationContext::Create.to_string(), "create");
        assert_eq!(ValidationContext::Update.as_str(), "update");
        assert_eq!(ValidationContext::Custom("publish").as_str(), "publish");
    }
}
