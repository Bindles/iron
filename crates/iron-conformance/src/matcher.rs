//! Shared value matching for `then` assertions and captures.
//!
//! CONFORMANCE.md section 4.8 defines exactly three matchers:
//! `$any`, `$not_null`, and `$contains:text`. Every other value is exact.

use serde_json::Value;

/// Match `actual` against `expected` exactly, allowing the shared matchers at
/// any depth.
pub fn value_matches(expected: &Value, actual: &Value) -> Result<(), String> {
    exact(expected, actual, "$")
}

/// Match `actual` against `expected` as a JSON subset: object keys in
/// `expected` must be present in `actual`, and extra keys in `actual` are
/// allowed. Arrays must have the same length and match element by element.
pub fn subset_matches(expected: &Value, actual: &Value) -> Result<(), String> {
    subset(expected, actual, "$")
}

fn exact(expected: &Value, actual: &Value, path: &str) -> Result<(), String> {
    if let Some(result) = matcher(expected, actual, path) {
        return result;
    }
    match (expected, actual) {
        (Value::Null, Value::Null) => Ok(()),
        (Value::Bool(left), Value::Bool(right)) if left == right => Ok(()),
        (Value::Number(left), Value::Number(right)) => numbers_equal(left, right)
            .then_some(())
            .ok_or_else(|| mismatch(path, expected, actual)),
        (Value::String(left), Value::String(right)) if left == right => Ok(()),
        (Value::Array(left), Value::Array(right)) => {
            if left.len() != right.len() {
                return Err(format!(
                    "{path}: expected an array of {} items, got {} ({})",
                    left.len(),
                    right.len(),
                    short(actual)
                ));
            }
            for (index, (expected_item, actual_item)) in left.iter().zip(right.iter()).enumerate() {
                exact(expected_item, actual_item, &format!("{path}[{index}]"))?;
            }
            Ok(())
        }
        (Value::Object(left), Value::Object(right)) => {
            for (key, expected_value) in left {
                let Some(actual_value) = right.get(key) else {
                    return Err(format!(
                        "{path}.{key}: expected {}, but the field is missing",
                        short(expected_value)
                    ));
                };
                exact(expected_value, actual_value, &format!("{path}.{key}"))?;
            }
            for key in right.keys() {
                if !left.contains_key(key) {
                    return Err(format!(
                        "{path}.{key}: unexpected field with value {}",
                        short(&right[key])
                    ));
                }
            }
            Ok(())
        }
        _ => Err(mismatch(path, expected, actual)),
    }
}

fn subset(expected: &Value, actual: &Value, path: &str) -> Result<(), String> {
    if let Some(result) = matcher(expected, actual, path) {
        return result;
    }
    match (expected, actual) {
        (Value::Object(left), Value::Object(right)) => {
            for (key, expected_value) in left {
                let Some(actual_value) = right.get(key) else {
                    return Err(format!(
                        "{path}.{key}: expected {}, but the field is missing",
                        short(expected_value)
                    ));
                };
                subset(expected_value, actual_value, &format!("{path}.{key}"))?;
            }
            Ok(())
        }
        (Value::Array(left), Value::Array(right)) => {
            if left.len() != right.len() {
                return Err(format!(
                    "{path}: expected an array of {} items, got {} ({})",
                    left.len(),
                    right.len(),
                    short(actual)
                ));
            }
            for (index, (expected_item, actual_item)) in left.iter().zip(right.iter()).enumerate() {
                subset(expected_item, actual_item, &format!("{path}[{index}]"))?;
            }
            Ok(())
        }
        _ => exact(expected, actual, path),
    }
}

/// Return `Some` when `expected` is one of the shared matchers.
fn matcher(expected: &Value, actual: &Value, path: &str) -> Option<Result<(), String>> {
    let Value::String(text) = expected else {
        return None;
    };
    match text.as_str() {
        "$any" | "$not_null" => Some(if actual.is_null() {
            Err(format!(
                "{path}: expected a non-null value, got {}",
                short(actual)
            ))
        } else {
            Ok(())
        }),
        _ => {
            let needle = text.strip_prefix("$contains:")?;
            Some(match actual {
                Value::String(actual_text) if actual_text.contains(needle) => Ok(()),
                Value::String(actual_text) => Err(format!(
                    "{path}: expected a string containing {needle:?}, got {actual_text:?}"
                )),
                other => Err(format!(
                    "{path}: expected a string containing {needle:?}, got {}",
                    short(other)
                )),
            })
        }
    }
}

fn numbers_equal(left: &serde_json::Number, right: &serde_json::Number) -> bool {
    if left == right {
        return true;
    }
    match (left.as_f64(), right.as_f64()) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

fn mismatch(path: &str, expected: &Value, actual: &Value) -> String {
    format!(
        "{path}: expected {}, got {}",
        short(expected),
        short(actual)
    )
}

fn short(value: &Value) -> String {
    let text = serde_json::to_string(value).unwrap_or_else(|_| "<unprintable>".to_string());
    if text.chars().count() > 120 {
        let prefix: String = text.chars().take(117).collect();
        format!("{prefix}...")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn exact_values_use_the_three_matchers() {
        assert!(value_matches(&json!("$any"), &json!(1)).is_ok());
        assert!(value_matches(&json!("$any"), &json!(false)).is_ok());
        assert!(value_matches(&json!("$any"), &json!("text")).is_ok());
        assert!(value_matches(&json!("$any"), &Value::Null).is_err());
        assert!(value_matches(&json!("$not_null"), &json!({"a": 1})).is_ok());
        assert!(value_matches(&json!("$not_null"), &Value::Null).is_err());
        assert!(value_matches(&json!("$contains:token"), &json!("a token here")).is_ok());
        assert!(value_matches(&json!("$contains:token"), &json!("nothing")).is_err());
        assert!(value_matches(&json!("$contains:token"), &json!(42)).is_err());
        assert!(value_matches(&json!("plain"), &json!("plain")).is_ok());
        assert!(value_matches(&json!("plain"), &json!("other")).is_err());
        assert!(value_matches(&json!("$unknown"), &json!("$unknown")).is_ok());
    }

    #[test]
    fn exact_objects_reject_extra_fields_and_missing_fields() {
        let expected = json!({"id": 1, "name": "$any"});
        assert!(value_matches(&expected, &json!({"id": 1, "name": "Ada"})).is_ok());
        let extra = value_matches(&expected, &json!({"id": 1, "name": "Ada", "email": "a@b"}));
        assert!(extra.is_err(), "{extra:?}");
        let missing = value_matches(&expected, &json!({"id": 1}));
        assert!(missing.is_err(), "{missing:?}");
        let wrong = value_matches(&expected, &json!({"id": 2, "name": "Ada"}));
        assert!(wrong.is_err(), "{wrong:?}");
    }

    #[test]
    fn subset_allows_extra_keys_at_every_level() {
        let expected = json!({"user": {"email": "a@b", "roles": ["admin"]}});
        let actual = json!({"user": {"id": 7, "email": "a@b", "roles": ["admin"]}, "extra": true});
        assert!(subset_matches(&expected, &actual).is_ok());
        let missing = json!({"user": {"roles": ["admin"]}, "extra": true});
        assert!(subset_matches(&expected, &missing).is_err());
        let wrong = json!({"user": {"email": 3, "roles": ["admin"]}});
        assert!(subset_matches(&expected, &wrong).is_err());
    }

    #[test]
    fn subset_arrays_check_length_and_elements() {
        let expected = json!([{"id": 1}, {"id": 2}]);
        assert!(subset_matches(&expected, &json!([{"id": 1, "x": 1}, {"id": 2}])).is_ok());
        assert!(subset_matches(&expected, &json!([{"id": 1}])).is_err());
        assert!(subset_matches(&expected, &json!([{"id": 2}, {"id": 1}])).is_err());
        assert!(subset_matches(&json!([1, "$any"]), &json!([1, "x"])).is_ok());
        assert!(subset_matches(&json!([1, "$any"]), &json!([1, null])).is_err());
    }

    #[test]
    fn numbers_compare_by_value() {
        assert!(value_matches(&json!(1), &json!(1)).is_ok());
        assert!(value_matches(&json!(1), &json!(1.0)).is_ok());
        assert!(value_matches(&json!(1), &json!(2)).is_err());
        assert!(value_matches(&json!(1), &json!("1")).is_err());
    }
}
