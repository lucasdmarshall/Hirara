//! Risk catalogue: what each tool can do to the world.
//!
//! A tool has a base tier; some arguments raise it (an HTTP POST, a writable
//! SQL query, an overwrite). Unknown tools are treated as irreversible, so a
//! new backend tool is gated until someone classifies it.

use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Pure computation or reads of operator-controlled state.
    Read,
    /// Reads content an attacker may control (web, documents, email, files).
    /// The result taints the session.
    Ingest,
    /// Changes local state in a way that is bounded or recoverable.
    Write,
    /// Acts on third parties or can carry data out (form input, scans).
    Egress,
    /// Cannot be undone: deletion, overwrite, external writes, SQL writes.
    Irreversible,
}

impl Tier {
    pub fn parse(s: &str) -> Option<Tier> {
        Some(match s {
            "read" => Tier::Read,
            "ingest" => Tier::Ingest,
            "write" => Tier::Write,
            "egress" => Tier::Egress,
            "irreversible" => Tier::Irreversible,
            _ => return None,
        })
    }
}

/// Base tier and whether the tool sends requests off this machine
/// (its arguments are then scanned for secrets before it runs).
pub fn base(tool: &str) -> Option<(Tier, bool)> {
    use Tier::*;
    let entry = match tool {
        // Pure computation / operator state
        "time_now" | "date_calc" | "symbolic_math" | "json_query" | "decode" | "hash"
        | "jwt_inspect" | "jwt_decode" | "schema_validate" | "inspect_headers"
        | "inspect_cookies" | "inspect_response" | "response_compare" | "http_history"
        | "file_list" | "database_schema" | "image_compare" | "qr_generate" | "pdf_create"
        | "html_to_pdf" | "chart_render" | "diagram_render" | "audio_speak" | "audio_sonify"
        | "audio_tones" | "ask_human" | "wait_until" | "secret_list" | "connector_search"
        | "connector_details" | "connector_status" | "connector_tools" | "job_status"
        | "process_list" | "environment_read" | "application_logs" | "pdf_info" | "audio_info"
        | "archive_list" => (Read, false),

        // Content an attacker may author
        "web_search"
        | "web_fetch"
        | "stackexchange_search"
        | "books_search"
        | "weather"
        | "arxiv_search"
        | "pubmed_search"
        | "dns_lookup"
        | "link_check"
        | "site_map"
        | "web_watch"
        | "browser_open"
        | "browser_screenshot" => (Ingest, true),
        "pdf_read" | "office_read" | "email_read" | "ocr_read" | "form_extract" | "transcribe"
        | "file_read" | "file_search" | "document_search" | "data_profile" | "video_profile"
        | "barcode_read" | "audio_profile" | "audio_check" | "audio_compare" | "audio_find"
        | "audio_fingerprint" | "audio_spectrogram" | "audio_watch" | "database_query"
        | "memory" | "schedule" => (Ingest, false),

        // Bounded local change
        "file_write"
        | "file_edit"
        | "file_copy"
        | "file_move"
        | "file_rename"
        | "archive_extract"
        | "document_index"
        | "execute_code"
        | "job_start"
        | "job_stop"
        | "audio_fix"
        | "audio_split"
        | "audio_tighten"
        | "connector_disconnect" => (Write, false),
        "connector_connect" => (Write, true),

        // Acts on others
        "browser_click" | "browser_type" | "port_scan" | "service_enum" | "directory_enum"
        | "parameter_test" | "email_auth_check" | "tls_inspect" | "security_audit" => (Egress, true),

        // Cannot be undone
        "language_normalize" | "text_diff" | "record_match" | "report_render" => (Read, false),
        "source_ingest"
        | "recording_transcribe"
        | "resume_intake"
        | "contract_review"
        | "incident_diagnose"
        | "stock_scan"
        | "receipt_digitize" => (Ingest, false),
        "reorder_check" => (Read, false),
        "resume_shortlist" | "competitor_diff_report" | "report_build" => (Read, false),
        "call_qa_score" => (Read, false),
        "snapshot_store" | "monitor_job" | "invoice_intake" | "action_tracker"
        | "competitor_snapshot" => (Write, false),
        "invoice_match_po" | "support_triage" => (Read, false),
        "support_ingest" => (Ingest, false),

        "file_delete" | "document_remove" => (Irreversible, false),
        "notify_send"
        | "invoice_post_accounting"
        | "support_reply_send"
        | "interview_schedule"
        | "contract_sign_request"
        | "report_deliver"
        | "incident_remediate"
        | "incident_alert" => (Irreversible, true),
        "connector_call" | "request_replay" => (Irreversible, true),
        "http_request" => (Ingest, true),
        _ => return None,
    };
    Some(entry)
}

fn flag(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn safe_method(method: Option<&str>, default_safe: bool) -> bool {
    match method {
        None => default_safe,
        Some(m) => matches!(
            m.trim().to_ascii_uppercase().as_str(),
            "GET" | "HEAD" | "OPTIONS"
        ),
    }
}

/// Raise the tier from arguments. Never lowers it.
pub fn escalate(tool: &str, base: Tier, args: &Value) -> Tier {
    use Tier::*;
    let raised = match tool {
        "http_request" if !safe_method(text(args, "method"), true) => Irreversible,
        "security_audit" => Irreversible,
        "parameter_test" if !safe_method(text(args, "method"), true) => Irreversible,
        // A replay re-sends whatever was recorded; only an explicit safe method is safe.
        "request_replay" if safe_method(text(args, "method"), false) => Egress,
        "database_query" if args.get("readonly").and_then(Value::as_bool) == Some(false) => {
            Irreversible
        }
        "file_write" | "file_copy" | "file_move" | "file_rename" | "archive_extract"
            if flag(args, "overwrite") =>
        {
            Irreversible
        }
        "memory" | "schedule" => match text(args, "action").map(str::to_ascii_lowercase) {
            Some(a) if matches!(a.as_str(), "get" | "list" | "search" | "due") => base,
            // set/delete/create/cancel persist into future sessions: a poisoned
            // memory survives the conversation that wrote it.
            _ => Write,
        },
        _ => base,
    };
    // request_replay is the one tool an argument can lower, and only from the
    // conservative default chosen for an unknown recorded method.
    if tool == "request_replay" {
        raised
    } else {
        raised.max(base)
    }
}
