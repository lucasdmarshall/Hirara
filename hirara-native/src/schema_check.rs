//! JSON Schema check. Invalid instances and schemas this crate cannot judge
//! return `fallback` so Python jsonschema keeps its error text.
use serde_json::{Value, json};

pub fn run(v: &Value) -> Result<Value, String> {
    if v.get("schema").is_none() || v.get("schema") == Some(&Value::Null) {
        return Ok(json!({"fallback": true}));
    }
    let max_chars = v
        .get("max_chars")
        .and_then(Value::as_u64)
        .unwrap_or(2_000_000) as usize;
    let check_formats = v
        .get("check_formats")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let instance = match load(v.get("instance"), "instance", max_chars) {
        Load::Value(value) => value,
        Load::Fallback => return Ok(json!({"fallback": true})),
    };
    let schema = match load(v.get("schema"), "schema", max_chars) {
        Load::Value(value) => value,
        Load::Fallback => return Ok(json!({"fallback": true})),
    };
    if !schema.is_object() && !schema.is_boolean() {
        return Ok(json!({"fallback": true}));
    }
    // $ref and unevaluated* are where draft implementations drift.
    if contains_key(
        &schema,
        &[
            "$ref",
            "unevaluatedProperties",
            "unevaluatedItems",
            "dynamicRef",
        ],
    ) {
        return Ok(json!({"fallback": true}));
    }
    let validator = match jsonschema::options()
        .should_validate_formats(check_formats)
        .build(&schema)
    {
        Ok(validator) => validator,
        Err(_) => return Ok(json!({"fallback": true})),
    };
    if !validator.is_valid(&instance) {
        return Ok(json!({"fallback": true}));
    }
    let draft = draft_name(&schema);
    Ok(json!({
        "valid": true,
        "error_count": 0,
        "errors": [],
        "draft": draft,
        "text": format!("valid ({draft}Validator)"),
        "error": null,
    }))
}

enum Load {
    Value(Value),
    Fallback,
}

fn load(value: Option<&Value>, what: &str, max_chars: usize) -> Load {
    match value {
        Some(Value::String(text)) => {
            if text.chars().count() > max_chars {
                let _ = what;
                return Load::Fallback;
            }
            serde_json::from_str(text)
                .map(Load::Value)
                .unwrap_or(Load::Fallback)
        }
        Some(other) => Load::Value(other.clone()),
        None => Load::Fallback,
    }
}

fn draft_name(schema: &Value) -> &'static str {
    let url = schema.get("$schema").and_then(Value::as_str).unwrap_or("");
    if url.contains("draft-04") {
        "Draft4"
    } else if url.contains("draft-06") {
        "Draft6"
    } else if url.contains("draft-07") {
        "Draft7"
    } else if url.contains("2019-09") {
        "Draft201909"
    } else {
        "Draft202012"
    }
}

fn contains_key(value: &Value, keys: &[&str]) -> bool {
    match value {
        Value::Object(map) => {
            map.keys().any(|k| keys.contains(&k.as_str()))
                || map.values().any(|v| contains_key(v, keys))
        }
        Value::Array(items) => items.iter().any(|v| contains_key(v, keys)),
        _ => false,
    }
}
