//! The one tree that holds an Iron core v0 program.
//!
//! Every form (UP, Ruby, Python, Rust) is a printing of this tree. Comments
//! and names live here, so parsing a printed form back gives an equal tree.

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

/// A complete Iron core v0 program: one model, one resource, one controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub comments: Vec<String>,
    pub model: Model,
    pub resource: Resource,
    pub controller: Controller,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub comments: Vec<String>,
    pub name: String,
    pub fields: Vec<Field>,
    pub validation: Validation,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validation {
    pub field: String,
    pub rule: ValidationRule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationRule {
    Presence,
}

/// The one REST resource route in v0.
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
    Update,
    Destroy(DestroyCondition),
}

impl ActionKind {
    pub fn name(&self) -> &'static str {
        match self {
            ActionKind::Index => "index",
            ActionKind::Show => "show",
            ActionKind::Create => "create",
            ActionKind::Update => "update",
            ActionKind::Destroy(_) => "destroy",
        }
    }
}

/// One simple condition in `destroy`: if the field equals the value, reject
/// with this status and message instead of deleting the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DestroyCondition {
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
    "case",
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

impl Program {
    pub fn validate(&self) -> Result<(), ParseError> {
        validate_comments(&self.comments, "program")?;
        validate_comments(&self.model.comments, "model")?;
        validate_comments(&self.resource.comments, "resource")?;
        validate_comments(&self.controller.comments, "controller")?;

        validate_name(&self.model.name, true, "model name")?;
        validate_name(&self.controller.name, true, "controller name")?;
        validate_name(&self.resource.segment, false, "resource segment")?;

        if self.controller.model != self.model.name {
            return Err(ParseError::new(format!(
                "Iron core v0: controller `{}` names model `{}`, but the model is `{}`",
                self.controller.name, self.controller.model, self.model.name
            )));
        }
        if self.resource.controller != self.controller.name {
            return Err(ParseError::new(format!(
                "Iron core v0: resource `{}` names controller `{}`, but the controller is `{}`",
                self.resource.segment, self.resource.controller, self.controller.name
            )));
        }
        if self.model.name == self.controller.name {
            return Err(ParseError::new(
                "Iron core v0: model and controller names must differ",
            ));
        }

        if self.model.fields.is_empty() {
            return Err(ParseError::new(
                "Iron core v0: the model needs at least one field",
            ));
        }
        for field in &self.model.fields {
            validate_comments(&field.comments, "field")?;
            validate_name(&field.name, false, "field name")?;
        }
        let mut seen: Vec<&str> = Vec::new();
        for field in &self.model.fields {
            if seen.contains(&field.name.as_str()) {
                return Err(ParseError::new(format!(
                    "Iron core v0: field `{}` is declared twice",
                    field.name
                )));
            }
            seen.push(field.name.as_str());
        }
        let Some(id) = self.model.fields.iter().find(|field| field.name == "id") else {
            return Err(ParseError::new(
                "Iron core v0: the model needs an `id: integer` field",
            ));
        };
        if id.ty != FieldType::Integer {
            return Err(ParseError::new(
                "Iron core v0: the `id` field must have type `integer`",
            ));
        }

        if self.model.validation.rule != ValidationRule::Presence {
            return Err(ParseError::new(
                "Iron core v0: only the presence validation rule is supported",
            ));
        }
        let Some(validated) = self.model.field(&self.model.validation.field) else {
            return Err(ParseError::new(format!(
                "Iron core v0: validation names field `{}`, which the model does not declare",
                self.model.validation.field
            )));
        };
        if validated.ty != FieldType::String {
            return Err(ParseError::new(format!(
                "Iron core v0: presence validation needs a string field, but `{}` is {}",
                validated.name,
                validated.ty.up_name()
            )));
        }

        for action in &self.controller.actions {
            validate_comments(&action.comments, "action")?;
        }
        let mut action_names = Vec::new();
        for action in &self.controller.actions {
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

        let destroy = self
            .controller
            .actions
            .iter()
            .find_map(|action| match &action.kind {
                ActionKind::Destroy(condition) => Some(condition),
                _ => None,
            })
            .expect("validated five actions include destroy");
        if destroy.field == "id" {
            return Err(ParseError::new(
                "Iron core v0: the destroy condition must test a data field, not `id`",
            ));
        }
        let Some(condition_field) = self.model.field(&destroy.field) else {
            return Err(ParseError::new(format!(
                "Iron core v0: destroy condition names field `{}`, which the model does not declare",
                destroy.field
            )));
        };
        if !condition_field.ty.matches_literal(&destroy.value) {
            return Err(ParseError::new(format!(
                "Iron core v0: destroy condition value does not match field `{}` ({})",
                condition_field.name,
                condition_field.ty.up_name()
            )));
        }
        if !(400..=599).contains(&destroy.reject_status) {
            return Err(ParseError::new(
                "Iron core v0: destroy reject status must be an error status from 400 to 599",
            ));
        }
        if destroy.reject_message.is_empty()
            || destroy
                .reject_message
                .chars()
                .any(|ch| ch == '\n' || ch == '\r' || ch.is_control())
        {
            return Err(ParseError::new(
                "Iron core v0: destroy reject message must be one non-empty printable line",
            ));
        }
        Ok(())
    }

    pub fn field(&self, name: &str) -> Option<&Field> {
        self.model.fields.iter().find(|field| field.name == name)
    }
}

impl Model {
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|field| field.name == name)
    }
}
