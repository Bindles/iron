//! Fast preview: run the core tree without compiling a language form.

use crate::ast::{
    not_found_message, validation_message, ActionKind, Literal, ParseError, Program, Value,
};
use crate::line::quote_double;

/// One record's values in the model's field order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub fields: Vec<Value>,
}

impl Record {
    /// Build a record from named values. Every field except `id` must be
    /// present with the right type; `id` is assigned by the interpreter.
    pub fn from_pairs<S: AsRef<str>>(
        program: &Program,
        pairs: &[(S, Value)],
    ) -> Result<Self, String> {
        for (index, (name, _)) in pairs.iter().enumerate() {
            let name = name.as_ref();
            if pairs
                .iter()
                .take(index)
                .any(|(other, _)| other.as_ref() == name)
            {
                return Err(format!("duplicate field `{name}`"));
            }
            if !program.model.fields.iter().any(|field| field.name == name) {
                return Err(format!("unknown field `{name}`"));
            }
            if name == "id" {
                return Err("do not supply `id`; the store assigns it".to_string());
            }
        }
        let mut fields = Vec::with_capacity(program.model.fields.len());
        for field in &program.model.fields {
            if field.name == "id" {
                fields.push(Value::Integer(0));
                continue;
            }
            let Some((_, value)) = pairs.iter().find(|(name, _)| name.as_ref() == field.name)
            else {
                return Err(format!("missing field `{}`", field.name));
            };
            if !value.matches_field(field.ty) {
                return Err(format!(
                    "field `{}` needs a {} value",
                    field.name,
                    field.ty.up_name()
                ));
            }
            fields.push(value.clone());
        }
        Ok(Self { fields })
    }

    /// Canonical one-line printing used for comparison with compiled Rust.
    pub fn canonical(&self, program: &Program) -> String {
        let mut out = String::from("{");
        for (index, (field, value)) in program.model.fields.iter().zip(&self.fields).enumerate() {
            if index > 0 {
                out.push_str(", ");
            }
            out.push_str(&field.name);
            out.push('=');
            match value {
                Value::Integer(number) => out.push_str(&number.to_string()),
                Value::Bool(flag) => out.push_str(&flag.to_string()),
                Value::String(text) => out.push_str(&quote_double(text)),
            }
        }
        out.push('}');
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponseBody {
    Empty,
    Record(Record),
    Records(Vec<Record>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: ResponseBody,
    pub error: Option<String>,
}

impl Response {
    fn record(status: u16, record: Record) -> Self {
        Self {
            status,
            body: ResponseBody::Record(record),
            error: None,
        }
    }

    fn records(status: u16, records: Vec<Record>) -> Self {
        Self {
            status,
            body: ResponseBody::Records(records),
            error: None,
        }
    }

    fn empty(status: u16) -> Self {
        Self {
            status,
            body: ResponseBody::Empty,
            error: None,
        }
    }

    fn error(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            body: ResponseBody::Empty,
            error: Some(message.into()),
        }
    }

    /// Canonical one-line printing used for comparison with compiled Rust.
    pub fn canonical(&self, program: &Program) -> String {
        let mut out = self.status.to_string();
        match &self.body {
            ResponseBody::Empty => {}
            ResponseBody::Record(record) => {
                out.push(' ');
                out.push_str(&record.canonical(program));
            }
            ResponseBody::Records(records) => {
                out.push_str(" [");
                for (index, record) in records.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&record.canonical(program));
                }
                out.push(']');
            }
        }
        if let Some(error) = &self.error {
            out.push_str(" error=");
            out.push_str(&quote_double(error));
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Index,
    Show { id: i64 },
    Create { record: Record },
    Update { id: i64, record: Record },
    Destroy { id: i64 },
}

/// The in-memory preview interpreter.
#[derive(Debug, Clone)]
pub struct Interpreter {
    program: Program,
    records: Vec<Record>,
    next_id: i64,
}

impl Interpreter {
    pub fn new(program: Program) -> Result<Self, ParseError> {
        program.validate()?;
        Ok(Self {
            program,
            records: Vec::new(),
            next_id: 1,
        })
    }

    pub fn program(&self) -> &Program {
        &self.program
    }

    pub fn records(&self) -> &[Record] {
        &self.records
    }

    fn field_index(&self, name: &str) -> Option<usize> {
        self.program
            .model
            .fields
            .iter()
            .position(|field| field.name == name)
    }

    fn record_id(&self, record: &Record) -> i64 {
        self.field_index("id")
            .and_then(|index| match record.fields.get(index) {
                Some(Value::Integer(id)) => Some(*id),
                _ => None,
            })
            .unwrap_or(0)
    }

    fn not_found(&self) -> Response {
        Response::error(404, not_found_message(&self.program.model.name))
    }

    fn validate(&self, record: &Record) -> Result<(), String> {
        let field = &self.program.model.validation.field;
        let Some(index) = self.field_index(field) else {
            return Ok(());
        };
        match record.fields.get(index) {
            Some(Value::String(text)) if text.trim().is_empty() => Err(validation_message(field)),
            _ => Ok(()),
        }
    }

    pub fn handle(&mut self, request: &Request) -> Response {
        match request {
            Request::Index => Response::records(200, self.records.clone()),
            Request::Show { id } => match self
                .records
                .iter()
                .find(|record| self.record_id(record) == *id)
            {
                Some(record) => Response::record(200, record.clone()),
                None => self.not_found(),
            },
            Request::Create { record } => {
                if let Err(message) = self.validate(record) {
                    return Response::error(422, message);
                }
                let mut stored = record.clone();
                let id = self.next_id;
                self.next_id += 1;
                if let Some(index) = self.field_index("id") {
                    stored.fields[index] = Value::Integer(id);
                }
                self.records.push(stored.clone());
                Response::record(201, stored)
            }
            Request::Update { id, record } => {
                let Some(position) = self
                    .records
                    .iter()
                    .position(|record| self.record_id(record) == *id)
                else {
                    return self.not_found();
                };
                let mut stored = record.clone();
                if let Some(index) = self.field_index("id") {
                    stored.fields[index] = Value::Integer(*id);
                }
                if let Err(message) = self.validate(&stored) {
                    return Response::error(422, message);
                }
                self.records[position] = stored.clone();
                Response::record(200, stored)
            }
            Request::Destroy { id } => {
                let Some(position) = self
                    .records
                    .iter()
                    .position(|record| self.record_id(record) == *id)
                else {
                    return self.not_found();
                };
                let condition = self
                    .program
                    .controller
                    .actions
                    .iter()
                    .find_map(|action| match &action.kind {
                        ActionKind::Destroy(condition) => Some(condition),
                        _ => None,
                    })
                    .expect("a validated program has one destroy condition");
                if let Some(field_index) = self.field_index(&condition.field) {
                    if let Some(value) = self.records[position].fields.get(field_index) {
                        if value_matches_literal(value, &condition.value) {
                            return Response::error(
                                condition.reject_status,
                                condition.reject_message.clone(),
                            );
                        }
                    }
                }
                self.records.remove(position);
                Response::empty(204)
            }
        }
    }
}

fn value_matches_literal(value: &Value, literal: &Literal) -> bool {
    match (value, literal) {
        (Value::Integer(left), Literal::Integer(right)) => left == right,
        (Value::String(left), Literal::String(right)) => left == right,
        (Value::Bool(left), Literal::Bool(right)) => left == right,
        _ => false,
    }
}
