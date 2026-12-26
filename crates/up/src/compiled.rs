//! Behavior evidence: run the interpreter and the printed Rust program on the
//! same request script, then compare their canonical responses. The same
//! script also drives `iron core verify --base URL` over HTTP and
//! `iron core script`.

use std::process::Command;

use std::collections::HashMap;

use crate::ast::{
    to_snake_case, BelongsTo, Condition, DeleteRule, Field, FieldType, Literal, ParseError,
    Program, Unit, ValidationRule, Value,
};
use crate::interp::{Interpreter, QuerySort, Record, Request};
use crate::line::quote_double;
use crate::rust;

fn value_matches(value: &Value, literal: &Literal) -> bool {
    match (value, literal) {
        (Value::Integer(left), Literal::Integer(right)) => left == right,
        (Value::String(left), Literal::String(right)) => left == right,
        (Value::Bool(left), Literal::Bool(right)) => left == right,
        _ => false,
    }
}

fn field_value_valid(unit: &Unit, field: &Field, value: &Value) -> bool {
    for validation in &unit.model.validation {
        if validation.field != field.name {
            continue;
        }
        match validation.rule {
            ValidationRule::Presence => {
                let Value::String(text) = value else {
                    return false;
                };
                if text.trim().is_empty() {
                    return false;
                }
            }
            ValidationRule::Length { min, max } => {
                let Value::String(text) = value else {
                    return false;
                };
                let count = text.chars().count() as u32;
                if count < min || count > max {
                    return false;
                }
            }
            ValidationRule::Range { min, max } => {
                let Value::Integer(number) = value else {
                    return false;
                };
                if *number < min || *number > max {
                    return false;
                }
            }
            ValidationRule::Unique => {}
        }
    }
    true
}

fn field_rule<'a>(unit: &'a Unit, field: &str) -> Option<&'a ValidationRule> {
    unit.model
        .validation
        .iter()
        .find(|validation| validation.field == field)
        .map(|validation| &validation.rule)
}

fn conditions(unit: &Unit) -> Vec<&Condition> {
    let mut list = vec![unit.destroy_condition()];
    if let Some(update) = unit.update_condition() {
        list.push(update);
    }
    list
}

/// A valid value for `field` that avoids the guard literals when `avoid` is
/// true, so an ordinary record does not trip an update or destroy guard. The
/// slot makes unique fields take different values across generated records.
fn valid_value(unit: &Unit, field: &Field, avoid: bool, slot: usize) -> Value {
    let avoided: Vec<&Literal> = if avoid {
        conditions(unit)
            .into_iter()
            .filter(|condition| condition.field == field.name)
            .map(|condition| &condition.value)
            .collect()
    } else {
        Vec::new()
    };
    let blocked = |value: &Value| avoided.iter().any(|literal| value_matches(value, literal));
    match field.ty {
        FieldType::Integer => {
            if let Some(ValidationRule::Range { min, max }) = field_rule(unit, &field.name) {
                let span = max.saturating_sub(*min).min(20) as usize;
                let candidates: Vec<i64> = (0..=span)
                    .map(|step| min.saturating_add(step as i64))
                    .collect();
                let open: Vec<i64> = candidates
                    .into_iter()
                    .filter(|candidate| !blocked(&Value::Integer(*candidate)))
                    .collect();
                if !open.is_empty() {
                    return Value::Integer(open[slot % open.len()]);
                }
                return Value::Integer(*min);
            }
            let candidates = [0i64, 1, 2, -1, 7, 42, 100, 3, 4, 5, 6, 8, 9, 10];
            let open: Vec<i64> = candidates
                .into_iter()
                .filter(|candidate| !blocked(&Value::Integer(*candidate)))
                .collect();
            if !open.is_empty() {
                return Value::Integer(open[slot % open.len()]);
            }
            Value::Integer(0)
        }
        FieldType::Boolean => {
            let candidates = [false, true];
            let open: Vec<bool> = candidates
                .into_iter()
                .filter(|candidate| !blocked(&Value::Bool(*candidate)))
                .collect();
            if !open.is_empty() {
                return Value::Bool(open[slot % open.len()]);
            }
            Value::Bool(false)
        }
        FieldType::String => {
            let length = unit.model.validation.iter().find_map(|validation| {
                if validation.field != field.name {
                    return None;
                }
                match validation.rule {
                    ValidationRule::Length { min, max } => Some((min, max)),
                    _ => None,
                }
            });
            match length {
                Some((min, max)) => {
                    let mut len = min.max(1);
                    if max == 0 {
                        len = 0;
                    } else if len > max {
                        len = max;
                    }
                    let len = len as usize;
                    let letters = [
                        'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'J', 'K', 'L', 'M', 'N', 'P', 'Q',
                        'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z',
                    ];
                    let open: Vec<char> = letters
                        .into_iter()
                        .filter(|letter| {
                            let value: String = std::iter::repeat_n(*letter, len).collect();
                            !blocked(&Value::String(value))
                        })
                        .collect();
                    let letter = if open.is_empty() {
                        'A'
                    } else {
                        open[slot % open.len()]
                    };
                    let mut text: String = std::iter::repeat_n(letter, len).collect();
                    if len > 0 && !open.is_empty() && open.len() > 1 {
                        let extra = open[(slot + 1) % open.len()];
                        if len > 1 {
                            text.replace_range(len - 1.., &extra.to_string());
                        }
                    }
                    Value::String(text)
                }
                None => {
                    let candidates = [
                        "Example",
                        "Different",
                        "Sample",
                        "Another value",
                        "A",
                        "B",
                        "C",
                        "D",
                        "E",
                        "F",
                        "G",
                        "H",
                        "J",
                        "K",
                        "L",
                        "M",
                        "N",
                        "P",
                        "Q",
                        "R",
                        "S",
                        "T",
                        "U",
                        "V",
                        "W",
                        "X",
                        "Y",
                        "Z",
                    ];
                    let open: Vec<&str> = candidates
                        .into_iter()
                        .filter(|candidate| !blocked(&Value::String((*candidate).to_string())))
                        .collect();
                    if !open.is_empty() {
                        return Value::String(open[slot % open.len()].to_string());
                    }
                    Value::String("Example".to_string())
                }
            }
        }
    }
}

fn build_record_slot(
    program: &Program,
    unit: &Unit,
    overrides: &[(&str, Value)],
    avoid: bool,
    slot: usize,
    parent_id: Option<i64>,
) -> Result<Record, ParseError> {
    let mut pairs: Vec<(String, Value)> = Vec::new();
    for field in &unit.model.fields {
        if field.name == "id" {
            continue;
        }
        let value = match overrides.iter().find(|(name, _)| *name == field.name) {
            Some((_, value)) => value.clone(),
            None => {
                if let Some(BelongsTo { field: fk, .. }) = &unit.model.belongs_to {
                    if fk == &field.name {
                        Value::Integer(parent_id.unwrap_or(1))
                    } else {
                        valid_value(unit, field, avoid, slot)
                    }
                } else {
                    valid_value(unit, field, avoid, slot)
                }
            }
        };
        pairs.push((field.name.clone(), value));
    }
    Record::from_pairs(program, &unit.resource.segment, &pairs).map_err(ParseError::new)
}

/// A record that fails the first declared validation rule and nothing else.
fn invalid_first_rule(
    program: &Program,
    unit: &Unit,
    parent_id: Option<i64>,
) -> Result<Option<Record>, ParseError> {
    let Some(first) = unit.model.validation.first() else {
        return Ok(None);
    };
    let value = match first.rule {
        ValidationRule::Presence => Value::String("   ".to_string()),
        ValidationRule::Length { .. } => Value::String(String::new()),
        ValidationRule::Range { min, max } => {
            if min > i64::MIN {
                Value::Integer(min - 1)
            } else if max < i64::MAX {
                Value::Integer(max + 1)
            } else {
                return Ok(None);
            }
        }
        ValidationRule::Unique => return Ok(None),
    };
    Ok(Some(build_record_slot(
        program,
        unit,
        &[(&first.field, value)],
        true,
        2,
        parent_id,
    )?))
}

fn range_invalid_records(
    program: &Program,
    unit: &Unit,
    parent_id: Option<i64>,
) -> Result<Vec<Record>, ParseError> {
    let Some((field, min, max)) = unit.model.validation.iter().find_map(|validation| {
        if let ValidationRule::Range { min, max } = validation.rule {
            Some((validation.field.clone(), min, max))
        } else {
            None
        }
    }) else {
        return Ok(Vec::new());
    };
    let mut records = Vec::new();
    if min > i64::MIN {
        records.push(build_record_slot(
            program,
            unit,
            &[(&field, Value::Integer(min - 1))],
            true,
            2,
            parent_id,
        )?);
    }
    if max < i64::MAX {
        records.push(build_record_slot(
            program,
            unit,
            &[(&field, Value::Integer(max + 1))],
            true,
            2,
            parent_id,
        )?);
    }
    Ok(records)
}

/// A valid record that passes the first length rule's presence check and
/// fails its upper bound, to exercise the "too long" message.
fn too_long_record(program: &Program, unit: &Unit) -> Result<Option<Record>, ParseError> {
    let Some((field, max)) = unit.model.validation.iter().find_map(|validation| {
        if let ValidationRule::Length { max, .. } = validation.rule {
            Some((validation.field.clone(), max))
        } else {
            None
        }
    }) else {
        return Ok(None);
    };
    if max > 256 {
        return Ok(None);
    }
    let text = "A".repeat(max as usize + 1);
    Ok(Some(build_record_slot(
        program,
        unit,
        &[(&field, Value::String(text))],
        true,
        0,
        None,
    )?))
}

/// A valid record whose guard field equals the condition literal, when that
/// literal can pass validation and point at an existing parent record.
fn guard_record(
    program: &Program,
    unit: &Unit,
    condition: &Condition,
    parent_id: Option<i64>,
    slot: usize,
) -> Result<Option<Record>, ParseError> {
    let Some(field) = unit.model.field(&condition.field) else {
        return Ok(None);
    };
    let value = condition.value.to_value();
    if !field_value_valid(unit, field, &value) {
        return Ok(None);
    }
    if let Some(BelongsTo { field: fk, .. }) = &unit.model.belongs_to {
        if fk == &condition.field && value != Value::Integer(parent_id.unwrap_or(1)) {
            return Ok(None);
        }
    }
    Ok(Some(build_record_slot(
        program,
        unit,
        &[(&condition.field, value)],
        false,
        slot,
        parent_id,
    )?))
}

fn plain_index(resource: &str, limit: u32, offset: u64) -> Request {
    Request::Index {
        resource: resource.to_string(),
        limit,
        offset,
        filters: Vec::new(),
        sort: None,
    }
}

fn record_field_value(unit: &Unit, record: &Record, name: &str) -> Option<Value> {
    unit.model
        .fields
        .iter()
        .position(|field| field.name == name)
        .and_then(|index| record.fields.get(index).cloned())
}

fn topological_order(program: &Program) -> Vec<usize> {
    fn visit(index: usize, program: &Program, visited: &mut [bool], order: &mut Vec<usize>) {
        if visited[index] {
            return;
        }
        visited[index] = true;
        if let Some(relation) = &program.units[index].model.belongs_to {
            if let Some(parent) = program
                .units
                .iter()
                .position(|unit| unit.model.name == relation.model)
            {
                visit(parent, program, visited, order);
            }
        }
        order.push(index);
    }
    let mut visited = vec![false; program.units.len()];
    let mut order = Vec::new();
    for index in 0..program.units.len() {
        visit(index, program, &mut visited, &mut order);
    }
    order
}

/// A deterministic request sequence covering every action and every unit:
/// listing with `limit`/`offset`, validation failures (first rule, range and
/// too long), unique conflicts, filters and sorts, create/show/update/destroy,
/// the update guard before validation, the destroy guard, missing-record paths
/// and relation rules (parent existence, restrict and cascade delete).
pub fn behavior_script(program: &Program) -> Result<Vec<Request>, ParseError> {
    program.validate()?;
    let mut script = Vec::new();
    let mut anchors: HashMap<String, i64> = HashMap::new();
    let mut final_next: HashMap<String, i64> = HashMap::new();
    for unit_index in topological_order(program) {
        let unit = &program.units[unit_index];
        let resource = unit.resource.segment.clone();
        let mut next_id: i64 = 1;
        let parent_id = unit
            .model
            .belongs_to
            .as_ref()
            .map(|relation| *anchors.get(&relation.model).expect("parent anchor exists"));
        let make = |overrides: &[(&str, Value)], avoid: bool, slot: usize| {
            build_record_slot(program, unit, overrides, avoid, slot, parent_id)
        };

        script.push(plain_index(&resource, 100, 0));
        if let Some(invalid) = invalid_first_rule(program, unit, parent_id)? {
            script.push(Request::Create {
                resource: resource.clone(),
                record: invalid,
            });
        }
        for invalid in range_invalid_records(program, unit, parent_id)? {
            script.push(Request::Create {
                resource: resource.clone(),
                record: invalid,
            });
        }
        if let Some(too_long) = too_long_record(program, unit)? {
            script.push(Request::Create {
                resource: resource.clone(),
                record: too_long,
            });
        }

        let base = make(&[], true, 0)?;
        script.push(Request::Create {
            resource: resource.clone(),
            record: base.clone(),
        });
        let first_id = next_id;
        next_id += 1;
        if unit
            .model
            .validation
            .iter()
            .any(|validation| validation.rule == ValidationRule::Unique)
        {
            script.push(Request::Create {
                resource: resource.clone(),
                record: base.clone(),
            });
        }

        let second = make(&[], true, 1)?;
        script.push(Request::Create {
            resource: resource.clone(),
            record: second.clone(),
        });
        let second_id = next_id;
        next_id += 1;

        // Filters and sorts over the stored records.
        if !unit.model.filters.is_empty() {
            for filter_field in &unit.model.filters {
                let value = record_field_value(unit, &base, filter_field)
                    .unwrap_or(Value::String(String::new()));
                script.push(Request::Index {
                    resource: resource.clone(),
                    limit: 100,
                    offset: 0,
                    filters: vec![(filter_field.clone(), value)],
                    sort: None,
                });
            }
            let first_filter = &unit.model.filters[0];
            let field = unit.model.field(first_filter).expect("filter field exists");
            if field.ty != FieldType::String {
                script.push(Request::Index {
                    resource: resource.clone(),
                    limit: 100,
                    offset: 0,
                    filters: vec![(first_filter.clone(), Value::String("__bad".to_string()))],
                    sort: None,
                });
            }
            script.push(Request::Index {
                resource: resource.clone(),
                limit: 100,
                offset: 0,
                filters: vec![(
                    "__no_such_filter".to_string(),
                    Value::String("x".to_string()),
                )],
                sort: None,
            });
        }
        if !unit.model.sorts.is_empty() {
            let first_sort = &unit.model.sorts[0];
            script.push(Request::Index {
                resource: resource.clone(),
                limit: 100,
                offset: 0,
                filters: Vec::new(),
                sort: Some(QuerySort {
                    field: first_sort.clone(),
                    descending: false,
                }),
            });
            script.push(Request::Index {
                resource: resource.clone(),
                limit: 100,
                offset: 0,
                filters: Vec::new(),
                sort: Some(QuerySort {
                    field: first_sort.clone(),
                    descending: true,
                }),
            });
            script.push(Request::Index {
                resource: resource.clone(),
                limit: 100,
                offset: 0,
                filters: Vec::new(),
                sort: Some(QuerySort {
                    field: "__no_such_sort".to_string(),
                    descending: false,
                }),
            });
            if !unit.model.filters.is_empty() {
                let filter_field = &unit.model.filters[0];
                let value = record_field_value(unit, &base, filter_field)
                    .unwrap_or(Value::String(String::new()));
                script.push(Request::Index {
                    resource: resource.clone(),
                    limit: 100,
                    offset: 0,
                    filters: vec![(filter_field.clone(), value)],
                    sort: Some(QuerySort {
                        field: first_sort.clone(),
                        descending: false,
                    }),
                });
            }
        }

        script.push(plain_index(&resource, 1, 0));
        script.push(plain_index(&resource, 1, 1));
        script.push(Request::Update {
            resource: resource.clone(),
            id: second_id,
            record: second.clone(),
        });
        script.push(Request::Show {
            resource: resource.clone(),
            id: second_id,
        });
        script.push(Request::Destroy {
            resource: resource.clone(),
            id: second_id,
        });
        script.push(Request::Show {
            resource: resource.clone(),
            id: second_id,
        });
        script.push(Request::Update {
            resource: resource.clone(),
            id: first_id,
            record: base.clone(),
        });
        script.push(Request::Show {
            resource: resource.clone(),
            id: first_id,
        });
        script.push(Request::Destroy {
            resource: resource.clone(),
            id: first_id,
        });
        script.push(Request::Show {
            resource: resource.clone(),
            id: first_id,
        });
        script.push(plain_index(&resource, 100, 0));

        // Missing-record paths.
        script.push(Request::Show {
            resource: resource.clone(),
            id: 99,
        });
        script.push(Request::Update {
            resource: resource.clone(),
            id: 99,
            record: base.clone(),
        });
        script.push(Request::Destroy {
            resource: resource.clone(),
            id: 99,
        });

        // Update guard: the stored record matches the guard; an invalid body
        // is rejected by the guard, before validation runs.
        if let Some(condition) = unit.update_condition() {
            if let Some(matching) = guard_record(program, unit, condition, parent_id, 3)? {
                let id = next_id;
                next_id += 1;
                script.push(Request::Create {
                    resource: resource.clone(),
                    record: matching,
                });
                let body = match invalid_first_rule(program, unit, parent_id)? {
                    Some(invalid) => invalid,
                    None => make(&[], true, 0)?,
                };
                script.push(Request::Update {
                    resource: resource.clone(),
                    id,
                    record: body,
                });
                script.push(Request::Show {
                    resource: resource.clone(),
                    id,
                });
                script.push(Request::Update {
                    resource: resource.clone(),
                    id,
                    record: make(&[], true, 0)?,
                });
                script.push(plain_index(&resource, 100, 0));
            }
        }

        // Destroy guard: the stored record matches the guard, so delete is
        // refused and the record stays.
        let destroy = unit.destroy_condition();
        if let Some(matching) = guard_record(program, unit, destroy, parent_id, 4)? {
            let id = next_id;
            next_id += 1;
            script.push(Request::Create {
                resource: resource.clone(),
                record: matching,
            });
            script.push(Request::Destroy {
                resource: resource.clone(),
                id,
            });
            script.push(Request::Show {
                resource: resource.clone(),
                id,
            });
            script.push(plain_index(&resource, 100, 0));
        }

        // Keep one parent record alive for the child unit's ordinary CRUD
        // steps and for the relation steps below.
        if !unit.model.has_many.is_empty() {
            let anchor = make(&[], true, 20)?;
            let anchor_id = next_id;
            next_id += 1;
            script.push(Request::Create {
                resource: resource.clone(),
                record: anchor,
            });
            anchors.insert(unit.model.name.clone(), anchor_id);
        }
        final_next.insert(unit.model.name.clone(), next_id);
    }

    // Relation rules: parent existence, foreign-key filter, restrict and
    // cascade deletes.
    for parent_unit in &program.units {
        if parent_unit.model.has_many.is_empty() {
            continue;
        }
        for child_name in &parent_unit.model.has_many {
            let Some(child_unit) = program
                .units
                .iter()
                .find(|unit| &unit.model.name == child_name)
            else {
                continue;
            };
            let relation = child_unit
                .model
                .belongs_to
                .as_ref()
                .expect("validated has_many child has belongs_to");
            let parent_resource = parent_unit.resource.segment.clone();
            let child_resource = child_unit.resource.segment.clone();
            let parent_parent_id = parent_unit
                .model
                .belongs_to
                .as_ref()
                .map(|relation| *anchors.get(&relation.model).expect("parent anchor exists"));
            let parent_next = final_next
                .get_mut(&parent_unit.model.name)
                .expect("parent next id exists");
            let parent_record =
                build_record_slot(program, parent_unit, &[], true, 30, parent_parent_id)?;
            let parent_id = *parent_next;
            *parent_next += 1;
            script.push(Request::Create {
                resource: parent_resource.clone(),
                record: parent_record,
            });
            let child_next = final_next
                .get_mut(&child_unit.model.name)
                .expect("child next id exists");
            let child_record = build_record_slot(
                program,
                child_unit,
                &[(&relation.field, Value::Integer(parent_id))],
                true,
                30,
                Some(parent_id),
            )?;
            let child_id = *child_next;
            *child_next += 1;
            script.push(Request::Create {
                resource: child_resource.clone(),
                record: child_record,
            });
            let missing = build_record_slot(
                program,
                child_unit,
                &[(&relation.field, Value::Integer(999_999_999))],
                true,
                31,
                Some(parent_id),
            )?;
            script.push(Request::Create {
                resource: child_resource.clone(),
                record: missing,
            });
            if child_unit.model.filters.contains(&relation.field) {
                let value = record_field_value(
                    child_unit,
                    &build_record_slot(
                        program,
                        child_unit,
                        &[(&relation.field, Value::Integer(parent_id))],
                        true,
                        30,
                        Some(parent_id),
                    )?,
                    &relation.field,
                )
                .unwrap_or(Value::Integer(parent_id));
                script.push(Request::Index {
                    resource: child_resource.clone(),
                    limit: 100,
                    offset: 0,
                    filters: vec![(relation.field.clone(), value)],
                    sort: None,
                });
            }
            script.push(Request::Destroy {
                resource: parent_resource.clone(),
                id: parent_id,
            });
            script.push(Request::Show {
                resource: parent_resource.clone(),
                id: parent_id,
            });
            script.push(Request::Show {
                resource: child_resource.clone(),
                id: child_id,
            });
            if relation.on_delete == DeleteRule::Cascade {
                // The parent and child are gone; the next pair uses fresh ids.
                let _ = relation;
            }
        }
    }
    Ok(script)
}

pub fn interpreter_lines(program: &Program, script: &[Request]) -> Result<Vec<String>, String> {
    let mut interpreter = Interpreter::new(program.clone()).map_err(|error| error.to_string())?;
    let mut lines = Vec::new();
    for request in script {
        let response = interpreter.handle(request);
        let unit = interpreter
            .program()
            .unit_for(request.resource())
            .ok_or_else(|| format!("unknown resource `{}`", request.resource()))?;
        lines.push(response.canonical(&unit.model));
    }
    Ok(lines)
}

pub fn request_method(request: &Request) -> &'static str {
    match request {
        Request::Index { .. } | Request::Show { .. } => "GET",
        Request::Create { .. } => "POST",
        Request::Update { .. } => "PATCH",
        Request::Destroy { .. } => "DELETE",
    }
}

fn query_value(value: &Value) -> String {
    match value {
        Value::Integer(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::String(text) => text.clone(),
    }
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        let ch = byte as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.' | '_' | '~') {
            out.push(ch);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn request_path(request: &Request) -> String {
    match request {
        Request::Index {
            resource,
            limit,
            offset,
            filters,
            sort,
        } => {
            let mut path = format!("/{resource}?limit={limit}&offset={offset}");
            for (name, value) in filters {
                path.push('&');
                path.push_str(name);
                path.push('=');
                path.push_str(&percent_encode(&query_value(value)));
            }
            if let Some(sort) = sort {
                path.push_str(&format!(
                    "&sort={}&order={}",
                    sort.field,
                    if sort.descending { "desc" } else { "asc" }
                ));
            }
            path
        }
        Request::Show { resource, id }
        | Request::Update { resource, id, .. }
        | Request::Destroy { resource, id } => format!("/{resource}/{id}"),
        Request::Create { resource, .. } => format!("/{resource}"),
    }
}

/// The JSON request body for a create or update step.
pub fn request_body(program: &Program, request: &Request) -> Option<serde_json::Value> {
    let (resource, record) = match request {
        Request::Create { resource, record }
        | Request::Update {
            resource, record, ..
        } => (resource, record),
        _ => return None,
    };
    let unit = program.unit_for(resource)?;
    let mut map = serde_json::Map::new();
    for (field, value) in unit.model.fields.iter().zip(&record.fields) {
        if field.name == "id" {
            continue;
        }
        let json = match value {
            Value::Integer(number) => serde_json::Value::from(*number),
            Value::Bool(flag) => serde_json::Value::from(*flag),
            Value::String(text) => serde_json::Value::from(text.clone()),
        };
        map.insert(field.name.clone(), json);
    }
    Some(serde_json::Value::Object(map))
}

/// The behavior script as pretty JSON steps: `step`, `method`, `path`, `body`.
pub fn behavior_json(program: &Program) -> Result<String, ParseError> {
    let script = behavior_script(program)?;
    let mut steps = Vec::new();
    for (index, request) in script.iter().enumerate() {
        steps.push(serde_json::json!({
            "step": index,
            "method": request_method(request),
            "path": request_path(request),
            "body": request_body(program, request),
        }));
    }
    serde_json::to_string_pretty(&serde_json::Value::Array(steps))
        .map_err(|error| ParseError::new(format!("could not print the behavior script: {error}")))
}

fn record_expression(unit: &Unit, record: &Record) -> String {
    let mut pieces = Vec::new();
    for (field, value) in unit.model.fields.iter().zip(&record.fields) {
        let expression = if field.name == "id" {
            "0".to_string()
        } else {
            match value {
                Value::Integer(number) => number.to_string(),
                Value::Bool(flag) => flag.to_string(),
                Value::String(text) => format!("{}.to_string()", quote_double(text)),
            }
        };
        pieces.push(format!("{}: {}", field.name, expression));
    }
    format!("{} {{ {} }}", unit.model.name, pieces.join(", "))
}

/// Emit a standalone Rust harness around the printed core program.
pub fn harness_source(program: &Program, script: &[Request]) -> Result<String, ParseError> {
    program.validate()?;
    let mut out = rust::print(program)?;
    out.push('\n');
    out.push_str(
        r#"fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

"#,
    );
    for unit in &program.units {
        let helper = to_snake_case(&unit.model.name);
        out.push_str(&format!(
            "fn fmt_record_{helper}(record: &{}) -> String {{\n",
            unit.model.name
        ));
        out.push_str("    let mut parts: Vec<String> = Vec::new();\n");
        for field in &unit.model.fields {
            let value_expression = match field.ty {
                FieldType::String => format!("quote(&record.{})", field.name),
                FieldType::Integer | FieldType::Boolean => format!("record.{}", field.name),
            };
            out.push_str(&format!(
                "    parts.push(format!(\"{}={{}}\", {value_expression}));\n",
                field.name
            ));
        }
        out.push_str("    format!(\"{{{}}}\", parts.join(\", \"))\n}\n\n");
    }
    out.push_str("fn main() {\n");
    for unit in &program.units {
        let helper = to_snake_case(&unit.model.name);
        out.push_str(&format!(
            "    let mut controller_{helper} = {}::new();\n",
            unit.controller.name
        ));
    }
    for request in script {
        let unit = program
            .unit_for(request.resource())
            .ok_or_else(|| ParseError::new(format!("unknown resource `{}`", request.resource())))?;
        let helper = to_snake_case(&unit.model.name);
        let controller = format!("controller_{helper}");
        let fmt = format!("fmt_record_{helper}");
        match request {
            Request::Index {
                limit,
                offset,
                filters,
                sort,
                ..
            } => {
                if filters.is_empty() && sort.is_none() {
                    out.push_str(&format!(
                        "    println!(\"200 [{{}}]\", {controller}.index({limit}, {offset}).iter().map({fmt}).collect::<Vec<_>>().join(\", \"));\n"
                    ));
                } else {
                    let filter_items: Vec<String> = filters
                        .iter()
                        .map(|(name, value)| {
                            format!(
                                "({name:?}, {}.to_string())",
                                quote_double(&query_value(value))
                            )
                        })
                        .collect();
                    let sort_literal = match sort {
                        Some(sort) => format!("Some(({:?}, {}))", sort.field, sort.descending),
                        None => "None".to_string(),
                    };
                    out.push_str(&format!(
                        "    match {controller}.query({limit}, {offset}, &[{}], {sort_literal}) {{\n        Ok(records) => println!(\"200 [{{}}]\", records.iter().map({fmt}).collect::<Vec<_>>().join(\", \")),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n",
                        filter_items.join(", ")
                    ));
                }
            }
            Request::Show { id, .. } => {
                out.push_str(&format!(
                    "    match {controller}.show({id}) {{\n        Ok(record) => println!(\"200 {{}}\", {fmt}(&record)),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n"
                ));
            }
            Request::Create { record, .. } => {
                let parent_arg = match &unit.model.belongs_to {
                    Some(relation) => {
                        format!(", &controller_{}.records", to_snake_case(&relation.model))
                    }
                    None => String::new(),
                };
                out.push_str(&format!(
                    "    let record = {};\n    match {controller}.create(record{parent_arg}) {{\n        Ok(record) => println!(\"201 {{}}\", {fmt}(&record)),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n",
                    record_expression(unit, record)
                ));
            }
            Request::Update { id, record, .. } => {
                let parent_arg = match &unit.model.belongs_to {
                    Some(relation) => {
                        format!(", &controller_{}.records", to_snake_case(&relation.model))
                    }
                    None => String::new(),
                };
                out.push_str(&format!(
                    "    let record = {};\n    match {controller}.update({id}, record{parent_arg}) {{\n        Ok(record) => println!(\"200 {{}}\", {fmt}(&record)),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n",
                    record_expression(unit, record)
                ));
            }
            Request::Destroy { id, .. } => {
                if unit.model.has_many.is_empty() {
                    out.push_str(&format!(
                        "    match {controller}.destroy({id}) {{\n        Ok(()) => println!(\"204\"),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n"
                    ));
                } else {
                    let mut arguments = vec![format!("&mut {controller}"), id.to_string()];
                    for child in &unit.model.has_many {
                        arguments.push(format!("&mut controller_{}", to_snake_case(child)));
                    }
                    out.push_str(&format!(
                        "    match destroy_{helper}({}) {{\n        Ok(()) => println!(\"204\"),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n",
                        arguments.join(", ")
                    ));
                }
            }
        }
    }
    out.push_str("}\n");
    Ok(out)
}

/// Compile the Rust printing with `rustc`, run the behavior script and return
/// its output lines.
pub fn run_compiled_rust(program: &Program, script: &[Request]) -> Result<Vec<String>, String> {
    let source = harness_source(program, script).map_err(|error| error.to_string())?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let directory = std::env::temp_dir().join(format!("iron-up-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("could not create temporary directory: {error}"))?;
    let source_path = directory.join("main.rs");
    let executable = directory.join(if cfg!(windows) { "main.exe" } else { "main" });
    std::fs::write(&source_path, source)
        .map_err(|error| format!("could not write temporary Rust source: {error}"))?;
    let compile = match Command::new("rustc")
        .args(["--edition=2021", "-A", "warnings", "-O"])
        .arg(&source_path)
        .arg("-o")
        .arg(&executable)
        .output()
    {
        Ok(output) => output,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&directory);
            return Err(format!("could not run rustc: {error}"));
        }
    };
    if !compile.status.success() {
        let _ = std::fs::remove_dir_all(&directory);
        return Err(format!(
            "rustc failed:\n{}",
            String::from_utf8_lossy(&compile.stderr)
        ));
    }
    let run = match Command::new(&executable).output() {
        Ok(output) => output,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&directory);
            return Err(format!("could not run compiled Rust program: {error}"));
        }
    };
    let _ = std::fs::remove_dir_all(&directory);
    if !run.status.success() {
        return Err(format!(
            "compiled Rust program failed:\n{}",
            String::from_utf8_lossy(&run.stderr)
        ));
    }
    let stdout = String::from_utf8(run.stdout)
        .map_err(|error| format!("compiled Rust output is not UTF-8: {error}"))?;
    Ok(stdout.lines().map(str::to_string).collect())
}

/// Compare interpreter output with compiled Rust output for one script.
pub fn compare_interpreter_with_compiled(
    program: &Program,
    script: &[Request],
) -> Result<Vec<String>, String> {
    let interpreted = interpreter_lines(program, script)?;
    let compiled = run_compiled_rust(program, script)?;
    if interpreted != compiled {
        return Err(format!(
            "interpreter and compiled Rust differ\ninterpreter:\n{}\ncompiled:\n{}",
            interpreted.join("\n"),
            compiled.join("\n")
        ));
    }
    Ok(interpreted)
}
