//! Plain Python subset: annotated classes and methods, with no metaprogramming.

use crate::ast::{
    format_literal_upper_bool, validation_message, Action, ActionKind, Controller,
    DestroyCondition, Field, FieldType, Model, ParseError, Program, Resource, Validation,
    ValidationRule,
};
use crate::line::{
    expect_prefix, expect_suffix, parse_line_literal, parse_quoted_exact, push_comments,
    quote_double, reject_unowned, split_leading_quoted, tokenize_hash_source, Cursor,
};

/// Python block structure is carried by indentation. The line templates fix
/// the code lines; this check makes their leading indentation exact, so
/// stripped, over-indented or mixed indentation is refused as malformed
/// Python instead of being silently normalized to a valid file.
fn check_python_indentation(source: &str, canonical: &str) -> Result<(), ParseError> {
    let mut expected = canonical.lines().filter(|line| {
        let trimmed = line.trim();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    });
    for (index, raw) in source.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let expected_line = expected.next().ok_or_else(|| {
            ParseError::new(format!(
                "Python line {} is an extra line outside the canonical core layout",
                index + 1
            ))
            .at_line(index + 1)
        })?;
        let actual = line.trim_end();
        if actual != expected_line {
            let actual_indent = &line[..line.len() - line.trim_start().len()];
            let expected_indent =
                &expected_line[..expected_line.len() - expected_line.trim_start().len()];
            return Err(ParseError::new(format!(
                "Python line {} has indentation `{actual_indent}` but the canonical block layout needs `{expected_indent}`",
                index + 1
            ))
            .at_line(index + 1));
        }
    }
    if expected.next().is_some() {
        return Err(ParseError::new(
            "Python source is missing a canonical code line",
        ));
    }
    Ok(())
}

fn parse_python_type(text: &str) -> Result<FieldType, ParseError> {
    match text {
        "int" => Ok(FieldType::Integer),
        "str" => Ok(FieldType::String),
        "bool" => Ok(FieldType::Boolean),
        other => Err(ParseError::new(format!(
            "Python outside Iron core v0: field type `{other}` is not supported"
        ))),
    }
}

fn parse_status_and_message(rest: &str, context: &str) -> Result<(u16, String), ParseError> {
    let (status_text, error_text) = rest.split_once(", \"error\": ").ok_or_else(|| {
        ParseError::new(format!(
            "Iron core v0: expected `{context}`, found `{rest}`"
        ))
    })?;
    let status: u16 = status_text.parse().map_err(|_| {
        ParseError::new(format!("Iron core v0: invalid HTTP status `{status_text}`"))
    })?;
    let literal = error_text.strip_suffix('}').ok_or_else(|| {
        ParseError::new(format!(
            "Iron core v0: expected closing `}}` in `{context}`"
        ))
    })?;
    let message = parse_quoted_exact(literal.trim())?;
    Ok((status, message))
}

pub fn parse(source: &str) -> Result<Program, ParseError> {
    let eof_line = source.lines().count();
    let mut cursor = Cursor::new(tokenize_hash_source(source, "Python")?, eof_line);
    let program =
        parse_program(&mut cursor).map_err(|error| error.with_line_fallback(cursor.last_line()))?;
    program.validate()?;
    let canonical = print(&program)?;
    check_python_indentation(source, &canonical)?;
    Ok(program)
}

fn parse_program(cursor: &mut Cursor) -> Result<Program, ParseError> {
    let (program_comments, forced) = cursor.take_program_comments();
    let model_comments = Cursor::model_comments(forced, cursor);

    let header = cursor.next_code("model class")?;
    let model_name = expect_suffix(
        expect_prefix(&header, "class ", "`class <Model>:`")?,
        ":",
        "`class <Model>:`",
    )?
    .trim()
    .to_string();

    let mut fields = Vec::new();
    loop {
        let comments = cursor.take_comments();
        let line = cursor.next_code("model field or validate method")?;
        if line == "def validate(self):" {
            reject_unowned(&comments, "validate method")?;
            break;
        }
        let (name, rhs) = line.split_once(": ").ok_or_else(|| {
            ParseError::new(format!(
                "Iron core v0: expected `name: type = default`, found `{line}`"
            ))
        })?;
        let (type_text, default) = rhs.split_once(" = ").ok_or_else(|| {
            ParseError::new(format!(
                "Iron core v0: expected `name: type = default`, found `{line}`"
            ))
        })?;
        let ty = parse_python_type(type_text)?;
        let expected_default = match ty {
            FieldType::Integer => "0",
            FieldType::String => "\"\"",
            FieldType::Boolean => "False",
        };
        if default != expected_default {
            return Err(ParseError::new(format!(
                "Python outside Iron core v0: field `{}` default must be `{expected_default}`",
                name.trim()
            )));
        }
        fields.push(Field {
            comments,
            name: name.trim().to_string(),
            ty,
        });
    }

    let condition_line = cursor.next_code("validation condition")?;
    let field_name = expect_suffix(
        expect_prefix(
            &condition_line,
            "if not self.",
            "`if not self.<field>.strip():`",
        )?,
        ".strip():",
        "`if not self.<field>.strip():`",
    )?
    .trim()
    .to_string();
    let message_line = cursor.next_code("validation message")?;
    let message_literal = expect_prefix(&message_line, "return ", "`return \"<message>\"`")?;
    let message = parse_quoted_exact(message_literal)?;
    if message != validation_message(&field_name) {
        return Err(ParseError::new(format!(
            "Python outside Iron core v0: validation message must be `{}`",
            validation_message(&field_name)
        )));
    }
    cursor.expect_code("return None", "validate method end")?;

    let resource_comments = cursor.take_comments();
    let line = cursor.next_code("RESOURCE declaration")?;
    let rest = expect_prefix(
        &line,
        "RESOURCE = {\"segment\": ",
        "`RESOURCE = {\"segment\": \"...\", \"controller\": \"...\"}`",
    )?;
    let (segment, after) = split_leading_quoted(rest)?;
    let after = expect_prefix(after, ", \"controller\": ", "RESOURCE controller")?;
    let (controller, after) = split_leading_quoted(after)?;
    if after.trim() != "}" {
        return Err(ParseError::new(format!(
            "Iron core v0: expected `RESOURCE = {{\"segment\": \"...\", \"controller\": \"...\"}}`, found `{line}`"
        )));
    }
    let resource = Resource {
        comments: resource_comments,
        segment,
        controller,
    };

    let controller_comments = cursor.take_comments();
    let line = cursor.next_code("controller class")?;
    let controller_name = expect_suffix(
        expect_prefix(&line, "class ", "`class <Controller>:`")?,
        ":",
        "`class <Controller>:`",
    )?
    .trim()
    .to_string();
    cursor.expect_code("def __init__(self):", "controller initialize")?;
    cursor.expect_code("self.records = []", "controller initialize")?;
    cursor.expect_code("self.next_id = 1", "controller initialize")?;

    let not_found = format!(
        "return {{\"status\": 404, \"error\": {}}}",
        quote_double(&crate::ast::not_found_message(&model_name))
    );
    let index_expression =
        "index = next((index for index, item in enumerate(self.records) if item.id == id), None)";
    let mut actions = Vec::new();
    loop {
        let comments = cursor.take_comments();
        if cursor.at_end() {
            reject_unowned(&comments, "end of controller")?;
            break;
        }
        let line = cursor.next_code("controller method")?;
        let signature = line.strip_prefix("def ").ok_or_else(|| {
            ParseError::new(format!(
                "Python outside Iron core v0: unsupported line `{line}` in the controller"
            ))
        })?;
        let kind = match signature {
            "index(self):" => {
                cursor.expect_code(
                    "return {\"status\": 200, \"body\": self.records}",
                    "action index body",
                )?;
                ActionKind::Index
            }
            "show(self, id):" => {
                cursor.expect_code(
                    "record = next((item for item in self.records if item.id == id), None)",
                    "action show body",
                )?;
                cursor.expect_code("if record is None:", "action show body")?;
                cursor.expect_code(&not_found, "action show missing record")?;
                cursor.expect_code(
                    "return {\"status\": 200, \"body\": record}",
                    "action show body",
                )?;
                ActionKind::Show
            }
            "create(self, record):" => {
                cursor.expect_code("error = record.validate()", "action create body")?;
                cursor.expect_code("if error is not None:", "action create body")?;
                cursor.expect_code(
                    "return {\"status\": 422, \"error\": error}",
                    "action create body",
                )?;
                cursor.expect_code("record.id = self.next_id", "action create body")?;
                cursor.expect_code("self.next_id += 1", "action create body")?;
                cursor.expect_code("self.records.append(record)", "action create body")?;
                cursor.expect_code(
                    "return {\"status\": 201, \"body\": record}",
                    "action create body",
                )?;
                ActionKind::Create
            }
            "update(self, id, record):" => {
                cursor.expect_code(index_expression, "action update body")?;
                cursor.expect_code("if index is None:", "action update body")?;
                cursor.expect_code(&not_found, "action update missing record")?;
                cursor.expect_code("record.id = id", "action update body")?;
                cursor.expect_code("error = record.validate()", "action update body")?;
                cursor.expect_code("if error is not None:", "action update body")?;
                cursor.expect_code(
                    "return {\"status\": 422, \"error\": error}",
                    "action update body",
                )?;
                cursor.expect_code("self.records[index] = record", "action update body")?;
                cursor.expect_code(
                    "return {\"status\": 200, \"body\": record}",
                    "action update body",
                )?;
                ActionKind::Update
            }
            "destroy(self, id):" => {
                cursor.expect_code(index_expression, "action destroy body")?;
                cursor.expect_code("if index is None:", "action destroy body")?;
                cursor.expect_code(&not_found, "action destroy missing record")?;
                let if_line = cursor.next_code("destroy condition")?;
                let condition = expect_prefix(
                    &if_line,
                    "if self.records[index].",
                    "`if self.records[index].<field> == <literal>:`",
                )?;
                let condition = expect_suffix(
                    condition,
                    ":",
                    "`if self.records[index].<field> == <literal>:`",
                )?;
                let (field, literal_text) = condition.split_once(" == ").ok_or_else(|| {
                    ParseError::new(format!(
                        "Iron core v0: expected `if self.records[index].<field> == <literal>:`, found `{if_line}`"
                    ))
                })?;
                let value = parse_line_literal(literal_text, true)?;
                let reject_line = cursor.next_code("destroy reject")?;
                let reject_rest = expect_prefix(
                    &reject_line,
                    "return {\"status\": ",
                    "`return {\"status\": <status>, \"error\": \"<message>\"}`",
                )?;
                let (reject_status, reject_message) = parse_status_and_message(
                    reject_rest,
                    "return {\"status\": <status>, \"error\": \"<message>\"}",
                )?;
                cursor.expect_code("self.records.pop(index)", "action destroy body")?;
                cursor.expect_code("return {\"status\": 204}", "action destroy body")?;
                ActionKind::Destroy(DestroyCondition {
                    field: field.trim().to_string(),
                    value,
                    reject_status,
                    reject_message,
                })
            }
            other => {
                return Err(ParseError::new(format!(
                    "Python outside Iron core v0: method `{other}` is not supported"
                )))
            }
        };
        actions.push(Action { comments, kind });
    }
    cursor.finish()?;

    let program = Program {
        comments: program_comments,
        model: Model {
            comments: model_comments,
            name: model_name.clone(),
            fields,
            validation: Validation {
                field: field_name,
                rule: ValidationRule::Presence,
            },
        },
        resource,
        controller: Controller {
            comments: controller_comments,
            name: controller_name,
            model: model_name,
            actions,
        },
    };
    Ok(program)
}

pub fn print(program: &Program) -> Result<String, ParseError> {
    program.validate()?;
    let mut out = String::new();
    push_comments(&mut out, "", &program.comments, "#");
    if !program.comments.is_empty() {
        out.push('\n');
    }
    push_comments(&mut out, "", &program.model.comments, "#");
    out.push_str(&format!("class {}:\n", program.model.name));
    for field in &program.model.fields {
        push_comments(&mut out, "    ", &field.comments, "#");
        let default = match field.ty {
            FieldType::Integer => "0",
            FieldType::String => "\"\"",
            FieldType::Boolean => "False",
        };
        out.push_str(&format!(
            "    {}: {} = {}\n",
            field.name,
            field.ty.python_name(),
            default
        ));
    }
    out.push('\n');
    out.push_str("    def validate(self):\n");
    out.push_str(&format!(
        "        if not self.{}.strip():\n",
        program.model.validation.field
    ));
    out.push_str(&format!(
        "            return {}\n",
        quote_double(&validation_message(&program.model.validation.field))
    ));
    out.push_str("        return None\n\n");

    push_comments(&mut out, "", &program.resource.comments, "#");
    out.push_str(&format!(
        "RESOURCE = {{\"segment\": {}, \"controller\": {}}}\n\n",
        quote_double(&program.resource.segment),
        quote_double(&program.resource.controller)
    ));

    push_comments(&mut out, "", &program.controller.comments, "#");
    out.push_str(&format!("class {}:\n", program.controller.name));
    out.push_str("    def __init__(self):\n        self.records = []\n        self.next_id = 1\n");

    let not_found = quote_double(&crate::ast::not_found_message(&program.model.name));
    let index_expression =
        "index = next((index for index, item in enumerate(self.records) if item.id == id), None)";
    for action in &program.controller.actions {
        out.push('\n');
        push_comments(&mut out, "    ", &action.comments, "#");
        match &action.kind {
            ActionKind::Index => {
                out.push_str("    def index(self):\n        return {\"status\": 200, \"body\": self.records}\n");
            }
            ActionKind::Show => {
                out.push_str("    def show(self, id):\n");
                out.push_str("        record = next((item for item in self.records if item.id == id), None)\n");
                out.push_str("        if record is None:\n");
                out.push_str(&format!(
                    "            return {{\"status\": 404, \"error\": {not_found}}}\n"
                ));
                out.push_str("        return {\"status\": 200, \"body\": record}\n");
            }
            ActionKind::Create => {
                out.push_str("    def create(self, record):\n");
                out.push_str("        error = record.validate()\n");
                out.push_str("        if error is not None:\n");
                out.push_str("            return {\"status\": 422, \"error\": error}\n");
                out.push_str("        record.id = self.next_id\n");
                out.push_str("        self.next_id += 1\n");
                out.push_str("        self.records.append(record)\n");
                out.push_str("        return {\"status\": 201, \"body\": record}\n");
            }
            ActionKind::Update => {
                out.push_str("    def update(self, id, record):\n");
                out.push_str(&format!("        {index_expression}\n"));
                out.push_str("        if index is None:\n");
                out.push_str(&format!(
                    "            return {{\"status\": 404, \"error\": {not_found}}}\n"
                ));
                out.push_str("        record.id = id\n");
                out.push_str("        error = record.validate()\n");
                out.push_str("        if error is not None:\n");
                out.push_str("            return {\"status\": 422, \"error\": error}\n");
                out.push_str("        self.records[index] = record\n");
                out.push_str("        return {\"status\": 200, \"body\": record}\n");
            }
            ActionKind::Destroy(condition) => {
                out.push_str("    def destroy(self, id):\n");
                out.push_str(&format!("        {index_expression}\n"));
                out.push_str("        if index is None:\n");
                out.push_str(&format!(
                    "            return {{\"status\": 404, \"error\": {not_found}}}\n"
                ));
                out.push_str(&format!(
                    "        if self.records[index].{} == {}:\n",
                    condition.field,
                    format_literal_upper_bool(&condition.value)
                ));
                out.push_str(&format!(
                    "            return {{\"status\": {}, \"error\": {}}}\n",
                    condition.reject_status,
                    quote_double(&condition.reject_message)
                ));
                out.push_str("        self.records.pop(index)\n");
                out.push_str("        return {\"status\": 204}\n");
            }
        }
    }
    Ok(out)
}
