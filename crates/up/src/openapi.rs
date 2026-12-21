//! OpenAPI 3.1 document printed from the core tree.

use serde_json::{json, Map, Value};

use crate::ast::{
    format_literal, Condition, FieldType, Model, ParseError, Program, Unit, ValidationRule,
};

fn error_response(description: &str) -> Value {
    json!({
        "description": description,
        "content": {
            "application/json": {
                "schema": { "$ref": "#/components/schemas/Error" }
            }
        }
    })
}

fn model_ref(model: &str) -> Value {
    json!({ "$ref": format!("#/components/schemas/{model}") })
}

fn model_schema(model: &Model) -> Value {
    let mut properties = Map::new();
    for field in &model.fields {
        let mut schema = match field.ty {
            FieldType::Integer => json!({ "type": "integer" }),
            FieldType::String => json!({ "type": "string" }),
            FieldType::Boolean => json!({ "type": "boolean" }),
        };
        for validation in &model.validation {
            if validation.field != field.name {
                continue;
            }
            match validation.rule {
                ValidationRule::Presence => {
                    schema["x-iron-presence"] = Value::Bool(true);
                }
                ValidationRule::Length { min, max } => {
                    schema["minLength"] = json!(min);
                    schema["maxLength"] = json!(max);
                }
                ValidationRule::Range { min, max } => {
                    schema["minimum"] = json!(min);
                    schema["maximum"] = json!(max);
                }
                ValidationRule::Unique => {
                    schema["x-iron-unique"] = Value::Bool(true);
                }
            }
        }
        properties.insert(field.name.clone(), schema);
    }
    let required: Vec<Value> = model
        .fields
        .iter()
        .map(|field| Value::String(field.name.clone()))
        .collect();
    json!({
        "type": "object",
        "required": required,
        "properties": Value::Object(properties),
        "additionalProperties": false,
        "x-iron-id-assigned": true
    })
}

/// Schema for a create or update request body: every field except `id`, which
/// the store assigns (a body that contains `id` is refused with 400).
fn model_input_schema(model: &Model) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for field in &model.fields {
        if field.name == "id" {
            continue;
        }
        let mut schema = match field.ty {
            FieldType::Integer => json!({ "type": "integer" }),
            FieldType::String => json!({ "type": "string" }),
            FieldType::Boolean => json!({ "type": "boolean" }),
        };
        for validation in &model.validation {
            if validation.field != field.name {
                continue;
            }
            match validation.rule {
                ValidationRule::Presence => {
                    schema["x-iron-presence"] = Value::Bool(true);
                }
                ValidationRule::Length { min, max } => {
                    schema["minLength"] = json!(min);
                    schema["maxLength"] = json!(max);
                }
                ValidationRule::Range { min, max } => {
                    schema["minimum"] = json!(min);
                    schema["maximum"] = json!(max);
                }
                ValidationRule::Unique => {
                    schema["x-iron-unique"] = Value::Bool(true);
                }
            }
        }
        properties.insert(field.name.clone(), schema);
        required.push(Value::String(field.name.clone()));
    }
    json!({
        "type": "object",
        "required": required,
        "properties": Value::Object(properties),
        "additionalProperties": false
    })
}

fn guard_note(action: &str, condition: &Condition) -> String {
    format!(
        "{action} is rejected with status {} and message {} when the stored `{}` equals {} (checked before validation).",
        condition.reject_status,
        crate::line::quote_double(&condition.reject_message),
        condition.field,
        format_literal(&condition.value)
    )
}

fn add_guard_response(responses: &mut Map<String, Value>, condition: &Condition) {
    let key = condition.reject_status.to_string();
    responses.entry(key).or_insert_with(|| {
        error_response(&format!(
            "rejected by the guard: {}",
            condition.reject_message
        ))
    });
}

fn list_parameters(model: &Model) -> Value {
    let mut parameters = vec![
        json!({
            "name": "limit",
            "in": "query",
            "required": false,
            "description": "Page size from 1 to 100. Default 100.",
            "schema": { "type": "integer", "minimum": 1, "maximum": 100, "default": 100 }
        }),
        json!({
            "name": "offset",
            "in": "query",
            "required": false,
            "description": "Records to skip, in sorted order, then ascending id. Default 0.",
            "schema": { "type": "integer", "minimum": 0, "default": 0 }
        }),
    ];
    for name in &model.filters {
        let field = model.field(name).expect("validated filters name a field");
        parameters.push(json!({
            "name": name,
            "in": "query",
            "required": false,
            "description": format!("Exact-match filter on `{name}`; filters combine with AND."),
            "schema": { "type": field.ty.up_name() }
        }));
    }
    if !model.sorts.is_empty() {
        parameters.push(json!({
            "name": "sort",
            "in": "query",
            "required": false,
            "description": format!("Sort field, one of: {}. Ties break on ascending id.", model.sorts.join(", ")),
            "schema": { "type": "string", "enum": model.sorts }
        }));
        parameters.push(json!({
            "name": "order",
            "in": "query",
            "required": false,
            "description": "Sort direction for `sort`, asc or desc. Default asc.",
            "schema": { "type": "string", "enum": ["asc", "desc"], "default": "asc" }
        }));
    }
    Value::Array(parameters)
}

fn id_parameter() -> Value {
    json!({
        "name": "id",
        "in": "path",
        "required": true,
        "schema": { "type": "integer" }
    })
}

fn collection_path(unit: &Unit) -> Value {
    let model = &unit.model;
    let controller = &unit.controller;
    json!({
        "get": {
            "operationId": format!("{}_index", controller.name),
            "summary": format!("List {} records in sorted order, then ascending id", model.name),
            "parameters": list_parameters(model),
            "responses": {
                "200": {
                    "description": format!("A page of {} records", model.name),
                    "content": { "application/json": { "schema": { "type": "array", "items": model_ref(&model.name) } } }
                },
                "400": error_response("invalid query: unknown or duplicate parameter, an unknown filter or sort, a bad filter value, or a limit outside 1 to 100"),
                "500": error_response("core store failure")
            }
        },
        "post": {
            "operationId": format!("{}_create", controller.name),
            "summary": format!("Create a {}", model.name),
            "requestBody": {
                "required": true,
                "content": { "application/json": { "schema": model_input_schema(model) } }
            },
            "responses": {
                "201": {
                    "description": format!("The stored {}", model.name),
                    "content": { "application/json": { "schema": model_ref(&model.name) } }
                },
                "400": error_response("invalid body: malformed JSON, an id, an unknown field, a missing field or a wrong type"),
                "422": error_response("validation failed: the first failing rule's message"),
                "500": error_response("core store failure")
            }
        }
    })
}

fn member_path(program: &Program, unit: &Unit) -> Value {
    let model = &unit.model;
    let controller = &unit.controller;
    let mut update_responses = Map::new();
    update_responses.insert(
        "200".to_string(),
        json!({
            "description": format!("The updated {}", model.name),
            "content": { "application/json": { "schema": model_ref(&model.name) } }
        }),
    );
    update_responses.insert(
        "400".to_string(),
        error_response("invalid id or invalid body"),
    );
    update_responses.insert(
        "404".to_string(),
        error_response(&crate::ast::not_found_message(&model.name)),
    );
    update_responses.insert(
        "422".to_string(),
        error_response("validation failed: the first failing rule's message, including a unique duplicate or missing parent"),
    );
    let mut update_description = format!("Update a {} (PATCH and PUT).", model.name);
    if let Some(condition) = unit.update_condition() {
        update_description.push(' ');
        update_description.push_str(&guard_note("Update", condition));
        add_guard_response(&mut update_responses, condition);
    }
    update_responses.insert("500".to_string(), error_response("core store failure"));

    let mut delete_responses = Map::new();
    delete_responses.insert(
        "204".to_string(),
        json!({ "description": "The record was deleted" }),
    );
    delete_responses.insert("400".to_string(), error_response("invalid id"));
    delete_responses.insert(
        "404".to_string(),
        error_response(&crate::ast::not_found_message(&model.name)),
    );
    let destroy = unit.destroy_condition();
    add_guard_response(&mut delete_responses, destroy);
    let mut delete_description =
        format!("Delete a {}. {}", model.name, guard_note("Delete", destroy));
    for child in &model.has_many {
        let child_unit = program
            .units
            .iter()
            .find(|unit| unit.model.name == *child)
            .expect("validated has_many names a child model");
        let relation = child_unit
            .model
            .belongs_to
            .as_ref()
            .expect("validated has_many child has belongs_to");
        match relation.on_delete {
            crate::ast::DeleteRule::Restrict => {
                delete_description.push_str(&format!(
                    " Refused with 409 when {} records reference it.",
                    child
                ));
                delete_responses.insert(
                    "409".to_string(),
                    error_response(&crate::ast::restrict_message(&model.name, child)),
                );
            }
            crate::ast::DeleteRule::Cascade => {
                delete_description.push_str(&format!(" Deletes related {} records too.", child));
            }
        }
    }
    delete_responses.insert("500".to_string(), error_response("core store failure"));

    let update_operation = json!({
        "operationId": format!("{}_update", controller.name),
        "summary": format!("Update a {}", model.name),
        "description": update_description,
        "parameters": [id_parameter()],
        "requestBody": {
            "required": true,
            "content": { "application/json": { "schema": model_input_schema(model) } }
        },
        "responses": Value::Object(update_responses)
    });

    json!({
        "get": {
            "operationId": format!("{}_show", controller.name),
            "summary": format!("Show one {}", model.name),
            "parameters": [id_parameter()],
            "responses": {
                "200": {
                    "description": format!("The {}", model.name),
                    "content": { "application/json": { "schema": model_ref(&model.name) } }
                },
                "400": error_response("invalid id"),
                "404": error_response(&crate::ast::not_found_message(&model.name)),
                "500": error_response("core store failure")
            }
        },
        "patch": update_operation.clone(),
        "put": update_operation,
        "delete": {
            "operationId": format!("{}_destroy", controller.name),
            "summary": format!("Delete a {}", model.name),
            "description": delete_description,
            "parameters": [id_parameter()],
            "responses": Value::Object(delete_responses)
        }
    })
}

/// Build the OpenAPI 3.1 document for a validated core program.
pub fn document(program: &Program) -> Result<Value, ParseError> {
    program.validate()?;
    let mut schemas = Map::new();
    let mut paths = Map::new();
    for unit in &program.units {
        schemas.insert(unit.model.name.clone(), model_schema(&unit.model));
        let segment = &unit.resource.segment;
        paths.insert(format!("/{segment}"), collection_path(unit));
        paths.insert(format!("/{segment}/{{id}}"), member_path(program, unit));
    }
    schemas.insert(
        "Error".to_string(),
        json!({
            "type": "object",
            "required": ["error"],
            "properties": { "error": { "type": "string" } },
            "additionalProperties": false
        }),
    );
    Ok(json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Iron core app",
            "version": crate::version(),
            "description": "Printed from core/app.up by `iron core openapi`."
        },
        "paths": Value::Object(paths),
        "components": { "schemas": Value::Object(schemas) }
    }))
}

/// The pretty-printed OpenAPI document.
pub fn to_string_pretty(program: &Program) -> Result<String, ParseError> {
    let value = document(program)?;
    let mut text = serde_json::to_string_pretty(&value).map_err(|error| {
        ParseError::new(format!("could not print the OpenAPI document: {error}"))
    })?;
    text.push('\n');
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::{blog_program, catalog_program};

    #[test]
    fn request_bodies_omit_the_store_assigned_id() {
        let program = blog_program();
        let document = document(&program).unwrap();
        for operation in [
            &document["paths"]["/posts"]["post"],
            &document["paths"]["/posts/{id}"]["patch"],
            &document["paths"]["/posts/{id}"]["put"],
        ] {
            let schema = &operation["requestBody"]["content"]["application/json"]["schema"];
            assert_eq!(schema["type"], "object", "{schema}");
            assert!(schema.get("$ref").is_none(), "{schema}");
            assert!(schema["properties"].get("id").is_none(), "{schema}");
            assert_eq!(schema["properties"]["title"]["type"], "string");
            assert_eq!(schema["properties"]["title"]["x-iron-presence"], true);
            assert_eq!(schema["required"], json!(["title", "published"]));
            assert_eq!(schema["additionalProperties"], false);
            assert!(schema.get("x-iron-id-assigned").is_none());
        }
        // Responses still use the stored-record schema with id.
        let post = &document["components"]["schemas"]["Post"];
        assert_eq!(post["required"], json!(["id", "title", "published"]));
        assert_eq!(post["x-iron-id-assigned"], true);
        assert_eq!(
            document["paths"]["/posts"]["post"]["responses"]["201"]["content"]["application/json"]
                ["schema"]["$ref"],
            "#/components/schemas/Post"
        );
    }

    #[test]
    fn a_multi_unit_document_carries_every_path_and_the_length_bounds() {
        let program = catalog_program();
        let document = document(&program).unwrap();
        assert!(document["paths"]["/posts"].is_object());
        assert!(document["paths"]["/comments"].is_object());
        assert!(document["components"]["schemas"]["Comment"].is_object());
        let patch = &document["paths"]["/comments/{id}"]["patch"];
        assert!(
            patch["description"]
                .as_str()
                .unwrap()
                .contains("rejected with status 423"),
            "{patch}"
        );
        assert_eq!(
            patch["requestBody"]["content"]["application/json"]["schema"]["required"],
            json!(["body", "pinned"])
        );
    }
}
