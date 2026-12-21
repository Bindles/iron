//! The one tree that holds an Iron core v0 program.
//!
//! Every form (UP, Ruby, Python, Rust) is a printing of this tree. Comments
//! and names live here, so parsing a printed form back gives an equal tree.
//!
//! A program holds one to three units. Each unit is one model, one resource
//! and one controller, each used once and linked by name. A model can declare
//! filters, sort fields, validation rules and one-to-many relations. A
//! controller can opt into HTML responses.

use std::fmt;

/// A parse, validation or refusal error.
///
/// The source line is kept beside the message, not inside it: `Display` stays
/// the same plain refusal text every caller already expects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    message: String,
    line: Option<usize>,
}

impl ParseError {
    /// Every refusal, from every form, starts with the plain label
    /// `Rust-only`. The label is owned here so no parser can drift from it.
    pub fn new(message: impl Into<String>) -> Self {
        let message = message.into();
        let message = if message.starts_with("Rust-only: ") {
            message
        } else {
            format!("Rust-only: {message}")
        };
        Self {
            message,
            line: None,
        }
    }

    /// A construct outside the declared core, with the plain refusal label.
    pub fn rust_only(detail: impl AsRef<str>) -> Self {
        Self::new(format!("{} is outside Iron core v0", detail.as_ref()))
    }

    /// Attach the source line when no line is known yet. Line 0 is ignored.
    pub fn at_line(mut self, line: usize) -> Self {
        if self.line.is_none() && line > 0 {
            self.line = Some(line);
        }
        self
    }

    /// Attach the parser's current line when the error has none.
    pub fn with_line_fallback(self, line: usize) -> Self {
        self.at_line(line)
    }

    /// The one-based source line, when the parser could name it.
    pub fn line(&self) -> Option<usize> {
        self.line
    }

    /// The refusal text without the location.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ParseError {}

/// A complete Iron core v0 program: one to three units, each one model, one
/// resource and one controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub comments: Vec<String>,
    pub units: Vec<Unit>,
}

/// One model with its resource and its controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub model: Model,
    pub resource: Resource,
    pub controller: Controller,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub comments: Vec<String>,
    pub name: String,
    pub fields: Vec<Field>,
    pub validation: Vec<Validation>,
    /// Fields allowed as list filters, in declaration order (`?field=value`).
    pub filters: Vec<String>,
    /// Fields allowed as list sort keys, in declaration order (`?sort=field`).
    pub sorts: Vec<String>,
    /// The parent relation on a child model, with its foreign-key field.
    pub belongs_to: Option<BelongsTo>,
    /// Child model names declared by this parent model.
    pub has_many: Vec<String>,
}

/// One child-to-parent relation. `field` is an integer foreign-key field on
/// the child model; deleting the parent follows `on_delete`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BelongsTo {
    pub model: String,
    pub field: String,
    pub on_delete: DeleteRule,
}

/// What happens to child records when their parent is deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteRule {
    Restrict,
    Cascade,
}

impl DeleteRule {
    pub fn up_name(self) -> &'static str {
        match self {
            DeleteRule::Restrict => "restrict",
            DeleteRule::Cascade => "cascade",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub comments: Vec<String>,
    pub name: String,
    pub ty: FieldType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    Integer,
    String,
    Boolean,
}

impl FieldType {
    pub fn up_name(self) -> &'static str {
        match self {
            FieldType::Integer => "integer",
            FieldType::String => "string",
            FieldType::Boolean => "boolean",
        }
    }

    pub fn ruby_name(self) -> &'static str {
        self.up_name()
    }

    pub fn python_name(self) -> &'static str {
        match self {
            FieldType::Integer => "int",
            FieldType::String => "str",
            FieldType::Boolean => "bool",
        }
    }

    pub fn rust_name(self) -> &'static str {
        match self {
            FieldType::Integer => "i64",
            FieldType::String => "String",
            FieldType::Boolean => "bool",
        }
    }

    pub fn matches_literal(self, literal: &Literal) -> bool {
        matches!(
            (self, literal),
            (FieldType::Integer, Literal::Integer(_))
                | (FieldType::String, Literal::String(_))
                | (FieldType::Boolean, Literal::Bool(_))
        )
    }
}

/// One validation rule on one field. A model lists zero to four rules in the
/// order they run: at most one rule of each kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validation {
    pub field: String,
    pub rule: ValidationRule,
    /// An optional custom message. `None` uses the rule's default message.
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationRule {
    Presence,
    /// The untrimmed Unicode scalar count must be between `min` and `max`.
    Length {
        min: u32,
        max: u32,
    },
    /// The value must not equal any other stored record's value on the field.
    Unique,
    /// An integer must be between `min` and `max`, inclusive.
    Range {
        min: i64,
        max: i64,
    },
}

impl ValidationRule {
    /// The rule name used in concept ids and documentation.
    pub fn name(&self) -> &'static str {
        match self {
            ValidationRule::Presence => "presence",
            ValidationRule::Length { .. } => "length",
            ValidationRule::Unique => "unique",
            ValidationRule::Range { .. } => "range",
        }
    }
}

/// The default message for a validation rule.
pub fn default_validation_message(field: &str, rule: &ValidationRule) -> String {
    match rule {
        ValidationRule::Presence => validation_message(field),
        ValidationRule::Length { min, .. } => length_short_message(field, *min),
        ValidationRule::Unique => unique_message(field),
        ValidationRule::Range { min, .. } => range_short_message(field, *min),
    }
}

/// The message a rule answers with: its custom message or the default.
pub fn validation_text(validation: &Validation) -> String {
    validation
        .message
        .clone()
        .unwrap_or_else(|| default_validation_message(&validation.field, &validation.rule))
}

impl Validation {
    /// The message this rule answers with.
    pub fn text(&self) -> String {
        validation_text(self)
    }
}

/// A REST resource route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    pub comments: Vec<String>,
    pub segment: String,
    pub controller: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Controller {
    pub comments: Vec<String>,
    pub name: String,
    pub model: String,
    pub actions: Vec<Action>,
    /// True when the controller answers HTML pages and form redirects to a
    /// client that sends `Accept: text/html`. JSON stays the default.
    pub html: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub comments: Vec<String>,
    pub kind: ActionKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionKind {
    Index,
    Show,
    Create,
    /// `update` with an optional guard. The guard checks the stored record
    /// after the record is found and the body is parsed, before validation
    /// and the write.
    Update(Option<Condition>),
    Destroy(Condition),
}

impl ActionKind {
    pub fn name(&self) -> &'static str {
        match self {
            ActionKind::Index => "index",
            ActionKind::Show => "show",
            ActionKind::Create => "create",
            ActionKind::Update(_) => "update",
            ActionKind::Destroy(_) => "destroy",
        }
    }
}

/// One simple guard condition: if the stored field equals the value, reject
/// with this status and message instead of updating or deleting the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    pub field: String,
    pub value: Literal,
    pub reject_status: u16,
    pub reject_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Literal {
    Integer(i64),
    String(String),
    Bool(bool),
}

impl Literal {
    pub fn to_value(&self) -> Value {
        match self {
            Literal::Integer(value) => Value::Integer(*value),
            Literal::String(value) => Value::String(value.clone()),
            Literal::Bool(value) => Value::Bool(*value),
        }
    }
}

/// A runtime value, in the same type set as [`FieldType`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Integer(i64),
    String(String),
    Bool(bool),
}

impl Value {
    pub fn matches_field(&self, ty: FieldType) -> bool {
        matches!(
            (ty, self),
            (FieldType::Integer, Value::Integer(_))
                | (FieldType::String, Value::String(_))
                | (FieldType::Boolean, Value::Bool(_))
        )
    }
}

const RESERVED: &[&str] = &[
    // Shared and Rust keywords.
    "as",
    "async",
    "await",
    "break",
    "const",
    "continue",
    "crate",
    "dyn",
    "else",
    "enum",
    "extern",
    "false",
    "fn",
    "for",
    "if",
    "impl",
    "in",
    "let",
    "loop",
    "match",
    "mod",
    "move",
    "mut",
    "pub",
    "ref",
    "return",
    "self",
    "Self",
    "static",
    "struct",
    "super",
    "trait",
    "true",
    "type",
    "unsafe",
    "use",
    "where",
    "while",
    "abstract",
    "become",
    "box",
    "do",
    "final",
    "macro",
    "override",
    "priv",
    "try",
    "typeof",
    "unsized",
    "virtual",
    "yield",
    "gen",
    // Ruby keywords and special names.
    "BEGIN",
    "END",
    "alias",
    "and",
    "begin",
    "case",
    "class",
    "def",
    "elsif",
    "end",
    "ensure",
    "module",
    "next",
    "nil",
    "not",
    "or",
    "redo",
    "rescue",
    "retry",
    "then",
    "undef",
    "unless",
    "until",
    "when",
    "__FILE__",
    "__LINE__",
    // Python keywords and soft keywords.
    "assert",
    "del",
    "elif",
    "except",
    "finally",
    "from",
    "global",
    "import",
    "is",
    "lambda",
    "None",
    "nonlocal",
    "pass",
    "raise",
    "with",
    // Fixed names in generated support code, including the names the Iron
    // emitter uses (`Store`, the serde JSON `Value`, the framework prelude
    // types and the standard synchronisation types).
    "RuntimeError",
    "CoreError",
    "Store",
    "Value",
    "Response",
    "Status",
    "Context",
    "Mutex",
    "MutexGuard",
    "OnceLock",
    "Vec",
    "String",
    "Option",
    "Result",
    "Ok",
    "Err",
    "Some",
    "None",
    "validate",
];

pub fn is_reserved(name: &str) -> bool {
    RESERVED.contains(&name)
}

pub fn is_snake_case(name: &str) -> bool {
    if name.is_empty() || !name.as_bytes()[0].is_ascii_lowercase() {
        return false;
    }
    if name.ends_with('_') || name.contains("__") {
        return false;
    }
    name.chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

pub fn is_pascal_case(name: &str) -> bool {
    if name.is_empty() || !name.as_bytes()[0].is_ascii_uppercase() {
        return false;
    }
    name.chars().all(|ch| ch.is_ascii_alphanumeric())
}

pub fn to_snake_case(name: &str) -> String {
    let mut out = String::new();
    let mut previous_was_lower_or_digit = false;
    for ch in name.chars() {
        if ch.is_ascii_uppercase() {
            if previous_was_lower_or_digit {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            previous_was_lower_or_digit = false;
        } else {
            out.push(ch);
            previous_was_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        }
    }
    out
}

pub fn humanize_field(name: &str) -> String {
    let mut words = name.split('_').filter(|word| !word.is_empty());
    let Some(first) = words.next() else {
        return String::new();
    };
    let mut out = String::new();
    let mut chars = first.chars();
    if let Some(ch) = chars.next() {
        out.extend(ch.to_uppercase());
        out.push_str(chars.as_str());
    }
    for word in words {
        out.push(' ');
        out.push_str(word);
    }
    out
}

pub fn validation_message(field: &str) -> String {
    format!("{} can't be blank", humanize_field(field))
}

pub fn length_short_message(field: &str, min: u32) -> String {
    format!(
        "{} is too short (minimum is {min} characters)",
        humanize_field(field)
    )
}

pub fn length_long_message(field: &str, max: u32) -> String {
    format!(
        "{} is too long (maximum is {max} characters)",
        humanize_field(field)
    )
}

pub fn unique_message(field: &str) -> String {
    format!("{} has already been taken", humanize_field(field))
}

pub fn range_short_message(field: &str, min: i64) -> String {
    format!("{} is too small (minimum is {min})", humanize_field(field))
}

pub fn range_long_message(field: &str, max: i64) -> String {
    format!("{} is too large (maximum is {max})", humanize_field(field))
}

pub fn belongs_to_message(parent: &str) -> String {
    format!("{parent} must exist")
}

pub fn restrict_message(parent: &str, child: &str) -> String {
    format!("Cannot delete {parent} while {child} records reference it")
}

pub fn validate_message_text(message: &str, place: &str) -> Result<(), ParseError> {
    if message.is_empty()
        || message
            .chars()
            .any(|ch| ch == '\n' || ch == '\r' || ch.is_control())
    {
        return Err(ParseError::new(format!(
            "Iron core v0: {place} message must be one non-empty printable line"
        )));
    }
    Ok(())
}

pub fn not_found_message(model: &str) -> String {
    format!("{model} not found")
}

pub fn format_literal(literal: &Literal) -> String {
    match literal {
        Literal::Integer(value) => value.to_string(),
        Literal::String(value) => crate::line::quote_double(value),
        Literal::Bool(value) => value.to_string(),
    }
}

pub fn format_literal_upper_bool(literal: &Literal) -> String {
    match literal {
        Literal::Integer(value) => value.to_string(),
        Literal::String(value) => crate::line::quote_double(value),
        Literal::Bool(true) => "True".to_string(),
        Literal::Bool(false) => "False".to_string(),
    }
}

fn validate_comments(comments: &[String], place: &str) -> Result<(), ParseError> {
    for comment in comments {
        if comment.contains('\n') || comment.contains('\r') {
            return Err(ParseError::new(format!(
                "Iron core v0: {place} comment must be a single line"
            )));
        }
        if comment.ends_with(char::is_whitespace) {
            return Err(ParseError::new(format!(
                "Iron core v0: {place} comment must not end with whitespace"
            )));
        }
    }
    Ok(())
}

fn validate_name(name: &str, pascal: bool, place: &str) -> Result<(), ParseError> {
    let valid = if pascal {
        is_pascal_case(name)
    } else {
        is_snake_case(name)
    };
    if !valid {
        return Err(ParseError::new(format!(
            "Iron core v0: {place} `{name}` is not a supported {} name",
            if pascal { "PascalCase" } else { "snake_case" }
        )));
    }
    if is_reserved(name) {
        return Err(ParseError::new(format!(
            "Iron core v0: {place} `{name}` is a reserved word in a supported language"
        )));
    }
    Ok(())
}

fn validate_condition(
    condition: &Condition,
    action: &str,
    model: &Model,
) -> Result<(), ParseError> {
    if condition.field == "id" {
        return Err(ParseError::new(format!(
            "Iron core v0: the {action} condition must test a data field, not `id`"
        )));
    }
    let Some(condition_field) = model.field(&condition.field) else {
        return Err(ParseError::new(format!(
            "Iron core v0: {action} condition names field `{}`, which the model does not declare",
            condition.field
        )));
    };
    if !condition_field.ty.matches_literal(&condition.value) {
        return Err(ParseError::new(format!(
            "Iron core v0: {action} condition value does not match field `{}` ({})",
            condition_field.name,
            condition_field.ty.up_name()
        )));
    }
    if !(400..=599).contains(&condition.reject_status) {
        return Err(ParseError::new(format!(
            "Iron core v0: {action} reject status must be an error status from 400 to 599"
        )));
    }
    if condition.reject_message.is_empty()
        || condition
            .reject_message
            .chars()
            .any(|ch| ch == '\n' || ch == '\r' || ch.is_control())
    {
        return Err(ParseError::new(format!(
            "Iron core v0: {action} reject message must be one non-empty printable line"
        )));
    }
    Ok(())
}

impl Program {
    pub fn validate(&self) -> Result<(), ParseError> {
        validate_comments(&self.comments, "program")?;
        if self.units.is_empty() {
            return Err(ParseError::new(
                "Iron core v0: the program needs at least one resource unit",
            ));
        }
        if self.units.len() > 3 {
            return Err(ParseError::new(
                "Iron core v0: the program supports at most three resource units",
            ));
        }

        let mut model_names: Vec<&str> = Vec::new();
        let mut controller_names: Vec<&str> = Vec::new();
        let mut segments: Vec<&str> = Vec::new();
        let mut model_helpers: Vec<String> = Vec::new();
        let mut controller_helpers: Vec<String> = Vec::new();
        for unit in &self.units {
            let model = &unit.model;
            let resource = &unit.resource;
            let controller = &unit.controller;

            validate_comments(&model.comments, "model")?;
            validate_comments(&resource.comments, "resource")?;
            validate_comments(&controller.comments, "controller")?;

            validate_name(&model.name, true, "model name")?;
            validate_name(&controller.name, true, "controller name")?;
            validate_name(&resource.segment, false, "resource segment")?;

            if model_names.contains(&model.name.as_str()) {
                return Err(ParseError::new(format!(
                    "Iron core v0: model `{}` is declared twice",
                    model.name
                )));
            }
            if controller_names.contains(&controller.name.as_str()) {
                return Err(ParseError::new(format!(
                    "Iron core v0: controller `{}` is declared twice",
                    controller.name
                )));
            }
            if segments.contains(&resource.segment.as_str()) {
                return Err(ParseError::new(format!(
                    "Iron core v0: resource segment `{}` is declared twice",
                    resource.segment
                )));
            }
            let model_helper = to_snake_case(&model.name);
            if model_helpers.contains(&model_helper) {
                return Err(ParseError::new(format!(
                    "Iron core v0: model `{}` shares its snake_case name `{model_helper}` with another model",
                    model.name
                )));
            }
            let controller_helper = to_snake_case(&controller.name);
            if controller_helpers.contains(&controller_helper) {
                return Err(ParseError::new(format!(
                    "Iron core v0: controller `{}` shares its snake_case name `{controller_helper}` with another controller",
                    controller.name
                )));
            }
            model_helpers.push(model_helper);
            controller_helpers.push(controller_helper);
            model_names.push(&model.name);
            controller_names.push(&controller.name);
            segments.push(&resource.segment);

            if controller.model != model.name {
                return Err(ParseError::new(format!(
                    "Iron core v0: controller `{}` names model `{}`, but the model is `{}`",
                    controller.name, controller.model, model.name
                )));
            }
            if resource.controller != controller.name {
                return Err(ParseError::new(format!(
                    "Iron core v0: resource `{}` names controller `{}`, but the controller is `{}`",
                    resource.segment, resource.controller, controller.name
                )));
            }
            if model.name == controller.name {
                return Err(ParseError::new(
                    "Iron core v0: model and controller names must differ",
                ));
            }

            if model.fields.is_empty() {
                return Err(ParseError::new(
                    "Iron core v0: the model needs at least one field",
                ));
            }
            for field in &model.fields {
                validate_comments(&field.comments, "field")?;
                validate_name(&field.name, false, "field name")?;
            }
            let mut seen: Vec<&str> = Vec::new();
            for field in &model.fields {
                if seen.contains(&field.name.as_str()) {
                    return Err(ParseError::new(format!(
                        "Iron core v0: field `{}` is declared twice",
                        field.name
                    )));
                }
                seen.push(field.name.as_str());
            }
            let Some(id) = model.fields.iter().find(|field| field.name == "id") else {
                return Err(ParseError::new(
                    "Iron core v0: the model needs an `id: integer` field",
                ));
            };
            if id.ty != FieldType::Integer {
                return Err(ParseError::new(
                    "Iron core v0: the `id` field must have type `integer`",
                ));
            }

            if model.validation.len() > 4 {
                return Err(ParseError::new(
                    "Iron core v0: the model has more than four validation rules",
                ));
            }
            let mut saw_presence = false;
            let mut saw_length = false;
            let mut saw_unique = false;
            let mut saw_range = false;
            for validation in &model.validation {
                match validation.rule {
                    ValidationRule::Presence => {
                        if saw_presence {
                            return Err(ParseError::new(
                                "Iron core v0: the model declares two `presence` validation rules",
                            ));
                        }
                        saw_presence = true;
                    }
                    ValidationRule::Length { min, max } => {
                        if saw_length {
                            return Err(ParseError::new(
                                "Iron core v0: the model declares two `length` validation rules",
                            ));
                        }
                        saw_length = true;
                        if min < 1 {
                            return Err(ParseError::new(
                                "Iron core v0: a length rule needs a minimum of at least 1",
                            ));
                        }
                        if max < min {
                            return Err(ParseError::new(
                                "Iron core v0: a length rule needs a maximum of at least the minimum",
                            ));
                        }
                    }
                    ValidationRule::Unique => {
                        if saw_unique {
                            return Err(ParseError::new(
                                "Iron core v0: the model declares two `unique` validation rules",
                            ));
                        }
                        saw_unique = true;
                    }
                    ValidationRule::Range { min, max } => {
                        if saw_range {
                            return Err(ParseError::new(
                                "Iron core v0: the model declares two `range` validation rules",
                            ));
                        }
                        saw_range = true;
                        if max < min {
                            return Err(ParseError::new(
                                "Iron core v0: a range rule needs a maximum of at least the minimum",
                            ));
                        }
                    }
                }
                if let Some(message) = &validation.message {
                    validate_message_text(
                        message,
                        &format!("{} validation", validation.rule.name()),
                    )?;
                }
                let Some(validated) = model.field(&validation.field) else {
                    return Err(ParseError::new(format!(
                        "Iron core v0: validation names field `{}`, which the model does not declare",
                        validation.field
                    )));
                };
                if validated.name == "id" {
                    return Err(ParseError::new(format!(
                        "Iron core v0: {} validation must name a data field, not `id`",
                        validation.rule.name()
                    )));
                }
                let ok = match validation.rule {
                    ValidationRule::Presence | ValidationRule::Length { .. } => {
                        validated.ty == FieldType::String
                    }
                    ValidationRule::Unique => {
                        matches!(validated.ty, FieldType::String | FieldType::Integer)
                    }
                    ValidationRule::Range { .. } => validated.ty == FieldType::Integer,
                };
                if !ok {
                    let needs = match validation.rule {
                        ValidationRule::Presence | ValidationRule::Length { .. } => {
                            "a string field"
                        }
                        ValidationRule::Unique => "a string or integer field",
                        ValidationRule::Range { .. } => "an integer field",
                    };
                    return Err(ParseError::new(format!(
                        "Iron core v0: {} validation needs {needs}, but `{}` is {}",
                        validation.rule.name(),
                        validated.name,
                        validated.ty.up_name()
                    )));
                }
            }

            let mut seen_filters: Vec<&str> = Vec::new();
            for filter in &model.filters {
                if seen_filters.contains(&filter.as_str()) {
                    return Err(ParseError::new(format!(
                        "Iron core v0: filter `{filter}` is declared twice"
                    )));
                }
                if model.field(filter).is_none() {
                    return Err(ParseError::new(format!(
                        "Iron core v0: filter names field `{filter}`, which the model does not declare"
                    )));
                }
                seen_filters.push(filter);
            }
            let mut seen_sorts: Vec<&str> = Vec::new();
            for sort in &model.sorts {
                if seen_sorts.contains(&sort.as_str()) {
                    return Err(ParseError::new(format!(
                        "Iron core v0: sort `{sort}` is declared twice"
                    )));
                }
                if model.field(sort).is_none() {
                    return Err(ParseError::new(format!(
                        "Iron core v0: sort names field `{sort}`, which the model does not declare"
                    )));
                }
                seen_sorts.push(sort);
            }
            let mut seen_children: Vec<&str> = Vec::new();
            for child in &model.has_many {
                if child == &model.name {
                    return Err(ParseError::new(
                        "Iron core v0: a model cannot declare `has_many` on itself",
                    ));
                }
                if seen_children.contains(&child.as_str()) {
                    return Err(ParseError::new(format!(
                        "Iron core v0: has_many `{child}` is declared twice"
                    )));
                }
                seen_children.push(child);
            }
            if let Some(relation) = &model.belongs_to {
                if relation.model == model.name {
                    return Err(ParseError::new(
                        "Iron core v0: a model cannot declare `belongs_to` on itself",
                    ));
                }
            }

            for action in &controller.actions {
                validate_comments(&action.comments, "action")?;
            }
            let mut action_names = Vec::new();
            for action in &controller.actions {
                let name = action.kind.name();
                if action_names.contains(&name) {
                    return Err(ParseError::new(format!(
                        "Iron core v0: action `{name}` is declared twice"
                    )));
                }
                action_names.push(name);
            }
            for required in ["index", "show", "create", "update", "destroy"] {
                if !action_names.contains(&required) {
                    return Err(ParseError::new(format!(
                        "Iron core v0: the controller needs the `{required}` action"
                    )));
                }
            }
            if action_names.len() != 5 {
                return Err(ParseError::new(
                    "Iron core v0: the controller supports exactly index, show, create, update and destroy",
                ));
            }

            for action in &controller.actions {
                match &action.kind {
                    ActionKind::Update(Some(condition)) => {
                        validate_condition(condition, "update", model)?;
                    }
                    ActionKind::Destroy(condition) => {
                        validate_condition(condition, "destroy", model)?;
                    }
                    _ => {}
                }
            }
        }

        // Relations are checked after every unit is known, so declaration
        // order does not matter.
        for unit in &self.units {
            let model = &unit.model;
            if let Some(relation) = &model.belongs_to {
                let Some(parent) = self.model_named(&relation.model) else {
                    return Err(ParseError::new(format!(
                        "Iron core v0: belongs_to names model `{}`, which the program does not declare",
                        relation.model
                    )));
                };
                let Some(field) = model.field(&relation.field) else {
                    return Err(ParseError::new(format!(
                        "Iron core v0: belongs_to field `{}` is not declared on model `{}`",
                        relation.field, model.name
                    )));
                };
                if field.name == "id" || field.ty != FieldType::Integer {
                    return Err(ParseError::new(format!(
                        "Iron core v0: belongs_to field `{}` must be an integer data field",
                        relation.field
                    )));
                }
                if !parent.has_many.contains(&model.name) {
                    return Err(ParseError::new(format!(
                        "Iron core v0: model `{}` declares belongs_to `{}` but `{}` has no `has_many {}`",
                        model.name, relation.model, relation.model, model.name
                    )));
                }
            }
            for child in &model.has_many {
                let Some(child_model) = self.model_named(child) else {
                    return Err(ParseError::new(format!(
                        "Iron core v0: has_many names model `{child}`, which the program does not declare"
                    )));
                };
                let Some(relation) = &child_model.belongs_to else {
                    return Err(ParseError::new(format!(
                        "Iron core v0: has_many `{child}` needs `belongs_to {}` on model `{child}`",
                        model.name
                    )));
                };
                if relation.model != model.name {
                    return Err(ParseError::new(format!(
                        "Iron core v0: has_many `{child}` on `{}` does not match `belongs_to {}` on `{child}`",
                        model.name, relation.model
                    )));
                }
            }
        }
        for unit in &self.units {
            let mut current = &unit.model;
            let mut seen: Vec<&str> = Vec::new();
            while let Some(relation) = &current.belongs_to {
                if seen.contains(&current.name.as_str()) {
                    return Err(ParseError::new(
                        "Iron core v0: belongs_to relations form a cycle",
                    ));
                }
                seen.push(&current.name);
                let Some(parent) = self.model_named(&relation.model) else {
                    break;
                };
                current = parent;
            }
        }
        Ok(())
    }

    /// The first unit, for single-resource programs.
    pub fn unit(&self) -> &Unit {
        &self.units[0]
    }

    /// The unit whose resource segment is `segment`.
    pub fn unit_for(&self, segment: &str) -> Option<&Unit> {
        self.units
            .iter()
            .find(|unit| unit.resource.segment == segment)
    }

    /// The model named `name`, when the program declares it.
    pub fn model_named(&self, name: &str) -> Option<&Model> {
        self.units
            .iter()
            .map(|unit| &unit.model)
            .find(|model| model.name == name)
    }

    /// The unit for a model name.
    pub fn unit_for_model(&self, name: &str) -> Option<&Unit> {
        self.units.iter().find(|unit| unit.model.name == name)
    }

    /// The first unit's model.
    pub fn model(&self) -> &Model {
        &self.units[0].model
    }

    /// The first unit's controller.
    pub fn controller(&self) -> &Controller {
        &self.units[0].controller
    }

    /// The first unit's resource.
    pub fn resource(&self) -> &Resource {
        &self.units[0].resource
    }

    /// A field on the first unit's model.
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.model().field(name)
    }
}

impl Unit {
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.model.field(name)
    }

    /// The destroy guard condition. A validated unit always has one.
    pub fn destroy_condition(&self) -> &Condition {
        self.controller
            .actions
            .iter()
            .find_map(|action| match &action.kind {
                ActionKind::Destroy(condition) => Some(condition),
                _ => None,
            })
            .expect("a validated unit has one destroy condition")
    }

    /// The optional update guard condition.
    pub fn update_condition(&self) -> Option<&Condition> {
        self.controller
            .actions
            .iter()
            .find_map(|action| match &action.kind {
                ActionKind::Update(condition) => condition.as_ref(),
                _ => None,
            })
    }
}

impl Model {
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|field| field.name == name)
    }
}
