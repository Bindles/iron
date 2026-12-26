//! UP text: the readable middle form of Iron core v0.

use crate::ast::{
    default_validation_message, format_literal, Action, ActionKind, BelongsTo, Condition,
    Controller, DeleteRule, Field, FieldType, Literal, Model, ParseError, Program, Resource, Unit,
    Validation, ValidationRule,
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

fn parse_condition_head<'a>(
    condition: &'a str,
    full_line: &str,
) -> Result<(&'a str, Literal), ParseError> {
    let (field, literal_text) = condition.split_once(" is ").ok_or_else(|| {
        ParseError::new(format!(
            "Iron core v0: expected `if <field> is <literal>`, found `{full_line}`"
        ))
    })?;
    Ok((field.trim(), parse_line_literal(literal_text, false)?))
}

fn parse_reject(line: &str) -> Result<(u16, String), ParseError> {
    let reject = expect_prefix(line, "reject ", "`reject <status> \"<message>\"`")?;
    let (status_text, message_text) = reject.split_once(' ').ok_or_else(|| {
        ParseError::new(format!(
            "Iron core v0: expected `reject <status> \"<message>\"`, found `{line}`"
        ))
    })?;
    let reject_status: u16 = status_text.parse().map_err(|_| {
        ParseError::new(format!(
            "Iron core v0: invalid reject status `{status_text}`"
        ))
    })?;
    let reject_message = parse_quoted_exact(message_text.trim())?;
    Ok((reject_status, reject_message))
}

fn parse_unit(cursor: &mut Cursor, model_comments: Vec<String>) -> Result<Unit, ParseError> {
    let header = cursor.next_code("model declaration")?;
    let model_name = expect_prefix(&header, "model ", "`model <Name>`")?
        .trim()
        .to_string();

    let mut fields = Vec::new();
    let mut validation: Vec<Validation> = Vec::new();
    let mut filters: Vec<String> = Vec::new();
    let mut sorts: Vec<String> = Vec::new();
    let mut has_many: Vec<String> = Vec::new();
    let mut belongs_to: Option<BelongsTo> = None;
    loop {
        let comments = cursor.take_comments();
        let line = cursor.next_code("model field, validation, relation or end")?;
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
            validation.push(parse_validation(rest, &line)?);
        } else if let Some(rest) = line.strip_prefix("filter ") {
            reject_unowned(&comments, "filter")?;
            let field = rest.trim();
            if field.is_empty() || field.split_whitespace().count() != 1 {
                return Err(ParseError::new(format!(
                    "Iron core v0: expected `filter <field>`, found `{line}`"
                )));
            }
            filters.push(field.to_string());
        } else if let Some(rest) = line.strip_prefix("sort ") {
            reject_unowned(&comments, "sort")?;
            let field = rest.trim();
            if field.is_empty() || field.split_whitespace().count() != 1 {
                return Err(ParseError::new(format!(
                    "Iron core v0: expected `sort <field>`, found `{line}`"
                )));
            }
            sorts.push(field.to_string());
        } else if let Some(rest) = line.strip_prefix("has_many ") {
            reject_unowned(&comments, "has_many")?;
            let child = rest.trim();
            if child.is_empty() || child.split_whitespace().count() != 1 {
                return Err(ParseError::new(format!(
                    "Iron core v0: expected `has_many <Model>`, found `{line}`"
                )));
            }
            has_many.push(child.to_string());
        } else if let Some(rest) = line.strip_prefix("belongs_to ") {
            reject_unowned(&comments, "belongs_to")?;
            if belongs_to.is_some() {
                return Err(ParseError::new(
                    "Iron core v0: a model can declare only one `belongs_to` relation",
                ));
            }
            let parts: Vec<&str> = rest.split_whitespace().collect();
            let [parent, field, "delete", rule] = parts.as_slice() else {
                return Err(ParseError::new(format!(
                    "Iron core v0: expected `belongs_to <Model> <field> delete restrict|cascade`, found `{line}`"
                )));
            };
            let on_delete = match *rule {
                "restrict" => DeleteRule::Restrict,
                "cascade" => DeleteRule::Cascade,
                other => {
                    return Err(ParseError::new(format!(
                        "Iron core v0: belongs_to delete rule `{other}` is not supported (use restrict or cascade)"
                    )))
                }
            };
            belongs_to = Some(BelongsTo {
                model: parent.to_string(),
                field: field.to_string(),
                on_delete,
            });
        } else {
            return Err(ParseError::new(format!(
                "UP outside Iron core v0: unsupported model line `{line}`"
            )));
        }
    }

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
    let mut html = false;
    loop {
        let comments = cursor.take_comments();
        let line = cursor.next_code("controller action or end")?;
        if line == "end" {
            reject_unowned(&comments, "controller end")?;
            break;
        }
        if line == "respond html" {
            reject_unowned(&comments, "respond html")?;
            if html {
                return Err(ParseError::new(
                    "Iron core v0: the controller declares `respond html` twice",
                ));
            }
            html = true;
            continue;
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
                let next = cursor.next_code("action update body")?;
                if next == "validate" {
                    cursor.expect_code("update", "action update body")?;
                    ActionKind::Update(None)
                } else if let Some(condition_text) = next.strip_prefix("if ") {
                    let (field, value) = parse_condition_head(condition_text, &next)?;
                    let reject_line = cursor.next_code("update reject")?;
                    let (reject_status, reject_message) = parse_reject(&reject_line)?;
                    cursor.expect_code("else", "update condition else")?;
                    cursor.expect_code("validate", "update condition body")?;
                    cursor.expect_code("update", "update condition body")?;
                    cursor.expect_code("end", "update condition end")?;
                    ActionKind::Update(Some(Condition {
                        field: field.to_string(),
                        value,
                        reject_status,
                        reject_message,
                    }))
                } else {
                    return Err(ParseError::new(format!(
                        "Iron core v0: expected `validate` or `if <field> is <literal>` in action update, found `{next}`"
                    )));
                }
            }
            "destroy" => {
                cursor.expect_code("find", "action destroy body")?;
                let if_line = cursor.next_code("destroy condition")?;
                let condition = expect_prefix(&if_line, "if ", "`if <field> is <literal>`")?;
                let (field, value) = parse_condition_head(condition, &if_line)?;
                let reject_line = cursor.next_code("destroy reject")?;
                let (reject_status, reject_message) = parse_reject(&reject_line)?;
                cursor.expect_code("else", "destroy condition else")?;
                cursor.expect_code("delete", "destroy condition body")?;
                cursor.expect_code("end", "destroy condition end")?;
                ActionKind::Destroy(Condition {
                    field: field.to_string(),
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

    Ok(Unit {
        model: Model {
            comments: model_comments,
            name: model_name,
            fields,
            validation,
            filters,
            sorts,
            belongs_to,
            has_many,
        },
        resource,
        controller: Controller {
            comments: controller_comments,
            name: controller_name.trim().to_string(),
            model: controller_model.trim().to_string(),
            actions,
            html,
        },
    })
}

fn parse_length_bound(text: &str) -> Result<u32, ParseError> {
    text.parse::<u32>()
        .map_err(|_| ParseError::new(format!("Iron core v0: invalid length bound `{text}`")))
}

fn parse_range_bound(text: &str) -> Result<i64, ParseError> {
    text.parse::<i64>()
        .map_err(|_| ParseError::new(format!("Iron core v0: invalid range bound `{text}`")))
}

fn parse_validation(rest: &str, full_line: &str) -> Result<Validation, ParseError> {
    let (spec, message_text) = match rest.find('"') {
        Some(index) => {
            let before = rest[..index].trim_end();
            let after = rest[index..].trim();
            if !before.is_empty() && !rest[..index].ends_with(' ') {
                return Err(ParseError::new(format!(
                    "Iron core v0: expected a space before a validation message in `{full_line}`"
                )));
            }
            (before, Some(after))
        }
        None => (rest.trim(), None),
    };
    let parts: Vec<&str> = spec.split_whitespace().collect();
    let (field, rule) = match parts.as_slice() {
        [field, "present"] => (field.to_string(), ValidationRule::Presence),
        [field, "length", "min", min_text, "max", max_text] => (
            field.to_string(),
            ValidationRule::Length {
                min: parse_length_bound(min_text)?,
                max: parse_length_bound(max_text)?,
            },
        ),
        [field, "unique"] => (field.to_string(), ValidationRule::Unique),
        [field, "range", "min", min_text, "max", max_text] => (
            field.to_string(),
            ValidationRule::Range {
                min: parse_range_bound(min_text)?,
                max: parse_range_bound(max_text)?,
            },
        ),
        _ => {
            return Err(ParseError::new(format!(
                "Iron core v0: expected `validate <field> present|unique`, `validate <field> length min <n> max <n>` or `validate <field> range min <n> max <n>`, found `{full_line}`"
            )))
        }
    };
    let message = match message_text {
        Some(text) => {
            let parsed = parse_quoted_exact(text)?;
            if parsed == default_validation_message(&field, &rule) {
                None
            } else {
                Some(parsed)
            }
        }
        None => None,
    };
    Ok(Validation {
        field,
        rule,
        message,
    })
}

fn parse_program(cursor: &mut Cursor) -> Result<Program, ParseError> {
    let (program_comments, mut forced) = cursor.take_program_comments();
    let mut units = Vec::new();
    loop {
        let model_comments = if units.is_empty() {
            Cursor::model_comments(forced.take(), cursor)
        } else {
            cursor.take_comments()
        };
        if cursor.at_end() {
            reject_unowned(&model_comments, "end of program")?;
            break;
        }
        units.push(parse_unit(cursor, model_comments)?);
    }
    cursor.finish()?;
    Ok(Program {
        comments: program_comments,
        units,
    })
}

pub fn print(program: &Program) -> Result<String, ParseError> {
    program.validate()?;
    let mut out = String::new();
    push_comments(&mut out, "", &program.comments, "#");
    if !program.comments.is_empty() {
        out.push('\n');
    }
    for (index, unit) in program.units.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&print_unit(unit));
    }
    Ok(out)
}

fn print_unit(unit: &Unit) -> String {
    let model = &unit.model;
    let resource = &unit.resource;
    let controller = &unit.controller;
    let mut out = String::new();
    push_comments(&mut out, "", &model.comments, "#");
    out.push_str(&format!("model {}\n", model.name));
    for field in &model.fields {
        push_comments(&mut out, "  ", &field.comments, "#");
        out.push_str(&format!("  field {}: {}\n", field.name, field.ty.up_name()));
    }
    for validation in &model.validation {
        let message = validation
            .message
            .as_ref()
            .map(|text| format!(" {}", quote_double(text)))
            .unwrap_or_default();
        match &validation.rule {
            ValidationRule::Presence => out.push_str(&format!(
                "  validate {} present{message}\n",
                validation.field
            )),
            ValidationRule::Length { min, max } => out.push_str(&format!(
                "  validate {} length min {min} max {max}{message}\n",
                validation.field
            )),
            ValidationRule::Unique => out.push_str(&format!(
                "  validate {} unique{message}\n",
                validation.field
            )),
            ValidationRule::Range { min, max } => out.push_str(&format!(
                "  validate {} range min {min} max {max}{message}\n",
                validation.field
            )),
        }
    }
    for field in &model.filters {
        out.push_str(&format!("  filter {field}\n"));
    }
    for field in &model.sorts {
        out.push_str(&format!("  sort {field}\n"));
    }
    for child in &model.has_many {
        out.push_str(&format!("  has_many {child}\n"));
    }
    if let Some(relation) = &model.belongs_to {
        out.push_str(&format!(
            "  belongs_to {} {} delete {}\n",
            relation.model,
            relation.field,
            relation.on_delete.up_name()
        ));
    }
    out.push_str("end\n\n");

    push_comments(&mut out, "", &resource.comments, "#");
    out.push_str(&format!(
        "resource {} -> {}\n\n",
        resource.segment, resource.controller
    ));

    push_comments(&mut out, "", &controller.comments, "#");
    out.push_str(&format!(
        "controller {} for {}\n",
        controller.name, controller.model
    ));
    if controller.html {
        out.push_str("  respond html\n");
    }
    for action in &controller.actions {
        push_comments(&mut out, "  ", &action.comments, "#");
        match &action.kind {
            ActionKind::Index => out.push_str("  action index\n    list\n  end\n"),
            ActionKind::Show => out.push_str("  action show\n    find\n  end\n"),
            ActionKind::Create => {
                out.push_str("  action create\n    validate\n    insert\n  end\n")
            }
            ActionKind::Update(None) => {
                out.push_str("  action update\n    find\n    validate\n    update\n  end\n")
            }
            ActionKind::Update(Some(condition)) => {
                out.push_str("  action update\n    find\n");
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
                out.push_str("    else\n      validate\n      update\n    end\n  end\n");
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
    out
}
