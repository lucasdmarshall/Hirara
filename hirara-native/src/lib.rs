//! Tool logic only. Python owns tool permissions, transports and shared HTTP egress.
mod archive;
mod clock;
mod codec;
mod codes;
mod database;
mod documents;
mod external;
mod files;
mod guard;
mod json_query;
mod logs_scan;
mod math;
mod mutate;
mod profile;
mod read_file;
mod research;
mod schema_check;
mod sqlite_db;
mod tree_scan;

use pyo3::prelude::*;
use serde_json::{Value, json};

fn dispatch(request: Value) -> Result<Value, String> {
    let action = text(&request, "action")?;
    match action {
        "file_copy" | "file_move" | "file_rename" | "file_delete" => files::run(action, &request),
        "json_query" => json_query::run(&request),
        "research_request" => research::request(&request),
        "research_parse" => research::parse(&request),
        "external_request" => external::request(&request),
        "external_parse" => external::parse(&request),
        "decode" | "hash" | "jwt_inspect" | "jwt_decode" => codec::run(action, &request),
        "schema_validate" => schema_check::run(&request),
        "file_search" | "file_list" => tree_scan::run(action, &request),
        "log_scan" => logs_scan::run(&request),
        "check_ip" => guard::check_ip(&request),
        "file_read" => read_file::run(&request),
        "file_put" | "file_edit_native" => mutate::run(action, &request),
        "archive_list" | "archive_extract" => archive::run(action, &request),
        "time_now" | "date_calc" => clock::run(action, &request),
        "sqlite_query" | "sqlite_schema" => sqlite_db::run(action, &request),
        "data_profile" => profile::run(&request),
        "barcode_read" | "qr_generate" | "barcode_generate" => codes::run(action, &request),
        "symbolic_math" => math::run(&request),
        "document_index" | "document_search" | "document_remove" | "document_close" => {
            documents::run(action, &request)
        }
        "database_query" | "database_schema" => database::run(action, &request),
        _ => Err("unknown native action".into()),
    }
}

pub(crate) fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{key} must be a string"))
}

pub(crate) fn number(value: &Value, key: &str, default: u64) -> Result<u64, String> {
    match value.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("{key} must be a positive integer")),
    }
}

/// Tool entry that keeps the bulk string out of the JSON document.
/// `options` is a small JSON object (algorithms, format, limits).
#[pyfunction]
fn codec_call(
    py: Python<'_>,
    action: String,
    payload: String,
    options: String,
) -> PyResult<String> {
    let response = py.detach(|| {
        let mut request: Value = serde_json::from_str(&options).unwrap_or_else(|_| json!({}));
        if let Some(map) = request.as_object_mut() {
            map.insert("input".into(), Value::String(payload));
        } else {
            return json!({"error": "codec options must be a JSON object"}).to_string();
        }
        match codec::run(&action, &request) {
            Ok(value) => value.to_string(),
            Err(error) => json!({"error": error}).to_string(),
        }
    });
    Ok(response)
}

#[pyfunction]
fn run(py: Python<'_>, request: String) -> PyResult<String> {
    // Native code never calls Python while detached. Each request is independent.
    let response = py.detach(|| {
        let result = serde_json::from_str(&request)
            .map_err(|e| e.to_string())
            .and_then(dispatch);
        match result {
            Ok(value) => value,
            Err(error) => json!({"error": error}),
        }
    });
    Ok(response.to_string())
}

#[pymodule]
fn hirara_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(run, module)?)?;
    module.add_function(wrap_pyfunction!(codec_call, module)?)?;
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
