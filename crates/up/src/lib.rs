//! # iron-up
//!
//! Iron core v0: one small tree holds an application declaration, and four
//! forms are exact printings of that tree: UP, Ruby, Python and Rust.
//!
//! A program holds one to three resource units. Each unit declares one model
//! with typed fields, zero to two validation rules (at most one presence and
//! one length), one REST resource, and a controller with `index`, `show`,
//! `create`, `update` and `destroy`, with a guard on `destroy` and an
//! optional guard on `update`. A parser either recovers the exact tree or
//! refuses the source; it never approximates.
//!
//! Supported constructs that are outside the core are refused. Every refusal
//! from every form carries the plain label `Rust-only`.

use sha2::{Digest, Sha256};

pub mod ast;
pub mod compiled;
pub mod demo;
pub mod interp;
pub mod iron;
pub mod line;
pub mod openapi;
pub mod python;
pub mod random;
pub mod ruby;
pub mod rust;
pub mod up;

pub use ast::{
    belongs_to_message, default_validation_message, length_long_message, length_short_message,
    range_long_message, range_short_message, restrict_message, unique_message, validation_message,
    validation_text, Action, ActionKind, BelongsTo, Condition, Controller, DeleteRule, Field,
    FieldType, Literal, Model, ParseError, Program, Resource, Unit, Validation, ValidationRule,
    Value,
};
pub use interp::{Interpreter, Record, Request, Response, ResponseBody};
pub use iron::{emit_iron, emit_routes_block, ROUTES_BEGIN_MARKER, ROUTES_END_MARKER};

/// The four printed forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    Up,
    Ruby,
    Python,
    Rust,
}

impl Language {
    pub const ALL: [Language; 4] = [
        Language::Up,
        Language::Ruby,
        Language::Python,
        Language::Rust,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Language::Up => "UP",
            Language::Ruby => "Ruby",
            Language::Python => "Python",
            Language::Rust => "Rust",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Language::Up => "up",
            Language::Ruby => "rb",
            Language::Python => "py",
            Language::Rust => "rs",
        }
    }

    pub fn parse_name(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "up" => Some(Language::Up),
            "ruby" | "rb" => Some(Language::Ruby),
            "python" | "py" => Some(Language::Python),
            "rust" | "rs" => Some(Language::Rust),
            _ => None,
        }
    }
}

/// Parse one form into the shared tree.
pub fn parse(language: Language, source: &str) -> Result<Program, ParseError> {
    match language {
        Language::Up => up::parse(source),
        Language::Ruby => ruby::parse(source),
        Language::Python => python::parse(source),
        Language::Rust => rust::parse(source),
    }
}

/// Print the shared tree in one form.
pub fn print(program: &Program, language: Language) -> Result<String, ParseError> {
    program.validate()?;
    match language {
        Language::Up => up::print(program),
        Language::Ruby => ruby::print(program),
        Language::Python => python::print(program),
        Language::Rust => rust::print(program),
    }
}

/// Print a source form in another target form.
pub fn translate(from: Language, to: Language, source: &str) -> Result<String, ParseError> {
    let program = parse(from, source)?;
    print(&program, to)
}

/// Print and parse back one form.
pub fn roundtrip(program: &Program, language: Language) -> Result<Program, ParseError> {
    let source = print(program, language)?;
    parse(language, &source)
}

/// The lowercase hex SHA-256 of a text.
pub fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// The 12-hex-character revision of a canonical UP source.
pub fn revision_of(app_up: &str) -> String {
    sha256_hex(app_up)[..12].to_string()
}

/// The revision of a program: the first 12 hex characters of the SHA-256 of
/// its canonical UP printing. Every form prints the same revision, so a sync
/// from a view and a sync from `core/app.up` agree.
pub fn revision(program: &Program) -> Result<String, ParseError> {
    Ok(revision_of(&up::print(program)?))
}

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{format_literal, format_literal_upper_bool};

    #[test]
    fn language_names_and_extensions_are_stable() {
        for language in Language::ALL {
            assert_eq!(Language::parse_name(language.name()), Some(language));
            assert_eq!(Language::parse_name(language.extension()), Some(language));
        }
        assert_eq!(Language::parse_name("unknown"), None);
    }

    #[test]
    fn literal_printing_is_canonical() {
        assert_eq!(format_literal(&Literal::Integer(-5)), "-5");
        assert_eq!(format_literal(&Literal::Bool(true)), "true");
        assert_eq!(
            format_literal(&Literal::String("a\"b".into())),
            "\"a\\\"b\""
        );
        assert_eq!(format_literal_upper_bool(&Literal::Bool(false)), "False");
    }

    #[test]
    fn version_is_the_package_version() {
        assert_eq!(version(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn revision_is_the_first_twelve_hex_of_the_canonical_up_sha256() {
        let program = demo::blog_program();
        let canonical = up::print(&program).unwrap();
        assert_eq!(revision_of(&canonical), sha256_hex(&canonical)[..12]);
        assert_eq!(revision(&program).unwrap(), revision_of(&canonical));
        assert_eq!(revision_of(&canonical).len(), 12);
    }
}
