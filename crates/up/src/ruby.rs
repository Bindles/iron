//! Plain Ruby subset: classes, constants and methods, with no metaprogramming.

use crate::ast::{
    format_literal, validation_message, Action, ActionKind, Controller, DestroyCondition, Field,
    FieldType, Model, ParseError, Program, Resource, Validation, ValidationRule,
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

pub fn parse(source: &str) -> Result<Program, ParseError> {
    let eof_line = source.lines().count();
    let mut cursor = Cursor::new(tokenize_hash_source(source, "Ruby")?, eof_line);
    let program =
        parse_program(&mut cursor).map_err(|error| error.with_line_fallback(cursor.last_line()))?;
    program.validate()?;
    Ok(program)
}

fn parse_program(cursor: &mut Cursor) -> Result<Program, ParseError> {
    let (program_comments, forced) = cursor.take_program_comments();
    let model_comments = Cursor::model_comments(forced, cursor);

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

    cursor.expect_code("def validate", "validate method")?;
    let return_line = cursor.next_code("validation return")?;
    let rest = expect_prefix(&return_line, "return ", "validation return")?;
    let (message, after) = split_leading_quoted(rest)?;
    let after = expect_prefix(after, " if ", "`if <field>.to_s.strip.empty?`")?;
    let field_name = expect_suffix(
        after,
        ".to_s.strip.empty?",
        "`if <field>.to_s.strip.empty?`",
    )?
    .trim()
    .to_string();
    if message != validation_message(&field_name) {
        return Err(ParseError::new(format!(
            "Ruby outside Iron core v0: validation message must be `{}`",
            validation_message(&field_name)
        )));
    }
    cursor.expect_code("nil", "validate method end")?;
    cursor.expect_code("end", "validate method end")?;
    cursor.expect_code("end", "model class end")?;

    let resource_comments = cursor.take_comments();
    let line = cursor.next_code("RESOURCE declaration")?;
    let rest = expect_prefix(
        &line,
        "RESOURCE = { segment: ",
        "`RESOURCE = { segment: \"...\", controller: \"...\" }.freeze`",
    )?;
    let (segment, after) = split_leading_quoted(rest)?;
    let after = expect_prefix(after, ", controller: ", "RESOURCE controller")?;
    let (controller, after) = split_leading_quoted(after)?;
    if after.trim() != "}.freeze" {
        return Err(ParseError::new(format!(
            "Iron core v0: expected `RESOURCE = {{ segment: \"...\", controller: \"...\" }}.freeze`, found `{line}`"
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
            "index" => {
                cursor.expect_code("{ status: 200, body: @records }", "action index body")?;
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
                cursor.expect_code("error = record.validate", "action create body")?;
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
                cursor.expect_code("record.id = id", "action update body")?;
                cursor.expect_code("error = record.validate", "action update body")?;
                cursor.expect_code(
                    "return { status: 422, error: error } if error",
                    "action update body",
                )?;
                cursor.expect_code("@records[index] = record", "action update body")?;
                cursor.expect_code("{ status: 200, body: record }", "action update body")?;
                ActionKind::Update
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
                let condition = expect_prefix(
                    &if_line,
                    "if @records[index].",
                    "`if @records[index].<field> == <literal>`",
                )?;
                let (field, literal_text) = condition.split_once(" == ").ok_or_else(|| {
                    ParseError::new(format!(
                        "Iron core v0: expected `if @records[index].<field> == <literal>`, found `{if_line}`"
                    ))
                })?;
                let value = parse_line_literal(literal_text, false)?;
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
                ActionKind::Destroy(DestroyCondition {
                    field: field.trim().to_string(),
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
    out.push_str(&format!("class {}\n", program.model.name));
    out.push_str("  FIELDS = {\n");
    for field in &program.model.fields {
        push_comments(&mut out, "    ", &field.comments, "#");
        out.push_str(&format!("    {}: :{},\n", field.name, field.ty.ruby_name()));
    }
    out.push_str("  }.freeze\n\n");
    let accessors: Vec<String> = program
        .model
        .fields
        .iter()
        .map(|field| format!(":{}", field.name))
        .collect();
    out.push_str(&format!("  attr_accessor {}\n\n", accessors.join(", ")));
    out.push_str("  def validate\n");
    out.push_str(&format!(
        "    return {} if {}.to_s.strip.empty?\n",
        quote_double(&validation_message(&program.model.validation.field)),
        program.model.validation.field
    ));
    out.push_str("    nil\n  end\nend\n\n");

    push_comments(&mut out, "", &program.resource.comments, "#");
    out.push_str(&format!(
        "RESOURCE = {{ segment: {}, controller: {} }}.freeze\n\n",
        quote_double(&program.resource.segment),
        quote_double(&program.resource.controller)
    ));

    push_comments(&mut out, "", &program.controller.comments, "#");
    out.push_str(&format!("class {}\n", program.controller.name));
    out.push_str("  def initialize\n    @records = []\n    @next_id = 1\n  end\n");

    let not_found = quote_double(&crate::ast::not_found_message(&program.model.name));
    for action in &program.controller.actions {
        out.push('\n');
        push_comments(&mut out, "  ", &action.comments, "#");
        match &action.kind {
            ActionKind::Index => {
                out.push_str("  def index\n    { status: 200, body: @records }\n  end\n");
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
                out.push_str("    error = record.validate\n");
                out.push_str("    return { status: 422, error: error } if error\n");
                out.push_str("    record.id = @next_id\n");
                out.push_str("    @next_id += 1\n");
                out.push_str("    @records << record\n");
                out.push_str("    { status: 201, body: record }\n  end\n");
            }
            ActionKind::Update => {
                out.push_str("  def update(id, record)\n");
                out.push_str("    index = @records.index { |item| item.id == id }\n");
                out.push_str(&format!(
                    "    return {{ status: 404, error: {not_found} }} unless index\n"
                ));
                out.push_str("    record.id = id\n");
                out.push_str("    error = record.validate\n");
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
    Ok(out)
}
