//! Behavior evidence: run the interpreter and the printed Rust program on the
//! same request script, then compare their canonical responses.

use std::process::Command;

use crate::ast::{
    ActionKind, DestroyCondition, Field, FieldType, Literal, ParseError, Program, Value,
};
use crate::interp::{Interpreter, Record, Request};
use crate::line::quote_double;
use crate::rust;

fn destroy_condition(program: &Program) -> Result<&DestroyCondition, ParseError> {
    program
        .controller
        .actions
        .iter()
        .find_map(|action| match &action.kind {
            ActionKind::Destroy(condition) => Some(condition),
            _ => None,
        })
        .ok_or_else(|| ParseError::new("Iron core v0: the controller needs a destroy action"))
}

fn validation_field(program: &Program) -> Result<&Field, ParseError> {
    program
        .model
        .fields
        .iter()
        .find(|field| field.name == program.model.validation.field)
        .ok_or_else(|| ParseError::new("Iron core v0: validation field is missing"))
}

fn different_value(ty: FieldType, literal: &Literal) -> Value {
    match (ty, literal) {
        (FieldType::Integer, Literal::Integer(value)) => {
            let other = if *value == i64::MAX {
                value - 1
            } else {
                value + 1
            };
            Value::Integer(other)
        }
        (FieldType::Boolean, Literal::Bool(value)) => Value::Bool(!value),
        (FieldType::String, Literal::String(value)) => {
            if value == "Example" {
                Value::String("Another value".to_string())
            } else {
                Value::String("Example".to_string())
            }
        }
        (ty, _) => default_value(ty),
    }
}

fn default_value(ty: FieldType) -> Value {
    match ty {
        FieldType::Integer => Value::Integer(0),
        FieldType::String => Value::String("Sample".to_string()),
        FieldType::Boolean => Value::Bool(false),
    }
}

fn record_pairs(
    program: &Program,
    validation_text: &str,
    condition_match: Option<bool>,
) -> Result<Vec<(String, Value)>, ParseError> {
    let condition = destroy_condition(program)?;
    let validated = validation_field(program)?;
    let mut pairs: Vec<(String, Value)> = Vec::new();
    for field in &program.model.fields {
        if field.name == "id" {
            continue;
        }
        let mut value = default_value(field.ty);
        if field.name == condition.field {
            match condition_match {
                Some(true) => value = condition.value.to_value(),
                Some(false) => value = different_value(field.ty, &condition.value),
                None => {}
            }
        }
        if field.name == validated.name {
            let condition_is_same = field.name == condition.field;
            if validation_text.trim().is_empty() || !condition_is_same {
                value = Value::String(validation_text.to_string());
            } else if condition_match == Some(true) {
                // Keep the literal value so the condition matches; the caller
                // only chooses Some(true) when that literal is nonblank.
            } else if !matches!(&value, Value::String(text) if !text.trim().is_empty()) {
                value = Value::String(validation_text.to_string());
            }
        }
        pairs.push((field.name.clone(), value));
    }
    Ok(pairs)
}

fn make_record(
    program: &Program,
    validation_text: &str,
    condition_match: Option<bool>,
) -> Result<Record, ParseError> {
    let pairs = record_pairs(program, validation_text, condition_match)?;
    Record::from_pairs(program, &pairs).map_err(ParseError::new)
}

fn condition_can_match_valid(program: &Program) -> Result<bool, ParseError> {
    let condition = destroy_condition(program)?;
    let validated = validation_field(program)?;
    if condition.field != validated.name {
        return Ok(true);
    }
    Ok(matches!(&condition.value, Literal::String(text) if !text.trim().is_empty()))
}

/// A deterministic request sequence that covers all five actions, the
/// validation rule, the destroy condition and missing-record paths.
pub fn behavior_script(program: &Program) -> Result<Vec<Request>, ParseError> {
    program.validate()?;
    let can_match = condition_can_match_valid(program)?;
    let invalid = make_record(program, "   ", None)?;
    let record_a = if can_match {
        make_record(program, "Example", Some(true))?
    } else {
        make_record(program, "Example", Some(false))?
    };
    let record_a_nonmatch = make_record(program, "Example", Some(false))?;
    let record_b = make_record(program, "Example", Some(false))?;
    let record_c = make_record(program, "Example", Some(false))?;
    let record_invalid_update = make_record(program, "   ", None)?;

    let mut script = Vec::new();
    script.push(Request::Index);
    script.push(Request::Create { record: invalid });
    script.push(Request::Create { record: record_a });
    if can_match {
        script.push(Request::Destroy { id: 1 });
        script.push(Request::Show { id: 1 });
    }
    script.push(Request::Create { record: record_b });
    script.push(Request::Update {
        id: 2,
        record: record_invalid_update,
    });
    script.push(Request::Show { id: 2 });
    script.push(Request::Destroy { id: 2 });
    script.push(Request::Show { id: 2 });
    script.push(Request::Update {
        id: 1,
        record: record_a_nonmatch,
    });
    script.push(Request::Destroy { id: 1 });
    script.push(Request::Index);
    script.push(Request::Show { id: 99 });
    script.push(Request::Update {
        id: 99,
        record: make_record(program, "Example", Some(false))?,
    });
    script.push(Request::Destroy { id: 99 });
    script.push(Request::Create { record: record_c });
    script.push(Request::Index);
    Ok(script)
}

pub fn interpreter_lines(program: &Program, script: &[Request]) -> Result<Vec<String>, String> {
    let mut interpreter = Interpreter::new(program.clone()).map_err(|error| error.to_string())?;
    let mut lines = Vec::new();
    for request in script {
        let response = interpreter.handle(request);
        lines.push(response.canonical(interpreter.program()));
    }
    Ok(lines)
}

fn record_expression(program: &Program, record: &Record) -> String {
    let mut pieces = Vec::new();
    for (field, value) in program.model.fields.iter().zip(&record.fields) {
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
    format!("{} {{ {} }}", program.model.name, pieces.join(", "))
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
    out.push_str(&format!(
        "fn fmt_record(record: &{}) -> String {{\n",
        program.model.name
    ));
    out.push_str("    let mut parts: Vec<String> = Vec::new();\n");
    for field in &program.model.fields {
        let value_expression = match field.ty {
            FieldType::String => format!("quote(&record.{})", field.name),
            FieldType::Integer | FieldType::Boolean => format!("record.{}", field.name),
        };
        out.push_str("    parts.push(format!(\"");
        out.push_str(&field.name);
        out.push_str("={}\", ");
        out.push_str(&value_expression);
        out.push_str("));\n");
    }
    out.push_str("    format!(\"{{{}}}\", parts.join(\", \"))\n}\n\n");

    out.push_str(&format!(
        "fn main() {{\n    let mut controller = {}::new();\n",
        program.controller.name
    ));
    for request in script {
        match request {
            Request::Index => {
                out.push_str("    println!(\"200 [{}]\", controller.index().iter().map(fmt_record).collect::<Vec<_>>().join(\", \"));\n");
            }
            Request::Show { id } => {
                out.push_str(&format!(
                    "    match controller.show({id}) {{\n        Ok(record) => println!(\"200 {{}}\", fmt_record(&record)),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n"
                ));
            }
            Request::Create { record } => {
                out.push_str(&format!(
                    "    let record = {};\n    match controller.create(record) {{\n        Ok(record) => println!(\"201 {{}}\", fmt_record(&record)),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n",
                    record_expression(program, record)
                ));
            }
            Request::Update { id, record } => {
                out.push_str(&format!(
                    "    let record = {};\n    match controller.update({id}, record) {{\n        Ok(record) => println!(\"200 {{}}\", fmt_record(&record)),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n",
                    record_expression(program, record)
                ));
            }
            Request::Destroy { id } => {
                out.push_str(&format!(
                    "    match controller.destroy({id}) {{\n        Ok(()) => println!(\"204\"),\n        Err(error) => println!(\"{{}} error={{}}\", error.status, quote(&error.message)),\n    }}\n"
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
