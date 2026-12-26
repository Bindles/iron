//! Fast preview: run the core tree without compiling a language form.

use crate::ast::{
    belongs_to_message, length_long_message, length_short_message, not_found_message,
    range_long_message, range_short_message, restrict_message, unique_message, validation_message,
    Condition, DeleteRule, Literal, Model, ParseError, Program, Unit, ValidationRule, Value,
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

/// One list sort: a declared sort field and direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuerySort {
    pub field: String,
    pub descending: bool,
}

/// A request for one resource segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Index {
        resource: String,
        limit: u32,
        offset: u64,
        filters: Vec<(String, Value)>,
        sort: Option<QuerySort>,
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
/// `next_id`; lists filter and sort by the declared fields, with ascending
/// id as the final tie-break.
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

    /// Run the model's rules in declared order and then the parent-existence
    /// rule; return the first failing message.
    fn validate(
        &self,
        unit_index: usize,
        record: &Record,
        exclude_id: Option<i64>,
    ) -> Result<(), String> {
        let unit = &self.program.units[unit_index];
        let model = &unit.model;
        let records = &self.stores[unit_index].records;
        for validation in &model.validation {
            let Some(index) = Self::field_index(model, &validation.field) else {
                continue;
            };
            let value = record.fields.get(index);
            let message = |fallback: String| validation.message.clone().unwrap_or(fallback);
            match &validation.rule {
                ValidationRule::Presence => {
                    if let Some(Value::String(text)) = value {
                        if text.trim().is_empty() {
                            return Err(message(validation_message(&validation.field)));
                        }
                    }
                }
                ValidationRule::Length { min, max } => {
                    if let Some(Value::String(text)) = value {
                        let count = text.chars().count() as u32;
                        if count < *min {
                            return Err(message(length_short_message(&validation.field, *min)));
                        }
                        if count > *max {
                            return Err(message(length_long_message(&validation.field, *max)));
                        }
                    }
                }
                ValidationRule::Range { min, max } => {
                    if let Some(Value::Integer(number)) = value {
                        if *number < *min {
                            return Err(message(range_short_message(&validation.field, *min)));
                        }
                        if *number > *max {
                            return Err(message(range_long_message(&validation.field, *max)));
                        }
                    }
                }
                ValidationRule::Unique => {
                    let taken = records.iter().any(|other| {
                        if Some(Self::record_id(model, other)) == exclude_id {
                            return false;
                        }
                        other.fields.get(index) == value
                    });
                    if taken {
                        return Err(message(unique_message(&validation.field)));
                    }
                }
            }
        }
        if let Some(relation) = &model.belongs_to {
            let parent_unit = self
                .program
                .units
                .iter()
                .find(|unit| unit.model.name == relation.model)
                .expect("validated programs have the parent model");
            let parent_store = &self.stores[self
                .program
                .units
                .iter()
                .position(|unit| unit.model.name == relation.model)
                .expect("validated programs have the parent unit")];
            let fk_value = record
                .fields
                .get(Self::field_index(model, &relation.field).unwrap_or(usize::MAX))
                .cloned();
            let Some(Value::Integer(fk)) = fk_value else {
                return Err(belongs_to_message(&parent_unit.model.name));
            };
            if !parent_store
                .records
                .iter()
                .any(|parent| Self::record_id(&parent_unit.model, parent) == fk)
            {
                return Err(belongs_to_message(&parent_unit.model.name));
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

    fn filter_value_matches(field: &crate::ast::Field, value: &Value) -> bool {
        value.matches_field(field.ty)
    }

    fn compare_values(left: &Value, right: &Value) -> std::cmp::Ordering {
        match (left, right) {
            (Value::Integer(a), Value::Integer(b)) => a.cmp(b),
            (Value::String(a), Value::String(b)) => a.cmp(b),
            (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
            _ => std::cmp::Ordering::Equal,
        }
    }

    pub fn handle(&mut self, request: &Request) -> Response {
        let segment = request.resource();
        let Some(unit_index) = self.unit_index(segment) else {
            return Response::error(404, format!("resource `{segment}` not found"));
        };
        let unit = self.program.units[unit_index].clone();
        let model = &unit.model;
        match request {
            Request::Index {
                limit,
                offset,
                filters,
                sort,
                ..
            } => {
                let mut active_filters = Vec::new();
                for (name, value) in filters {
                    if !model.filters.contains(name) {
                        return Response::error(
                            400,
                            format!("invalid query: unknown filter `{name}`"),
                        );
                    }
                    let Some(field) = model.field(name) else {
                        return Response::error(
                            400,
                            format!("invalid query: unknown filter `{name}`"),
                        );
                    };
                    if !Self::filter_value_matches(field, value) {
                        return Response::error(
                            400,
                            format!(
                                "invalid query: filter `{name}` needs a {} value",
                                field.ty.up_name()
                            ),
                        );
                    }
                    active_filters.push((Self::field_index(model, name).unwrap_or(0), value));
                }
                let sort_spec = match sort {
                    Some(sort) => {
                        if !model.sorts.contains(&sort.field) {
                            let allowed = if model.sorts.is_empty() {
                                "sort is not supported".to_string()
                            } else {
                                format!("`sort` must be one of: {}", model.sorts.join(", "))
                            };
                            return Response::error(400, format!("invalid query: {allowed}"));
                        }
                        Some((
                            Self::field_index(model, &sort.field).unwrap_or(0),
                            sort.descending,
                        ))
                    }
                    None => None,
                };
                let mut records: Vec<Record> = self.stores[unit_index]
                    .records
                    .iter()
                    .filter(|record| {
                        active_filters
                            .iter()
                            .all(|(index, value)| record.fields.get(*index) == Some(*value))
                    })
                    .cloned()
                    .collect();
                records.sort_by(|left, right| {
                    let by_id = Self::record_id(model, left).cmp(&Self::record_id(model, right));
                    match sort_spec {
                        Some((index, descending)) => {
                            let left_value =
                                left.fields.get(index).cloned().unwrap_or(Value::Integer(0));
                            let right_value = right
                                .fields
                                .get(index)
                                .cloned()
                                .unwrap_or(Value::Integer(0));
                            let order = Self::compare_values(&left_value, &right_value);
                            let order = if descending { order.reverse() } else { order };
                            order.then(by_id)
                        }
                        None => by_id,
                    }
                });
                let records = records
                    .into_iter()
                    .skip(usize::try_from(*offset).unwrap_or(usize::MAX))
                    .take(*limit as usize)
                    .collect();
                Response::records(200, records)
            }
            Request::Show { id, .. } => match self.stores[unit_index]
                .records
                .iter()
                .find(|record| Self::record_id(model, record) == *id)
            {
                Some(record) => Response::record(200, record.clone()),
                None => Self::not_found(&unit),
            },
            Request::Create { record, .. } => {
                if let Err(message) = self.validate(unit_index, record, None) {
                    return Response::error(422, message);
                }
                let mut stored = record.clone();
                let id = self.stores[unit_index].next_id;
                self.stores[unit_index].next_id += 1;
                if let Some(index) = Self::field_index(model, "id") {
                    stored.fields[index] = Value::Integer(id);
                }
                self.stores[unit_index].records.push(stored.clone());
                Response::record(201, stored)
            }
            Request::Update { id, record, .. } => {
                let Some(position) = self.stores[unit_index]
                    .records
                    .iter()
                    .position(|record| Self::record_id(model, record) == *id)
                else {
                    return Self::not_found(&unit);
                };
                if let Some(condition) = unit.update_condition() {
                    if Self::guard_matches(
                        &unit,
                        &self.stores[unit_index].records[position],
                        condition,
                    ) {
                        return Self::guard_response(condition);
                    }
                }
                let mut stored = record.clone();
                if let Some(index) = Self::field_index(model, "id") {
                    stored.fields[index] = Value::Integer(*id);
                }
                if let Err(message) = self.validate(unit_index, &stored, Some(*id)) {
                    return Response::error(422, message);
                }
                self.stores[unit_index].records[position] = stored.clone();
                Response::record(200, stored)
            }
            Request::Destroy { id, .. } => {
                let Some(position) = self.stores[unit_index]
                    .records
                    .iter()
                    .position(|record| Self::record_id(model, record) == *id)
                else {
                    return Self::not_found(&unit);
                };
                let condition = unit.destroy_condition();
                if Self::guard_matches(&unit, &self.stores[unit_index].records[position], condition)
                {
                    return Self::guard_response(condition);
                }
                let mut removals: Vec<(usize, usize)> = Vec::new();
                for child_name in &model.has_many {
                    let Some(child_index) = self
                        .program
                        .units
                        .iter()
                        .position(|unit| &unit.model.name == child_name)
                    else {
                        continue;
                    };
                    let child_unit = &self.program.units[child_index];
                    let Some(relation) = &child_unit.model.belongs_to else {
                        continue;
                    };
                    let fk_index =
                        Self::field_index(&child_unit.model, &relation.field).unwrap_or(usize::MAX);
                    let child_positions: Vec<usize> = self.stores[child_index]
                        .records
                        .iter()
                        .enumerate()
                        .filter(|(_, child)| {
                            child.fields.get(fk_index) == Some(&Value::Integer(*id))
                        })
                        .map(|(position, _)| position)
                        .collect();
                    if child_positions.is_empty() {
                        continue;
                    }
                    match relation.on_delete {
                        DeleteRule::Restrict => {
                            return Response::error(409, restrict_message(&model.name, child_name));
                        }
                        DeleteRule::Cascade => {
                            for child_position in child_positions.into_iter().rev() {
                                removals.push((child_index, child_position));
                            }
                        }
                    }
                }
                for (store_index, record_index) in removals {
                    self.stores[store_index].records.remove(record_index);
                }
                self.stores[unit_index].records.remove(position);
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
