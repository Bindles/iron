//! Plain Python subset: annotated classes and methods, with no metaprogramming.

use crate::ast::{
    format_literal_upper_bool, length_long_message, length_short_message, range_long_message,
    range_short_message, unique_message, validation_message, Action, ActionKind, BelongsTo,
    Condition, Controller, DeleteRule, Field, FieldType, Literal, Model, ParseError, Program,
    Resource, Unit, Validation, ValidationRule,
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

fn parse_string_list(line: &str, name: &str) -> Result<Vec<String>, ParseError> {
    let prefix = format!("{name} = [");
    let rest = line
        .strip_prefix(&prefix)
        .and_then(|rest| rest.strip_suffix(']'))
        .ok_or_else(|| {
            ParseError::new(format!(
                "Iron core v0: expected `{name} = [\"value\"]`, found `{line}`"
            ))
        })?;
    let mut inner = rest;
    let mut items = Vec::new();
    loop {
        if inner.is_empty() {
            break;
        }
        let (item, after) = split_leading_quoted(inner)?;
        items.push(item);
        if let Some(rest) = after.strip_prefix(", ") {
            inner = rest;
        } else if after.is_empty() {
            inner = after;
        } else {
            return Err(ParseError::new(format!(
                "Iron core v0: expected `{name} = [\"value\"]`, found `{line}`"
            )));
        }
    }
    Ok(items)
}

fn parse_belongs_to(line: &str) -> Result<BelongsTo, ParseError> {
    let rest = line
        .strip_prefix("BELONGS_TO = {\"model\": ")
        .ok_or_else(|| {
            ParseError::new(
                "Iron core v0: expected `BELONGS_TO = {\"model\": \"...\", \"field\": \"...\", \"on_delete\": \"...\"}`",
            )
        })?;
    let (parent, rest) = split_leading_quoted(rest)?;
    let rest = rest.strip_prefix(", \"field\": ").ok_or_else(|| {
        ParseError::new("Iron core v0: expected `BELONGS_TO = {\"model\": ..., \"field\": ..., \"on_delete\": ...}`")
    })?;
    let (field, rest) = split_leading_quoted(rest)?;
    let rest = rest.strip_prefix(", \"on_delete\": ").ok_or_else(|| {
        ParseError::new("Iron core v0: expected `BELONGS_TO = {\"model\": ..., \"field\": ..., \"on_delete\": ...}`")
    })?;
    let (rule, after) = split_leading_quoted(rest)?;
    if after.trim() != "}" {
        return Err(ParseError::new(
            "Iron core v0: expected `BELONGS_TO = {\"model\": ..., \"field\": ..., \"on_delete\": ...}`",
        ));
    }
    let on_delete = match rule.as_str() {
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
        field,
        on_delete,
    })
}

fn parse_condition(line: &str) -> Result<(String, Literal), ParseError> {
    let rest = expect_prefix(
        line,
        "if self.records[index].",
        "`if self.records[index].<field> == <literal>:`",
    )?;
    let rest = expect_suffix(rest, ":", "`if self.records[index].<field> == <literal>:`")?;
    let (field, literal_text) = rest.split_once(" == ").ok_or_else(|| {
        ParseError::new(format!(
            "Iron core v0: expected `if self.records[index].<field> == <literal>:`, found `{line}`"
        ))
    })?;
    let value = parse_line_literal(literal_text, true)?;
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
        match cursor.peek_code() {
            Some(line)
                if line == "def validate(self, records=None):"
                    || line.starts_with("FILTERS = ")
                    || line.starts_with("SORTS = ")
                    || line.starts_with("HAS_MANY = ")
                    || line.starts_with("BELONGS_TO = ") =>
            {
                reject_unowned(&comments, "validate method")?;
                break;
            }
            _ => {}
        }
        let line = cursor.next_code("model field or validate method")?;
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

    let mut filters = Vec::new();
    let mut sorts = Vec::new();
    let mut has_many = Vec::new();
    let mut belongs_to = None;
    loop {
        match cursor.peek_code() {
            Some(line) if line.starts_with("FILTERS = ") => {
                let line = cursor.next_code("FILTERS")?;
                filters = parse_string_list(&line, "FILTERS")?;
            }
            Some(line) if line.starts_with("SORTS = ") => {
                let line = cursor.next_code("SORTS")?;
                sorts = parse_string_list(&line, "SORTS")?;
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

    cursor.expect_code("def validate(self, records=None):", "validate method")?;
    let mut validation: Vec<Validation> = Vec::new();
    let mut pending: Option<(String, u32, String)> = None;
    let mut pending_range: Option<(String, i64, String)> = None;
    let mut pending_unique = false;
    loop {
        let line = cursor.next_code("validation rule or return None")?;
        if line == "return None" {
            break;
        }
        if pending_unique {
            let message =
                parse_quoted_exact(expect_prefix(&line, "return ", "`return \"<message>\"`")?)?;
            pending_unique = false;
            let Some(last) = validation.last_mut() else {
                return Err(ParseError::new(
                    "Python outside Iron core v0: unique message without a condition",
                ));
            };
            let default = unique_message(&last.field);
            if message != default {
                crate::ast::validate_message_text(&message, "unique validation")?;
                last.message = Some(message);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("if not self.") {
            let field = rest.strip_suffix(".strip():").ok_or_else(|| {
                ParseError::new(format!(
                    "Python outside Iron core v0: unsupported validation condition `{line}`"
                ))
            })?;
            if pending.is_some() || pending_range.is_some() {
                return Err(ParseError::new(
                    "Python outside Iron core v0: a two-line validation rule needs its next line",
                ));
            }
            let message_line = cursor.next_code("validation message")?;
            let message = parse_quoted_exact(expect_prefix(
                &message_line,
                "return ",
                "`return \"<message>\"`",
            )?)?;
            let field = field.trim();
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
        } else if let Some(rest) = line.strip_prefix("if len(self.") {
            let rest = rest.strip_suffix(':').ok_or_else(|| {
                ParseError::new(format!(
                    "Python outside Iron core v0: unsupported validation condition `{line}`"
                ))
            })?;
            let (field, bound_text, is_lower) =
                if let Some((field, bound)) = rest.split_once(") < ") {
                    (field, bound, true)
                } else if let Some((field, bound)) = rest.split_once(") > ") {
                    (field, bound, false)
                } else {
                    return Err(ParseError::new(format!(
                        "Python outside Iron core v0: unsupported validation condition `{line}`"
                    )));
                };
            let bound: u32 = bound_text.parse().map_err(|_| {
                ParseError::new(format!("Iron core v0: invalid length bound `{bound_text}`"))
            })?;
            let message_line = cursor.next_code("validation message")?;
            let message = parse_quoted_exact(expect_prefix(
                &message_line,
                "return ",
                "`return \"<message>\"`",
            )?)?;
            let field = field.trim();
            if is_lower {
                if pending.is_some() || pending_range.is_some() {
                    return Err(ParseError::new(
                        "Python outside Iron core v0: a two-line validation rule needs its next line",
                    ));
                }
                pending = Some((field.to_string(), bound, message));
            } else {
                let Some((pending_field, min, lower_message)) = pending.take() else {
                    return Err(ParseError::new(
                        "Python outside Iron core v0: a length upper bound needs its lower bound before it",
                    ));
                };
                if pending_field != field {
                    return Err(ParseError::new(format!(
                        "Python outside Iron core v0: length lower bound names `{pending_field}` but the upper bound names `{field}`"
                    )));
                }
                let short_default = length_short_message(field, min);
                let long_default = length_long_message(field, bound);
                let custom = if lower_message == short_default && message == long_default {
                    None
                } else {
                    if lower_message != message {
                        return Err(ParseError::new(
                            "Python outside Iron core v0: a length rule uses one message for both bounds",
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
        } else if let Some(rest) = line.strip_prefix("if any(item.") {
            if pending.is_some() || pending_range.is_some() {
                return Err(ParseError::new(
                    "Python outside Iron core v0: a two-line validation rule needs its next line",
                ));
            }
            let rest = rest.strip_suffix(':').ok_or_else(|| {
                ParseError::new(format!(
                    "Python outside Iron core v0: unsupported validation condition `{line}`"
                ))
            })?;
            let Some((field, tail)) = rest.split_once(" == self.") else {
                return Err(ParseError::new(format!(
                    "Python outside Iron core v0: unsupported unique condition `{line}`"
                )));
            };
            if tail != format!("{field} and item.id != self.id for item in records or [])") {
                return Err(ParseError::new(format!(
                    "Python outside Iron core v0: unsupported unique condition `{line}`"
                )));
            }
            validation.push(Validation {
                field: field.to_string(),
                rule: ValidationRule::Unique,
                message: None,
            });
            pending_unique = true;
        } else if let Some(rest) = line.strip_prefix("if self.") {
            let rest = rest.strip_suffix(':').ok_or_else(|| {
                ParseError::new(format!(
                    "Python outside Iron core v0: unsupported validation condition `{line}`"
                ))
            })?;
            if rest.starts_with("records") || rest.contains(" for ") {
                return Err(ParseError::new(format!(
                    "Python outside Iron core v0: unsupported validation condition `{line}`"
                )));
            }
            let (field, bound_text, is_lower) = if let Some((field, bound)) = rest.split_once(" < ")
            {
                (field, bound, true)
            } else if let Some((field, bound)) = rest.split_once(" > ") {
                (field, bound, false)
            } else {
                return Err(ParseError::new(format!(
                    "Python outside Iron core v0: unsupported validation condition `{line}`"
                )));
            };
            if field.contains('.') {
                return Err(ParseError::new(format!(
                    "Python outside Iron core v0: unsupported validation condition `{line}`"
                )));
            }
            let bound: i64 = bound_text.parse().map_err(|_| {
                ParseError::new(format!("Iron core v0: invalid range bound `{bound_text}`"))
            })?;
            let message_line = cursor.next_code("validation message")?;
            let message = parse_quoted_exact(expect_prefix(
                &message_line,
                "return ",
                "`return \"<message>\"`",
            )?)?;
            let field = field.trim();
            if is_lower {
                if pending.is_some() || pending_range.is_some() {
                    return Err(ParseError::new(
                        "Python outside Iron core v0: a two-line validation rule needs its next line",
                    ));
                }
                pending_range = Some((field.to_string(), bound, message));
            } else {
                let Some((pending_field, min, lower_message)) = pending_range.take() else {
                    return Err(ParseError::new(
                        "Python outside Iron core v0: a range upper bound needs its lower bound before it",
                    ));
                };
                if pending_field != field {
                    return Err(ParseError::new(format!(
                        "Python outside Iron core v0: range lower bound names `{pending_field}` but the upper bound names `{field}`"
                    )));
                }
                let short_default = range_short_message(field, min);
                let long_default = range_long_message(field, bound);
                let custom = if lower_message == short_default && message == long_default {
                    None
                } else {
                    if lower_message != message {
                        return Err(ParseError::new(
                            "Python outside Iron core v0: a range rule uses one message for both bounds",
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
        } else {
            return Err(ParseError::new(format!(
                "Python outside Iron core v0: unsupported validation condition `{line}`"
            )));
        }
    }
    if pending_unique {
        return Err(ParseError::new(
            "Python outside Iron core v0: a unique condition needs its message line next",
        ));
    }
    if let Some((pending_field, _, _)) = pending {
        return Err(ParseError::new(format!(
            "Python outside Iron core v0: a length lower bound for `{pending_field}` needs its upper bound next"
        )));
    }
    if let Some((pending_field, _, _)) = pending_range {
        return Err(ParseError::new(format!(
            "Python outside Iron core v0: a range lower bound for `{pending_field}` needs its upper bound next"
        )));
    }

    let resource_comments = cursor.take_comments();
    let line = cursor.next_code("RESOURCE declaration")?;
    let (const_name, rest) = line
        .strip_prefix("RESOURCE_")
        .and_then(|rest| rest.split_once(" = {\"segment\": "))
        .ok_or_else(|| {
            ParseError::new(format!(
                "Iron core v0: expected `RESOURCE_<SEGMENT> = {{\"segment\": \"...\", \"controller\": \"...\"}}`, found `{line}`"
            ))
        })?;
    let (segment, after) = split_leading_quoted(rest)?;
    if const_name != segment.to_ascii_uppercase() {
        return Err(ParseError::new(format!(
            "Python outside Iron core v0: resource constant must be `RESOURCE_{}`, found `RESOURCE_{const_name}`",
            segment.to_ascii_uppercase()
        )));
    }
    let after = expect_prefix(after, ", \"controller\": ", "RESOURCE controller")?;
    let (controller, after) = split_leading_quoted(after)?;
    if after.trim() != "}" {
        return Err(ParseError::new(format!(
            "Iron core v0: expected `RESOURCE_<SEGMENT> = {{\"segment\": \"...\", \"controller\": \"...\"}}`, found `{line}`"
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
    cursor.expect_code(
        &format!("MODEL = {model_name}"),
        "controller MODEL constant",
    )?;
    let html = match cursor.peek_code().as_deref() {
        Some("RESPOND_HTML = True") => {
            cursor.next_code("RESPOND_HTML")?;
            true
        }
        Some("RESPOND_HTML = False") => {
            cursor.next_code("RESPOND_HTML")?;
            false
        }
        _ => false,
    };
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
        let line = cursor.next_code("controller method")?;
        let signature = line.strip_prefix("def ").ok_or_else(|| {
            ParseError::new(format!(
                "Python outside Iron core v0: unsupported line `{line}` in the controller"
            ))
        })?;
        let kind = match signature {
            "index(self, limit=100, offset=0):" => {
                cursor.expect_code(
                    "return {\"status\": 200, \"body\": self.records[offset:offset + limit]}",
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
                cursor.expect_code(
                    "error = record.validate(self.records)",
                    "action create body",
                )?;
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
                let condition = if cursor
                    .peek_code()
                    .map(|line| line.starts_with("if self.records[index]."))
                    .unwrap_or(false)
                {
                    let if_line = cursor.next_code("update condition")?;
                    let (field, value) = parse_condition(&if_line)?;
                    let reject_line = cursor.next_code("update reject")?;
                    let reject_rest = expect_prefix(
                        &reject_line,
                        "return {\"status\": ",
                        "`return {\"status\": <status>, \"error\": \"<message>\"}`",
                    )?;
                    let (reject_status, reject_message) = parse_status_and_message(
                        reject_rest,
                        "return {\"status\": <status>, \"error\": \"<message>\"}",
                    )?;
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
                cursor.expect_code(
                    "error = record.validate(self.records)",
                    "action update body",
                )?;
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
                ActionKind::Update(condition)
            }
            "destroy(self, id):" => {
                cursor.expect_code(index_expression, "action destroy body")?;
                cursor.expect_code("if index is None:", "action destroy body")?;
                cursor.expect_code(&not_found, "action destroy missing record")?;
                let if_line = cursor.next_code("destroy condition")?;
                let (field, value) = parse_condition(&if_line)?;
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
                ActionKind::Destroy(Condition {
                    field,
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
    let mut cursor = Cursor::new(tokenize_hash_source(source, "Python")?, eof_line);
    let program =
        parse_program(&mut cursor).map_err(|error| error.with_line_fallback(cursor.last_line()))?;
    program.validate()?;
    let canonical = print(&program)?;
    check_python_indentation(source, &canonical)?;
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
    out.push_str(&format!("class {}:\n", model.name));
    for field in &model.fields {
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
    if !model.filters.is_empty() {
        let items: Vec<String> = model.filters.iter().map(|f| quote_double(f)).collect();
        out.push_str(&format!("    FILTERS = [{}]\n", items.join(", ")));
    }
    if !model.sorts.is_empty() {
        let items: Vec<String> = model.sorts.iter().map(|f| quote_double(f)).collect();
        out.push_str(&format!("    SORTS = [{}]\n", items.join(", ")));
    }
    if !model.has_many.is_empty() {
        let items: Vec<String> = model.has_many.iter().map(|f| quote_double(f)).collect();
        out.push_str(&format!("    HAS_MANY = [{}]\n", items.join(", ")));
    }
    if let Some(relation) = &model.belongs_to {
        out.push_str(&format!(
            "    BELONGS_TO = {{\"model\": {}, \"field\": {}, \"on_delete\": {}}}\n",
            quote_double(&relation.model),
            quote_double(&relation.field),
            quote_double(relation.on_delete.up_name())
        ));
    }
    out.push('\n');
    out.push_str("    def validate(self, records=None):\n");
    for validation in &model.validation {
        let message = validation.text();
        match &validation.rule {
            ValidationRule::Presence => {
                out.push_str(&format!(
                    "        if not self.{}.strip():\n            return {}\n",
                    validation.field,
                    quote_double(&message)
                ));
            }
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
                    "        if len(self.{field}) < {min}:\n            return {short}\n        if len(self.{field}) > {max}:\n            return {long}\n",
                    field = validation.field,
                    short = quote_double(&short),
                    long = quote_double(&long),
                ));
            }
            ValidationRule::Unique => {
                out.push_str(&format!(
                    "        if any(item.{field} == self.{field} and item.id != self.id for item in records or []):\n            return {}\n",
                    quote_double(&message),
                    field = validation.field
                ));
            }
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
                    "        if self.{field} < {min}:\n            return {short}\n        if self.{field} > {max}:\n            return {long}\n",
                    field = validation.field,
                    short = quote_double(&short),
                    long = quote_double(&long),
                ));
            }
        }
    }
    out.push_str("        return None\n\n");

    push_comments(&mut out, "", &resource.comments, "#");
    out.push_str(&format!(
        "RESOURCE_{} = {{\"segment\": {}, \"controller\": {}}}\n\n",
        resource.segment.to_ascii_uppercase(),
        quote_double(&resource.segment),
        quote_double(&resource.controller)
    ));

    push_comments(&mut out, "", &controller.comments, "#");
    out.push_str(&format!("class {}:\n", controller.name));
    out.push_str(&format!("    MODEL = {}\n", model.name));
    if controller.html {
        out.push_str("    RESPOND_HTML = True\n");
    }
    out.push_str("    def __init__(self):\n        self.records = []\n        self.next_id = 1\n");

    let not_found = quote_double(&crate::ast::not_found_message(&model.name));
    let index_expression =
        "index = next((index for index, item in enumerate(self.records) if item.id == id), None)";
    for action in &controller.actions {
        out.push('\n');
        push_comments(&mut out, "    ", &action.comments, "#");
        match &action.kind {
            ActionKind::Index => {
                out.push_str("    def index(self, limit=100, offset=0):\n        return {\"status\": 200, \"body\": self.records[offset:offset + limit]}\n");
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
                out.push_str("        error = record.validate(self.records)\n");
                out.push_str("        if error is not None:\n");
                out.push_str("            return {\"status\": 422, \"error\": error}\n");
                out.push_str("        record.id = self.next_id\n");
                out.push_str("        self.next_id += 1\n");
                out.push_str("        self.records.append(record)\n");
                out.push_str("        return {\"status\": 201, \"body\": record}\n");
            }
            ActionKind::Update(condition) => {
                out.push_str("    def update(self, id, record):\n");
                out.push_str(&format!("        {index_expression}\n"));
                out.push_str("        if index is None:\n");
                out.push_str(&format!(
                    "            return {{\"status\": 404, \"error\": {not_found}}}\n"
                ));
                if let Some(condition) = condition {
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
                }
                out.push_str("        record.id = id\n");
                out.push_str("        error = record.validate(self.records)\n");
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
    out
}
