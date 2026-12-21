//! UP text: the readable middle form of Iron core v0.

use crate::ast::{
    format_literal, Action, ActionKind, Controller, DestroyCondition, Field, FieldType, Model,
    ParseError, Program, Resource, Validation, ValidationRule,
};
use crate::line::{
    expect_prefix, parse_line_literal, parse_quoted_exact, push_comments, quote_double,
    reject_unowned, tokenize_hash_source, Cursor,
};

pub fn parse(source: &str) -> Result<Program, ParseError> {
    let eof_line = source.lines().count();
    let mut cursor = Cursor::new(tokenize_hash_source(source, "UP")?, eof_line);
    let program =
        parse_program(&mut cursor).map_err(|error| error.with_line_fallback(cursor.last_line()))?;
    program.validate()?;
    Ok(program)
}

fn parse_program(cursor: &mut Cursor) -> Result<Program, ParseError> {
    let (program_comments, forced) = cursor.take_program_comments();
    let model_comments = Cursor::model_comments(forced, cursor);

    let header = cursor.next_code("model declaration")?;
    let model_name = expect_prefix(&header, "model ", "`model <Name>`")?
        .trim()
        .to_string();

    let mut fields = Vec::new();
    let mut validation: Option<Validation> = None;
    loop {
        let comments = cursor.take_comments();
        let line = cursor.next_code("model field, validation or end")?;
        if line == "end" {
            reject_unowned(&comments, "model end")?;
            break;
        }
        if let Some(rest) = line.strip_prefix("field ") {
            let (name, ty_text) = rest.split_once(':').ok_or_else(|| {
                ParseError::new(format!(
                    "Iron core v0: expected `field <name>: <type>`, found `{line}`"
                ))
            })?;
            let ty = match ty_text.trim() {
                "integer" => FieldType::Integer,
                "string" => FieldType::String,
                "boolean" => FieldType::Boolean,
                other => {
                    return Err(ParseError::new(format!(
                        "Iron core v0: field type `{other}` is not supported (use integer, string or boolean)"
                    )))
                }
            };
            fields.push(Field {
                comments,
                name: name.trim().to_string(),
                ty,
            });
        } else if let Some(rest) = line.strip_prefix("validate ") {
            reject_unowned(&comments, "validate")?;
            if validation.is_some() {
                return Err(ParseError::new(
                    "Iron core v0: the model has more than one validation rule",
                ));
            }
            let parts: Vec<&str> = rest.split_whitespace().collect();
            if parts.len() != 2 || parts[1] != "present" {
                return Err(ParseError::new(format!(
                    "Iron core v0: expected `validate <field> present`, found `{line}`"
                )));
            }
            validation = Some(Validation {
                field: parts[0].to_string(),
                rule: ValidationRule::Presence,
            });
        } else {
            return Err(ParseError::new(format!(
                "UP outside Iron core v0: unsupported model line `{line}`"
            )));
        }
    }
    let validation = validation.ok_or_else(|| {
        ParseError::new("Iron core v0: the model needs one `validate <field> present` rule")
    })?;

    let resource_comments = cursor.take_comments();
    let line = cursor.next_code("resource declaration")?;
    let rest = expect_prefix(&line, "resource ", "`resource <segment> -> <Controller>`")?;
    let (segment, controller) = rest.split_once(" -> ").ok_or_else(|| {
        ParseError::new(format!(
            "Iron core v0: expected `resource <segment> -> <Controller>`, found `{line}`"
        ))
    })?;
    let resource = Resource {
        comments: resource_comments,
        segment: segment.trim().to_string(),
        controller: controller.trim().to_string(),
    };

    let controller_comments = cursor.take_comments();
    let line = cursor.next_code("controller declaration")?;
    let rest = expect_prefix(&line, "controller ", "`controller <Name> for <Model>`")?;
    let (controller_name, controller_model) = rest.split_once(" for ").ok_or_else(|| {
        ParseError::new(format!(
            "Iron core v0: expected `controller <Name> for <Model>`, found `{line}`"
        ))
    })?;

    let mut actions = Vec::new();
    loop {
        let comments = cursor.take_comments();
        let line = cursor.next_code("controller action or end")?;
        if line == "end" {
            reject_unowned(&comments, "controller end")?;
            break;
        }
        let name = line.strip_prefix("action ").ok_or_else(|| {
            ParseError::new(format!(
                "UP outside Iron core v0: expected `action <name>` or `end`, found `{line}`"
            ))
        })?;
        let kind = match name {
            "index" => {
                cursor.expect_code("list", "action index body")?;
                ActionKind::Index
            }
            "show" => {
                cursor.expect_code("find", "action show body")?;
                ActionKind::Show
            }
            "create" => {
                cursor.expect_code("validate", "action create body")?;
                cursor.expect_code("insert", "action create body")?;
                ActionKind::Create
            }
            "update" => {
                cursor.expect_code("find", "action update body")?;
                cursor.expect_code("validate", "action update body")?;
                cursor.expect_code("update", "action update body")?;
                ActionKind::Update
            }
            "destroy" => {
                cursor.expect_code("find", "action destroy body")?;
                let if_line = cursor.next_code("destroy condition")?;
                let condition = expect_prefix(&if_line, "if ", "`if <field> is <literal>`")?;
                let (field, literal_text) = condition.split_once(" is ").ok_or_else(|| {
                    ParseError::new(format!(
                        "Iron core v0: expected `if <field> is <literal>`, found `{if_line}`"
                    ))
                })?;
                let value = parse_line_literal(literal_text, false)?;
                let reject_line = cursor.next_code("destroy reject")?;
                let reject = expect_prefix(
                    &reject_line,
                    "reject ",
                    "`reject <status> \"<message>\"`",
                )?;
                let (status_text, message_text) = reject.split_once(' ').ok_or_else(|| {
                    ParseError::new(format!(
                        "Iron core v0: expected `reject <status> \"<message>\"`, found `{reject_line}`"
                    ))
                })?;
                let reject_status: u16 = status_text.parse().map_err(|_| {
                    ParseError::new(format!(
                        "Iron core v0: invalid reject status `{status_text}`"
                    ))
                })?;
                let reject_message = parse_quoted_exact(message_text.trim())?;
                cursor.expect_code("else", "destroy condition else")?;
                cursor.expect_code("delete", "destroy condition body")?;
                cursor.expect_code("end", "destroy condition end")?;
                ActionKind::Destroy(DestroyCondition {
                    field: field.trim().to_string(),
                    value,
                    reject_status,
                    reject_message,
                })
            }
            other => {
                return Err(ParseError::new(format!(
                    "UP outside Iron core v0: action `{other}` is not supported (use index, show, create, update and destroy)"
                )))
            }
        };
        cursor.expect_code("end", "action end")?;
        actions.push(Action { comments, kind });
    }
    cursor.finish()?;

    let program = Program {
        comments: program_comments,
        model: Model {
            comments: model_comments,
            name: model_name,
            fields,
            validation,
        },
        resource,
        controller: Controller {
            comments: controller_comments,
            name: controller_name.trim().to_string(),
            model: controller_model.trim().to_string(),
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
    out.push_str(&format!("model {}\n", program.model.name));
    for field in &program.model.fields {
        push_comments(&mut out, "  ", &field.comments, "#");
        out.push_str(&format!("  field {}: {}\n", field.name, field.ty.up_name()));
    }
    out.push_str(&format!(
        "  validate {} present\nend\n\n",
        program.model.validation.field
    ));

    push_comments(&mut out, "", &program.resource.comments, "#");
    out.push_str(&format!(
        "resource {} -> {}\n\n",
        program.resource.segment, program.resource.controller
    ));

    push_comments(&mut out, "", &program.controller.comments, "#");
    out.push_str(&format!(
        "controller {} for {}\n",
        program.controller.name, program.controller.model
    ));
    for action in &program.controller.actions {
        push_comments(&mut out, "  ", &action.comments, "#");
        match &action.kind {
            ActionKind::Index => out.push_str("  action index\n    list\n  end\n"),
            ActionKind::Show => out.push_str("  action show\n    find\n  end\n"),
            ActionKind::Create => {
                out.push_str("  action create\n    validate\n    insert\n  end\n")
            }
            ActionKind::Update => {
                out.push_str("  action update\n    find\n    validate\n    update\n  end\n")
            }
            ActionKind::Destroy(condition) => {
                out.push_str("  action destroy\n    find\n");
                out.push_str(&format!(
                    "    if {} is {}\n",
                    condition.field,
                    format_literal(&condition.value)
                ));
                out.push_str(&format!(
                    "      reject {} {}\n",
                    condition.reject_status,
                    quote_double(&condition.reject_message)
                ));
                out.push_str("    else\n      delete\n    end\n  end\n");
            }
        }
    }
    out.push_str("end\n");
    Ok(out)
}
