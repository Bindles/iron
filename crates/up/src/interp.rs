//! Fast preview: run the core tree without compiling a language form.

use crate::ast::{
    length_long_message, length_short_message, not_found_message, validation_message, Condition,
    Literal, Model, ParseError, Program, Unit, Value,
};
use crate::line::quote_double;

/// One record's values in the model's field order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub fields: Vec<Value>,
}

impl Record {
    /// Build a record for `segment` from named values. Every field except
    /// `id` must be present with the right type; `id` is assigned by the store.
    pub fn from_pairs<S: AsRef<str>>(
        program: &Program,
        segment: &str,
        pairs: &[(S, Value)],
    ) -> Result<Self, String> {
        let unit = program
            .unit_for(segment)
            .ok_or_else(|| format!("unknown resource `{segment}`"))?;
        let model = &unit.model;
        for (index, (name, _)) in pairs.iter().enumerate() {
            let name = name.as_ref();
            if pairs
                .iter()
                .take(index)
                .any(|(other, _)| other.as_ref() == name)
            {
                return Err(format!("duplicate field `{name}`"));
            }
            if !model.fields.iter().any(|field| field.name == name) {
                return Err(format!("unknown field `{name}`"));
            }
            if name == "id" {
                return Err("do not supply `id`; the store assigns it".to_string());
            }
        }
        let mut fields = Vec::with_capacity(model.fields.len());
        for field in &model.fields {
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
    pub fn canonical(&self, model: &Model) -> String {
        let mut out = String::from("{");
        for (index, (field, value)) in model.fields.iter().zip(&self.fields).enumerate() {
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

    /// The record as a JSON object, in model field order.
    pub fn to_json(&self, model: &Model) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        for (field, value) in model.fields.iter().zip(&self.fields) {
            let json = match value {
                Value::Integer(number) => serde_json::Value::from(*number),
                Value::Bool(flag) => serde_json::Value::from(*flag),
                Value::String(text) => serde_json::Value::from(text.clone()),
            };
            map.insert(field.name.clone(), json);
        }
        serde_json::Value::Object(map)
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
    pub fn canonical(&self, model: &Model) -> String {
        let mut out = self.status.to_string();
        match &self.body {
            ResponseBody::Empty => {}
            ResponseBody::Record(record) => {
                out.push(' ');
                out.push_str(&record.canonical(model));
            }
            ResponseBody::Records(records) => {
                out.push_str(" [");
                for (index, record) in records.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&record.canonical(model));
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

    /// The JSON body `iron core verify` expects from a served app.
    pub fn body_json(&self, model: &Model) -> Option<serde_json::Value> {
        match &self.body {
            ResponseBody::Empty => self
                .error
                .as_ref()
                .map(|message| serde_json::json!({ "error": message })),
            ResponseBody::Record(record) => Some(record.to_json(model)),
            ResponseBody::Records(records) => Some(serde_json::Value::Array(
                records.iter().map(|record| record.to_json(model)).collect(),
            )),
        }
    }
}

/// A request for one resource segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Index {
        resource: String,
        limit: u32,
        offset: u64,
    },
    Show {
        resource: String,
        id: i64,
    },
    Create {
        resource: String,
        record: Record,
    },
    Update {
        resource: String,
        id: i64,
        record: Record,
    },
    Destroy {
        resource: String,
        id: i64,
    },
}

impl Request {
    pub fn resource(&self) -> &str {
        match self {
            Request::Index { resource, .. }
            | Request::Show { resource, .. }
            | Request::Create { resource, .. }
            | Request::Update { resource, .. }
            | Request::Destroy { resource, .. } => resource,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct StoreState {
    records: Vec<Record>,
    next_id: i64,
}

/// The in-memory preview interpreter. Each unit has its own records and
/// `next_id`; records are always listed in ascending id order.
#[derive(Debug, Clone)]
pub struct Interpreter {
    program: Program,
    stores: Vec<StoreState>,
}

impl Interpreter {
    pub fn new(program: Program) -> Result<Self, ParseError> {
        program.validate()?;
        let stores = vec![
            StoreState {
                records: Vec::new(),
                next_id: 1,
            };
            program.units.len()
        ];
        Ok(Self { program, stores })
    }

    pub fn program(&self) -> &Program {
        &self.program
    }

    fn unit_index(&self, segment: &str) -> Option<usize> {
        self.program
            .units
            .iter()
            .position(|unit| unit.resource.segment == segment)
    }

    /// Records of the first unit.
    pub fn records(&self) -> &[Record] {
        &self.stores[0].records
    }

    /// Records of the unit with this resource segment.
    pub fn records_for(&self, segment: &str) -> &[Record] {
        self.unit_index(segment)
            .map(|index| self.stores[index].records.as_slice())
            .unwrap_or(&[])
    }

    fn field_index(model: &Model, name: &str) -> Option<usize> {
        model.fields.iter().position(|field| field.name == name)
    }

    fn record_id(model: &Model, record: &Record) -> i64 {
        Self::field_index(model, "id")
            .and_then(|index| match record.fields.get(index) {
                Some(Value::Integer(id)) => Some(*id),
                _ => None,
            })
            .unwrap_or(0)
    }

    fn not_found(unit: &Unit) -> Response {
        Response::error(404, not_found_message(&unit.model.name))
    }

    /// Run the model's rules in declared order; return the first failing
    /// message.
    fn validate(model: &Model, record: &Record) -> Result<(), String> {
        for validation in &model.validation {
            let Some(index) = Self::field_index(model, &validation.field) else {
                continue;
            };
            let value = record.fields.get(index);
            match &validation.rule {
                crate::ast::ValidationRule::Presence => {
                    if let Some(Value::String(text)) = value {
                        if text.trim().is_empty() {
                            return Err(validation_message(&validation.field));
                        }
                    }
                }
                crate::ast::ValidationRule::Length { min, max } => {
                    if let Some(Value::String(text)) = value {
                        let count = text.chars().count() as u32;
                        if count < *min {
                            return Err(length_short_message(&validation.field, *min));
                        }
                        if count > *max {
                            return Err(length_long_message(&validation.field, *max));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn guard_matches(unit: &Unit, stored: &Record, condition: &Condition) -> bool {
        let Some(index) = Self::field_index(&unit.model, &condition.field) else {
            return false;
        };
        stored
            .fields
            .get(index)
            .map(|value| value_matches_literal(value, &condition.value))
            .unwrap_or(false)
    }

    fn guard_response(condition: &Condition) -> Response {
        Response::error(condition.reject_status, condition.reject_message.clone())
    }

    pub fn handle(&mut self, request: &Request) -> Response {
        let segment = request.resource();
        let Some(unit_index) = self.unit_index(segment) else {
            return Response::error(404, format!("resource `{segment}` not found"));
        };
        let unit = self.program.units[unit_index].clone();
        let model = &unit.model;
        let store = &mut self.stores[unit_index];
        match request {
            Request::Index { limit, offset, .. } => {
                let mut records: Vec<Record> = store.records.clone();
                records.sort_by_key(|record| Self::record_id(model, record));
                let records = records
                    .into_iter()
                    .skip(usize::try_from(*offset).unwrap_or(usize::MAX))
                    .take(*limit as usize)
                    .collect();
                Response::records(200, records)
            }
            Request::Show { id, .. } => match store
                .records
                .iter()
                .find(|record| Self::record_id(model, record) == *id)
            {
                Some(record) => Response::record(200, record.clone()),
                None => Self::not_found(&unit),
            },
            Request::Create { record, .. } => {
                if let Err(message) = Self::validate(model, record) {
                    return Response::error(422, message);
                }
                let mut stored = record.clone();
                let id = store.next_id;
                store.next_id += 1;
                if let Some(index) = Self::field_index(model, "id") {
                    stored.fields[index] = Value::Integer(id);
                }
                store.records.push(stored.clone());
                Response::record(201, stored)
            }
            Request::Update { id, record, .. } => {
                let Some(position) = store
                    .records
                    .iter()
                    .position(|record| Self::record_id(model, record) == *id)
                else {
                    return Self::not_found(&unit);
                };
                if let Some(condition) = unit.update_condition() {
                    if Self::guard_matches(&unit, &store.records[position], condition) {
                        return Self::guard_response(condition);
                    }
                }
                let mut stored = record.clone();
                if let Some(index) = Self::field_index(model, "id") {
                    stored.fields[index] = Value::Integer(*id);
                }
                if let Err(message) = Self::validate(model, &stored) {
                    return Response::error(422, message);
                }
                store.records[position] = stored.clone();
                Response::record(200, stored)
            }
            Request::Destroy { id, .. } => {
                let Some(position) = store
                    .records
                    .iter()
                    .position(|record| Self::record_id(model, record) == *id)
                else {
                    return Self::not_found(&unit);
                };
                let condition = unit.destroy_condition();
                if Self::guard_matches(&unit, &store.records[position], condition) {
                    return Self::guard_response(condition);
                }
                store.records.remove(position);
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
