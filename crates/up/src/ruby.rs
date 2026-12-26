//! Plain Ruby subset: classes, constants and methods, with no metaprogramming.

use crate::ast::{
    format_literal, length_long_message, length_short_message, range_long_message,
    range_short_message, unique_message, validation_message, Action, ActionKind, BelongsTo,
    Condition, Controller, DeleteRule, Field, FieldType, Literal, Model, ParseError, Program,
    Resource, Unit, Validation, ValidationRule,
};
use crate::line::{
    expect_prefix, expect_suffix, parse_line_literal, parse_quoted_exact, push_comments,
    quote_double, reject_unowned, split_leading_quoted, tokenize_hash_source, Cursor,
};

fn parse_ruby_type(text: &str) -> Result<FieldType, ParseError> {
    match text {
        "integer" => Ok(FieldType::Integer),
        "string" => Ok(FieldType::String),
        "boolean" => Ok(FieldType::Boolean),
        other => Err(ParseError::new(format!(
            "Ruby outside Iron core v0: field type `:{other}` is not supported"
        ))),
    }
}

fn parse_status_and_message(rest: &str, context: &str) -> Result<(u16, String), ParseError> {
    let (status_text, error_text) = rest.split_once(", error: ").ok_or_else(|| {
        ParseError::new(format!(
            "Iron core v0: expected `{context}`, found `{rest}`"
        ))
    })?;
    let status: u16 = status_text.parse().map_err(|_| {
        ParseError::new(format!("Iron core v0: invalid HTTP status `{status_text}`"))
    })?;
    let literal = error_text.strip_suffix(" }").ok_or_else(|| {
        ParseError::new(format!(
            "Iron core v0: expected closing `}}` in `{context}`"
        ))
    })?;
    let message = parse_quoted_exact(literal)?;
    Ok((status, message))
}

fn parse_length_check(after: &str) -> Option<Result<(&str, u32), ParseError>> {
    let (field, op_bound) = after.split_once(".to_s.length ")?;
    let bound_text = op_bound
        .strip_prefix("< ")
        .or_else(|| op_bound.strip_prefix("> "))?;
    Some(
        bound_text
            .parse::<u32>()
            .map(|bound| (field.trim(), bound))
            .map_err(|_| {
                ParseError::new(format!("Iron core v0: invalid length bound `{bound_text}`"))
            }),
    )
}

fn parse_range_check(after: &str) -> Option<Result<(&str, i64), ParseError>> {
    let (field, op_bound) = after.split_once(" ")?;
    let bound_text = op_bound
        .strip_prefix("< ")
        .or_else(|| op_bound.strip_prefix("> "))?;
    let field = field.trim();
    if field.is_empty() || field.contains('.') {
        return None;
    }
    Some(
        bound_text
            .parse::<i64>()
            .map(|bound| (field, bound))
            .map_err(|_| {
                ParseError::new(format!("Iron core v0: invalid range bound `{bound_text}`"))
            }),
    )
}

fn parse_symbol_list(line: &str, name: &str) -> Result<Vec<String>, ParseError> {
    let prefix = format!("{name} = [");
    let rest = line.strip_prefix(&prefix).ok_or_else(|| {
        ParseError::new(format!("Iron core v0: expected `{name} = [:field].freeze`"))
    })?;
    let inner = rest.strip_suffix("].freeze").ok_or_else(|| {
        ParseError::new(format!("Iron core v0: expected `{name} = [:field].freeze`"))
    })?;
    let mut items = Vec::new();
    for item in inner.split(", ") {
        let symbol = item
            .strip_prefix(':')
            .ok_or_else(|| ParseError::new(format!("Iron core v0: `{name}` must list symbols")))?;
        if symbol.is_empty() {
            return Err(ParseError::new(format!(
                "Iron core v0: `{name}` has an empty symbol"
            )));
        }
        items.push(symbol.to_string());
    }
    Ok(items)
}

fn parse_string_list(line: &str, name: &str) -> Result<Vec<String>, ParseError> {
    let prefix = format!("{name} = [");
    let rest = line.strip_prefix(&prefix).ok_or_else(|| {
        ParseError::new(format!(
            "Iron core v0: expected `{name} = [\"Name\"].freeze"
        ))
    })?;
    let mut inner = rest;
    let mut items = Vec::new();
    loop {
        if inner == "].freeze" {
            break;
        }
        let (item, after) = split_leading_quoted(inner)?;
        items.push(item);
        if let Some(rest) = after.strip_prefix(", ") {
            inner = rest;
        } else if after == "].freeze" {
            inner = after;
        } else {
            return Err(ParseError::new(format!(
                "Iron core v0: expected `{name} = [\"Name\"].freeze`"
            )));
        }
    }
    Ok(items)
}

fn parse_belongs_to(line: &str) -> Result<BelongsTo, ParseError> {
    let rest = line
        .strip_prefix("BELONGS_TO = { model: ")
        .ok_or_else(|| {
            ParseError::new(
                "Iron core v0: expected `BELONGS_TO = { model: \"...\", field: :..., on_delete: :... }.freeze`",
            )
        })?;
    let (parent, rest) = split_leading_quoted(rest)?;
    let rest = rest.strip_prefix(", field: :").ok_or_else(|| {
        ParseError::new("Iron core v0: expected `BELONGS_TO = { model: ..., field: :..., on_delete: :... }.freeze")
    })?;
    let (field, rest) = rest.split_once(", on_delete: :").ok_or_else(|| {
        ParseError::new("Iron core v0: expected `BELONGS_TO = { model: ..., field: :..., on_delete: :... }.freeze")
    })?;
    let rule = rest.strip_suffix(" }.freeze").ok_or_else(|| {
        ParseError::new("Iron core v0: expected `BELONGS_TO = { model: ..., field: :..., on_delete: :... }.freeze")
    })?;
    let on_delete = match rule {
        "restrict" => DeleteRule::Restrict,
        "cascade" => DeleteRule::Cascade,
        other => {
            return Err(ParseError::new(format!(
                "Iron core v0: belongs_to delete rule `{other}` is not supported"
            )))
        }
    };
    Ok(BelongsTo {
        model: parent,
        field: field.to_string(),
        on_delete,
    })
}

fn parse_condition(line: &str, context: &str) -> Result<(String, Literal), ParseError> {
    let rest = expect_prefix(
        line,
        "if @records[index].",
        "`if @records[index].<field> == <literal>`",
    )?;
    let (field, literal_text) = rest.split_once(" == ").ok_or_else(|| {
        ParseError::new(format!(
            "Iron core v0: expected `if @records[index].<field> == <literal>`, found `{line}`"
        ))
    })?;
    let value = parse_line_literal(literal_text, false)
        .map_err(|error| ParseError::new(format!("{context}: {error}")))?;
    Ok((field.trim().to_string(), value))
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

fn parse_unit(cursor: &mut Cursor, model_comments: Vec<String>) -> Result<Unit, ParseError> {
    let header = cursor.next_code("model class")?;
    let model_name = expect_prefix(&header, "class ", "`class <Model>`")?
        .trim()
        .to_string();

    cursor.expect_code("FIELDS = {", "model FIELDS table")?;
    let mut fields = Vec::new();
    loop {
        let comments = cursor.take_comments();
        let line = cursor.next_code("field entry or `}.freeze`")?;
        if line == "}.freeze" {
            reject_unowned(&comments, "end of FIELDS")?;
            break;
        }
        let entry = expect_suffix(&line, ",", "`name: :type,`")?;
        let (name, type_text) = entry.split_once(':').ok_or_else(|| {
            ParseError::new(format!(
                "Iron core v0: expected `name: :type,`, found `{line}`"
            ))
        })?;
        let symbol = type_text.trim().strip_prefix(':').ok_or_else(|| {
            ParseError::new(format!(
                "Ruby outside Iron core v0: field type must be a symbol in `{line}`"
            ))
        })?;
        fields.push(Field {
            comments,
            name: name.trim().to_string(),
            ty: parse_ruby_type(symbol)?,
        });
    }
    let accessors: Vec<String> = fields
        .iter()
        .map(|field| format!(":{}", field.name))
        .collect();
    cursor.expect_code(
        &format!("attr_accessor {}", accessors.join(", ")),
        "attr_accessor line matching FIELDS",
    )?;

    let mut filters = Vec::new();
    let mut sorts = Vec::new();
    let mut has_many = Vec::new();
    let mut belongs_to = None;
    loop {
        match cursor.peek_code() {
            Some(line) if line.starts_with("FILTERS = ") => {
                let line = cursor.next_code("FILTERS")?;
                filters = parse_symbol_list(&line, "FILTERS")?;
            }
            Some(line) if line.starts_with("SORTS = ") => {
                let line = cursor.next_code("SORTS")?;
                sorts = parse_symbol_list(&line, "SORTS")?;
            }
            Some(line) if line.starts_with("HAS_MANY = ") => {
                let line = cursor.next_code("HAS_MANY")?;
                has_many = parse_string_list(&line, "HAS_MANY")?;
            }
            Some(line) if line.starts_with("BELONGS_TO = ") => {
                let line = cursor.next_code("BELONGS_TO")?;
                belongs_to = Some(parse_belongs_to(&line)?);
            }
            _ => break,
        }
    }

    cursor.expect_code("def validate(records = [])", "validate method")?;
    let mut validation: Vec<Validation> = Vec::new();
    let mut pending: Option<(String, u32, String)> = None;
    let mut pending_range: Option<(String, i64, String)> = None;
    loop {
        let return_line = cursor.next_code("validation return")?;
        if return_line == "nil" {
            break;
        }
        let rest = expect_prefix(&return_line, "return ", "validation return")?;
        let (message, after) = split_leading_quoted(rest)?;
        let after = expect_prefix(after, " if ", "`return \"<message>\" if <condition>`")?;
        if let Some(field) = after.strip_suffix(".to_s.strip.empty?") {
            let field = field.trim();
            if pending.is_some() || pending_range.is_some() {
                return Err(ParseError::new(
                    "Ruby outside Iron core v0: a two-line validation rule needs its next line",
                ));
            }
            let default = validation_message(field);
            let custom = if message == default {
                None
            } else {
                crate::ast::validate_message_text(&message, "presence validation")?;
                Some(message.clone())
            };
            validation.push(Validation {
                field: field.to_string(),
                rule: ValidationRule::Presence,
                message: custom,
            });
        } else if let Some(check) = parse_length_check(after) {
            let (field, bound) = check?;
            if after.contains(".to_s.length < ") {
                if pending.is_some() || pending_range.is_some() {
                    return Err(ParseError::new(
                        "Ruby outside Iron core v0: a two-line validation rule needs its next line",
                    ));
                }
                pending = Some((field.to_string(), bound, message.clone()));
            } else {
                let Some((pending_field, min, lower_message)) = pending.take() else {
                    return Err(ParseError::new(
                        "Ruby outside Iron core v0: a length upper bound needs its lower bound line before it",
                    ));
                };
                if pending_field != field {
                    return Err(ParseError::new(format!(
                        "Ruby outside Iron core v0: length lower bound names `{pending_field}` but the upper bound names `{field}`"
                    )));
                }
                let short_default = length_short_message(field, min);
                let long_default = length_long_message(field, bound);
                let custom = if lower_message == short_default && message == long_default {
                    None
                } else {
                    if lower_message != message {
                        return Err(ParseError::new(
                            "Ruby outside Iron core v0: a length rule uses one message for both bounds",
                        ));
                    }
                    crate::ast::validate_message_text(&message, "length validation")?;
                    Some(message.clone())
                };
                validation.push(Validation {
                    field: field.to_string(),
                    rule: ValidationRule::Length { min, max: bound },
                    message: custom,
                });
            }
        } else if let Some(check) = parse_range_check(after) {
            let (field, bound) = check?;
            if after.contains(" < ") {
                if pending.is_some() || pending_range.is_some() {
                    return Err(ParseError::new(
                        "Ruby outside Iron core v0: a two-line validation rule needs its next line",
                    ));
                }
                pending_range = Some((field.to_string(), bound, message.clone()));
            } else {
                let Some((pending_field, min, lower_message)) = pending_range.take() else {
                    return Err(ParseError::new(
                        "Ruby outside Iron core v0: a range upper bound needs its lower bound line before it",
                    ));
                };
                if pending_field != field {
                    return Err(ParseError::new(format!(
                        "Ruby outside Iron core v0: range lower bound names `{pending_field}` but the upper bound names `{field}`"
                    )));
                }
                let short_default = range_short_message(field, min);
                let long_default = range_long_message(field, bound);
                let custom = if lower_message == short_default && message == long_default {
                    None
                } else {
                    if lower_message != message {
                        return Err(ParseError::new(
                            "Ruby outside Iron core v0: a range rule uses one message for both bounds",
                        ));
                    }
                    crate::ast::validate_message_text(&message, "range validation")?;
                    Some(message.clone())
                };
                validation.push(Validation {
                    field: field.to_string(),
                    rule: ValidationRule::Range { min, max: bound },
                    message: custom,
                });
            }
        } else if let Some(rest) = after.strip_prefix("records.any? { |item| item.") {
            if pending.is_some() || pending_range.is_some() {
                return Err(ParseError::new(
                    "Ruby outside Iron core v0: a two-line validation rule needs its next line",
                ));
            }
            let Some((field, tail)) = rest.split_once(" == ") else {
                return Err(ParseError::new(format!(
                    "Ruby outside Iron core v0: unsupported unique condition in `{return_line}`"
                )));
            };
            if tail != format!("{field} && item.id != id }}") {
                return Err(ParseError::new(format!(
                    "Ruby outside Iron core v0: unsupported unique condition in `{return_line}`"
                )));
            }
            let default = unique_message(field);
            let custom = if message == default {
                None
            } else {
                crate::ast::validate_message_text(&message, "unique validation")?;
                Some(message.clone())
            };
            validation.push(Validation {
                field: field.to_string(),
                rule: ValidationRule::Unique,
                message: custom,
            });
        } else {
            return Err(ParseError::new(format!(
                "Ruby outside Iron core v0: unsupported validation condition in `{return_line}`"
            )));
        }
    }
    if let Some((pending_field, _, _)) = pending {
        return Err(ParseError::new(format!(
            "Ruby outside Iron core v0: length lower bound for `{pending_field}` needs its upper bound next"
        )));
    }
    if let Some((pending_field, _, _)) = pending_range {
        return Err(ParseError::new(format!(
            "Ruby outside Iron core v0: range lower bound for `{pending_field}` needs its upper bound next"
        )));
    }
    cursor.expect_code("end", "validate method end")?;
    cursor.expect_code("end", "model class end")?;

    let resource_comments = cursor.take_comments();
    let line = cursor.next_code("RESOURCE declaration")?;
    let (const_name, rest) = line
        .strip_prefix("RESOURCE_")
        .and_then(|rest| rest.split_once(" = { segment: "))
        .ok_or_else(|| {
            ParseError::new(format!(
                "Iron core v0: expected `RESOURCE_<SEGMENT> = {{ segment: \"...\", controller: \"...\" }}.freeze`, found `{line}`"
            ))
        })?;
    let (segment, after) = split_leading_quoted(rest)?;
    if const_name != segment.to_ascii_uppercase() {
        return Err(ParseError::new(format!(
            "Ruby outside Iron core v0: resource constant must be `RESOURCE_{}`, found `RESOURCE_{const_name}`",
            segment.to_ascii_uppercase()
        )));
    }
    let after = expect_prefix(after, ", controller: ", "RESOURCE controller")?;
    let (controller, after) = split_leading_quoted(after)?;
    if after.trim() != "}.freeze" {
        return Err(ParseError::new(format!(
            "Iron core v0: expected `RESOURCE_<SEGMENT> = {{ segment: \"...\", controller: \"...\" }}.freeze`, found `{line}`"
        )));
    }
    let resource = Resource {
        comments: resource_comments,
        segment,
        controller,
    };

    let controller_comments = cursor.take_comments();
    let line = cursor.next_code("controller class")?;
    let controller_name = expect_prefix(&line, "class ", "`class <Controller>`")?
        .trim()
        .to_string();
    cursor.expect_code(
        &format!("MODEL = {model_name}"),
        "controller MODEL constant",
    )?;
    let html = match cursor.peek_code().as_deref() {
        Some("RESPOND_HTML = true") => {
            cursor.next_code("RESPOND_HTML")?;
            true
        }
        Some("RESPOND_HTML = false") => {
            cursor.next_code("RESPOND_HTML")?;
            false
        }
        _ => false,
    };
    cursor.expect_code("def initialize", "controller initialize")?;
    cursor.expect_code("@records = []", "controller initialize")?;
    cursor.expect_code("@next_id = 1", "controller initialize")?;
    cursor.expect_code("end", "controller initialize end")?;

    let not_found = format!(
        "return {{ status: 404, error: {} }} unless {{}}",
        quote_double(&crate::ast::not_found_message(&model_name))
    );
    let mut actions = Vec::new();
    loop {
        match cursor.peek_code_past_comments() {
            None => {
                let comments = cursor.take_comments();
                reject_unowned(&comments, "end of controller")?;
                break;
            }
            Some(next) if next.starts_with("class ") => break,
            _ => {}
        }
        let comments = cursor.take_comments();
        let line = cursor.next_code("controller method or class end")?;
        if line == "end" {
            reject_unowned(&comments, "controller class end")?;
            break;
        }
        let signature = line.strip_prefix("def ").ok_or_else(|| {
            ParseError::new(format!(
                "Ruby outside Iron core v0: unsupported line `{line}` in the controller"
            ))
        })?;
        let kind = match signature {
            "index(limit = 100, offset = 0)" => {
                cursor.expect_code(
                    "{ status: 200, body: @records.drop(offset).first(limit) }",
                    "action index body",
                )?;
                ActionKind::Index
            }
            "show(id)" => {
                cursor.expect_code(
                    "record = @records.find { |item| item.id == id }",
                    "action show body",
                )?;
                cursor.expect_code(
                    &not_found.replace("{}", "record"),
                    "action show missing record",
                )?;
                cursor.expect_code("{ status: 200, body: record }", "action show body")?;
                ActionKind::Show
            }
            "create(record)" => {
                cursor.expect_code("error = record.validate(@records)", "action create body")?;
                cursor.expect_code(
                    "return { status: 422, error: error } if error",
                    "action create body",
                )?;
                cursor.expect_code("record.id = @next_id", "action create body")?;
                cursor.expect_code("@next_id += 1", "action create body")?;
                cursor.expect_code("@records << record", "action create body")?;
                cursor.expect_code("{ status: 201, body: record }", "action create body")?;
                ActionKind::Create
            }
            "update(id, record)" => {
                cursor.expect_code(
                    "index = @records.index { |item| item.id == id }",
                    "action update body",
                )?;
                cursor.expect_code(
                    &not_found.replace("{}", "index"),
                    "action update missing record",
                )?;
                let condition = if cursor
                    .peek_code()
                    .map(|line| line.starts_with("if @records[index]."))
                    .unwrap_or(false)
                {
                    let if_line = cursor.next_code("update condition")?;
                    let (field, value) = parse_condition(&if_line, "update")?;
                    let reject_line = cursor.next_code("update reject")?;
                    let reject_rest = expect_prefix(
                        &reject_line,
                        "return { status: ",
                        "`return { status: <status>, error: \"<message>\" }`",
                    )?;
                    let (reject_status, reject_message) = parse_status_and_message(
                        reject_rest,
                        "return { status: <status>, error: \"<message>\" }",
                    )?;
                    cursor.expect_code("end", "update condition end")?;
                    Some(Condition {
                        field,
                        value,
                        reject_status,
                        reject_message,
                    })
                } else {
                    None
                };
                cursor.expect_code("record.id = id", "action update body")?;
                cursor.expect_code("error = record.validate(@records)", "action update body")?;
                cursor.expect_code(
                    "return { status: 422, error: error } if error",
                    "action update body",
                )?;
                cursor.expect_code("@records[index] = record", "action update body")?;
                cursor.expect_code("{ status: 200, body: record }", "action update body")?;
                ActionKind::Update(condition)
            }
            "destroy(id)" => {
                cursor.expect_code(
                    "index = @records.index { |item| item.id == id }",
                    "action destroy body",
                )?;
                cursor.expect_code(
                    &not_found.replace("{}", "index"),
                    "action destroy missing record",
                )?;
                let if_line = cursor.next_code("destroy condition")?;
                let (field, value) = parse_condition(&if_line, "destroy")?;
                let reject_line = cursor.next_code("destroy reject")?;
                let reject_rest = expect_prefix(
                    &reject_line,
                    "return { status: ",
                    "`return { status: <status>, error: \"<message>\" }`",
                )?;
                let (reject_status, reject_message) = parse_status_and_message(
                    reject_rest,
                    "return { status: <status>, error: \"<message>\" }",
                )?;
                cursor.expect_code("end", "destroy condition end")?;
                cursor.expect_code("@records.delete_at(index)", "action destroy body")?;
                cursor.expect_code("{ status: 204 }", "action destroy body")?;
                ActionKind::Destroy(Condition {
                    field,
                    value,
                    reject_status,
                    reject_message,
                })
            }
            other => {
                return Err(ParseError::new(format!(
                    "Ruby outside Iron core v0: method `{other}` is not supported"
                )))
            }
        };
        cursor.expect_code("end", "method end")?;
        actions.push(Action { comments, kind });
    }

    Ok(Unit {
        model: Model {
            comments: model_comments,
            name: model_name.clone(),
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
            name: controller_name,
            model: model_name,
            actions,
            html,
        },
    })
}

pub fn parse(source: &str) -> Result<Program, ParseError> {
    let eof_line = source.lines().count();
    let mut cursor = Cursor::new(tokenize_hash_source(source, "Ruby")?, eof_line);
    let program =
        parse_program(&mut cursor).map_err(|error| error.with_line_fallback(cursor.last_line()))?;
    program.validate()?;
    Ok(program)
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
    out.push_str(&format!("class {}\n", model.name));
    out.push_str("  FIELDS = {\n");
    for field in &model.fields {
        push_comments(&mut out, "    ", &field.comments, "#");
        out.push_str(&format!("    {}: :{},\n", field.name, field.ty.ruby_name()));
    }
    out.push_str("  }.freeze\n\n");
    let accessors: Vec<String> = model
        .fields
        .iter()
        .map(|field| format!(":{}", field.name))
        .collect();
    out.push_str(&format!("  attr_accessor {}\n", accessors.join(", ")));
    if !model.filters.is_empty() {
        let items: Vec<String> = model
            .filters
            .iter()
            .map(|field| format!(":{field}"))
            .collect();
        out.push_str(&format!("  FILTERS = [{}].freeze\n", items.join(", ")));
    }
    if !model.sorts.is_empty() {
        let items: Vec<String> = model
            .sorts
            .iter()
            .map(|field| format!(":{field}"))
            .collect();
        out.push_str(&format!("  SORTS = [{}].freeze\n", items.join(", ")));
    }
    if !model.has_many.is_empty() {
        let items: Vec<String> = model
            .has_many
            .iter()
            .map(|parent| quote_double(parent))
            .collect();
        out.push_str(&format!("  HAS_MANY = [{}].freeze\n", items.join(", ")));
    }
    if let Some(relation) = &model.belongs_to {
        out.push_str(&format!(
            "  BELONGS_TO = {{ model: {}, field: :{}, on_delete: :{} }}.freeze\n",
            quote_double(&relation.model),
            relation.field,
            relation.on_delete.up_name()
        ));
    }
    out.push('\n');
    out.push_str("  def validate(records = [])\n");
    for validation in &model.validation {
        let message = validation.text();
        match &validation.rule {
            ValidationRule::Presence => out.push_str(&format!(
                "    return {} if {}.to_s.strip.empty?\n",
                quote_double(&message),
                validation.field
            )),
            ValidationRule::Length { min, max } => {
                let short = validation
                    .message
                    .clone()
                    .unwrap_or_else(|| length_short_message(&validation.field, *min));
                let long = validation
                    .message
                    .clone()
                    .unwrap_or_else(|| length_long_message(&validation.field, *max));
                out.push_str(&format!(
                    "    return {} if {}.to_s.length < {min}\n    return {} if {}.to_s.length > {max}\n",
                    quote_double(&short),
                    validation.field,
                    quote_double(&long),
                    validation.field
                ));
            }
            ValidationRule::Unique => out.push_str(&format!(
                "    return {} if records.any? {{ |item| item.{field} == {field} && item.id != id }}\n",
                quote_double(&message),
                field = validation.field
            )),
            ValidationRule::Range { min, max } => {
                let short = validation
                    .message
                    .clone()
                    .unwrap_or_else(|| range_short_message(&validation.field, *min));
                let long = validation
                    .message
                    .clone()
                    .unwrap_or_else(|| range_long_message(&validation.field, *max));
                out.push_str(&format!(
                    "    return {} if {} < {min}\n    return {} if {} > {max}\n",
                    quote_double(&short),
                    validation.field,
                    quote_double(&long),
                    validation.field
                ));
            }
        }
    }
    out.push_str("    nil\n  end\nend\n\n");

    push_comments(&mut out, "", &resource.comments, "#");
    out.push_str(&format!(
        "RESOURCE_{} = {{ segment: {}, controller: {} }}.freeze\n\n",
        resource.segment.to_ascii_uppercase(),
        quote_double(&resource.segment),
        quote_double(&resource.controller)
    ));

    push_comments(&mut out, "", &controller.comments, "#");
    out.push_str(&format!("class {}\n", controller.name));
    out.push_str(&format!("  MODEL = {}\n", model.name));
    if controller.html {
        out.push_str("  RESPOND_HTML = true\n");
    }
    out.push_str("  def initialize\n    @records = []\n    @next_id = 1\n  end\n");

    let not_found = quote_double(&crate::ast::not_found_message(&model.name));
    for action in &controller.actions {
        out.push('\n');
        push_comments(&mut out, "  ", &action.comments, "#");
        match &action.kind {
            ActionKind::Index => {
                out.push_str(
                    "  def index(limit = 100, offset = 0)\n    { status: 200, body: @records.drop(offset).first(limit) }\n  end\n",
                );
            }
            ActionKind::Show => {
                out.push_str("  def show(id)\n");
                out.push_str("    record = @records.find { |item| item.id == id }\n");
                out.push_str(&format!(
                    "    return {{ status: 404, error: {not_found} }} unless record\n"
                ));
                out.push_str("    { status: 200, body: record }\n  end\n");
            }
            ActionKind::Create => {
                out.push_str("  def create(record)\n");
                out.push_str("    error = record.validate(@records)\n");
                out.push_str("    return { status: 422, error: error } if error\n");
                out.push_str("    record.id = @next_id\n");
                out.push_str("    @next_id += 1\n");
                out.push_str("    @records << record\n");
                out.push_str("    { status: 201, body: record }\n  end\n");
            }
            ActionKind::Update(condition) => {
                out.push_str("  def update(id, record)\n");
                out.push_str("    index = @records.index { |item| item.id == id }\n");
                out.push_str(&format!(
                    "    return {{ status: 404, error: {not_found} }} unless index\n"
                ));
                if let Some(condition) = condition {
                    out.push_str(&format!(
                        "    if @records[index].{} == {}\n",
                        condition.field,
                        format_literal(&condition.value)
                    ));
                    out.push_str(&format!(
                        "      return {{ status: {}, error: {} }}\n",
                        condition.reject_status,
                        quote_double(&condition.reject_message)
                    ));
                    out.push_str("    end\n");
                }
                out.push_str("    record.id = id\n");
                out.push_str("    error = record.validate(@records)\n");
                out.push_str("    return { status: 422, error: error } if error\n");
                out.push_str("    @records[index] = record\n");
                out.push_str("    { status: 200, body: record }\n  end\n");
            }
            ActionKind::Destroy(condition) => {
                out.push_str("  def destroy(id)\n");
                out.push_str("    index = @records.index { |item| item.id == id }\n");
                out.push_str(&format!(
                    "    return {{ status: 404, error: {not_found} }} unless index\n"
                ));
                out.push_str(&format!(
                    "    if @records[index].{} == {}\n",
                    condition.field,
                    format_literal(&condition.value)
                ));
                out.push_str(&format!(
                    "      return {{ status: {}, error: {} }}\n",
                    condition.reject_status,
                    quote_double(&condition.reject_message)
                ));
                out.push_str("    end\n");
                out.push_str("    @records.delete_at(index)\n");
                out.push_str("    { status: 204 }\n  end\n");
            }
        }
    }
    out.push_str("end\n");
    out
}
