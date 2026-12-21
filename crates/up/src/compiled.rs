//! Behavior evidence: run the interpreter and the printed Rust program on the
//! same request script, then compare their canonical responses. The same
//! script also drives `iron core verify --base URL` over HTTP and
//! `iron core script`.

use std::process::Command;

use crate::ast::{
    to_snake_case, Condition, Field, FieldType, Literal, ParseError, Program, Unit, ValidationRule,
    Value,
};
use crate::interp::{Interpreter, Record, Request};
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
        let Value::String(text) = value else {
            return false;
        };
        match validation.rule {
            ValidationRule::Presence => {
                if text.trim().is_empty() {
                    return false;
                }
            }
            ValidationRule::Length { min, max } => {
                let count = text.chars().count() as u32;
                if count < min || count > max {
                    return false;
                }
            }
        }
    }
    true
}

fn conditions(unit: &Unit) -> Vec<&Condition> {
    let mut list = vec![unit.destroy_condition()];
    if let Some(update) = unit.update_condition() {
        list.push(update);
    }
    list
}

/// A valid value for `field` that avoids the guard literals when `avoid` is
/// true, so an ordinary record does not trip an update or destroy guard.
fn valid_value(unit: &Unit, field: &Field, avoid: bool) -> Value {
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
            for candidate in [0i64, 1, 2, -1, 7, 42, 100] {
                let value = Value::Integer(candidate);
                if !blocked(&value) {
                    return value;
                }
            }
            Value::Integer(0)
        }
        FieldType::Boolean => {
            for candidate in [false, true] {
                let value = Value::Bool(candidate);
                if !blocked(&value) {
                    return value;
                }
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
                    ValidationRule::Presence => None,
                }
            });
            match length {
                Some((min, _)) => {
                    let len = min.max(1) as usize;
                    for letter in ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'J', 'K'] {
                        let value = Value::String(std::iter::repeat_n(letter, len).collect());
                        if !blocked(&value) {
                            return value;
                        }
                    }
                    Value::String("A".repeat(len))
                }
                None => {
                    for candidate in ["Example", "Different", "Sample", "Another value", "A"] {
                        let value = Value::String(candidate.to_string());
                        if !blocked(&value) {
                            return value;
                        }
                    }
                    Value::String("Example".to_string())
                }
            }
        }
    }
}

fn build_record(
    program: &Program,
    unit: &Unit,
    overrides: &[(&str, Value)],
    avoid: bool,
) -> Result<Record, ParseError> {
    let mut pairs: Vec<(String, Value)> = Vec::new();
    for field in &unit.model.fields {
        if field.name == "id" {
            continue;
        }
        let value = match overrides.iter().find(|(name, _)| *name == field.name) {
            Some((_, value)) => value.clone(),
            None => valid_value(unit, field, avoid),
        };
        pairs.push((field.name.clone(), value));
    }
    Record::from_pairs(program, &unit.resource.segment, &pairs).map_err(ParseError::new)
}

/// A record that fails the first declared validation rule and nothing else.
fn invalid_first_rule(program: &Program, unit: &Unit) -> Result<Option<Record>, ParseError> {
    let Some(first) = unit.model.validation.first() else {
        return Ok(None);
    };
    let value = match first.rule {
        ValidationRule::Presence => Value::String("   ".to_string()),
        ValidationRule::Length { .. } => Value::String(String::new()),
    };
    Ok(Some(build_record(
        program,
        unit,
        &[(&first.field, value)],
        true,
    )?))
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
    Ok(Some(build_record(
        program,
        unit,
        &[(&field, Value::String(text))],
        true,
    )?))
}

/// A valid record whose guard field equals the condition literal, when that
/// literal can pass validation.
fn guard_record(
    program: &Program,
    unit: &Unit,
    condition: &Condition,
) -> Result<Option<Record>, ParseError> {
    let Some(field) = unit.model.field(&condition.field) else {
        return Ok(None);
    };
    let value = condition.value.to_value();
    if !field_value_valid(unit, field, &value) {
        return Ok(None);
    }
    Ok(Some(build_record(
        program,
        unit,
        &[(&condition.field, value)],
        false,
    )?))
}

/// A deterministic request sequence covering every action and every unit:
/// listing with `limit`/`offset`, validation failures (first rule and too
/// long), create/show/update/destroy, the update guard before validation, the
/// destroy guard and missing-record paths.
pub fn behavior_script(program: &Program) -> Result<Vec<Request>, ParseError> {
    program.validate()?;
    let mut script = Vec::new();
    for unit in &program.units {
        let resource = unit.resource.segment.clone();
        let mut next_id: i64 = 1;

        script.push(Request::Index {
            resource: resource.clone(),
            limit: 100,
            offset: 0,
        });
        if let Some(invalid) = invalid_first_rule(program, unit)? {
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

        let base = build_record(program, unit, &[], true)?;
        script.push(Request::Create {
            resource: resource.clone(),
            record: base.clone(),
        });
        let first_id = next_id;
        next_id += 1;

        let second = build_record(program, unit, &[], true)?;
        script.push(Request::Create {
            resource: resource.clone(),
            record: second.clone(),
        });
        let second_id = next_id;
        next_id += 1;

        script.push(Request::Index {
            resource: resource.clone(),
            limit: 1,
            offset: 0,
        });
        script.push(Request::Index {
            resource: resource.clone(),
            limit: 1,
            offset: 1,
        });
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
        script.push(Request::Index {
            resource: resource.clone(),
            limit: 100,
            offset: 0,
        });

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
            if let Some(matching) = guard_record(program, unit, condition)? {
                let id = next_id;
                next_id += 1;
                script.push(Request::Create {
                    resource: resource.clone(),
                    record: matching,
                });
                let body = match invalid_first_rule(program, unit)? {
                    Some(invalid) => invalid,
                    None => build_record(program, unit, &[], true)?,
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
                    record: build_record(program, unit, &[], true)?,
                });
                script.push(Request::Index {
                    resource: resource.clone(),
                    limit: 100,
                    offset: 0,
                });
            }
        }

        // Destroy guard: the stored record matches the guard, so delete is
        // refused and the record stays.
        let destroy = unit.destroy_condition();
        if let Some(matching) = guard_record(program, unit, destroy)? {
            let id = next_id;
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
            script.push(Request::Index {
                resource: resource.clone(),
                limit: 100,
                offset: 0,
            });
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

pub fn request_path(request: &Request) -> String {
    match request {
        Request::Index {
            resource,
            limit,
            offset,
        } => format!("/{resource}?limit={limit}&offset={offset}"),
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
            Request::Index { limit, offset, .. } => {
                out.push_str(&format!(
                    "    println!(\"200 [{{}}]\", {controller}.index({limit}, {offset}).iter().map({fmt}).collect::<Vec<_>>().join(\", \"));\n"
                ));
            }
            Request::Show { id, .. } => {
                out.push_str(&format!(
                    "    match {controller}.show({id}) {{\n        Ok(record) => println!(\"200 {{}}\", {fmt}(&record)),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n"
                ));
            }
            Request::Create { record, .. } => {
                out.push_str(&format!(
                    "    let record = {};\n    match {controller}.create(record) {{\n        Ok(record) => println!(\"201 {{}}\", {fmt}(&record)),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n",
                    record_expression(unit, record)
                ));
            }
            Request::Update { id, record, .. } => {
                out.push_str(&format!(
                    "    let record = {};\n    match {controller}.update({id}, record) {{\n        Ok(record) => println!(\"200 {{}}\", {fmt}(&record)),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n",
                    record_expression(unit, record)
                ));
            }
            Request::Destroy { id, .. } => {
                out.push_str(&format!(
                    "    match {controller}.destroy({id}) {{\n        Ok(()) => println!(\"204\"),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n"
                ));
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
