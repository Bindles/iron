//! Validation for the shared I-02 assets: JSON schemas, fixture spec and cases.
//!
//! These tests use a small draft 2020-12 JSON Schema subset that covers every
//! keyword used by `conformance/schema/*.schema.json`. No extra dependency is
//! needed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use iron_conformance::{
    load_cases_dir, parse_case, CaseStatus, Report, ReportCase, Summary, When, DEFAULT_CLOCK,
    FIXTURE_SPEC_VERSION,
};
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates directory")
        .parent()
        .expect("repository root")
        .to_path_buf()
}

fn conformance_path(parts: &[&str]) -> PathBuf {
    let mut path = repo_root();
    path.push("conformance");
    for part in parts {
        path.push(part);
    }
    path
}

fn read_json(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|error| {
        panic!("cannot read {}: {error}", path.display());
    });
    serde_json::from_str(&text).unwrap_or_else(|error| {
        panic!("{} is not valid JSON: {error}", path.display());
    })
}

fn collect_json_files(directory: &Path, output: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", directory.display()));
    for entry in entries {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            collect_json_files(&path, output);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
            output.push(path);
        }
    }
}

struct SchemaValidator<'a> {
    root: &'a Value,
}

impl<'a> SchemaValidator<'a> {
    fn new(root: &'a Value) -> Self {
        Self { root }
    }

    fn validate(&self, schema: &Value, instance: &Value) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        self.validate_at(schema, instance, "$", &mut errors);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    fn is_valid(&self, schema: &Value, instance: &Value) -> bool {
        let mut errors = Vec::new();
        self.validate_at(schema, instance, "$", &mut errors);
        errors.is_empty()
    }

    fn resolve_ref(&self, reference: &str) -> &'a Value {
        assert!(
            reference.starts_with("#/"),
            "only local JSON pointers are used, got `{reference}`"
        );
        let pointer = reference.trim_start_matches('#');
        let mut current = self.root;
        for segment in pointer.split('/').filter(|part| !part.is_empty()) {
            let decoded = segment.replace("~1", "/").replace("~0", "~");
            current = current
                .get(&decoded)
                .unwrap_or_else(|| panic!("unresolved $ref `{reference}`"));
        }
        current
    }

    fn validate_at(&self, schema: &Value, instance: &Value, path: &str, errors: &mut Vec<String>) {
        let map = match schema {
            Value::Bool(true) => return,
            Value::Bool(false) => {
                errors.push(format!("{path}: false schema"));
                return;
            }
            Value::Object(map) => map,
            other => panic!("schema must be an object or boolean, got {other}"),
        };

        if let Some(Value::String(reference)) = map.get("$ref") {
            let target = self.resolve_ref(reference);
            self.validate_at(target, instance, path, errors);
        }

        if let Some(type_value) = map.get("type") {
            let allowed: Vec<&str> = match type_value {
                Value::String(kind) => vec![kind.as_str()],
                Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
                other => panic!("unsupported type value {other}"),
            };
            if !allowed.iter().any(|kind| matches_type(instance, kind)) {
                errors.push(format!(
                    "{path}: expected type {:?}, got {}",
                    allowed,
                    instance_kind(instance)
                ));
                return;
            }
        }

        if let Some(expected) = map.get("const") {
            if instance != expected {
                errors.push(format!("{path}: expected const {expected}, got {instance}"));
            }
        }
        if let Some(Value::Array(options)) = map.get("enum") {
            if !options.iter().any(|option| option == instance) {
                errors.push(format!("{path}: value {instance} is not in the enum"));
            }
        }

        if let Value::String(text) = instance {
            if let Some(Value::String(pattern)) = map.get("pattern") {
                let regex = Regex::new(pattern)
                    .unwrap_or_else(|error| panic!("bad pattern `{pattern}`: {error}"));
                if !regex.is_match(text) {
                    errors.push(format!(
                        "{path}: `{text}` does not match pattern `{pattern}`"
                    ));
                }
            }
            let length = text.chars().count() as u64;
            if let Some(Value::Number(min)) = map.get("minLength") {
                if length < min.as_u64().unwrap_or(0) {
                    errors.push(format!("{path}: string is shorter than {min}"));
                }
            }
            if let Some(Value::Number(max)) = map.get("maxLength") {
                if length > max.as_u64().unwrap_or(u64::MAX) {
                    errors.push(format!("{path}: string is longer than {max}"));
                }
            }
        }

        if let Value::Number(number) = instance {
            let value = number.as_f64().unwrap_or(0.0);
            if let Some(Value::Number(min)) = map.get("minimum") {
                if value < min.as_f64().unwrap_or(f64::MIN) {
                    errors.push(format!("{path}: {number} is less than minimum {min}"));
                }
            }
            if let Some(Value::Number(max)) = map.get("maximum") {
                if value > max.as_f64().unwrap_or(f64::MAX) {
                    errors.push(format!("{path}: {number} is greater than maximum {max}"));
                }
            }
        }

        if let Value::Object(object) = instance {
            let mut covered: BTreeSet<String> = BTreeSet::new();
            if let Some(Value::Object(properties)) = map.get("properties") {
                for (key, subschema) in properties {
                    if let Some(value) = object.get(key) {
                        covered.insert(key.clone());
                        self.validate_at(subschema, value, &format!("{path}.{key}"), errors);
                    }
                }
            }
            if let Some(Value::Object(pattern_properties)) = map.get("patternProperties") {
                for (pattern, subschema) in pattern_properties {
                    let regex = Regex::new(pattern)
                        .unwrap_or_else(|error| panic!("bad pattern `{pattern}`: {error}"));
                    for (key, value) in object {
                        if regex.is_match(key) {
                            covered.insert(key.clone());
                            self.validate_at(subschema, value, &format!("{path}.{key}"), errors);
                        }
                    }
                }
            }
            if let Some(Value::Array(required)) = map.get("required") {
                for key in required.iter().filter_map(Value::as_str) {
                    if !object.contains_key(key) {
                        errors.push(format!("{path}: missing required property `{key}`"));
                    }
                }
            }
            if let Some(name_schema) = map.get("propertyNames") {
                for key in object.keys() {
                    self.validate_at(
                        name_schema,
                        &Value::String(key.clone()),
                        &format!("{path}.<key {key}>"),
                        errors,
                    );
                }
            }
            if let Some(additional) = map.get("additionalProperties") {
                for (key, value) in object {
                    if covered.contains(key) {
                        continue;
                    }
                    match additional {
                        Value::Bool(true) => {}
                        Value::Bool(false) => {
                            errors.push(format!("{path}: unexpected property `{key}`"));
                        }
                        subschema => {
                            self.validate_at(subschema, value, &format!("{path}.{key}"), errors);
                        }
                    }
                }
            }
            let property_count = object.len() as u64;
            if let Some(Value::Number(min)) = map.get("minProperties") {
                if property_count < min.as_u64().unwrap_or(0) {
                    errors.push(format!("{path}: fewer than {min} properties"));
                }
            }
            if let Some(Value::Number(max)) = map.get("maxProperties") {
                if property_count > max.as_u64().unwrap_or(u64::MAX) {
                    errors.push(format!("{path}: more than {max} properties"));
                }
            }
        }

        if let Value::Array(items) = instance {
            if let Some(item_schema) = map.get("items") {
                for (index, item) in items.iter().enumerate() {
                    self.validate_at(item_schema, item, &format!("{path}[{index}]"), errors);
                }
            }
            if let Some(Value::Number(min)) = map.get("minItems") {
                if (items.len() as u64) < min.as_u64().unwrap_or(0) {
                    errors.push(format!("{path}: fewer than {min} items"));
                }
            }
            if let Some(max) = map.get("maxItems") {
                if items.len() as u64 > max.as_u64().unwrap_or(u64::MAX) {
                    errors.push(format!("{path}: more than {max} items"));
                }
            }
            if let Some(contains) = map.get("contains") {
                if !items.iter().any(|item| self.is_valid(contains, item)) {
                    errors.push(format!("{path}: no item matches the `contains` schema"));
                }
            }
        }

        if let Some(Value::Array(all_of)) = map.get("allOf") {
            for subschema in all_of {
                self.validate_at(subschema, instance, path, errors);
            }
        }
        if let Some(Value::Array(any_of)) = map.get("anyOf") {
            if !any_of
                .iter()
                .any(|subschema| self.is_valid(subschema, instance))
            {
                errors.push(format!("{path}: does not match any `anyOf` branch"));
            }
        }
        if let Some(Value::Array(one_of)) = map.get("oneOf") {
            let count = one_of
                .iter()
                .filter(|subschema| self.is_valid(subschema, instance))
                .count();
            if count != 1 {
                errors.push(format!(
                    "{path}: matches {count} `oneOf` branches (expected exactly 1)"
                ));
            }
        }
        if let Some(not_schema) = map.get("not") {
            if self.is_valid(not_schema, instance) {
                errors.push(format!("{path}: matches the `not` schema"));
            }
        }
        if let Some(if_schema) = map.get("if") {
            if self.is_valid(if_schema, instance) {
                if let Some(then_schema) = map.get("then") {
                    self.validate_at(then_schema, instance, path, errors);
                }
            } else if let Some(else_schema) = map.get("else") {
                self.validate_at(else_schema, instance, path, errors);
            }
        }
    }
}

fn matches_type(instance: &Value, kind: &str) -> bool {
    match kind {
        "object" => instance.is_object(),
        "array" => instance.is_array(),
        "string" => instance.is_string(),
        "integer" => instance.as_i64().is_some() || instance.as_u64().is_some(),
        "number" => instance.is_number(),
        "boolean" => instance.is_boolean(),
        "null" => instance.is_null(),
        other => panic!("unsupported type `{other}`"),
    }
}

fn instance_kind(instance: &Value) -> &'static str {
    match instance {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_i64() || number.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[test]
fn shared_cases_match_the_case_schema_and_load() {
    let case_schema = read_json(&conformance_path(&["schema", "case.schema.json"]));
    let validator = SchemaValidator::new(&case_schema);
    let cases_dir = conformance_path(&["cases"]);
    let mut files = Vec::new();
    collect_json_files(&cases_dir, &mut files);
    files.sort();
    assert!(
        files.len() >= 20,
        "expected the shared ORM and HTTP cases, found {} files",
        files.len()
    );

    let mut ids = BTreeSet::new();
    let mut file_ids = BTreeSet::new();
    for file in &files {
        let value = read_json(file);
        if let Err(errors) = validator.validate(&case_schema, &value) {
            panic!(
                "{} does not match case.schema.json:\n{}",
                file.display(),
                errors.join("\n")
            );
        }
        let case = parse_case(value).unwrap_or_else(|error| {
            panic!("{} is rejected by the case loader: {error}", file.display());
        });
        assert!(
            ids.insert(case.id.clone()),
            "duplicate shared case id `{}` in {}",
            case.id,
            file.display()
        );
        file_ids.insert(case.id.clone());
        assert!(!case.feature.trim().is_empty());
        assert!(!case.steps.is_empty());
    }

    let loaded = load_cases_dir(&cases_dir).expect("shared cases load through the public loader");
    assert_eq!(loaded.len(), files.len());
    let loaded_ids: BTreeSet<String> = loaded.iter().map(|case| case.id.clone()).collect();
    assert_eq!(loaded_ids, file_ids);

    let core = loaded
        .iter()
        .filter(|case| case.level.as_str() == "core")
        .count();
    let extended = loaded
        .iter()
        .filter(|case| case.level.as_str() == "extended")
        .count();
    assert!(core >= 18, "expected core cases, found {core}");
    assert_eq!(extended, 1, "expected one extended SQL case");
    assert!(loaded.iter().any(|case| {
        case.id == "orm.save.creates_post_then_reads_it" && case.level.as_str() == "core"
    }));
    assert!(loaded.iter().any(|case| {
        case.id == "orm.posts.http_creates_and_reads_post" && case.level.as_str() == "core"
    }));
    for id in [
        "auth.session.register_session_token_lifecycle",
        "auth.login.csrf_and_bad_password",
        "auth.csrf.required_on_login",
        "auth.throttle.ip_spray_is_throttled",
    ] {
        assert!(
            loaded
                .iter()
                .any(|case| case.id == id && case.level.as_str() == "core"),
            "expected ported auth case `{id}` at core level"
        );
    }
    for id in [
        "auth.register.validation_errors",
        "auth.register.duplicate_email",
        "auth.register.json_signs_in",
        "auth.recoverable.unknown_email_no_mail",
        "auth.recoverable.reset_password",
        "auth.recoverable.invalid_token",
        "auth.confirmable.confirmed_email_no_mail",
        "auth.confirmable.invalid_token",
        "auth.confirmable.positive_confirmation",
        "auth.lockable.unlocked_email_no_mail",
        "auth.lockable.invalid_token",
        "auth.lockable.positive_unlock",
        "auth.rememberable.remember_flag",
        "auth.rememberable.unchecked_no_flag",
        "auth.trackable.sign_in_counters",
        "auth.timeoutable.session_timeout",
    ] {
        assert!(
            loaded
                .iter()
                .any(|case| case.id == id && case.level.as_str() == "core"),
            "expected Devise auth case `{id}` at core level"
        );
    }
    for id in [
        "orm.rails.persistence.create_post",
        "orm.rails.persistence.update_post",
        "orm.rails.persistence.destroy_post",
        "orm.rails.timestamps.update_changed_record",
        "orm.rails.relations.order_limit_offset",
        "orm.rails.relations.descending_order",
        "orm.rails.relations.where_hash_conditions",
        "orm.rails.associations.has_many_default_order",
        "orm.rails.associations.has_many_where_hash",
        "orm.rails.associations.has_many_through_desc_order",
        "orm.rails.associations.belongs_to_after_foreign_key_change",
        "orm.rails.validations.presence",
        "orm.rails.validations.uniqueness",
        "orm.rails.validations.belongs_to_presence",
    ] {
        assert!(
            loaded
                .iter()
                .any(|case| case.id == id && case.level.as_str() == "core"),
            "expected Rails ORM case `{id}` at core level"
        );
    }
    for id in [
        "audit.record.fields_and_request_id",
        "audit.diff.top_level_field_changes",
        "audit.validation.rejects_empty_labels_and_fields",
        "audit.list.filters_by_subject",
        "audit.history.restore_and_replay",
    ] {
        assert!(
            loaded
                .iter()
                .any(|case| case.id == id && case.level.as_str() == "core"),
            "expected audit case `{id}` at core level"
        );
    }
    for id in [
        "flags.define.upsert_and_list",
        "flags.evaluate.precedence_and_reasons",
        "flags.kill_switch.overrides_all",
        "flags.rollout.stable_buckets",
        "flags.validation.rejects_invalid_definitions",
    ] {
        assert!(
            loaded
                .iter()
                .any(|case| case.id == id && case.level.as_str() == "core"),
            "expected flags case `{id}` at core level"
        );
    }
    for id in [
        "tenancy.registry.crud_and_validation",
        "tenancy.resolve.host_path_and_precedence",
        "tenancy.isolation.private_items",
        "tenancy.validation.rejects_bad_payloads",
        "tenancy.resolve.path_and_errors",
    ] {
        assert!(
            loaded
                .iter()
                .any(|case| case.id == id && case.level.as_str() == "core"),
            "expected tenancy case `{id}` at core level"
        );
    }
    for id in [
        "webhooks.signing.endpoint_event_and_signature",
        "webhooks.verify.signature_and_replay_guard",
        "webhooks.delivery.retry_schedule_and_in_flight",
        "webhooks.delivery.terminal_and_replay",
        "webhooks.validation.capacity_order_and_reset",
    ] {
        assert!(
            loaded
                .iter()
                .any(|case| case.id == id && case.level.as_str() == "core"),
            "expected webhooks case `{id}` at core level"
        );
    }
    for id in [
        "media.upload.metadata_and_retrieval",
        "media.variant.generate_and_dedupe",
        "media.signed_url.create_verify_and_expiry",
        "media.assets.delete_validation_and_errors",
        "media.validation.policy_capacity_and_reset",
    ] {
        assert!(
            loaded
                .iter()
                .any(|case| case.id == id && case.level.as_str() == "core"),
            "expected media case `{id}` at core level"
        );
    }
    for id in [
        "storage.blob.put_get_delete_and_round_trip",
        "storage.signed_url.verify_and_expiry",
        "storage.local_adapter.round_trip_and_reset",
    ] {
        assert!(
            loaded
                .iter()
                .any(|case| case.id == id && case.level.as_str() == "core"),
            "expected storage case `{id}` at core level"
        );
    }
    for id in [
        "jobs.queue.enqueue_run_and_reopen",
        "jobs.retry.attempts_discard_and_unknown",
        "jobs.scheduler.next_occurrences_and_zones",
        "jobs.scheduler.tick_missed_policies_and_restart",
        "jobs.scheduler.hook_failure_and_leader",
    ] {
        assert!(
            loaded
                .iter()
                .any(|case| case.id == id && case.level.as_str() == "core"),
            "expected jobs case `{id}` at core level"
        );
    }
    let sql = loaded
        .iter()
        .find(|case| case.id == "orm.sql.range_query")
        .expect("SQL range case exists");
    assert_eq!(sql.level.as_str(), "extended");
    assert!(sql
        .notes
        .as_deref()
        .is_some_and(|notes| !notes.trim().is_empty()));
    assert!(loaded
        .iter()
        .flat_map(|case| case.steps.iter())
        .any(|step| matches!(&step.when, When::Model(model) if model.op == iron_conformance::ModelOp::Sql)));

    // Every case file gets its own id and the canonical hash is a 64-digit hex digest.
    let mut sorted = loaded.clone();
    sorted.sort_by(|left, right| left.id.cmp(&right.id));
    let hash = iron_conformance::hash_cases(&sorted);
    assert_eq!(hash.len(), 64);
    assert!(hash.chars().all(|ch| ch.is_ascii_hexdigit()));
}

#[test]
fn case_schema_rejects_unknown_fields_and_unleveled_sql() {
    let case_schema = read_json(&conformance_path(&["schema", "case.schema.json"]));
    let validator = SchemaValidator::new(&case_schema);
    let base = json!({
        "schema": 1,
        "id": "orm.example.case",
        "feature": "orm.example",
        "level": "core",
        "steps": [{
            "when": { "kind": "model", "op": "count", "model": "Post" },
            "then": { "count": 3 }
        }]
    });
    validator
        .validate(&case_schema, &base)
        .expect("minimal case is valid");
    parse_case(base.clone()).expect("minimal case parses");

    let mut with_extensions = base.clone();
    with_extensions["x-note"] = json!("extension fields are allowed");
    with_extensions["steps"][0]["x-step"] = json!(true);
    with_extensions["steps"][0]["then"]["x-then"] = json!(true);
    validator
        .validate(&case_schema, &with_extensions)
        .expect("x- fields are allowed everywhere");
    parse_case(with_extensions).expect("x- fields parse");

    let mut unknown_top = base.clone();
    unknown_top["extra"] = json!(true);
    let errors = validator
        .validate(&case_schema, &unknown_top)
        .expect_err("unknown top-level field is rejected");
    assert!(
        errors
            .iter()
            .any(|error| error.contains("unexpected property `extra`")),
        "{errors:?}"
    );
    assert!(parse_case(unknown_top).is_err());

    let mut unknown_when = base.clone();
    unknown_when["steps"][0]["when"]["extra"] = json!(1);
    assert!(validator.validate(&case_schema, &unknown_when).is_err());
    assert!(parse_case(unknown_when).is_err());

    let mut unknown_then = base.clone();
    unknown_then["steps"][0]["then"]["extra"] = json!(true);
    assert!(validator.validate(&case_schema, &unknown_then).is_err());
    assert!(parse_case(unknown_then).is_err());

    let mut unknown_given = base.clone();
    unknown_given["given"] = json!({ "records": {}, "extra": true });
    assert!(validator.validate(&case_schema, &unknown_given).is_err());
    assert!(parse_case(unknown_given).is_err());

    let sql_step = json!({
        "when": { "kind": "model", "op": "sql", "statement": "SELECT id FROM posts", "binds": [] },
        "then": { "rows": [] }
    });
    let mut core_sql = base.clone();
    core_sql["id"] = json!("orm.example.core_sql");
    core_sql["steps"] = json!([sql_step]);
    let errors = validator
        .validate(&case_schema, &core_sql)
        .expect_err("sql step at core level is rejected");
    assert!(
        errors
            .iter()
            .any(|error| error.contains("level") || error.contains("notes")),
        "{errors:?}"
    );
    assert!(parse_case(core_sql.clone()).is_err());

    let mut extended_no_notes = core_sql.clone();
    extended_no_notes["id"] = json!("orm.example.extended_no_notes");
    extended_no_notes["level"] = json!("extended");
    let errors = validator
        .validate(&case_schema, &extended_no_notes)
        .expect_err("extended sql step needs notes");
    assert!(
        errors.iter().any(|error| error.contains("notes")),
        "{errors:?}"
    );
    assert!(parse_case(extended_no_notes.clone()).is_err());

    let mut blank_notes = extended_no_notes.clone();
    blank_notes["id"] = json!("orm.example.blank_notes");
    blank_notes["notes"] = json!("   ");
    assert!(validator.validate(&case_schema, &blank_notes).is_err());
    assert!(parse_case(blank_notes).is_err());

    let mut extended_ok = extended_no_notes;
    extended_ok["id"] = json!("orm.example.extended_sql");
    extended_ok["notes"] = json!("The where tree cannot express a range comparison.");
    validator
        .validate(&case_schema, &extended_ok)
        .expect("extended sql with notes is valid");
    parse_case(extended_ok).expect("extended sql with notes parses");

    let mut with_not_contains = base.clone();
    with_not_contains["steps"][0]["then"] =
        json!({ "body": { "not_contains": ["digest", "iron_api_"] } });
    validator
        .validate(&case_schema, &with_not_contains)
        .expect("body.not_contains is valid");
    parse_case(with_not_contains).expect("body.not_contains parses");

    let mut with_audit = base.clone();
    with_audit["steps"][0]["then"] = json!({ "audit": [] });
    validator
        .validate(&case_schema, &with_audit)
        .expect("then.audit is valid");
    parse_case(with_audit).expect("then.audit parses");

    let mut bad_audit = base.clone();
    bad_audit["steps"][0]["then"] = json!({ "audit": {} });
    assert!(validator.validate(&case_schema, &bad_audit).is_err());
    assert!(parse_case(bad_audit).is_err());

    let mut with_flags = base.clone();
    with_flags["steps"][0]["then"] = json!({ "flags": [] });
    validator
        .validate(&case_schema, &with_flags)
        .expect("then.flags is valid");
    parse_case(with_flags).expect("then.flags parses");

    let mut bad_flags = base.clone();
    bad_flags["steps"][0]["then"] = json!({ "flags": {} });
    assert!(validator.validate(&case_schema, &bad_flags).is_err());
    assert!(parse_case(bad_flags).is_err());

    let mut bad_not_contains = base.clone();
    bad_not_contains["steps"][0]["then"] = json!({ "body": { "not_contains": [] } });
    assert!(validator.validate(&case_schema, &bad_not_contains).is_err());
    assert!(parse_case(bad_not_contains).is_err());

    let mut bad_status = base.clone();
    bad_status["steps"][0]["then"] = json!({ "status": 99 });
    assert!(validator.validate(&case_schema, &bad_status).is_err());
    assert!(parse_case(bad_status).is_err());

    let mut empty_then = base.clone();
    empty_then["steps"][0]["then"] = json!({});
    assert!(validator.validate(&case_schema, &empty_then).is_err());
    assert!(parse_case(empty_then).is_err());

    let mut bad_id = base.clone();
    bad_id["id"] = json!("nodots");
    assert!(validator.validate(&case_schema, &bad_id).is_err());
    assert!(parse_case(bad_id).is_err());

    let mut bad_advance = base.clone();
    bad_advance["steps"][0]["advance"] = json!(-1);
    assert!(validator.validate(&case_schema, &bad_advance).is_err());
    assert!(parse_case(bad_advance).is_err());

    let mut bad_capture = base.clone();
    bad_capture["steps"][0]["capture"] = json!({ "token": { "from": "body.json.token" } });
    assert!(validator.validate(&case_schema, &bad_capture).is_err());
    assert!(parse_case(bad_capture).is_err());

    let mut replace_object = base.clone();
    replace_object["id"] = json!("orm.example.replace_object");
    replace_object["given"] = json!({
        "replace": {
            "comments": [{ "id": 150, "post_id": 11, "user_id": 1, "body": "Row" }]
        }
    });
    validator
        .validate(&case_schema, &replace_object)
        .expect("object replace form is valid");
    let parsed = parse_case(replace_object).expect("object replace form parses");
    let given = parsed.given.expect("given is present");
    assert_eq!(given.replace, vec!["comments".to_string()]);
    assert_eq!(given.records["comments"].len(), 1);

    let mut bad_replace = base;
    bad_replace["given"] = json!({ "replace": 5 });
    assert!(validator.validate(&case_schema, &bad_replace).is_err());
    assert!(parse_case(bad_replace).is_err());
}

#[test]
fn report_schema_accepts_runner_reports_and_extension_fields() {
    let report_schema = read_json(&conformance_path(&["schema", "report.schema.json"]));
    let validator = SchemaValidator::new(&report_schema);
    let hash = "0123456789abcdef".repeat(4);
    let report = Report {
        schema: 1,
        host: "fixture".to_string(),
        host_version: "0.1.0".to_string(),
        fixture_spec: 4,
        runner: "iron-conformance 0.1.0".to_string(),
        started: "2026-12-15T12:00:00Z".to_string(),
        cases_hash: hash,
        summary: Summary {
            total: 4,
            pass: 1,
            fail: 2,
            skip: 1,
        },
        cases: vec![
            ReportCase {
                id: "orm.find.returns_seeded_post".to_string(),
                status: CaseStatus::Pass,
                duration_ms: 2,
                step: Some(1),
                expected: None,
                actual: None,
                message: None,
            },
            ReportCase {
                id: "orm.save.validation_errors".to_string(),
                status: CaseStatus::Fail,
                duration_ms: 3,
                step: Some(1),
                expected: Some(json!({ "errors": {} })),
                actual: Some(json!({ "errors": { "title": ["can't be blank"] } })),
                message: Some("step 1: errors: mismatch".to_string()),
            },
            ReportCase {
                id: "orm.posts.http_creates_and_reads_post".to_string(),
                status: CaseStatus::Timeout,
                duration_ms: 2000,
                step: Some(2),
                expected: Some(json!({ "status": 200 })),
                actual: Some(Value::Null),
                message: Some("step 2: timeout: request timed out".to_string()),
            },
            ReportCase {
                id: "orm.sql.range_query".to_string(),
                status: CaseStatus::Skip,
                duration_ms: 0,
                step: None,
                expected: None,
                actual: None,
                message: Some("extended case not run".to_string()),
            },
        ],
    };
    let value = serde_json::to_value(&report).expect("report serializes");
    validator
        .validate(&report_schema, &value)
        .expect("runner report matches report.schema.json");

    let mut with_extensions = value.clone();
    with_extensions["host_extra"] = json!({ "anything": true });
    with_extensions["summary"]["duration_ms"] = json!(4);
    with_extensions["cases"][0]["note"] = json!("added later");
    validator
        .validate(&report_schema, &with_extensions)
        .expect("additive report fields are allowed");

    let mut missing_hash = value.clone();
    missing_hash.as_object_mut().unwrap().remove("cases_hash");
    assert!(validator.validate(&report_schema, &missing_hash).is_err());

    let mut missing_summary = value.clone();
    missing_summary.as_object_mut().unwrap().remove("summary");
    assert!(validator
        .validate(&report_schema, &missing_summary)
        .is_err());

    let mut bad_hash = value.clone();
    bad_hash["cases_hash"] = json!("ABC123");
    assert!(validator.validate(&report_schema, &bad_hash).is_err());

    let mut bad_started = value.clone();
    bad_started["started"] = json!("2026-12-15 12:00:00");
    assert!(validator.validate(&report_schema, &bad_started).is_err());

    let mut bad_status = value.clone();
    bad_status["cases"][1]["status"] = json!("error");
    assert!(validator.validate(&report_schema, &bad_status).is_err());

    let mut fail_without_expected = value.clone();
    fail_without_expected["cases"][1]
        .as_object_mut()
        .unwrap()
        .remove("expected");
    assert!(validator
        .validate(&report_schema, &fail_without_expected)
        .is_err());

    let mut timeout_without_actual = value.clone();
    timeout_without_actual["cases"][2]
        .as_object_mut()
        .unwrap()
        .remove("actual");
    assert!(validator
        .validate(&report_schema, &timeout_without_actual)
        .is_err());

    let mut fail_without_message = value.clone();
    fail_without_message["cases"][1]
        .as_object_mut()
        .unwrap()
        .remove("message");
    assert!(validator
        .validate(&report_schema, &fail_without_message)
        .is_err());

    let mut wrong_schema = value;
    wrong_schema["schema"] = json!(2);
    assert!(validator.validate(&report_schema, &wrong_schema).is_err());
}

fn tables_by_name(spec: &Value) -> BTreeMap<String, &Value> {
    spec["tables"]
        .as_array()
        .expect("tables array")
        .iter()
        .map(|table| {
            (
                table["name"].as_str().expect("table name").to_string(),
                table,
            )
        })
        .collect()
}

fn column_names(table: &Value) -> BTreeSet<String> {
    table["columns"]
        .as_array()
        .expect("columns array")
        .iter()
        .map(|column| column["name"].as_str().expect("column name").to_string())
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join("")
}

fn route_pattern(path: &str) -> Regex {
    let mut pattern = String::from("^");
    for (index, segment) in path.split('/').enumerate() {
        if index > 0 {
            pattern.push('/');
        }
        match segment {
            segment if segment.starts_with(':') => pattern.push_str("[^/]+"),
            "*" => pattern.push_str(".*"),
            literal => pattern.push_str(&regex::escape(literal)),
        }
    }
    pattern.push('$');
    Regex::new(&pattern).unwrap_or_else(|error| panic!("bad route `{path}`: {error}"))
}

fn resolve_placeholders(path: &str) -> String {
    let regex = Regex::new(r"\$\{[A-Za-z_][A-Za-z0-9_.-]*\}").expect("placeholder regex");
    regex.replace_all(path, "captured").into_owned()
}

type SeedIndex = BTreeMap<String, BTreeMap<i64, Value>>;

fn assert_seed_expectation(
    seed_index: &SeedIndex,
    table_name: &str,
    expected: &Value,
    full_row: bool,
    context: &str,
) {
    let Value::Object(expected_map) = expected else {
        return;
    };
    let Some(id) = expected_map.get("id").and_then(Value::as_i64) else {
        return;
    };
    let Some(seed_row) = seed_index.get(table_name).and_then(|rows| rows.get(&id)) else {
        return;
    };
    if full_row {
        assert_eq!(
            expected, seed_row,
            "{context}: expected seeded `{table_name}` row {id} differs from default_seed.rows"
        );
    } else {
        let seed_map = seed_row.as_object().expect("seed row object");
        for (key, value) in expected_map {
            assert_eq!(
                seed_map.get(key),
                Some(value),
                "{context}: expected `{table_name}` field `{key}` differs from default_seed.rows"
            );
        }
    }
}

#[test]
fn fixture_spec_matches_contract_and_shared_cases() {
    let spec = read_json(&conformance_path(&["fixture", "spec.json"]));
    assert_eq!(spec["fixture_spec"], json!(FIXTURE_SPEC_VERSION));
    assert_eq!(spec["protocol_version"], json!(1));
    assert_eq!(spec["seed"], json!(1));
    assert_eq!(
        spec["handshake"]["route"],
        json!("GET /__conformance/ready")
    );
    assert_eq!(
        spec["handshake"]["fixture_spec"],
        json!(FIXTURE_SPEC_VERSION)
    );
    assert_eq!(spec["handshake"]["protocol_version"], json!(1));
    assert_eq!(spec["handshake"]["seed"], json!(1));
    let required_fields: BTreeSet<&str> = spec["handshake"]["required_fields"]
        .as_array()
        .expect("required_fields")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let expected_required: BTreeSet<&str> = [
        "fixture_spec",
        "host",
        "host_version",
        "protocol_version",
        "capabilities",
        "seed",
    ]
    .into_iter()
    .collect();
    assert_eq!(required_fields, expected_required);
    let capabilities: BTreeSet<&str> = spec["handshake"]["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let expected_capabilities: BTreeSet<&str> = [
        "http", "model", "clock", "mail", "jobs", "trace", "audit", "flags", "tenancy", "webhooks",
        "media", "storage",
    ]
    .into_iter()
    .collect();
    assert_eq!(capabilities, expected_capabilities);
    assert!(spec["flags"]["definition"].is_object());
    assert!(spec["flags"]["evaluation"].is_object());
    assert!(spec["webhooks"].is_object());
    assert!(spec["media"].is_object());
    assert!(spec["storage"].is_object());
    assert!(spec["jobs"].is_object());
    assert_eq!(spec["clock"]["starts_at"], json!(DEFAULT_CLOCK));
    let auth = spec["auth"].as_object().expect("auth object");
    assert_eq!(auth.get("maximum_attempts"), Some(&json!(2)));
    assert_eq!(auth.get("throttle_attempts"), Some(&json!(2)));
    assert_eq!(auth.get("trust_proxy_headers"), Some(&json!(true)));
    assert_eq!(auth.get("confirmable"), Some(&json!(false)));

    let tables = tables_by_name(&spec);
    let expected_tables: BTreeSet<String> = [
        "users",
        "posts",
        "comments",
        "tags",
        "post_tags",
        "api_tokens",
        "jobs",
        "mails",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    assert_eq!(
        tables.keys().cloned().collect::<BTreeSet<_>>(),
        expected_tables
    );
    assert_eq!(tables.len(), 8);

    let sql_types = spec["sql_types"].as_object().expect("sql_types object");
    let mut auto_tables: BTreeSet<String> = BTreeSet::new();
    for (name, table) in &tables {
        let columns = column_names(table);
        assert!(!columns.is_empty(), "table `{name}` has no columns");
        let primary_key: Vec<&str> = table["primary_key"]
            .as_array()
            .expect("primary_key")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(!primary_key.is_empty(), "table `{name}` has no primary key");
        for key in &primary_key {
            assert!(
                columns.contains(*key),
                "primary key column `{key}` is missing from `{name}`"
            );
        }
        for column in table["columns"].as_array().expect("columns") {
            let column_name = column["name"].as_str().expect("column name");
            let column_type = column["type"].as_str().expect("column type");
            assert!(
                sql_types.contains_key(column_type),
                "table `{name}` column `{column_name}` uses unknown sql type `{column_type}`"
            );
            assert!(column["nullable"].is_boolean());
            if column["auto_increment"].as_bool() == Some(true) {
                auto_tables.insert(name.clone());
            }
            if let Some(reference) = column.get("references") {
                let ref_table = reference["table"].as_str().expect("reference table");
                let ref_column = reference["column"].as_str().expect("reference column");
                let target = tables.get(ref_table).unwrap_or_else(|| {
                    panic!("table `{name}` references unknown table `{ref_table}`")
                });
                assert!(
                    column_names(target).contains(ref_column),
                    "table `{name}` references missing column `{ref_table}.{ref_column}`"
                );
            }
        }
        for index in table["indexes"].as_array().expect("indexes") {
            assert!(index["name"]
                .as_str()
                .is_some_and(|value| !value.is_empty()));
            assert!(index["unique"].is_boolean());
            for column in index["columns"].as_array().expect("index columns") {
                let column_name = column.as_str().expect("index column name");
                assert!(
                    columns.contains(column_name),
                    "index on `{name}` references missing column `{column_name}`"
                );
            }
        }
    }

    let seed = &spec["default_seed"];
    assert_eq!(seed["clock_at"], json!(DEFAULT_CLOCK));
    let seed_rows = seed["rows"].as_object().expect("seed rows");
    let seed_counts = seed["counts"].as_object().expect("seed counts");
    let seed_next_ids = seed["next_ids"].as_object().expect("seed next ids");
    assert_eq!(seed_rows.len(), tables.len());
    for (name, table) in &tables {
        let rows = seed_rows
            .get(name)
            .unwrap_or_else(|| panic!("seed rows missing table `{name}`"))
            .as_array()
            .expect("seed table rows");
        let columns = column_names(table);
        assert_eq!(
            seed_counts.get(name).and_then(Value::as_u64),
            Some(rows.len() as u64),
            "count mismatch for `{name}`"
        );
        for row in rows {
            let object = row.as_object().expect("seed row object");
            let keys: BTreeSet<&str> = object.keys().map(String::as_str).collect();
            let expected: BTreeSet<&str> = columns.iter().map(String::as_str).collect();
            assert_eq!(keys, expected, "seed row for `{name}` has wrong columns");
            if columns.contains("created_at") {
                assert_eq!(
                    object.get("created_at").and_then(Value::as_str),
                    Some(DEFAULT_CLOCK),
                    "seed row for `{name}` created_at"
                );
            }
            if columns.contains("updated_at") {
                assert_eq!(
                    object.get("updated_at").and_then(Value::as_str),
                    Some(DEFAULT_CLOCK),
                    "seed row for `{name}` updated_at"
                );
            }
        }
    }
    assert_eq!(seed_rows["users"].as_array().unwrap().len(), 3);
    assert_eq!(seed_rows["posts"].as_array().unwrap().len(), 3);
    assert_eq!(seed_rows["comments"].as_array().unwrap().len(), 2);
    assert_eq!(seed_rows["tags"].as_array().unwrap().len(), 2);
    assert_eq!(seed_rows["post_tags"].as_array().unwrap().len(), 2);
    assert_eq!(seed_rows["api_tokens"].as_array().unwrap().len(), 1);
    assert!(seed_rows["jobs"].as_array().unwrap().is_empty());
    assert!(seed_rows["mails"].as_array().unwrap().is_empty());
    assert_eq!(
        seed_next_ids.keys().cloned().collect::<BTreeSet<_>>(),
        auto_tables
    );
    for name in &auto_tables {
        let max_id = seed_rows[name]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row["id"].as_u64())
            .max();
        let expected_next = max_id.map(|id| id + 1).unwrap_or(1);
        assert_eq!(
            seed_next_ids.get(name).and_then(Value::as_u64),
            Some(expected_next),
            "next id mismatch for `{name}`"
        );
    }

    let mut seed_index: SeedIndex = BTreeMap::new();
    for (name, rows) in seed_rows {
        let mut by_id = BTreeMap::new();
        for row in rows.as_array().expect("seed table rows") {
            if let Some(id) = row.get("id").and_then(Value::as_i64) {
                by_id.insert(id, row.clone());
            }
        }
        seed_index.insert(name.clone(), by_id);
    }

    let password = &seed["password"];
    assert_eq!(password["plaintext"], json!("correct horse battery staple"));
    assert_eq!(password["algorithm"], json!("argon2id"));
    assert_eq!(password["params"]["m"], json!(19456));
    assert_eq!(password["params"]["t"], json!(2));
    assert_eq!(password["params"]["p"], json!(1));
    assert_eq!(password["params"]["version"], json!(19));
    assert_eq!(password["salt_b64"], json!("Y29uZm9ybWFuY2Utc2FsdA"));
    let phc = password["phc"].as_str().expect("password PHC");
    assert!(phc.starts_with("$argon2id$v=19$m=19456,t=2,p=1$Y29uZm9ybWFuY2Utc2FsdA$"));
    for user in seed_rows["users"].as_array().unwrap() {
        assert_eq!(user["encrypted_password"], json!(phc));
    }

    let bearer_tokens = seed["bearer_tokens"].as_array().expect("bearer_tokens");
    assert!(!bearer_tokens.is_empty());
    for token in bearer_tokens {
        let token_id = token["token_id"].as_u64().expect("token_id");
        let raw = token["raw"].as_str().expect("raw token");
        assert!(!raw.is_empty());
        let row = seed_rows["api_tokens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"].as_u64() == Some(token_id))
            .unwrap_or_else(|| panic!("bearer token id {token_id} has no api_tokens row"));
        assert_eq!(row["digest"], json!(sha256_hex(raw.as_bytes())));
    }
    let api_token = &seed_rows["api_tokens"][0];
    assert_eq!(api_token["id"], json!(300));
    assert_eq!(api_token["scopes"], json!("[\"read\"]"));
    assert_eq!(api_token["expires_at"], json!("2027-01-01T00:00:00Z"));
    assert!(api_token["last_used_at"].is_null());

    let models = spec["models"].as_object().expect("models object");
    let expected_models: BTreeSet<String> =
        ["User", "Post", "Comment", "Tag", "ApiToken", "Job", "Mail"]
            .into_iter()
            .map(str::to_string)
            .collect();
    assert_eq!(
        models.keys().cloned().collect::<BTreeSet<_>>(),
        expected_models
    );
    for (model_name, model) in models {
        let table_name = model["table"].as_str().expect("model table");
        let table = tables
            .get(table_name)
            .unwrap_or_else(|| panic!("model `{model_name}` uses unknown table `{table_name}`"));
        let columns = column_names(table);
        let primary_key = model["primary_key"].as_str().expect("model primary key");
        assert!(columns.contains(primary_key));
        let associations = model["associations"].as_object().expect("associations");
        for (association_name, association) in associations {
            let kind = association["kind"].as_str().expect("association kind");
            let target_table = association["table"].as_str().expect("association table");
            let target = tables.get(target_table).unwrap_or_else(|| {
                panic!(
                    "association `{model_name}.{association_name}` uses unknown table `{target_table}`"
                )
            });
            let foreign_key = association["foreign_key"]
                .as_str()
                .expect("association foreign key");
            match kind {
                "has_many" => {
                    assert!(
                        column_names(target).contains(foreign_key),
                        "has_many `{model_name}.{association_name}` missing column `{target_table}.{foreign_key}`"
                    );
                }
                "belongs_to" => {
                    assert!(
                        columns.contains(foreign_key),
                        "belongs_to `{model_name}.{association_name}` missing column `{table_name}.{foreign_key}`"
                    );
                }
                "has_many_through" => {
                    let join_table = association["join_table"].as_str().expect("join table");
                    let join = tables.get(join_table).unwrap_or_else(|| {
                        panic!(
                            "association `{model_name}.{association_name}` uses unknown join table `{join_table}`"
                        )
                    });
                    let join_columns = column_names(join);
                    let other_key = association["other_key"].as_str().expect("other key");
                    assert!(join_columns.contains(foreign_key));
                    assert!(join_columns.contains(other_key));
                }
                other => panic!("unknown association kind `{other}`"),
            }
        }
    }

    let validations = spec["validations"].as_object().expect("validations");
    for (model_name, rules) in validations {
        let model = &spec["models"][model_name];
        assert!(
            model.is_object(),
            "validations reference unknown model `{model_name}`"
        );
        let table = tables
            .get(model["table"].as_str().expect("model table"))
            .expect("model table exists");
        let columns = column_names(table);
        for rule in rules.as_array().expect("validation rules") {
            let field = rule["field"].as_str().expect("validation field");
            assert!(
                columns.contains(field),
                "validation on `{model_name}` references unknown column `{field}`"
            );
            assert!(rule["message"]
                .as_str()
                .is_some_and(|message| !message.is_empty()));
            if let Some(scope) = rule.get("scope") {
                let scope = scope.as_array().expect("validation scope array");
                assert!(!scope.is_empty(), "validation scope must not be empty");
                for column in scope {
                    let column = column.as_str().expect("validation scope column");
                    assert!(
                        columns.contains(column),
                        "validation scope on `{model_name}` references unknown column `{column}`"
                    );
                }
            }
            if let Some(on) = rule.get("on") {
                let on = on.as_array().expect("validation on array");
                assert!(!on.is_empty(), "validation on must not be empty");
                for context in on {
                    assert!(context.as_str().is_some_and(|name| !name.trim().is_empty()));
                }
            }
            match rule["rule"].as_str().expect("validation rule") {
                "required" | "unique" => {}
                "format" => {
                    let pattern = rule["pattern"].as_str().expect("format pattern");
                    Regex::new(pattern).unwrap_or_else(|error| {
                        panic!("bad validation pattern `{pattern}`: {error}")
                    });
                }
                "exists" => {
                    let target_table = rule["table"].as_str().expect("exists table");
                    let target = tables.get(target_table).unwrap_or_else(|| {
                        panic!("validation references unknown table `{target_table}`")
                    });
                    assert!(column_names(target).contains("id"));
                }
                other => panic!("unknown validation rule `{other}`"),
            }
        }
    }

    let routes = spec["routes"].as_array().expect("routes array");
    for route in routes {
        assert!(route["method"]
            .as_str()
            .is_some_and(|method| !method.is_empty()));
        assert!(route["path"]
            .as_str()
            .is_some_and(|path| path.starts_with('/')));
        assert!(route["purpose"]
            .as_str()
            .is_some_and(|text| !text.is_empty()));
        assert!(route["response"]
            .as_str()
            .is_some_and(|text| !text.is_empty()));
    }
    let test_routes = spec["test_routes"].as_array().expect("test_routes array");
    for route in test_routes {
        assert!(route["method"]
            .as_str()
            .is_some_and(|method| !method.is_empty()));
        assert!(route["path"]
            .as_str()
            .is_some_and(|path| path.starts_with('/')));
        assert!(route["purpose"]
            .as_str()
            .is_some_and(|text| !text.is_empty()));
        assert!(route["response"]
            .as_str()
            .is_some_and(|text| !text.is_empty()));
    }
    let has_route = |routes: &[Value], method: &str, path: &str| {
        routes.iter().any(|route| {
            route["method"].as_str() == Some(method) && route["path"].as_str() == Some(path)
        })
    };
    for (method, path) in [
        ("GET", "/posts"),
        ("POST", "/posts"),
        ("GET", "/posts/:id"),
        ("PATCH", "/posts/:id"),
        ("DELETE", "/posts/:id"),
        ("*", "/auth/*"),
        ("*", "/admin/auth/*"),
        ("POST", "/files"),
        ("GET", "/files/:id"),
        ("POST", "/webhooks/test"),
        ("POST", "/jobs/run"),
        ("GET", "/audit"),
        ("POST", "/audit"),
        ("POST", "/audit/:id/restore"),
        ("POST", "/audit/:id/replay"),
        ("GET", "/flags"),
        ("PUT", "/flags/:name"),
        ("GET", "/flags/:name/evaluate"),
    ] {
        assert!(
            has_route(routes, method, path),
            "missing route {method} {path}"
        );
    }
    let route_check = spec["route_check"].as_object().expect("route_check object");
    assert_eq!(route_check["method"], json!("GET"));
    assert_eq!(route_check["path"], json!("/__conformance/route-check"));
    let route_check_routes = route_check["routes"]
        .as_array()
        .expect("route_check.routes array");
    assert!(route_check_routes
        .iter()
        .any(|route| { route["method"] == "GET" && route["path"] == "/posts/:id" }));
    assert!(route_check_routes
        .iter()
        .any(|route| { route["method"] == "GET" && route["path"] == "/storage/blobs/*" }));
    for route in route_check_routes {
        assert!(route["method"]
            .as_str()
            .is_some_and(|method| !method.is_empty()));
        assert!(route["path"]
            .as_str()
            .is_some_and(|path| path.starts_with('/')));
    }
    assert_eq!(spec["model_endpoint"]["method"], json!("POST"));
    assert_eq!(
        spec["model_endpoint"]["path"],
        json!("/__conformance/model")
    );
    assert!(spec["model_endpoint"]["ops"]["transaction"].is_string());
    for (method, path) in [
        ("GET", "/__conformance/ready"),
        ("POST", "/__conformance/reset"),
        ("POST", "/__conformance/clock"),
        ("POST", "/__conformance/auth/confirmable"),
        ("POST", "/__conformance/given"),
        ("POST", "/__conformance/model"),
        ("GET", "/__conformance/route-check"),
        ("GET", "/__conformance/mail"),
        ("POST", "/__conformance/mail/clear"),
        ("GET", "/__conformance/jobs"),
        ("GET", "/__conformance/trace"),
        ("POST", "/__conformance/trace/clear"),
        ("GET", "/__conformance/audit"),
        ("POST", "/__conformance/audit/clear"),
        ("GET", "/__conformance/flags"),
        ("POST", "/__conformance/flags/clear"),
    ] {
        assert!(
            has_route(test_routes, method, path),
            "missing test route {method} {path}"
        );
    }

    let case_schema = read_json(&conformance_path(&["schema", "case.schema.json"]));
    let validator = SchemaValidator::new(&case_schema);
    let cases_dir = conformance_path(&["cases"]);
    let mut files = Vec::new();
    collect_json_files(&cases_dir, &mut files);
    files.sort();
    let post_columns = column_names(tables.get("posts").expect("posts table"));

    for file in &files {
        let raw = read_json(file);
        validator
            .validate(&case_schema, &raw)
            .unwrap_or_else(|errors| {
                panic!(
                    "{} does not match case.schema.json:\n{}",
                    file.display(),
                    errors.join("\n")
                )
            });
        let case = parse_case(raw).expect("shared case parses");
        let mutates_rows = case.steps.iter().any(|step| match &step.when {
            When::Model(model) => matches!(
                model.op,
                iron_conformance::ModelOp::Save
                    | iron_conformance::ModelOp::Update
                    | iron_conformance::ModelOp::Destroy
            ),
            When::Http(http) => !http.method.eq_ignore_ascii_case("GET"),
        });
        let check_seed_values = case.given.is_none() && !mutates_rows;
        if let Some(given) = &case.given {
            for table_name in &given.replace {
                assert!(
                    tables.contains_key(table_name),
                    "case `{}` replaces unknown table `{table_name}`",
                    case.id
                );
            }
            for (table_name, records) in &given.records {
                let table = tables.get(table_name).unwrap_or_else(|| {
                    panic!("case `{}` seeds unknown table `{table_name}`", case.id)
                });
                let columns = column_names(table);
                for record in records {
                    let object = record.as_object().expect("given record object");
                    for key in object.keys() {
                        assert!(
                            columns.contains(key),
                            "case `{}` given row for `{table_name}` uses unknown column `{key}`",
                            case.id
                        );
                    }
                }
            }
        }
        for (index, step) in case.steps.iter().enumerate() {
            let step_number = index + 1;
            match &step.when {
                When::Http(http) => {
                    assert_eq!(
                        http.method,
                        http.method.to_ascii_uppercase(),
                        "case `{}` step {step_number}: method must be uppercase",
                        case.id
                    );
                    let resolved = resolve_placeholders(&http.path);
                    let path_only = resolved.split('?').next().unwrap_or(&resolved);
                    let matched = routes.iter().chain(test_routes.iter()).any(|route| {
                        let method = route["method"].as_str().unwrap_or("");
                        let method_ok = method == "*" || method.eq_ignore_ascii_case(&http.method);
                        method_ok
                            && route_pattern(route["path"].as_str().unwrap_or(""))
                                .is_match(path_only)
                    });
                    let expects_failure = matches!(step.then.status, Some(404 | 405));
                    assert!(
                        matched || expects_failure,
                        "case `{}` step {step_number}: {} {} is not in the fixture routes and does not expect 404 or 405",
                        case.id, http.method, http.path
                    );
                }
                When::Model(model) => match model.op {
                    iron_conformance::ModelOp::Sql => {
                        assert_eq!(
                            case.level.as_str(),
                            "extended",
                            "case `{}` uses sql without extended level",
                            case.id
                        );
                        assert!(
                            case.notes
                                .as_deref()
                                .is_some_and(|notes| !notes.trim().is_empty()),
                            "case `{}` uses sql without notes",
                            case.id
                        );
                        let statement = model.statement.as_deref().expect("sql statement");
                        let words: Vec<&str> = statement.split_whitespace().collect();
                        let from_index = words
                            .iter()
                            .position(|word| word.eq_ignore_ascii_case("from"))
                            .unwrap_or_else(|| {
                                panic!("case `{}`: SQL step has no FROM table", case.id)
                            });
                        let table_name = words.get(from_index + 1).unwrap_or_else(|| {
                            panic!("case `{}`: SQL step has no table after FROM", case.id)
                        });
                        let table = tables.get(*table_name).unwrap_or_else(|| {
                            panic!("case `{}`: SQL uses unknown table `{table_name}`", case.id)
                        });
                        let columns = column_names(table);
                        for row in step.then.rows.as_deref().unwrap_or(&[]) {
                            let object = row.as_object().expect("expected SQL row object");
                            for key in object.keys() {
                                assert!(
                                    columns.contains(key),
                                    "case `{}` SQL row uses unknown column `{key}`",
                                    case.id
                                );
                            }
                            if check_seed_values {
                                assert_seed_expectation(
                                    &seed_index,
                                    table_name,
                                    row,
                                    false,
                                    &format!("case `{}` step {step_number} SQL", case.id),
                                );
                            }
                        }
                    }
                    _ => {
                        let model_name = model.model.as_deref().unwrap_or_else(|| {
                            panic!(
                                "case `{}` step {step_number}: model step has no model",
                                case.id
                            )
                        });
                        let model_spec = spec["models"].get(model_name).unwrap_or_else(|| {
                            panic!(
                                "case `{}` step {step_number}: unknown model `{model_name}`",
                                case.id
                            )
                        });
                        let table_name = model_spec["table"].as_str().expect("model table");
                        let table = tables.get(table_name).expect("model table exists");
                        let columns = column_names(table);

                        if model.op == iron_conformance::ModelOp::Association {
                            let association_name = model.name.as_deref().unwrap_or_else(|| {
                                panic!(
                                    "case `{}` step {step_number}: association has no name",
                                    case.id
                                )
                            });
                            let association = model_spec["associations"]
                                .get(association_name)
                                .unwrap_or_else(|| {
                                    panic!(
                                        "case `{}` step {step_number}: model `{model_name}` has no association `{association_name}`",
                                        case.id
                                    )
                                });
                            let target_table = association["table"].as_str().expect("target table");
                            let target_columns = column_names(
                                tables.get(target_table).expect("association target table"),
                            );
                            for row in step.then.rows.as_deref().unwrap_or(&[]) {
                                let object = row.as_object().expect("expected association row");
                                let keys: BTreeSet<&str> =
                                    object.keys().map(String::as_str).collect();
                                let expected: BTreeSet<&str> =
                                    target_columns.iter().map(String::as_str).collect();
                                assert_eq!(
                                    keys, expected,
                                    "case `{}` step {step_number}: association row must have every `{target_table}` column",
                                    case.id
                                );
                                if check_seed_values {
                                    assert_seed_expectation(
                                        &seed_index,
                                        target_table,
                                        row,
                                        true,
                                        &format!(
                                            "case `{}` step {step_number} association",
                                            case.id
                                        ),
                                    );
                                }
                            }
                        } else if let Some(rows) = step.then.rows.as_deref() {
                            for row in rows {
                                let object = row.as_object().expect("expected row object");
                                let keys: BTreeSet<&str> =
                                    object.keys().map(String::as_str).collect();
                                let expected: BTreeSet<&str> =
                                    columns.iter().map(String::as_str).collect();
                                assert_eq!(
                                    keys, expected,
                                    "case `{}` step {step_number}: row must have every `{table_name}` column",
                                    case.id
                                );
                                if check_seed_values {
                                    assert_seed_expectation(
                                        &seed_index,
                                        table_name,
                                        row,
                                        true,
                                        &format!("case `{}` step {step_number} rows", case.id),
                                    );
                                }
                            }
                        }
                        if let Some(Value::Object(row)) = &step.then.row {
                            let keys: BTreeSet<&str> = row.keys().map(String::as_str).collect();
                            let expected: BTreeSet<&str> =
                                columns.iter().map(String::as_str).collect();
                            assert_eq!(
                                keys, expected,
                                "case `{}` step {step_number}: row must have every `{table_name}` column",
                                case.id
                            );
                            if check_seed_values {
                                let expected_row = Value::Object(row.clone());
                                assert_seed_expectation(
                                    &seed_index,
                                    table_name,
                                    &expected_row,
                                    true,
                                    &format!("case `{}` step {step_number} row", case.id),
                                );
                            }
                        }
                        if let Some(Value::Object(errors)) = &step.then.errors {
                            for key in errors.keys() {
                                assert!(
                                    columns.contains(key),
                                    "case `{}` step {step_number}: error field `{key}` is not a `{table_name}` column",
                                    case.id
                                );
                            }
                        }
                    }
                },
            }
            if let Some(body) = &step.then.body {
                if let Some(Value::Object(object)) = &body.json {
                    if let Some(Value::Array(posts)) = object.get("posts") {
                        for post in posts {
                            let map = post.as_object().expect("expected post object");
                            for key in map.keys() {
                                assert!(
                                    post_columns.contains(key),
                                    "case `{}` step {step_number}: HTTP post field `{key}` is not a posts column",
                                    case.id
                                );
                            }
                            if check_seed_values {
                                assert_seed_expectation(
                                    &seed_index,
                                    "posts",
                                    post,
                                    false,
                                    &format!("case `{}` step {step_number} HTTP list", case.id),
                                );
                            }
                        }
                    }
                    if let Some(post) = object.get("post") {
                        let post = post.as_object().expect("expected post object");
                        for key in post.keys() {
                            assert!(
                                post_columns.contains(key),
                                "case `{}` step {step_number}: HTTP post field `{key}` is not a posts column",
                                case.id
                            );
                        }
                    }
                    if let Some(Value::Object(errors)) = object.get("errors") {
                        for key in errors.keys() {
                            assert!(
                                post_columns.contains(key),
                                "case `{}` step {step_number}: HTTP error field `{key}` is not a posts column",
                                case.id
                            );
                        }
                    }
                }
            }
        }
    }
}
