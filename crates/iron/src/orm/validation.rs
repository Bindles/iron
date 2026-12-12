//! Collected validation failures, Rails' `model.errors`.

use serde_json::{Map as JsonMap, Value as Json};

/// Collected validation failures.
///
/// ```
/// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
    /// let errors = Validation::new();
    /// assert!(errors.is_empty());
    /// ```
    pub fn new() -> Validation {
        Validation::default()
    }

    /// The value must not be empty.
    ///
    /// ```
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
    /// let errors = Validation::new().confirmation("password", "secret", "secre");
    /// assert_eq!(errors.on("password_confirmation"), Some("doesn't match Password"));
    /// ```
    pub fn confirmation(mut self, field: &str, value: &str, confirmation: &str) -> Validation {
        if value != confirmation {
            self.errors.push((
                format!("{field}_confirmation"),
                format!("doesn't match {}", crate::inflect::humanize(field)),
            ));
        }
        self
    }

    /// The value must not be one of `reserved`, Rails' `exclusion`.
    ///
    /// ```
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
    /// let errors = Validation::new().add("title", "is already taken");
    /// assert_eq!(errors.on("title"), Some("is already taken"));
    /// ```
    pub fn add(mut self, field: &str, message: impl Into<String>) -> Validation {
        self.errors.push((field.to_string(), message.into()));
        self
    }

    /// Whether no rule failed.
    ///
    /// ```
    /// # use iron::orm::Validation;
    /// assert!(Validation::new().presence("title", "Hello").is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.errors.is_empty()
    }

    /// How many messages were collected.
    ///
    /// ```
    /// # use iron::orm::Validation;
    /// let errors = Validation::new().presence("title", "").presence("body", "");
    /// assert_eq!(errors.len(), 2);
    /// ```
    pub fn len(&self) -> usize {
        self.errors.len()
    }

    /// Every `(field, message)` pair, in the order the rules ran.
    ///
    /// ```
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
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
    /// # use iron::orm::Validation;
    /// let errors = Validation::new().presence("title", "");
    /// assert_eq!(errors.full_messages(), vec!["Title can't be blank"]);
    /// ```
    pub fn full_messages(&self) -> Vec<String> {
        self.errors
            .iter()
            .map(|(field, message)| format!("{} {message}", crate::inflect::humanize(field)))
            .collect()
    }
}

/// A model's validation rules, callable without naming its concrete type.
///
/// The derive cannot generate this: validation is application policy, not
/// column metadata. A generic tool such as an admin calls it before a save so
/// the rules live in one place, next to the model.
///
/// ```
/// # use iron::orm::{Validate, Validation};
/// struct Post { title: String }
/// impl Validate for Post {
///     fn validate(&self) -> Validation {
///         Validation::new().presence("title", &self.title)
///     }
/// }
/// assert!(Post { title: String::new() }.validate().on("title").is_some());
/// ```
pub trait Validate {
    /// The model's validation result.
    fn validate(&self) -> Validation;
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
}
