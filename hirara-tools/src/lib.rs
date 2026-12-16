//! Scenario tools. Python is used only to call an existing reader or renderer.
mod approval;
mod bi;
mod diff;
mod extract;
mod finance;
mod hr;
mod ingest;
mod jobs;
mod language;
mod legal;
mod market;
mod matching;
mod notify;
mod ops;
mod pin;
mod qa;
mod report;
mod retail;
mod security;
mod snapshot;
mod ssrf;
mod support;
mod util;

use pyo3::prelude::*;
use serde_json::{Value, json};

pub use security::expected_scope as security_scope_authorization;
pub use ssrf::set_host_fixture;
pub use util::install_scope_key;

pub fn train_extract_model(path: &std::path::Path) -> Result<(), String> {
    extract::train_and_write(path)
}

pub fn dispatch(request: Value) -> Result<Value, String> {
    let action = request
        .get("action")
        .and_then(Value::as_str)
        .ok_or("action is required")?;
    match action {
        "language_normalize" => language::run(&request),
        "text_diff" => diff::run(&request),
        "record_match" => matching::run(&request),
        "snapshot_store" => snapshot::run(&request),
        "source_ingest" => ingest::run(&request),
        "monitor_job" => jobs::run(&request),
        "notify_send" => notify::run(&request),
        "report_render" => report::run(&request),
        "invoice_intake" => finance::intake(&request),
        "invoice_match_po" => finance::match_po(&request),
        "invoice_post_accounting" => finance::post(&request),
        "support_ingest" => support::ingest(&request),
        "support_triage" => support::triage(&request),
        "support_reply_send" => support::reply(&request),
        "email_auth_check" => security::email_auth(&request),
        "tls_inspect" => security::tls_inspect(&request),
        "security_audit" => security::audit(&request),
        "recording_transcribe" => qa::transcribe(&request),
        "call_qa_score" => qa::score(&request),
        "action_tracker" => qa::tracker(&request),
        "resume_intake" => hr::intake(&request),
        "resume_shortlist" => hr::shortlist(&request),
        "interview_schedule" => hr::schedule(&request),
        "contract_review" => legal::review(&request),
        "contract_sign_request" => legal::sign(&request),
        "competitor_snapshot" => market::snapshot_one(&request),
        "competitor_diff_report" => market::diff_report(&request),
        "report_build" => bi::build(&request),
        "report_deliver" => bi::deliver(&request),
        "incident_diagnose" => ops::diagnose(&request),
        "incident_remediate" => ops::remediate(&request),
        "incident_alert" => ops::alert(&request),
        "stock_scan" => retail::stock(&request),
        "receipt_digitize" => retail::receipt(&request),
        "reorder_check" => retail::reorder(&request),
        _ => Err(format!("unknown tool {action}")),
    }
}

#[pyfunction]
fn run(py: Python<'_>, request: String) -> PyResult<String> {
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
fn hirara_tools(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(run, module)?)?;
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
